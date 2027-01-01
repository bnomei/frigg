//! File-local type inference for Roc. Method, field and tag lookups wait on open
//! types until [`Reader::unify`] supplies enough information to resolve them.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{Rest, TypeKind};
use crate::project::{Answer, Question, TypeAnswer, ValueAnswer};
use crate::read::{At, Mention, Reader, local_mention};
use crate::types::{Change, Definition, Field, Id, PART, Required, Scheme, Tag, Ty, Values};
use crate::{HookResult, binary_hook, range};

use frigg_scip::{Budget, Key, Name};

/// Bounds recursive method requirements even when each step grows the type.
const MAX_CHAIN: u32 = 64;

/// Sites at this level are instantiated separately for each use of a function.
const GENERAL: u32 = u32::MAX;

#[derive(Debug)]
struct Open {
    /// Inference depth. A function cannot generalize variables from an outer scope.
    level: u32,
    ty: Option<Ty>,
    /// Pending constraints indexed in the file's wait list.
    waits: Vec<u32>,
}

/// A type-dependent method, field or tag reference. Each instantiation of a generic
/// function gets a separate site; the original reference resolves only if all agree.
#[derive(Debug)]
pub(crate) struct Site {
    pub at: At,
    /// Only an actual call can introduce an implicit key dependency.
    close: Option<At>,
    found: Option<Mention>,
    /// External callers may supply additional type instantiations.
    is_shared: bool,
    level: u32,
    /// Parent in the set of equivalent sites.
    same: Option<u32>,
    /// Original site in the function body for this instantiation.
    of: Option<u32>,
}

/// Inference table boundaries saved by [`Reader::start`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mark {
    waits: usize,
    values: usize,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Codec {
    Encoder,
    Parser,
}

/// Type constraint from a value's construction or use.
#[derive(Debug, Clone)]
pub(crate) enum Use {
    /// `value.name()` with the signature inferred at the call site.
    Method {
        name: Name,
        ty: Ty,
        site: Option<u32>,
    },
    /// `value.name`, or the field in a pattern.
    Field {
        name: Name,
        ty: Ty,
        site: u32,
        /// `value.?name`
        is_optional: bool,
    },
    /// `value.0`
    Part { index: usize, ty: Ty },
    /// `Name(a, b)`, as a value or a pattern.
    Tag {
        name: Name,
        values: Vec<Ty>,
        site: u32,
    },
    /// Record updates are partial; literals specify the entire field set.
    Record {
        fields: Vec<(Name, Ty, u32)>,
        is_whole: bool,
    },
    /// Wait for the literal's type before looking up its interpolation hook.
    Interpolation { at: At, values: Vec<Ty> },
    /// Both parentheses of `Str.inspect`: direct hook at `(`, dependencies at `)`.
    Inspect(At),
    /// The list item or the result of the key function, not the whole list.
    Order(At),
    /// Binary operators dispatch on the common outer type of both operands.
    Operator(At),
    /// Defaults to Str. Only plain quoted expressions have a `from_quote` site.
    String(Option<At>),
    /// Defaults to Dec after other literals have settled.
    Number,
}

impl Use {
    /// Types that depend on resolving this constraint.
    fn types(&self) -> Vec<Ty> {
        match self {
            Self::Method { ty, .. } | Self::Field { ty, .. } | Self::Part { ty, .. } => {
                vec![ty.clone()]
            }
            Self::Tag { values, .. } | Self::Interpolation { values, .. } => values.clone(),
            Self::Record { fields, .. } => fields.iter().map(|(_, ty, _)| ty.clone()).collect(),
            Self::Inspect(_)
            | Self::Order(_)
            | Self::Operator(_)
            | Self::String(_)
            | Self::Number => Vec::new(),
        }
    }
}

/// Method dependency chain for detecting recursive requirements.
#[derive(Debug)]
struct Chain {
    before: Option<Rc<Chain>>,
    length: u32,
    method: (Id, Name),
    signature: Ty,
}

/// Deferred constraint with its method dependency chain.
#[derive(Debug)]
struct Wait {
    ty: Ty,
    what: Use,
    chain: Option<Rc<Chain>>,
}

/// Inference variables, deferred constraints and reference sites for one file.
#[derive(Debug, Default)]
pub(crate) struct Table {
    open: Vec<Open>,
    pub level: u32,
    waits: Vec<Option<Wait>>,
    ready: VecDeque<u32>,
    chain: Option<Rc<Chain>>,
    /// An inference variable moved to an outer scope.
    is_lowered: bool,
    sites: Vec<Site>,
    /// Instantiated collection keys, checked after argument and result inference.
    hashes: Vec<(At, Ty)>,
    /// Keep the JSON argument or result until inference ends, even for unresolved owners.
    pub codecs: Vec<(At, Codec, Ty)>,
    /// Mutually recursive values awaiting generalization in an enclosing scope.
    pub values: Vec<(Key, bool)>,
}

impl Table {
    pub(crate) fn fresh(&mut self) -> Ty {
        self.open.push(Open {
            level: self.level,
            ty: None,
            waits: Vec::new(),
        });
        Ty::Open(self.open.len() as u32 - 1)
    }

    /// File-scoped inference variable, independent of current nesting.
    pub(crate) fn fresh_outside(&mut self) -> Ty {
        let level = std::mem::replace(&mut self.level, 0);
        let ty = self.fresh();
        self.level = level;
        ty
    }

    pub(crate) fn mark(&self) -> Mark {
        Mark {
            waits: self.waits.len(),
            values: self.values.len(),
        }
    }

    fn site(&mut self, at: At, of: Option<u32>) -> u32 {
        self.sites.push(Site {
            at,
            close: None,
            found: None,
            is_shared: false,
            level: self.level,
            same: None,
            of,
        });
        self.sites.len() as u32 - 1
    }

    /// Representative of a set of equivalent sites.
    fn first_site(&mut self, mut site: u32, budget: &Budget) -> u32 {
        while let Some(same) = self.sites[site as usize].same {
            if !budget.spend(1) {
                break;
            }
            // Compress the path for subsequent lookups.
            let next = self.sites[same as usize].same;
            if next.is_some() {
                self.sites[site as usize].same = next;
            }
            site = same;
        }
        site
    }
}

/// Substitutions shared by all constraints of a single instantiation.
struct Instance<'a> {
    budget: &'a Budget,
    table: &'a mut Table,
    values: Values,
    sites: FxHashMap<u32, u32>,
}

impl Change for Instance<'_> {
    fn leaf(&mut self, ty: &Ty) -> Option<Ty> {
        let Ty::Variable(name) = ty else {
            return None;
        };
        let value = self.values.entry(*name).or_insert_with(|| {
            let _ = self.budget.spend(PART);
            self.table.fresh()
        });
        Some(value.clone())
    }

    fn id(&mut self, id: Id) -> Option<Id> {
        let Id::Site(site) = id else {
            return None;
        };
        let first = self.table.first_site(site, self.budget);
        let Site { at, level, .. } = self.table.sites[first as usize];
        if level != GENERAL {
            return None;
        }
        let own = self.sites.entry(first).or_insert_with(|| {
            let _ = self.budget.spend(PART);
            self.table.site(at, Some(first))
        });
        Some(Id::Site(*own))
    }
}

impl Reader<'_, '_, '_> {
    pub(crate) fn fresh(&mut self) -> Ty {
        self.table.fresh()
    }

    /// Follow bindings only at the root; nested types may still be open.
    pub(crate) fn known(&self, ty: &Ty) -> Ty {
        let _ = self.budget.spend(4);
        let mut ty = ty;
        while let Ty::Open(number) = ty {
            match &self.table.open[*number as usize].ty {
                Some(next) if self.budget.spend(1) => ty = next,
                _ => break,
            }
        }
        ty.clone()
    }

    /// Propagates compatible type information and wakes deferred lookups.
    /// Conflicting concrete types do not produce diagnostics or prove a match.
    pub(crate) fn unify(&mut self, one: &Ty, other: &Ty) {
        self.join(one, other);
        self.run();
    }

    fn join(&mut self, one: &Ty, other: &Ty) {
        let budget = self.budget;
        budget.deeper(|| self.join_known(self.known(one), self.known(other)));
    }

    fn join_all(&mut self, some: &[Ty], others: &[Ty]) {
        for (one, other) in some.iter().zip(others) {
            self.join(one, other);
        }
    }

    fn join_known(&mut self, one: Ty, other: Ty) {
        match (one, other) {
            (Ty::Unknown, _) | (_, Ty::Unknown) => {}
            (Ty::Open(one), Ty::Open(other)) => {
                let level = |number: u32| self.table.open[number as usize].level;
                match () {
                    () if one == other => {}
                    () if level(one) < level(other) => self.bind(other, Ty::Open(one)),
                    () => self.bind(one, Ty::Open(other)),
                }
            }
            (Ty::Open(number), ty) | (ty, Ty::Open(number)) => {
                let level = self.table.open[number as usize].level;
                if self.fits(number, level, &ty) {
                    self.bind(number, ty);
                }
            }
            (
                Ty::Named { id, arguments },
                Ty::Named {
                    id: other,
                    arguments: others,
                },
            ) => {
                if id == other {
                    self.join_all(&arguments, &others);
                }
            }
            // A literal becomes the type that is expected.
            (ty @ Ty::Named { .. }, other @ (Ty::Record(_) | Ty::Tags(_)))
            | (other @ (Ty::Record(_) | Ty::Tags(_)), ty @ Ty::Named { .. }) => {
                if let Some(ty) = self.inside(&ty) {
                    self.join(&ty, &other);
                }
            }
            (Ty::Record(one), Ty::Record(other)) => {
                for field in &one.fields {
                    if let Some(other) = find(&other.fields, field.name, |field| field.name) {
                        self.compare(field.id, other.id);
                        self.join(&field.ty, &other.ty);
                    }
                }
            }
            (Ty::Tags(one), Ty::Tags(other)) => {
                for tag in &one.tags {
                    if let Some(other) = find(&other.tags, tag.name, |tag| tag.name) {
                        self.compare(tag.id, other.id);
                        self.join_values(&tag.values, &other.values);
                    }
                }
            }
            (Ty::Tuple(some), Ty::Tuple(others)) => self.join_all(&some, &others),
            (Ty::Function(one), Ty::Function(other)) => {
                self.join_all(&one.parameters, &other.parameters);
                self.join(&one.result, &other.result);
            }
            _ => {}
        }
    }

    /// `Name(1, 2)` and `Name((1, 2))` are the same.
    fn join_values(&mut self, some: &[Ty], others: &[Ty]) {
        match (some, others) {
            ([one], [_, _, ..]) => self.join(one, &Ty::Tuple(others.into())),
            ([_, _, ..], [other]) => self.join(&Ty::Tuple(some.into()), other),
            _ => self.join_all(some, others),
        }
    }

    fn bind(&mut self, number: u32, ty: Ty) {
        let open = &mut self.table.open[number as usize];
        let mut waits = std::mem::take(&mut open.waits);
        if let Ty::Open(other) = ty {
            let others = &mut self.table.open[other as usize].waits;
            // Merge smaller wait lists into larger ones to limit repeated moves.
            if others.len() < waits.len() {
                std::mem::swap(others, &mut waits);
            }
            let _ = self.budget.spend(waits.len());
            others.append(&mut waits);
        } else {
            self.table.ready.extend(waits);
        }
        self.table.open[number as usize].ty = Some(ty);
    }

    /// Reject recursive bindings and lower nested inference variables to the binding's level.
    fn fits(&mut self, number: u32, level: u32, ty: &Ty) -> bool {
        let budget = self.budget;
        let fits = budget.deeper(|| match self.known(ty) {
            Ty::Unknown | Ty::Outside | Ty::Variable(_) | Ty::Rigid(_) => true,
            Ty::Open(other) => {
                let open = &mut self.table.open[other as usize];
                self.table.is_lowered |= level < open.level;
                open.level = open.level.min(level);
                other != number
            }
            Ty::Named { arguments, .. } | Ty::Tuple(arguments) => {
                arguments.iter().all(|ty| self.fits(number, level, ty))
            }
            Ty::Record(record) => record.fields.iter().all(|field| {
                self.lower_site(field.id, level);
                self.fits(number, level, &field.ty)
            }),
            Ty::Tags(union) => union.tags.iter().all(|tag| {
                self.lower_site(tag.id, level);
                tag.values.iter().all(|ty| self.fits(number, level, ty))
            }),
            Ty::Function(signature) => {
                let mut parameters = signature.parameters.iter();
                parameters.all(|ty| self.fits(number, level, ty))
                    && self.fits(number, level, &signature.result)
            }
        });
        fits.unwrap_or(false)
    }

    // ---- names that depend on types ----

    pub(crate) fn site(&mut self, at: At) -> u32 {
        self.table.site(at, None)
    }

    pub(crate) fn call_site(&mut self, at: At, close: Option<At>) -> u32 {
        let site = self.site(at);
        self.table.sites[site as usize].close = close;
        site
    }

    fn first_site(&mut self, site: u32) -> u32 {
        self.table.first_site(site, self.budget)
    }

    fn lower_site(&mut self, id: Option<Id>, level: u32) {
        if let Some(Id::Site(site)) = id {
            let site = self.first_site(site);
            let site = &mut self.table.sites[site as usize];
            site.level = site.level.min(level);
        }
    }

    /// Conflicting targets leave the reference open.
    fn mean(&mut self, site: u32, mention: Mention) {
        let site = self.first_site(site);
        let found = &mut self.table.sites[site as usize].found;
        *found = match *found {
            Some(before) if before != mention => Some(Mention::Open),
            _ => Some(mention),
        };
    }

    fn mean_id(&mut self, site: u32, id: Option<Id>) {
        match id {
            Some(Id::Site(other)) => {
                let (site, other) = (self.first_site(site), self.first_site(other));
                if site == other {
                    return;
                }
                let one = &mut self.table.sites[site as usize];
                let (found, is_shared, level) = (one.found.take(), one.is_shared, one.level);
                one.same = Some(other);
                let first = &mut self.table.sites[other as usize];
                first.is_shared |= is_shared;
                first.level = first.level.min(level);
                if let Some(found) = found {
                    self.mean(other, found);
                }
            }
            Some(Id::Outside) => self.mean(site, Mention::Outside),
            Some(id) => self.mean(site, Mention::Refer(id)),
            None => {}
        }
    }

    /// Unifying types also unifies their corresponding field and tag sites.
    fn compare(&mut self, one: Option<Id>, other: Option<Id>) {
        match (one, other) {
            (Some(Id::Site(site)), id) | (id, Some(Id::Site(site))) => self.mean_id(site, id),
            _ => {}
        }
    }

    /// For unresolved receivers, `only` checks whether a unique method exists.
    pub(crate) fn say_sites(&mut self, only: impl Fn(At) -> Option<Mention>) {
        for (at, key) in std::mem::take(&mut self.table.hashes) {
            if !self.budget.spend(1) {
                return;
            }
            self.say_hash(at, &key);
        }
        for (at, codec, ty) in std::mem::take(&mut self.table.codecs) {
            if !self.budget.spend(1) {
                return;
            }
            self.codec_hook(at, codec, &ty);
        }
        for site in std::mem::take(&mut self.unclear) {
            let first = self.first_site(site);
            let first = &self.table.sites[first as usize];
            if first.found.is_none()
                && let Some(only) = only(self.table.sites[site as usize].at)
            {
                self.mean(site, only);
            }
        }
        self.say_uses();
        for site in 0..self.table.sites.len() as u32 {
            let Site { at, of, .. } = self.table.sites[site as usize];
            let first = self.first_site(site);
            let first = &self.table.sites[first as usize];
            if let (Some(found), None) = (first.found, of) {
                let mention = match first.is_shared {
                    true => Mention::Open,
                    false => found,
                };
                self.say(at, mention);
            }
        }
    }

    /// Propagate targets from call sites to function bodies. Unresolved uses prevent a link.
    fn say_uses(&mut self) {
        let mut uses = Vec::new();
        for site in 0..self.table.sites.len() as u32 {
            if let Some(of) = self.table.sites[site as usize].of {
                let (one, of) = (self.first_site(site), self.first_site(of));
                uses.extend((one != of).then_some((one, of)));
            }
        }
        if !self.budget.spend(4 * uses.len()) {
            return;
        }
        uses.sort_unstable();
        let used: FxHashSet<u32> = uses.iter().map(|(_, of)| *of).collect();
        let mut waiting: Vec<u32> = uses.iter().map(|(one, _)| *one).collect();
        waiting.dedup();
        for site in &waiting {
            let one = &mut self.table.sites[*site as usize];
            one.is_shared |= one.found.is_none() && !used.contains(site);
        }
        while let Some(site) = waiting.pop() {
            let Site {
                found, is_shared, ..
            } = self.table.sites[site as usize];
            let first = uses.partition_point(|(one, _)| *one < site);
            for (_, of) in uses[first..].iter().take_while(|(one, _)| *one == site) {
                if !self.budget.spend(2) {
                    return;
                }
                let one = &self.table.sites[*of as usize];
                let before = (one.found, one.is_shared);
                if let Some(found) = found {
                    self.mean(*of, found);
                }
                let one = &mut self.table.sites[*of as usize];
                one.is_shared |= is_shared;
                if before != (one.found, one.is_shared) {
                    waiting.push(*of);
                }
            }
        }
    }

    // ---- constraints ----

    /// Return the common operand type, or stop a chain at an uncertain pair.
    pub(crate) fn binary_operator(&mut self, at: At, left: Ty, right: Ty) -> Ty {
        // An unresolved expression can leave its fresh root entirely untouched.
        // Don't let the other operand supply its only evidence for dispatch.
        for root in [&left, &right] {
            if let Ty::Open(number) = root {
                let open = &self.table.open[*number as usize];
                if open.ty.is_none() && open.waits.is_empty() {
                    return Ty::Unknown;
                }
            }
        }
        self.unify(&left, &right);
        // Unification ignores conflicting concrete types. Only a shared root
        // can safely defer dispatch until a later use supplies the owner.
        match (self.known(&left), self.known(&right)) {
            (Ty::Named { id, .. }, Ty::Named { id: other, .. }) if id == other => {}
            (Ty::Open(a), Ty::Open(b)) if a == b => {}
            (Ty::Named { .. }, _) | (_, Ty::Named { .. }) => return Ty::Unknown,
            _ => return left,
        }
        self.apply(&left, Use::Operator(at));
        left
    }

    pub(crate) fn apply(&mut self, ty: &Ty, what: Use) {
        self.settle(ty, what);
        self.run();
    }

    fn run(&mut self) {
        while let Some(number) = self.table.ready.pop_front() {
            if let Some(wait) = self.table.waits[number as usize].take() {
                let chain = std::mem::replace(&mut self.table.chain, wait.chain);
                self.settle(&wait.ty, wait.what);
                self.table.chain = chain;
            }
        }
    }

    fn settle(&mut self, ty: &Ty, what: Use) {
        if !self.budget.spend(1) {
            return;
        }
        let known = self.known(ty);
        if let Ty::Open(number) = known {
            let _ = self.budget.spend(PART);
            let wait = self.table.waits.len() as u32;
            self.table.waits.push(Some(Wait {
                ty: known,
                what,
                chain: self.table.chain.clone(),
            }));
            return self.table.open[number as usize].waits.push(wait);
        }
        match what {
            Use::Method { name, ty, site } => self.method(&known, name, &ty, site),
            Use::String(Some(at)) => self.quote_hook(at, &known),
            Use::String(None) | Use::Number => {}
            Use::Inspect(at) => self.inspect(at, &known),
            Use::Order(at) => {
                if let Ty::Named { id, .. } = known {
                    self.hook(at, id, "order_relative_to", 2, HookResult::Ordering);
                }
            }
            Use::Operator(at) => {
                if let Ty::Named { id, .. } = known
                    && let Some((name, result)) = self.text.get(range(at)).and_then(binary_hook)
                {
                    self.hook(at, id, name, 2, result);
                }
            }
            Use::Interpolation { at, values } => {
                // A default Str or an unknown owner must not select a project method by name.
                let Ty::Named { id, .. } = known else {
                    return;
                };
                if self.definition(id).is_none_or(|ty| ty.is_builtin) {
                    return;
                }
                // The hook returns Try((Iter(item) -> Owner), err). Only its item type
                // can constrain references inside the interpolations.
                let item = self.fresh();
                let iter = self.builtin("Iter", vec![item.clone()]);
                let assemble = Ty::function(vec![iter], known.clone());
                let result = self.builtin("Try", vec![assemble, Ty::Unknown]);
                let used = Ty::function(vec![Ty::Unknown], result);
                let site = self.site(at);
                self.method(&known, Name::of("from_interpolation"), &used, Some(site));
                if !matches!(self.known(&item), Ty::Open(_)) {
                    for value in values {
                        self.join(&value, &item);
                    }
                }
            }
            Use::Tag { name, values, site } => self.tag(&known, name, values, site),
            Use::Part { index, ty } => {
                if let Some(Ty::Tuple(parts)) = self.inside(&known)
                    && let Some(part) = parts.get(index)
                {
                    self.join(part, &ty);
                }
            }
            Use::Field {
                name,
                ty,
                site,
                is_optional,
            } => {
                let Some(found) = self.field(&known, name, site) else {
                    return;
                };
                match is_optional {
                    true => {
                        let tried = self.builtin("Try", vec![found, Ty::Unknown]);
                        self.join(&tried, &ty);
                    }
                    false => self.join(&found, &ty),
                }
            }
            Use::Record { fields, .. } => {
                for (name, ty, site) in fields {
                    if let Some(found) = self.field(&known, name, site) {
                        self.join(&found, &ty);
                    }
                }
            }
        }
    }

    fn field(&mut self, ty: &Ty, name: Name, site: u32) -> Option<Ty> {
        match self.inside(ty)? {
            Ty::Outside => self.mean(site, Mention::Outside),
            Ty::Record(record) => {
                let field = find(&record.fields, name, |field| field.name)?;
                self.mean_id(site, field.id);
                return Some(field.ty.clone());
            }
            _ => {}
        }
        None
    }

    fn tag(&mut self, ty: &Ty, name: Name, values: Vec<Ty>, site: u32) {
        // `list.map(Name)`
        if let (Ty::Function(signature), true) = (ty, values.is_empty()) {
            let values = signature.parameters.clone();
            return self.settle(&signature.result, Use::Tag { name, values, site });
        }
        match self.inside(ty) {
            Some(Ty::Outside) => self.mean(site, Mention::Outside),
            Some(Ty::Tags(union)) => {
                if let Some(tag) = find(&union.tags, name, |tag| tag.name) {
                    self.mean_id(site, tag.id);
                    self.join_values(&tag.values, &values);
                }
            }
            _ => {}
        }
    }

    /// Expose a type's representation only where its opacity permits.
    pub(crate) fn inside(&self, ty: &Ty) -> Option<Ty> {
        let Ty::Named { id, arguments } = ty else {
            return Some(ty.clone());
        };
        let definition = self.definition(*id)?;
        let is_visible = definition.kind != TypeKind::Opaque || definition.file == self.file;
        is_visible.then(|| definition.backing(arguments, self.budget))
    }

    pub(crate) fn definition(&self, id: Id) -> Option<Definition> {
        match id {
            Id::Key(key) => match self.view.ask(Question::Definition(key))? {
                Answer::Definition(definition) => Some(definition),
                _ => None,
            },
            Id::Local(number) => Some(self.local_types.get(&number)?.definition.clone()),
            Id::Outside | Id::Site(_) => None,
        }
    }

    fn named_method(&mut self, id: Id, name: Name) -> (Option<Mention>, Option<Scheme>) {
        match id {
            Id::Key(of) => {
                let answer = self.view.ask(Question::Member { of, name });
                self.answered(answer)
            }
            Id::Local(number) => {
                let local = self.local_types.get(&number);
                let member = local.and_then(|local| local.members.get(&name)).cloned();
                let (id, scheme) = member.unzip();
                (id.map(local_mention), scheme)
            }
            Id::Outside | Id::Site(_) => (None, None),
        }
    }

    fn try_parts<'a>(&self, ty: &'a Ty) -> Option<(&'a Ty, &'a Ty)> {
        if let Ty::Named { id, arguments } = ty
            && let [ok, err] = arguments.as_ref()
            && let Ty::Named { id: tried, .. } = self.builtin("Try", Vec::new())
            && *id == tried
        {
            return Some((ok, err));
        }
        None
    }

    /// Only a concrete project owner with `Str -> Try(Owner, [BadQuotedBytes(Str)])`
    /// can turn a plain quote into a dependency. Never look up the hook by name alone.
    fn quote_hook(&mut self, at: At, owner: &Ty) {
        let Ty::Named { id, arguments } = owner else {
            return;
        };
        if !arguments.is_empty()
            || self
                .definition(*id)
                .is_none_or(|ty| ty.is_builtin || !ty.parameters.is_empty())
        {
            return;
        }
        let (mention, scheme) = self.named_method(*id, Name::of("from_quote"));
        if let (Some(Mention::Refer(target)), Some(scheme)) = (mention, scheme)
            && let Ty::Function(signature) = &scheme.ty
            && let [input @ Ty::Named { .. }] = signature.parameters.as_slice()
            && *input == self.builtin("Str", Vec::new())
            && let Some((ok, Ty::Tags(errors))) = self.try_parts(&signature.result)
            && ok == owner
            && errors.rest == Rest::Nothing
            && let [tag] = errors.tags.as_slice()
            && tag.name == Name::of("BadQuotedBytes")
            && tag.values == signature.parameters
        {
            self.say(at, Mention::Refer(target));
        }
    }

    /// Structural inspection can depend on a payload's hook without calling it on
    /// every branch. Follow declared payloads, not inferred literal sites, function
    /// signatures or the type parameters of arbitrary user-defined wrappers.
    fn inspect(&mut self, (start, end): At, value: &Ty) {
        let close = (end - 1, end);
        let mut pending = vec![(value, (start, start + 1))];
        while let Some((ty, at)) = pending.pop() {
            if !self.budget.spend(1) {
                return;
            }
            match ty {
                Ty::Named { id, arguments } => {
                    let is_list = arguments.len() == 1
                        && matches!(self.builtin("List", Vec::new()), Ty::Named { id: list, .. } if *id == list);
                    if is_list || self.try_parts(ty).is_some() {
                        pending.extend(arguments.iter().map(|ty| (ty, close)));
                    } else if at != close || arguments.is_empty() {
                        self.hook(at, *id, "to_inspect", 1, HookResult::Builtin("Str"));
                    }
                }
                Ty::Tags(union) if union.rest == Rest::Nothing => {
                    for tag in &union.tags {
                        if !self.budget.spend(1 + tag.values.len()) {
                            return;
                        }
                        if matches!(tag.id, Some(Id::Key(_) | Id::Local(_))) {
                            pending.extend(tag.values.iter().map(|ty| (ty, close)));
                        }
                    }
                }
                Ty::Record(record) if record.rest == Rest::Nothing => {
                    for field in &record.fields {
                        if !self.budget.spend(1) {
                            return;
                        }
                        if matches!(field.id, Some(Id::Key(_) | Id::Local(_))) {
                            pending.push((&field.ty, close));
                        }
                    }
                }
                Ty::Tuple(parts) if self.budget.spend(parts.len()) => {
                    pending.extend(parts.iter().map(|ty| (ty, close)));
                }
                Ty::Unknown | Ty::Rigid(_) | Ty::Variable(_) if at == close => {
                    self.say(close, Mention::OpenAs("to_inspect"));
                }
                _ => {}
            }
        }
    }

    /// Only the encoded argument or the success type of the expected built-in `Try`
    /// selects the owner. A nested encoder says nothing about the parser's target.
    fn codec_hook(&mut self, (start, end): At, codec: Codec, ty: &Ty) {
        let ty = self.known(ty);
        let (name, owner) = match codec {
            Codec::Encoder => ("encoder_for", ty),
            Codec::Parser => {
                let Some((ok, _)) = self.try_parts(&ty) else {
                    return;
                };
                ("parser_for", self.known(ok))
            }
        };
        let close = (end - 1, end);
        let open = Mention::OpenAs(name);
        let id = match owner {
            Ty::Named { id, .. } => id,
            Ty::Open(_) | Ty::Unknown | Ty::Rigid(_) | Ty::Variable(_) => {
                return self.say(close, open);
            }
            _ => return,
        };
        let name = Name::of(name);
        let (mention, scheme) = match id {
            Id::Key(of) => match self.view.ask(Question::Member { of, name }) {
                // A standalone `: _` declares a dependency, not a call to a project body.
                Some(Answer::Value(ValueAnswer::Declared {
                    key,
                    is_builtin: false,
                    is_derived: true,
                    ..
                })) => return self.say(close, Mention::Refer(Id::Key(key))),
                answer => self.answered(answer),
            },
            _ => self.named_method(id, name),
        };
        if mention == Some(Mention::Open) {
            return self.say(close, open);
        }
        // Only a verified custom factory gets the call marker `(`. Its returned
        // function consumes the owner or produces it in the parsed `value` field.
        let is_owner = |ty: &Ty| matches!(ty, Ty::Named { id: owner, .. } if *owner == id);
        if let (Some(Mention::Refer(target)), Some(scheme)) = (mention, scheme)
            && let Ty::Function(factory) = &scheme.ty
            && matches!(factory.parameters.as_slice(), [Ty::Variable(_)])
            && let Ty::Function(inner) = &factory.result
            && let Some((ok, _)) = self.try_parts(&inner.result)
            && match (codec, inner.parameters.as_slice(), ok) {
                (Codec::Encoder, [value, state @ Ty::Variable(_)], _) => {
                    is_owner(value) && state == ok
                }
                (Codec::Parser, [state @ Ty::Variable(_)], Ty::Record(record)) => {
                    let field = |name| find(&record.fields, Name::of(name), |field| field.name);
                    record.rest == Rest::Nothing
                        && record.fields.len() == 2
                        && field("value").is_some_and(|f| !f.is_optional && is_owner(&f.ty))
                        && field("rest").is_some_and(|f| !f.is_optional && &f.ty == state)
                }
                _ => false,
            }
        {
            self.say((start, start + 1), Mention::Refer(target));
        }
    }

    /// Follow the instantiated built-in signature so inference can supply the key later.
    pub(crate) fn list_sort(&mut self, at: At, ty: &Ty, arity: usize) {
        let Ty::Function(signature) = ty else { return };
        let key = match (self.text.get(range(at)), signature.parameters.as_slice()) {
            (Some("sort" | "sort_reversed"), [Ty::Named { arguments, .. }]) => arguments.first(),
            (Some("sort_by" | "sort_by_reversed"), [_, Ty::Function(by)]) => Some(&by.result),
            _ => None,
        };
        if let Some(key) = key
            && signature.parameters.len() == arity
            && self.text.as_bytes().get(at.1 as usize) == Some(&b'(')
        {
            // Keep the explicit callee's own link, as for Str.inspect.
            self.settle(key, Use::Order((at.1, at.1 + 1)));
        }
    }

    /// Follow `k.to_hash` only for the key of a built-in Dict or Set. The result
    /// supplies the key for constructors and projections, the receiver for lookups.
    pub(crate) fn key_hash(&mut self, at: At, scheme: &Scheme, ty: &Ty, arity: usize) {
        let (Ty::Function(decl), Ty::Function(used)) = (&scheme.ty, ty) else {
            return;
        };
        if decl.parameters.len() != arity || !self.budget.spend(scheme.required.len()) {
            return;
        }
        for required in scheme.required.iter() {
            if required.id != Some(Id::Outside) || required.method != Name::of("to_hash") {
                continue;
            }
            let first = decl.parameters.first().zip(used.parameters.first());
            for (original, instance) in std::iter::once((&decl.result, &used.result)).chain(first) {
                if let Ty::Named { id, arguments } = original
                    && arguments.first() == Some(&Ty::Variable(required.variable))
                    && ["Dict", "Set"].iter().any(|name| {
                        let builtin = self.view.ask(Question::Builtin(Name::of(name)));
                        matches!(builtin, Some(Answer::Type(TypeAnswer::Declared { key, .. }))
                            if *id == Id::Key(key))
                    })
                    && let Ty::Named { arguments, .. } = instance
                    && let Some(key) = arguments.first()
                    && self.budget.spend(PART)
                {
                    self.table.hashes.push((at, key.clone()));
                    return;
                }
            }
        }
    }

    fn say_hash(&mut self, at: At, key: &Ty) {
        let unresolved = |ty: &Ty| {
            matches!(
                ty,
                Ty::Open(_) | Ty::Rigid(_) | Ty::Unknown | Ty::Variable(_)
            )
        };
        let key = self.known(key);
        let Ty::Named { id, arguments } = &key else {
            if unresolved(&key) {
                self.say(at, Mention::Open);
            }
            return;
        };
        let (mention, scheme) = self.named_method(*id, Name::of("to_hash"));
        let target = match mention {
            Some(Mention::Refer(target)) => target,
            Some(Mention::Open) => return self.say(at, Mention::Open),
            _ => return,
        };
        let Some(Ty::Function(signature)) = scheme.map(|scheme| scheme.ty) else {
            return self.say(at, Mention::Open);
        };
        let [owner, state] = signature.parameters.as_slice() else {
            return;
        };
        // Don't assume a specialized method applies to every instantiation.
        if !arguments.is_empty()
            || unresolved(owner)
            || unresolved(state)
            || unresolved(&signature.result)
        {
            return self.say(at, Mention::Open);
        }
        if owner == &key
            && matches!(state, Ty::Named { .. })
            && *state == self.builtin("Hasher", Vec::new())
            && signature.result == *state
        {
            self.say(at, Mention::Refer(target));
        }
    }

    /// Only link a project hook with the expected signature. Structural fallbacks
    /// must not impose a method requirement or guess a target by name.
    fn hook(&mut self, at: At, id: Id, name: &str, arity: usize, result: HookResult) {
        let (mention, scheme) = self.named_method(id, Name::of(name));
        let is_owner = |ty: &Ty| matches!(ty, Ty::Named { id: owner, .. } if *owner == id);
        if let (Some(Mention::Refer(target)), Some(scheme)) = (mention, scheme)
            && let Ty::Function(signature) = &scheme.ty
            && signature.parameters.len() == arity
            && signature.parameters.iter().all(is_owner)
            && match result {
                HookResult::Builtin(name) => signature.result == self.builtin(name, Vec::new()),
                HookResult::Ordering => {
                    let Ty::Tags(union) = &signature.result else {
                        return;
                    };
                    union.rest == Rest::Nothing
                        && union.tags.len() == 3
                        && ["Before", "Same", "After"].iter().all(|name| {
                            find(&union.tags, Name::of(name), |tag| tag.name)
                                .is_some_and(|tag| tag.values.is_empty())
                        })
                }
                HookResult::Owner => is_owner(&signature.result),
            }
        {
            self.say(at, Mention::Refer(target));
        }
    }

    fn method(&mut self, receiver: &Ty, name: Name, used: &Ty, site: Option<u32>) {
        match receiver {
            Ty::Outside => {
                if let Some(site) = site {
                    self.mean(site, Mention::Outside);
                }
            }
            Ty::Unknown => self.unclear.extend(site),
            Ty::Record(record) => {
                // `record.f(x)` invokes the stored function with `x`, not `record, x`.
                if let (Some(site), Ty::Function(call)) = (site, used)
                    && let [_, args @ ..] = call.parameters.as_slice()
                    && let Some(field) = find(&record.fields, name, |field| field.name)
                    && let Ty::Function(callback) = self.known(&field.ty)
                {
                    self.mean_id(site, field.id);
                    self.join_all(&callback.parameters, args);
                    self.join(&callback.result, &call.result);
                }
            }
            Ty::Rigid(number) => {
                let methods = &self.rigids[*number as usize].methods;
                if !self.budget.spend(methods.len()) {
                    return;
                }
                let mut found = methods.iter().filter(|method| method.method == name);
                if let (Some(Required { id, ty, .. }), None) = (found.next().cloned(), found.next())
                {
                    if let Some(site) = site {
                        self.mean_id(site, id);
                    }
                    self.join(&ty, used);
                }
            }
            Ty::Named { id, .. } => {
                let (mention, scheme) = self.named_method(*id, name);
                if let (Some(site), Some(mention)) = (site, mention) {
                    self.mean(site, mention);
                }
                let Some(scheme) = scheme else {
                    return;
                };
                let chain = self.table.chain.clone();
                if scheme.required.is_empty() || self.follow((*id, name), used, &scheme) {
                    let ty = self.instance(&scheme);
                    if let (Some(Mention::Outside), Some(site), Ty::Function(call)) =
                        (mention, site, used)
                        && let Site {
                            at,
                            close,
                            of: None,
                            ..
                        } = self.table.sites[site as usize]
                    {
                        self.list_sort(at, &ty, call.parameters.len());
                        if let Some(close) = close {
                            self.key_hash(close, &scheme, &ty, call.parameters.len());
                        }
                    }
                    self.join(&ty, used);
                }
                self.table.chain = chain;
            }
            _ => {}
        }
    }

    /// Stop at a repeated method signature or the dependency chain limit.
    fn follow(&mut self, method: (Id, Name), used: &Ty, scheme: &Scheme) -> bool {
        let signature = self.closed(used, &Ty::Open);
        let mut before = self.table.chain.clone();
        let length = before.as_ref().map_or(0, |chain| chain.length) + 1;
        while let Some(chain) = before {
            if !self.budget.spend(1) {
                return false;
            }
            // Earlier signature variables may have acquired bindings since the last visit.
            if chain.method == method
                && let Ty::Function(one) = self.closed(&chain.signature, &Ty::Open)
                && let Ty::Function(other) = &signature
                && one.parameters == other.parameters
            {
                self.join(&one.result, &other.result);
                return false;
            }
            before = chain.before.clone();
        }
        if length > MAX_CHAIN {
            self.share(scheme);
            return false;
        }
        self.table.chain = Some(Rc::new(Chain {
            before: self.table.chain.take(),
            length,
            method,
            signature,
        }));
        true
    }

    // ---- polymorphism ----

    /// Instantiate a scheme with fresh variables and reference sites.
    pub(crate) fn instance(&mut self, scheme: &Scheme) -> Ty {
        let budget = self.budget;
        let mut instance = Instance {
            budget,
            table: &mut self.table,
            values: Values::default(),
            sites: FxHashMap::default(),
        };
        let ty = scheme.ty.map_all(budget, &mut instance);
        let mut uses = Vec::new();
        for required in scheme.required.iter() {
            if !budget.spend(PART) {
                break;
            }
            let Some(receiver) = instance.values.get(&required.variable).cloned() else {
                continue;
            };
            let what = Use::Method {
                name: required.method,
                ty: required.ty.map_all(budget, &mut instance),
                site: match required.id.map(|id| instance.id(id).unwrap_or(id)) {
                    Some(Id::Site(site)) => Some(site),
                    _ => None,
                },
            };
            uses.push((receiver, what));
        }
        for (receiver, what) in uses {
            self.settle(&receiver, what);
        }
        ty
    }

    /// Apply known bindings and map remaining open types through `leaf`.
    fn closed(&self, ty: &Ty, leaf: &dyn Fn(u32) -> Ty) -> Ty {
        ty.map(self.budget, &mut |ty| match self.known(ty) {
            Ty::Open(number) => Some(leaf(number)),
            Ty::Variable(_) => None,
            ty => Some(self.closed(&ty, leaf)),
        })
    }

    fn has_function(&self, ty: &Ty) -> bool {
        let budget = self.budget;
        let found = budget.deeper(|| match self.known(ty) {
            Ty::Function(_) => true,
            Ty::Named { arguments, .. } | Ty::Tuple(arguments) => {
                arguments.iter().any(|ty| self.has_function(ty))
            }
            Ty::Record(record) => record
                .fields
                .iter()
                .any(|field| self.has_function(&field.ty)),
            Ty::Tags(union) => {
                let mut values = union.tags.iter().flat_map(|tag| &tag.values);
                values.any(|ty| self.has_function(ty))
            }
            _ => false,
        });
        found.unwrap_or(false)
    }

    /// Close the inference level opened by [`Self::start`]. Return the value's scheme
    /// and whether generalization still depends on an outer inference variable.
    pub(crate) fn finish(&mut self, ty: &Ty, mark: Mark, is_general: bool) -> (Scheme, bool) {
        let is_function = is_general && self.has_function(ty);
        self.set_defaults(mark.waits, false, is_function);
        if !is_function {
            self.set_defaults(mark.waits, true, false);
        }
        self.table.level -= 1;
        let level = self.table.level;
        if !is_general {
            // Later uses can still constrain monomorphic values.
            self.fits(u32::MAX, level, ty);
        }
        self.lower_waits(mark.waits, level);
        let mut required = Vec::new();
        for number in mark.waits..self.table.waits.len() {
            let Some(wait) = &self.table.waits[number] else {
                continue;
            };
            let Ty::Open(open) = self.known(&wait.ty) else {
                continue;
            };
            if !self.budget.spend(1) || self.table.open[open as usize].level <= level {
                continue;
            }
            // Only instantiations of this function can further constrain these methods.
            let wait = self.table.waits[number].take();
            let Some(Wait {
                what: Use::Method { name, ty, site },
                ..
            }) = wait
            else {
                continue;
            };
            match is_general {
                true => required.push(Required {
                    variable: variable_of(open),
                    method: name,
                    id: site.map(Id::Site),
                    ty,
                }),
                false => self.unclear.extend(site),
            }
        }
        if !is_general {
            return (Scheme::of(ty.clone()), false);
        }
        let mut is_used = vec![false; required.len()];
        let found = self.general(&Scheme::of(ty.clone()), &required, &mut is_used);
        // Generalize mutually recursive values together.
        for (key, is_shared) in self.table.values.split_off(mark.values) {
            let Some(before) = self.read_scheme(key) else {
                continue;
            };
            let (scheme, is_open) = self.general(&before, &required, &mut is_used);
            if is_shared {
                self.share(&scheme);
            }
            self.set_scheme(key, scheme);
            if is_open {
                self.table.values.push((key, is_shared));
            }
        }
        // Callers cannot constrain methods absent from the signature.
        let unused = required.into_iter().zip(is_used);
        for (required, _) in unused.filter(|(_, is_used)| !is_used) {
            if let Some(Id::Site(site)) = required.id {
                self.unclear.push(site);
            }
        }
        found
    }

    /// Generalize locally introduced variables and retain their method requirements.
    fn general(
        &mut self,
        scheme: &Scheme,
        others: &[Required],
        is_used: &mut [bool],
    ) -> (Scheme, bool) {
        let level = self.table.level;
        let is_open = Cell::new(false);
        let leaf = |number: u32| match self.table.open[number as usize].level > level {
            true => Ty::Variable(variable_of(number)),
            false => {
                is_open.set(true);
                Ty::Open(number)
            }
        };
        let ty = self.closed(&scheme.ty, &leaf);
        let mut known = FxHashSet::default();
        self.note_variables(&ty, &mut known);
        let mut all = Vec::new();
        for (number, required) in scheme.required.iter().chain(others).enumerate() {
            if !self.budget.spend(1) {
                break;
            }
            if !known.contains(&required.variable) {
                continue;
            }
            if let Some(number) = number.checked_sub(scheme.required.len()) {
                is_used[number] = true;
            }
            // Method results can introduce further method requirements.
            let ty = self.closed(&required.ty, &leaf);
            self.note_variables(&ty, &mut known);
            all.push(Required { ty, ..*required });
        }
        let required = all.into();
        let scheme = Scheme { ty, required };
        self.each_site(&scheme, &|site| {
            if site.level > level {
                site.level = GENERAL;
            }
        });
        (scheme, is_open.get())
    }

    fn note_variables(&self, ty: &Ty, found: &mut FxHashSet<Name>) {
        ty.map(self.budget, &mut |ty| {
            if let Ty::Variable(name) = ty {
                found.insert(*name);
            }
            None
        });
    }

    /// An explicit annotation prevents callers from constraining the body further.
    pub(crate) fn finish_value(
        &mut self,
        ty: &Ty,
        mark: Mark,
        annotated: Option<Scheme>,
    ) -> (Scheme, bool) {
        match annotated {
            Some(scheme) => {
                self.finish(&Ty::Unknown, mark, false);
                (scheme, false)
            }
            None => self.finish(ty, mark, true),
        }
    }

    /// Constraints on outer variables also keep their dependent types in the outer scope.
    fn lower_waits(&mut self, mark: usize, level: u32) {
        loop {
            self.table.is_lowered = false;
            for number in mark..self.table.waits.len() {
                if !self.budget.spend(1) {
                    return;
                }
                let Some(wait) = &self.table.waits[number] else {
                    continue;
                };
                let Ty::Open(open) = self.known(&wait.ty) else {
                    continue;
                };
                let around = self.table.open[open as usize].level;
                if around <= level {
                    for ty in wait.what.types() {
                        self.fits(u32::MAX, around, &ty);
                    }
                }
            }
            if !self.table.is_lowered {
                return;
            }
        }
    }

    /// External callers may supply types unseen in this file.
    pub(crate) fn share(&mut self, scheme: &Scheme) {
        self.each_site(scheme, &|site| site.is_shared = true);
    }

    fn each_site(&mut self, scheme: &Scheme, change: &dyn Fn(&mut Site)) {
        for required in scheme.required.iter() {
            self.change_site(required.id, change);
        }
        let mut waiting = vec![scheme.ty.clone()];
        while let Some(ty) = waiting.pop() {
            if !self.budget.spend(1) {
                return;
            }
            match self.known(&ty) {
                Ty::Named { arguments, .. } | Ty::Tuple(arguments) => {
                    waiting.extend(arguments.iter().cloned());
                }
                Ty::Record(record) => {
                    for field in &record.fields {
                        self.change_site(field.id, change);
                        waiting.push(field.ty.clone());
                    }
                }
                Ty::Tags(union) => {
                    for tag in &union.tags {
                        self.change_site(tag.id, change);
                        waiting.extend(tag.values.iter().cloned());
                    }
                }
                Ty::Function(signature) => {
                    waiting.extend(signature.parameters.iter().cloned());
                    waiting.push(signature.result.clone());
                }
                _ => {}
            }
        }
    }

    fn change_site(&mut self, id: Option<Id>, change: &dyn Fn(&mut Site)) {
        if let Some(Id::Site(site)) = id {
            let site = self.first_site(site);
            change(&mut self.table.sites[site as usize]);
        }
    }

    /// Default numbers last because other literals can constrain them. In generic
    /// functions, callers can still constrain numbers and partially known records.
    fn set_defaults(&mut self, mark: usize, are_numbers: bool, is_function: bool) {
        let mut number = mark;
        while number < self.table.waits.len() {
            if !self.budget.spend(1) {
                return;
            }
            let wait = self.table.waits[number].as_ref();
            number += 1;
            let Some(Wait { ty, what, .. }) = wait else {
                continue;
            };
            let Ty::Open(open) = self.known(ty) else {
                continue;
            };
            if self.table.open[open as usize].level < self.table.level {
                continue;
            }
            let ty = match what {
                Use::String(_) if !is_function && !are_numbers => self.builtin("Str", Vec::new()),
                Use::Number if !is_function && are_numbers => self.builtin("Dec", Vec::new()),
                Use::Record { is_whole: true, .. } if !are_numbers => self.fields(open),
                Use::Record { .. } | Use::Field { .. } if !are_numbers && is_function => {
                    self.fields(open)
                }
                Use::Tag { .. } if !are_numbers => self.union(open),
                _ => continue,
            };
            if self.fits(open, self.table.level, &ty) {
                self.bind(open, ty);
                self.run();
            }
        }
    }

    /// Field access alone permits extra fields; a complete literal closes the record.
    fn fields(&self, open: u32) -> Ty {
        let mut found: FxHashMap<Name, Field> = FxHashMap::default();
        let mut is_made = false;
        let mut add = |name: Name, ty: &Ty, site: u32, is_optional: bool| {
            found.entry(name).or_insert_with(|| Field {
                name,
                id: Some(Id::Site(site)),
                is_optional,
                ty: ty.clone(),
            });
        };
        for number in &self.table.open[open as usize].waits {
            if !self.budget.spend(1) {
                break;
            }
            let wait = self.table.waits[*number as usize].as_ref();
            match wait.map(|wait| &wait.what) {
                Some(Use::Field {
                    name,
                    ty,
                    site,
                    is_optional: false,
                }) => add(*name, ty, *site, false),
                Some(Use::Record { fields, is_whole }) => {
                    is_made |= is_whole;
                    if !self.budget.spend(fields.len()) {
                        break;
                    }
                    fields
                        .iter()
                        .for_each(|(name, ty, site)| add(*name, ty, *site, false));
                }
                _ => {}
            }
        }
        let rest = match is_made {
            true => Rest::Nothing,
            false => Rest::Anything,
        };
        Ty::record(found.into_values().collect(), rest)
    }

    /// Collect tag constraints from both constructors and patterns.
    fn union(&self, open: u32) -> Ty {
        let mut tags: FxHashMap<Name, Tag> = FxHashMap::default();
        for number in &self.table.open[open as usize].waits {
            if !self.budget.spend(1) {
                break;
            }
            let wait = self.table.waits[*number as usize].as_ref();
            if let Some(Use::Tag { name, values, site }) = wait.map(|wait| &wait.what) {
                tags.entry(*name).or_insert_with(|| Tag {
                    name: *name,
                    id: Some(Id::Site(*site)),
                    values: values.clone(),
                });
            }
        }
        Ty::tags(tags.into_values().collect(), Rest::Anything)
    }
}

/// Stable variable name for a generalized inference variable.
fn variable_of(open: u32) -> Name {
    Name::of(&format!("#{open}"))
}

/// Requires sorted input and rejects duplicate names.
fn find<T>(all: &[T], name: Name, name_of: impl Fn(&T) -> Name) -> Option<&T> {
    let at = all.partition_point(|one| name_of(one) < name);
    let mut found = all.get(at..)?.iter().take_while(|one| name_of(one) == name);
    let first = found.next()?;
    found.next().is_none().then_some(first)
}
