//! What is known about the tables of a project after a round, see [`crate::project`].
//!
//! Every file adds what it knows about a table, and a round changes only a few files. So a
//! [`World`] keeps the parts of the files apart, and puts only those together again that changed.
//! A file sees it as a [`Seen`], which notes what was looked at. If none of it changed, then
//! evaluating the file again would find the same.

use std::cell::RefCell;
use std::collections::hash_map;
use std::hash::{BuildHasher, Hash};

use rayon::prelude::*;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};

use crate::facts::{ExprId, FunctionId, LocalId, Name};
use crate::project::Target;
use crate::value::{Parents, Val, Vals};

/// Something of which several places know a part.
pub(crate) trait Join: Clone + PartialEq + Send + Sync {
    /// Adds what a later place knows.
    fn join(&mut self, later: &Self);
}

/// What a place means that sets a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Clarity {
    /// The field of one table.
    Only,
    /// A field that several tables of the file have in common, as long as nothing else sets it.
    Shared,
    /// It can be the field of one table or another.
    Several,
}

/// A field with everything that sets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Field {
    /// The place that defines it.
    pub file: u32,
    pub set: u32,
    /// The place with the lowest rank defines it: one that can mean no other table, then the file of
    /// the table, then files that are not tests, and then functions.
    pub rank: (Clarity, bool, bool, u8),
    /// What the file of the table assigns, or all files if it is the table of no file.
    pub value: Vals,
    /// What other files assign.
    pub foreign: Vals,
    /// What annotations say that it holds, which counts more than what code assigns.
    pub typed: Option<Vals>,
    /// How often the file of the table sets it.
    pub home_sets: u32,
    /// The other files that set it. If there are several, they mean different things.
    pub setters: Setters,
    /// Nothing says what the table is. Then what another file sets says nothing about the tables
    /// that this file has.
    pub is_guessed: bool,
    pub is_function: bool,
    pub takes_self: bool,
    /// What it hands on under the same name.
    pub alias: Option<Target>,
}

impl Field {
    pub(crate) fn value(&self) -> Vals {
        // A test can exchange a function for another one. The own file says what is meant.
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

    /// Whether the place that defines it means this field.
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

    /// Adds what the same file said in the round before.
    fn keep(&mut self, earlier: &Self) {
        if (earlier.rank, earlier.set) < (self.rank, self.set) {
            (self.rank, self.set) = (earlier.rank, earlier.set);
        }
        self.value.join(earlier.value);
        self.foreign.join(earlier.foreign);
        self.join_typed(earlier);
        self.home_sets = self.home_sets.max(earlier.home_sets);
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
        // Only what is set once can hand on something else.
        self.alias = match (self.home_sets, later.home_sets) {
            (0, 1) => later.alias,
            (1, 0) => self.alias,
            _ => None,
        };
        self.home_sets = self.home_sets.saturating_add(later.home_sets);
        self.setters.join(&later.setters);
        self.is_function |= later.is_function;
        self.takes_self |= later.takes_self;
    }
}

/// Where a table finds the fields that it does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Link {
    pub parents: Parents,
    pub metatables: Vals,
    /// Whether it was made by a function that makes classes, such as `class("Name")`.
    pub is_class: bool,
    /// Whether code sets fields whose names it does not say.
    pub is_computed: bool,
}

impl Join for Link {
    fn join(&mut self, later: &Self) {
        self.parents.join(later.parents);
        self.metatables.join(later.metatables);
        self.is_class |= later.is_class;
        self.is_computed |= later.is_computed;
    }
}

/// The class that a table is an instance of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Merged {
    /// `None` if it can be one of several. Then the table is one of its own after all.
    pub class: Option<Val>,
    /// The call that says so.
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

/// One value or several, of which none counts.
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

/// The files that set something global: those with tests, and the others.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Setters {
    normal: Option<Only<u32>>,
    test: Option<Only<u32>>,
    /// Whether all of them set it to a number, a text or `nil`.
    pub is_plain: bool,
}

/// What a file can say about a name that others set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetBy {
    Nobody,
    One(u32),
    Open,
}

impl Setters {
    /// Nobody knows which file sets it.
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

    /// Tests often set what a host program provides. This says nothing about the other files.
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

/// Something of which the first place decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct First<T>(pub T);

impl<T: Copy + PartialEq + Send + Sync> Join for First<T> {
    fn join(&mut self, _: &Self) {}
}

/// Everything that a file adds to the next [`World`]. All lists have a key only once.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FileResults {
    /// In the order of the text.
    pub fields: Vec<((Val, Name), Field)>,
    /// What tables hold without a name.
    pub elements: Vec<(Val, Vals)>,
    /// What the fields of a table hold together.
    pub held: Vec<(Val, Vals)>,
    pub links: Vec<(Val, Link)>,
    /// Tables that are instances of a class. What they have belongs to the class.
    pub merged: Vec<(Val, Merged)>,
    /// The table and name of each field that stands for its unknown value.
    pub nested: Vec<(Val, First<(Val, Name)>)>,
    /// Fields that tables have whose parent is this one. Under [`NONE`](crate::facts::NONE) are the
    /// metatables that lead to it.
    pub children: Vec<((Val, Name), Only<Val>)>,
    /// Fields of global variables that no file sets.
    pub global_fields: Vec<((Name, Name), Setters)>,
    /// Tables with a function that takes `self`.
    pub with_methods: Vec<(Val, First<()>)>,
    pub locals: Vec<Vals>,
    /// The results of each function.
    pub returns: Vec<Box<[Vals]>>,
    /// What `self` is in each function.
    pub receivers: Vec<Vals>,
    /// Metatables that functions give to their parameters, by function and position.
    pub parameter_links: Vec<((FunctionId, u32), Vals)>,
    pub export: Vals,
    /// Whether the steps did not last, so that something can be missing.
    pub is_spent: bool,
}

/// Puts entries with the same key together, in the order of the first ones.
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
    /// How much there is to put into the next [`World`].
    pub(crate) fn size(&self) -> usize {
        self.fields.len()
            + self.elements.len()
            + self.held.len()
            + self.links.len()
            + self.merged.len()
            + self.nested.len()
            + self.children.len()
    }

    /// Adds everything from the round before.
    pub(crate) fn keep(&mut self, earlier: &Self) {
        /// Joins two lists. What only the earlier one has goes to the end.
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

/// What the files know about one thing.
#[derive(Debug)]
enum Entry<V> {
    /// Only this file knows something.
    One(u32, V),
    Many(Box<Many<V>>),
}

#[derive(Debug)]
struct Many<V> {
    /// By the number of the file, and without a part if the file no longer has one.
    parts: Vec<(u32, Option<V>)>,
    /// How many parts are sorted. New ones are behind them, until all changes are there.
    sorted: usize,
    whole: V,
    is_open: bool,
}

/// What the files know about things of one kind.
#[derive(Debug)]
pub(crate) struct Shared<K, V>(FxHashMap<K, Entry<V>>);

impl<K, V> Default for Shared<K, V> {
    fn default() -> Self {
        Self(FxHashMap::default())
    }
}

/// A part that a file exchanges, or removes.
type Change<K, V> = (K, u32, Option<V>);

impl<K: Copy + Eq + Hash + Send + Sync, V: Join> Shared<K, V> {
    pub(crate) fn get(&self, key: &K) -> Option<&V> {
        Some(match self.0.get(key)? {
            Entry::One(_, value) => value,
            Entry::Many(many) => &many.whole,
        })
    }

    /// Exchanges parts, and returns the keys of what is different now, and how many parts were put
    /// together for that. A file has at most one change for a key.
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

/// What the parts of a list of a file become.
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
    // In the order of the list, not of the map.
    let gone = before.iter().filter(|(key, _)| known.contains_key(key));
    out.extend(gone.map(|(key, _)| (*key, file, None)));
}

/// What one round found out.
#[derive(Debug, Default)]
pub(crate) struct World {
    /// Whether what is not here is unknown. Before that, it may still turn up.
    pub is_settled: bool,
    /// Whether everything is known that files set.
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

/// The kinds of things that a file can look at.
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
    /// The export of a file and what its functions do to parameters.
    File,
}

/// Stands for something that a file looked at. If two things have the same, then a file is
/// evaluated once more than needed.
fn mark(kind: Kind, key: impl Hash) -> u64 {
    FxBuildHasher.hash_one((kind, key))
}

impl World {
    /// Takes the results of files in the order of their numbers. Returns marks of all that is
    /// different now, and how many steps it took.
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

/// The [`World`] as a file sees it.
#[derive(Debug)]
pub(crate) struct Seen<'p> {
    world: &'p World,
    /// The file.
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

    /// Everything that the file looked at. A change of its own results always counts too.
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

    /// What a variable of the file was in the round before.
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

    /// The results of a file, for what is not about one of its functions.
    pub(crate) fn file(&self, file: u32) -> Option<&'p FileResults> {
        self.note(Kind::File, file);
        self.world.files.get(file as usize)
    }
}
