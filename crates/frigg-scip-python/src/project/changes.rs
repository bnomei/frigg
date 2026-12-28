//! Which attributes a call can assign to.
//!
//! The code of a function says that only for itself. What it calls is found by its name alone,
//! because types are not known yet: `x.run()` stands for everything that the project calls `run`.

use std::collections::hash_map::Entry;

use frigg_scip::Budget;
use rustc_hash::FxHashMap;

use super::graph::Graph;
use super::{File, ScopeInfo};
use crate::code::{NONE, ScopeKind};
use crate::names::Name;
use crate::types::ScopeId;

/// How much memory all sets of names can take. The others have all names.
const MAX_WORDS: usize = 4_000_000;

/// The set without names, and the one with all of them.
const NOTHING: u32 = 0;
const EVERYTHING: u32 = u32::MAX;

/// The methods that run when a class is called.
const CONSTRUCTORS: [&str; 3] = ["__init__", "__new__", "__post_init__"];

#[derive(Default)]
pub(crate) struct Changes {
    /// The numbers of names in the sets.
    names: FxHashMap<Name, u32>,
    sets: Vec<Box<[u64]>>,
    /// The set of every scope.
    of: Vec<u32>,
}

impl Changes {
    /// Whether a call of a function or class can assign to an attribute with this name, on any
    /// object.
    pub(crate) fn contains(&self, scope: ScopeId, name: Name) -> bool {
        match self.of.get(scope.0 as usize) {
            Some(&NOTHING) => false,
            Some(set) => self.sets.get(*set as usize).is_none_or(|set| {
                let number = self.names.get(&name);
                number.is_some_and(|number| set[*number as usize / 64] >> (number % 64) & 1 == 1)
            }),
            None => true,
        }
    }

    /// If the budget is spent, nothing is known, so a call can change everything.
    pub(super) fn new(files: &[File], scopes: &[ScopeInfo], budget: &Budget) -> Self {
        let mut names = FxHashMap::default();
        let mut own = Vec::with_capacity(scopes.len());
        // After the scopes come the names of functions and classes, each with all that have it.
        let mut callees = FxHashMap::<Name, Vec<u32>>::default();
        for (info, number) in scopes.iter().zip(0..) {
            let file = &files[info.file as usize];
            let scope = &file.code.scopes[(number - file.first) as usize];
            let name = |name: &u32| file.names.get(*name as usize).copied();
            let mut writes = Vec::new();
            if !file.is_standard {
                if !budget.spend(1 + scope.writes.len() + scope.calls.len()) {
                    return Self::default();
                }
                for name in scope.writes.iter().filter_map(name) {
                    let next = names.len() as u32;
                    writes.push(*names.entry(name).or_insert(next));
                }
                if let Some(name) = name(&scope.name) {
                    callees.entry(name).or_default().push(number);
                }
            }
            own.push(writes);
        }
        let numbers = callees.keys().zip(scopes.len() as u32..);
        let numbers = numbers.map(|(name, number)| (*name, number));
        let numbers = numbers.collect::<FxHashMap<_, _>>();
        let constructors = CONSTRUCTORS.map(Name::of);

        // The functions in a scope, which run when it does as far as anybody knows.
        let mut inner = Vec::new();
        for (info, number) in scopes.iter().zip(0..) {
            let file = &files[info.file as usize];
            let scope = &file.code.scopes[(number - file.first) as usize];
            let Some(parent) = file.code.scopes.get(scope.parent as usize) else {
                continue;
            };
            let name = file.names.get(scope.name as usize);
            let is_called = match (parent.kind, scope.kind) {
                (_, ScopeKind::Class | ScopeKind::Module) | (ScopeKind::Module, _) => false,
                (ScopeKind::Class, _) => name.is_some_and(|name| constructors.contains(name)),
                _ => true,
            };
            if is_called && scope.parent != NONE && !file.is_standard {
                inner.push((file.first + scope.parent, number));
            }
        }
        inner.sort_unstable();
        let mut inner = inner.into_iter().peekable();
        let mut graph = Graph::default();
        for (info, number) in scopes.iter().zip(0..) {
            let file = &files[info.file as usize];
            let scope = &file.code.scopes[(number - file.first) as usize];
            while let Some((_, scope)) = inner.next_if(|(parent, _)| *parent == number) {
                graph.edges.push(scope);
            }
            if !file.is_standard {
                let calls = scope.calls.iter();
                let calls = calls.filter_map(|name| file.names.get(*name as usize));
                graph
                    .edges
                    .extend(calls.filter_map(|name| numbers.get(name)));
            }
            graph.end_node();
        }
        for all in callees.values() {
            graph.edges.extend(all);
            graph.end_node();
        }
        if !budget.spend(graph.size()) {
            return Self::default();
        }
        let mut out = Self {
            sets: vec![Box::default()],
            of: vec![NOTHING; graph.nodes()],
            names,
        };
        let is_done = out.fill(&graph, &own, budget);
        out.of.truncate(scopes.len());
        if is_done { out } else { Self::default() }
    }

    /// Gives every scope its own names and those of all that it leads to.
    fn fill(&mut self, graph: &Graph, own: &[Vec<u32>], budget: &Budget) -> bool {
        let length = self.names.len().div_ceil(64);
        let mut known = FxHashMap::<Box<[u64]>, u32>::default();
        let mut words = 0;
        let mut is_done = true;
        graph.components(|members| {
            let mut below = Vec::new();
            let mut writes = Vec::new();
            for member in members {
                below.extend(
                    graph
                        .edges_of(*member)
                        .iter()
                        .map(|to| self.of[*to as usize]),
                );
                writes.extend(own.get(*member as usize).into_iter().flatten().copied());
            }
            below.sort_unstable();
            below.dedup();
            below.retain(|set| *set != NOTHING);
            is_done &= budget.spend(below.len() * length / 8 + writes.len());
            let set = match (&below[..], &writes[..]) {
                _ if !is_done || below.last() == Some(&EVERYTHING) => EVERYTHING,
                ([], []) => NOTHING,
                ([set], []) => *set,
                _ => {
                    let mut all = vec![0; length];
                    for set in &below {
                        let set = self.sets[*set as usize].iter();
                        all.iter_mut().zip(set).for_each(|(all, set)| *all |= set);
                    }
                    for name in writes {
                        all[name as usize / 64] |= 1 << (name % 64);
                    }
                    let next = self.sets.len() as u32;
                    match known.entry(all.into()) {
                        Entry::Occupied(known) => *known.get(),
                        Entry::Vacant(_) if words + 2 * length > MAX_WORDS => EVERYTHING,
                        Entry::Vacant(place) => {
                            words += 2 * length;
                            self.sets.push(place.key().clone());
                            *place.insert(next)
                        }
                    }
                }
            };
            for member in members {
                self.of[*member as usize] = set;
            }
        });
        is_done
    }
}
