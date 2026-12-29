//! Finds out what the expressions of one file can be.
//!
//! Nothing here depends on the order in which files are looked at: what other files say comes from
//! the [`World`](crate::world::World) of the round before, and so does what is asked while it is being found out.

use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};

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

/// How deep the search for a value goes. What is deeper has the value of the round before.
const MAX_DEPTH: u32 = 60;

/// How many tables are searched for a field.
const MAX_TABLES: usize = 40;

/// The most results of a call that are told apart.
const MAX_RESULTS: usize = crate::lower::MAX_RESULTS as usize;

/// What a name in the code means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Meaning {
    Known(Target),
    /// Something that the repository does not declare.
    Outside,
    Open,
}

/// The values of an expression or variable while they are being found out.
#[derive(Debug, Clone, Copy)]
enum Slot {
    New,
    /// With what is known so far.
    Busy(Vals),
    Done(Vals),
}

/// What the file adds to the next world, as it is found.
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

/// What a call returns.
#[derive(Debug, Clone, Default)]
struct Results {
    first: Vec<Vals>,
    /// All results after those.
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
        let joined = (0..length).map(|position| {
            let mut value = self.get(position);
            value.join(other.get(position));
            value
        });
        let joined = joined.collect();
        self.rest.join(other.rest);
        self.first = joined;
    }
}

/// Where a field was found.
enum FoundField {
    In(Val),
    /// Several tables have it, or something that is not known could have it too.
    Several {
        owners: Vals,
        /// What it holds if it is not from the repository.
        outside: Vals,
        is_open: bool,
    },
    /// The value is from outside of the repository, or a part of the standard library.
    Outside(Vals),
    Missing {
        /// Whether something that is not known could have it.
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
    /// The results of calls after the first one.
    results: FxHashMap<ExprId, Results>,
    returns: Vec<Option<Box<[Vals]>>>,
    receivers: Vec<Slot>,
    /// The tables that a call made instances in the round before, with their class.
    merged: FxHashMap<ExprId, Vec<(Val, Val)>>,
    out: Added,
    depth: u32,
    work: usize,
}

/// The arguments of a call, with the expressions behind them.
#[derive(Clone, Copy)]
struct Arguments<'a> {
    values: &'a [Vals],
    /// All arguments after those.
    rest: Vals,
    /// Parallel to the values after the receivers. The last one can stand for several values.
    exprs: &'a [ExprId],
    /// How many values come before those of the expressions.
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
    /// `work` is how many steps there are.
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

    /// Steps that are left.
    pub(crate) fn work(&self) -> usize {
        self.work
    }

    /// Goes through the whole file. Also returns marks of all that it looked at, and the steps that
    /// are left.
    pub(crate) fn run(mut self) -> (FileResults, FxHashSet<u64>, usize) {
        for id in 0..self.facts.exprs.len() as ExprId {
            self.eval(id);
        }
        for id in 0..self.facts.sets.len() as u32 {
            self.set(id);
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

    /// The file that a table belongs to, if it is only one.
    fn home(&self, table: Val) -> Option<u32> {
        let mut root = table;
        while let Kind::Nested = root.kind() {
            // Each one is inside of fewer others than the one before.
            root = self.world.nested(root)?.0;
        }
        match root.kind() {
            // A file can add fields to a class of another one without an annotation.
            Kind::Class(name) if root != table => self.project.classes.get(&name)?.get(),
            Kind::Global(file, _) if root != table => Some(file),
            _ => root.home(),
        }
    }

    /// What to say about something that is not in the world.
    fn unknown(&self) -> Vals {
        match self.world.is_settled() {
            true => Vals::UNKNOWN,
            false => Vals::NOTHING,
        }
    }

    /// Counts steps. Returns `false` when there are none left. Everything is unknown then.
    fn spend(&mut self, steps: usize) -> bool {
        self.work = self.work.saturating_sub(steps);
        self.work > 0
    }

    // Expressions

    pub(crate) fn eval(&mut self, id: ExprId) -> Vals {
        if let Expr::Local(local) = self.facts.exprs[id as usize] {
            // The variable knows what is known about it so far, as `it = it or {}` needs.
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
            Expr::Element(base) => {
                let base = self.eval(base);
                self.element(base)
            }
            Expr::Call(call) => {
                let results = self.call(id, call);
                let first = results.get(0);
                self.results.insert(id, results);
                first
            }
            Expr::Result { call, position } => {
                self.eval(call);
                match self.results.get(&call) {
                    Some(results) => results.get(position as usize),
                    None => Vals::UNKNOWN,
                }
            }
            Expr::Step { iterator, position } => self.step(iterator, position as usize),
            Expr::Either { one, other } => self.either(one, other),
            Expr::Typed(ty) => self.type_value(self.id, ty, 0),
        }
    }

    /// `one or other`.
    fn either(&mut self, one: ExprId, other: ExprId) -> Vals {
        let mut first = self.eval(one);
        let mut second = self.eval(other);
        if first.is_full() {
            return first;
        }
        if let Expr::Table(table) = self.facts.exprs[other as usize] {
            let is_unnamed = |value: &Val| matches!(value.kind(), Kind::Nested);
            if first.list().iter().all(is_unnamed) {
                // `table.field or {}` gives an unknown field a value.
                first = Vals::NOTHING;
                second.has_default = true;
            } else if self.facts.tables[table as usize].is_empty {
                // `given or {}` is `given` for all that can be said about fields.
                return first;
            }
            if first.is_open {
                // The table shows what the unknown value looks like.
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
            // With fewer values, the next round would find too many again.
            return earlier;
        }
        let is_given = matches!(local.kind, LocalKind::Parameter | LocalKind::Receiver);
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
        if out.is_empty() && out.is_open && values.len() == 1 {
            // Whatever it is, all places that use the variable mean the same.
            return Vals::one(own);
        }
        out
    }

    /// What a global variable means, and what it holds.
    pub(crate) fn global(&mut self, name: Name) -> (Meaning, Vals) {
        self.spend(1);
        let own = (Val::globals(self.id), name);
        let is_library = self.project.members.get(&(NONE, name)).copied();
        let setters = self.project.globals.get(&name).copied().unwrap_or_default();
        if self.world.field(own.0, own.1).is_some() {
            let (target, mut value) = self.found_field(own.0, name);
            // A test exchanges what others set. In other files, what others set can be meant as well,
            // unless it is only a number or text that they share.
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

    /// The target and value of a field that exists.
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

    /// What this file can say about something that others set. A file of which not everything is
    /// known could set it too.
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

    /// Follows a field that hands on another one.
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

    /// What a field means in one of these values, and what it holds.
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

    /// Fields that libraries add to a class.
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

    /// Searches a table and its parents for a field, and then its children and instances, because a
    /// class can use what those have.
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

    /// Searches a table and its parents for a field, and also returns those. A table can have several
    /// parents because it is not certain which one it has, so all of them count.
    fn find_above(&mut self, table: Val, name: Name) -> (FoundField, Vec<Val>) {
        let mut tables = vec![table];
        let mut owners = Vals::NOTHING;
        let mut outside = None::<Vals>;
        let mut is_open = !self.world.is_complete();
        // Whether something that is not known could have the field instead of a parent.
        let mut is_hidden = false;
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
                        tables.extend(receiver.list());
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
                        // A key of a map is not declared anywhere.
                        Type::Values(value) => {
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
                    // The table could have the field itself, and then it is not that of a parent.
                    is_hidden |= !self.world.is_complete();
                    if let Some(link) = self.world.link(table) {
                        self.spend(2 * link.parents.list().len());
                        for parent in link.parents.list() {
                            if !tables.contains(parent) {
                                tables.push(*parent);
                            }
                        }
                        is_open |= link.parents.is_open || link.is_computed;
                        is_hidden |= link.is_computed || link.parents.is_open && !link.is_class;
                    }
                    is_open |= matches!(table.kind(), Kind::Local(..) | Kind::Nested);
                }
            }
        }
        if owners != Vals::NOTHING {
            // A class has everything of its parents, also of those that are not here.
            let is_outside = outside.is_some() && !matches!(table.kind(), Kind::Class(_));
            // An annotation says that all children have the field.
            let is_hidden = |owner| {
                let is_annotated = self.world.is_complete() && self.is_annotated(owner, name);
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

    /// What a field holds that a table from outside of the repository has. The repository can add
    /// fields of its own to it, as `function love.graphics.draw()` does.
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

    /// The values that a table holds without a name.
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
                        if let Type::Values(value) = facts.types[ty as usize] {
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

    /// What a `for` gives to the variable at this position.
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

    /// What a function returns at a position, whoever calls it.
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
        // What the function returns when it calls itself.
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
            // The last value can stand for several.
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

    /// The results of a call or `...` after the first one, and all that come after those.
    fn more(&self, value: ExprId) -> (&[Vals], Vals) {
        match self.facts.exprs[value as usize] {
            Expr::Unknown => (&[], Vals::UNKNOWN),
            Expr::Call(_) => match (self.results.get(&value), self.exprs[value as usize]) {
                (Some(results), _) => (results.first.get(1..).unwrap_or(&[]), results.rest),
                // The call is what needs this value.
                (None, Slot::Busy(_)) => (&[], Vals::NOTHING),
                (None, _) => (&[], Vals::UNKNOWN),
            },
            _ => (&[], Vals::NOTHING),
        }
    }

    /// What `self` is, if the variable is one.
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

    /// The table that has a function as a field, which is what `self` is in it.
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

    /// Replaces `self` by what it is, for a value that leaves its function.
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

    fn call(&mut self, id: ExprId, call: Call) -> Results {
        let callee = self.eval(call.callee);
        let mut values = Vec::new();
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
            values.extend(more);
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
        let is_known = !callee.is_empty() && !callee.is_open;
        let first = out.get(0);
        if !self.world.is_settled() {
            out.rest.is_open |= callee.is_open;
            return out;
        }
        let is_empty = first.is_open && first.is_empty();
        if !is_known || is_empty || first.list() == [Val::EXTERNAL] {
            // If the function is known, then its result is not just what its name says.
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

    /// Results of functions that nothing is known about, by what libraries call them.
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
            // The tables show what the result looks like, as in `given or { .. }`.
            let mut out = Vals::NOTHING;
            let given = arguments.values.iter().flat_map(|values| values.list());
            given.filter(is_table).for_each(|table| out.add(*table));
            out.has_default = true;
            return (!out.is_empty()).then_some(out);
        }
        None
    }

    /// Whether a table looks like a class, so that a call of it makes an instance.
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

    /// Whether a table is a class that no function makes, so that a function only has instances.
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
        // `pcall(pcall, pcall, ..)` calls as often as it has arguments.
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
                // What goes out can come back.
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

    /// Calls a table, which its metatable has to allow. Nearly always this makes an instance.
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
                // As much as other calls of `setmetatable`.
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
        let returns = self.returns_of(file, id);
        let returns = returns
            .iter()
            .map(|value| self.substitute(*value, file, id, call_id, call.entity, arguments));
        Results {
            first: returns.collect(),
            rest: Vals::NOTHING,
        }
    }

    /// Results with annotated types, which can depend on the arguments.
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
                Type::Values(inner) => match facts.types[inner as usize] {
                    Type::Parameter(name) => (name, true),
                    _ => return self.type_value(file, *ty, 0),
                },
                _ => return self.type_value(file, *ty, 0),
            };
            // Everything that is given for the type parameter counts.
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
                    Some(Type::Values(inner))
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

    /// Replaces the parameters of a function by what a call gives, and the tables that it makes by
    /// new ones. `entity` is [`NONE`] if the result gets no name. Nothing can add fields to it then.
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
            is_computed: false,
        };
        self.out.links.add(child, link);
    }

    /// Where tables with this metatable find other fields. The flag says that the metatable is the
    /// class itself, as after `Class.__index = Class`.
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
                        // The function of a class looks into the class.
                        Kind::Function(..) if self.is_class(*metatable) => {
                            out.add(*metatable);
                            is_own = true;
                        }
                        // Any name can be the key.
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

    /// `setmetatable(tables, metatables)`. Returns the tables.
    fn set_metatable(
        &mut self,
        tables: Vals,
        metatables: Vals,
        call: ExprId,
        is_top_level: bool,
    ) -> Vals {
        let (parents, is_own) = self.index_of(metatables);
        // What is made by several calls with a metatable is of the same kind.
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
                // Several metatables can lead to one table, for things that differ in the rest.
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
            // Everything else sees only the class. This call can find out that there are others.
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
                // An instance: its fields belong to the class.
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
                // An instance of this class becomes one of another class.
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
            Known::Remove | Known::Unpack => Results::all(self.element(arguments.get(0))),
            Known::Require => Results::one(self.required(arguments.expr(0)).1),
            Known::Metatable => {
                let mut out = Vals::NOTHING;
                for table in self.escape(arguments.get(0)).list() {
                    let link = self.world.link(*table);
                    match link.filter(|link| link.metatables != Vals::NOTHING) {
                        Some(link) => {
                            let metatables = self.escape(link.metatables);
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

    /// The module that an argument of `require` names, and what it returns.
    pub(crate) fn required(&mut self, argument: Option<ExprId>) -> (Meaning, Vals) {
        let argument = argument.map(|argument| self.facts.exprs[argument as usize]);
        let Some(Expr::Text(name) | Expr::Ending(name)) = argument else {
            return (Meaning::Outside, Vals::UNKNOWN);
        };
        let modules = &self.project.modules;
        let name = self.project.text(name);
        if name.is_empty() {
            return (Meaning::Outside, Vals::UNKNOWN);
        }
        if !self.spend(modules.steps(self.id, name)) {
            return (Meaning::Open, Vals::UNKNOWN);
        }
        let found = match argument {
            Some(Expr::Text(_)) => modules.find(self.id, name),
            _ => modules.find_near(self.id, name),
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

    /// A value of an annotated type.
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
            Type::Values(_) | Type::Function(_) | Type::Shape => Vals::one(Val::typed(file, ty)),
            Type::OneOf(list) => {
                let mut out = Vals::NOTHING;
                for ty in &facts.type_lists[list.range()] {
                    out.join(self.type_value(file, *ty, depth + 1));
                }
                out
            }
        }
    }

    // What the file adds

    fn add_element(&mut self, tables: Vals, value: Vals) {
        for table in self.escape(tables).list() {
            if table.has_fields() {
                self.out.elements.add(*table, value);
            }
        }
    }

    fn set(&mut self, id: u32) {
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
            if set.kind == SetKind::Computed && !value.is_empty() {
                for table in self.escape(tables).list() {
                    let link = Link {
                        parents: Parents::NOTHING,
                        metatables: Vals::NOTHING,
                        is_class: false,
                        is_computed: true,
                    };
                    self.out.links.add(*table, link);
                }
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
        let alias = self.alias(value_expr, set.name, value, 0);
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
            let rank = match set.kind {
                SetKind::Function => 0,
                SetKind::Annotated => 1,
                _ if is_function => 1,
                _ => 2,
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
                setters: match is_foreign {
                    true => Setters::one(self.id, is_test),
                    false => Setters::default(),
                },
                is_guessed: matches!(table.kind(), Kind::Nested),
                is_function,
                takes_self,
                // If the table can be one of several, they all get the same field.
                alias: alias.or(first).filter(|_| !is_foreign),
            };
            if !is_foreign {
                first.get_or_insert(Target::Field(table, set.name));
            }
            self.out.fields.add((table, set.name), field);
        }
    }

    /// The parent that has the field which a set gives another value to, if the table itself does
    /// not declare it.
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
        // A function replaces that of a parent, unless an annotation says what the field is.
        let owner = owners.single()?;
        let is_own = is_function && !self.is_annotated(owner, set.name);
        (!is_own).then_some(owner)
    }

    fn is_annotated(&self, owner: Val, name: Name) -> bool {
        self.world.field(owner, name).is_some_and(|field| {
            let facts = &self.project.files[field.file as usize].facts;
            facts.sets[field.set as usize].kind == SetKind::Annotated
        })
    }

    /// What `{ name = name }` or `table.name = other.name` hands on.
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
                        // What another file returns is not declared here.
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

    /// What the place means that sets a field, and whether it declares it.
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

    /// Whether a function replaces one of a parent, and which one.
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
