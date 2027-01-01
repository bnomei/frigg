//! Evaluates one Lua file against the previous round's [`World`](crate::world::World).
//! Cross-file reads use that immutable snapshot. Recursive local reads can also use
//! partial values accumulated in the current evaluation.

use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::{SmallVec, smallvec};

use crate::facts::{
    Call, Expr, ExprId, Facts, FunctionId, GLOBALS, List, LocalId, LocalKind, NONE, Name, SetKind,
    Type, TypeId,
};
use crate::library::Known;
use crate::modules::Found;
use crate::project::{File, Project, Target};
use crate::value::{Kind, Parents, Val, ValList, Vals};
use crate::world::{
    Clarity, Field, FileResults, First, Gathered, Link, Merged, Only, Seen, SetBy, Setters,
};

/// Bounds recursive evaluation. Deep locals reuse prior results; expressions become unknown.
const MAX_DEPTH: u32 = 60;

/// Limits traversal of parent and metatable chains per field lookup.
const MAX_TABLES: usize = 40;

/// Positions beyond this limit have unknown values.
const MAX_RESULTS: usize = crate::lower::MAX_RESULTS as usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Meaning {
    Known(Target),
    Outside,
    Open,
}

#[derive(Debug, Clone, Copy)]
enum Slot {
    New,
    /// Recursive reads see the partial value instead of re-entering evaluation.
    Busy(Vals),
    Done(Vals),
}

/// Contributions accumulated while evaluating a single file.
#[derive(Default)]
struct Added {
    fields: Gathered<(Val, Name), Field>,
    elements: Gathered<Val, Vals>,
    links: Gathered<Val, Link>,
    merged: Gathered<Val, Merged>,
    children: Gathered<(Val, Name), Only<Val>>,
    nested: Gathered<Val, First<(Val, Name)>>,
    parameter_links: BTreeMap<(FunctionId, u32), Vals>,
}

#[derive(Debug, Clone, Default)]
struct Results {
    first: Vec<Vals>,
    /// Shared tail for positions beyond the explicit results.
    rest: Vals,
}

impl Results {
    fn all(values: Vals) -> Self {
        Self {
            first: Vec::new(),
            rest: values,
        }
    }

    fn one(value: Vals) -> Self {
        Self {
            first: vec![value],
            rest: Vals::NOTHING,
        }
    }

    fn get(&self, position: usize) -> Vals {
        match self.first.get(position) {
            Some(value) => *value,
            None if position >= MAX_RESULTS => Vals::UNKNOWN,
            None => self.rest,
        }
    }

    fn join(&mut self, other: &Self) {
        let length = self.first.len().max(other.first.len());
        self.first.reserve_exact(length - self.first.len());
        for position in self.first.len()..length {
            self.first.push(self.get(position));
        }
        for (position, value) in self.first.iter_mut().enumerate() {
            value.join(other.get(position));
        }
        self.rest.join(other.rest);
    }
}

enum FoundField {
    In(Val),
    /// Multiple owners or a possible shadowing field.
    Several {
        owners: Vals,
        /// Values contributed by external owners.
        outside: Vals,
        is_open: bool,
    },
    Outside(Vals),
    Missing {
        /// A missing source or computed key may supply the field.
        is_open: bool,
    },
}

pub(crate) struct Eval<'p> {
    pub project: &'p Project,
    world: Seen<'p>,
    pub id: u32,
    pub file: &'p File,
    pub facts: &'p Facts,
    exprs: Vec<Slot>,
    locals: Vec<Slot>,
    /// Only calls with an explicit second result or a nonempty tail need an entry.
    /// The expression slot holds the first value and distinguishes incomplete calls.
    results: FxHashMap<ExprId, Results>,
    returns: Vec<Option<Box<[Vals]>>>,
    receivers: Vec<Slot>,
    /// Previous instance-to-class merges grouped by call site.
    merged: FxHashMap<ExprId, Vec<(Val, Val)>>,
    out: Added,
    depth: u32,
    work: usize,
}

#[derive(Clone, Copy)]
struct Arguments<'a> {
    values: &'a [Vals],
    /// Shared tail for variadic arguments.
    rest: Vals,
    /// Excludes implicit receivers. The final expression can supply multiple values.
    exprs: &'a [ExprId],
    /// Leading implicit arguments without expression IDs.
    receivers: usize,
}

impl Arguments<'_> {
    fn get(&self, position: usize) -> Vals {
        self.values.get(position).copied().unwrap_or(self.rest)
    }

    fn expr(&self, position: usize) -> Option<ExprId> {
        self.exprs
            .get(position.checked_sub(self.receivers)?)
            .copied()
    }

    fn skip(self, count: usize) -> Self {
        let receivers = self.receivers.saturating_sub(count);
        let skipped = count - (self.receivers - receivers);
        Self {
            values: self.values.get(count..).unwrap_or(&[]),
            exprs: self.exprs.get(skipped..).unwrap_or(&[]),
            receivers,
            ..self
        }
    }
}

impl<'p> Eval<'p> {
    pub(crate) fn new(project: &'p Project, id: u32, work: usize) -> Self {
        let file = &project.files[id as usize];
        let facts = &file.facts;
        let mut merged = FxHashMap::<_, Vec<_>>::default();
        let earlier = project.world.files.get(id as usize);
        for (table, one) in earlier.iter().flat_map(|results| &results.merged) {
            if let Some(class) = one.class {
                merged.entry(one.call).or_default().push((*table, class));
            }
        }
        Self {
            project,
            world: Seen::new(&project.world, id),
            id,
            file,
            facts,
            exprs: vec![Slot::New; facts.exprs.len()],
            locals: vec![Slot::New; facts.locals.len()],
            results: Default::default(),
            returns: vec![None; facts.functions.len()],
            receivers: vec![Slot::New; facts.functions.len()],
            merged,
            out: Added::default(),
            depth: 0,
            work,
        }
    }

    pub(crate) fn work(&self) -> usize {
        self.work
    }

    /// Returns this file's contributions, dependency marks and remaining work.
    pub(crate) fn run(mut self) -> (FileResults, FxHashSet<u64>, usize) {
        for id in 0..self.facts.exprs.len() as ExprId {
            self.eval(id);
        }
        for class in &self.facts.classes {
            let mut parents = Parents::NOTHING;
            for ty in &self.facts.type_lists[class.parents.range()] {
                parents.join(self.type_value(self.id, *ty, 0));
            }
            if class.value != NONE {
                parents.join(self.eval(class.value));
            }
            if !parents.is_empty() || parents.is_open {
                self.link(Val::class(class.name), parents, Vals::NOTHING, false);
            }
        }
        let locals = 0..self.facts.locals.len() as LocalId;
        let locals = locals.map(|id| self.local(id)).collect();
        let functions = 0..self.facts.functions.len() as FunctionId;
        let returns = functions.clone().map(|id| self.returns(id));
        let returns = returns.collect::<Vec<_>>();
        let receivers = functions.map(|id| self.receiver(id)).collect();
        let export = match returns[0].first() {
            Some(export) => self.escape(*export),
            None if self.facts.is_old_module => Vals::one(Val::globals(self.id)),
            None => Vals::NOTHING,
        };
        let module = export.single();
        for id in 0..self.facts.sets.len() as u32 {
            self.set(id, module);
        }
        let mut children = std::mem::take(&mut self.out.children);
        let mut held = Gathered::default();
        let mut global_fields = Gathered::default();
        let mut with_methods = Gathered::default();
        let fields = std::mem::take(&mut self.out.fields).list;
        for ((table, name), field) in &fields {
            let link = self.world.link(*table);
            for parent in link.iter().flat_map(|link| link.parents.list()) {
                children.add((*parent, *name), Only::One(*table));
            }
            let mut values = field.value;
            values.join(field.foreign);
            held.add(*table, values);
            if field.takes_self && *name != self.project.words.index {
                with_methods.add(*table, First(()));
            }
            if let Kind::Global(_, global) = table.kind() {
                global_fields.add((global, *name), Setters::one(self.id, self.file.is_test));
            }
        }
        let results = FileResults {
            fields,
            elements: self.out.elements.list,
            held: held.list,
            links: self.out.links.list,
            merged: self.out.merged.list,
            nested: self.out.nested.list,
            children: children.list,
            global_fields: global_fields.list,
            with_methods: with_methods.list,
            locals,
            returns,
            receivers,
            parameter_links: self.out.parameter_links.into_iter().collect(),
            export,
            is_spent: self.work == 0,
        };
        (results, self.world.into_marks(), self.work)
    }

    /// Find the owning file through any synthetic field identities.
    fn home(&self, table: Val) -> Option<u32> {
        let mut root = table;
        while let Kind::Nested = root.kind() {
            // Each parent has a smaller encoded nesting depth.
            root = self.world.nested(root)?.0;
        }
        match root.kind() {
            // A nested field can belong to an annotated class in another file.
            Kind::Class(name) if root != table => self.project.classes.get(&name)?.get(),
            Kind::Global(file, _) if root != table => Some(file),
            _ => root.home(),
        }
    }

    /// Delay unknowns until the second evaluation phase so cyclic values can converge.
    fn unknown(&self) -> Vals {
        match self.world.is_settled() {
            true => Vals::UNKNOWN,
            false => Vals::NOTHING,
        }
    }

    pub(crate) fn spend(&mut self, steps: usize) -> bool {
        self.work = self.work.saturating_sub(steps);
        self.work > 0
    }

    // Expressions

    pub(crate) fn eval(&mut self, id: ExprId) -> Vals {
        if let Expr::Local(local) = self.facts.exprs[id as usize] {
            // Read the current partial binding to handle `it = it or {}`.
            return self.local(local);
        }
        match self.exprs[id as usize] {
            Slot::Done(value) => return value,
            Slot::Busy(value) => return value,
            Slot::New => {}
        }
        if !self.spend(1) || self.depth >= MAX_DEPTH {
            return Vals::UNKNOWN;
        }
        self.exprs[id as usize] = Slot::Busy(Vals::NOTHING);
        self.depth += 1;
        let value = self.eval_new(id);
        self.depth -= 1;
        self.exprs[id as usize] = Slot::Done(value);
        value
    }

    fn eval_new(&mut self, id: ExprId) -> Vals {
        match self.facts.exprs[id as usize] {
            Expr::Unknown => Vals::UNKNOWN,
            Expr::Plain => Vals::NOTHING,
            Expr::Globals => Vals::one(Val::globals(self.id)),
            Expr::Text(_) | Expr::Ending(_) => Vals::one(Val::TEXT),
            Expr::Local(local) => self.local(local),
            Expr::Global(name) => self.global(name).1,
            Expr::Table(table) => {
                let class = self.facts.tables[table as usize].class;
                if class != NONE {
                    return Vals::one(Val::class(class));
                }
                let own = Val::table(self.id, table);
                let merged = self.world.merged(own).and_then(|merged| merged.class);
                Vals::one(merged.unwrap_or(own))
            }
            Expr::Function(function) => Vals::one(Val::function(self.id, function)),
            Expr::Field { base, name } => {
                let base = self.eval(base);
                self.field(base, name).1
            }
            Expr::Element { base, .. } => {
                let base = self.eval(base);
                self.element(base)
            }
            Expr::Call(call) => {
                let results = self.call(id, call);
                let first = results.get(0);
                if results.first.len() > 1 || results.rest != Vals::NOTHING {
                    self.results.insert(id, results);
                }
                first
            }
            Expr::Result { call, position } => {
                self.eval(call);
                match (self.results.get(&call), self.exprs[call as usize]) {
                    (Some(results), _) => results.get(position as usize),
                    (None, Slot::Done(first)) if position == 0 => first,
                    (None, Slot::Done(_)) if (position as usize) < MAX_RESULTS => Vals::NOTHING,
                    _ => Vals::UNKNOWN,
                }
            }
            Expr::Step { iterator, position } => self.step(iterator, position as usize),
            Expr::Either { one, other } => self.either(one, other),
            Expr::Typed(ty) => self.type_value(self.id, ty, 0),
            Expr::Parameter { callee, position } => {
                let Some(Kind::Function(file, id)) = self.eval(callee).single().map(Val::kind)
                else {
                    return self.field_parameter(callee, position).unwrap_or_default();
                };
                let facts = &self.project.files[file as usize].facts;
                let parameters = facts.functions[id as usize].parameters;
                let Some(&local) = facts.values[parameters.range()].get(position as usize) else {
                    return Vals::NOTHING;
                };
                let local = facts.locals[local as usize];
                match local.kind {
                    LocalKind::Parameter {
                        has_input_type: true,
                    } if local.ty != NONE => self.type_value(file, local.ty, 0),
                    _ => Vals::NOTHING,
                }
            }
            expr @ (Expr::ExpectedField { .. } | Expr::ExpectedElement(_)) => {
                if let Some((expected, name)) = self.field_expectation(expr) {
                    let element = matches!(expr, Expr::ExpectedElement(_));
                    return self
                        .nested_record(expected, name, element)
                        .map_or(Vals::NOTHING, Vals::one);
                }
                // Only project one explicit list type. Ordinary element lookup also
                // considers inferred fields and could include the literal itself.
                if let Expr::ExpectedElement(list) = expr
                    && let Expr::Table(table) = self.facts.exprs[list as usize]
                    && let expected = self.facts.tables[table as usize].expected
                    && matches!(
                        self.facts.exprs.get(expected as usize),
                        Some(Expr::Parameter { .. })
                    )
                    && let Some(Kind::Type(file, ty)) = self.eval(expected).single().map(Val::kind)
                    && let Type::Array(element) | Type::Values { value: element, .. } =
                        self.project.files[file as usize].facts.types[ty as usize]
                {
                    self.type_value(file, element, 0)
                } else {
                    Vals::NOTHING
                }
            }
        }
    }

    fn either(&mut self, one: ExprId, other: ExprId) -> Vals {
        let mut first = self.eval(one);
        let mut second = self.eval(other);
        if first.is_full() {
            return first;
        }
        if let Expr::Table(table) = self.facts.exprs[other as usize] {
            let is_unnamed = |value: &Val| matches!(value.kind(), Kind::Nested);
            if first.list().iter().all(is_unnamed) {
                // Replace the synthetic identity of `table.field` with its default table.
                first = Vals::NOTHING;
                second.has_default = true;
            } else if self.facts.tables[table as usize].is_empty {
                // An empty default contributes no fields to `given or {}`.
                return first;
            }
            if first.is_open {
                // A nonempty default describes the otherwise unknown fields.
                first.is_open = false;
                second.has_default = true;
            }
        }
        first.join(second);
        first
    }

    pub(crate) fn local(&mut self, id: LocalId) -> Vals {
        match self.locals[id as usize] {
            Slot::Done(value) => return value,
            Slot::Busy(mut value) => {
                value.join(self.world.local(id));
                return value;
            }
            Slot::New => {}
        }
        if self.depth >= MAX_DEPTH {
            return self.world.local(id);
        }
        self.locals[id as usize] = Slot::Busy(Vals::NOTHING);
        self.depth += 1;
        let value = self.local_new(id);
        self.depth -= 1;
        self.locals[id as usize] = Slot::Done(value);
        value
    }

    fn local_new(&mut self, id: LocalId) -> Vals {
        let local = self.facts.locals[id as usize];
        let own = Val::local(self.id, id);
        if local.ty != NONE {
            let value = self.type_value(self.id, local.ty, 0);
            if value != Vals::UNKNOWN {
                return value;
            }
        }
        let earlier = self.world.local(id);
        if earlier.is_full() {
            // Keep overflow sticky to prevent oscillation in later rounds.
            return earlier;
        }
        let is_given = matches!(
            local.kind,
            LocalKind::Parameter { .. } | LocalKind::Receiver
        );
        let mut out = match is_given {
            true => Vals::one(own),
            false => Vals::NOTHING,
        };
        let values = &self.facts.values[local.values.range()];
        for value in values {
            if !self.spend(1) {
                return Vals::UNKNOWN;
            }
            self.locals[id as usize] = Slot::Busy(out);
            out.join(self.eval(*value));
        }
        // Both branches supply the same annotated slot. Use its type for an
        // opaque initializer, but never discard a competing value or reassignment.
        if local.writes_back
            && self.world.is_complete()
            && let [read, fallback] = *values
            && self.eval(fallback) == Vals::UNKNOWN
            && let Expr::Field { base, name } = self.facts.exprs[read as usize]
            && let Some(owner) = self.eval(base).single()
            && self.is_certain(owner, name)
            && let Some(typed) = self.world.field(owner, name).and_then(|field| field.typed)
            && matches!(typed.single().map(Val::kind), Some(Kind::Class(_)))
        {
            return typed;
        }
        if out.is_empty() && out.is_open && values.len() == 1 {
            // A single unknown assignment still gives the local a consistent identity.
            return Vals::one(own);
        }
        out
    }

    pub(crate) fn global(&mut self, name: Name) -> (Meaning, Vals) {
        self.spend(1);
        let own = (Val::globals(self.id), name);
        let is_library = self.project.members.get(&(NONE, name)).copied();
        let setters = self.project.globals.get(&name).copied().unwrap_or_default();
        if self.world.field(own.0, own.1).is_some() {
            let (target, mut value) = self.found_field(own.0, name);
            // Tests may deliberately override globals. Elsewhere, multiple writers make
            // the target ambiguous unless all assignments are plain values.
            let is_hidden = self.facts.has_environment || self.facts.is_old_module;
            let is_only = setters.seen_from(false) == SetBy::One(self.id) || setters.is_plain;
            let is_own = is_hidden || self.file.is_test || self.world.is_complete() && is_only;
            if !is_own {
                value.is_open = true;
                return (Meaning::Open, value);
            }
            return (Meaning::Known(target), value);
        }
        if let Some(entry) = is_library {
            return (Meaning::Outside, Vals::one(Val::library(entry)));
        }
        match self.set_by(setters) {
            SetBy::Nobody => {
                let value = match self.facts.has_environment || self.facts.is_old_module {
                    true => Vals::UNKNOWN,
                    false => Vals::one(Val::global(self.id, name)),
                };
                match self.world.is_complete() {
                    true => (Meaning::Outside, value),
                    false => (Meaning::Open, value),
                }
            }
            SetBy::One(file) if !self.facts.has_environment => {
                let owner = Val::globals(file);
                match self.world.field(owner, name).is_some() {
                    true => {
                        let (target, value) = self.found_field(owner, name);
                        (Meaning::Known(target), value)
                    }
                    false => (Meaning::Open, self.unknown()),
                }
            }
            _ => (Meaning::Open, Vals::UNKNOWN),
        }
    }

    fn found_field(&mut self, owner: Val, name: Name) -> (Target, Vals) {
        let target = Target::Field(owner, name);
        let Some(field) = self.world.field(owner, name) else {
            return (target, self.unknown());
        };
        let mut value = field.value();
        if value.is_empty()
            && !value.is_full()
            && self.project.has_fields[name as usize]
            && let Some(nested) = Val::nested(owner, name)
        {
            self.out.nested.add(nested, First((owner, name)));
            value = Vals::one(nested);
        }
        value.is_open |= field.typed.is_none() && !self.world.is_complete();
        (self.follow(field.alias.unwrap_or(target)), value)
    }

    fn is_certain(&self, owner: Val, name: Name) -> bool {
        let field = self.world.field(owner, name);
        field.is_some_and(|field| {
            let (_, is_foreign, ..) = field.rank;
            let is_only = match self.set_by(field.setters) {
                SetBy::One(setter) => setter == self.id || !field.is_guessed,
                _ => false,
            };
            field.is_defined() && (!is_foreign || is_only)
        })
    }

    /// Incomplete projects and isolated tests cannot establish a unique external writer.
    fn set_by(&self, setters: Setters) -> SetBy {
        let is_open = |file: u32| {
            file != self.id
                && (!self.world.is_complete() || self.project.files[file as usize].is_alone)
        };
        match setters.seen_from(self.file.is_test) {
            SetBy::One(file) if is_open(file) => SetBy::Open,
            seen => seen,
        }
    }

    /// Bounds alias traversal so re-export cycles terminate.
    fn follow(&self, mut target: Target) -> Target {
        for _ in 0..8 {
            let Target::Field(owner, name) = target else {
                break;
            };
            let field = self.world.field(owner, name);
            match field.and_then(|field| field.alias) {
                Some(alias) => target = alias,
                None => break,
            }
        }
        target
    }

    /// A field can have useful values even when its reference stays open. A definite
    /// project link requires the matching owners to agree on one target after following
    /// aliases, with no competing external or unknown source.
    pub(crate) fn field(&mut self, base: Vals, name: Name) -> (Meaning, Vals) {
        let mut target = None;
        let mut is_certain = true;
        let mut is_outside = false;
        let mut is_missing = base.is_open;
        let mut value = Vals::NOTHING;
        for table in base.list() {
            match self.find(*table, name) {
                FoundField::In(owner) => {
                    let (found, held) = self.found_field(owner, name);
                    value.join(held);
                    is_certain &= target.is_none_or(|known| known == found);
                    is_certain &= self.is_certain(owner, name);
                    target = Some(found);
                }
                FoundField::Several {
                    owners,
                    outside,
                    is_open,
                } => {
                    for owner in owners.list() {
                        let (found, held) = self.found_field(*owner, name);
                        value.join(held);
                        target = Some(found);
                    }
                    value.join(outside);
                    value.is_open |= is_open || owners.is_open;
                    is_certain = false;
                }
                FoundField::Outside(held) => {
                    is_outside = true;
                    value.join(held);
                }
                FoundField::Missing { is_open } => {
                    is_missing |= is_open;
                    value.join(self.special_field(*table, name));
                }
            }
        }
        is_missing |= target.is_none() && base.has_default;
        if is_missing && (self.world.is_settled() || base.is_open) {
            value.is_open = true;
        }
        let meaning = match target {
            Some(target) if is_certain && !is_outside && !is_missing => Meaning::Known(target),
            None if is_outside && !is_missing => Meaning::Outside,
            _ => Meaning::Open,
        };
        (meaning, value)
    }

    fn special_field(&self, table: Val, name: Name) -> Vals {
        let Some(link) = self.world.link(table).filter(|link| link.is_class) else {
            return Vals::NOTHING;
        };
        if self.project.words.same_class.contains(&name) {
            return Vals::one(table);
        }
        match self.project.words.parent_class.contains(&name) {
            true => {
                let mut parents = Vals::NOTHING;
                parents.join(link.parents);
                parents
            }
            false => Vals::NOTHING,
        }
    }

    /// A class method may access a field defined only by a child or instance.
    fn find(&mut self, table: Val, name: Name) -> FoundField {
        let (found, tables) = self.find_above(table, name);
        if !matches!(found, FoundField::Missing { .. }) {
            return found;
        }
        for table in tables.iter().take(MAX_TABLES) {
            if let Some(only) = self.world.child(*table, name) {
                return match only.get().filter(|_| self.world.is_complete()) {
                    Some(child) => FoundField::In(child),
                    None => FoundField::Missing { is_open: true },
                };
            }
            if !matches!(table.kind(), Kind::Local(..)) {
                break;
            }
        }
        found
    }

    /// Searches all plausible parents, not just the first match. Returns the visited
    /// tables for the child lookup fallback.
    fn find_above(&mut self, table: Val, name: Name) -> (FoundField, SmallVec<[Val; 4]>) {
        let mut tables: SmallVec<[_; 4]> = smallvec![table];
        let mut root = table;
        let mut bases: &[Val] = &[];
        let mut owners = Vals::NOTHING;
        let mut outside = None::<Vals>;
        let mut is_open = !self.world.is_complete();
        // A possible shadowing assignment prevents a definitive parent link.
        let mut is_hidden = false;
        let mut computed_base = false;
        let mut index = 0;
        while let Some(table) = tables.get(index).copied() {
            index += 1;
            if index > MAX_TABLES || !self.spend(1) {
                is_open = true;
                is_hidden = true;
                break;
            }
            let special = match table.kind() {
                Kind::Local(file, local) => {
                    if let Some(receiver) = self.receiver_of(file, local) {
                        if index == 1 {
                            root = receiver.single().unwrap_or(table);
                        }
                        tables.extend_from_slice(receiver.list());
                        is_open |= receiver.is_open;
                        if !receiver.is_empty() {
                            continue;
                        }
                    }
                    None
                }
                Kind::External => Some(FoundField::Outside(Vals::one(Val::EXTERNAL))),
                Kind::Library(id) => Some(self.library_field(id, name)),
                Kind::Text => Some(self.library_field(self.project.string_library, name)),
                Kind::Function(..) => continue,
                Kind::Type(file, ty) => {
                    let facts = &self.project.files[file as usize].facts;
                    match facts.types[ty as usize] {
                        // Typed map keys do not have individual declarations.
                        Type::Array(value) | Type::Values { value, .. } => {
                            Some(FoundField::Outside(self.type_value(file, value, 0)))
                        }
                        Type::Function(_) => continue,
                        _ => None,
                    }
                }
                Kind::Global(_, global) if self.world.field(table, name).is_none() => {
                    let setters = self.world.global_field(global, name);
                    Some(match self.set_by(setters) {
                        SetBy::Nobody if self.world.is_complete() => {
                            FoundField::Outside(self.outside_field(table, name))
                        }
                        SetBy::Nobody => FoundField::Missing { is_open: true },
                        SetBy::One(file) => FoundField::In(Val::global(file, global)),
                        SetBy::Open => FoundField::Missing { is_open: true },
                    })
                }
                _ => None,
            };
            match special {
                Some(FoundField::In(owner)) => owners.add(owner),
                Some(FoundField::Outside(held)) => outside.get_or_insert_default().join(held),
                Some(_) => is_open = true,
                None if self.world.field(table, name).is_some() => owners.add(table),
                None => {
                    // An unobserved local assignment could shadow an inherited field.
                    is_hidden |= !self.world.is_complete();
                    if let Some(link) = self.world.link(table) {
                        self.spend(2 * link.parents.list().len());
                        for parent in link.parents.list() {
                            if !tables.contains(parent) {
                                tables.push(*parent);
                            }
                        }
                        is_open |= link.parents.is_open || link.is_computed;
                        let is_class = matches!(table.kind(), Kind::Class(_));
                        if table == root && is_class {
                            bases = link.parents.list();
                        }
                        let on_base = table != root && is_class;
                        computed_base |= link.is_computed && on_base;
                        is_hidden |=
                            link.is_computed && !on_base || link.parents.is_open && !link.is_class;
                    }
                    is_open |= matches!(table.kind(), Kind::Local(..) | Kind::Nested);
                }
            }
        }
        if computed_base {
            // Prefer a direct base's named method over computed keys on a sibling.
            // Competing definitions and writes on the receiver still count.
            let method = owners
                .single()
                .filter(|owner| matches!(owner.kind(), Kind::Class(_)) && bases.contains(owner))
                .and_then(|owner| self.world.field(owner, name));
            is_hidden |= !method.is_some_and(|field| field.takes_self && field.home_sets == 1);
        }
        if owners != Vals::NOTHING {
            // A class can inherit from both project and external parents.
            let is_outside = outside.is_some() && !matches!(root.kind(), Kind::Class(_));
            // Annotated fields apply to every subclass.
            let is_hidden = |owner| {
                let is_annotated =
                    self.world.is_complete() && self.annotated_field(owner, name).is_some();
                is_hidden && !is_annotated
            };
            let found = match owners.single() {
                Some(owner) if !is_outside && !is_hidden(owner) => FoundField::In(owner),
                _ => FoundField::Several {
                    owners,
                    outside: outside.unwrap_or_default(),
                    is_open: owners.list().iter().any(|owner| is_hidden(*owner)),
                },
            };
            return (found, tables);
        }
        let found = match outside {
            Some(held) if !is_hidden => FoundField::Outside(held),
            Some(_) => FoundField::Missing { is_open: true },
            None => FoundField::Missing { is_open },
        };
        (found, tables)
    }

    /// Project code may extend an external table, as in `function love.graphics.draw()`.
    fn outside_field(&mut self, table: Val, name: Name) -> Vals {
        if self.project.has_fields[name as usize]
            && let Some(nested) = Val::nested(table, name)
        {
            self.out.nested.add(nested, First((table, name)));
            return Vals::one(nested);
        }
        Vals::one(Val::EXTERNAL)
    }

    fn library_field(&mut self, id: u32, name: Name) -> FoundField {
        if let Some(member) = self.project.members.get(&(id, name)) {
            return FoundField::Outside(Vals::one(Val::library(*member)));
        }
        let table = self.project.library[id as usize].table;
        if table == NONE {
            return FoundField::Outside(Vals::one(Val::EXTERNAL));
        }
        // `function string.trim(text)`.
        let own = Val::global(self.id, table);
        if self.world.field(own, name).is_some() {
            return FoundField::In(own);
        }
        match self.set_by(self.world.global_field(table, name)) {
            SetBy::Nobody if self.world.is_complete() => {
                FoundField::Outside(Vals::one(Val::EXTERNAL))
            }
            SetBy::Nobody => FoundField::Missing { is_open: true },
            SetBy::One(file) => FoundField::In(Val::global(file, table)),
            SetBy::Open => FoundField::Missing { is_open: true },
        }
    }

    /// Candidate values of unnamed table elements.
    fn element(&mut self, base: Vals) -> Vals {
        let mut out = Vals::NOTHING;
        out.is_open = base.is_open;
        for table in base.list() {
            let mut tables = vec![*table];
            let mut found = Vals::NOTHING;
            let mut index = 0;
            while let Some(table) = tables.get(index).copied() {
                index += 1;
                if index > MAX_TABLES || !self.spend(1) {
                    found.is_open = true;
                    break;
                }
                match table.kind() {
                    Kind::External | Kind::Global(..) | Kind::Library(_) => {
                        found.join(Vals::one(Val::EXTERNAL));
                        continue;
                    }
                    Kind::Local(file, local) => {
                        if let Some(receiver) = self.receiver_of(file, local) {
                            tables.extend(receiver.list());
                        }
                    }
                    Kind::Type(file, ty) => {
                        let facts = &self.project.files[file as usize].facts;
                        if let Type::Array(value) | Type::Values { value, .. } =
                            facts.types[ty as usize]
                        {
                            let value = self.type_value(file, value, 0);
                            found.join(value);
                            continue;
                        }
                    }
                    _ => {}
                }
                for value in [self.world.elements(table), self.world.held(table)] {
                    found.join(value.unwrap_or_default());
                }
                if let Some(link) = self.world.link(table) {
                    let new = link.parents.list().iter();
                    let new = new.filter(|parent| !tables.contains(parent));
                    let new = new.copied().collect::<Vec<_>>();
                    tables.extend(new);
                }
            }
            if found.is_empty() {
                found.join(self.unknown());
            }
            found.is_open |= !self.world.is_complete();
            out.join(found);
        }
        if base.is_empty() {
            out.join(self.unknown());
        }
        out
    }

    /// Iterator result bound to one position in a generic `for`.
    fn step(&mut self, iterator: ExprId, position: usize) -> Vals {
        if let Expr::Call(call) = self.facts.exprs[iterator as usize] {
            let callee = self.eval(call.callee);
            let is_pairs = callee.list().iter().any(|callee| match callee.kind() {
                Kind::Library(id) => {
                    let known = self.project.library[id as usize].known;
                    matches!(known, Known::Pairs | Known::Next)
                }
                _ => false,
            });
            if is_pairs {
                if position == 0 {
                    return Vals::NOTHING;
                }
                let first = self.facts.values[call.arguments.range()].first();
                let table = first.map_or(Vals::NOTHING, |table| self.eval(*table));
                return self.element(table);
            }
        }
        let functions = self.eval(iterator);
        let mut out = Vals::NOTHING;
        out.is_open = functions.is_open;
        if functions.is_empty() {
            out.join(self.unknown());
        }
        for function in functions.list() {
            let value = match function.kind() {
                Kind::Function(file, function) => self.returned(file, function, position),
                Kind::Type(file, ty) => {
                    let facts = &self.project.files[file as usize].facts;
                    match facts.types[ty as usize] {
                        Type::Function(results) => {
                            let types = &facts.type_lists[results.range()];
                            match types.get(position) {
                                Some(ty) => self.type_value(file, *ty, 0),
                                None => Vals::NOTHING,
                            }
                        }
                        _ => Vals::UNKNOWN,
                    }
                }
                Kind::External | Kind::Text => Vals::one(Val::EXTERNAL),
                _ => self.unknown(),
            };
            out.join(value);
        }
        out
    }

    // Functions

    /// Call-independent result at one position, preferring explicit annotations.
    fn returned(&mut self, file: u32, function: FunctionId, position: usize) -> Vals {
        let facts = &self.project.files[file as usize].facts;
        let types = facts.functions[function as usize].types;
        if types.length > 0 {
            let types = &facts.type_lists[types.range()];
            return match types.get(position) {
                Some(ty) => self.type_value(file, *ty, 0),
                None => Vals::NOTHING,
            };
        }
        let results = Results {
            first: self.returns_of(file, function).into(),
            rest: Vals::NOTHING,
        };
        results.get(position)
    }

    fn returns_of(&mut self, file: u32, function: FunctionId) -> Box<[Vals]> {
        if file == self.id {
            return self.returns(function);
        }
        self.world.returns(file, function).into()
    }

    fn returns(&mut self, function: FunctionId) -> Box<[Vals]> {
        if let Some(returns) = &self.returns[function as usize] {
            return returns.clone();
        }
        let earlier = self.world.returns(self.id, function).into();
        if self.depth >= MAX_DEPTH {
            return earlier;
        }
        // Seed recursive calls before evaluating return expressions.
        self.returns[function as usize] = Some(earlier);
        self.depth += 1;
        let list = self.facts.functions[function as usize].returns;
        let mut out = Vec::new();
        let mut add = |position: usize, value: Vals| {
            if position < MAX_RESULTS {
                if out.len() <= position {
                    out.resize(position + 1, Vals::NOTHING);
                }
                out[position].join(value);
            }
        };
        let list = &self.facts.returns[list.range()];
        for (index, returned) in list.iter().enumerate() {
            let position = returned.position as usize;
            add(position, self.eval(returned.value));
            // Only the final expression expands to multiple results.
            let next = list.get(index + 1);
            if next.is_none_or(|next| next.position == 0) {
                let (more, rest) = self.more(returned.value);
                (position + 1..)
                    .zip(more)
                    .for_each(|(position, value)| add(position, *value));
                if rest != Vals::NOTHING {
                    (position + 1 + more.len()..MAX_RESULTS).for_each(|place| add(place, rest));
                }
            }
        }
        self.depth -= 1;
        let out = out.into_boxed_slice();
        self.returns[function as usize] = Some(out.clone());
        out
    }

    /// Additional results of a call or `...`, split into known positions and a shared tail.
    fn more(&self, value: ExprId) -> (&[Vals], Vals) {
        match self.facts.exprs[value as usize] {
            Expr::Unknown => (&[], Vals::UNKNOWN),
            Expr::Call(_) => match (self.results.get(&value), self.exprs[value as usize]) {
                (Some(results), _) => (results.first.get(1..).unwrap_or(&[]), results.rest),
                (None, Slot::New) => (&[], Vals::UNKNOWN),
                (None, Slot::Busy(_) | Slot::Done(_)) => (&[], Vals::NOTHING),
            },
            _ => (&[], Vals::NOTHING),
        }
    }

    fn receiver_of(&mut self, file: u32, local: LocalId) -> Option<Vals> {
        let known = &self.project.files[file as usize];
        let (function, position) = known.parameters[local as usize]?;
        if position != 0 || !known.facts.functions[function as usize].takes_self {
            return None;
        }
        if file == self.id {
            return Some(self.receiver(function));
        }
        let receiver = self.world.receiver(file, function);
        Some(receiver.unwrap_or(self.unknown()))
    }

    /// The table owning a method supplies its `self` receiver.
    fn receiver(&mut self, function: FunctionId) -> Vals {
        match self.receivers[function as usize] {
            Slot::Done(value) | Slot::Busy(value) => return value,
            Slot::New => {}
        }
        if self.depth >= MAX_DEPTH {
            let earlier = self.world.receiver(self.id, function);
            return earlier.unwrap_or(self.unknown());
        }
        let known = &self.facts.functions[function as usize];
        let mut value = Vals::NOTHING;
        if known.takes_self && known.owner != NONE && known.owner != GLOBALS {
            self.receivers[function as usize] = Slot::Busy(Vals::NOTHING);
            self.depth += 1;
            let owner = self.eval(known.owner);
            value = self.escape(owner);
            self.depth -= 1;
        }
        self.receivers[function as usize] = Slot::Done(value);
        value
    }

    /// Substitute the receiver for `self` before a value leaves its function.
    fn escape(&mut self, values: Vals) -> Vals {
        let mut out = values.emptied();
        for value in values.list() {
            let receiver = match value.kind() {
                Kind::Local(file, local) => self.receiver_of(file, local),
                _ => None,
            };
            match receiver {
                Some(receiver) if !receiver.is_empty() => out.join(receiver),
                _ => out.add(*value),
            }
        }
        out
    }

    // Calls

    /// Computed calls need a declared string map. Ordinary element lookup also
    /// collects inferred values and fields of unrelated names.
    fn field_parameter(&mut self, callee: ExprId, position: u32) -> Option<Vals> {
        if let Expr::Element { base, index } = self.facts.exprs[callee as usize] {
            let map = self.eval(base).single()?;
            let Kind::Type(file, ty) = map.kind() else {
                return None;
            };
            let facts = &self.project.files[file as usize].facts;
            let Type::Values {
                value,
                string_inputs,
            } = facts.types[ty as usize]
            else {
                return None;
            };
            let input = *facts.type_lists[string_inputs.range()].get(position as usize)?;
            if self.eval(callee).single()? != Val::typed(file, value)
                || self.world.elements(map).is_some()
                || self.world.held(map).is_some()
            {
                return None;
            }
            // Check the declaration, not just the value: string | integer also
            // evaluates to TEXT because the resolver drops fieldless scalars.
            let key = match self.facts.exprs[index as usize] {
                Expr::Local(local) => self
                    .facts
                    .types
                    .get(self.facts.locals[local as usize].ty as usize),
                Expr::Field { base, name } => {
                    let (_, field) = self.constructor_field(base, name, true)?;
                    let facts = &self.project.files[field.file as usize].facts;
                    facts.types.get(facts.sets[field.set as usize].ty as usize)
                }
                _ => None,
            };
            if key != Some(&Type::Text) {
                return None;
            }
            // For the same reason, do not flatten an input alias hiding a union.
            match facts.types[input as usize] {
                Type::Named { name, .. } => {
                    self.unique_class_file(name)?;
                }
                Type::Shape => {}
                _ => return None,
            }
            return Some(self.type_value(file, input, 0));
        }
        // Only a genuinely absent named key can use a class's index signature.
        let Expr::Field { base, name } = self.facts.exprs[callee as usize] else {
            return None;
        };
        let base = self.eval(base);
        let owner = self.escape(base).single()?;
        let Kind::Class(class) = owner.kind() else {
            return None;
        };
        let file = self.unique_class_file(class)?;
        let signatures = &self.project.field_parameters;
        let inputs = if let Some(inputs) = signatures.get(&(class, name)) {
            let field = self.annotated_field(owner, name)?;
            if field.home_sets != 1 || field.file != file {
                return None;
            }
            inputs.get()?
        } else {
            let inputs = signatures.get(&(class, NONE))?.get()?;
            if !matches!(
                self.find(owner, name),
                FoundField::Missing { is_open: false }
            ) {
                return None;
            }
            inputs
        };
        let facts = &self.project.files[file as usize].facts;
        let ty = *facts.type_lists[inputs.range()].get(position as usize)?;
        let expected = self.type_value(file, ty, 0);
        if let Some(Kind::Class(class)) = expected.single().map(Val::kind) {
            self.unique_class_file(class)?;
        }
        Some(expected)
    }

    fn call(&mut self, id: ExprId, call: Call) -> Results {
        let callee = self.eval(call.callee);
        let mut values = SmallVec::<[_; 2]>::new();
        let mut receiver = Vals::NOTHING;
        if let Expr::Field { base, .. } = self.facts.exprs[call.callee as usize] {
            receiver = self.eval(base);
        }
        if call.is_method {
            values.push(receiver);
        }
        let exprs = &self.facts.values[call.arguments.range()];
        for argument in exprs {
            values.push(self.eval(*argument));
        }
        let mut rest = Vals::NOTHING;
        if let Some(last) = exprs.last() {
            let (more, others) = self.more(*last);
            values.extend_from_slice(more);
            rest = others;
        }
        let arguments = Arguments {
            values: &values,
            rest,
            exprs,
            receivers: usize::from(call.is_method),
        };
        let mut out = Results::default();
        for function in callee.list() {
            let results = self.call_value(*function, id, call, arguments);
            out.join(&results);
        }
        // A Neovim copy or merge preserves a class only when every input table
        // has that class. Do not apply this to a project implementation.
        if callee.single() == Some(Val::EXTERNAL)
            && rest == Vals::NOTHING
            && let Some(Kind::Global(_, global)) = receiver.single().map(Val::kind)
            && self.project.text(global) == "vim"
            && let Expr::Field { name, .. } = self.facts.exprs[call.callee as usize]
            && self.world.global_field(global, name) == Setters::default()
        {
            let tables = match (self.project.text(name), values.as_slice()) {
                ("deepcopy", [_]) => values.as_slice(),
                ("tbl_extend" | "tbl_deep_extend", [mode, _, _, ..])
                    if mode.single() == Some(Val::TEXT) =>
                {
                    &values[1..]
                }
                _ => &[],
            };
            // Delay a missing input in `x = merge(copy(x), opts)` until the
            // initializer reaches x. Never discard an unknown or competing input.
            if !self.world.is_settled() && tables.contains(&Vals::NOTHING) {
                return Results::default();
            }
            if let [one, others @ ..] = tables
                && let Some(Kind::Class(class)) = one.single().map(Val::kind)
                && self.unique_class_file(class).is_some()
                && others.iter().all(|other| other == one)
            {
                return Results::one(*one);
            }
        }
        let is_known = !callee.is_empty() && !callee.is_open;
        let first = out.get(0);
        if !self.world.is_settled() {
            out.rest.is_open |= callee.is_open;
            return out;
        }
        let is_empty = first.is_open && first.is_empty();
        if !is_known || is_empty || first.list() == [Val::EXTERNAL] {
            let is_known = is_known && is_empty;
            if let Some(made) = self.make_by_name(id, call, receiver, arguments, is_known) {
                return Results::one(made);
            }
            if !is_known {
                out.join(&Results::all(Vals::UNKNOWN));
            }
        }
        out
    }

    /// Fallback models for conventional class, constructor and table-merge names.
    fn make_by_name(
        &mut self,
        id: ExprId,
        call: Call,
        receiver: Vals,
        arguments: Arguments<'_>,
        is_known: bool,
    ) -> Option<Vals> {
        let name = match self.facts.exprs[call.callee as usize] {
            Expr::Field { name, .. } | Expr::Global(name) => name,
            Expr::Local(local) => self.facts.locals[local as usize].name,
            _ => return None,
        };
        let is_table = |value: &&Val| {
            value.has_fields() && !matches!(value.kind(), Kind::Library(_) | Kind::Global(..))
        };
        if self.project.makes_class.contains(&name) && call.entity != NONE {
            // `class("Name", Parent)`, `Parent:extend()` or `class { .. }`.
            let made = Val::made(self.id, id);
            let mut parents = Parents::UNKNOWN;
            let all = arguments.values.iter().chain([&receiver]);
            for parent in all.flat_map(|values| values.list().iter().filter(is_table)) {
                parents.add(*parent);
            }
            self.link(made, parents, Vals::NOTHING, true);
            return Some(Vals::one(made));
        }
        if is_known {
            return None;
        }
        if self.project.adds_parent.contains(&name) {
            if let Some(table) = receiver.single() {
                let mut parents = Parents::NOTHING;
                let given = arguments.values.iter().skip(1);
                for parent in given.flat_map(|values| values.list().iter().filter(is_table)) {
                    parents.add(*parent);
                }
                if !parents.is_empty() && self.is_class(table) {
                    self.link(table, parents, Vals::NOTHING, false);
                    return Some(receiver);
                }
            }
            return None;
        }
        if self.project.makes_instance.contains(&name) {
            let class = receiver.single()?;
            return self.is_class(class).then_some(receiver);
        }
        if self.project.merges.contains(&name) {
            // The input tables approximate the merged result's fields.
            let mut out = Vals::NOTHING;
            let given = arguments.values.iter().flat_map(|values| values.list());
            given.filter(is_table).for_each(|table| out.add(*table));
            out.has_default = true;
            return (!out.is_empty()).then_some(out);
        }
        None
    }

    /// Methods and class factories provide evidence for constructor-style calls.
    fn is_class(&mut self, table: Val) -> bool {
        let mut table = table;
        if let Kind::Local(file, local) = table.kind()
            && let Some(receiver) = self.receiver_of(file, local)
        {
            match receiver.single() {
                Some(owner) => table = owner,
                None => return false,
            }
        }
        match table.kind() {
            Kind::Class(_) => true,
            Kind::Local(..) => self.world.has_methods(table),
            Kind::Table(..) | Kind::Made(..) | Kind::Nested | Kind::Global(..) => {
                self.world.has_methods(table)
                    || self.world.link(table).is_some_and(|link| link.is_class)
            }
            _ => false,
        }
    }

    /// Top-level and annotated classes keep a separate identity from factory-local tables.
    fn is_declared_class(&mut self, table: Val) -> bool {
        let is_top_level = match table.kind() {
            Kind::Table(file, id) => {
                let facts = &self.project.files[file as usize].facts;
                facts.tables[id as usize].is_top_level
            }
            Kind::Class(_) => true,
            _ => false,
        };
        is_top_level && self.is_class(table)
    }

    fn call_value(
        &mut self,
        callee: Val,
        id: ExprId,
        call: Call,
        arguments: Arguments<'_>,
    ) -> Results {
        // Nested `pcall` can recurse once per argument even in a flat syntax tree.
        if !self.spend(1 + arguments.values.len()) || self.depth >= MAX_DEPTH {
            return Results::all(Vals::UNKNOWN);
        }
        self.depth += 1;
        let results = self.known_call_value(callee, id, call, arguments);
        self.depth -= 1;
        results
    }

    fn known_call_value(
        &mut self,
        callee: Val,
        id: ExprId,
        call: Call,
        arguments: Arguments<'_>,
    ) -> Results {
        match callee.kind() {
            Kind::Function(file, function) => {
                self.call_function(file, function, id, call, arguments)
            }
            Kind::Library(entry) => self.call_library(entry, id, call, arguments),
            Kind::External | Kind::Global(..) => {
                let mut values = arguments.values.iter().flat_map(|values| values.list());
                // An external function may return one of the project's own arguments.
                match values.any(|value| value.has_fields() && *value != callee) {
                    true => Results::all(Vals::UNKNOWN),
                    false => Results::all(Vals::one(Val::EXTERNAL)),
                }
            }
            Kind::Type(file, ty) => {
                let facts = &self.project.files[file as usize].facts;
                match facts.types[ty as usize] {
                    Type::Function(results) => self.typed_results(file, results),
                    _ => Results::all(Vals::UNKNOWN),
                }
            }
            Kind::Text => Results::all(Vals::UNKNOWN),
            _ => self.call_table(callee, id, call, arguments),
        }
    }

    fn typed_results(&mut self, file: u32, results: List) -> Results {
        let facts = &self.project.files[file as usize].facts;
        let types = facts.type_lists[results.range()].iter().take(MAX_RESULTS);
        let types = types.map(|ty| self.type_value(file, *ty, 0));
        Results {
            first: types.collect(),
            rest: Vals::NOTHING,
        }
    }

    /// Follows `__call` before falling back to class construction.
    fn call_table(
        &mut self,
        table: Val,
        id: ExprId,
        call: Call,
        arguments: Arguments<'_>,
    ) -> Results {
        let mut metatables = self.world.link(table).map(|link| link.metatables);
        if let Kind::Local(file, local) = table.kind()
            && let Some(receiver) = self.receiver_of(file, local)
            && let Some(class) = receiver.single()
        {
            metatables = self.world.link(class).map(|link| link.metatables);
        }
        let mut out = None::<Results>;
        for metatable in metatables.unwrap_or_default().list() {
            let FoundField::In(owner) = self.find(*metatable, self.project.words.call) else {
                continue;
            };
            let (_, functions) = self.found_field(owner, self.project.words.call);
            if let Some(Kind::Function(file, function)) = functions.single().map(Val::kind) {
                let mut values = vec![Vals::one(table)];
                values.extend(arguments.values);
                let arguments = Arguments {
                    values: &values,
                    receivers: arguments.receivers + 1,
                    ..arguments
                };
                let results = self.call_function(file, function, id, call, arguments);
                match &mut out {
                    Some(out) => out.join(&results),
                    None => out = Some(results),
                }
            }
        }
        if let Some(out) = out {
            return out;
        }
        match self.is_class(table) {
            true => Results::one(Vals::one(table)),
            false => Results::all(self.unknown()),
        }
    }

    fn call_function(
        &mut self,
        file: u32,
        id: FunctionId,
        call_id: ExprId,
        call: Call,
        arguments: Arguments<'_>,
    ) -> Results {
        let facts = &self.project.files[file as usize].facts;
        let function = &facts.functions[id as usize];
        if let Some(earlier) = self.world.file(file) {
            let links = &earlier.parameter_links;
            let start = links.partition_point(|((other, _), _)| *other < id);
            for ((_, position), metatables) in links[start..]
                .iter()
                .take_while(|((other, _), _)| *other == id)
            {
                // Charge the same cost as an explicit `setmetatable` call.
                if !self.spend(10) {
                    return Results::all(Vals::UNKNOWN);
                }
                let mut child = arguments.get(*position as usize);
                if child.is_empty() && !child.is_open && call.entity != NONE {
                    child = Vals::one(Val::made(self.id, call_id));
                }
                let metatables = self.substitute(*metatables, file, id, call_id, NONE, arguments);
                self.set_metatable(child, metatables, call_id, call.is_top_level);
            }
        }
        if function.types.length > 0 {
            return self.annotated_results(file, id, arguments);
        }
        let mut returns = self.returns_of(file, id).into_vec();
        for value in &mut returns {
            *value = self.substitute(*value, file, id, call_id, call.entity, arguments);
        }
        Results {
            first: returns,
            rest: Vals::NOTHING,
        }
    }

    /// Instantiates annotated return types using the call's arguments.
    fn annotated_results(
        &mut self,
        file: u32,
        id: FunctionId,
        arguments: Arguments<'_>,
    ) -> Results {
        let facts = &self.project.files[file as usize].facts;
        let function = &facts.functions[id as usize];
        let parameters = &facts.values[function.parameters.range()];
        let types = facts.type_lists[function.types.range()]
            .iter()
            .take(MAX_RESULTS);
        let types = types.map(|ty| {
            let (name, is_list) = match facts.types[*ty as usize] {
                Type::Named { name, .. } if self.project.text(name) == "self" => {
                    return arguments.get(0);
                }
                Type::Parameter(name) | Type::Quoted(name) => (name, false),
                Type::Array(inner) | Type::Values { value: inner, .. } => {
                    match facts.types[inner as usize] {
                        Type::Parameter(name) => (name, true),
                        _ => return self.type_value(file, *ty, 0),
                    }
                }
                _ => return self.type_value(file, *ty, 0),
            };
            // Combine every argument that binds this type parameter.
            let mut out = None::<Vals>;
            for (position, parameter) in parameters.iter().enumerate().take(MAX_RESULTS) {
                let ty = facts.locals[*parameter as usize].ty;
                let given = match facts.types.get(ty as usize) {
                    Some(Type::Quoted(other)) if *other == name && !is_list => {
                        let expr = arguments.expr(position);
                        match expr.map(|expr| self.facts.exprs[expr as usize]) {
                            Some(Expr::Text(class))
                                if self.project.classes.contains_key(&class) =>
                            {
                                Vals::one(Val::class(class))
                            }
                            _ => Vals::UNKNOWN,
                        }
                    }
                    Some(Type::Parameter(other)) if *other == name && !is_list => {
                        arguments.get(position)
                    }
                    Some(Type::Array(inner) | Type::Values { value: inner, .. })
                        if facts.types[*inner as usize] == Type::Parameter(name) =>
                    {
                        let list = arguments.get(position);
                        match is_list {
                            true => list,
                            false => self.element(list),
                        }
                    }
                    _ => continue,
                };
                out.get_or_insert_default().join(given);
            }
            out.unwrap_or(Vals::UNKNOWN)
        });
        Results {
            first: types.collect(),
            rest: Vals::NOTHING,
        }
    }

    /// Substitutes actual arguments and gives fresh tables call-site identities.
    /// An unnamed result (`entity == NONE`) cannot acquire fields through a binding.
    fn substitute(
        &mut self,
        values: Vals,
        file: u32,
        function: FunctionId,
        call: ExprId,
        entity: u32,
        arguments: Arguments<'_>,
    ) -> Vals {
        let mut out = values.emptied();
        let made = Val::made(self.id, call);
        for value in values.list() {
            let is_new = match value.kind() {
                Kind::Local(home, local) if home == file => {
                    let parameters = &self.project.files[file as usize].parameters;
                    match parameters[local as usize] {
                        Some((other, position)) if other == function => {
                            let given = arguments.get(position as usize);
                            if !given.is_empty() || given.is_open {
                                out.join(given);
                            } else if entity != NONE {
                                out.add(made);
                            } else {
                                out.join(self.unknown());
                            }
                            continue;
                        }
                        _ => false,
                    }
                }
                Kind::Table(home, table) => {
                    let facts = &self.project.files[home as usize].facts;
                    !facts.tables[table as usize].is_top_level
                }
                Kind::Made(..) => *value != made,
                _ => false,
            };
            if !is_new || entity == NONE {
                out.add(*value);
                continue;
            }
            let mut parents = Parents::one(*value);
            if let Some(link) = self.world.link(*value) {
                let metatables = link.metatables;
                let given = self.substitute(metatables, file, function, call, NONE, arguments);
                if given != metatables {
                    parents.join(self.index_of(given).0);
                }
            }
            self.link(made, parents, Vals::NOTHING, false);
            out.add(made);
        }
        out
    }

    fn link<const COUNT: usize>(
        &mut self,
        child: Val,
        parents: ValList<COUNT>,
        metatables: Vals,
        is_class: bool,
    ) {
        let mut others: Parents = parents.emptied();
        for parent in parents.list().iter().filter(|parent| **parent != child) {
            others.add(*parent);
        }
        let link = Link {
            parents: others,
            metatables,
            is_class,
            ..Link::default()
        };
        self.out.links.add(child, link);
    }

    // Value inference can retain useful candidates after a removal or escape,
    // but they no longer establish which function is actually called.
    fn invalidate_dispatch(&mut self, table: Val) {
        self.out.links.add(
            table,
            Link {
                dynamic_metatable: true,
                ..Link::default()
            },
        );
    }

    /// Resolves `__index` delegates. The flag identifies a class acting as its own
    /// lookup table, as in `Class.__index = Class`.
    fn index_of(&mut self, metatables: Vals) -> (Vals, bool) {
        let mut out = metatables.emptied();
        let mut is_own = false;
        for metatable in metatables.list() {
            let mut owners = Vals::one(*metatable);
            if let Kind::Local(file, local) = metatable.kind()
                && let Some(receiver) = self.receiver_of(file, local)
            {
                owners = receiver;
            }
            let mut is_found = false;
            for owner in owners.list() {
                let Some(field) = self.world.field(*owner, self.project.words.index) else {
                    continue;
                };
                is_found = true;
                let value = field.value();
                for parent in value.list() {
                    match parent.kind() {
                        _ if parent == owner => {
                            out.add(*metatable);
                            is_own = true;
                        }
                        // Treat a class's `__index` function as delegation to the class.
                        Kind::Function(..) if self.is_class(*metatable) => {
                            out.add(*metatable);
                            is_own = true;
                        }
                        // A dynamic `__index` function can handle arbitrary keys.
                        Kind::Function(..) => out.is_open = true,
                        _ => out.add(*parent),
                    }
                }
                out.is_open |= value.is_open;
            }
            match is_found {
                true => {}
                false if self.is_class(*metatable) => {
                    out.add(*metatable);
                    is_own = true;
                }
                false => {
                    let is_unknown = matches!(metatable.kind(), Kind::Local(..) | Kind::Nested);
                    out.is_open |=
                        is_unknown && self.world.is_settled() || *metatable == Val::EXTERNAL;
                }
            }
        }
        (out, is_own)
    }

    fn set_metatable(
        &mut self,
        tables: Vals,
        metatables: Vals,
        call: ExprId,
        is_top_level: bool,
    ) -> Vals {
        let (parents, is_own) = self.index_of(metatables);
        // A shared top-level metatable can identify instances across calls.
        let is_top_level_table = |table: &Val| match table.kind() {
            Kind::Table(file, table) => {
                let facts = &self.project.files[file as usize].facts;
                facts.tables[table as usize].is_top_level
            }
            _ => false,
        };
        let shared = metatables.single().filter(is_top_level_table);
        let class = match (parents.single(), shared) {
            (Some(parent), _) if is_own => Some(parent),
            (Some(parent), Some(metatable)) => {
                // Distinct metatables can share `__index` but differ in other fields.
                self.link(metatable, parents, Vals::NOTHING, false);
                let children = &mut self.out.children;
                children.add((parent, NONE), Only::One(metatable));
                match self.world.child(parent, NONE) {
                    Some(Only::Many) => Some(metatable),
                    _ => Some(parent),
                }
            }
            _ => None,
        };
        for index in 0..self.merged.get(&call).map_or(0, Vec::len) {
            // Revisit prior merges here: this call may now identify a different class.
            let (table, earlier) = self.merged[&call][index];
            if tables.list().contains(&earlier) {
                self.out.merged.add(table, Merged { class, call });
            }
        }
        let mut out = tables.emptied();
        for table in tables.list() {
            if let Kind::Table(file, id) = table.kind()
                && file == self.id
                && !self.facts.tables[id as usize].is_top_level
                && let Some(class) = class
                && class != *table
                && !self.world.has_methods(*table)
                && self.world.field(*table, self.project.words.index).is_none()
            {
                // Instance fields share the class's identity.
                let earlier = self.world.merged(*table);
                if let Some(several) = earlier.filter(|earlier| earlier.class.is_none()) {
                    self.out.merged.add(*table, several);
                } else {
                    let class = Some(class);
                    self.out.merged.add(*table, Merged { class, call });
                }
                if earlier.is_none() {
                    out.add(class);
                    continue;
                }
            }
            if !is_top_level && self.is_declared_class(*table) {
                // Reclassify the instance, not the top-level class table.
                match parents.single().filter(|_| is_own) {
                    Some(class) => out.add(class),
                    None => out.add(*table),
                }
                continue;
            }
            if let Kind::Local(file, local) = table.kind()
                && file == self.id
                && let Some((function, position)) = self.file.parameters[local as usize]
            {
                let known = self.out.parameter_links.entry((function, position));
                known.or_default().join(metatables);
            }
            if table.has_fields() && !metatables.list().contains(table) {
                self.link(*table, parents, metatables, false);
                // `setmetatable(t, nil)` removes the metatable; `Vals` omits nil.
                if metatables.is_empty() {
                    self.invalidate_dispatch(*table);
                }
            } else if metatables.list().contains(table) {
                self.link(*table, Parents::NOTHING, metatables, false);
            }
            out.add(*table);
        }
        out
    }

    fn call_library(
        &mut self,
        entry: u32,
        id: ExprId,
        call: Call,
        arguments: Arguments<'_>,
    ) -> Results {
        let entry = self.project.library[entry as usize];
        match entry.known {
            Known::Assert => Results {
                first: arguments.values.to_vec(),
                rest: arguments.rest,
            },
            Known::Insert => {
                if let Some(last @ 1..) = arguments.exprs.len().checked_sub(1) {
                    let value = self.escape(arguments.get(last));
                    self.add_element(arguments.get(0), value);
                }
                Results::default()
            }
            Known::Next => {
                let value = self.element(arguments.get(0));
                Results {
                    first: vec![Vals::NOTHING, value],
                    rest: Vals::NOTHING,
                }
            }
            Known::Pairs => Results::all(Vals::UNKNOWN),
            Known::ProtectedCall => {
                let skipped = 1 + usize::from(entry.skips_handler);
                let mut out = Results::default();
                let function = arguments.get(0);
                let inner = Call {
                    is_method: false,
                    ..call
                };
                for function in function.list() {
                    out.join(&self.call_value(*function, id, inner, arguments.skip(skipped)));
                }
                if function.is_open || function.is_empty() {
                    out.join(&Results::all(self.unknown()));
                }
                out.first.insert(0, Vals::NOTHING);
                out
            }
            Known::RawGet => {
                let key = arguments.expr(1).map(|key| self.facts.exprs[key as usize]);
                Results::one(match key {
                    Some(Expr::Text(name)) if name != NONE => self.field(arguments.get(0), name).1,
                    _ => self.element(arguments.get(0)),
                })
            }
            Known::RawSet => {
                self.computed_write(arguments.get(0), false);
                self.call_value(Val::EXTERNAL, id, call, arguments)
            }
            Known::Remove | Known::Unpack => Results::all(self.element(arguments.get(0))),
            Known::Require => Results::one(self.required(self.id, arguments.expr(0)).1),
            Known::Metatable => {
                let mut out = Vals::NOTHING;
                for table in self.escape(arguments.get(0)).list() {
                    let link = self.world.link(*table);
                    // A fresh factory result shares its source table's metatable
                    // with other results. An escape can affect all of them.
                    if matches!(table.kind(), Kind::Made(..))
                        && let Some(parent) = link.and_then(|link| link.parents.single())
                        && let Some(meta) = self
                            .world
                            .link(parent)
                            .and_then(|link| link.metatables.single())
                    {
                        self.computed_write(Vals::one(meta), false);
                    }
                    match link.filter(|link| link.metatables != Vals::NOTHING) {
                        Some(link) => {
                            let metatables = self.escape(link.metatables);
                            // An exposed metatable can be changed via rawset or a dynamic key.
                            self.invalidate_dispatch(*table);
                            out.join(metatables);
                        }
                        None => out.join(self.unknown()),
                    }
                }
                Results::one(out)
            }
            Known::SetMetatable => {
                let (tables, metatables) = (arguments.get(0), arguments.get(1));
                Results::one(self.set_metatable(tables, metatables, id, call.is_top_level))
            }
            Known::Plain => Results::default(),
            Known::Text => Results::all(Vals::one(Val::TEXT)),
            Known::Other => self.call_value(Val::EXTERNAL, id, call, arguments),
        }
    }

    /// Resolve relative to the file containing the `require`, even for re-exports.
    pub(crate) fn required(&mut self, asking: u32, argument: Option<ExprId>) -> (Meaning, Vals) {
        let facts = &self.project.files[asking as usize].facts;
        let argument = argument.map(|argument| facts.exprs[argument as usize]);
        let Some(Expr::Text(name) | Expr::Ending(name)) = argument else {
            return (Meaning::Outside, Vals::UNKNOWN);
        };
        let modules = &self.project.modules;
        let name = self.project.text(name);
        if name.is_empty() {
            return (Meaning::Outside, Vals::UNKNOWN);
        }
        if !self.spend(modules.steps(asking, name)) {
            return (Meaning::Open, Vals::UNKNOWN);
        }
        let found = match argument {
            Some(Expr::Text(_)) => modules.find(asking, name),
            _ => modules.find_near(asking, name),
        };
        match found {
            Found::File(file) => {
                let results = self.world.file(file);
                let export = match self.project.files[file as usize].is_known {
                    true => results.map_or(Vals::NOTHING, |results| results.export),
                    false => Vals::UNKNOWN,
                };
                (Meaning::Known(Target::File(file)), export)
            }
            Found::Open => (Meaning::Open, Vals::UNKNOWN),
            Found::Outside => (Meaning::Outside, Vals::one(Val::EXTERNAL)),
        }
    }

    // Types

    fn type_value(&mut self, file: u32, ty: TypeId, depth: u32) -> Vals {
        if !self.spend(1) || depth > 20 {
            return Vals::UNKNOWN;
        }
        let facts = &self.project.files[file as usize].facts;
        match facts.types[ty as usize] {
            Type::Any | Type::Parameter(_) | Type::Quoted(_) => Vals::UNKNOWN,
            Type::Plain => Vals::NOTHING,
            Type::Text => Vals::one(Val::TEXT),
            Type::Named { name, .. } => {
                if self.project.classes.contains_key(&name) {
                    return Vals::one(Val::class(name));
                }
                if let Some(aliases) = self.project.aliases.get(&name) {
                    let mut out = Vals::NOTHING;
                    out.is_open = !self.project.is_known;
                    for (file, ty) in aliases {
                        out.join(self.type_value(*file, *ty, depth + 1));
                    }
                    return out;
                }
                match self.project.text(name) {
                    "self" => Vals::UNKNOWN,
                    _ if !self.project.is_known => Vals::UNKNOWN,
                    _ => Vals::one(Val::EXTERNAL),
                }
            }
            Type::Array(_) | Type::Values { .. } | Type::Function(_) | Type::Shape => {
                Vals::one(Val::typed(file, ty))
            }
            Type::OneOf(list) => {
                let mut out = Vals::NOTHING;
                for ty in &facts.type_lists[list.range()] {
                    out.join(self.type_value(file, *ty, depth + 1));
                }
                out
            }
        }
    }

    // Per-file contributions

    fn add_element(&mut self, tables: Vals, value: Vals) {
        for table in self.escape(tables).list() {
            if table.has_fields() {
                self.out.elements.add(*table, value);
            }
        }
    }

    // Even `mt[k] = nil` can remove a raw field. Only computed writes with
    // inferred values participate in ordinary inherited field lookup.
    fn computed_write(&mut self, tables: Vals, is_computed: bool) {
        for table in self.escape(tables).list() {
            if is_computed || matches!(table.kind(), Kind::Table(..)) {
                self.out.links.add(
                    *table,
                    Link {
                        is_computed,
                        dynamic_fields: true,
                        ..Link::default()
                    },
                );
            }
        }
    }

    fn set(&mut self, id: u32, export: Option<Val>) {
        let set = self.facts.sets[id as usize];
        let value_expr = self.facts.exprs[set.value as usize];
        let mut value = self.eval(set.value);
        value = self.escape(value);
        let mut typed = None;
        if set.ty != NONE {
            let known = self.type_value(self.id, set.ty, 0);
            if known != Vals::UNKNOWN {
                (value, typed) = (known, Some(known));
            }
        }
        let tables = self.eval(set.table);
        if set.name == NONE {
            if set.kind == SetKind::Rest {
                let (more, rest) = self.more(set.value);
                let mut all = rest;
                more.iter().for_each(|value| all.join(*value));
                value.join(self.escape(all));
            }
            if set.kind == SetKind::Computed {
                self.computed_write(tables, !value.is_empty());
            }
            return self.add_element(tables, value);
        }
        if set.name == self.project.words.includes {
            // `class { __includes = Parent }`.
            for table in self.escape(tables).list() {
                self.link(*table, value, Vals::NOTHING, false);
            }
        }
        let function = match value.single().map(Val::kind) {
            Some(Kind::Function(file, function)) => {
                Some(&self.project.files[file as usize].facts.functions[function as usize])
            }
            Some(Kind::Type(file, ty)) => {
                let facts = &self.project.files[file as usize].facts;
                let is_function = matches!(facts.types[ty as usize], Type::Function(_));
                is_function.then(|| &facts.functions[0])
            }
            _ => None,
        };
        let is_function = function.is_some();
        let takes_self = function.is_some_and(|function| function.takes_self);
        let table_expr = self.facts.exprs[set.table as usize];
        let expected = match table_expr {
            Expr::Table(id) if set.kind == SetKind::Key => self.facts.tables[id as usize].expected,
            _ => NONE,
        };
        // An untyped parameter still identifies a literal passed as an argument.
        let expectation = self.facts.exprs.get(expected as usize);
        let is_data_write = match set.kind {
            SetKind::Assigned | SetKind::Direct => matches!(table_expr, Expr::Local(_)),
            SetKind::Key => matches!(expectation, Some(Expr::Parameter { .. })),
            _ => false,
        };
        let source = expectation
            .filter(|expr| matches!(expr, Expr::Typed(_)) || self.eval(expected) != Vals::NOTHING);
        // A typed constructor initializes the declared field, not a same-named
        // field that supplied its value. Keep the literal's own key if uncertain.
        let alias = match source {
            None => match self.alias(value_expr, set.name, value, 0) {
                // In `{ f = f }`, only the value names the local function.
                Some(Target::Local(..)) if set.kind == SetKind::Key && is_function => None,
                // Neither `item.x = x` nor `send({ x = x })` names the field after the local.
                // Keep module exports, attached functions and aliases through `other.x`.
                Some(Target::Local(file, local))
                    if is_data_write
                        && !is_function
                        && file == self.id
                        && value_expr == Expr::Local(local)
                        && export.is_none_or(|owner| tables.single() != Some(owner)) =>
                {
                    None
                }
                alias => alias,
            },
            Some(expr) => self
                .constructor_field(expected, set.name, self.field_expectation(*expr).is_some())
                .map(|(owner, _)| Target::Field(owner, set.name)),
        };
        let mut targets = Vec::<(Val, bool)>::new();
        for table in self.escape(tables).list() {
            if !table.has_fields() {
                continue;
            }
            let table = match table.kind() {
                Kind::Library(entry) => {
                    let name = self.project.library[entry as usize].table;
                    if name == NONE {
                        continue;
                    }
                    Val::global(self.id, name)
                }
                _ => *table,
            };
            let owner = self.owner(table, id);
            let table = owner.unwrap_or(table);
            let home = self.home(table);
            let is_foreign = owner.is_some() || home.is_some_and(|home| home != self.id);
            match targets.iter_mut().find(|(known, _)| *known == table) {
                Some((_, known)) => *known &= is_foreign,
                None => targets.push((table, is_foreign)),
            }
        }
        let clarity = match targets.len() {
            0 | 1 => Clarity::Only,
            _ if targets.iter().any(|(_, is_foreign)| *is_foreign) => Clarity::Several,
            _ => Clarity::Shared,
        };
        let mut first = None;
        for (table, is_foreign) in targets {
            // A class and its instances share an identity. A typed slot in the
            // declaring file outranks ordinary writes, regardless of file order.
            let declares_slot = match table.kind() {
                Kind::Class(name) if set.ty != NONE => {
                    self.project.classes.get(&name) == Some(&Only::One(self.id))
                }
                _ => false,
            };
            // A declared method implements its slot. Assigning a callback to an
            // instance is only a write, even if its file sorts before the class.
            let rank = match set.kind {
                SetKind::Function => 0,
                SetKind::Annotated => 1,
                _ if is_function => 2,
                _ if declares_slot => 3,
                _ => 4,
            };
            let is_test = self.file.is_test;
            let field = Field {
                file: self.id,
                set: id,
                rank: (clarity, is_foreign, is_foreign && is_test, rank),
                value: if is_foreign { Vals::NOTHING } else { value },
                foreign: if is_foreign { value } else { Vals::NOTHING },
                typed,
                home_sets: u32::from(!is_foreign),
                typed_sets: u8::from(set.ty != NONE),
                setters: match is_foreign {
                    true => Setters::one(self.id, is_test),
                    false => Setters::default(),
                },
                is_guessed: matches!(table.kind(), Kind::Nested),
                is_function,
                takes_self,
                // A shared assignment gives every candidate owner the same field.
                alias: alias.or(first).filter(|_| !is_foreign),
            };
            if !is_foreign {
                first.get_or_insert(Target::Field(table, set.name));
            }
            self.out.fields.add((table, set.name), field);
        }
    }

    /// A write to an inherited field belongs to its unique parent unless it declares a new field.
    fn owner(&mut self, table: Val, set: u32) -> Option<Val> {
        let set = self.facts.sets[set as usize];
        let declares = match set.kind {
            SetKind::Function | SetKind::Annotated | SetKind::Declared => true,
            SetKind::Key => match self.facts.exprs[set.table as usize] {
                Expr::Table(table) => self.facts.tables[table as usize].is_top_level,
                _ => true,
            },
            _ => self.project.text(set.name).starts_with("__"),
        };
        if declares {
            return None;
        }
        let is_function = matches!(self.facts.exprs[set.value as usize], Expr::Function(_));
        let parents = self.world.link(table)?.parents;
        let mut owners = Vals::NOTHING;
        for parent in parents.list() {
            if let FoundField::In(owner) = self.find_above(*parent, set.name).0
                && owner != table
            {
                owners.add(owner);
            }
        }
        // A function assignment overrides an inherited method unless its field is annotated.
        let owner = owners.single()?;
        let is_own = is_function && self.annotated_field(owner, set.name).is_none();
        (!is_own).then_some(owner)
    }

    fn annotated_field(&self, owner: Val, name: Name) -> Option<&'p Field> {
        let field = self.world.field(owner, name)?;
        let facts = &self.project.files[field.file as usize].facts;
        (facts.sets[field.set as usize].kind == SetKind::Annotated).then_some(field)
    }

    fn unique_class_file(&self, class: Name) -> Option<u32> {
        if !self.world.is_complete() || self.project.aliases.contains_key(&class) {
            return None;
        }
        self.project.classes.get(&class)?.get()
    }

    /// Match literal functions to declared fields without aliasing their module symbols.
    pub(crate) fn implemented_fields(&mut self) -> FxHashMap<u32, Target> {
        let mut out = FxHashMap::default();
        let facts = self.facts;
        if facts.contracts.is_empty() || !self.spend(facts.sets.len()) {
            return out;
        }
        let mut tables = FxHashMap::default();
        for &(table, ty) in &facts.contracts {
            if let Some(owner) = self.type_value(self.id, ty, 0).single() {
                tables.insert(table, owner);
            }
        }
        // Lowering appends a key after its value, so parents precede children in reverse.
        for (id, set) in facts.sets.iter().enumerate().rev() {
            if set.kind != SetKind::Key || set.name == NONE || set.ty != NONE {
                continue;
            }
            let Some(&owner) = tables.get(&set.table) else {
                continue;
            };
            let Kind::Class(class) = owner.kind() else {
                continue;
            };
            let Some(field) = self.annotated_field(owner, set.name) else {
                continue;
            };
            if field.home_sets != 1 || self.unique_class_file(class) != Some(field.file) {
                continue;
            }
            let Some(ty) = field.typed.and_then(|ty| ty.single()) else {
                continue;
            };
            match (facts.exprs[set.value as usize], ty.kind()) {
                (Expr::Table(_), Kind::Class(_)) => {
                    tables.insert(set.value, ty);
                }
                // The linker checks that the exported field resolves to one function.
                // For `{ f = f }` the key implements the contract; the value stays local.
                (Expr::Function(_) | Expr::Local(_), Kind::Type(..)) if field.is_function => {
                    out.insert(id as u32, Target::Field(owner, set.name));
                }
                _ => {}
            }
        }
        out
    }

    /// A key and its nested literal must agree on the same field owner.
    fn constructor_slot(&mut self, expected: ExprId, name: Name) -> Option<(Val, &'p Field)> {
        let expr = self.facts.exprs.get(expected as usize)?;
        let expected = match *expr {
            // A local owning an indexed field may have an open annotation. Do not
            // fall back to the inferred initializer as an ordinary read would.
            Expr::Local(local) => {
                let ty = self.facts.locals[local as usize].ty;
                (ty != NONE).then(|| self.type_value(self.id, ty, 0))?
            }
            _ => self.eval(expected),
        };
        if let Some(owner) = expected.single() {
            Some((owner, self.world.field(owner, name)?))
        } else {
            // Only a closed argument union can select a field by key. Require one
            // direct declaration and rule out even inherited or untyped competitors.
            let is_argument = matches!(expr, Expr::Parameter { .. } | Expr::ExpectedElement(_));
            if !is_argument || expected.is_open {
                return None;
            }
            let mut matched = None;
            for &arm in expected.list() {
                let Kind::Class(class) = arm.kind() else {
                    return None;
                };
                let file = self.unique_class_file(class)?;
                if let Some(field) = self.world.field(arm, name) {
                    if matched.is_some() || field.file != file || field.home_sets != 1 {
                        return None;
                    }
                    matched = Some((arm, field));
                    continue;
                }
                let (found, tables) = self.find_above(arm, name);
                if !matches!(found, FoundField::Missing { is_open: false })
                    || tables
                        .iter()
                        .any(|&table| self.world.elements(table).is_some())
                {
                    return None;
                }
            }
            matched
        }
    }

    /// `key = { ... }`, `key = { { ... } }` and `out.key[1] = { ... }` project
    /// the same declaration, from the enclosing constructor or the target's base.
    fn field_expectation(&self, expr: Expr) -> Option<(ExprId, Name)> {
        let field = match expr {
            Expr::ExpectedElement(list) => match self.facts.exprs[list as usize] {
                Expr::Field { base, name } => return Some((base, name)),
                Expr::Table(table) => {
                    let expected = self.facts.tables[table as usize].expected;
                    *self.facts.exprs.get(expected as usize)?
                }
                _ => return None,
            },
            _ => expr,
        };
        let Expr::ExpectedField { table, name } = field else {
            return None;
        };
        let Expr::Table(id) = self.facts.exprs[table as usize] else {
            return None;
        };
        let parent = self.facts.tables[id as usize];
        // An `@class` literal declares its own keys, but its nested literals can
        // initialize declared fields. Never infer an owner from an untyped table.
        let owner = match parent.class {
            NONE => parent.expected,
            _ => table,
        };
        Some((owner, name))
    }

    /// Follow the exact default literal or a closed `T`, `T[]` or `T | T[]`.
    /// Never consult inferred elements: they can include the constructor itself.
    fn nested_record(&mut self, expected: ExprId, name: Name, element: bool) -> Option<Val> {
        let (_, field) = self.constructor_field(expected, name, true)?;
        let facts = &self.project.files[field.file as usize].facts;
        let set = facts.sets[field.set as usize];
        if set.kind == SetKind::Key {
            let Expr::Table(id) = facts.exprs[set.value as usize] else {
                return None;
            };
            let child = Val::table(field.file, id);
            return (!element && set.ty == NONE && field.value.single() == Some(child))
                .then_some(child);
        }
        let typed = field.typed?;
        if typed.is_open {
            return None;
        }
        let mut record = None;
        let mut item = None;
        for &arm in typed.list() {
            if let Kind::Type(file, ty) = arm.kind()
                && let Type::Array(inner) =
                    self.project.files[file as usize].facts.types[ty as usize]
            {
                if item.is_some() {
                    return None;
                }
                item = Some(self.type_value(file, inner, 0).single()?);
            } else if record.replace(arm).is_some() {
                return None;
            }
        }
        if record.is_some() && item.is_some() && record != item {
            return None;
        }
        let owner = if element { item? } else { record? };
        match owner.kind() {
            Kind::Class(_) => Some(owner),
            Kind::Type(file, ty)
                if self.project.files[file as usize].facts.types[ty as usize] == Type::Shape =>
            {
                Some(owner)
            }
            _ => None,
        }
    }

    /// Require a unique declaration at each step through a nested literal. Instance
    /// writes share the class's field identity but cannot establish a default.
    fn constructor_field(
        &mut self,
        expected: ExprId,
        name: Name,
        nested: bool,
    ) -> Option<(Val, &'p Field)> {
        let (owner, field) = self.constructor_slot(expected, name)?;
        let facts = &self.project.files[field.file as usize].facts;
        let set = facts.sets[field.set as usize];
        if set.kind == SetKind::Annotated {
            if nested {
                let file = match owner.kind() {
                    Kind::Class(class) => self.unique_class_file(class)?,
                    Kind::Type(file, _) => file,
                    _ => return None,
                };
                if field.file != file || field.typed_sets != 1 {
                    return None;
                }
            }
            return Some((owner, field));
        }
        if set.kind != SetKind::Key || field.home_sets != 1 || field.alias.is_some() {
            return None;
        }
        let Expr::Table(table) = facts.exprs[set.table as usize] else {
            return None;
        };
        match owner.kind() {
            Kind::Class(class)
                if facts.tables[table as usize].class == class
                    && self.unique_class_file(class) == Some(field.file) =>
            {
                if set.ty != NONE {
                    return (!nested && field.typed.is_some_and(|ty| !ty.is_open))
                        .then_some((owner, field));
                }
                // Only one annotated parameter class can start a default-table path.
                // A union arm selected by key alone is not evidence of ownership.
                if !matches!(self.facts.exprs[expected as usize], Expr::Parameter { .. })
                    || self.eval(expected).single() != Some(owner)
                    || !matches!(facts.exprs[set.value as usize], Expr::Table(_))
                {
                    return None;
                }
            }
            // Only nested_record projects concrete tables, never the caller's literal.
            Kind::Table(file, id) if file == field.file && id == table => {}
            _ => return None,
        };
        (field.setters == Setters::default() && self.world.elements(owner).is_none())
            .then_some((owner, field))
    }

    /// Recognizes same-name re-exports such as `{ name = name }` or `table.name = other.name`.
    fn alias(&mut self, value: Expr, name: Name, held: Vals, depth: u32) -> Option<Target> {
        let is_declaration = matches!(
            held.single()?.kind(),
            Kind::Function(..) | Kind::Table(..) | Kind::Made(..) | Kind::Class(_)
        );
        if !is_declaration || depth > 8 {
            return None;
        }
        match value {
            Expr::Local(id) => {
                let local = self.facts.locals[id as usize];
                if local.name != name || local.kind != LocalKind::Variable {
                    return None;
                }
                let [value] = self.facts.values[local.values.range()] else {
                    return None;
                };
                match self.facts.exprs[value as usize] {
                    Expr::Function(_) | Expr::Table(_) => Some(Target::Local(self.id, id)),
                    Expr::Call(call) => {
                        // `require` re-exports a value declared in another file.
                        let callee = self.eval(call.callee);
                        let is_required = callee.list().iter().any(|callee| match callee.kind() {
                            Kind::Library(id) => {
                                self.project.library[id as usize].known == Known::Require
                            }
                            _ => false,
                        });
                        (!is_required).then_some(Target::Local(self.id, id))
                    }
                    value => self.alias(value, name, held, depth + 1),
                }
            }
            Expr::Field { base, name: other } if other == name => {
                let base = self.eval(base);
                match self.field(base, name).0 {
                    Meaning::Known(target) => Some(target),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Returns the common assignment target and whether this occurrence defines it.
    pub(crate) fn set_meaning(&mut self, id: u32) -> (Meaning, bool) {
        let set = self.facts.sets[id as usize];
        let tables = self.eval(set.table);
        let tables = self.escape(tables);
        let mut target = None;
        for table in tables.list() {
            let table = match table.kind() {
                Kind::External | Kind::Text | Kind::Function(..) => continue,
                Kind::Library(entry) => {
                    Val::global(self.id, self.project.library[entry as usize].table)
                }
                _ => *table,
            };
            let owner = self.owner(table, id).unwrap_or(table);
            if !self.is_certain(owner, set.name) {
                return (Meaning::Open, false);
            }
            let found = self.follow(Target::Field(owner, set.name));
            if target.is_some_and(|known| known != found) {
                return (Meaning::Open, false);
            }
            target = Some(found);
        }
        let Some(target) = target else {
            let is_outside = tables.list() == [Val::EXTERNAL];
            return match is_outside {
                true => (Meaning::Outside, false),
                false => (Meaning::Open, false),
            };
        };
        let Target::Field(owner, name) = target else {
            return (Meaning::Known(target), false);
        };
        let Some(field) = self.world.field(owner, name) else {
            return (Meaning::Open, false);
        };
        let is_first = (field.file, field.set) == (self.id, id);
        // Some functions are declared once for each platform or version.
        let is_other = set.kind == SetKind::Function
            && owner.home().is_none_or(|home| home == self.id)
            && field.file == self.id;
        (Meaning::Known(target), is_first || is_other)
    }

    /// Identifies an overridden method only through a single parent.
    pub(crate) fn replaced(&mut self, owner: Val, name: Name) -> Option<Target> {
        let parents = self.world.link(owner)?.parents;
        let [parent] = parents.list() else {
            return None;
        };
        match self.find_above(*parent, name).0 {
            FoundField::In(other) if other != owner => {
                let is_function = self.world.field(other, name)?.is_function;
                is_function.then(|| self.follow(Target::Field(other, name)))
            }
            _ => None,
        }
    }
}
