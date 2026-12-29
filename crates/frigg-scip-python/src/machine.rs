//! Runs the programs of [`crate::code`] on types instead of values.
//!
//! A machine goes through the header or body of one scope and knows at every step what each variable
//! can hold there. Code outlines run in the rounds of [`crate::project`] and say what the scope hands
//! out. Whole code runs once more when a file is resolved, and leaves a [`Link`] for every name.
//!
//! The steps can come from a damaged state, so nothing here relies on them to fit together. What is
//! missing on the stack is unknown, and a branch that never started does not end.

use std::collections::BTreeMap;

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use crate::code::{
    Argument, ArgumentKind, At, Const, DisplayKind, FileCode, Flags, NONE, Op, ParameterKind,
    Place, Scope, ScopeKind, Test, VariableKind,
};
use crate::infer::{Found, Given, Infer, class_form};
use crate::modules::Resolved;
use crate::names::Name;
use crate::project::{Binding, Exported, File, Project};
use crate::types::{Atom, Form, List, ScopeId, Sources, Special, Target, Ty, Types, VariableId};
use crate::view::{Member, View};

/// How often code with loops runs until nothing changes any more.
const MAX_PASSES: usize = 5;

/// What a unit hands out for a place in the values of a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Write {
    pub slot: u32,
    pub binding: Binding,
    /// An annotation says it.
    pub is_declared: bool,
}

/// What one run in a round found.
#[derive(Debug, Default)]
pub(crate) struct Output {
    /// Sorted by slot. A program always writes the same ones.
    pub writes: Vec<Write>,
    pub reads: Vec<u32>,
    pub steps: u64,
    /// It took too many steps, so not all of this is known.
    pub is_cut: bool,
}

/// Where a name in the text leads.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Link {
    pub at: At,
    pub sources: Sources,
    /// It can mean something in the project that is not known.
    pub is_open: bool,
    /// It is the name of an argument.
    pub is_keyword: bool,
    /// What a variable holds after the assignment here.
    pub ty: Ty,
}

/// What running the whole code of a header or body says.
pub(crate) struct Links {
    pub links: Vec<Link>,
    /// The bases that the header of a class names.
    pub bases: Vec<Ty>,
}

/// What a variable holds, if it holds anything.
type Value = Option<Binding>;

/// The end of a branch.
struct End {
    /// The length of the log when it started.
    mark: usize,
    /// What it changed.
    changes: Vec<(u32, Value)>,
    is_dead: bool,
}

struct Split {
    start: usize,
    ends: Vec<End>,
    /// The branch that has not ended yet.
    open: Option<(usize, bool)>,
    /// For `try`, where its part of the history starts.
    history: Option<usize>,
    /// The jumps out of it to a loop around it.
    jumps: Jumps,
}

struct Loop {
    start: usize,
    number: u32,
    is_endless: bool,
    was_dead: bool,
    /// How many places leave it, only by `break` if it is endless.
    count: usize,
    /// What the variables hold there that it changes, and in how many of these places it did.
    ends: BTreeMap<u32, (Value, usize)>,
}

/// The code after `finally`.
struct Ending {
    /// The length of the log when it started.
    mark: usize,
    /// What the code before it changed, if it came to its end.
    normal: Vec<(u32, Value)>,
    was_dead: bool,
    /// `break` and `continue` in the code before it, which run it as well.
    jumps: Jumps,
}

#[derive(Clone, Copy, Default)]
struct Jumps {
    breaks: bool,
    continues: bool,
}

enum Frame {
    Split(Split),
    Finally(Ending),
    Loop(Loop),
}

pub(crate) struct Machine<'v, 'p, 'c> {
    infer: Infer<'v, 'p>,
    file: &'p File,
    code: &'c FileCode,
    names: &'c [Name],
    id: ScopeId,
    scope: &'c Scope,
    /// The class around the code.
    class: Option<ScopeId>,

    stack: Vec<Ty>,
    values: Vec<Value>,
    /// What variables held before each change, to go back to the start of a branch.
    log: Vec<(u32, Value)>,
    /// What variables got while a `try` is open.
    history: Vec<(u32, Value)>,
    tries: u32,
    frames: Vec<Frame>,
    /// The places of loops in the frames.
    loops: Vec<usize>,
    /// Nothing gets to this place.
    is_dead: bool,
    /// Types of variables from annotations in the code.
    declared: FxHashMap<u32, Ty>,
    /// What variables can hold when a loop starts again, by its number.
    heads: BTreeMap<(u32, u32), Value>,
    next_heads: BTreeMap<(u32, u32), Value>,

    returns: Ty,
    yields: Ty,
    is_abstract: bool,
    decorated: Ty,
    bases: Vec<Ty>,
    metaclass: Ty,
    /// The class or function that is about to be bound to a variable of another scope.
    defined: Option<ScopeId>,
    writes: BTreeMap<u32, Write>,
    links: Vec<Link>,
}

impl<'v, 'p: 'c, 'c> Machine<'v, 'p, 'c> {
    pub(crate) fn for_outline(view: &'v View<'p>, id: ScopeId) -> Self {
        let file = view.project.file(id);
        let scope = view.project.scope(id);
        Self::for_code(view, file, (&file.code, &file.names), id, scope)
    }

    /// A machine for a scope in the whole code of a file.
    pub(crate) fn for_code(
        view: &'v View<'p>,
        file: &'p File,
        (code, names): (&'c FileCode, &'c [Name]),
        id: ScopeId,
        scope: &'c Scope,
    ) -> Self {
        Self {
            infer: Infer { view },
            file,
            code,
            names,
            id,
            scope,
            class: None,
            stack: Vec::new(),
            values: Vec::new(),
            log: Vec::new(),
            history: Vec::new(),
            tries: 0,
            frames: Vec::new(),
            loops: Vec::new(),
            is_dead: false,
            declared: FxHashMap::default(),
            heads: BTreeMap::new(),
            next_heads: BTreeMap::new(),
            returns: Ty::NEVER,
            yields: Ty::NEVER,
            is_abstract: false,
            decorated: Ty::NEVER,
            bases: Vec::new(),
            metaclass: Ty::NEVER,
            defined: None,
            writes: BTreeMap::new(),
            links: Vec::new(),
        }
    }

    pub(crate) fn run(mut self, is_header: bool) -> Output {
        self.go(is_header);
        let (reads, steps, is_cut) = self.infer.view.take_reads();
        Output {
            writes: self.writes.into_values().collect(),
            reads,
            steps,
            is_cut,
        }
    }

    /// The links of the names in the header or body.
    pub(crate) fn links(mut self, is_header: bool) -> Links {
        self.go(is_header);
        Links {
            links: self.links,
            bases: self.bases,
        }
    }

    fn go(&mut self, is_header: bool) {
        self.class = self.class_around(is_header);
        let program = match is_header {
            true => &self.scope.header,
            false => &self.scope.body,
        };
        for pass in 1..=MAX_PASSES {
            // Setting everything up takes time as well.
            let size = 8 * self.scope.parameters.len() + self.scope.variables.len() / 4;
            _ = self.infer.spend(size);
            self.start(is_header);
            for op in program {
                if !self.infer.spend(1) {
                    break;
                }
                self.step(*op);
            }
            if self.next_heads == self.heads || self.is_exhausted() {
                break;
            }
            let mut next = std::mem::take(&mut self.next_heads);
            if pass + 1 == MAX_PASSES {
                // This has no end.
                for binding in next.values_mut().flatten() {
                    binding.ty = self.join(binding.ty, Ty::UNKNOWN);
                }
            }
            self.heads = next;
        }
        self.finish(is_header);
    }

    /// Everything as it is before the first step.
    fn start(&mut self, is_header: bool) {
        self.stack.clear();
        self.values.clear();
        self.values.resize(self.scope.variables.len(), None);
        self.log.clear();
        self.history.clear();
        self.tries = 0;
        self.frames.clear();
        self.loops.clear();
        self.is_dead = false;
        self.declared.clear();
        self.next_heads.clear();
        self.returns = Ty::NEVER;
        self.yields = Ty::NEVER;
        self.is_abstract = false;
        self.decorated = self.one(Atom::Function(self.id, Ty::NEVER));
        self.bases.clear();
        self.metaclass = Ty::NEVER;
        self.defined = None;
        self.writes.clear();
        self.links.clear();
        if is_header {
            return;
        }
        for (number, parameter) in self.scope.parameters.iter().enumerate() {
            let binding = self.infer.parameter(self.id, number as u32);
            if parameter.has_type {
                self.declared.insert(number as u32, binding.ty);
            }
            if let Some(value) = self.values.get_mut(number) {
                *value = Some(binding);
            }
        }
    }

    fn finish(&mut self, is_header: bool) {
        let project = self.project();
        let write = |ty| Binding {
            ty,
            sources: Sources::EMPTY,
        };
        let flags = self.scope.flags;
        match (self.scope.kind, is_header) {
            (ScopeKind::Class, true) => {
                let bases = self.one(Atom::Tuple(self.types().list(&self.bases)));
                self.write(Some(project.result_slot(self.id)), write(bases), false);
                let metaclass = write(self.metaclass);
                self.write(Some(project.value_slot(self.id)), metaclass, false);
            }
            (ScopeKind::Module | ScopeKind::Class, false) => self.keep_last(),
            (ScopeKind::Function, true) if flags.has(Flags::DECORATED) => {
                let decorated = write(self.decorated);
                self.write(Some(project.value_slot(self.id)), decorated, false);
            }
            (ScopeKind::Function | ScopeKind::Lambda, false) if !flags.has(Flags::TYPED_RESULT) => {
                let result = write(self.result());
                self.write(Some(project.result_slot(self.id)), result, false);
            }
            _ => {}
        }
    }

    /// Others only see what the variables of a module or class hold at the end of its code.
    fn keep_last(&mut self) {
        if self.is_dead || self.is_exhausted() {
            return;
        }
        for variable in 0..self.values.len() as u32 {
            // Without a value, `del` took it away.
            let deleted = Binding {
                ty: Ty::NEVER,
                sources: Sources::ABSENT,
            };
            let last = self.held(variable).unwrap_or(deleted);
            if let Some(slot) = self.shared_slot(variable)
                && let Some(write) = self.writes.get_mut(&slot)
                && !write.is_declared
            {
                write.binding = last;
            }
        }
    }

    /// What the body of a function returns.
    fn result(&mut self) -> Ty {
        let flags = self.scope.flags;
        if flags.has(Flags::ABSTRACT) || self.is_exhausted() {
            return Ty::UNKNOWN;
        }
        let known = self.infer.known();
        let mut returns = self.returns;
        if flags.has(Flags::GENERATOR) {
            if returns == Ty::NEVER {
                returns = Ty::NONE;
            }
            return match flags.has(Flags::ASYNC) {
                true => {
                    let parts = [self.yields, Ty::UNKNOWN];
                    self.infer.instance(known.async_generator, &parts)
                }
                false => {
                    let parts = [self.yields, Ty::UNKNOWN, returns];
                    self.infer.instance(known.generator, &parts)
                }
            };
        }
        if !self.is_dead {
            returns = self.join(returns, Ty::NONE);
        }
        // A subclass knows better.
        if self.is_abstract && matches!(returns, Ty::NEVER | Ty::NONE) {
            return Ty::UNKNOWN;
        }
        returns
    }

    // Short names.

    fn project(&self) -> &'p Project {
        self.infer.view.project
    }

    fn types(&self) -> &'p Types {
        &self.infer.view.project.types
    }

    fn one(&self, atom: Atom) -> Ty {
        self.types().one(atom)
    }

    fn join(&self, one: Ty, other: Ty) -> Ty {
        self.infer.join(one, other)
    }

    fn name(&self, number: u32) -> Name {
        self.names
            .get(number as usize)
            .copied()
            .unwrap_or(Name::none())
    }

    /// A scope of this file.
    fn scope_id(&self, number: u32) -> Option<ScopeId> {
        let count = self.file.code.scopes.len() as u32;
        (number < count).then(|| ScopeId(self.file.first + number))
    }

    fn class_around(&self, is_header: bool) -> Option<ScopeId> {
        let project = self.project();
        let mut id = match is_header {
            true => project.parent(self.id)?,
            false => self.id,
        };
        while project.scope(id).kind != ScopeKind::Class {
            if !self.infer.spend(1) {
                return None;
            }
            id = project.parent(id)?;
        }
        Some(id)
    }

    fn is_exhausted(&self) -> bool {
        !self.infer.spend(0)
    }

    // Variables.

    fn is_named(&self, variable: u32) -> bool {
        let variable = self.scope.variables.get(variable as usize);
        variable.is_some_and(|variable| variable.kind != VariableKind::Hidden)
    }

    /// What a variable holds after two ways to the same place.
    fn join_values(&self, variable: u32, one: Value, other: Value) -> Value {
        match (one, other) {
            (Some(one), Some(other)) => Some(self.join_bindings(one, other)),
            // What is known about an attribute has to hold on all ways.
            _ if !self.is_named(variable) => None,
            (Some(only), None) | (None, Some(only)) => Some(match self.scope.kind {
                ScopeKind::Module | ScopeKind::Class => Binding {
                    sources: self.types().join_sources(only.sources, Sources::ABSENT),
                    ..only
                },
                _ => only,
            }),
            (None, None) => None,
        }
    }

    fn join_bindings(&self, one: Binding, other: Binding) -> Binding {
        Binding {
            ty: self.join(one.ty, other.ty),
            sources: self.types().join_sources(one.sources, other.sources),
        }
    }

    fn set(&mut self, variable: u32, value: Value) {
        if self.is_exhausted() {
            return;
        }
        if let Some(place) = self.values.get_mut(variable as usize) {
            let old = std::mem::replace(place, value);
            self.log.push((variable, old));
            if self.tries > 0 {
                self.history.push((variable, value));
            }
        }
    }

    fn held(&self, variable: u32) -> Value {
        self.values.get(variable as usize).copied().flatten()
    }

    /// The variables that changed since a place in the log.
    fn changes(&self, mark: usize) -> Vec<(u32, Value)> {
        let log = self.log.get(mark..).unwrap_or(&[]);
        if !self.infer.spend(log.len()) {
            return Vec::new();
        }
        let mut variables = log
            .iter()
            .map(|(variable, _)| *variable)
            .collect::<Vec<_>>();
        variables.sort_unstable();
        variables.dedup();
        let values = variables.into_iter();
        values
            .map(|variable| (variable, self.held(variable)))
            .collect()
    }

    fn go_back(&mut self, mark: usize) {
        while self.log.len() > mark
            && let Some((variable, old)) = self.log.pop()
        {
            self.values[variable as usize] = old;
        }
    }

    /// Adds possibilities to variables. The list is sorted by variable.
    fn join_all_into(&mut self, all: &[(u32, Value)]) {
        for group in all.chunk_by(|one, other| one.0 == other.0) {
            let variable = group[0].0;
            let mut value = self.held(variable);
            for (_, other) in group {
                value = self.join_values(variable, value, *other);
            }
            self.set(variable, value);
        }
    }

    // Branches.

    fn then(&mut self) {
        let (mark, is_dead) = (self.log.len(), self.is_dead);
        if let Some(Frame::Split(split)) = self.frames.last_mut() {
            split.open = Some((mark, is_dead));
        }
    }

    fn branch(&mut self) {
        let Some(Frame::Split(split)) = self.frames.last_mut() else {
            return;
        };
        let Some((mark, was_dead)) = split.open.take() else {
            return;
        };
        let end = End {
            mark,
            changes: self.changes(mark),
            is_dead: self.is_dead,
        };
        self.go_back(mark);
        self.is_dead = was_dead;
        if let Some(Frame::Split(split)) = self.frames.last_mut() {
            split.ends.push(end);
        }
    }

    /// Goes on with what variables can hold after an exception anywhere in a `try`.
    fn except(&mut self) {
        let Some(Frame::Split(Split {
            history: Some(start),
            ..
        })) = self.frames.last()
        else {
            return;
        };
        let start = *start;
        self.branch();
        self.tries = self.tries.saturating_sub(1);
        let mut all = self.history.get(start..).unwrap_or(&[]).to_vec();
        if !self.infer.spend(all.len()) {
            return;
        }
        all.sort_by_key(|(variable, _)| *variable);
        self.join_all_into(&all);
        if self.tries == 0 {
            self.history.clear();
        }
    }

    /// Goes on with what variables can hold wherever the code before `finally` ends.
    fn finally(&mut self) {
        let Some(Frame::Split(split)) = self.frames.last() else {
            return;
        };
        let (Some(start), Some((mark, was_dead))) = (split.history, split.open) else {
            return;
        };
        let jumps = split.jumps;
        self.frames.pop();
        self.tries = self.tries.saturating_sub(1);
        let normal = self.changes(mark);
        let mut all = self.history.get(start..).unwrap_or(&[]).to_vec();
        if !self.infer.spend(all.len() + normal.len()) {
            return;
        }
        // The oldest value of each variable is the one from before.
        let old = self.log.get(mark..).unwrap_or(&[]).iter().rev().copied();
        all.extend(old.collect::<FxHashMap<_, _>>());
        all.sort_by_key(|(variable, _)| *variable);
        self.join_all_into(&all);
        if self.tries == 0 {
            self.history.clear();
        }
        self.frames.push(Frame::Finally(Ending {
            mark: self.log.len(),
            normal,
            was_dead: self.is_dead,
            jumps,
        }));
        self.is_dead = was_dead;
    }

    /// What the code after `finally` did not change is as it was before.
    fn end_finally(&mut self) {
        let Some(Frame::Finally(_)) = self.frames.last() else {
            return;
        };
        let Some(Frame::Finally(ending)) = self.frames.pop() else {
            return;
        };
        for (is_there, starts_again) in
            [(ending.jumps.breaks, false), (ending.jumps.continues, true)]
        {
            if is_there {
                self.leave(starts_again);
            }
        }
        let changed = self.changes(ending.mark);
        for (variable, value) in ending.normal {
            let place = changed.binary_search_by_key(&variable, |(other, _)| *other);
            if place.is_err() {
                self.set(variable, value);
            }
        }
        self.is_dead |= ending.was_dead;
    }

    fn merge(&mut self, falls_through: bool) {
        let Some(Frame::Split(_)) = self.frames.last() else {
            return;
        };
        let Some(Frame::Split(Split { start, ends, .. })) = self.frames.pop() else {
            return;
        };
        let start = start.min(self.log.len());
        let counts = ends.iter().map(|end| end.changes.len() + 1);
        if !self
            .infer
            .spend(counts.sum::<usize>() + self.log.len() - start)
        {
            return;
        }
        // The log has what happened next to the branches.
        let between = self.log.split_off(start);
        let mut is_alive = falls_through && !self.is_dead;
        let is_dead = !is_alive && ends.iter().all(|end| end.is_dead);
        is_alive |= is_dead && falls_through;
        let ends = ends.into_iter().filter(|end| is_dead || !end.is_dead);
        let ends = ends.collect::<Vec<_>>();

        // Changes with their place in the log, and those in branches with the number of the branch.
        let between = between.into_iter().zip(start..);
        let mut old = between
            .map(|((variable, value), place)| (variable, place, value))
            .collect::<Vec<_>>();
        old.sort_by_key(|(variable, ..)| *variable);
        let changes = ends.iter().enumerate().flat_map(|(number, end)| {
            let changes = end.changes.iter();
            changes.map(move |(variable, value)| (*variable, number, *value))
        });
        let mut new = changes.collect::<Vec<_>>();
        new.sort_by_key(|(variable, ..)| *variable);
        let all = old.iter().chain(&new).map(|(variable, ..)| *variable);
        let mut variables = all.collect::<Vec<_>>();
        variables.sort_unstable();
        variables.dedup();
        let (mut old, mut new) = (&old[..], &new[..]);
        for variable in variables {
            let own = |list: &[(u32, usize, Value)]| {
                list.partition_point(|(other, ..)| *other == variable)
            };
            let (own_old, rest) = old.split_at(own(old));
            old = rest;
            let (own_new, rest) = new.split_at(own(new));
            new = rest;
            let now = self.held(variable);
            let before = own_old.first().map_or(now, |(.., value)| *value);
            let mut out = None;
            let mut add = |value: Value| {
                out = Some(match out {
                    Some(out) => self.join_values(variable, out, value),
                    None => value,
                });
            };
            if is_alive {
                add(now);
            }
            for (.., value) in own_new {
                add(*value);
            }
            // Branches that did not change the variable have what it held when they started.
            let (mut first, mut first_new) = (0, 0);
            let periods = own_old.iter().map(|(_, place, value)| (*place, *value));
            for (last, value) in periods.chain([(usize::MAX, now)]) {
                let end = ends.partition_point(|end| end.mark <= last);
                let end_new = own_new.partition_point(|(_, number, _)| *number < end);
                if end - first > end_new - first_new {
                    add(value);
                }
                (first, first_new) = (end, end_new);
            }
            self.values[variable as usize] = out.unwrap_or(now);
            self.log.push((variable, before));
        }
        self.is_dead = is_dead;
    }

    // Loops.

    fn start_loop(&mut self, number: u32, is_endless: bool) {
        let known = self.heads.range((number, 0)..=(number, u32::MAX));
        let known = known.map(|((_, variable), value)| (*variable, *value));
        let known = known.collect::<Vec<_>>();
        if self.infer.spend(known.len()) {
            self.join_all_into(&known);
        }
        self.loops.push(self.frames.len());
        self.frames.push(Frame::Loop(Loop {
            start: self.log.len(),
            number,
            is_endless,
            was_dead: self.is_dead,
            count: 0,
            ends: BTreeMap::new(),
        }));
    }

    /// Notes what variables hold where a loop ends or starts again.
    fn leave(&mut self, starts_again: bool) {
        let place = self.loops.last().copied();
        let frame = place.and_then(|place| self.frames.get_mut(place));
        let Some(Frame::Loop(around)) = frame else {
            return;
        };
        if self.is_dead {
            return;
        }
        let place = place.unwrap_or_default();
        let (start, number) = (around.start, around.number);
        let is_end = !(around.is_endless && starts_again);
        let mut ends = std::mem::take(&mut around.ends);
        around.count += usize::from(is_end);
        let changes = self.changes(start);
        if starts_again {
            for (variable, value) in &changes {
                let place = (number, *variable);
                let value = match self.next_heads.get(&place) {
                    Some(known) => self.join_values(*variable, *known, *value),
                    None => *value,
                };
                self.next_heads.insert(place, value);
            }
        }
        if is_end {
            for (variable, value) in changes {
                let end = match ends.get(&variable) {
                    Some((known, count)) => (self.join_values(variable, *known, value), count + 1),
                    None => (value, 1),
                };
                ends.insert(variable, end);
            }
        }
        if let Some(Frame::Loop(around)) = self.frames.get_mut(place) {
            around.ends = ends;
        }
        // The code after `finally` runs on the way there.
        for frame in self.frames.iter_mut().skip(place + 1) {
            let jumps = match frame {
                Frame::Split(split) => &mut split.jumps,
                Frame::Finally(ending) => &mut ending.jumps,
                Frame::Loop(_) => continue,
            };
            jumps.breaks |= !starts_again;
            jumps.continues |= starts_again;
        }
    }

    fn end_loop(&mut self) {
        let Some(Frame::Loop(_)) = self.frames.last() else {
            return;
        };
        self.leave(true);
        self.loops.pop();
        let Some(Frame::Loop(around)) = self.frames.pop() else {
            return;
        };
        self.go_back(around.start);
        self.is_dead = around.was_dead || around.is_endless && around.count == 0;
        for (variable, (value, count)) in around.ends {
            // Where nothing changed it, it has what it held at the start.
            let is_same_everywhere = around.is_endless && count == around.count;
            let value = match is_same_everywhere {
                true => value,
                false => self.join_values(variable, self.held(variable), value),
            };
            self.set(variable, value);
        }
    }

    // The stack.

    fn push(&mut self, ty: Ty) {
        self.stack.push(ty);
    }

    fn pop(&mut self) -> Ty {
        self.stack.pop().unwrap_or(Ty::UNKNOWN)
    }

    fn pop_many(&mut self, count: usize) -> SmallVec<[Ty; 8]> {
        let start = self.stack.len().saturating_sub(count);
        self.stack.drain(start..).collect()
    }

    // Links and values.

    fn link(&mut self, at: At, sources: Sources, is_open: bool) {
        if !at.is_none() {
            self.links.push(Link {
                at,
                sources,
                is_open,
                is_keyword: false,
                ty: Ty::NEVER,
            });
        }
    }

    /// The link of a name that gets this value.
    fn link_stored(&mut self, at: At, Binding { ty, sources }: Binding) {
        self.link(at, sources, sources == Sources::EMPTY);
        if let Some(link) = self.links.last_mut().filter(|link| link.at == at) {
            link.ty = ty;
        }
    }

    /// The link of a name with this value.
    fn link_binding(&mut self, at: At, binding: Binding) {
        let is_open = !at.is_none()
            && (self.is_lost(binding) || self.types().atoms(binding.ty).contains(&Atom::Unknown));
        self.link(at, binding.sources, is_open);
    }

    fn link_attribute(&mut self, at: At, name: u32, found: Found) {
        let Found { ty, sources, .. } = found;
        let is_open =
            found.is_open || self.is_lost(Binding { ty, sources }) || self.is_given(name, sources);
        self.link(at, found.all_sources(), is_open);
    }

    /// Whether an object from outside can have this attribute from the project.
    fn is_given(&self, name: u32, sources: Sources) -> bool {
        let text = || self.code.names.get(name as usize);
        sources == Sources::EMPTY
            && (self.code.set_names.binary_search(&name).is_ok()
                // In `click`, `context.obj` is what the program puts there.
                || self.name(name) == self.infer.known().obj
                || text().is_some_and(|name| self.infer.view.is_about_project(name)))
    }

    /// Whether nothing tells where a value comes from.
    fn is_lost(&self, Binding { ty, sources }: Binding) -> bool {
        let mut targets = self.types().targets(sources).iter();
        targets.all(|target| *target == Target::Absent) && !self.types().is_from_outside(ty)
    }

    /// The link of the name of an argument.
    fn link_keyword(&mut self, at: At, found: Found) {
        self.link(at, found.all_sources(), found.is_open);
        if let Some(link) = self.links.last_mut().filter(|link| link.at == at) {
            link.is_keyword = true;
        }
    }

    fn write(&mut self, slot: Option<u32>, binding: Binding, is_declared: bool) {
        let Some(slot) = slot.filter(|_| !self.infer.view.is_resolving()) else {
            return;
        };
        let write = Write {
            slot,
            binding,
            is_declared,
        };
        let old = self.writes.get(&slot).copied();
        let write = old.map_or(write, |old| {
            let ty = match (old.is_declared, is_declared) {
                (true, false) => old.binding.ty,
                (false, true) => binding.ty,
                _ => self.join(old.binding.ty, binding.ty),
            };
            let sources = self
                .types()
                .join_sources(old.binding.sources, binding.sources);
            Write {
                slot,
                binding: Binding { ty, sources },
                is_declared: old.is_declared | is_declared,
            }
        });
        self.writes.insert(slot, write);
    }

    /// The place for a variable of this scope that others can see.
    fn shared_slot(&self, variable: u32) -> Option<u32> {
        let own = self.scope.variables.get(variable as usize)?;
        let is_public = own.is_shared
            || matches!(self.scope.kind, ScopeKind::Module | ScopeKind::Class)
                && !own.kind.is_private();
        self.project().slot(self.id, variable).filter(|_| is_public)
    }

    /// The type for a variable after a value was assigned that has an annotation as well.
    fn assigned(&self, declared: Ty, value: Ty) -> Ty {
        if declared.is_unknown() || matches!(declared, Ty::OUTSIDE | Ty::NEVER) {
            return value;
        }
        let class_of = |atom: &Atom| match *atom {
            Atom::Instance(class, _) | Atom::Own(class, Form::Instance) => Some(class),
            _ => None,
        };
        let wanted = self.types().atoms(declared);
        let is_vague = |atom: &Atom| match atom {
            Atom::Outside | Atom::Unknown => true,
            _ => class_of(atom)
                .is_some_and(|class| self.infer.is_subclass(class, self.infer.known().protocol)),
        };
        let is_vague = wanted.iter().any(is_vague);
        let atoms = self.types().atoms(value);
        let is_narrower = value != Ty::NEVER
            && atoms.iter().all(|atom| {
                // The annotation tells more about the arguments of generic classes.
                let has_arguments = |class| match *atom {
                    Atom::Instance(_, List::EMPTY) => {
                        let info = self.infer.view.class(class);
                        info.is_none_or(|info| info.parameters.is_empty())
                    }
                    _ => true,
                };
                let class = class_of(atom);
                let class = class.filter(|class| !self.project().is_standard(*class));
                class.is_some_and(|class| {
                    let mut all = wanted.iter().filter_map(class_of);
                    has_arguments(class)
                        && (is_vague || all.any(|base| self.infer.is_subclass(class, base)))
                })
            });
        if is_narrower { value } else { declared }
    }

    /// Some values know the name that they are assigned to.
    fn named_value(&self, id: VariableId, name: Name, ty: Ty) -> Ty {
        let known = self.infer.known();
        match self.types().atoms(ty) {
            [Atom::Instance(class, bound)] if *class == known.type_variable => {
                let bound = self.types().parts(*bound).first();
                let bound = bound.copied().unwrap_or(Ty::NEVER);
                self.one(Atom::Variable(id, Form::Value, bound))
            }
            [Atom::Instance(class, _)] if *class == known.special => {
                special(name).map_or(Ty::UNKNOWN, |special| self.one(Atom::Special(special)))
            }
            // `...` in the place of a value.
            [Atom::Special(Special::Never)] => Ty::UNKNOWN,
            _ => ty,
        }
    }

    /// The definition that an assignment to a variable makes.
    fn own_sources(&self, id: VariableId, scope: &Scope) -> Sources {
        let variable = scope.variables.get(id.number as usize);
        match variable.is_some_and(|variable| variable.is_assigned && variable.name != NONE) {
            true => self.types().sources(&[Target::Variable(id)]),
            false => Sources::EMPTY,
        }
    }

    /// The classes and functions with the name of a variable, for assignments to that name in
    /// places where none of them is bound.
    fn definitions(&self, variable: u32) -> Sources {
        let Some(name) = self.scope.variables.get(variable as usize) else {
            return Sources::EMPTY;
        };
        let scopes = &self.code.scopes;
        if name.is_assigned || name.name == NONE || !self.infer.spend(scopes.len()) {
            return Sources::EMPTY;
        }
        let own = self.id.0 - self.file.first;
        let found = scopes.iter().zip(0..).filter(|(scope, number)| {
            scope.parent == own && scope.name == name.name && scope.head == *number
        });
        let found = found.filter_map(|(_, number)| self.scope_id(number).map(Target::Scope));
        self.types()
            .sources(&found.collect::<SmallVec<[Target; 4]>>())
    }

    fn own_variable(&self, variable: u32) -> (VariableId, Name) {
        let id = VariableId {
            scope: self.id,
            number: variable,
        };
        let name = self.scope.variables.get(variable as usize);
        (id, name.map_or(Name::none(), |own| self.name(own.name)))
    }

    fn store(&mut self, variable: u32, at: At, value: Ty) {
        let (id, name) = self.own_variable(variable);
        let ty = self.named_value(id, name, value);
        let mut sources = self.own_sources(id, self.scope);
        if sources == Sources::EMPTY {
            // `f = decorated(f)` is still `f`.
            sources = match self.held(variable) {
                Some(old) => self.types().present(old.sources).0,
                None => self.definitions(variable),
            };
        }
        self.write(self.shared_slot(variable), Binding { ty, sources }, false);
        self.link_stored(at, Binding { ty, sources });
        let ty = match self.declared.get(&variable) {
            Some(declared) => self.assigned(*declared, ty),
            None => ty,
        };
        self.set(variable, Some(Binding { ty, sources }));
    }

    /// Binds what an import or a definition gives.
    fn bind(&mut self, variable: u32, binding: Binding) {
        self.write(self.shared_slot(variable), binding, false);
        self.set(variable, Some(binding));
    }

    fn store_outer(&mut self, scope: u32, variable: u32, at: At, ty: Ty) {
        let defined = self.defined.take();
        let Some(id) = self.scope_id(scope) else {
            return;
        };
        let id = VariableId {
            scope: id,
            number: variable,
        };
        let outer = self.project().scope(id.scope);
        let sources = match defined {
            Some(defined) => {
                let head = self.project().head(defined);
                self.types().sources(&[Target::Scope(head)])
            }
            None => self.own_sources(id, outer),
        };
        let name = outer.variables.get(variable as usize);
        let name = name.and_then(|own| self.file.names.get(own.name as usize));
        let ty = self.named_value(id, name.copied().unwrap_or(Name::none()), ty);
        let slot = self.project().slot(id.scope, variable);
        self.write(slot, Binding { ty, sources }, false);
        self.link_stored(at, Binding { ty, sources });
    }

    /// Binds an attribute of `self`. Returns what is known about it then.
    fn store_self(&mut self, variable: u32, at: At, value: Ty, is_declared: bool) -> Ty {
        let Some(class) = self.class else {
            return value;
        };
        let id = VariableId {
            scope: class,
            number: variable,
        };
        let scope = self.project().scope(class);
        let mut sources = self.own_sources(id, scope);
        let ty = self.named_value(id, Name::none(), value);
        let slot = self.project().slot(class, variable);
        self.write(slot, Binding { ty, sources }, is_declared);
        let known = scope.variables.get(variable as usize);
        if let Some(member) = self.infer.inherited(id) {
            let sources = member.binding.sources;
            self.link_stored(at, Binding { ty, sources });
            return self.assigned(self.own_attribute(id), ty);
        }
        let is_typed = known.is_some_and(|variable| variable.is_declared);
        if sources == Sources::EMPTY {
            sources = self.infer.view.variable(id).sources;
        }
        self.link_stored(at, Binding { ty, sources });
        match is_typed && !is_declared {
            true => self.assigned(self.own_attribute(id), ty),
            false => ty,
        }
    }

    /// The type of an attribute of `self`, which can be a property.
    fn own_attribute(&self, id: VariableId) -> Ty {
        let variable = self
            .project()
            .scope(id.scope)
            .variables
            .get(id.number as usize);
        let name = variable.and_then(|own| self.file.names.get(own.name as usize));
        let own = self.infer.view.own_type(id.scope, Form::Instance);
        let name = name.copied().unwrap_or(Name::none());
        self.infer.attribute(own, name).ty
    }

    // Names.

    fn local(&mut self, variable: u32, at: At) -> Ty {
        let (id, name) = self.own_variable(variable);
        let own = Binding {
            ty: Ty::UNKNOWN,
            sources: self.own_sources(id, self.scope),
        };
        let binding = match self.held_or_elsewhere(variable) {
            _ if self.is_exhausted() => own,
            Some(binding) => binding,
            // Nothing bound it on the way here. Functions do not look any further.
            None => match self.scope.kind {
                ScopeKind::Function | ScopeKind::Lambda => own,
                // Code in a string can use a name before it is bound.
                _ => self
                    .elsewhere(name)
                    .unwrap_or_else(|| self.infer.view.variable(id)),
            },
        };
        self.link_binding(at, binding);
        binding.ty
    }

    /// The value of a variable of this scope here, if anything has bound it.
    fn held_or_elsewhere(&self, variable: u32) -> Value {
        let binding = self.held(variable)?;
        let (id, name) = self.own_variable(variable);
        let known = self.scope.variables.get(variable as usize);
        let is_rebound = known.is_some_and(|variable| variable.is_rebound);
        let binding = match is_rebound && self.scope.kind != ScopeKind::Class {
            // Any call can run the code that binds it.
            true => self.join_bindings(binding, self.infer.view.variable(id)),
            false => binding,
        };
        Some(self.or_elsewhere(binding, || self.elsewhere(name)))
    }

    /// What a variable holds, or what its name means elsewhere if it can be without a value.
    fn or_elsewhere(&self, held: Binding, other: impl FnOnce() -> Option<Binding>) -> Binding {
        let (sources, can_be_absent) = self.types().present(held.sources);
        let held = Binding { sources, ..held };
        match can_be_absent.then(other).flatten() {
            Some(other) => self.join_bindings(held, other),
            None => held,
        }
    }

    /// What a name means that the code around it has not bound yet.
    fn elsewhere(&self, name: Name) -> Option<Binding> {
        let module = ScopeId(self.file.first);
        if self.id != module
            && let Some(number) = self.project().find(module, name)
        {
            return Some(self.outer_value(0, number, true));
        }
        match self.global_value(name) {
            Exported::Found(binding) => Some(binding),
            Exported::Open => Some(Binding::UNKNOWN),
            _ => None,
        }
    }

    fn global_value(&self, name: Name) -> Exported {
        let module = self.project().module_of_scope(self.id);
        self.infer.view.global(module, name)
    }

    /// The value of a variable of a scope around this one, or what its name means elsewhere.
    /// `is_early` asks for what it held where this scope is defined, if that is noted.
    fn outer_value(&self, scope: u32, variable: u32, is_early: bool) -> Binding {
        let Some(id) = self.scope_id(scope).filter(|_| !self.is_exhausted()) else {
            return Binding::UNKNOWN;
        };
        let early = is_early.then(|| self.early_value(scope, variable));
        let value = early.flatten().unwrap_or_else(|| {
            self.infer.outer(VariableId {
                scope: id,
                number: variable,
            })
        });
        self.or_elsewhere(value, || {
            let own = self.project().scope(id).variables.get(variable as usize)?;
            let name = self.file.names.get(own.name as usize)?;
            match self.global_value(*name) {
                Exported::Found(binding) if scope == 0 => Some(binding),
                _ => None,
            }
        })
    }

    fn early_value(&self, scope: u32, variable: u32) -> Option<Binding> {
        let place = self.scope.early.binary_search(&(scope, variable)).ok()?;
        let early = self.infer.view.early(self.id, place as u32);
        (early != Binding::NOTHING).then_some(early)
    }

    /// Notes what a scope that is defined here sees early.
    fn write_early(&mut self, id: ScopeId) {
        let project = self.project();
        let own = self.id.0 - self.file.first;
        for ((scope, variable), number) in project.scope(id).early.iter().zip(0..) {
            if self.infer.view.is_resolving() || !self.infer.spend(1) {
                return;
            }
            let value = match *scope == own {
                true => self.held_early(*variable),
                false => self.outer_value(*scope, *variable, true),
            };
            self.write(project.early_slot(id, number), value, false);
        }
    }

    /// What a scope that is defined here sees early in a variable of this one.
    fn held_early(&self, variable: u32) -> Binding {
        let held = self.held_or_elsewhere(variable);
        let held = held.or_else(|| match self.scope.kind {
            ScopeKind::Class => self.elsewhere(self.own_variable(variable).1),
            _ => None,
        });
        held.unwrap_or(Binding::NOTHING)
    }

    fn outer(&mut self, scope: u32, variable: u32, at: At, is_early: bool) -> Ty {
        let binding = self.outer_value(scope, variable, is_early);
        self.link_binding(at, binding);
        binding.ty
    }

    fn global(&mut self, name: u32, at: At) -> Ty {
        let name = self.name(name);
        let binding = match self.global_value(name) {
            Exported::Found(binding) | Exported::Maybe(binding) => binding,
            Exported::Outside => Binding::OUTSIDE,
            Exported::Nothing if name.is_special => Binding::OUTSIDE,
            Exported::Open | Exported::Nothing => Binding::UNKNOWN,
        };
        self.link_binding(at, binding);
        binding.ty
    }

    fn attribute(&mut self, name: u32, at: At, chain: Option<u32>) -> Ty {
        let object = self.pop();
        let found = self.infer.attribute(object, self.name(name));
        self.link_attribute(at, name, found);
        match chain.and_then(|chain| self.held(chain)) {
            Some(known) if !self.is_exhausted() => known.ty,
            _ if self.is_given(name, found.sources) => Ty::UNKNOWN,
            _ => found.ty,
        }
    }

    // Imports.

    fn module(&self, module: Resolved) -> Binding {
        match module {
            Resolved::Module(module) => self.project().module_binding(module),
            Resolved::Outside => Binding::OUTSIDE,
            Resolved::Missing => Binding::UNKNOWN,
        }
    }

    fn import(&mut self, import: u32, variable: u32, at: At, is_first: bool) {
        let parts = self.file.imports.get(import as usize);
        let part = parts.and_then(|parts| match is_first {
            true => parts.get(1),
            false => parts.last(),
        });
        let binding = self.module(part.copied().unwrap_or(Resolved::Missing));
        self.link_binding(at, binding);
        self.bind(variable, binding);
    }

    fn import_from(&mut self, import: u32, name: (u32, At), variable: u32, at: At) {
        let parts = self.file.imports.get(import as usize);
        let module = parts.and_then(|parts| parts.last()).copied();
        let binding = match module.unwrap_or(Resolved::Missing) {
            Resolved::Module(module) => {
                let found = self.infer.of_module(module, self.name(name.0));
                let binding = Binding {
                    ty: found.ty,
                    sources: found.all_sources(),
                };
                let project = self.project();
                let inner = match binding {
                    // `from . import name` in the package itself binds its own module.
                    Binding::NOTHING if module == project.module_of_scope(self.id) => {
                        project.modules.submodule(module, self.name(name.0))
                    }
                    _ => None,
                };
                inner.map_or(binding, |inner| self.module(inner))
            }
            other => self.module(other),
        };
        self.link_binding(name.1, binding);
        self.link_binding(at, binding);
        self.bind(variable, binding);
    }

    /// `from module import *` replaces what the module has bound before.
    fn star(&mut self, import: u32) {
        let parts = self.file.imports.get(import as usize);
        let from = parts.and_then(|parts| parts.last()).copied();
        if self.scope.kind != ScopeKind::Module
            || from == Some(Resolved::Outside)
            || !self.infer.spend(self.values.len() / 4)
        {
            return;
        }
        for variable in 0..self.values.len() as u32 {
            let Some(held) = self.held(variable).filter(|_| self.is_named(variable)) else {
                continue;
            };
            if !self.infer.spend(1) {
                return;
            }
            let (_, name) = self.own_variable(variable);
            let found = match from {
                Some(Resolved::Module(module)) => self.infer.view.passed_on(module, name),
                _ if name.is_hidden => Exported::Nothing,
                _ => Exported::Open,
            };
            let binding = match found {
                Exported::Found(binding) => binding,
                // The module does not always have it.
                Exported::Maybe(binding) if self.join_bindings(held, binding) == held => continue,
                Exported::Maybe(_) | Exported::Open => self.join_bindings(held, Binding::UNKNOWN),
                Exported::Outside | Exported::Nothing => continue,
            };
            self.bind(variable, binding);
        }
    }

    fn import_path(&mut self, import: u32) {
        if !self.infer.view.is_resolving() {
            return;
        }
        let place = import as usize;
        let (Some(path), Some(found)) =
            (self.code.imports.get(place), self.file.imports.get(place))
        else {
            return;
        };
        for ((_, at), module) in path.parts.iter().zip(found.iter().skip(1)) {
            if !at.is_none() {
                let binding = self.module(*module);
                self.link_binding(*at, binding);
            }
        }
    }

    fn define(&mut self, scope: u32, variable: u32, decorators: u32) {
        let decorators = self.pop_many(decorators as usize);
        let Some(id) = self.scope_id(scope) else {
            return;
        };
        self.write_early(id);
        let scope = self.project().scope(id);
        let head = self.project().head(id);
        let mut ty = self.infer.view.definition_value(id);
        let is_function = scope.kind == ScopeKind::Function;
        if is_function && head != id && !scope.flags.has(Flags::ACCESSOR) {
            // All overloads count, and what implements them does not.
            let before = self.held(variable).map_or(Ty::NEVER, |known| known.ty);
            ty = match scope.flags.has(Flags::OVERLOAD) {
                true => self.join(before, ty),
                false if before != Ty::NEVER => before,
                false => ty,
            };
        }
        for decorator in decorators.iter().rev() {
            ty = self.infer.decorate(*decorator, ty);
        }
        let sources = self.types().sources(&[Target::Scope(head)]);
        self.bind(variable, Binding { ty, sources });
    }

    // Expressions.

    fn call(&mut self, first: u32, count: u32, place: Option<Place>) -> Ty {
        let count = count as usize;
        let arguments = self.code.arguments.get(first as usize..).unwrap_or(&[]);
        let arguments = &arguments[..count.min(arguments.len())];
        let values = self.pop_many(count);
        let callee = self.pop();
        if !self.infer.spend(arguments.len()) {
            return Ty::UNKNOWN;
        }
        let given = arguments.iter().zip(&values).map(|(argument, ty)| Given {
            kind: argument.kind,
            name: argument.name.map_or(Name::none(), |name| self.name(name)),
            ty: *ty,
        });
        let given = given.collect::<SmallVec<[Given; 8]>>();
        let places = arguments.iter().filter_map(|argument| argument.place);
        let places = places.chain(place).collect::<SmallVec<[Place; 4]>>();
        self.forget_changed(callee, &places);
        self.link_keywords(callee, arguments, &given);
        let known = self.infer.known();
        if let [Atom::Class(class, _)] = self.types().atoms(callee)
            && *class == known.type_variable
        {
            return self.type_variable(&given);
        }
        let callee = self.infer.fitting(callee, &given);
        for argument in &given {
            self.tell_lambda(argument.ty, |infer| {
                infer.expected(callee, &given, argument.ty)
            });
        }
        self.infer.call(callee, &given)
    }

    /// What is known about attributes is not certain any more if the called code can assign to them.
    /// Code that nobody knows can do that for all objects that it gets.
    fn forget_changed(&mut self, callee: Ty, places: &[Place]) {
        let chains = &self.scope.chains;
        if chains.is_empty() || !self.infer.spend(1 + chains.len() / 8) {
            return;
        }
        for chain in chains {
            if self.held(chain.variable).is_some()
                && (self.infer.can_change(callee, self.name(chain.name))
                    || places.contains(&chain.place) && self.infer.is_unclear_call(callee))
            {
                self.set(chain.variable, None);
            }
        }
    }

    /// The parameters of a lambda have the types that are expected where it is written.
    fn tell_lambda(&self, value: Ty, expected: impl FnOnce(&Infer<'v, 'p>) -> Ty) {
        let project = self.project();
        let [Atom::Function(lambda, _)] = self.types().atoms(value) else {
            return;
        };
        if !self.infer.view.is_resolving() || project.scope(*lambda).kind != ScopeKind::Lambda {
            return;
        }
        let atoms = self.types().atoms(expected(&self.infer)).iter();
        let lists = atoms.filter_map(|atom| match atom {
            Atom::Callable(list) => Some(self.types().parts(*list)),
            _ => None,
        });
        // Of several, the code can mean each.
        let list = lists.map(<[Ty]>::to_vec).reduce(|mut one, other| {
            one.truncate(other.len());
            let pairs = one.iter_mut().zip(other);
            pairs.for_each(|(one, other)| *one = self.join(*one, other));
            one
        });
        if let Some(list) = list {
            let list = self.types().list(&list);
            self.infer.view.tell_lambda(*lambda, list);
        }
    }

    fn link_keywords(&mut self, callee: Ty, arguments: &[Argument], given: &[Given]) {
        let named = arguments.iter().zip(given);
        let named = named.filter(|(argument, _)| {
            argument.kind == ArgumentKind::Keyword && !argument.at.is_none()
        });
        let mut named = named.peekable();
        if named.peek().is_none() {
            return;
        }
        let owners = self.infer.keyword_owners(callee, given);
        for (argument, given) in named {
            let found = self.infer.keyword(&owners, given.name);
            self.link_keyword(argument.at, found);
        }
    }

    /// `TypeVar("T", bound=Base)`
    fn type_variable(&self, given: &[Given]) -> Ty {
        let known = self.infer.known();
        let mut bound = Ty::NEVER;
        for (place, argument) in given.iter().enumerate() {
            let is_type = match argument.kind {
                ArgumentKind::Plain => place > 0,
                ArgumentKind::Keyword => argument.name == known.bound,
                _ => false,
            };
            if is_type {
                bound = self.join(bound, self.infer.instantiate(argument.ty, None));
            }
        }
        self.infer.instance(known.type_variable, &[bound])
    }

    fn super_(&self) -> Ty {
        let project = self.project();
        let Some(class) = self.class else {
            return Ty::UNKNOWN;
        };
        // The method can be around the function that this is in.
        let mut method = self.id;
        while let Some(parent) = project.parent(method)
            && parent != class
            && self.infer.spend(1)
        {
            method = parent;
        }
        let object = match project.scope(method).parameters.is_empty() {
            true => self.infer.view.own_type(class, Form::Instance),
            false => self.infer.parameter(method, 0).ty,
        };
        self.one(Atom::Super(class, object))
    }

    fn display(&mut self, kind: DisplayKind, count: u32) -> Ty {
        let known = self.infer.known();
        let count = count as usize;
        if kind == DisplayKind::Dict {
            let parts = self.pop_many(count.saturating_mul(2));
            let every = |start: usize| {
                let parts = parts.iter().skip(start).step_by(2).copied();
                self.element(&parts.collect::<SmallVec<[Ty; 8]>>())
            };
            return self.infer.instance(known.dict, &[every(0), every(1)]);
        }
        let parts = self.pop_many(count);
        let element = || self.element(&parts);
        match kind {
            DisplayKind::Tuple => self.one(Atom::Tuple(self.types().list(&parts))),
            DisplayKind::List => self.infer.instance(known.list, &[element()]),
            DisplayKind::Set => self.infer.instance(known.set, &[element()]),
            DisplayKind::LongTuple => self.infer.instance(known.tuple, &[element()]),
            DisplayKind::Generator => {
                let parts = [element(), Ty::NONE, Ty::NONE];
                self.infer.instance(known.generator, &parts)
            }
            DisplayKind::AsyncGenerator => {
                let parts = [element(), Ty::NONE];
                self.infer.instance(known.async_generator, &parts)
            }
            DisplayKind::Dict => Ty::UNKNOWN,
        }
    }

    /// The type of the elements of a list. Of an empty one nobody knows.
    fn element(&self, parts: &[Ty]) -> Ty {
        match parts {
            [] => Ty::UNKNOWN,
            _ => self.infer.join_all(parts),
        }
    }

    /// `a and b` and `a or b`.
    fn either(&mut self, count: u32, is_and: bool) -> Ty {
        let parts = self.pop_many(count as usize);
        let Some((last, others)) = parts.split_last() else {
            return Ty::UNKNOWN;
        };
        let mut out = *last;
        for part in others {
            out = self.join(out, self.infer.with_truth(*part, !is_and));
        }
        out
    }

    /// The result of `-x` and of comparisons, which most classes leave alone.
    fn unless_special(&self, ty: Ty, result: Ty) -> Ty {
        let is_plain = self.types().atoms(ty).iter().all(|atom| match atom {
            Atom::Instance(class, _) => self.project().is_standard(*class),
            Atom::None | Atom::Tuple(_) => true,
            _ => false,
        });
        if is_plain { result } else { Ty::UNKNOWN }
    }

    fn narrow(&mut self, variable: u32, test: Test) {
        let class = self.pop();
        let value = self.pop();
        let known = self.held(variable);
        if variable == NONE || self.is_named(variable) && known.is_none() {
            return;
        }
        let ty = match test {
            Test::Instance => self.infer.narrow(value, class, true),
            Test::NotInstance => self.infer.narrow(value, class, false),
            Test::Subclass => {
                let value = self.infer.instantiate(value, self.class);
                class_form(self.types(), self.infer.narrow(value, class, true))
            }
        };
        let sources = known.map_or(Sources::EMPTY, |known| known.sources);
        self.set(variable, Some(Binding { ty, sources }));
    }

    /// An object can have other names, so what is known about an attribute with this name is not
    /// certain any more after an assignment to one.
    fn forget_others(&mut self, name: Name, assigned: Option<u32>) {
        let chains = &self.scope.chains;
        if chains.is_empty() || !self.infer.spend(1 + chains.len() / 8) {
            return;
        }
        for chain in chains {
            if Some(chain.variable) != assigned
                && self.name(chain.name) == name
                && self.held(chain.variable).is_some()
            {
                self.set(chain.variable, None);
            }
        }
    }

    /// Notes what an attribute holds after an assignment, if that is known.
    fn set_chain(&mut self, chain: Option<u32>, ty: Option<Ty>) {
        if let Some(chain) = chain {
            let sources = Sources::EMPTY;
            self.set(chain, ty.map(|ty| Binding { ty, sources }));
        }
    }

    fn step(&mut self, op: Op) {
        match op {
            Op::Const(value) => self.push(self.project().constant(value)),
            // These are replaced before the code gets here.
            Op::Name { .. } => self.push(Ty::UNKNOWN),
            Op::NarrowName { .. } => {
                self.pop_many(2);
            }
            Op::Local { variable, at } => {
                let ty = self.local(variable, at);
                self.push(ty);
            }
            Op::Outer {
                scope,
                variable,
                at,
            } => {
                let ty = self.outer(scope, variable, at, false);
                self.push(ty);
            }
            Op::Early {
                scope,
                variable,
                at,
            } => {
                let ty = self.outer(scope, variable, at, true);
                self.push(ty);
            }
            Op::Global { name, at } => {
                let ty = self.global(name, at);
                self.push(ty);
            }
            Op::Previous { scope, at } => {
                let Some(id) = self.scope_id(scope) else {
                    return self.push(Ty::UNKNOWN);
                };
                let head = self.project().head(id);
                let sources = self.types().sources(&[Target::Scope(head)]);
                self.link(at, sources, false);
                self.push(self.one(Atom::Property(head)));
            }
            Op::Attr { name, at, chain } => {
                let ty = self.attribute(name, at, chain);
                self.push(ty);
            }
            Op::Call {
                first,
                count,
                place,
            } => {
                let ty = self.call(first, count, place);
                self.push(ty);
            }
            Op::Marker => {
                let ty = self.pop();
                self.push(if ty == Ty::OUTSIDE { Ty::UNKNOWN } else { ty });
            }
            Op::Super { at } => {
                self.link(at, Sources::EMPTY, false);
                self.push(self.super_());
            }
            Op::Index { count } => {
                let arguments = self.pop_many(count as usize);
                let base = self.pop();
                self.push(self.infer.index(base, &arguments, self.class));
            }
            Op::Element { number } => {
                let base = self.pop();
                self.push(self.infer.element(base, number, self.class));
            }
            Op::Binary {
                operator,
                is_update,
            } => {
                let right = self.pop();
                let left = self.pop();
                self.push(self.infer.binary(operator, left, right, is_update));
            }
            Op::Unary => {
                let ty = self.pop();
                self.push(self.unless_special(ty, ty));
            }
            Op::Not => {
                self.pop();
                self.push(self.project().constant(Const::Bool));
            }
            Op::Compare { count } => {
                let parts = self.pop_many(count as usize);
                let first = parts.first().copied().unwrap_or(Ty::UNKNOWN);
                let result = self.project().constant(Const::Bool);
                self.push(self.unless_special(first, result));
            }
            Op::Either => {
                let other = self.pop();
                let one = self.pop();
                self.push(self.join(one, other));
            }
            Op::And { count } => {
                let ty = self.either(count, true);
                self.push(ty);
            }
            Op::Or { count } => {
                let ty = self.either(count, false);
                self.push(ty);
            }
            Op::Await => {
                let ty = self.pop();
                self.push(self.infer.await_(ty));
            }
            Op::Yield => {
                let ty = self.pop();
                self.yields = self.join(self.yields, ty);
                self.push(Ty::UNKNOWN);
            }
            Op::YieldFrom => {
                let ty = self.pop();
                let (elements, result) = self.infer.delegate(ty);
                self.yields = self.join(self.yields, elements);
                self.push(result);
            }
            Op::Display { kind, count } => {
                let ty = self.display(kind, count);
                self.push(ty);
            }
            Op::Iterate { is_async } => {
                let ty = self.pop();
                self.push(self.infer.iterate(ty, is_async));
            }
            Op::Enter { is_async } => {
                let ty = self.pop();
                self.push(self.infer.enter(ty, is_async));
            }
            Op::Caught => {
                let ty = self.pop();
                self.push(self.infer.caught(ty));
            }
            Op::Lambda { scope } => {
                let Some(id) = self.scope_id(scope) else {
                    return self.push(Ty::UNKNOWN);
                };
                self.write_early(id);
                if self.project().scope(id).kind != ScopeKind::Lambda {
                    self.defined = Some(id);
                }
                self.push(self.infer.view.definition_value(id));
            }
            Op::Instantiate => {
                let ty = self.pop();
                self.push(self.infer.instantiate(ty, self.class));
            }
            Op::Dup => {
                let ty = self.stack.last().copied().unwrap_or(Ty::UNKNOWN);
                self.push(ty);
            }
            Op::Pop => {
                self.pop();
            }
            Op::Store { variable, at } => {
                let ty = self.pop();
                self.store(variable, at, ty);
            }
            Op::StoreOuter {
                scope,
                variable,
                at,
            } => {
                let ty = self.pop();
                self.store_outer(scope, variable, at, ty);
            }
            Op::StoreSelf {
                variable,
                at,
                chain,
            } => {
                let object = self.pop();
                let value = self.pop();
                let ty = self.store_self(variable, at, value, false);
                let names = self.class.map(|class| self.project().scope(class));
                let name = names.and_then(|scope| scope.variables.get(variable as usize));
                let name = name.and_then(|own| self.file.names.get(own.name as usize));
                let is_computed = name.is_some_and(|name| self.infer.is_computed(object, *name));
                if let Some(name) = name {
                    self.forget_others(*name, chain);
                }
                self.set_chain(chain, (!is_computed).then_some(ty));
            }
            Op::StoreAttr { name, at, chain } => {
                let object = self.pop();
                let ty = self.pop();
                let found = self.infer.attribute(object, self.name(name));
                self.link_attribute(at, name, found);
                let is_computed = self.infer.is_computed(object, self.name(name));
                self.forget_others(self.name(name), chain);
                self.set_chain(chain, (!is_computed).then_some(ty));
            }
            Op::Declare {
                variable,
                at,
                has_value,
            } => self.declare(variable, at, has_value),
            Op::DeclareSelf {
                variable,
                at,
                has_value,
            } => {
                self.pop();
                if has_value {
                    self.pop();
                }
                let ty = self.pop();
                self.store_self(variable, at, ty, true);
            }
            Op::Unpack { count, star } => {
                let ty = self.pop();
                let count = count as usize;
                if self.infer.spend(count) {
                    let star = star.map(|star| star as usize);
                    let parts = self.infer.unpack(ty, count, star);
                    self.stack.extend(parts.into_iter().rev());
                }
            }
            Op::Forget { variable } => self.set(variable, None),
            Op::Grow => {
                let ty = self.pop();
                self.push(self.infer.grown(ty));
            }
            Op::Narrow { variable, test } => self.narrow(variable, test),

            Op::Define {
                scope,
                variable,
                decorators,
                ..
            } => self.define(scope, variable, decorators),
            Op::Import {
                import,
                variable,
                at,
                is_first,
            } => self.import(import, variable, at, is_first),
            Op::FromImport {
                import,
                name,
                name_at,
                variable,
                at,
            } => self.import_from(import, (name, name_at), variable, at),
            Op::Star { import } => self.star(import),
            Op::ImportPath { import } => self.import_path(import),

            Op::Split => self.frames.push(Frame::Split(Split {
                start: self.log.len(),
                ends: Vec::new(),
                open: None,
                history: None,
                jumps: Jumps::default(),
            })),
            Op::Then => self.then(),
            Op::Branch => self.branch(),
            Op::Merge { falls_through } => self.merge(falls_through),
            Op::Loop { number, is_endless } => self.start_loop(number, is_endless),
            Op::EndLoop => self.end_loop(),
            Op::Try => {
                self.tries += 1;
                self.frames.push(Frame::Split(Split {
                    start: self.log.len(),
                    ends: Vec::new(),
                    open: Some((self.log.len(), self.is_dead)),
                    history: Some(self.history.len()),
                    jumps: Jumps::default(),
                }));
            }
            Op::Except => self.except(),
            Op::Finally => self.finally(),
            Op::EndFinally => self.end_finally(),
            Op::Break => {
                self.leave(false);
                self.is_dead = true;
            }
            Op::Continue => {
                self.leave(true);
                self.is_dead = true;
            }
            Op::Raise { is_abstract } => {
                self.is_abstract |= is_abstract;
                self.is_dead = true;
            }
            Op::Return { has_value } => {
                let ty = match has_value {
                    true => self.pop(),
                    false => Ty::NONE,
                };
                self.returns = self.join(self.returns, ty);
                self.is_dead = true;
            }

            Op::Base => {
                let ty = self.pop();
                self.bases.push(ty);
            }
            Op::ClassKeyword { name, at } => {
                let ty = self.pop();
                let name = self.name(name);
                if name == self.infer.known().metaclass {
                    self.metaclass = ty;
                    self.link(at, Sources::EMPTY, false);
                } else if !at.is_none() {
                    let bases = self.infer.join_all(&self.bases);
                    let method = self
                        .infer
                        .attribute(bases, self.infer.known().init_subclass);
                    let found = self.infer.keyword(&[method.ty], name);
                    self.link_keyword(at, found);
                }
            }
            Op::Decorate => {
                let decorator = self.pop();
                self.decorated = self.infer.decorate(decorator, self.decorated);
            }
            Op::Parameter { number } => {
                let ty = self.pop();
                self.write_parameter(number, ty, true);
            }
            Op::Default { number } => {
                let mut ty = self.pop();
                if ty == self.project().constant(Const::Ellipsis) {
                    ty = Ty::UNKNOWN;
                }
                self.write_parameter(number, ty, false);
            }
            Op::Returns => {
                let ty = self.pop();
                let sources = Sources::EMPTY;
                let slot = self.project().result_slot(self.id);
                self.write(Some(slot), Binding { ty, sources }, true);
            }
            Op::TypeParameter { variable } => {
                let mut bound = self.pop();
                if bound.is_unknown() {
                    bound = Ty::NEVER;
                }
                let (id, _) = self.own_variable(variable);
                let ty = self.one(Atom::Variable(id, Form::Value, bound));
                let sources = self.types().sources(&[Target::Variable(id)]);
                let slot = self.project().slot(self.id, variable);
                self.write(slot, Binding { ty, sources }, false);
            }
        }
    }

    fn write_parameter(&mut self, number: u32, ty: Ty, is_declared: bool) {
        let (id, _) = self.own_variable(number);
        let sources = self.types().sources(&[Target::Variable(id)]);
        let slot = self.project().slot(self.id, number);
        self.write(slot, Binding { ty, sources }, is_declared);
    }

    fn declare(&mut self, variable: u32, at: At, has_value: bool) {
        let value = has_value.then(|| self.pop());
        let declared = self.pop();
        self.tell_lambda(value.unwrap_or(Ty::NEVER), |_| declared);
        let (id, name) = self.own_variable(variable);
        let declared = self.named_value(id, name, declared);
        let sources = self.own_sources(id, self.scope);
        let binding = Binding {
            ty: declared,
            sources,
        };
        self.write(self.shared_slot(variable), binding, true);
        self.link_stored(at, binding);
        self.declared.insert(variable, declared);
        let ty = value.map_or(declared, |value| self.assigned(declared, value));
        self.set(variable, Some(Binding { ty, sources }));
    }
}

/// What the names mean that `typing.pyi` declares as `_Special`.
fn special(name: Name) -> Option<Special> {
    const NAMES: &[(&str, Special)] = &[
        ("Any", Special::Any),
        ("Optional", Special::Optional),
        ("Union", Special::Union),
        ("Callable", Special::Callable),
        ("Literal", Special::Literal),
        ("Annotated", Special::Annotated),
        ("ClassVar", Special::Transparent),
        ("Final", Special::Transparent),
        ("Required", Special::Transparent),
        ("NotRequired", Special::Transparent),
        ("ReadOnly", Special::Transparent),
        ("Unpack", Special::Transparent),
        ("Never", Special::Never),
        ("NoReturn", Special::Never),
        ("Self", Special::Own),
        ("TypeGuard", Special::Guard),
        ("TypeIs", Special::Guard),
        ("Concatenate", Special::Concatenate),
        ("TypeAlias", Special::Transparent),
    ];
    let found = NAMES.iter().find(|(text, _)| Name::of(text) == name);
    found.map(|(_, special)| *special)
}

impl<'p> Infer<'_, 'p> {
    /// What a parameter holds when a function starts.
    pub(crate) fn parameter(&self, function: ScopeId, number: u32) -> Binding {
        let project = self.view.project;
        let types = self.types();
        let known = self.known();
        let scope = project.scope(function);
        let id = VariableId {
            scope: function,
            number,
        };
        let binding = |ty| Binding {
            ty,
            sources: types.sources(&[Target::Variable(id)]),
        };
        let Some(parameter) = scope.parameters.get(number as usize) else {
            return Binding::UNKNOWN;
        };
        let is_plain = !matches!(
            parameter.kind,
            ParameterKind::Star | ParameterKind::DoubleStar | ParameterKind::KeywordOnly
        );
        let class = project.parent(function);
        let class = class.filter(|class| project.is_class(*class));
        if let (0, Some(class), ScopeKind::Function, false, true) =
            (number, class, scope.kind, parameter.has_type, is_plain)
        {
            let form = match scope.flags {
                _ if project.name_of(function) == known.new => Some(Form::Class),
                flags if flags.has(Flags::STATIC) || flags.has(Flags::LOOSE) => None,
                flags if flags.has(Flags::CLASS_METHOD) => Some(Form::Class),
                _ => Some(Form::Instance),
            };
            if let Some(form) = form {
                return binding(self.view.own_type(class, form));
            }
        }
        let ty = self.view.parameter_type(function, *parameter, number);
        let element = if parameter.has_type { ty } else { Ty::UNKNOWN };
        binding(match parameter.kind {
            ParameterKind::Star => self.instance(known.tuple, &[element]),
            ParameterKind::DoubleStar => {
                let key = types.one(Atom::Instance(known.str_, List::EMPTY));
                self.instance(known.dict, &[key, element])
            }
            _ => ty,
        })
    }

    /// The attribute of a base that a method binds with `self.name = value`, if it is not one of
    /// the class itself.
    pub(crate) fn inherited(&self, id: VariableId) -> Option<Member> {
        let project = self.view.project;
        let variable = project.scope(id.scope).variables.get(id.number as usize)?;
        if variable.kind != VariableKind::Member || variable.is_declared {
            return None;
        }
        let name = project.file(id.scope).names.get(variable.name as usize)?;
        let member = self.view.member(id.scope, *name, false)?;
        (member.variable != id).then_some(member)
    }

    /// The value of a variable of a scope around the code.
    pub(crate) fn outer(&self, id: VariableId) -> Binding {
        let scope = self.view.project.scope(id.scope);
        let known = self.view.variable(id);
        let Some(parameter) = scope.parameters.get(id.number as usize) else {
            return known;
        };
        let own = self.parameter(id.scope, id.number);
        // The function can also assign something else to it.
        match parameter.has_type {
            true => own,
            false => Binding {
                ty: self.types().join(own.ty, known.ty),
                sources: self.types().join_sources(own.sources, known.sources),
            },
        }
    }
}
