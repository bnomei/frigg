//! Incremental Lua table and field state between [evaluation rounds](crate::project).
//!
//! [`World`] keeps per-file contributions so only changed aggregates need recomputation.
//! [`Seen`] records which entries each file read for dependency-based invalidation.

use std::cell::RefCell;
use std::collections::hash_map;
use std::hash::{BuildHasher, Hash};

use rayon::prelude::*;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};

use crate::facts::{ExprId, FunctionId, LocalId, Name};
use crate::project::Target;
use crate::value::{Parents, Val, Vals};

/// Combines contributions in deterministic file order.
pub(crate) trait Join: Clone + PartialEq + Send + Sync {
    fn join(&mut self, later: &Self);
}

/// Confidence that an assignment identifies a single field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Clarity {
    Only,
    /// Shared within a file only while there is no competing assignment.
    Shared,
    /// Several distinct owners remain possible.
    Several,
}

/// Candidate definition and assigned values merged across files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Field {
    /// Defining file and assignment ID.
    pub file: u32,
    pub set: u32,
    /// Lowest rank wins: unambiguous owner, home file, non-test file, then declaration kind.
    pub rank: (Clarity, bool, bool, u8),
    /// Home-file assignments, or all assignments for a table with no home file.
    pub value: Vals,
    /// Assignments from other files.
    pub foreign: Vals,
    /// Explicit annotations override inferred assignments.
    pub typed: Option<Vals>,
    pub home_sets: u32,
    /// Instance writes share the class's field but do not redeclare its type.
    pub typed_sets: u8,
    /// Other files writing to this field, split by test status.
    pub setters: Setters,
    /// An inferred owner cannot establish field identity across files.
    pub is_guessed: bool,
    pub is_function: bool,
    pub takes_self: bool,
    /// Original target re-exported through this same-named field.
    pub alias: Option<Target>,
}

impl Field {
    pub(crate) fn value(&self) -> Vals {
        // Test-only overrides must not replace the home file's value.
        self.typed.unwrap_or(match self.home_sets {
            0 => self.foreign,
            _ if self.setters.normal.is_some() => {
                let mut value = self.value;
                value.join(self.foreign);
                value
            }
            _ => self.value,
        })
    }

    pub(crate) fn is_defined(&self) -> bool {
        match self.rank.0 {
            Clarity::Only => true,
            Clarity::Shared => self.home_sets == 1 && self.setters == Setters::default(),
            Clarity::Several => false,
        }
    }

    fn join_typed(&mut self, other: &Self) {
        if let Some(typed) = other.typed {
            self.typed.get_or_insert(typed).join(typed);
        }
    }

    /// Merge earlier results for the same file without double-counting its assignments.
    fn keep(&mut self, earlier: &Self) {
        if (earlier.rank, earlier.set) < (self.rank, self.set) {
            (self.rank, self.set) = (earlier.rank, earlier.set);
        }
        self.value.join(earlier.value);
        self.foreign.join(earlier.foreign);
        self.join_typed(earlier);
        self.home_sets = self.home_sets.max(earlier.home_sets);
        self.typed_sets = self.typed_sets.max(earlier.typed_sets);
        self.setters.join(&earlier.setters);
        self.is_function &= earlier.is_function;
        self.takes_self &= earlier.takes_self;
        self.alias = self.alias.filter(|_| self.alias == earlier.alias);
    }
}

impl Join for Field {
    fn join(&mut self, later: &Self) {
        if later.rank < self.rank {
            (self.file, self.set, self.rank) = (later.file, later.set, later.rank);
        }
        self.value.join(later.value);
        self.foreign.join(later.foreign);
        self.join_typed(later);
        // Only a single home assignment can establish an alias.
        self.alias = match (self.home_sets, later.home_sets) {
            (0, 1) => later.alias,
            (1, 0) => self.alias,
            _ => None,
        };
        self.home_sets = self.home_sets.saturating_add(later.home_sets);
        self.typed_sets = self.typed_sets.saturating_add(later.typed_sets);
        self.setters.join(&later.setters);
        self.is_function |= later.is_function;
        self.takes_self |= later.takes_self;
    }
}

/// Fallback lookup through parent tables and metatables.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Link {
    pub parents: Parents,
    pub metatables: Vals,
    /// Created by a class factory such as `class("Name")`.
    pub is_class: bool,
    /// Computed keys may shadow inherited fields.
    pub is_computed: bool,
    /// Raw writes and scalar deletions can replace a field without changing the metatable.
    pub dynamic_fields: bool,
    /// A removal or an escaped metatable prevents proving implicit dispatch.
    pub dynamic_metatable: bool,
}

impl Join for Link {
    fn join(&mut self, later: &Self) {
        self.parents.join(later.parents);
        self.metatables.join(later.metatables);
        self.is_class |= later.is_class;
        self.is_computed |= later.is_computed;
        self.dynamic_fields |= later.dynamic_fields;
        self.dynamic_metatable |= later.dynamic_metatable;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Merged {
    /// Conflicting classes leave the table with its own field identity.
    pub class: Option<Val>,
    /// Call site that associated the table with its class.
    pub call: ExprId,
}

impl Join for Merged {
    fn join(&mut self, later: &Self) {
        self.class = self.class.filter(|_| self.class == later.class);
    }
}

impl Join for Vals {
    fn join(&mut self, later: &Self) {
        Self::join(self, *later);
    }
}

/// Retains a candidate only while all contributors agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Only<T> {
    One(T),
    Many,
}

impl<T> Only<T> {
    pub(crate) fn get(self) -> Option<T> {
        match self {
            Self::One(value) => Some(value),
            Self::Many => None,
        }
    }
}

impl<T: PartialEq + Copy + Send + Sync> Join for Only<T> {
    fn join(&mut self, later: &Self) {
        if self != later {
            *self = Self::Many;
        }
    }
}

/// Tracks global writers separately for tests and production sources.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Setters {
    normal: Option<Only<u32>>,
    test: Option<Only<u32>>,
    /// All assignments are plain values such as numbers, strings or `nil`.
    pub is_plain: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetBy {
    Nobody,
    One(u32),
    Open,
}

impl Setters {
    pub(crate) const OPEN: Self = Self {
        normal: Some(Only::Many),
        test: None,
        is_plain: false,
    };

    pub(crate) fn one(file: u32, is_test: bool) -> Self {
        let only = Some(Only::One(file));
        Self {
            normal: only.filter(|_| !is_test),
            test: only.filter(|_| is_test),
            is_plain: false,
        }
    }

    /// A test may supply a mock host global. Its assignment cannot define production uses.
    pub(crate) fn seen_from(self, is_test: bool) -> SetBy {
        match (self.normal, self.test) {
            (None, None) => SetBy::Nobody,
            (Some(Only::One(file)), _) => SetBy::One(file),
            (None, Some(Only::One(file))) if is_test => SetBy::One(file),
            _ => SetBy::Open,
        }
    }
}

impl Join for Setters {
    fn join(&mut self, later: &Self) {
        self.is_plain &= later.is_plain;
        for (known, later) in [
            (&mut self.normal, later.normal),
            (&mut self.test, later.test),
        ] {
            match (known, later) {
                (_, None) => {}
                (Some(known), Some(later)) => known.join(&later),
                (known, later) => *known = later,
            }
        }
    }
}

/// Preserves the first contribution in merge order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct First<T>(pub T);

impl<T: Copy + PartialEq + Send + Sync> Join for First<T> {
    fn join(&mut self, _: &Self) {}
}

/// One file's contribution to the next [`World`]. Each keyed list has unique keys.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FileResults {
    /// Field contributions in source order.
    pub fields: Vec<((Val, Name), Field)>,
    /// Values assigned to unnamed elements.
    pub elements: Vec<(Val, Vals)>,
    /// Union of the values held in each table's named fields.
    pub held: Vec<(Val, Vals)>,
    pub links: Vec<(Val, Link)>,
    /// Instance tables whose fields belong to a class.
    pub merged: Vec<(Val, Merged)>,
    /// Reverse mapping from a synthetic field identity to its owner and name.
    pub nested: Vec<(Val, First<(Val, Name)>)>,
    /// Child field owners by parent and name. [`NONE`](crate::facts::NONE) indexes
    /// metatables delegating to that parent.
    pub children: Vec<((Val, Name), Only<Val>)>,
    /// Project fields on globals with no project assignment.
    pub global_fields: Vec<((Name, Name), Setters)>,
    /// Tables with a method accepting `self`.
    pub with_methods: Vec<(Val, First<()>)>,
    pub locals: Vec<Vals>,
    pub returns: Vec<Box<[Vals]>>,
    /// Receiver candidates for `self` by function ID.
    pub receivers: Vec<Vals>,
    /// Metatables assigned to parameters, indexed by function and argument position.
    pub parameter_links: Vec<((FunctionId, u32), Vals)>,
    pub export: Vals,
    /// Budget exhaustion makes this file's contributions incomplete.
    pub is_spent: bool,
}

/// Merges duplicate keys while preserving first occurrence order.
#[derive(Debug)]
pub(crate) struct Gathered<K, V> {
    places: FxHashMap<K, usize>,
    pub list: Vec<(K, V)>,
}

impl<K, V> Default for Gathered<K, V> {
    fn default() -> Self {
        Self {
            places: FxHashMap::default(),
            list: Vec::new(),
        }
    }
}

impl<K: Copy + Eq + Hash, V: Join> Gathered<K, V> {
    pub(crate) fn add(&mut self, key: K, value: V) {
        let place = *self.places.entry(key).or_insert(self.list.len());
        match self.list.get_mut(place) {
            Some((_, known)) => V::join(known, &value),
            None => self.list.push((key, value)),
        }
    }
}

impl FileResults {
    pub(crate) fn size(&self) -> usize {
        self.fields.len()
            + self.elements.len()
            + self.held.len()
            + self.links.len()
            + self.merged.len()
            + self.nested.len()
            + self.children.len()
    }

    /// Retains prior contributions once evaluation requires monotonic growth.
    pub(crate) fn keep(&mut self, earlier: &Self) {
        /// Append entries present only in the prior round after current entries.
        fn all<K: Copy + Eq + Hash, V: Join>(
            list: &mut Vec<(K, V)>,
            earlier: &[(K, V)],
            join: impl Fn(&mut V, &V),
        ) {
            if list == earlier {
                return;
            }
            let places = list
                .iter()
                .enumerate()
                .map(|(place, (key, _))| (*key, place));
            let places = places.collect::<FxHashMap<_, _>>();
            for (key, value) in earlier {
                match places.get(key) {
                    Some(place) => join(&mut list[*place].1, value),
                    None => list.push((*key, value.clone())),
                }
            }
        }
        all(&mut self.fields, &earlier.fields, Field::keep);
        all(&mut self.elements, &earlier.elements, Join::join);
        all(&mut self.held, &earlier.held, Join::join);
        all(&mut self.links, &earlier.links, Join::join);
        all(&mut self.merged, &earlier.merged, Join::join);
        all(&mut self.nested, &earlier.nested, Join::join);
        all(&mut self.children, &earlier.children, Join::join);
        all(&mut self.global_fields, &earlier.global_fields, Join::join);
        all(&mut self.with_methods, &earlier.with_methods, Join::join);
        all(
            &mut self.parameter_links,
            &earlier.parameter_links,
            Join::join,
        );
        self.parameter_links.sort_by_key(|(place, _)| *place);
        self.is_spent |= earlier.is_spent;
        let join = |values: &mut [Vals], earlier: &[Vals]| {
            for (value, earlier) in values.iter_mut().zip(earlier) {
                value.join(*earlier);
            }
        };
        join(&mut self.locals, &earlier.locals);
        join(&mut self.receivers, &earlier.receivers);
        for (returns, earlier) in self.returns.iter_mut().zip(&earlier.returns) {
            join(returns, earlier);
        }
        self.export.join(earlier.export);
    }
}

/// Avoids a separate contribution list for keys owned by a single file.
#[derive(Debug)]
enum Entry<V> {
    One(u32, V),
    Many(Box<Many<V>>),
}

#[derive(Debug)]
struct Many<V> {
    /// Per-file contributions. `None` marks a removal pending consolidation.
    parts: Vec<(u32, Option<V>)>,
    /// Length of the sorted prefix; append new contributors until the batch is complete.
    sorted: usize,
    whole: V,
    is_open: bool,
}

/// Aggregates contributions from multiple files by key.
#[derive(Debug)]
pub(crate) struct Shared<K, V>(FxHashMap<K, Entry<V>>);

impl<K, V> Default for Shared<K, V> {
    fn default() -> Self {
        Self(FxHashMap::default())
    }
}

/// Key, contributing file and replacement value; `None` withdraws the contribution.
type Change<K, V> = (K, u32, Option<V>);

impl<K: Copy + Eq + Hash + Send + Sync, V: Join> Shared<K, V> {
    pub(crate) fn get(&self, key: &K) -> Option<&V> {
        Some(match self.0.get(key)? {
            Entry::One(_, value) => value,
            Entry::Many(many) => &many.whole,
        })
    }

    /// Accepts at most one change per file and key. Returns keys whose aggregate changed
    /// and the cost of recomputing them.
    fn change(&mut self, changes: impl IntoIterator<Item = Change<K, V>>) -> (Vec<K>, usize) {
        let mut changed = Vec::new();
        let mut steps = 0;
        let mut open = Vec::new();
        for (key, file, value) in changes {
            let mut place = match self.0.entry(key) {
                hash_map::Entry::Occupied(place) => place,
                hash_map::Entry::Vacant(place) => {
                    if let Some(value) = value {
                        place.insert(Entry::One(file, value));
                        changed.push(key);
                    }
                    continue;
                }
            };
            match (place.get_mut(), value) {
                (Entry::One(known, _), None) => {
                    if *known == file {
                        place.remove();
                        changed.push(key);
                    }
                }
                (Entry::One(known, part), Some(value)) if *known == file => {
                    *part = value;
                    changed.push(key);
                }
                (Entry::One(known, part), Some(value)) => {
                    let many = Many {
                        parts: vec![(*known, Some(part.clone())), (file, Some(value))],
                        sorted: 0,
                        whole: part.clone(),
                        is_open: true,
                    };
                    place.insert(Entry::Many(Box::new(many)));
                    open.push(key);
                }
                (Entry::Many(many), value) => {
                    let sorted = &many.parts[..many.sorted];
                    match sorted.binary_search_by_key(&file, |(file, _)| *file) {
                        Ok(place) => many.parts[place].1 = value,
                        Err(_) => many.parts.push((file, value)),
                    }
                    if !many.is_open {
                        many.is_open = true;
                        open.push(key);
                    }
                }
            }
        }
        for key in open {
            let Some(Entry::Many(many)) = self.0.get_mut(&key) else {
                continue;
            };
            many.is_open = false;
            steps += 4 * many.parts.len();
            many.parts.retain(|(_, part)| part.is_some());
            many.parts.sort_by_key(|(file, _)| *file);
            many.sorted = many.parts.len();
            let mut parts = many.parts.iter().filter_map(|(_, part)| part.as_ref());
            let Some(first) = parts.next() else {
                self.0.remove(&key);
                changed.push(key);
                continue;
            };
            let mut whole = first.clone();
            parts.for_each(|part| whole.join(part));
            if whole != many.whole {
                many.whole = whole;
                changed.push(key);
            }
            if let [(file, Some(part))] = &*many.parts {
                let one = Entry::One(*file, part.clone());
                self.0.insert(key, one);
            }
        }
        (changed, steps)
    }
}

/// Per-file additions, replacements and removals since the previous round.
fn differences<K: Copy + Eq + Hash, V: Join>(
    file: u32,
    before: &[(K, V)],
    after: &[(K, V)],
    out: &mut Vec<Change<K, V>>,
) {
    if before == after {
        return;
    }
    let mut known = before
        .iter()
        .map(|(key, value)| (*key, value))
        .collect::<FxHashMap<_, _>>();
    for (key, value) in after {
        if known.remove(key) != Some(value) {
            out.push((*key, file, Some(value.clone())));
        }
    }
    // Preserve source order for removals rather than iterating the hash map.
    let gone = before.iter().filter(|(key, _)| known.contains_key(key));
    out.extend(gone.map(|(key, _)| (*key, file, None)));
}

/// Project snapshot shared by all evaluations in one round.
#[derive(Debug, Default)]
pub(crate) struct World {
    /// Absent values become unknown in the second phase of evaluation.
    pub is_settled: bool,
    /// All files contributed without a depth cutoff or exhausted budget.
    pub is_complete: bool,
    pub files: Vec<FileResults>,
    pub fields: Shared<(Val, Name), Field>,
    pub links: Shared<Val, Link>,
    pub nested: Shared<Val, First<(Val, Name)>>,
    elements: Shared<Val, Vals>,
    held: Shared<Val, Vals>,
    merged: Shared<Val, Merged>,
    children: Shared<(Val, Name), Only<Val>>,
    global_fields: Shared<(Name, Name), Setters>,
    with_methods: Shared<Val, First<()>>,
}

/// Distinct dependency domains for invalidation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Field,
    Link,
    Nested,
    Elements,
    Held,
    Merged,
    Child,
    GlobalField,
    Methods,
    Returns,
    Receiver,
    /// Module export and effects on function arguments.
    File,
}

/// A collision can trigger redundant reevaluation but cannot suppress an invalidation.
fn mark(kind: Kind, key: impl Hash) -> u64 {
    FxBuildHasher.hash_one((kind, key))
}

impl World {
    /// Applies results in file-ID order and returns changed dependency marks and work cost.
    pub(crate) fn change(&mut self, results: Vec<(u32, FileResults)>) -> (FxHashSet<u64>, usize) {
        let mut marks = Vec::new();
        for (file, after) in &results {
            let before = &self.files[*file as usize];
            let mut compare = |kind, before: &[Vals], after: &[Vals]| {
                let pairs = (0u32..).zip(before.iter().zip(after));
                let changed = pairs.filter(|(_, (before, after))| before != after);
                marks.extend(changed.map(|(function, _)| mark(kind, (*file, function))));
            };
            compare(Kind::Receiver, &before.receivers, &after.receivers);
            if before.export != after.export
                || before.parameter_links != after.parameter_links
                || before.returns.len() != after.returns.len()
            {
                marks.push(mark(Kind::File, *file));
            }
            let pairs = (0u32..).zip(before.returns.iter().zip(&after.returns));
            let changed = pairs.filter(|(_, (before, after))| before != after);
            marks.extend(changed.map(|(function, _)| mark(Kind::Returns, (*file, function))));
        }
        let files = &self.files;
        macro_rules! change {
            ($kind:ident, $list:ident) => {{
                let shared = &mut self.$list;
                let results = &results;
                move || {
                    let mut changes = Vec::new();
                    for (file, after) in results {
                        let before = &files[*file as usize].$list;
                        differences(*file, before, &after.$list, &mut changes);
                    }
                    let (changed, steps) = shared.change(changes);
                    let marks = changed.par_iter().map(|key| mark(Kind::$kind, *key));
                    (marks.collect::<Vec<_>>(), steps)
                }
            }};
        }
        type Changed<'c> = Box<dyn FnOnce() -> (Vec<u64>, usize) + Send + 'c>;
        let changes: [Changed<'_>; 9] = [
            Box::new(change!(Field, fields)),
            Box::new(change!(Link, links)),
            Box::new(change!(Nested, nested)),
            Box::new(change!(Elements, elements)),
            Box::new(change!(Held, held)),
            Box::new(change!(Merged, merged)),
            Box::new(change!(Child, children)),
            Box::new(change!(GlobalField, global_fields)),
            Box::new(change!(Methods, with_methods)),
        ];
        let changes = changes.into_par_iter().map(|change| change());
        let mut steps = 0;
        for (changed, more) in changes.collect::<Vec<_>>() {
            marks.extend(changed);
            steps += more;
        }
        for (file, after) in results {
            self.files[file as usize] = after;
        }
        (marks.into_iter().collect(), steps)
    }
}

/// Read-only snapshot with per-file dependency tracking.
#[derive(Debug)]
pub(crate) struct Seen<'p> {
    world: &'p World,
    id: u32,
    marks: RefCell<FxHashSet<u64>>,
}

impl<'p> Seen<'p> {
    pub(crate) fn new(world: &'p World, id: u32) -> Self {
        Self {
            world,
            id,
            marks: RefCell::default(),
        }
    }

    /// A file's own changes also trigger reevaluation independently of these marks.
    pub(crate) fn into_marks(self) -> FxHashSet<u64> {
        self.marks.into_inner()
    }

    fn note(&self, kind: Kind, key: impl Hash) {
        self.marks.borrow_mut().insert(mark(kind, key));
    }

    pub(crate) fn is_settled(&self) -> bool {
        self.world.is_settled
    }

    pub(crate) fn is_complete(&self) -> bool {
        self.world.is_complete
    }

    pub(crate) fn field(&self, table: Val, name: Name) -> Option<&'p Field> {
        self.note(Kind::Field, (table, name));
        self.world.fields.get(&(table, name))
    }

    pub(crate) fn link(&self, table: Val) -> Option<&'p Link> {
        self.note(Kind::Link, table);
        self.world.links.get(&table)
    }

    pub(crate) fn nested(&self, value: Val) -> Option<(Val, Name)> {
        self.note(Kind::Nested, value);
        self.world.nested.get(&value).map(|place| place.0)
    }

    pub(crate) fn elements(&self, table: Val) -> Option<Vals> {
        self.note(Kind::Elements, table);
        self.world.elements.get(&table).copied()
    }

    pub(crate) fn held(&self, table: Val) -> Option<Vals> {
        self.note(Kind::Held, table);
        self.world.held.get(&table).copied()
    }

    pub(crate) fn merged(&self, table: Val) -> Option<Merged> {
        self.note(Kind::Merged, table);
        self.world.merged.get(&table).copied()
    }

    pub(crate) fn child(&self, table: Val, name: Name) -> Option<Only<Val>> {
        self.note(Kind::Child, (table, name));
        self.world.children.get(&(table, name)).copied()
    }

    pub(crate) fn global_field(&self, table: Name, name: Name) -> Setters {
        self.note(Kind::GlobalField, (table, name));
        let setters = self.world.global_fields.get(&(table, name));
        setters.copied().unwrap_or_default()
    }

    pub(crate) fn has_methods(&self, table: Val) -> bool {
        self.note(Kind::Methods, table);
        self.world.with_methods.get(&table).is_some()
    }

    /// The previous round's value for a local in this file.
    pub(crate) fn local(&self, id: LocalId) -> Vals {
        let results = self.world.files.get(self.id as usize);
        let value = results.and_then(|results| results.locals.get(id as usize));
        value.copied().unwrap_or_default()
    }

    pub(crate) fn returns(&self, file: u32, function: FunctionId) -> &'p [Vals] {
        self.note(Kind::Returns, (file, function));
        self.note(Kind::File, file);
        let results = self.world.files.get(file as usize);
        let returns = results.and_then(|results| results.returns.get(function as usize));
        returns.map_or(&[], |returns| returns)
    }

    pub(crate) fn receiver(&self, file: u32, function: FunctionId) -> Option<Vals> {
        self.note(Kind::Receiver, (file, function));
        self.note(Kind::File, file);
        let results = self.world.files.get(file as usize)?;
        results.receivers.get(function as usize).copied()
    }

    /// File-wide dependencies include exports and parameter side effects.
    pub(crate) fn file(&self, file: u32) -> Option<&'p FileResults> {
        self.note(Kind::File, file);
        self.world.files.get(file as usize)
    }
}
