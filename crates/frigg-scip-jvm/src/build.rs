//! Resolves the types in all declarations.
//!
//! The types of one declaration can need those of another one, so everything here is found out when
//! somebody asks for it, and then kept. What asks for itself is not known. The order of the first
//! questions is that of the files, so the result is always the same.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use frigg_scip::{Budget, Key, Name, Source};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ast::{ClassKind, Facts, Flags, MemberKind, Owner};
use crate::code;
use crate::project::{Above, Answer, Found, Project, Question, Signature, deeper, has_time};
use crate::types::{Args, Ty};
use crate::view::{Cache, View, World};

/// So many files keep what was found out about them, and so many answers are kept. Most of it is
/// needed again right away or never, and all of it would take more memory than the project.
const MAX_CACHES: usize = 500;
const MAX_MEANT: usize = 50_000;

/// More supertypes than this are not looked at. Real classes have up to a hundred.
pub(crate) const MAX_ABOVE: usize = 200;

pub(crate) struct Build<'p> {
    project: &'p Project,
    pub budget: &'p Budget,
    files: Vec<File<'p>>,
    caches: RefCell<FxHashMap<u32, Rc<Cache>>>,
    /// What is being found out right now.
    working: RefCell<FxHashSet<Key>>,
    /// How often an answer was not complete because of that.
    misses: Cell<u32>,
    /// Which of several things code means, as far as somebody asked.
    meant: RefCell<FxHashMap<Question, Option<Answer<'p>>>>,
}

struct File<'p> {
    path: Name,
    facts: Option<&'p Facts>,
}

/// What to do next to find everything above a class.
enum Step {
    Enter(Key, Args),
    /// All above the ones with these numbers was found.
    Leave(Range<usize>),
    Unknown,
}

impl Above {
    fn step(&mut self, ty: Ty) -> Step {
        match ty {
            Ty::Class(class, args) => return Step::Enter(class, args),
            Ty::Outside(path, _) => self.add_outside(path),
            _ => {
                self.is_open = true;
                self.is_unknown = true;
            }
        }
        Step::Unknown
    }
}

impl<'p> Build<'p> {
    pub(crate) fn new(
        project: &'p Project,
        sources: &'p [Source<Facts>],
        budget: &'p Budget,
    ) -> Self {
        let files = sources.iter().map(|source| File {
            path: Name::of(&source.path),
            facts: source.facts.as_ref(),
        });
        Self {
            project,
            budget,
            files: files.collect(),
            caches: RefCell::default(),
            working: RefCell::default(),
            misses: Cell::new(0),
            meant: RefCell::default(),
        }
    }

    /// Finds out everything.
    pub(crate) fn all(&self) {
        let keys = || {
            let files = self.files.iter();
            files.filter_map(|file| self.project.files.get(&file.path))
        };
        for class in keys().flat_map(|keys| &keys.classes) {
            self.above(*class);
            if !has_time(self.budget, 0) {
                return;
            }
        }
        for member in keys().flat_map(|keys| &keys.members) {
            self.signature(*member);
            if !has_time(self.budget, 0) {
                return;
            }
        }
        for class in keys().flat_map(|keys| &keys.classes) {
            // Those that needed something else that was being found out at first.
            self.above(*class);
            self.function(*class);
        }
        for member in keys().flat_map(|keys| &keys.members) {
            self.infer(*member);
            if !has_time(self.budget, 0) {
                return;
            }
        }
    }

    pub(crate) fn misses(&self) -> u32 {
        self.misses.get()
    }

    fn miss(&self) {
        self.misses.set(self.misses.get() + 1);
    }

    /// Finds out something about a declaration, unless that is what somebody does already.
    fn work<T>(&self, key: Key, find: impl FnOnce() -> Option<T>) -> Option<T> {
        if !self.working.borrow_mut().insert(key) {
            self.miss();
            return None;
        }
        let found = deeper(self.budget, find).flatten();
        self.working.borrow_mut().remove(&key);
        if found.is_none() {
            self.miss();
        }
        found
    }

    /// Does something with the view of a file.
    fn look<T>(&self, number: u32, find: impl FnOnce(&View<'_, 'p>) -> T) -> Option<T> {
        let file = self.files.get(number as usize)?;
        let mut caches = self.caches.borrow_mut();
        if caches.len() > MAX_CACHES {
            caches.clear();
        }
        let cache = caches.entry(number).or_default().clone();
        drop(caches);
        let view = View::new(World::Partial(self), file.path, file.facts?, &cache)?;
        Some(find(&view))
    }

    fn header(&self, key: Key) {
        let Some(class) = self.project.classes.get(&key) else {
            return;
        };
        if class.types.get().is_none() {
            let types = self.work(key, || {
                self.look(class.file, |view| {
                    view.resolve_header(class.index, &mut |_, _| ())
                })
            });
            if let Some(types) = types {
                // Nobody else can have set it.
                let _ = class.types.set(types);
            }
        }
    }

    fn above(&self, key: Key) -> Option<Arc<Above>> {
        let entry = self.project.classes.get(&key)?;
        if let Some(above) = entry.above.get() {
            return Some(above.clone());
        }
        let misses = self.misses();
        let parameters = entry.info.parameters.clone();
        let own = parameters.iter().map(|own| Ty::Parameter(own.key));
        let mut stack = vec![Step::Enter(key, Args::new(own).unwrap_or_default())];
        let mut above = Above {
            parameters,
            ..Above::default()
        };
        let mut seen = FxHashSet::default();
        // What is not known has no entry, but its place.
        let mut found = Vec::new();
        let mut done = Vec::new();
        while let Some(next) = stack.pop() {
            let (class, args) = match next {
                Step::Enter(class, args) if seen.insert(class) => (class, args),
                Step::Enter(..) => continue,
                Step::Unknown => {
                    done.push(None);
                    continue;
                }
                Step::Leave(places) => {
                    done.extend(places.rev().map(Some));
                    continue;
                }
            };
            // An `expect` class and its `actual` ones are one class, and repeat what is above it.
            let start = found.len();
            let mut supers = Vec::new();
            let mut same = vec![class];
            for actual in self.project.actuals.get(&class).into_iter().flatten() {
                if self.project.classes.has(actual) {
                    if seen.insert(*actual) {
                        same.push(*actual);
                    }
                    continue;
                }
                // `actual typealias A = B`.
                self.signature(*actual);
                let alias = self.project.members.get(actual)?;
                let ty = alias.types.get().and_then(|types| types.ty.as_ref());
                match ty.map(|ty| ty.with(&alias.info.parameters, &args)) {
                    Some(ty) => above.aliased.push((class, ty)),
                    None => supers.push(above.step(Ty::Unknown)),
                }
            }
            let mut is_cut = false;
            // What the platforms add stands between the types of the `expect` class.
            for class in same.iter().skip(1).chain(&same[..1]) {
                self.header(*class);
                let entry = self.project.classes.get(class)?;
                let types = entry.types.get();
                let above_it = types.map_or(&[][..], |types| &types.supers);
                let sizes = above_it.iter().map(|ty| 1 + ty.size() as usize);
                let work = 1 + sizes.sum::<usize>() + args.size() as usize;
                is_cut |= found.len() + same.len() > MAX_ABOVE || !has_time(self.budget, work * 16);
                if is_cut {
                    break;
                }
                if types.is_none() {
                    self.miss();
                    above.is_open = true;
                    above.is_unknown = true;
                }
                let flags = entry.info.flags;
                above.is_expected |= flags.has(Flags::EXPECT);
                // The `expect` class is in a file that cannot be read.
                let is_lonely =
                    flags.has(Flags::ACTUAL) && !self.project.expected.contains_key(class);
                if flags.has(Flags::BROKEN) || is_lonely {
                    above.is_open = true;
                    above.is_unknown = true;
                    above.is_cut = true;
                }
                above.has_more |= flags.has(Flags::GENERATED_MEMBERS);
                for ty in above_it {
                    let ty = ty.with(&entry.info.parameters, &args);
                    supers.push(above.step(ty));
                }
            }
            if is_cut {
                above.is_open = true;
                above.is_unknown = true;
                above.is_cut = true;
                done = (0..found.len()).rev().map(Some).collect();
                break;
            }
            found.extend(same.into_iter().map(|class| (class, args.clone())));
            stack.push(Step::Leave(start..found.len()));
            let mut once = FxHashSet::default();
            supers.retain(|step| match step {
                Step::Enter(class, _) => once.insert(*class),
                _ => true,
            });
            // The last one is followed first.
            stack.extend(supers);
        }
        // In this order every class comes before all those above it.
        for index in done.into_iter().rev() {
            match index {
                Some(index) => above.classes.push(found[index].clone()),
                None => {
                    let count = above.classes.len() as u32;
                    above.certain.get_or_insert(count);
                }
            }
        }
        if let Some(known) = &self.project.known
            && seen.insert(known.object)
        {
            above.classes.push((known.object, Args::NONE));
        }
        let is_other = |(class, _): &(Key, Args)| {
            let info = self.project.classes.get(class).map(|class| &class.info);
            info.is_some_and(|info| {
                info.kind != ClassKind::Interface && info.package != entry.info.package
            })
        };
        let near = above.classes.iter().position(is_other);
        above.near = near.unwrap_or(above.classes.len()) as u32;
        let above = Arc::new(above);
        if misses == self.misses() {
            let _ = entry.above.set(above.clone());
        }
        Some(above)
    }

    /// Counts the memory for types that are kept. Many can be copies of a large one.
    fn keep<'t>(&self, types: impl IntoIterator<Item = &'t Ty>) {
        let size = types.into_iter().map(Ty::size).sum::<u32>();
        let _ = self.budget.spend(size as usize * 32);
    }

    fn signature(&self, key: Key) {
        let Some(member) = self.project.members.get(&key) else {
            return;
        };
        if member.types.get().is_none() {
            let types = self.work(key, || {
                self.look(member.file, |view| {
                    view.resolve_signature(member.index, &mut |_, _| ())
                })
            });
            if let Some(types) = types {
                let Signature { values, ty, .. } = &types;
                let others = types.receiver.as_deref().into_iter().chain(&types.bounds);
                self.keep(values.iter().chain(ty).chain(others));
                let _ = member.types.set(types);
            }
        }
    }

    /// Looks for the only method that an interface leaves to others.
    fn function(&self, key: Key) {
        let Some(class) = self.project.classes.get(&key) else {
            return;
        };
        if class.info.kind != ClassKind::Interface || class.function.get().is_some() {
            return;
        }
        let Some(above) = self.above(key) else {
            return;
        };
        let _ = class.function.set(self.only_abstract(&above));
    }

    fn only_abstract(&self, above: &Above) -> Option<Found> {
        if above.is_cut {
            return None;
        }
        // Every object has these.
        let mut done = FxHashSet::default();
        for (name, count) in [("equals", 1), ("hashCode", 0), ("toString", 0)] {
            done.insert((Name::of(name), count));
        }
        let mut only = None;
        for (class, args) in &above.classes {
            let abstracts = self.project.abstracts.get(class);
            for member in abstracts.into_iter().flatten() {
                if !has_time(self.budget, 4) {
                    return None;
                }
                let info = &self.project.members.get(member)?.info;
                if !done.insert((info.name, info.values.len())) {
                    continue;
                }
                if !has_time(self.budget, above.classes.len() * 4) {
                    return None;
                }
                if self.has_default(above, *class, info.name, info.values.len()) {
                    continue;
                }
                if only.is_some() {
                    return None;
                }
                only = Some(Found {
                    member: *member,
                    class: *class,
                    args: args.clone(),
                    is_doubtful: false,
                    is_far: false,
                });
            }
        }
        only
    }

    /// Whether a class in front of another one has a body for its method.
    fn has_default(&self, above: &Above, of: Key, name: Name, count: usize) -> bool {
        let before = above.classes.iter().take_while(|(class, _)| *class != of);
        let mut before = before.map(|(class, _)| *class);
        before.any(|class| {
            let question = Question::Own { class, name };
            let Some(Answer::Keys(own)) = self.project.answer(&question, self.budget) else {
                return false;
            };
            own.iter().any(|member| {
                let member = self.project.members.get(member);
                member.is_some_and(|member| {
                    let info = &member.info;
                    info.values.len() == count && !info.flags.has(Flags::ABSTRACT)
                })
            })
        })
    }

    /// Finds the type of a member that only its code tells.
    fn infer(&self, key: Key) {
        let Some(member) = self.project.members.get(&key) else {
            return;
        };
        self.signature(key);
        let is_broken = member.info.flags.has(Flags::BROKEN);
        let is_written = member.types.get().is_some_and(|types| types.ty.is_some());
        let is_value = matches!(member.info.kind, MemberKind::Method | MemberKind::Property);
        if is_written || !is_value || member.inferred.get().is_some() {
            return;
        }
        let find = |view: &View<'_, 'p>| {
            // What a local class declares can depend on variables, which are not known here.
            let mut owner = view.facts.members[member.index.at()].owner;
            while let Owner::Class(class) = owner {
                owner = view.facts.classes[class.at()].owner;
            }
            match owner {
                Owner::File if !is_broken => code::infer(view, member.index),
                _ => Ty::Unknown,
            }
        };
        let ty = self.work(key, || self.look(member.file, find));
        let ty = ty.map(|ty| match member.info.flags.has(Flags::PRIVATE) {
            true => ty,
            false => self.without_anonymous(ty),
        });
        // If it needs itself, whoever started with it sets it.
        if let Some(ty) = ty {
            self.keep([&ty]);
            let _ = member.inferred.set(Box::new(ty));
        } else if !self.working.borrow().contains(&key) {
            let _ = member.inferred.set(Box::default());
        }
    }

    /// Others see an anonymous object as what it extends.
    fn without_anonymous(&self, ty: Ty) -> Ty {
        let Ty::Class(key, _) = &ty else {
            return ty;
        };
        let class = self.project.classes.get(key);
        let Some(class) = class.filter(|class| class.info.kind == ClassKind::Anonymous) else {
            return ty;
        };
        self.header(*key);
        let supers = class.types.get().map_or(&[][..], |types| &types.supers);
        match (supers, &self.project.known) {
            ([only], _) => only.clone(),
            ([], Some(known)) => Ty::Class(known.object, Args::NONE),
            _ => Ty::Unknown,
        }
    }

    pub(crate) fn ask(&self, question: &Question) -> Option<Answer<'p>> {
        match question {
            Question::Header(class) => self.header(*class),
            Question::Above(class) => return self.above(*class).map(Answer::Above),
            Question::Find {
                class,
                name,
                language,
            } => {
                let above = self.above(*class)?;
                return self.project.find(&above, *name, *language, self.budget);
            }
            Question::Member(member) => self.signature(*member),
            Question::Type(member) => self.infer(*member),
            Question::Bound(parameter) => {
                let (declarer, _) = self.project.parameters.get(parameter)?;
                match self.project.classes.has(declarer) {
                    true => self.header(*declarer),
                    false => self.signature(*declarer),
                }
            }
            Question::Function(class) => self.function(*class),
            Question::Class { .. } | Question::Functions { .. } | Question::Actuals { .. } => {
                if let Some(known) = self.meant.borrow().get(question) {
                    return known.clone();
                }
                let answer = self.project.answer(question, self.budget);
                if has_time(self.budget, 64) {
                    let mut meant = self.meant.borrow_mut();
                    if meant.len() > MAX_MEANT {
                        meant.clear();
                    }
                    meant.insert(question.clone(), answer.clone());
                }
                return answer;
            }
            _ => {}
        }
        self.project.answer(question, self.budget)
    }
}
