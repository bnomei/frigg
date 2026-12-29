//! What classes have from their parents, traits and interfaces.
//!
//! The project searches them, so that a file asks one question for a member however many classes
//! are above. Which classes those are is found out once.

use std::borrow::Cow;
use std::cell::Cell;
use std::sync::LazyLock;

use frigg_scip::{Budget, Key, Name, written};
use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use crate::facts::{ClassKind, Header, Space, TraitRule, Visibility};
use crate::laravel::is_relation;
use crate::project::{MODEL, MemberEntry, Origin, Project};
use crate::types::{Scope, Ty, class_name};

/// How many classes can be between a class and the end of its parents. Real ones have about ten.
const MAX_ANCESTORS: usize = 500;

/// How many classes that use a trait are looked at.
pub(crate) const MAX_USERS: usize = 50;

/// How many classes below another one are looked at.
const MAX_BELOW: usize = 1000;

/// How many interfaces with the same method are compared.
const MAX_INTERFACES: usize = 16;

/// What it takes to look at a class, in steps of the budget.
const CLASS: usize = 4;

/// What it takes to copy a member that was found.
pub(crate) const FOUND: usize = 16;

/// Traits that only models of Laravel use.
static FOR_MODELS: LazyLock<[Name; 2]> = LazyLock::new(|| {
    [
        "Illuminate\\Database\\Eloquent\\Factories\\HasFactory",
        "Illuminate\\Database\\Eloquent\\SoftDeletes",
    ]
    .map(class_name)
});

/// What the type parameters of a class stand for.
pub(crate) type Bindings = Vec<(Name, Ty)>;

written! {
    /// What the names stand for that a class uses for itself.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Meaning {
        /// The class that `self` stands for. For a trait it is the one that uses it.
        pub own: Name,
        pub bindings: Bindings,
    }

    /// How a name leads to a member.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Way {
        /// It is the name of the member.
        Itself,
        /// Laravel calls the method for a property of a model: one that gives the value, one that
        /// gives an `Attribute` with it, or one that gives a relation.
        Value,
        Attribute,
        Relation,
        /// Laravel calls it for a method of a query, which the call does not give to it.
        Scope,
        /// An object hands the name on to another one, and gives back something else.
        Passed,
    }

    /// A member that was found through a class.
    #[derive(Debug, Clone)]
    pub struct Found<'p> {
        /// The class that declares it.
        pub class: Key,
        pub class_name: Name,
        pub kind: ClassKind,
        pub origin: Origin,
        /// How the name in the code leads to it.
        pub way: Way,
        /// What the names in the declaration mean, in the words of the class that was searched.
        pub of: Meaning,
        pub member: &'p MemberEntry,
        pub visibility: Visibility,
        /// Whether something else fits as well, such as the same member in another declaration of
        /// the class, or in another trait.
        pub is_unsure: bool,
        /// The object that the code of the member works on, if it is another one than the object
        /// that it was found through.
        pub inner: Option<Ty>,
    }

    /// What a class says about a name, with everything that it is made from.
    #[derive(Debug, Default)]
    pub struct Inherited<'p> {
        /// The member itself. For a property that nothing but the comment of a class declares, it is
        /// what the comment says.
        pub found: Option<Found<'p>>,
        /// The first one that only a comment declares.
        pub described: Option<Found<'p>>,
        /// Whether a method such as `__call` answers to names that nothing declares, or that the
        /// code around must not use. Not known if the member is public.
        pub has_magic: bool,
        /// Whether some of what the class is made from is not known.
        pub is_open: bool,
        /// Whether that is so only for a trait. It hardly has a member with the name of one that is
        /// known.
        pub has_unknown_trait: bool,
        /// Whether the class itself or one of its traits cannot be read completely, so that it can
        /// have something private that nobody sees.
        pub is_itself_open: bool,
    }
}

impl Meaning {
    /// What the class means by its own names. Nothing is known about the type parameters.
    pub(crate) fn itself(class: &Header) -> Self {
        Self {
            own: class.name,
            bindings: Vec::new(),
        }
    }

    /// Replaces what depends on the class: its type parameters, and `self` and `parent` in a trait.
    pub(crate) fn fill(&self, ty: &Ty, parent: &dyn Fn() -> Option<Ty>) -> Ty {
        let filled = ty.map(&mut |part| match part {
            Ty::Parameter((Scope::Class, name)) => {
                let mut bindings = self.bindings.iter();
                let bound = bindings.find(|(known, _)| known == name);
                Some(bound.map_or(Ty::Unknown, |(_, ty)| ty.clone()))
            }
            Ty::Own => Some(Ty::class(self.own)),
            Ty::Parent => Some(parent().unwrap_or(Ty::Unknown)),
            _ => None,
        });
        filled.limited()
    }
}

/// What the type parameters of a class stand for in a type that names it. `fill` says what an
/// argument means where the type is.
pub(crate) fn bind(class: &Header, arguments: &[Ty], fill: impl Fn(&Ty) -> Ty) -> Bindings {
    // `Collection<Item>` only says what the values are.
    let is_keyed = matches!(&class.templates[..], [key, _] if key.name == Name::of("TKey"));
    let left_out = usize::from(is_keyed && arguments.len() == 1);
    let templates = class.templates.iter().enumerate();
    let bindings = templates.map(|(number, template)| {
        let argument = number.checked_sub(left_out);
        let ty = match argument.and_then(|number| arguments.get(number)) {
            Some(ty) => fill(ty),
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

/// What it takes to copy bindings.
pub(crate) fn work(bindings: &Bindings) -> usize {
    bindings.iter().map(|(_, ty)| 1 + ty.work()).sum()
}

/// A class that another one names as its parent, interface or trait.
#[derive(Debug)]
struct Link {
    class: u32,
    /// The position of the type that names it.
    at: usize,
}

#[derive(Debug)]
struct Links {
    /// Where the types are that name them.
    types: fn(&Header) -> &[Ty],
    known: Vec<Link>,
    /// Whether all of them are known.
    is_complete: bool,
}

/// The classes that a class is made from.
#[derive(Debug)]
pub(crate) struct MadeFrom {
    /// What it took to find them. Everybody who asks pays for it, so that nothing depends on who
    /// asks first.
    steps: usize,
    parents: Links,
    interfaces: Links,
    traits: Links,
}

/// A class on the way up from another one.
#[derive(Clone)]
struct Step {
    class: u32,
    /// In the words of the class where the way began.
    meaning: Meaning,
}

#[derive(Clone, Copy)]
struct Wanted {
    space: Space,
    name: Name,
    /// Whether it is one that only comments declare.
    is_doc: bool,
}

/// Declarations that fit equally well. Only one that all of them agree on is certain.
#[derive(Default)]
pub(crate) struct Fitting<'p>(pub Option<Found<'p>>);

impl<'p> Fitting<'p> {
    pub(crate) fn add(&mut self, found: Found<'p>) {
        let Some(known) = &mut self.0 else {
            self.0 = Some(found);
            return;
        };
        known.is_unsure |= found.is_unsure
            || known.member.key != found.member.key
            || known.visibility != found.visibility;
        if known.of.bindings != found.of.bindings {
            // What is not bound is unknown.
            known.of.bindings.clear();
        }
        if known.inner != found.inner {
            known.inner = Some(Ty::Unknown);
        }
    }
}

/// Classes that were looked at.
struct Visited<'b> {
    classes: FxHashSet<u32>,
    budget: &'b Budget,
    /// Whether there were too many.
    is_cut: bool,
}

impl<'b> Visited<'b> {
    fn new(budget: &'b Budget) -> Self {
        Self {
            classes: FxHashSet::default(),
            budget,
            is_cut: false,
        }
    }

    /// Returns false for a class that was there before, and when there are too many.
    fn enter(&mut self, class: u32) -> bool {
        if self.classes.len() >= MAX_ANCESTORS || !self.budget.spend(CLASS) {
            self.is_cut = true;
            return false;
        }
        self.classes.insert(class)
    }
}

impl Project {
    fn header(&self, class: u32) -> &Header {
        &self.class(class).entry.header
    }

    /// Finds the classes that a class is made from. Their names mean what they mean in its file.
    /// Returns `None` if the budget does not last.
    fn made_from(&self, number: u32, budget: &Budget) -> Option<&MadeFrom> {
        let class = self.class(number);
        if let Some(known) = class.made_from.get() {
            return budget.spend(known.steps).then_some(known);
        }
        let steps = Cell::new(0);
        let spend = |count: usize| {
            steps.set(steps.get() + count);
            budget.spend(count)
        };
        let find = |types: fn(&Header) -> &[Ty]| {
            let wanted = types(&class.entry.header);
            let mut others = class.entry.others.iter();
            let is_clear = others.all(|key| {
                let other = self.number(*key).map(|other| types(self.header(other)));
                spend(1) && other == Some(wanted)
            });
            let mut links = Links {
                types,
                known: Vec::new(),
                is_complete: is_clear,
            };
            for (at, ty) in wanted.iter().enumerate().filter(|_| is_clear) {
                let Ty::Class((name, _)) = ty else {
                    continue;
                };
                if !spend(1) {
                    break;
                }
                match self.find_class(*name, class.file, &spend) {
                    Some(class) => links.known.push(Link { class, at }),
                    None => links.is_complete = false,
                }
            }
            links
        };
        let mut parents = find(|class| &class.parents);
        let interfaces = find(|class| &class.interfaces);
        let traits = find(|class| &class.traits);
        if parents.known.is_empty()
            && !parents.is_complete
            && self.looks_like_model(number, &spend)
            && let Some(class) = self.find_class(class_name(MODEL), class.file, &spend)
        {
            let at = usize::MAX;
            parents.known.push(Link { class, at });
        }
        if budget.is_spent() {
            return None;
        }
        Some(class.made_from.get_or_init(|| MadeFrom {
            steps: steps.get(),
            parents,
            interfaces,
            traits,
        }))
    }

    /// Whether a class whose parent is not in the project can only be a model of Laravel: it uses a
    /// trait for models, or has a relation.
    fn looks_like_model(&self, class: u32, spend: &dyn Fn(usize) -> bool) -> bool {
        let traits = &self.header(class).traits;
        let is_for_models =
            |ty: &Ty| matches!(ty, Ty::Class((name, _)) if FOR_MODELS.contains(name));
        let members = &self.class(class).members;
        spend(traits.len() + members.len())
            && (traits.iter().any(is_for_models)
                || members.iter().any(|member| {
                    let native = member.facts.signature.native.as_ref();
                    member.facts.space == Space::Method && native.is_some_and(is_relation)
                }))
    }

    /// The class where a way begins. Its type parameters stand for themselves.
    fn start(&self, class: u32) -> Step {
        let header = self.header(class);
        let templates = header.templates.iter().map(|template| template.name);
        Step {
            class,
            meaning: Meaning {
                own: header.name,
                bindings: templates
                    .map(|name| (name, Ty::Parameter((Scope::Class, name))))
                    .collect(),
            },
        }
    }

    /// Goes from a class to those that it names. `user` is the class that uses a trait.
    fn follow<'a>(
        &'a self,
        from: &'a Step,
        links: &'a Links,
        user: Option<Name>,
        budget: &'a Budget,
    ) -> impl DoubleEndedIterator<Item = Step> + 'a {
        let types = (links.types)(self.header(from.class));
        links.known.iter().map(move |link| {
            let header = self.header(link.class);
            let arguments = match types.get(link.at) {
                Some(Ty::Class((_, arguments))) => &arguments[..],
                _ => &[],
            };
            let bindings = bind(header, arguments, |ty| from.meaning.fill(ty, &|| None));
            let _ = budget.spend(work(&bindings));
            Step {
                class: link.class,
                meaning: Meaning {
                    own: user.unwrap_or(header.name),
                    bindings,
                },
            }
        })
    }

    /// All declarations of a class in its file. Usually it is one.
    fn variants(&self, class: u32) -> impl Iterator<Item = u32> + '_ {
        let others = self.class(class).entry.others.iter();
        let others = others.filter_map(|key| self.number(*key));
        std::iter::once(class).chain(others)
    }

    /// Whether a class can have more members than those that are known.
    fn is_broken(&self, class: u32) -> bool {
        let mut variants = self.variants(class);
        variants.any(|class| self.header(class).is_broken)
    }

    /// Whether `std/laravel.php` has only some of its members.
    fn is_partial(&self, class: u32) -> bool {
        self.class(class).entry.origin == Origin::Laravel
    }

    /// What a class itself says about a member.
    fn own_member(&self, step: &Step, wanted: Wanted, budget: &Budget) -> Option<Found<'_>> {
        let mut found = None::<Found<'_>>;
        let variants = self.variants(step.class).take_while(|_| budget.spend(1));
        for number in variants {
            let entry = &self.class(number).entry;
            if wanted.is_doc && !entry.header.has_doc_members {
                continue;
            }
            let Some(member) = self.member(number, wanted.space, wanted.name, wanted.is_doc) else {
                continue;
            };
            match &mut found {
                Some(found) => found.is_unsure = true,
                None => {
                    found = Some(Found {
                        class: entry.key,
                        class_name: entry.header.name,
                        kind: entry.header.kind,
                        origin: entry.origin,
                        way: Way::Itself,
                        of: step.meaning.clone(),
                        member,
                        visibility: member.facts.visibility,
                        is_unsure: member.is_repeated,
                        inner: None,
                    });
                }
            }
        }
        found
    }

    /// Whether a class or one of its traits has a method such as `__call`.
    fn has_magic(&self, class: u32, space: Space, budget: &Budget) -> Option<bool> {
        let mut visited = Visited::new(budget);
        let mut waiting = Vec::new();
        let mut next = Some(class);
        while let Some(class) = next {
            let mut variants = self.variants(class).take_while(|_| budget.spend(1));
            if variants.any(|class| self.class(class).answers_to(space)) {
                return Some(true);
            }
            let traits = &self.made_from(class, budget)?.traits.known;
            let traits = traits.iter().map(|link| link.class);
            waiting.extend(traits.filter(|class| visited.enter(*class)));
            next = waiting.pop();
        }
        Some(visited.is_cut)
    }

    /// Searches the traits of a class. They can use traits as well.
    ///
    /// PHP takes nothing from two traits that have the same method, so none of them comes first. An
    /// abstract method is what a trait asks for, and gives way to a real one.
    fn search_traits<'p>(
        &'p self,
        user: &Step,
        wanted: Wanted,
        result: &mut Inherited<'p>,
        budget: &Budget,
    ) -> Option<Found<'p>> {
        let traits = &self.made_from(user.class, budget)?.traits;
        result.has_unknown_trait |= !traits.is_complete && !wanted.is_doc;
        // Most classes have none.
        if traits.known.is_empty() {
            return None;
        }
        let mut real = Fitting::default();
        let mut asked_for = Fitting::default();
        let mut visited = FxHashSet::default();
        // Each with who can use the method, if a class on the way changes that.
        let mut waiting = vec![(Cow::Borrowed(user), wanted.name, None)];
        while let Some((step, name, visibility)) = waiting.pop() {
            let traits = &self.made_from(step.class, budget)?.traits;
            result.has_unknown_trait |= !traits.is_complete && !wanted.is_doc;
            if traits.known.is_empty() {
                continue;
            }
            let rules = match wanted.space {
                Space::Method if !wanted.is_doc => &self.header(step.class).rules[..],
                _ => &[],
            };
            let work = rules.iter().map(|rule| 1 + rule.instead_of.len());
            if !budget.spend(1 + work.sum::<usize>() * traits.known.len()) {
                return None;
            }
            for used in self.follow(&step, traits, Some(user.meaning.own), budget) {
                let own_name = self.header(used.class).name;
                let mut names = SmallVec::<[(Name, Option<Visibility>); 1]>::new();
                let is_replaced =
                    |rule: &TraitRule| rule.method == name && rule.instead_of.contains(&own_name);
                let is_about = |rule: &&TraitRule| rule.of.is_none_or(|of| of == own_name);
                if !rules.iter().any(is_replaced) {
                    let mut changes = rules.iter().filter(is_about);
                    let change = changes.find(|rule| {
                        rule.method == name && rule.alias.is_none() && rule.visibility.is_some()
                    });
                    names.push((name, change.and_then(|rule| rule.visibility)));
                }
                let aliases = rules.iter().filter(is_about);
                let aliases = aliases.filter(|rule| rule.alias == Some(name));
                names.extend(aliases.map(|rule| (rule.method, rule.visibility)));
                for (name, change) in names {
                    let visibility = visibility.or(change);
                    if visited.len() >= MAX_ANCESTORS {
                        result.is_open = true;
                        return None;
                    }
                    match self.own_member(&used, Wanted { name, ..wanted }, budget) {
                        Some(mut found) => {
                            found.visibility = visibility.unwrap_or(found.visibility);
                            match found.member.facts.is_abstract {
                                true => asked_for.add(found),
                                false => real.add(found),
                            }
                        }
                        None if !wanted.is_doc && self.is_broken(used.class) => {
                            result.is_open = true;
                            return None;
                        }
                        None if self.is_partial(used.class) => {
                            result.has_unknown_trait |= !wanted.is_doc;
                        }
                        None => {
                            if visited.insert((used.class, name)) {
                                waiting.push((Cow::Owned(used.clone()), name, visibility));
                            }
                        }
                    }
                }
            }
        }
        real.0.or(asked_for.0)
    }

    /// Searches the interfaces of a line of classes.
    fn search_interfaces<'p>(
        &'p self,
        mut waiting: Vec<(Step, &'p Links)>,
        real: Wanted,
        result: &mut Inherited<'p>,
        budget: &Budget,
    ) {
        let mut visited = Visited::new(budget);
        let doc = Wanted {
            is_doc: true,
            ..real
        };
        let (mut found, mut described) = (Vec::new(), Vec::new());
        let mut is_open = false;
        while let Some((step, links)) = waiting.pop() {
            result.is_open |= !links.is_complete;
            for interface in self.follow(&step, links, None, budget).rev() {
                if !visited.enter(interface.class) {
                    continue;
                }
                if let Some(own) = self.own_member(&interface, real, budget) {
                    found.push(own);
                    continue;
                }
                if self.is_broken(interface.class) {
                    result.is_open = true;
                    return;
                }
                is_open |= self.is_partial(interface.class);
                described.extend(self.own_member(&interface, doc, budget));
                result.has_magic |= self.class(interface.class).answers_to(real.space);
                if let Some(made_from) = self.made_from(interface.class, budget) {
                    waiting.push((interface, &made_from.parents));
                }
            }
        }
        result.is_open |= visited.is_cut || found.len() > MAX_INTERFACES;
        result.is_open |= is_open && found.is_empty();
        result.found = self.most_exact(found, budget);
        if result.described.is_none() {
            result.described = self.most_exact(described, budget);
        }
    }

    /// The member that all interfaces agree on. One replaces what the one that it extends has.
    fn most_exact<'p>(&'p self, found: Vec<Found<'p>>, budget: &Budget) -> Option<Found<'p>> {
        if found.len() > MAX_INTERFACES {
            return None;
        }
        let classes = found.iter().map(|found| found.class).collect::<Vec<_>>();
        let mut fitting = Fitting::default();
        for found in found {
            let mut others = classes.iter().filter(|other| **other != found.class);
            if !others.any(|other| self.is_a(*other, found.class_name, budget) == Some(true)) {
                fitting.add(found);
            }
        }
        fitting.0
    }

    /// Finds what a class has for a name.
    ///
    /// PHP takes what the class itself has, then what its traits have, and then what its parent has.
    /// Interfaces come last, because classes implement what they declare.
    pub(crate) fn inherited(
        &self,
        class: Key,
        space: Space,
        name: Name,
        budget: &Budget,
    ) -> Option<Inherited<'_>> {
        let real = Wanted {
            space,
            name,
            is_doc: false,
        };
        let doc = Wanted {
            is_doc: true,
            ..real
        };
        let mut result = Inherited::default();
        // A trait only asks for its abstract methods, and what a class inherits can be the answer.
        let mut asked_for = None;
        let mut commented = None;
        let mut waiting = Vec::new();
        let mut next = Some(self.start(self.number(class)?));
        let mut passed = 0;
        let mut has_partial = false;
        // The parents are walked in a loop, because a chain of them can be long.
        while let Some(step) = next.take() {
            // Damaged code can have a class above itself.
            if passed == MAX_ANCESTORS || !budget.spend(CLASS) {
                result.is_open = true;
                break;
            }
            // What is private belongs only to the class that declares it.
            let is_visible =
                |found: &Found<'_>| passed == 0 || found.visibility != Visibility::Private;
            let mut has_own = false;
            if result.found.is_none() {
                let own = self.own_member(&step, real, budget);
                has_own = own.is_some();
                result.is_open |= !has_own && self.is_broken(step.class);
                has_partial |= self.is_partial(step.class);
                result.found = own.filter(is_visible);
            }
            // What a class has itself hides what its traits have, even if it is private.
            if result.found.is_none()
                && !has_own
                && !result.is_open
                && let Some(found) = self.search_traits(&step, real, &mut result, budget)
                && is_visible(&found)
            {
                match found.member.facts.is_abstract {
                    true => asked_for = asked_for.or(Some(found)),
                    false => result.found = Some(found),
                }
            }
            result.is_itself_open |= passed == 0 && result.is_open;
            let is_public = |found: &Found<'_>| found.visibility == Visibility::Public;
            if !result.found.as_ref().is_some_and(is_public) && space != Space::Constant {
                let described = self.own_member(&step, doc, budget);
                if space == Space::Property && commented.is_none() {
                    commented.clone_from(&described);
                }
                if result.described.is_none() {
                    result.described = match described {
                        None => self.search_traits(&step, doc, &mut result, budget),
                        described => described,
                    };
                }
            }
            if result.is_open || result.found.as_ref().is_some_and(is_public) {
                break;
            }
            result.has_magic |= self.has_magic(step.class, space, budget)?;
            if result.found.is_some() && result.has_magic {
                break;
            }
            let made_from = self.made_from(step.class, budget)?;
            let above = match self.header(step.class).kind {
                ClassKind::Interface => &made_from.parents,
                _ => {
                    result.is_open |= !made_from.parents.is_complete;
                    next = self.follow(&step, &made_from.parents, None, budget).next();
                    &made_from.interfaces
                }
            };
            if !above.known.is_empty() || !above.is_complete {
                waiting.push((step, above));
            }
            passed += 1;
        }
        if result.found.is_none() && !result.is_open {
            result.found = asked_for;
        }
        // A parent that is not known can have it, and it would come first.
        if result.found.is_none() && !result.is_open {
            self.search_interfaces(waiting, real, &mut result, budget);
        }
        result.found = result.found.or(commented);
        // Classes that are only written down in part say all that is known about their parents.
        let is_public = |found: &Found<'_>| found.visibility == Visibility::Public;
        result.is_open |= has_partial && !result.found.as_ref().is_some_and(is_public);
        (!budget.is_spent()).then_some(result)
    }

    /// Visits a class and everything that it is made from: traits before parents, and interfaces at
    /// the end. Returns whether all of it is known.
    fn ancestors(&self, class: u32, budget: &Budget, visit: &mut dyn FnMut(&Step)) -> Option<bool> {
        let mut visited = Visited::new(budget);
        let mut is_complete = true;
        let mut waiting = vec![self.start(class)];
        while let Some(step) = waiting.pop() {
            if !visited.enter(step.class) {
                continue;
            }
            visit(&step);
            let made_from = self.made_from(step.class, budget)?;
            // What is added last comes first.
            let user = Some(step.meaning.own);
            for (links, user) in [
                (&made_from.interfaces, None),
                (&made_from.parents, None),
                (&made_from.traits, user),
            ] {
                is_complete &= links.is_complete;
                waiting.extend(self.follow(&step, links, user, budget).rev());
            }
        }
        Some(is_complete && !visited.is_cut)
    }

    /// The same member of the classes that a class is made from, if they can be replaced.
    pub(crate) fn replaced(
        &self,
        class: Key,
        space: Space,
        name: Name,
        budget: &Budget,
    ) -> Option<Vec<Found<'_>>> {
        let own = self.number(class)?;
        let wanted = Wanted {
            space,
            name,
            is_doc: false,
        };
        let mut all = Vec::new();
        self.ancestors(own, budget, &mut |step| {
            // Of several declarations of a class, nobody knows which one it is.
            if step.class != own && self.class(step.class).entry.others.is_empty() {
                let found = self.own_member(step, wanted, budget);
                let found = found
                    .filter(|found| !found.is_unsure && found.visibility != Visibility::Private);
                all.extend(found.filter(|_| budget.spend(FOUND)));
            }
        });
        (!all.is_empty()).then_some(all)
    }

    /// Whether a class below this one, or one of its traits, has a member of its own with a name.
    /// Too many classes count as one that has it.
    pub(crate) fn is_replaced_below(
        &self,
        class: Key,
        space: Space,
        name: Name,
        budget: &Budget,
    ) -> Option<bool> {
        let wanted = Wanted {
            space,
            name,
            is_doc: false,
        };
        let mut visited = FxHashSet::default();
        let mut waiting = vec![self.number(class)?];
        while let Some(above) = waiting.pop() {
            for class in self.below(above) {
                if visited.len() == MAX_BELOW {
                    return Some(true);
                }
                if !budget.spend(CLASS) {
                    return None;
                }
                if !visited.insert(*class) {
                    continue;
                }
                let has_traits = !self.header(*class).traits.is_empty();
                let mut result = Inherited::default();
                if self.member(*class, space, name, false).is_some()
                    || has_traits
                        && self
                            .search_traits(&self.start(*class), wanted, &mut result, budget)
                            .is_some()
                {
                    return Some(true);
                }
                waiting.push(*class);
            }
        }
        Some(false)
    }

    /// The classes and interfaces of the project that a class is made from.
    pub(crate) fn implements(&self, class: Key, budget: &Budget) -> Option<Vec<Key>> {
        let own = self.number(class)?;
        let mut all = Vec::new();
        self.ancestors(own, budget, &mut |step| {
            let entry = &self.class(step.class).entry;
            let is_certain = entry.origin == Origin::Project && entry.others.is_empty();
            if step.class != own && is_certain && entry.header.kind != ClassKind::Trait {
                all.push(entry.key);
            }
        });
        (!all.is_empty()).then_some(all)
    }

    /// Which of the classes that name a trait like this one mean this one, up to one more than
    /// [`MAX_USERS`].
    pub(crate) fn users(&self, used: Key, named: &[u32], budget: &Budget) -> Option<Vec<Key>> {
        let own = self.number(used)?;
        let mut all = Vec::new();
        for user in named {
            let traits = &self.made_from(*user, budget)?.traits.known;
            if !budget.spend(1 + traits.len()) {
                return None;
            }
            if traits.iter().any(|link| link.class == own) {
                all.push(self.class(*user).entry.key);
            }
            if all.len() > MAX_USERS {
                break;
            }
        }
        Some(all)
    }

    /// What the comments of a class and of what it is made from name with `@mixin`, each with the
    /// name of the class that says it.
    pub(crate) fn mixins(&self, class: Key, budget: &Budget) -> Option<Vec<(Name, Ty)>> {
        let mut all = Vec::new();
        self.ancestors(self.number(class)?, budget, &mut |step| {
            let Header { name, mixins, .. } = self.header(step.class);
            let mut others = self.variants(step.class);
            if !mixins.is_empty() && others.all(|class| self.header(class).mixins == *mixins) {
                let mixins = mixins.iter().take_while(|ty| budget.spend(ty.work()));
                all.extend(mixins.map(|ty| (*name, step.meaning.fill(ty, &|| None))));
            }
        });
        (!all.is_empty()).then_some(all)
    }

    /// Whether a class is another one or has it as a parent. `None` if that is not known.
    pub(crate) fn is_a(&self, class: Key, other: Name, budget: &Budget) -> Option<bool> {
        let mut visited = Visited::new(budget);
        let mut is_complete = true;
        let is_of_project = self.is_of_project(other);
        let mut waiting = vec![self.number(class)?];
        while let Some(class) = waiting.pop() {
            if !visited.enter(class) {
                continue;
            }
            let header = self.header(class);
            // A parent that is not known has the right name all the same.
            let mut named = header.parents.iter().chain(&header.interfaces);
            let is_other = |ty: &Ty| matches!(ty, Ty::Class((name, _)) if *name == other);
            if header.name == other || named.any(is_other) {
                return Some(true);
            }
            is_complete &= !self.is_broken(class);
            let made_from = self.made_from(class, budget)?;
            // What Laravel's own classes extend is not in the project.
            let is_settled = is_of_project && self.is_partial(class);
            for links in [&made_from.parents, &made_from.interfaces] {
                is_complete &= links.is_complete || is_settled;
                waiting.extend(links.known.iter().map(|link| link.class));
            }
        }
        (is_complete && !visited.is_cut).then_some(false)
    }

    /// What the type parameters of a parent stand for in a class. It can have the same parent
    /// several times, and then all of them have to agree.
    pub(crate) fn as_parent(&self, class: Key, parent: Name, budget: &Budget) -> Option<Bindings> {
        let mut found = None::<Bindings>;
        let mut visited = Vec::<Step>::new();
        let mut waiting = vec![self.start(self.number(class)?)];
        while let Some(step) = waiting.pop() {
            if !budget.spend(CLASS + visited.len()) || visited.len() == MAX_ANCESTORS {
                return None;
            }
            let is_same = |known: &Step| {
                known.class == step.class && known.meaning.bindings == step.meaning.bindings
            };
            if visited.iter().any(is_same) {
                continue;
            }
            if self.header(step.class).name == parent {
                match &mut found {
                    None => found = Some(step.meaning.bindings),
                    Some(found) => agree(found, &step.meaning.bindings),
                }
                continue;
            }
            let made_from = self.made_from(step.class, budget)?;
            for links in [&made_from.parents, &made_from.interfaces, &made_from.traits] {
                waiting.extend(self.follow(&step, links, None, budget));
            }
            visited.push(step);
        }
        found.filter(|found| !found.is_empty())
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
