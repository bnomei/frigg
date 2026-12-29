//! Finds out the types of a file while its code is read.
//!
//! An expression whose type nobody knows yet has an open one, and [`Reader::unify`] says that two
//! types are the same. What the code does with a value of an open type waits until the type is
//! known: `value.name()` then asks what `name` is for that type, and the same goes for fields and
//! for tags, whose names can belong to more than one type.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{Rest, TypeKind};
use crate::project::{Answer, Question};
use crate::read::{At, Mention, Reader, local_mention};
use crate::types::{Change, Definition, Field, Id, PART, Required, Scheme, Tag, Ty, Values};

use frigg_scip::{Budget, Key, Name};

/// How many methods can follow from each other. A method can use one of the same name again and again
/// with ever larger types.
const MAX_CHAIN: u32 = 64;

/// The level of a name that means something of its own for each use of its function.
const GENERAL: u32 = u32::MAX;

/// An open type.
#[derive(Debug)]
struct Open {
    /// How many functions without an annotation are around the place where it began. Such a
    /// function can be used with another type each time, unless the type comes from outside of it.
    level: u32,
    ty: Option<Ty>,
    /// What waits for the type.
    waits: Vec<u32>,
}

/// A name whose meaning depends on a type: a method, a field or a tag.
///
/// In a function without an annotation it can depend on what the function is used with. So the type
/// of the function contains the number of the name, and every use of the function has a site of its
/// own for it. The name is known if all uses say the same.
#[derive(Debug)]
pub(crate) struct Site {
    pub at: At,
    found: Option<Mention>,
    /// Whether other files can use the function with other types.
    is_shared: bool,
    /// As for an open type.
    level: u32,
    /// Another one that means the same.
    same: Option<u32>,
    /// The name in the function, if this is one for a use of it.
    of: Option<u32>,
}

/// What [`Reader::start`] found.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mark {
    waits: usize,
    values: usize,
}

/// What the code does with a value, or how it makes one.
#[derive(Debug, Clone)]
pub(crate) enum Use {
    /// `value.name()`, with the type that the function has here.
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
    /// `{ a: 1, b: 2 }`. It is not whole if it changes another record.
    Record {
        fields: Vec<(Name, Ty, u32)>,
        is_whole: bool,
    },
    /// A literal, which has the type with this name unless another one is expected.
    Literal(&'static str),
}

impl Use {
    /// The types that are known better once it is clear what is used.
    fn types(&self) -> Vec<Ty> {
        match self {
            Self::Method { ty, .. } | Self::Field { ty, .. } | Self::Part { ty, .. } => {
                vec![ty.clone()]
            }
            Self::Tag { values, .. } => values.clone(),
            Self::Record { fields, .. } => fields.iter().map(|(_, ty, _)| ty.clone()).collect(),
            Self::Literal(_) => Vec::new(),
        }
    }
}

/// A method whose type asks for other methods, and the one that led to it.
#[derive(Debug)]
struct Chain {
    before: Option<Rc<Chain>>,
    length: u32,
    method: (Id, Name),
    signature: Ty,
}

/// Something that waits until a type is known.
#[derive(Debug)]
struct Wait {
    ty: Ty,
    what: Use,
    chain: Option<Rc<Chain>>,
}

/// All open types of a file, and what waits for them.
#[derive(Debug, Default)]
pub(crate) struct Table {
    open: Vec<Open>,
    pub level: u32,
    waits: Vec<Option<Wait>>,
    ready: VecDeque<u32>,
    /// What led to the use that is looked at.
    chain: Option<Rc<Chain>>,
    /// Whether an open type belongs further outside than before.
    is_lowered: bool,
    sites: Vec<Site>,
    /// Values of the file whose types have something open that belongs to a value around them,
    /// because the values use each other.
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

    /// An open type that belongs to the whole file.
    pub(crate) fn fresh_outside(&mut self) -> Ty {
        let level = std::mem::replace(&mut self.level, 0);
        let ty = self.fresh();
        self.level = level;
        ty
    }

    /// What is there. What is added later has a higher number.
    pub(crate) fn mark(&self) -> Mark {
        Mark {
            waits: self.waits.len(),
            values: self.values.len(),
        }
    }

    fn site(&mut self, at: At, of: Option<u32>) -> u32 {
        self.sites.push(Site {
            at,
            found: None,
            is_shared: false,
            level: self.level,
            same: None,
            of,
        });
        self.sites.len() as u32 - 1
    }

    /// The first of all names that mean the same.
    fn first_site(&mut self, mut site: u32, budget: &Budget) -> u32 {
        while let Some(same) = self.sites[site as usize].same {
            if !budget.spend(1) {
                break;
            }
            // Later steps are shorter.
            let next = self.sites[same as usize].same;
            if next.is_some() {
                self.sites[site as usize].same = next;
            }
            site = same;
        }
        site
    }
}

/// Makes the type of a value for one use of it.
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

    /// What is known about a type, at its outside.
    pub(crate) fn known(&self, ty: &Ty) -> Ty {
        // Everything that goes through the parts of a type does this for each.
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

    /// Says that two types are the same.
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
            // The smaller list moves, so that a wait does not move often.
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

    /// Whether an open type can stand for this one, which must not contain it. What is open in the
    /// other type belongs from now on to the place where the first one began.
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

    /// Notes what a name means. It is open if it means different things.
    fn mean(&mut self, site: u32, mention: Mention) {
        let site = self.first_site(site);
        let found = &mut self.table.sites[site as usize].found;
        *found = match *found {
            Some(before) if before != mention => Some(Mention::Open),
            _ => Some(mention),
        };
    }

    /// The type says what the name means.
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

    /// Two types are the same, so their fields and tags are too.
    fn compare(&mut self, one: Option<Id>, other: Option<Id>) {
        match (one, other) {
            (Some(Id::Site(site)), id) | (id, Some(Id::Site(site))) => self.mean_id(site, id),
            _ => {}
        }
    }

    /// Says what all these names mean. `only` finds the one method that a name can mean if nothing is
    /// known about the type.
    pub(crate) fn say_sites(&mut self, only: impl Fn(At) -> Option<Mention>) {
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

    /// Hands what a name means for the uses of a function on to the name in the function. A use that
    /// says nothing is like one that nobody knows.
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

    // ---- what code does with values ----

    /// Notes what the code does with a value of this type, and what follows from that.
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
            Use::Literal(_) => {}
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

    /// The type of a field, which gets its link.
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

    /// What is in a type, if this file can see that.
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

    /// Finds the method with this name, and compares its type with how it is used.
    fn method(&mut self, receiver: &Ty, name: Name, used: &Ty, site: Option<u32>) {
        match receiver {
            Ty::Outside => {
                if let Some(site) = site {
                    self.mean(site, Mention::Outside);
                }
            }
            Ty::Unknown => self.unclear.extend(site),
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
                let (mention, scheme) = match id {
                    Id::Key(key) => {
                        let answer = self.view.ask(Question::Member { of: *key, name });
                        self.answered(answer)
                    }
                    Id::Local(number) => {
                        let local = self.local_types.get(number);
                        let member = local.and_then(|local| local.members.get(&name)).cloned();
                        let (id, scheme) = member.unzip();
                        (id.map(local_mention), scheme)
                    }
                    Id::Outside | Id::Site(_) => return,
                };
                if let (Some(site), Some(mention)) = (site, mention) {
                    self.mean(site, mention);
                }
                let Some(scheme) = scheme else {
                    return;
                };
                let chain = self.table.chain.clone();
                if scheme.required.is_empty() || self.follow((*id, name), used, &scheme) {
                    let ty = self.instance(&scheme);
                    self.join(&ty, used);
                }
                self.table.chain = chain;
            }
            _ => {}
        }
    }

    /// Notes that a method leads to those that its type asks for. False says that there is nothing
    /// new to find out: it led to itself with the same types, or did so too often.
    fn follow(&mut self, method: (Id, Name), used: &Ty, scheme: &Scheme) -> bool {
        let signature = self.closed(used, &Ty::Open);
        let mut before = self.table.chain.clone();
        let length = before.as_ref().map_or(0, |chain| chain.length) + 1;
        while let Some(chain) = before {
            if !self.budget.spend(1) {
                return false;
            }
            // What was open then can be known or another one by now.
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

    // ---- functions that can be used with several types ----

    /// The type of a value for one use of it.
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

    /// The type with everything that is known now in the place of open types. `leaf` says what an
    /// open type becomes.
    fn closed(&self, ty: &Ty, leaf: &dyn Fn(u32) -> Ty) -> Ty {
        ty.map(self.budget, &mut |ty| match self.known(ty) {
            Ty::Open(number) => Some(leaf(number)),
            Ty::Variable(_) => None,
            ty => Some(self.closed(&ty, leaf)),
        })
    }

    /// Whether a type has a function in it.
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

    /// Ends what [`Self::start`] began, and returns the type of the value for others. If it
    /// `is_general`, every use of it can have another type. Also returns whether it has something
    /// open that belongs to a value around it.
    pub(crate) fn finish(&mut self, ty: &Ty, mark: Mark, is_general: bool) -> (Scheme, bool) {
        let is_function = is_general && self.has_function(ty);
        self.set_defaults(mark.waits, false, is_function);
        if !is_function {
            self.set_defaults(mark.waits, true, false);
        }
        self.table.level -= 1;
        let level = self.table.level;
        if !is_general {
            // What is open in it can still be found out by those that use it.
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
            // Nothing that comes later can say more, except for what the function is used with.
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
        // Now this is also known for the values that use this one and are used by it.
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
        // No use of a function says more about what is only inside of it.
        let unused = required.into_iter().zip(is_used);
        for (required, _) in unused.filter(|(_, is_used)| !is_used) {
            if let Some(Id::Site(site)) = required.id {
                self.unclear.push(site);
            }
        }
        found
    }

    /// The type of a value for others. What began in it becomes a variable. Of the methods it has
    /// those that say something about these. Also returns whether something is still open.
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
            // What a method returns can have methods too.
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

    /// [`Self::finish`] for something that can have an annotation. Then its uses say nothing about
    /// what is still open in it.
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

    /// What is done with a type from further outside can be known later, and then so are the types
    /// that depend on it. So they do not belong to the function that ends here either.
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

    /// Other files can use the function with this type, and nobody knows how.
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

    /// Gives literals the types that they have if nothing else is expected. Numbers come last,
    /// because the others can lead to more about them. In a function they can have any type that a
    /// use of the function expects, and so can a value of which only some fields are used.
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
                Use::Literal(name) if !is_function && (*name == "Dec") == are_numbers => {
                    let name = *name;
                    self.builtin(name, Vec::new())
                }
                // A record that is made has no more fields than these.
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

    /// All fields of an open type that the code uses. There are more, unless it makes the record.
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

    /// All tags that a value of an open type is compared with or made from.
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

/// What an open type of a function is called in its type for others.
fn variable_of(open: u32) -> Name {
    Name::of(&format!("#{open}"))
}

/// Finds the only thing with a name in a list that is sorted by name.
fn find<T>(all: &[T], name: Name, name_of: impl Fn(&T) -> Name) -> Option<&T> {
    let at = all.partition_point(|one| name_of(one) < name);
    let mut found = all.get(at..)?.iter().take_while(|one| name_of(one) == name);
    let first = found.next()?;
    found.next().is_none().then_some(first)
}
