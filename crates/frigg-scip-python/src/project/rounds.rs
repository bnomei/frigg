//! Parallel fixed-point inference over Python scope headers and bodies. All units in a round
//! read the same snapshot, so scheduling cannot affect results. Changed slots wake their readers.
//!
//! Cycles can preserve provisional results through self-dependence. After discovering the graph,
//! clear cyclic writes and recompute them after their dependencies settle.

use std::collections::BTreeMap;

use frigg_scip::Budget;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use super::graph::Graph;
use super::{Binding, ClassInfo, Project, Values};
use crate::code::{Flags, ScopeKind};
use crate::machine::{Machine, Origin, Output};
use crate::types::{Atom, List, ModuleId, ScopeId, Sources, Ty};
use crate::view::View;

/// Treat a slot as unknown if its value fails to stabilize within this many changes.
const MAX_CHANGES: u8 = 30;

/// Per-file budget across all rounds: base allowance plus a cost per operation.
const MIN_STEPS: u64 = 1_000_000;
const STEPS_PER_OP: u64 = 100;

/// Parallel batch size before charging the shared budget.
const UNITS_AT_ONCE: usize = 2_048;

/// The header or the body of a scope.
#[derive(Clone, Copy)]
struct Unit {
    file: ModuleId,
    scope: ScopeId,
    is_header: bool,
    length: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Place {
    /// Maximum number of cyclic components on a dependency path, including this one.
    level: u32,
    is_circle: bool,
}

struct Rounds<'a> {
    project: &'a Project,
    units: Vec<Unit>,
    /// Seed bindings independent of inferred values.
    first: Vec<Binding>,
    values: Values,
    outputs: Vec<Output>,
    /// Slot-to-writer mapping fixed by the first round.
    writers: Graph,
    /// Readers of slots and classes observed in the first round.
    readers: Graph,
    /// Later rounds can discover new dependencies as receiver types become known.
    new_readers: FxHashMap<u32, Vec<u32>>,
    changes: Vec<u8>,
    /// Cumulative work and per-file limits.
    spent: Vec<u64>,
    most: Vec<u64>,
}

/// Infer project bindings. Results may be incomplete if the shared budget is exhausted.
pub(super) fn run(project: &Project, slots: u32, budget: &Budget) -> Values {
    let mut rounds = Rounds::new(project, slots);
    _ = rounds.start(budget).and_then(|()| rounds.restart(budget));
    rounds.values
}

impl<'a> Rounds<'a> {
    fn new(project: &'a Project, slots: u32) -> Self {
        let units = units(project);
        let first = first_values(project, slots);
        let mut most = vec![MIN_STEPS; project.files.len()];
        for unit in &units {
            most[unit.file.0 as usize] += STEPS_PER_OP * u64::from(unit.length);
        }
        let outputs = std::iter::repeat_with(Output::default).take(units.len());
        Self {
            outputs: outputs.collect(),
            values: Values {
                slots: first.clone(),
                classes: vec![ClassInfo::default(); project.class_scopes.len()],
                subclasses: vec![Default::default(); project.class_scopes.len()],
                cut: FxHashSet::default(),
            },
            writers: Graph::default(),
            readers: Graph::default(),
            new_readers: FxHashMap::default(),
            changes: vec![0; slots as usize],
            spent: vec![0; project.files.len()],
            most,
            project,
            units,
            first,
        }
    }

    /// Discover dependencies before scheduling only affected readers.
    fn start(&mut self, budget: &Budget) -> Option<()> {
        let classes = (0..self.values.classes.len()).collect();
        self.project
            .settle_classes(&mut self.values, classes, budget);
        let all = (0..self.units.len()).collect::<Vec<_>>();
        let slots = self.round(&all, budget)?;
        // Each output has distinct writes and reads. Preserve ascending unit order
        // when transposing them, since joins must visit writers in that order.
        let outputs = (0..).zip(&self.outputs);
        let writes = outputs
            .clone()
            .flat_map(|(unit, output)| output.writes.iter().map(move |write| (write.slot, unit)));
        self.writers = Graph::grouped(self.first.len(), writes);
        let node = |read| self.read_node(read);
        let reads = outputs
            .flat_map(|(unit, output)| output.reads.iter().map(move |read| (node(*read), unit)));
        self.readers = Graph::grouped(self.first.len() + self.values.classes.len(), reads);
        let waiting = self.update(slots, budget)?;
        self.settle(waiting, |_| 0, budget)
    }

    /// Clear cyclic outputs before reevaluating them in dependency order.
    fn restart(&mut self, budget: &Budget) -> Option<()> {
        let places = self.places(budget)?;
        // Previously divergent slots may converge with settled inputs.
        let values = self.values.slots.iter();
        let given_up = (0..).zip(self.changes.iter().zip(values));
        let given_up = given_up
            .filter(|(_, (changes, value))| **changes > MAX_CHANGES || value.ty == Ty::MANY);
        let mut slots = given_up.map(|(slot, _)| slot).collect::<Vec<_>>();
        self.changes.fill(0);
        let mut circles = Vec::new();
        for (number, unit) in self.units.iter().enumerate() {
            if places[number].is_circle && !self.values.cut.contains(&unit.file) {
                circles.push(number);
                for write in &mut self.outputs[number].writes {
                    write.binding = Binding::NOTHING;
                    slots.push(write.slot);
                }
            }
        }
        let mut waiting = self.update(slots, budget)?;
        waiting.extend(circles);
        self.settle(waiting, |unit| places[unit].level, budget)
    }

    /// Drain pending units in dependency order, deduplicating each batch.
    fn settle(
        &mut self,
        waiting: Vec<usize>,
        level: impl Fn(usize) -> u32,
        budget: &Budget,
    ) -> Option<()> {
        let mut levels = BTreeMap::<u32, Vec<usize>>::new();
        let mut waiting = waiting;
        loop {
            for unit in waiting {
                levels.entry(level(unit)).or_default().push(unit);
            }
            let Some((_, mut units)) = levels.pop_first() else {
                return Some(());
            };
            units.retain(|unit| !self.values.cut.contains(&self.units[*unit].file));
            units.par_sort_unstable();
            units.dedup();
            let slots = self.round(&units, budget)?;
            waiting = self.update(slots, budget)?;
        }
    }

    /// Evaluate against one immutable snapshot and collect slots with changed writes.
    fn round(&mut self, waiting: &[usize], budget: &Budget) -> Option<Vec<u32>> {
        let is_first = self.writers.edges.is_empty();
        let mut slots = Vec::new();
        for waiting in waiting.chunks(UNITS_AT_ONCE) {
            let lengths = waiting.iter().map(|unit| self.units[*unit].length as usize);
            if !budget.spend(lengths.sum::<usize>() + waiting.len()) {
                return None;
            }
            let found = waiting.par_iter().with_min_len(8).map(|number| {
                let unit = self.units[*number];
                let view = View::for_round(self.project, &self.values, u64::from(unit.length));
                Machine::for_outline(&view, unit.scope).run(unit.is_header)
            });
            let found = found.collect::<Vec<_>>();
            let steps = found.iter().map(|output| output.steps).sum::<u64>();
            if !budget.spend(steps as usize) {
                return None;
            }
            for (number, output) in waiting.iter().zip(found) {
                let file = self.units[*number].file;
                let spent = &mut self.spent[file.0 as usize];
                *spent += output.steps;
                let is_cut = output.is_cut || *spent > self.most[file.0 as usize];
                if is_cut && self.values.cut.insert(file) {
                    // A truncated file invalidates all its outputs, not just this unit's writes.
                    slots.extend(self.project.slots_of(file));
                }
                let old = std::mem::replace(&mut self.outputs[*number], output);
                let output = &self.outputs[*number];
                // The first round fixes each unit's ordered write set.
                for (place, write) in output.writes.iter().enumerate() {
                    if old.writes.get(place) != Some(write) {
                        slots.push(write.slot);
                    }
                }
                if !is_first {
                    for slot in &output.reads {
                        if old.reads.binary_search(slot).is_err() {
                            let readers = self.new_readers.entry(*slot).or_default();
                            readers.push(*number as u32);
                        }
                    }
                }
            }
        }
        Some(slots)
    }

    /// Merge all writers of affected slots and reschedule readers of changed values.
    fn update(&mut self, mut slots: Vec<u32>, budget: &Budget) -> Option<Vec<usize>> {
        slots.retain(|slot| self.changes[*slot as usize] <= MAX_CHANGES);
        slots.par_sort_unstable();
        slots.dedup();
        let mut steps = 0;
        for slot in &slots {
            let count = 4 * self.writers.edges_of(*slot).len();
            let file = self
                .project
                .module_of_scope(self.project.scope_of_slot(*slot));
            self.spent[file.0 as usize] += count as u64;
            steps += count;
        }
        if !budget.spend(steps) {
            return None;
        }
        let joined = slots.par_iter().with_min_len(64).filter_map(|slot| {
            let mut new = self.joined(*slot);
            let old = self.values.slots[*slot as usize];
            // Keep overflow sticky within a pass to prevent oscillation in dependent slots.
            if old.ty == Ty::MANY && self.changes[*slot as usize] > 0 {
                new.ty = Ty::MANY;
            }
            (old != new).then_some((*slot, new))
        });
        let mut changed = Vec::new();
        for (slot, binding) in joined.collect::<Vec<_>>() {
            let changes = &mut self.changes[slot as usize];
            *changes += 1;
            self.values.slots[slot as usize] = match *changes > MAX_CHANGES {
                true => Binding::UNKNOWN,
                false => binding,
            };
            changed.push(slot);
        }
        let project = self.project;
        let classes = project.changed_classes(&changed);
        let classes = project.settle_classes(&mut self.values, classes, budget);
        changed.extend(
            classes
                .into_iter()
                .map(|number| project.class_reading(number)),
        );
        let mut waiting = Vec::new();
        for slot in &changed {
            let known = self.readers.edges_of(self.read_node(*slot));
            let new = self.new_readers.get(slot).into_iter().flatten();
            waiting.extend(known.iter().chain(new).map(|unit| *unit as usize));
        }
        budget.spend(waiting.len()).then_some(waiting)
    }

    /// Class reads count down from u32::MAX. Pack them directly after the slots.
    fn read_node(&self, read: u32) -> u32 {
        let class = self.project.class_reading(0) - read;
        match (class as usize) < self.values.classes.len() {
            true => self.first.len() as u32 + class,
            false => read,
        }
    }

    fn joined(&self, slot: u32) -> Binding {
        let file = self.project.scope_of_slot(slot);
        if self
            .values
            .cut
            .contains(&self.project.module_of_scope(file))
        {
            return Binding::UNKNOWN;
        }
        let writers = self.writers.edges_of(slot);
        let writes = writers.iter().filter_map(|unit| {
            let writes = &self.outputs[*unit as usize].writes;
            let place = writes.binary_search_by_key(&slot, |write| write.slot);
            writes.get(place.ok()?)
        });
        let types = &self.project.types;
        let is_declared = writes.clone().any(|write| write.origin == Origin::Declared);
        let mut forwarded = false;
        let mut out = Binding::NOTHING;
        for write in writes {
            forwarded |= write.origin == Origin::Forwarded;
            // Explicit annotations take precedence over inferred assignment types.
            if write.origin == Origin::Declared || !is_declared {
                out.ty = types.join(out.ty, write.binding.ty);
            }
            out.sources = types.join_sources(out.sources, write.binding.sources);
        }
        if out == Binding::NOTHING {
            out = self.first[slot as usize];
        }
        // A name-only write on another receiver is weaker evidence than a sole
        // constructor assignment from an explicitly typed parameter.
        if let Some(replaces) = self.project.patched.get(&slot)
            && !(forwarded && writers.len() == 1)
        {
            out.ty = types.join(out.ty, Ty::UNKNOWN);
            if *replaces {
                out.sources = Sources::OPEN;
            }
        }
        out
    }

    /// Build the restart order from observed reads, writers and inheritance.
    fn places(&self, budget: &Budget) -> Option<Vec<Place>> {
        let project = self.project;
        let slots = self.first.len();
        let classes = self.values.classes.len();
        // Node ranges: slots, classes, units. Edges point to dependencies.
        let mut graph = Graph::default();
        for slot in 0..slots as u32 {
            for unit in self.writers.edges_of(slot) {
                graph.edges.push((slots + classes) as u32 + unit);
            }
            graph.end_node();
        }
        let below = project.classes_below(&self.values);
        let bases = below.into_iter().map(|(base, class)| (class, base));
        let mut bases = bases.collect::<Vec<_>>();
        bases.par_sort_unstable();
        let mut bases = bases.into_iter().peekable();
        for (number, class) in project.class_scopes.iter().enumerate() {
            graph.edges.push(project.value_slot(*class));
            graph.edges.push(project.result_slot(*class));
            while let Some((_, base)) = bases.next_if(|(class, _)| *class == number) {
                graph.edges.push((slots + base) as u32);
            }
            graph.end_node();
        }
        for output in &self.outputs {
            graph
                .edges
                .extend(output.reads.iter().map(|read| self.read_node(*read)));
            graph.end_node();
        }
        let is_left = budget.spend(graph.size());
        is_left.then(|| places(&graph).split_off(slots + classes))
    }
}

/// Rank components by the longest chain of cyclic dependencies.
fn places(graph: &Graph) -> Vec<Place> {
    let mut places = vec![None::<Place>; graph.nodes()];
    graph.components(|members| {
        let is_circle = members.len() > 1;
        let edges = members.iter().flat_map(|member| graph.edges_of(*member));
        let before = edges.filter_map(|other| places[*other as usize]);
        let level = before.map(|place| place.level).max().unwrap_or(0);
        let level = level + u32::from(is_circle);
        for member in members {
            places[*member as usize] = Some(Place { level, is_circle });
        }
    });
    places.into_iter().flatten().collect()
}

fn units(project: &Project) -> Vec<Unit> {
    let scopes = (0..project.scopes.len() as u32).flat_map(|number| {
        let scope = ScopeId(number);
        let code = project.scope(scope);
        [(true, &code.header), (false, &code.body)].map(|(is_header, ops)| Unit {
            file: project.module_of_scope(scope),
            scope,
            is_header,
            length: ops.len() as u32,
        })
    });
    scopes.filter(|unit| unit.length > 0).collect()
}

fn first_values(project: &Project, slots: u32) -> Vec<Binding> {
    let mut values = vec![Binding::NOTHING; slots as usize];
    for number in 0..project.scopes.len() as u32 {
        let id = ScopeId(number);
        let scope = project.scope(id);
        let result = &mut values[project.result_slot(id) as usize].ty;
        match scope.kind {
            // Start classes with an empty base tuple.
            ScopeKind::Class => *result = project.types.one(Atom::Tuple(List::EMPTY)),
            ScopeKind::Function | ScopeKind::Lambda => {
                let is_typed = scope.flags.has(Flags::TYPED_RESULT);
                if is_typed && scope.header.is_empty() || scope.flags.has(Flags::ABSTRACT) {
                    *result = Ty::UNKNOWN;
                } else if !is_typed && scope.body.is_empty() {
                    *result = Ty::NONE;
                }
            }
            ScopeKind::Module => {}
        }
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circles_come_after_what_they_depend_on() {
        // The cycle {4, 5} depends on {1, 2} via node 0. Node 6 bypasses both cycles.
        let mut graph = Graph::default();
        for edges in [&[1][..], &[2, 3], &[1], &[], &[5, 0], &[4], &[3]] {
            graph.edges.extend(edges);
            graph.end_node();
        }
        let places = places(&graph);
        let places = places.iter().map(|place| (place.level, place.is_circle));
        let expected = [
            (1, false),
            (1, true),
            (1, true),
            (0, false),
            (2, true),
            (2, true),
            (0, false),
        ];
        assert_eq!(places.collect::<Vec<_>>(), expected);
    }
}
