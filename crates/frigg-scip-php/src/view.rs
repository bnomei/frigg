//! The project as one file sees it: names, and what classes have for them.

use std::rc::Rc;

use frigg_scip::{Budget, Key, Name, View};
use rustc_hash::FxHashSet;

use crate::Php;
use crate::facts::{ClassKind, Space, Visibility};
use crate::infer::Wanted;
use crate::inherit::{
    Bindings, FOUND, Fitting, Found, Inherited, MAX_USERS, Meaning, Way, bind, work,
};
use crate::laravel::{accessor, as_method};
use crate::project::{
    Answer, ClassEntry, ConstantEntry, FunctionEntry, Global, Keys, MAX_ALIASES, MemberEntry,
    Origin, Question,
};
use crate::types::{Ty, class_name};

/// What it takes to find a class and to fill in its type parameters, in steps of the budget.
const CLASS: usize = 16;

/// How many methods `__call` can hand a call on to. Real code has one or two.
const MAX_PASSED_ON: usize = 16;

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

/// A class with what its type parameters stand for.
#[derive(Debug, Clone)]
pub(crate) struct Instance<'v> {
    pub class: &'v ClassEntry,
    pub meaning: Meaning,
}

impl<'v> Instance<'v> {
    /// The type of an object of the class.
    pub(crate) fn object(&self) -> Ty {
        let arguments = self.meaning.bindings.iter().map(|(_, ty)| ty.clone());
        Ty::Class((self.meaning.own, arguments.collect()))
    }

    /// The class without anything about its type parameters.
    pub(crate) fn itself(class: &'v ClassEntry) -> Self {
        Self {
            class,
            meaning: Meaning::itself(&class.header),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Lookup<'v> {
    Found(Found<'v>),
    /// It can come from somewhere that the repository does not show.
    Open,
    /// The class and all of its parents are known, and none of them has it.
    Missing,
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
        for _ in 0..MAX_ALIASES {
            match self.global(Global::Class, name) {
                Choice::One(Answer::Class(class)) => return Choice::One(class),
                Choice::One(Answer::Alias(class)) => name = class,
                Choice::Nothing => return Choice::Nothing,
                _ => return Choice::Unclear,
            }
        }
        Choice::Unclear
    }

    /// Whether a class really has this name. `config` in `app('config')` is not the class that has
    /// the alias `Config`.
    pub(crate) fn declares_class(&self, name: Name) -> bool {
        matches!(
            self.global(Global::Class, name),
            Choice::One(Answer::Class(_))
        )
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

    /// Whether the project gives any class a method with this name while it runs.
    pub(crate) fn is_macro(&self, method: &str) -> bool {
        self.view.ask(Question::Macro(class_name(method))).is_some()
    }

    /// Whether any class of the project has an accessor or a relation for a property.
    pub(crate) fn has_accessor(&self, property: &str) -> bool {
        self.is_declared(Space::Property, accessor(property))
    }

    /// Whether any class of the project has a method that can be behind a property. `__get` often
    /// calls the one with the same name.
    pub(crate) fn has_method(&self, property: &str) -> bool {
        self.is_declared(Space::Method, class_name(&as_method(property)))
    }

    /// Whether the project declares a method for a class that can be behind a property of it.
    pub(crate) fn has_method_for(&self, instance: &Instance<'v>, wanted: Wanted<'_>) -> bool {
        if wanted.space != Space::Property {
            return false;
        }
        let method = as_method(wanted.text);
        let has = |name: &str| {
            let found = self.found(instance, Space::Method, class_name(name));
            found.is_some_and(|found| found.origin == Origin::Project)
        };
        has(&method) || has(&format!("get{method}Property"))
    }

    /// The class with a name, and with what a type says about its type parameters.
    pub(crate) fn instance(&self, name: Name, arguments: &[Ty]) -> Choice<Instance<'v>> {
        match self.class(name) {
            Choice::One(class) => {
                let bindings = bind(&class.header, arguments, Ty::clone);
                if !self.budget.spend(work(&bindings)) {
                    return Choice::Unclear;
                }
                let own = class.header.name;
                let meaning = Meaning { own, bindings };
                Choice::One(Instance { class, meaning })
            }
            Choice::Unclear => Choice::Unclear,
            Choice::Nothing => Choice::Nothing,
        }
    }

    /// What the code of a class itself says about a member.
    pub(crate) fn own_member(
        &self,
        instance: &Instance<'v>,
        space: Space,
        name: Name,
    ) -> Option<Found<'v>> {
        let entry = instance.class;
        let of = entry.key;
        let Answer::Member(member) = self.ask(Question::Member { of, space, name })? else {
            return None;
        };
        Some(Found {
            class: entry.key,
            class_name: entry.header.name,
            kind: entry.header.kind,
            origin: entry.origin,
            way: Way::Itself,
            of: instance.meaning.clone(),
            member,
            visibility: member.facts.visibility,
            is_unsure: member.is_repeated,
            inner: None,
        })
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
            Choice::One(class) if class.origin == Origin::Project && class.others.is_empty() => {
                Some(class.key)
            }
            _ => None,
        }
    }

    /// Replaces what depends on the class around a type.
    pub(crate) fn fill(&self, ty: &Ty, of: &Meaning) -> Ty {
        let filled = of.fill(ty, &|| match self.class(of.own) {
            Choice::One(user) => user.header.parents.first().cloned(),
            _ => None,
        });
        match self.budget.spend(filled.work()) {
            true => filled,
            false => Ty::Unknown,
        }
    }

    /// Says what something means that was found through a class, now that its type parameters are
    /// known.
    fn seen_from(&self, mut found: Found<'v>, instance: &Instance<'v>) -> Found<'v> {
        for (_, ty) in &mut found.of.bindings {
            *ty = self.fill(ty, &instance.meaning);
        }
        found
    }

    /// What a class has for a name. `None` if the budget is spent.
    fn inherited(
        &self,
        instance: &Instance<'v>,
        space: Space,
        name: Name,
    ) -> Option<Rc<Inherited<'v>>> {
        let of = instance.class.key;
        match self.ask(Question::Inherited { of, space, name })? {
            Answer::Inherited(inherited) => Some(inherited),
            _ => None,
        }
    }

    /// A member that code or a comment of a class declares, whoever can use it.
    pub(crate) fn found(
        &self,
        instance: &Instance<'v>,
        space: Space,
        name: Name,
    ) -> Option<Found<'v>> {
        let inherited = self.inherited(instance, space, name)?;
        let found = inherited.found.clone()?;
        Some(self.seen_from(found, instance))
    }

    /// What the comment of a class says about a property that it has from its parents.
    pub(crate) fn comment_about(&self, found: &Found<'v>, object: &Ty) -> Option<Found<'v>> {
        let member = &found.member.facts;
        let Ty::Class((class, arguments)) = object else {
            return None;
        };
        if member.space != Space::Property || member.is_doc || *class == found.class_name {
            return None;
        }
        let Choice::One(instance) = self.instance(*class, arguments) else {
            return None;
        };
        let inherited = self.inherited(&instance, Space::Property, found.member.name)?;
        let comment = inherited.described.as_ref()?;
        let is_below = comment.class != found.class
            && self.is_a(comment.class_name, found.class_name) == Some(true);
        is_below.then(|| self.seen_from(comment.clone(), &instance))
    }

    /// The same member of the classes that its class is made from.
    pub(crate) fn replaced(&self, found: &Found<'v>) -> Vec<Found<'v>> {
        let question = Question::Replaced {
            of: found.class,
            space: found.member.facts.space,
            name: found.member.name,
        };
        let Some(Answer::Replaced(all)) = self.ask(question) else {
            return Vec::new();
        };
        if !self.budget.spend(all.len() * FOUND) {
            return Vec::new();
        }
        let all = all.iter().map(|other| {
            let mut other = other.clone();
            for (_, ty) in &mut other.of.bindings {
                *ty = self.fill(ty, &found.of);
            }
            if other.of.own == found.class_name {
                other.of.own = found.of.own;
            }
            other
        });
        all.collect()
    }

    /// The classes and interfaces of the project that a class is made from.
    pub(crate) fn implements(&self, class: Key) -> Rc<Vec<Key>> {
        match self.ask(Question::Implements(class)) {
            Some(Answer::Classes(all)) => all,
            _ => Rc::default(),
        }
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
        if let Some(lookup) = self.own_private(instance, space, name, from) {
            return lookup;
        }
        let Some(inherited) = self.inherited(instance, space, name) else {
            return Lookup::Open;
        };
        let has_magic = match inherited.has_magic {
            false if inherited.is_open => None,
            has_magic => Some(has_magic),
        };
        if let Some(found) = &inherited.found {
            let is_allowed = self.is_allowed(found, from);
            match has_magic.filter(|_| is_allowed != Some(true)) {
                _ if self.budget.is_spent() => return Lookup::Open,
                None if is_allowed != Some(true) => return Lookup::Open,
                Some(true) if is_allowed.is_none() => return Lookup::Open,
                Some(true) => {}
                _ => return Lookup::Found(self.seen_from(found.clone(), instance)),
            }
        }
        let is_open = inherited.is_open || inherited.has_unknown_trait;
        if space == Space::Constant {
            return if is_open {
                Lookup::Open
            } else {
                Lookup::Missing
            };
        }
        // What only comments declare works through `__call` and `__get`.
        if let Some(found) = &inherited.described {
            return Lookup::Found(self.seen_from(found.clone(), instance));
        }
        if let Some(found) = self.search_mixins(instance, space, name, from) {
            return found;
        }
        if is_open || self.budget.is_spent() {
            return Lookup::Open;
        }
        // The mixin of a trait is a class that uses it.
        if is_trait_itself(instance, from)
            && let Some(found) = self.member_of_users(instance, space, name)
        {
            return found;
        }
        match has_magic {
            Some(false) => Lookup::Missing,
            _ => Lookup::Open,
        }
    }

    /// The private member that the class of the code around has, if the object is one of a class
    /// below it. PHP takes it first, whatever the class of the object has.
    fn own_private(
        &self,
        instance: &Instance<'v>,
        space: Space,
        name: Name,
        from: Option<Name>,
    ) -> Option<Lookup<'v>> {
        let from = from.filter(|from| *from != instance.meaning.own)?;
        // Classes have no private constants of their parents.
        if space == Space::Constant || self.is_a(instance.meaning.own, from) != Some(true) {
            return None;
        }
        let Choice::One(class) = self.class(from) else {
            return None;
        };
        let inherited = self.inherited(&Instance::itself(class), space, name)?;
        let Some(found) = &inherited.found else {
            return inherited.is_itself_open.then_some(Lookup::Open);
        };
        if found.visibility != Visibility::Private {
            return None;
        }
        // Its type parameters are those of the class around, or of a trait that this one uses.
        let around = Instance {
            class,
            meaning: Meaning {
                own: from,
                bindings: self.as_parent(instance, from).unwrap_or_default(),
            },
        };
        Some(Lookup::Found(self.seen_from(found.clone(), &around)))
    }

    /// Finds a member of the objects behind a class, which the comments name with `@mixin`.
    fn search_mixins(
        &self,
        instance: &Instance<'v>,
        space: Space,
        name: Name,
        from: Option<Name>,
    ) -> Option<Lookup<'v>> {
        let Some(Answer::Mixins(mixins)) = self.ask(Question::Mixins(instance.class.key)) else {
            return None;
        };
        let mut fitting = Fitting::default();
        let mut is_open = false;
        let mut last = None;
        for (by, mixin) in &*mixins {
            // What a class says is more exact than what its parents say.
            if last.replace(by) != Some(by) && fitting.0.is_some() {
                break;
            }
            // A mixin of a mixin does not count, so that this ends.
            let mixin = self.behind(mixin, instance);
            let Ty::Class((class, arguments)) = &mixin else {
                continue;
            };
            if !self.budget.spend(CLASS) {
                return Some(Lookup::Open);
            }
            let Choice::One(other) = self.instance(*class, arguments) else {
                is_open = true;
                continue;
            };
            if other.class.key == instance.class.key {
                continue;
            }
            let inherited = self.inherited(&other, space, name)?;
            let found = inherited.found.as_ref();
            let is_visible = |found: &&Found<'v>| match is_trait_itself(instance, from) {
                true => found.visibility != Visibility::Private,
                false => found.visibility == Visibility::Public,
            };
            match found.filter(is_visible) {
                Some(found) => {
                    let mut found = self.seen_from(found.clone(), &other);
                    found.inner = match self.hands_out_itself(instance) {
                        Some(true) => None,
                        Some(false) => Some(mixin),
                        None => Some(Ty::Unknown),
                    };
                    fitting.add(found);
                }
                None => is_open |= inherited.is_open,
            }
        }
        if self.budget.is_spent() {
            return Some(Lookup::Open);
        }
        let found = fitting.0.map(Lookup::Found);
        found.or(is_open.then_some(Lookup::Open))
    }

    /// The classes that use a trait, also through other traits. `None` if there are too many.
    fn users(&self, of: Key) -> Option<Vec<Instance<'v>>> {
        let mut waiting = vec![of];
        let mut visited = FxHashSet::default();
        let mut classes = Vec::new();
        while let Some(used) = waiting.pop() {
            let Some(Answer::Classes(users)) = self.ask(Question::Users(used)) else {
                continue;
            };
            for user in &*users {
                if !self.budget.spend(CLASS) {
                    return None;
                }
                if !visited.insert(*user) {
                    continue;
                }
                if visited.len() > MAX_USERS {
                    return None;
                }
                let class = self.class_at(*user)?;
                match class.header.kind {
                    ClassKind::Trait => waiting.push(*user),
                    _ => classes.push(Instance::itself(class)),
                }
            }
        }
        Some(classes)
    }

    /// Whether a class that uses a trait has another member with the name of one in the trait.
    pub(crate) fn is_replaced(&self, of: Key, member: &MemberEntry) -> bool {
        let space = member.facts.space;
        let Some(users) = self.users(of) else {
            return true;
        };
        users.iter().any(|user| {
            let inherited = self.inherited(user, space, member.name);
            let found = inherited.as_ref().and_then(|all| all.found.as_ref());
            found.is_some_and(|found| found.member.key != member.key)
        })
    }

    /// Whether an object of a class can be of one below it that has another member with the name.
    pub(crate) fn is_replaced_below(&self, class: Name, member: &MemberEntry) -> bool {
        let Choice::One(class) = self.class(class) else {
            return true;
        };
        let question = Question::ReplacedBelow {
            of: class.key,
            space: member.facts.space,
            name: member.name,
        };
        !member.facts.is_private() && !matches!(self.ask(question), Some(Answer::No))
    }

    /// Finds a member that a trait expects from the classes that use it. All of them have to get it
    /// from the same place. `None` if there are no such classes.
    fn member_of_users(&self, of: &Instance<'v>, space: Space, name: Name) -> Option<Lookup<'v>> {
        let mut common = None::<Found<'v>>;
        let Some(users) = self.users(of.class.key) else {
            return Some(Lookup::Open);
        };
        for user in &users {
            let inherited = self.inherited(user, space, name)?;
            let found = inherited.found.as_ref();
            let known = common.as_ref().map(|known| known.member.key);
            match found.filter(|_| !inherited.has_unknown_trait) {
                Some(found) if known.is_none_or(|known| known == found.member.key) => {
                    common.get_or_insert_with(|| self.seen_from(found.clone(), user));
                }
                _ => return Some(Lookup::Open),
            }
        }
        let mut found = common?;
        // What it says about its own class is true for each of them.
        if found.kind == ClassKind::Trait {
            found.of.own = of.meaning.own;
        }
        Some(Lookup::Found(found))
    }

    /// Whether the code of the class `from` can use a member. `None` if that is not known.
    fn is_allowed(&self, found: &Found<'v>, from: Option<Name>) -> Option<bool> {
        let own = found.of.own;
        let Some(from) = from else {
            return Some(found.visibility == Visibility::Public);
        };
        // The code of a trait belongs to any class that uses it.
        let is_trait = || match self.class(from) {
            Choice::One(class) => class.header.kind == ClassKind::Trait,
            _ => false,
        };
        match found.visibility {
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
            let inherited = self.inherited(instance, Space::Method, name)?;
            let found = inherited.found.as_ref().filter(|found| !found.is_unsure);
            (found.is_some() || !inherited.is_open)
                .then(|| found.map(|found| &found.member.facts.signature))
        };
        // Without the method, only the comment says that there are others.
        let Some(call) = method(class_name("__call"))? else {
            return Some(false);
        };
        if call.gives_this {
            return Some(true);
        }
        if call.passes_on.len() > MAX_PASSED_ON {
            return None;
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

    /// Whether a class is another one or has it as a parent. `None` if that is not known.
    pub(crate) fn is_a(&self, name: Name, other: Name) -> Option<bool> {
        if name == other {
            return Some(true);
        }
        let Choice::One(class) = self.class(name) else {
            return None;
        };
        let other = match self.class(other) {
            Choice::One(class) => class.header.name,
            _ => other,
        };
        let of = class.key;
        match self.ask(Question::IsA { of, class: other })? {
            Answer::Yes => Some(true),
            Answer::No => Some(false),
            _ => None,
        }
    }

    /// What the type parameters of a parent stand for in an object of a class. `None` if it has
    /// none, or if the class does not have this parent.
    pub(crate) fn as_parent(&self, instance: &Instance<'v>, parent: Name) -> Option<Bindings> {
        let of = instance.class.key;
        match self.ask(Question::Parent { of, class: parent })? {
            Answer::Bindings(bindings) => {
                let bindings = bindings.iter();
                let fill = |ty: &Ty| self.fill(ty, &instance.meaning);
                Some(bindings.map(|(name, ty)| (*name, fill(ty))).collect())
            }
            _ => None,
        }
    }
}

/// Whether the code of a trait asks for something of the trait itself.
fn is_trait_itself(instance: &Instance<'_>, from: Option<Name>) -> bool {
    instance.class.header.kind == ClassKind::Trait && from == Some(instance.meaning.own)
}
