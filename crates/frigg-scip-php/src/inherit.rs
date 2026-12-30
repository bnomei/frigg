//! Resolve inherited PHP members using cached parent, interface and trait links.
//! Carry generic bindings and trait adaptations from each declaration to the lookup class.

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

/// Bound ancestry walks even for malformed or adversarial inheritance graphs.
const MAX_ANCESTORS: usize = 500;

pub(crate) const MAX_USERS: usize = 50;

const MAX_BELOW: usize = 1000;

const MAX_INTERFACES: usize = 16;

const CLASS: usize = 4;

pub(crate) const FOUND: usize = 16;

/// Trait evidence for Eloquent models with unresolved parents.
static FOR_MODELS: LazyLock<[Name; 2]> = LazyLock::new(|| {
    [
        "Illuminate\\Database\\Eloquent\\Factories\\HasFactory",
        "Illuminate\\Database\\Eloquent\\SoftDeletes",
    ]
    .map(class_name)
});

pub(crate) type Bindings = Vec<(Name, Ty)>;

written! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Meaning {
        /// `self` denotes the consuming class for a trait.
        pub own: Name,
        pub bindings: Bindings,
    }

    /// Dispatch path from a source name to the underlying declaration.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Way {
        Itself,
        /// Eloquent properties can dispatch to a value accessor, `Attribute` or relation.
        Value,
        Attribute,
        Relation,
        /// Laravel supplies the first argument of a query scope implicitly.
        Scope,
        /// Forwarded call with a different return value.
        Passed,
    }

    #[derive(Debug, Clone)]
    pub struct Found<'p> {
        /// Declaring class, not necessarily the receiver.
        pub class: Key,
        pub class_name: Name,
        pub kind: ClassKind,
        pub origin: Origin,
        pub way: Way,
        /// Declaring class bindings expressed in the lookup class's context.
        pub of: Meaning,
        pub member: &'p MemberEntry,
        pub visibility: Visibility,
        /// Competing class or trait declarations can supply the same member.
        pub is_unsure: bool,
        /// Underlying receiver when dispatch forwards to a different object.
        pub inner: Option<Ty>,
    }

    #[derive(Debug, Default)]
    pub struct Inherited<'p> {
        /// Selected declaration, including a PHPDoc fallback for virtual properties.
        pub found: Option<Found<'p>>,
        /// First matching docblock-only member.
        pub described: Option<Found<'p>>,
        /// Magic dispatch for missing or inaccessible members. Not checked for public hits.
        pub has_magic: bool,
        /// Incomplete ancestry can affect the result.
        pub is_open: bool,
        /// A missing trait may supply otherwise unresolved members.
        pub has_unknown_trait: bool,
        /// Incomplete class or trait code can hide a private member.
        pub is_itself_open: bool,
    }
}

impl Meaning {
    pub(crate) fn itself(class: &Header) -> Self {
        Self {
            own: class.name,
            bindings: Vec::new(),
        }
    }

    /// Substitute class parameters and trait-relative `self` and `parent`.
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

/// Bind class parameters after resolving each argument in its use-site context.
pub(crate) fn bind(class: &Header, arguments: &[Ty], fill: impl Fn(&Ty) -> Ty) -> Bindings {
    // The one-argument `Collection<Item>` shorthand omits the key type.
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

pub(crate) fn work(bindings: &Bindings) -> usize {
    bindings.iter().map(|(_, ty)| 1 + ty.work()).sum()
}

#[derive(Debug)]
struct Link {
    class: u32,
    /// Index into the declaring header's corresponding type list.
    at: usize,
}

#[derive(Debug)]
struct Links {
    types: fn(&Header) -> &[Ty],
    known: Vec<Link>,
    is_complete: bool,
}

#[derive(Debug)]
pub(crate) struct MadeFrom {
    /// Charge each query the original lookup cost so cache order cannot affect results.
    steps: usize,
    parents: Links,
    interfaces: Links,
    traits: Links,
}

#[derive(Clone)]
struct Step {
    class: u32,
    /// Bindings relative to the class where lookup started.
    meaning: Meaning,
}

#[derive(Clone, Copy)]
struct Wanted {
    space: Space,
    name: Name,
    is_doc: bool,
}

/// Equally ranked declarations must agree on a single target.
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
            known.of.bindings.clear();
        }
        if known.inner != found.inner {
            known.inner = Some(Ty::Unknown);
        }
    }
}

struct Visited<'b> {
    classes: FxHashSet<u32>,
    budget: &'b Budget,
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

    /// Resolve direct ancestry in the declaring file's scope. `None` means budget exhaustion.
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

    /// Infer Eloquent ancestry from model traits or relations when the parent is unavailable.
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

    /// Bind a trait's `self` to its consuming class, `user`.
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

    fn variants(&self, class: u32) -> impl Iterator<Item = u32> + '_ {
        let others = self.class(class).entry.others.iter();
        let others = others.filter_map(|key| self.number(*key));
        std::iter::once(class).chain(others)
    }

    fn is_broken(&self, class: u32) -> bool {
        let mut variants = self.variants(class);
        variants.any(|class| self.header(class).is_broken)
    }

    fn is_partial(&self, class: u32) -> bool {
        self.class(class).entry.origin == Origin::Laravel
    }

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

    /// Resolve nested traits without breaking ties by declaration order. Concrete methods
    /// take precedence over abstract requirements.
    fn search_traits<'p>(
        &'p self,
        user: &Step,
        wanted: Wanted,
        result: &mut Inherited<'p>,
        budget: &Budget,
    ) -> Option<Found<'p>> {
        let traits = &self.made_from(user.class, budget)?.traits;
        result.has_unknown_trait |= !traits.is_complete && !wanted.is_doc;
        if traits.known.is_empty() {
            return None;
        }
        let mut real = Fitting::default();
        let mut asked_for = Fitting::default();
        let mut visited = FxHashSet::default();
        // Carry visibility changes from trait adaptations along the lookup path.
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

    /// Prefer a derived interface's declaration; unrelated interfaces must agree.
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

    /// Resolve in PHP precedence order: class, traits, parent chain, then interfaces.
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
        // An inherited implementation can satisfy an abstract trait requirement.
        let mut asked_for = None;
        let mut commented = None;
        let mut waiting = Vec::new();
        let mut next = Some(self.start(self.number(class)?));
        let mut passed = 0;
        let mut has_partial = false;
        while let Some(step) = next.take() {
            // Malformed inheritance can be cyclic.
            if passed == MAX_ANCESTORS || !budget.spend(CLASS) {
                result.is_open = true;
                break;
            }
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
            // A class declaration shadows traits even when the member is private.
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
        // An unresolved parent could take precedence over any interface match.
        if result.found.is_none() && !result.is_open {
            self.search_interfaces(waiting, real, &mut result, budget);
        }
        result.found = result.found.or(commented);
        // A partial stub cannot rule out additional members unless a public match was found.
        let is_public = |found: &Found<'_>| found.visibility == Visibility::Public;
        result.is_open |= has_partial && !result.found.as_ref().is_some_and(is_public);
        (!budget.is_spent()).then_some(result)
    }

    /// Visit traits before parents and interfaces last. The result records ancestry completeness.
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

    /// Collect unambiguous, non-private ancestor members overridden by this declaration.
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
            // Competing class declarations make the override target ambiguous.
            if step.class != own && self.class(step.class).entry.others.is_empty() {
                let found = self.own_member(step, wanted, budget);
                let found = found
                    .filter(|found| !found.is_unsure && found.visibility != Visibility::Private);
                all.extend(found.filter(|_| budget.spend(FOUND)));
            }
        });
        (!all.is_empty()).then_some(all)
    }

    /// Assume a descendant override is possible when the search exceeds its limit.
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

    /// A computed Livewire action can reach public methods on the owner, its parents and traits.
    pub(crate) fn action_names(&self, class: Key, budget: &Budget) -> Option<Vec<&str>> {
        let mut names = Vec::new();
        self.ancestors(self.number(class)?, budget, &mut |step| {
            let declared = self.class(step.class);
            if declared.entry.origin != Origin::Project || !budget.spend(declared.members.len()) {
                return;
            }
            for member in &declared.members {
                let facts = &member.facts;
                if facts.is_action(facts.visibility) {
                    names.push(facts.text.as_ref());
                }
            }
        })?;
        Some(names)
    }

    /// Verify trait users by resolved identity, retaining one extra result to detect overflow.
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

    /// Pair inherited `@mixin` types with the class that declared each annotation.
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

    /// `None` indicates incomplete ancestry rather than a disproved subtype relation.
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
            // A declared parent name is usable even if the parent itself is missing.
            let mut named = header.parents.iter().chain(&header.interfaces);
            let is_other = |ty: &Ty| matches!(ty, Ty::Class((name, _)) if *name == other);
            if header.name == other || named.any(is_other) {
                return Some(true);
            }
            is_complete &= !self.is_broken(class);
            let made_from = self.made_from(class, budget)?;
            // Partial Laravel stubs can omit parent classes.
            let is_settled = is_of_project && self.is_partial(class);
            for links in [&made_from.parents, &made_from.interfaces] {
                is_complete &= links.is_complete || is_settled;
                waiting.extend(links.known.iter().map(|link| link.class));
            }
        }
        (is_complete && !visited.is_cut).then_some(false)
    }

    /// Only follow class `extends` links. The final Filament parent need not be indexed.
    pub(crate) fn extends_filament(&self, class: Key, budget: &Budget) -> Option<bool> {
        let mut number = self.number(class)?;
        let mut visited = Visited::new(budget);
        while visited.enter(number) {
            let entry = &self.class(number).entry;
            if entry.header.kind != ClassKind::Class
                || entry.origin != Origin::Project
                || (entry.key != class && !entry.others.is_empty())
            {
                return None;
            }
            if entry.header.has_filament_parent {
                return Some(true);
            }
            let parents = &self.made_from(number, budget)?.parents;
            if !parents.is_complete {
                return None;
            }
            let [parent] = parents.known.as_slice() else {
                return Some(false);
            };
            number = parent.class;
        }
        None
    }

    /// Reconcile generic bindings across every inheritance path to the same parent.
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

/// Ignore missing bindings, but mark conflicting known types ambiguous.
fn agree(known: &mut Bindings, other: &Bindings) {
    for ((_, known), (_, other)) in known.iter_mut().zip(other) {
        if known.is_unknown() {
            known.clone_from(other);
        } else if known != other && !other.is_unknown() {
            *known = Ty::unclear();
        }
    }
}
