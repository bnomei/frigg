//! The project as one file sees it: classes with their parents, traits and members.

use frigg_scip::{Budget, Key, Name, View};
use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use crate::Php;
use crate::facts::{ClassKind, Header, Space, Visibility};
use crate::project::{
    Answer, ClassEntry, ConstantEntry, FunctionEntry, Global, Keys, MemberEntry, Question,
};
use crate::types::{Scope, Ty, class_name};

/// How many classes that use a trait are looked at.
const MAX_USERS: usize = 50;

/// How many classes can be between a class and the end of its parents. Real ones have about ten.
const MAX_ANCESTORS: usize = 500;

/// How many interfaces with the same method are compared.
const MAX_INTERFACES: usize = 16;

/// What it takes to find a class and to fill in its type parameters, in steps of the budget.
const CLASS: usize = 16;

/// Asks what a file wants to know.
#[derive(Clone, Copy)]
pub(crate) struct ProjectView<'v, 'c> {
    view: &'c View<'v, Php>,
    /// The file.
    pub path: Name,
    pub budget: &'v Budget,
}

/// What a name leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice<T> {
    One(T),
    /// The project can have it, but nothing says which declaration is meant.
    Unclear,
    Nothing,
}

/// What the type parameters of a class stand for.
pub(crate) type Bindings = Vec<(Name, Ty)>;

/// A class with what its type parameters stand for.
#[derive(Debug, Clone)]
pub(crate) struct Instance<'v> {
    pub class: &'v ClassEntry,
    pub bindings: Bindings,
    /// The class that `self` stands for. For a trait it is the one that uses it.
    pub own: Name,
}

impl<'v> Instance<'v> {
    /// The class without anything about its type parameters.
    pub(crate) fn itself(class: &'v ClassEntry) -> Self {
        Self {
            class,
            bindings: Vec::new(),
            own: class.header.name,
        }
    }
}

/// A member that was found through a class.
#[derive(Debug, Clone)]
pub(crate) struct Found<'v> {
    /// The class that declares it.
    pub of: Instance<'v>,
    pub member: &'v MemberEntry,
    /// Whether something else fits as well, such as the same member in another declaration of the
    /// class, or in another trait.
    pub is_unsure: bool,
    /// The object that the code of the member works on, if it is another one than the object that
    /// it was found through.
    pub inner: Option<Ty>,
}

#[derive(Debug, Clone)]
pub(crate) enum Lookup<'v> {
    Found(Found<'v>),
    /// It can come from somewhere that the repository does not show.
    Open,
    /// The class and all of its parents are known, and none of them has it.
    Missing,
}

/// What a search is for.
#[derive(Clone, Copy)]
struct Wanted {
    space: Space,
    name: Name,
    /// Whether it is one that only comments declare.
    is_doc: bool,
    /// The class of the code that asks. Only there private members count.
    from: Option<Name>,
}

/// Declarations that fit equally well. Only one that all of them agree on is certain.
#[derive(Default)]
struct Fitting<'v>(Option<Found<'v>>);

impl<'v> Fitting<'v> {
    fn add(&mut self, found: Found<'v>) {
        let Some(known) = &mut self.0 else {
            self.0 = Some(found);
            return;
        };
        known.is_unsure |= found.is_unsure || known.member.key != found.member.key;
        if known.of.bindings != found.of.bindings {
            // What is not bound is unknown.
            known.of.bindings.clear();
        }
        if known.inner != found.inner {
            known.inner = Some(Ty::Unknown);
        }
    }
}

#[derive(Default)]
struct Search {
    visited: FxHashSet<Key>,
    /// Whether a parent is not in the repository.
    is_open: bool,
    /// Whether a trait is not. It hardly has a method with the name of one that is known.
    has_unknown_trait: bool,
}

impl<T> Choice<T> {
    pub(crate) fn map<U>(self, map: impl FnOnce(T) -> U) -> Choice<U> {
        match self {
            Self::One(value) => Choice::One(map(value)),
            Self::Unclear => Choice::Unclear,
            Self::Nothing => Choice::Nothing,
        }
    }
}

impl<'v, 'c> ProjectView<'v, 'c> {
    pub(crate) fn new(view: &'c View<'v, Php>, path: &str) -> Self {
        Self {
            view,
            path: Name::of(path),
            budget: view.budget(),
        }
    }

    pub(crate) fn ask(&self, question: Question) -> Option<Answer<'v>> {
        self.view.ask(question)
    }

    /// The keys of what the file itself declares. `None` if that is not known.
    pub(crate) fn own_keys(&self) -> Option<&'v Keys> {
        match self.view.ask(Question::File(self.path))? {
            Answer::File(keys) => Some(keys),
            _ => None,
        }
    }

    fn global(&self, of: Global, name: Name) -> Choice<Answer<'v>> {
        let mut answer = self.view.ask(Question::Global((of, name)));
        if matches!(answer, Some(Answer::Several)) {
            let from = self.path;
            answer = self.view.ask(Question::Choice { of, name, from });
        }
        match answer {
            Some(Answer::Unclear | Answer::Several) => Choice::Unclear,
            Some(answer) => Choice::One(answer),
            None if self.budget.is_spent() => Choice::Unclear,
            None => Choice::Nothing,
        }
    }

    /// Finds a class by its full name.
    pub(crate) fn class(&self, name: Name) -> Choice<&'v ClassEntry> {
        let mut name = name;
        // An alias of an alias is rare, and they can go round in circles.
        for _ in 0..4 {
            match self.global(Global::Class, name) {
                Choice::One(Answer::Class(class)) => return Choice::One(class),
                Choice::One(Answer::Alias(class)) => name = class,
                Choice::Nothing => return Choice::Nothing,
                _ => return Choice::Unclear,
            }
        }
        Choice::Unclear
    }

    pub(crate) fn function(&self, name: Name) -> Choice<&'v FunctionEntry> {
        match self.global(Global::Function, name) {
            Choice::One(Answer::Function(function)) => Choice::One(function),
            Choice::Nothing => Choice::Nothing,
            _ => Choice::Unclear,
        }
    }

    pub(crate) fn constant(&self, name: Name) -> Choice<&'v ConstantEntry> {
        match self.global(Global::Constant, name) {
            Choice::One(Answer::Constant(constant)) => Choice::One(constant),
            Choice::Nothing => Choice::Nothing,
            _ => Choice::Unclear,
        }
    }

    pub(crate) fn class_at(&self, key: Key) -> Option<&'v ClassEntry> {
        match self.view.ask(Question::Class(key))? {
            Answer::Class(class) => Some(class),
            _ => None,
        }
    }

    /// Whether any class of the project has a member with this name.
    pub(crate) fn is_declared(&self, space: Space, name: Name) -> bool {
        self.view.ask(Question::Declared((space, name))).is_some()
    }

    /// The class with a name, and with what a type says about its type parameters.
    pub(crate) fn instance(&self, name: Name, arguments: &[Ty]) -> Choice<Instance<'v>> {
        match self.class(name) {
            Choice::One(class) => Choice::One(Instance {
                class,
                bindings: bind(&class.header, arguments),
                own: class.header.name,
            }),
            Choice::Unclear => Choice::Unclear,
            Choice::Nothing => Choice::Nothing,
        }
    }

    /// All declarations of a class in its file. Usually it is one.
    fn variants(&self, instance: &Instance<'v>) -> SmallVec<[&'v ClassEntry; 1]> {
        let mut variants = SmallVec::new();
        variants.push(instance.class);
        if let Some(first) = instance.class.others.first() {
            let others = instance.class.others.iter();
            let others = others.take_while(|_| self.budget.spend(CLASS));
            debug_assert_ne!(*first, instance.class.key);
            variants.extend(others.filter_map(|key| self.class_at(*key)));
        }
        variants
    }

    /// What a class itself says about a member.
    fn own_member(&self, instance: &Instance<'v>, wanted: Wanted) -> Option<Found<'v>> {
        let Wanted {
            space,
            name,
            is_doc,
            ..
        } = wanted;
        let mut found = None::<Found<'v>>;
        for class in self.variants(instance) {
            let of = class.key;
            let question = Question::Member {
                of,
                space,
                name,
                is_doc,
            };
            let Some(Answer::Member(member)) = self.view.ask(question) else {
                continue;
            };
            match &mut found {
                Some(found) => found.is_unsure = true,
                None => {
                    found = Some(Found {
                        of: Instance {
                            class,
                            ..instance.clone()
                        },
                        member,
                        is_unsure: member.is_repeated,
                        inner: None,
                    });
                }
            }
        }
        found
    }

    /// The member of this name that the code of a class itself declares.
    pub(crate) fn declared_by(
        &self,
        instance: &Instance<'v>,
        space: Space,
        name: Name,
    ) -> Option<Found<'v>> {
        let found = self.first_own(instance, space, name)?;
        (!found.is_unsure && !found.member.facts.is_private()).then_some(found)
    }

    /// The first member of this name that the code of a class declares, also if there are others.
    pub(crate) fn first_own(
        &self,
        instance: &Instance<'v>,
        space: Space,
        name: Name,
    ) -> Option<Found<'v>> {
        let wanted = Wanted {
            space,
            name,
            is_doc: false,
            from: None,
        };
        self.own_member(instance, wanted)
    }

    /// The class of the project that a value has, if it is only one.
    pub(crate) fn class_of(&self, ty: &Ty) -> Option<Key> {
        let mut classes = ty.alternatives().iter().filter_map(|part| match part {
            Ty::Class((name, _)) => Some(*name),
            _ => None,
        });
        let (Some(only), None) = (classes.next(), classes.next()) else {
            return None;
        };
        match self.class(only) {
            Choice::One(class) if !class.is_php && class.others.is_empty() => Some(class.key),
            _ => None,
        }
    }

    /// The types that a class is made from, with its own type parameters filled in. They are `None`
    /// if the declarations of the class do not agree.
    fn related(
        &self,
        instance: &Instance<'v>,
        types: impl Fn(&'v Header) -> &'v [Ty],
    ) -> Option<Vec<Ty>> {
        let wanted = types(&instance.class.header);
        let mut variants = self.variants(instance).into_iter();
        if !variants.all(|class| types(&class.header) == wanted) {
            return None;
        }
        if !self.budget.spend(wanted.len() * CLASS) {
            return None;
        }
        let fill = |ty: &Ty| self.fill(ty, instance);
        Some(wanted.iter().map(fill).collect())
    }

    /// Replaces what depends on the class: its type parameters, and `self` in a trait.
    pub(crate) fn fill(&self, ty: &Ty, of: &Instance<'v>) -> Ty {
        let filled = ty.map(&mut |part| match part {
            Ty::Parameter((Scope::Class, name)) => {
                let mut bindings = of.bindings.iter();
                let bound = bindings.find(|(known, _)| known == name);
                Some(bound.map_or(Ty::Unknown, |(_, ty)| ty.clone()))
            }
            Ty::Own => Some(Ty::class(of.own)),
            Ty::Parent => {
                let parent = match self.instance(of.own, &[]) {
                    Choice::One(user) => user.class.header.parents.first().cloned(),
                    _ => None,
                };
                Some(parent.unwrap_or(Ty::Unknown))
            }
            _ => None,
        });
        filled.limited()
    }

    /// Instances of the classes in a list of types. Sets `is_unknown` if one is not known.
    fn instances(&self, types: Option<Vec<Ty>>, is_unknown: &mut bool) -> Vec<Instance<'v>> {
        let Some(types) = types else {
            *is_unknown = true;
            return Vec::new();
        };
        let mut found = Vec::new();
        for ty in types {
            let Ty::Class((name, arguments)) = ty else {
                continue;
            };
            match self.instance(name, &arguments) {
                Choice::One(instance) => found.push(instance),
                Choice::Unclear | Choice::Nothing => *is_unknown = true,
            }
        }
        found
    }

    fn enter(&self, instance: &Instance<'v>, search: &mut Search) -> bool {
        if search.visited.len() >= MAX_ANCESTORS || !self.budget.spend(CLASS) {
            search.is_open = true;
            return false;
        }
        search.visited.insert(instance.class.key)
    }

    /// Searches the real members of a class, its traits, its parents and its interfaces.
    fn search(
        &self,
        instance: &Instance<'v>,
        wanted: Wanted,
        search: &mut Search,
    ) -> Option<Found<'v>> {
        // The parents are walked in a loop, because a chain of them can be long.
        let mut line = Vec::new();
        let mut next = Some(instance.clone());
        // A trait only asks for its abstract methods, and what a class inherits can be the answer.
        let mut asked_for = None;
        while let Some(instance) = next.take() {
            if !self.enter(&instance, search) {
                break;
            }
            let is_visible = |found: &Found<'v>| {
                let is_own = || wanted.from == Some(found.of.own);
                line.is_empty() || !found.member.facts.is_private() || is_own()
            };
            let own = self.own_member(&instance, wanted);
            if let Some(found) = own.filter(is_visible) {
                return Some(found);
            }
            if let Some(found) = self.search_traits(&instance, wanted, search)
                && is_visible(&found)
            {
                if !found.member.facts.is_abstract {
                    return Some(found);
                }
                asked_for = asked_for.or(Some(found));
            }
            if search.is_open {
                return None;
            }
            if instance.class.header.kind != ClassKind::Interface {
                let parents = self.related(&instance, |class| &class.parents);
                next = self
                    .instances(parents, &mut search.is_open)
                    .into_iter()
                    .next();
            }
            line.push(instance);
        }
        // A parent that is not known can have it, and it would come first.
        if search.is_open || asked_for.is_some() {
            return asked_for.filter(|_| !search.is_open);
        }
        // Interfaces come last, because classes implement what they declare.
        let mut waiting = line;
        waiting.reverse();
        let mut found = Vec::new();
        while let Some(instance) = waiting.pop() {
            let is_interface = instance.class.header.kind == ClassKind::Interface;
            if is_interface && let Some(own) = self.own_member(&instance, wanted) {
                found.push(own);
                continue;
            }
            let interfaces = self.related(&instance, |class| match is_interface {
                true => &class.parents,
                false => &class.interfaces,
            });
            let interfaces = self.instances(interfaces, &mut search.is_open);
            for interface in interfaces.into_iter().rev() {
                if self.enter(&interface, search) {
                    waiting.push(interface);
                }
            }
        }
        if found.len() > MAX_INTERFACES {
            search.is_open = true;
            return None;
        }
        // An interface replaces what the one that it extends has.
        let names = found
            .iter()
            .map(|found| found.of.class.header.name)
            .collect::<Vec<_>>();
        let mut fitting = Fitting::default();
        for (found, own) in found.into_iter().zip(&names) {
            let mut others = names.iter().filter(|other| *other != own);
            if !others.any(|other| self.is_a(*other, *own) == Some(true)) {
                fitting.add(found);
            }
        }
        fitting.0
    }

    /// Searches the traits of a class. They can use traits as well.
    ///
    /// PHP takes nothing from two traits that have the same method, so none of them comes first. An
    /// abstract method is what a trait asks for, and gives way to a real one.
    fn search_traits(
        &self,
        user: &Instance<'v>,
        wanted: Wanted,
        search: &mut Search,
    ) -> Option<Found<'v>> {
        let mut real = Fitting::default();
        let mut asked_for = Fitting::default();
        let mut visited = FxHashSet::default();
        let mut waiting = vec![(user.clone(), wanted.name)];
        while let Some((instance, name)) = waiting.pop() {
            let Header { traits, rules, .. } = &instance.class.header;
            if traits.is_empty() {
                continue;
            }
            let rules = match wanted.space {
                Space::Method => &rules[..],
                Space::Property | Space::Constant => &[],
            };
            let work = rules
                .iter()
                .map(|rule| 1 + rule.instead_of.len())
                .sum::<usize>();
            if !self.budget.spend(1 + work * traits.len()) {
                search.is_open = true;
                return None;
            }
            let traits = self.related(&instance, |class| &class.traits);
            for mut used in self.instances(traits, &mut search.has_unknown_trait) {
                used.own = user.own;
                let own_name = used.class.header.name;
                let is_replaced = rules
                    .iter()
                    .any(|rule| rule.method == name && rule.instead_of.contains(&own_name));
                let aliases = rules.iter().filter(|rule| {
                    rule.alias == Some(name) && rule.of.is_none_or(|of| of == own_name)
                });
                let names = aliases.map(|rule| rule.method);
                for name in names.chain((!is_replaced).then_some(name)) {
                    if visited.len() >= MAX_ANCESTORS {
                        search.is_open = true;
                        return None;
                    }
                    match self.own_member(&used, Wanted { name, ..wanted }) {
                        Some(found) if !found.member.facts.is_abstract => real.add(found),
                        found => {
                            found.into_iter().for_each(|found| asked_for.add(found));
                            if visited.insert((used.class.key, name)) {
                                waiting.push((used.clone(), name));
                            }
                        }
                    }
                }
            }
        }
        real.0.or(asked_for.0)
    }

    /// The property that the comment of a class declares, if the class is below the one with the
    /// real property. It says more about the same thing. A real method has code to look at, so that
    /// one stays.
    fn described_below(
        &self,
        instance: &Instance<'v>,
        wanted: Wanted,
        real: Name,
    ) -> Option<Found<'v>> {
        let mut next = (wanted.space == Space::Property).then(|| instance.clone());
        for _ in 0..MAX_ANCESTORS {
            let class = next.filter(|class| class.own != real && self.budget.spend(1))?;
            if class.class.header.has_doc_members
                && let Some(found) = self.own_member(
                    &class,
                    Wanted {
                        is_doc: true,
                        ..wanted
                    },
                )
            {
                return Some(found);
            }
            let parents = self.related(&class, |class| &class.parents);
            next = self.instances(parents, &mut false).into_iter().next();
        }
        None
    }

    /// Finds a member of an object or class.
    pub(crate) fn member(
        &self,
        instance: &Instance<'v>,
        space: Space,
        name: Name,
        from: Option<Name>,
    ) -> Lookup<'v> {
        match self.any_member(instance, space, name, from) {
            Lookup::Found(found) if found.is_unsure => Lookup::Open,
            lookup => lookup,
        }
    }

    /// Finds a member, which can be one of several that fit.
    fn any_member(
        &self,
        instance: &Instance<'v>,
        space: Space,
        name: Name,
        from: Option<Name>,
    ) -> Lookup<'v> {
        let wanted = Wanted {
            space,
            name,
            is_doc: false,
            from,
        };
        let mut search = Search::default();
        let real = self.search(instance, wanted, &mut search);
        // A class can answer to every name. Such a method gets the names that the code around
        // must not use as well.
        let has_magic = || {
            let magic: &[&str] = match space {
                Space::Method => &["__call", "__callstatic"],
                Space::Property => &["__get", "__set"],
                Space::Constant => &[],
            };
            let mut search = Search::default();
            let has_one = magic.iter().any(|name| {
                let wanted = Wanted {
                    space: Space::Method,
                    name: class_name(name),
                    ..wanted
                };
                search = Search::default();
                self.search(instance, wanted, &mut search).is_some()
            });
            (has_one || !search.is_open).then_some(has_one)
        };
        if let Some(found) = real {
            let is_allowed = self.is_allowed(&found, from);
            let has_magic = if is_allowed == Some(true) {
                Some(false)
            } else {
                has_magic()
            };
            match has_magic {
                _ if self.budget.is_spent() => return Lookup::Open,
                Some(false) => {
                    return Lookup::Found(
                        self.described_below(instance, wanted, found.of.own)
                            .unwrap_or(found),
                    );
                }
                Some(true) if is_allowed.is_some() => {}
                _ => return Lookup::Open,
            }
        }
        if self.budget.is_spent() {
            return Lookup::Open;
        }
        let is_open = search.is_open || search.has_unknown_trait;
        if space == Space::Constant {
            return if is_open {
                Lookup::Open
            } else {
                Lookup::Missing
            };
        }
        // What only comments declare works through `__call` and `__get`.
        let described = Wanted {
            is_doc: true,
            ..wanted
        };
        if let Some(found) = self.search(instance, described, &mut Search::default()) {
            return Lookup::Found(found);
        }
        let mut mixins = Vec::new();
        let is_complete = self.ancestors(instance, &mut |ancestor| {
            if !ancestor.class.header.mixins.is_empty() {
                mixins.extend(
                    self.related(ancestor, |class| &class.mixins)
                        .unwrap_or_default(),
                );
            }
            true
        });
        // The mixin of a trait is a class that uses it.
        let is_trait_itself =
            instance.class.header.kind == ClassKind::Trait && from == Some(instance.own);
        let mut fitting = Fitting::default();
        let mut has_unknown_mixin = false;
        for mixin in mixins {
            // A mixin of a mixin does not count, so that this ends.
            let Ty::Class((name, arguments)) = mixin else {
                continue;
            };
            if !self.budget.spend(CLASS * 2) {
                return Lookup::Open;
            }
            let Choice::One(mixin) = self.instance(name, &arguments) else {
                has_unknown_mixin = true;
                continue;
            };
            if mixin.class.key == instance.class.key {
                continue;
            }
            let mut search = Search::default();
            let found =
                self.search(&mixin, wanted, &mut search)
                    .filter(|found| match is_trait_itself {
                        true => !found.member.facts.is_private(),
                        false => found.member.facts.visibility == Visibility::Public,
                    });
            match found {
                Some(mut found) => {
                    found.inner = match self.hands_out_itself(instance) {
                        Some(true) => None,
                        Some(false) => Some(Ty::Class((name, arguments))),
                        None => Some(Ty::Unknown),
                    };
                    fitting.add(found);
                }
                None => has_unknown_mixin |= search.is_open,
            }
        }
        if self.budget.is_spent() {
            return Lookup::Open;
        }
        if let Some(found) = fitting.0 {
            return Lookup::Found(found);
        }
        if has_unknown_mixin {
            return Lookup::Open;
        }
        if is_open || !is_complete {
            return Lookup::Open;
        }
        if is_trait_itself && let Some(found) = self.member_of_users(instance, wanted) {
            return found;
        }
        if has_magic() != Some(false) || self.budget.is_spent() {
            Lookup::Open
        } else {
            Lookup::Missing
        }
    }

    /// Finds a member that a trait expects from the classes that use it. All of them have to get it
    /// from the same place. `None` if there are no such classes.
    fn member_of_users(&self, of: &Instance<'v>, wanted: Wanted) -> Option<Lookup<'v>> {
        let mut waiting = vec![of.class.header.name];
        let mut visited = FxHashSet::default();
        let mut common = None::<Found<'v>>;
        while let Some(name) = waiting.pop() {
            let Some(Answer::Users(users)) = self.view.ask(Question::Users(name)) else {
                continue;
            };
            for user in users {
                if !self.budget.spend(CLASS) {
                    return Some(Lookup::Open);
                }
                if !visited.insert(*user) {
                    continue;
                }
                if visited.len() > MAX_USERS {
                    return Some(Lookup::Open);
                }
                let Choice::One(class) = self.class(*user) else {
                    return Some(Lookup::Open);
                };
                if class.header.kind == ClassKind::Trait {
                    waiting.push(*user);
                    continue;
                }
                let user = Instance::itself(class);
                let wanted = Wanted {
                    from: Some(user.own),
                    ..wanted
                };
                let mut search = Search::default();
                let found = self.search(&user, wanted, &mut search);
                let known = common.as_ref().map(|known| known.member.key);
                match found.filter(|_| !search.has_unknown_trait) {
                    Some(found) if known.is_none_or(|known| known == found.member.key) => {
                        common.get_or_insert(found);
                    }
                    _ => return Some(Lookup::Open),
                }
            }
        }
        let mut found = common?;
        // What it says about its own class is true for each of them.
        if found.of.class.header.kind == ClassKind::Trait {
            found.of.own = of.own;
        }
        Some(Lookup::Found(found))
    }

    /// Whether the code of the class `from` can use a member. `None` if that is not known.
    fn is_allowed(&self, found: &Found<'v>, from: Option<Name>) -> Option<bool> {
        let own = found.of.own;
        let Some(from) = from else {
            return Some(found.member.facts.visibility == Visibility::Public);
        };
        // The code of a trait belongs to any class that uses it.
        let is_trait = || match self.class(from) {
            Choice::One(class) => class.header.kind == ClassKind::Trait,
            _ => false,
        };
        match found.member.facts.visibility {
            Visibility::Public => Some(true),
            _ if from == own || is_trait() => Some(true),
            Visibility::Private => Some(false),
            Visibility::Protected => match (self.is_a(from, own), self.is_a(own, from)) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            },
        }
    }

    /// Whether `__call` returns the object itself when the object behind it returns itself. `None`
    /// if that is not known.
    fn hands_out_itself(&self, instance: &Instance<'v>) -> Option<bool> {
        let method = |name: Name| {
            let wanted = Wanted {
                space: Space::Method,
                name,
                is_doc: false,
                from: Some(instance.own),
            };
            let mut search = Search::default();
            let found = self.search(instance, wanted, &mut search);
            let found = found.filter(|found| !found.is_unsure);
            (found.is_some() || !search.is_open)
                .then(|| found.map(|found| &found.member.facts.signature))
        };
        // Without the method, only the comment says that there are others.
        let Some(call) = method(class_name("__call"))? else {
            return Some(false);
        };
        if call.gives_this {
            return Some(true);
        }
        let mut is_known = true;
        for name in &call.passes_on {
            match method(*name) {
                Some(Some(other)) if other.gives_this => return Some(true),
                Some(_) => {}
                None => is_known = false,
            }
        }
        is_known.then_some(false)
    }

    /// Visits a class and everything that it is made from, until `visit` returns false. Returns
    /// false if some of it is not known.
    pub(crate) fn ancestors(
        &self,
        instance: &Instance<'v>,
        visit: &mut dyn FnMut(&Instance<'v>) -> bool,
    ) -> bool {
        let mut search = Search::default();
        let mut waiting = vec![instance.clone()];
        while let Some(instance) = waiting.pop() {
            if !self.enter(&instance, &mut search) {
                continue;
            }
            if !visit(&instance) {
                break;
            }
            let interfaces = self.related(&instance, |class| &class.interfaces);
            waiting.extend(
                self.instances(interfaces, &mut search.is_open)
                    .into_iter()
                    .rev(),
            );
            let parents = self.related(&instance, |class| &class.parents);
            waiting.extend(
                self.instances(parents, &mut search.is_open)
                    .into_iter()
                    .rev(),
            );
            let traits = self.related(&instance, |class| &class.traits);
            for mut used in self
                .instances(traits, &mut search.is_open)
                .into_iter()
                .rev()
            {
                used.own = instance.own;
                waiting.push(used);
            }
        }
        !search.is_open
    }

    /// Whether a class is another one or has it as a parent. `None` if that is not known.
    pub(crate) fn is_a(&self, name: Name, other: Name) -> Option<bool> {
        if name == other {
            return Some(true);
        }
        let Choice::One(instance) = self.instance(name, &[]) else {
            return None;
        };
        let other = match self.class(other) {
            Choice::One(class) => class.header.name,
            _ => other,
        };
        let is_other = |ty: &Ty| matches!(ty, Ty::Class((name, _)) if *name == other);
        let mut is_found = false;
        let is_complete = self.ancestors(&instance, &mut |ancestor| {
            let header = &ancestor.class.header;
            is_found = header.kind != ClassKind::Trait
                && (header.name == other
                    // A parent that is not known has the right name all the same.
                    || header.parents.iter().chain(&header.interfaces).any(is_other));
            !is_found
        });
        match (is_found, is_complete && !self.budget.is_spent()) {
            (true, _) => Some(true),
            (false, true) => Some(false),
            (false, false) => None,
        }
    }

    /// What the type parameters of a parent stand for in an object of a class. A class can have the
    /// same parent several times, and then all of them have to agree.
    pub(crate) fn as_parent(&self, instance: &Instance<'v>, parent: Name) -> Option<Bindings> {
        if !matches!(self.class(parent), Choice::One(class) if !class.header.templates.is_empty()) {
            return None;
        }
        let mut found = None::<Bindings>;
        let mut visited = Vec::<Instance<'v>>::new();
        let mut waiting = vec![instance.clone()];
        while let Some(instance) = waiting.pop() {
            if !self.budget.spend(CLASS + visited.len()) || visited.len() == MAX_ANCESTORS {
                return None;
            }
            let is_same = |known: &Instance<'v>| {
                known.class.key == instance.class.key && known.bindings == instance.bindings
            };
            if visited.iter().any(is_same) {
                continue;
            }
            if instance.class.header.name == parent {
                match &mut found {
                    None => found = Some(instance.bindings),
                    Some(found) => agree(found, &instance.bindings),
                }
                continue;
            }
            for types in [
                self.related(&instance, |class| &class.parents),
                self.related(&instance, |class| &class.interfaces),
                self.related(&instance, |class| &class.traits),
            ] {
                waiting.extend(self.instances(types, &mut false));
            }
            visited.push(instance);
        }
        found
    }
}

/// Keeps what two answers about the same type parameters have in common. One that knows nothing
/// does not count.
fn agree(known: &mut Bindings, other: &Bindings) {
    for ((_, known), (_, other)) in known.iter_mut().zip(other) {
        if known.is_unknown() {
            known.clone_from(other);
        } else if known != other && !other.is_unknown() {
            *known = Ty::unclear();
        }
    }
}

/// What the type parameters of a class stand for in a type that names it.
fn bind(class: &Header, arguments: &[Ty]) -> Bindings {
    let templates = class.templates.iter().enumerate();
    let bindings = templates.map(|(number, template)| {
        let ty = match arguments.get(number) {
            Some(ty) => ty.clone(),
            None => match &template.bound {
                Some(bound) if !bound.has(&mut |ty| matches!(ty, Ty::Parameter(_))) => {
                    bound.clone()
                }
                _ => Ty::Unknown,
            },
        };
        (template.name, ty)
    });
    bindings.collect()
}
