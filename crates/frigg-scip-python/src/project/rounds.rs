//! The rounds in which the code of all files runs until nothing changes any more.
//!
//! In every round, code runs with the results of the last round, and again only if something that
//! it read has changed. So neither the order of the files nor that of the threads matters.
//!
//! What depends on itself can keep something alive that was only true while less was known. In
//! `def f(n): return f(n - 1) if n else g()`, the first guess about `g` would stay among the results
//! of `f`. So when everything ran and shows what it depends on, all such circles start again, each
//! after everything that it depends on.

use std::collections::BTreeMap;

use frigg_scip::Budget;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use super::graph::Graph;
use super::{Binding, ClassInfo, Project, Values};
use crate::code::{Flags, ScopeKind};
use crate::machine::{Machine, Output};
use crate::types::{Atom, List, ModuleId, ScopeId, Sources, Ty};
use crate::view::View;

/// A value that changes more often never comes to an end and is not known. In real projects others
/// change ten times at most.
const MAX_CHANGES: u8 = 30;

/// How many steps the code of a file can take in all rounds together, and how many each step of the
/// code adds. Files of real projects need a third of that at most.
const MIN_STEPS: u64 = 1_000_000;
const STEPS_PER_OP: u64 = 100;

/// How many units run before their steps are counted.
const UNITS_AT_ONCE: usize = 2_048;

/// The header or the body of a scope.
#[derive(Clone, Copy)]
struct Unit {
    file: ModuleId,
    scope: ScopeId,
    is_header: bool,
    length: u32,
}

/// Where something is among all that depends on each other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Place {
    /// How many circles come before it, one after the other.
    level: u32,
    /// It depends on itself.
    is_circle: bool,
}

struct Rounds<'a> {
    project: &'a Project,
    units: Vec<Unit>,
    /// What is certain from the start.
    first: Vec<Binding>,
    values: Values,
    /// What each unit said last.
    outputs: Vec<Output>,
    /// The units that write each slot. They are the same in every round.
    writers: Vec<(u32, u32)>,
    /// The units that read each slot in the first round, and those that read it since then.
    readers: Vec<(u32, u32)>,
    new_readers: FxHashMap<u32, Vec<u32>>,
    /// How often each slot changed.
    changes: Vec<u8>,
    /// How many steps each file took and can take.
    spent: Vec<u64>,
    most: Vec<u64>,
}

/// Finds out what all code hands out. If the budget is spent before that, not all of it is right.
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
                cut: FxHashSet::default(),
            },
            writers: Vec::new(),
            readers: Vec::new(),
            new_readers: FxHashMap::default(),
            changes: vec![0; slots as usize],
            spent: vec![0; project.files.len()],
            most,
            project,
            units,
            first,
        }
    }

    /// Runs everything. Like the other steps, this returns nothing if the budget is spent.
    fn start(&mut self, budget: &Budget) -> Option<()> {
        let classes = (0..self.values.classes.len()).collect();
        self.project
            .settle_classes(&mut self.values, classes, budget);
        let all = (0..self.units.len()).collect::<Vec<_>>();
        let slots = self.round(&all, budget)?;
        for (number, output) in (0..).zip(&self.outputs) {
            let writes = output.writes.iter().map(|write| (write.slot, number));
            self.writers.extend(writes);
            let reads = output.reads.iter().map(|slot| (*slot, number));
            self.readers.extend(reads);
        }
        self.writers.par_sort_unstable();
        self.writers.dedup();
        self.readers.par_sort_unstable();
        let waiting = self.update(slots, budget)?;
        self.settle(waiting, |_| 0, budget)
    }

    /// Runs all circles again.
    fn restart(&mut self, budget: &Budget) -> Option<()> {
        let places = self.places(budget)?;
        // Values that never came to an end can do so now.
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

    /// Runs the units that wait until none is left, those on the lowest level first.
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

    /// Runs some units with the values as they are. Returns the slots about which they say
    /// something else than before.
    fn round(&mut self, waiting: &[usize], budget: &Budget) -> Option<Vec<u32>> {
        let is_first = self.writers.is_empty();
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
                    // Nothing that its code hands out is known any more.
                    slots.extend(self.project.slots_of(file));
                }
                let old = std::mem::replace(&mut self.outputs[*number], output);
                let output = &self.outputs[*number];
                // Only the first round finds writes that are not among the old ones.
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

    /// Puts together what all units say about these slots. Returns the units that read something
    /// that is different now.
    fn update(&mut self, mut slots: Vec<u32>, budget: &Budget) -> Option<Vec<usize>> {
        slots.retain(|slot| self.changes[*slot as usize] <= MAX_CHANGES);
        slots.par_sort_unstable();
        slots.dedup();
        // Everything that writes a slot is looked at again.
        let mut steps = 0;
        for slot in &slots {
            let count = 4 * self.writers_of(*slot).len();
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
            // What had too many possibilities keeps them. Otherwise its readers would find less, then
            // too many again, and so on.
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
            let first = self.readers.partition_point(|(other, _)| other < slot);
            let known = self.readers[first..].iter();
            let known = known.take_while(|(other, _)| other == slot);
            let new = self.new_readers.get(slot).into_iter().flatten();
            waiting.extend(known.map(|(_, unit)| *unit as usize));
            waiting.extend(new.map(|unit| *unit as usize));
        }
        budget.spend(waiting.len()).then_some(waiting)
    }

    fn writers_of(&self, slot: u32) -> &[(u32, u32)] {
        let first = self.writers.partition_point(|(other, _)| *other < slot);
        let own = &self.writers[first..];
        &own[..own.partition_point(|(other, _)| *other == slot)]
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
        let writes = self.writers_of(slot).iter().filter_map(|(_, unit)| {
            let writes = &self.outputs[*unit as usize].writes;
            let place = writes.binary_search_by_key(&slot, |write| write.slot);
            writes.get(place.ok()?)
        });
        let types = &self.project.types;
        let is_declared = writes.clone().any(|write| write.is_declared);
        let mut out = Binding::NOTHING;
        for write in writes {
            // An annotation counts more than what is assigned.
            if write.is_declared || !is_declared {
                out.ty = types.join(out.ty, write.binding.ty);
            }
            out.sources = types.join_sources(out.sources, write.binding.sources);
        }
        if out == Binding::NOTHING {
            out = self.first[slot as usize];
        }
        if let Some(replaces) = self.project.patched.get(&slot) {
            out.ty = types.join(out.ty, Ty::UNKNOWN);
            if *replaces {
                out.sources = Sources::OPEN;
            }
        }
        out
    }

    /// Where each unit is, seen from everything that it read and what that comes from.
    fn places(&self, budget: &Budget) -> Option<Vec<Place>> {
        let project = self.project;
        let slots = self.first.len();
        let classes = self.values.classes.len();
        // First all slots, then all classes, then all units, each with what it depends on.
        let mut graph = Graph::default();
        let mut writers = self.writers.iter().peekable();
        for slot in 0..slots as u32 {
            while let Some((_, unit)) = writers.next_if(|(other, _)| *other == slot) {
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
            graph.edges.extend(output.reads.iter().map(|read| {
                // Classes count down from the end.
                let class = project.class_reading(0) - read;
                match (class as usize) < classes {
                    true => slots as u32 + class,
                    false => *read,
                }
            }));
            graph.end_node();
        }
        let is_left = budget.spend(graph.size());
        is_left.then(|| places(&graph).split_off(slots + classes))
    }
}

/// Where each node is, seen from everything that it depends on.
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
            // Without bases.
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
        // 0 depends on the circle of 1 and 2, which depends on 3, and 4 on itself through 5 and
        // on 0. Nothing depends on 6.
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
