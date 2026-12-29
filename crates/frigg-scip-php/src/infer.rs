//! Types of members and results: what a signature means for one object and one call.

use std::cell::{Cell, OnceCell, RefCell};

use frigg_scip::Name;
use rustc_hash::FxHashMap;

use crate::facts::{ClassKind, Member, Parameter, Signature, Space};
use crate::inherit::{Bindings, Found, Meaning, Way};
use crate::project::Origin;
use crate::types::{Conditional, Scope, Subject, Ty, class_name};
use crate::view::{Choice, Lookup, ProjectView};

/// More members than this for one name say nothing.
const MAX_TARGETS: usize = 8;

/// How deep the comparison of two types goes.
const MAX_DEPTH: usize = 6;

/// What the type parameters of a call stand for.
pub(crate) type Solution = Vec<((Scope, Name), Ty)>;

/// A name behind `->` or `::`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Wanted<'n> {
    pub space: Space,
    pub name: Name,
    pub text: &'n str,
    /// The class of the code around.
    pub from: Option<Name>,
}

impl<'n> Wanted<'n> {
    pub(crate) fn new(space: Space, text: &'n str, from: Option<Name>) -> Self {
        Self {
            space,
            name: space.name(text),
            text,
            from,
        }
    }
}

/// What a name can lead to beside the members that were found.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Others {
    #[default]
    None,
    /// Members of a class of Laravel that is only written down in part. If the name leads to
    /// something else as well, it hardly means one of these.
    Laravel,
    /// Properties of a model of which only Laravel's own class is known. The real class is one of
    /// the project, unless the name leads to something else as well.
    Model,
    /// Members of classes that the project does not have.
    Outside,
    /// Members of a class of which some parents are not known, or that makes up its members itself.
    Partly,
    Unknown,
}

/// The members that a name can lead to.
#[derive(Debug, Default)]
pub(crate) struct Targets<'v> {
    /// Each with the type of the object that it was found through.
    pub found: Vec<(Found<'v>, Ty)>,
    /// Types of values that nothing in the code declares.
    pub known: Vec<Ty>,
    pub others: Others,
    /// Whether the code names the class, so that it cannot be one below it.
    pub is_exact: bool,
    /// Whether the search ended early, so that nothing is certain.
    is_cut: bool,
}

impl Targets<'_> {
    pub(crate) fn open() -> Self {
        Self {
            others: Others::Unknown,
            ..Self::default()
        }
    }

    /// Whether the name leads to nothing that is known.
    pub(crate) fn is_empty(&self) -> bool {
        self.found.is_empty() && self.known.is_empty()
    }

    /// Whether these are all that the name can lead to.
    pub(crate) fn is_complete(&self) -> bool {
        match self.others {
            Others::None => true,
            Others::Laravel | Others::Model => !self.is_empty(),
            Others::Outside | Others::Partly | Others::Unknown => false,
        }
    }

    pub(crate) fn add(&mut self, others: Others) {
        self.others = self.others.max(others);
    }
}

/// What a call gives to a parameter.
pub(crate) enum Passed {
    Value(Ty),
    /// The call leaves it out, and it is `null` then.
    Null,
    /// The call leaves it out, and it is something else then.
    Default(Ty),
    Unknown,
}

/// Bounds of the type parameters around some code.
pub(crate) type Bounds = Vec<((Scope, Name), Option<Ty>)>;

/// Answers questions about types for the code of one file.
pub(crate) struct Infer<'v, 'c> {
    pub view: ProjectView<'v, 'c>,
    parents: RefCell<FxHashMap<(Name, Name), Option<bool>>>,
    pub has_laravel: OnceCell<bool>,
    /// How many methods are being asked for what the code of others returns.
    pub chained: Cell<usize>,
}

/// Whether a type has an alternative with members.
pub(crate) fn has_object(ty: &Ty) -> bool {
    ty.alternatives()
        .iter()
        .any(|part| !part.is_plain() && !matches!(part, Ty::Array(_) | Ty::Shape(_) | Ty::Unknown))
}

impl<'v, 'c> Infer<'v, 'c> {
    pub(crate) fn new(view: ProjectView<'v, 'c>) -> Self {
        Self {
            view,
            parents: RefCell::default(),
            has_laravel: OnceCell::new(),
            chained: Cell::new(0),
        }
    }

    pub(crate) fn is_a(&self, name: Name, other: Name) -> Option<bool> {
        if name == other {
            return Some(true);
        }
        if let Some(known) = self.parents.borrow().get(&(name, other)) {
            return *known;
        }
        let answer = self.view.is_a(name, other);
        self.parents.borrow_mut().insert((name, other), answer);
        answer
    }

    /// Finds what `->name` or `::name` means for a value of a type.
    pub(crate) fn members(&self, ty: &Ty, wanted: Wanted<'_>, bounds: &Bounds) -> Targets<'v> {
        let mut targets = Targets::default();
        self.add_members(ty, wanted, bounds, &mut targets, 0);
        if targets.found.len() > MAX_TARGETS || targets.is_cut || self.view.budget.is_spent() {
            targets.found.clear();
            targets.known.clear();
            targets.others = Others::Unknown;
        }
        targets
    }

    fn add_members(
        &self,
        ty: &Ty,
        wanted: Wanted<'_>,
        bounds: &Bounds,
        targets: &mut Targets<'v>,
        depth: usize,
    ) {
        // Type parameters can stand for each other, and there are more ways the deeper it goes.
        if depth > MAX_DEPTH || !self.view.budget.spend(1) {
            targets.is_cut = true;
            return;
        }
        let inner = |ty: &Ty, targets: &mut Targets<'v>| {
            self.add_members(ty, wanted, bounds, targets, depth + 1);
        };
        match ty {
            Ty::Class((class, arguments)) => {
                let instance = match self.view.instance(*class, arguments) {
                    Choice::One(instance) => instance,
                    Choice::Nothing if *ty != Ty::unclear() => return targets.add(Others::Outside),
                    Choice::Unclear | Choice::Nothing => return targets.add(Others::Unknown),
                };
                let Wanted {
                    space, name, from, ..
                } = wanted;
                // What is in such an object comes from the outside, for example a row of a table.
                if space == Space::Property && *class == class_name("stdClass") {
                    return targets.add(Others::Outside);
                }
                match self.view.member(&instance, space, name, from) {
                    Lookup::Found(mut found) => {
                        let mut known = targets.found.iter();
                        let is_known = known.any(|(known, _)| known.member.key == found.member.key);
                        if !is_known || !found.member.facts.is_doc {
                            let object = found.inner.take().unwrap_or_else(|| ty.clone());
                            targets.found.push((found, object));
                        }
                    }
                    Lookup::Missing => {}
                    Lookup::Open => {
                        let add = |ty: &Ty, wanted: Wanted<'_>, targets: &mut Targets<'v>| {
                            self.add_members(ty, wanted, bounds, targets, depth + 1);
                        };
                        if !self.add_magic(ty, &instance, wanted, targets, &add) {
                            targets.add(match instance.class.origin {
                                Origin::Laravel if self.has_laravel() => Others::Laravel,
                                _ if self.view.has_method_for(&instance, wanted) => Others::Unknown,
                                _ => Others::Partly,
                            });
                        }
                    }
                }
            }
            Ty::Callable(..) => inner(&Ty::of_php("closure"), targets),
            Ty::Union(parts) => {
                let mut own = Vec::with_capacity(parts.len());
                for part in parts {
                    let start = targets.found.len();
                    let others = std::mem::take(&mut targets.others);
                    inner(part, targets);
                    let others = std::mem::replace(&mut targets.others, others);
                    own.push((start..targets.found.len(), others));
                }
                // `$value instanceof Child` says nothing any more where the check is over.
                for (at, (members, others)) in own.iter().enumerate().rev() {
                    let is_covered = |other: usize| {
                        let (part, other_part) = (&parts[at], &parts[other]);
                        let (members, others) = &own[other];
                        (!members.is_empty() || *others == Others::Outside)
                            && self.has_all_of(other_part, part)
                            && (other < at || !self.has_all_of(part, other_part))
                    };
                    match (0..own.len()).any(|other| other != at && is_covered(other)) {
                        true => drop(targets.found.drain(members.clone())),
                        false => targets.add(*others),
                    }
                }
                self.keep(&mut targets.found, |one, other| self.is_a(one, other));
            }
            Ty::Intersection(parts) => {
                // One part is enough to have the member.
                let mut own = Targets::default();
                parts.iter().for_each(|part| inner(part, &mut own));
                self.keep(&mut own.found, |one, other| self.is_a(other, one));
                if own.is_empty() {
                    targets.add(own.others);
                }
                targets.is_cut |= own.is_cut;
                targets.found.append(&mut own.found);
                targets.known.append(&mut own.known);
            }
            Ty::Parameter((scope, name)) => {
                let mut bounds = bounds.iter().rev();
                match bounds.find(|((of, known), _)| of == scope && known == name) {
                    Some((_, Some(bound))) => inner(bound, targets),
                    _ => targets.add(Others::Unknown),
                }
            }
            Ty::Conditional(conditional) => {
                inner(&conditional.yes, targets);
                inner(&conditional.no, targets);
            }
            Ty::Related((kind, of)) => inner(&self.view.related(*kind, of), targets),
            Ty::Unknown | Ty::Static(_) | Ty::Own | Ty::Parent => targets.add(Others::Unknown),
            Ty::Never
            | Ty::Scalar
            | Ty::AnyText
            | Ty::Text(_)
            | Ty::Array(_)
            | Ty::Shape(_)
            | Ty::ClassName(_) => {}
        }
    }

    /// Whether every object of another type has this type too.
    fn has_all_of(&self, ty: &Ty, other: &Ty) -> bool {
        self.view.budget.spend(1)
            && match (ty, other) {
                (Ty::Intersection(parts), other) => {
                    parts.iter().all(|part| self.has_all_of(part, other))
                }
                (ty, Ty::Intersection(parts)) => parts.iter().any(|part| self.has_all_of(ty, part)),
                (Ty::Class((name, _)), Ty::Class((other, _))) => {
                    self.is_a(*other, *name) == Some(true)
                }
                (ty, other) => ty == other,
            }
    }

    /// Removes members of a class if those of another class say the same about the object.
    fn keep(
        &self,
        found: &mut Vec<(Found<'v>, Ty)>,
        is_covered: impl Fn(Name, Name) -> Option<bool>,
    ) {
        if found.len() < 2 || found.len() > MAX_TARGETS {
            return;
        }
        let class = |ty: &Ty| match ty {
            Ty::Class((name, _)) => Some(*name),
            _ => None,
        };
        let classes = found.iter().map(|(_, ty)| class(ty)).collect::<Vec<_>>();
        found.retain(|(_, ty)| {
            let own = class(ty);
            let mut others = classes.iter().filter(|other| **other != own);
            !others.any(|other| match (own, other) {
                (Some(own), Some(other)) => is_covered(own, *other) == Some(true),
                _ => false,
            })
        });
    }

    /// The classes of a comment that `native` allows for certain, unless that is none of them.
    fn certain(&self, doc: &Ty, native: &Ty) -> Ty {
        let is_certain = |ty: &Ty| {
            match ty {
            Ty::Class((name, _)) => native.alternatives().iter().any(|native| {
                matches!(native, Ty::Class((native, _)) if self.is_a(*name, *native) == Some(true))
            }),
            _ => false,
        }
        };
        let parts = doc.alternatives().iter();
        let certain = parts.filter(|part| !matches!(part, Ty::Class(_)) || is_certain(part));
        match doc {
            Ty::Union(parts) if parts.iter().any(is_certain) => Ty::union(certain.cloned()),
            _ => doc.clone(),
        }
    }

    /// Whether a comment can be right about something that the code declares as `native`.
    fn fits(&self, doc: &Ty, native: &Ty) -> bool {
        let fits_class = |name: Name, native: Name| {
            // A comment with a parent of the class says less than the code.
            let is_less = || name != native && self.is_a(native, name) == Some(true);
            self.is_a(name, native) == Some(true) || self.is_a(name, native).is_none() && !is_less()
        };
        let fits_one = |name: Name| {
            native.alternatives().iter().any(|native| match native {
                Ty::Class((native, _)) => fits_class(name, *native),
                Ty::Intersection(parts) => parts.iter().all(|part| match part {
                    Ty::Class((native, _)) => fits_class(name, *native),
                    _ => true,
                }),
                Ty::ClassName(_) => false,
                native => !native.is_plain(),
            })
        };
        doc.alternatives().iter().all(|doc| match doc {
            Ty::Class((name, _)) => fits_one(*name),
            Ty::Intersection(parts) => parts.iter().any(|part| match part {
                Ty::Class((name, _)) => fits_one(*name),
                _ => true,
            }),
            _ => true,
        })
    }

    /// Chooses between what the code and the comment declare.
    pub(crate) fn declared(&self, native: Option<&Ty>, doc: Option<&Ty>) -> Option<Ty> {
        match (native, doc) {
            (native, None) => native.cloned(),
            (None, doc) => doc.cloned(),
            (native, Some(Ty::Unknown)) => native.cloned(),
            (Some(native), Some(doc)) if self.fits(doc, native) => Some(self.certain(doc, native)),
            (native, _) => native.cloned(),
        }
    }

    /// Whether what a property is declared as says more than the value that it gets.
    pub(crate) fn says_more(&self, declared: &Ty, value: &Ty) -> bool {
        match (declared, value) {
            (Ty::Unknown, _) => false,
            (Ty::Class((declared, _)), Ty::Class((value, _))) => {
                declared != value && self.is_a(*declared, *value) == Some(true)
            }
            // An array without parts, for example.
            _ => !has_object(value),
        }
    }

    /// Searches the comments of parents for a member that has none.
    fn inherited<T: PartialEq>(
        &self,
        found: &Found<'v>,
        of: impl Fn(&'v Member, &Meaning) -> Option<T>,
    ) -> Option<T> {
        let member = &found.member.facts;
        if let Some(own) = of(member, &found.of) {
            return Some(own);
        }
        if found.member.name == class_name("__construct") || member.is_private() {
            return None;
        }
        // Parents come before interfaces, and none of several interfaces comes first.
        let mut inherited = None::<(T, Name)>;
        let mut is_unclear = false;
        for other in self.view.replaced(found) {
            if let Some(new) = of(&other.member.facts, &other.of) {
                match &inherited {
                    Some((known, _)) if *known == new => {}
                    // An interface that extends another one is more exact.
                    Some((_, from)) if self.is_a(*from, other.class_name) == Some(true) => {}
                    Some((_, from)) if self.is_a(other.class_name, *from) != Some(true) => {
                        is_unclear = true;
                    }
                    _ => inherited = Some((new, other.class_name)),
                }
            }
            if is_unclear || inherited.is_some() && other.kind != ClassKind::Interface {
                break;
            }
        }
        inherited.map(|(known, _)| known).filter(|_| !is_unclear)
    }

    /// The type of a property or constant, or what a method returns. Type parameters of the
    /// method stay as they are, and so does `static`.
    pub(crate) fn member_type(&self, found: &Found<'v>) -> Option<Ty> {
        self.declared_type(found).or_else(|| {
            let inferred = found.member.facts.signature.inferred.as_ref();
            let inferred = inferred.filter(|_| !found.is_unsure)?;
            Some(self.view.fill(inferred, &found.of))
        })
    }

    /// The type of a member of an object. If nothing declares it, its value tells, but an object
    /// of a class below can have another value.
    pub(crate) fn type_through(
        &self,
        found: &Found<'v>,
        object: &Ty,
        is_exact: bool,
    ) -> Option<Ty> {
        // The call or the property gives the object itself.
        if matches!(found.way, Way::Scope | Way::Passed) {
            return Some(Ty::Static(Vec::new()));
        }
        let of = match object {
            Ty::Class((name, _)) => *name,
            _ => found.class_name,
        };
        let comment = self.view.comment_about(found, object);
        let declared = comment.and_then(|comment| self.declared_type(&comment));
        let declared = declared.or_else(|| self.declared_type(found));
        let declared = declared.map(|ty| self.described(found, object, ty));
        let is_replaced = || !is_exact && self.view.is_replaced_below(of, found.member);
        let chained = self.chained(found, object, declared.as_ref());
        let ty = match chained.filter(|_| !is_replaced()) {
            Some(ty) => ty,
            None => declared.or_else(|| {
                found.member.facts.signature.inferred.as_ref()?;
                self.member_type(found).filter(|_| !is_replaced())
            })?,
        };
        match found.way {
            Way::Attribute | Way::Relation => self.part_of(&ty, object, found.way),
            _ => Some(ty),
        }
    }

    fn declared_type(&self, found: &Found<'v>) -> Option<Ty> {
        if found.is_unsure {
            return None;
        }
        let Signature { native, doc, .. } = &found.member.facts.signature;
        let is_settled = native.as_ref().is_some_and(Ty::is_plain);
        let doc = match doc {
            Some(doc) => Some(self.view.fill(doc, &found.of)),
            None if is_settled || found.member.facts.space == Space::Constant => None,
            None => self.inherited(found, |member, of| {
                let doc = member.signature.doc.as_ref()?;
                Some(self.view.fill(doc, of))
            }),
        };
        let native = native
            .as_ref()
            .map(|native| self.view.fill(native, &found.of));
        self.declared(native.as_ref(), doc.as_ref())
    }

    /// The types of the parameters of a method, seen from the class that it was found through.
    pub(crate) fn method_parameters(&self, found: &Found<'v>) -> Vec<Ty> {
        let parameters = &found.member.facts.signature.parameters;
        let work = parameters.iter().map(Parameter::work).sum();
        if found.is_unsure || !self.view.budget.spend(work) {
            return Vec::new();
        }
        let types = parameters.iter().enumerate().map(|(number, parameter)| {
            let native = parameter.native.as_ref();
            let doc = match (&parameter.doc, native) {
                (Some(doc), _) => Some(self.view.fill(doc, &found.of)),
                // Only some types gain from what a comment further up says.
                (None, Some(native)) if native.is_plain() => None,
                (None, _) => self.inherited(found, |member, of| {
                    let parameter = member.signature.parameters.get(number)?;
                    Some(self.view.fill(parameter.doc.as_ref()?, of))
                }),
            };
            let native = native.map(|native| self.view.fill(native, &found.of));
            self.declared(native.as_ref(), doc.as_ref())
                .unwrap_or(Ty::Unknown)
        });
        types.collect()
    }

    pub(crate) fn parameters(&self, parameters: &[Parameter]) -> Vec<Ty> {
        let work = parameters.iter().map(Parameter::work).sum();
        if !self.view.budget.spend(work) {
            return Vec::new();
        }
        let types = parameters.iter().map(|parameter| {
            let declared = self.declared(parameter.native.as_ref(), parameter.doc.as_ref());
            declared.unwrap_or(Ty::Unknown)
        });
        types.collect()
    }

    /// Learns from an argument what the type parameters in the type of a parameter stand for.
    pub(crate) fn solve(
        &self,
        parameter: &Ty,
        argument: &Ty,
        solution: &mut Solution,
        depth: usize,
    ) {
        if depth > MAX_DEPTH || !self.view.budget.spend(argument.work()) {
            return Self::give_up(parameter, solution);
        }
        match (parameter, argument) {
            (Ty::Parameter((scope, name)), argument) => {
                let key = (*scope, *name);
                match solution.iter_mut().find(|(known, _)| *known == key) {
                    Some((_, known)) => {
                        let old = std::mem::replace(known, Ty::Never);
                        *known = old.or(argument.clone());
                    }
                    None => solution.push((key, argument.clone())),
                }
            }
            (Ty::Union(parts), argument) => {
                // What is written out takes its part of the argument first.
                let is_open = |part: &&Ty| matches!(part, Ty::Parameter(..));
                let mut left = Vec::new();
                for argument in argument.alternatives() {
                    let mut is_taken = false;
                    for part in parts.iter().filter(|part| !is_open(part)) {
                        if self.has_same_shape(part, argument) {
                            self.solve(part, argument, solution, depth + 1);
                            is_taken = true;
                        }
                    }
                    if !is_taken {
                        left.push(argument.clone());
                    }
                }
                if left.is_empty() {
                    return;
                }
                if !parts.iter().any(|part| is_open(&part)) {
                    return Self::give_up(parameter, solution);
                }
                let left = Ty::union(left);
                for part in parts.iter().filter(is_open) {
                    self.solve(part, &left, solution, depth + 1);
                }
            }
            (Ty::ClassName(part), argument) => {
                for argument in argument.alternatives() {
                    match argument {
                        Ty::ClassName(class) => self.solve(part, class, solution, depth + 1),
                        Ty::Text(text) => {
                            self.solve(part, &Ty::class(text.class), solution, depth + 1);
                        }
                        _ => self.solve(part, &Ty::Unknown, solution, depth + 1),
                    }
                }
            }
            (Ty::Array(_) | Ty::Shape(_), argument) => {
                let (key, value) = parameter.clone().items();
                for argument in argument.alternatives() {
                    let (other_key, other_value) = self.iterated(argument);
                    self.solve(&key, &other_key, solution, depth + 1);
                    self.solve(&value, &other_value, solution, depth + 1);
                }
            }
            (Ty::Callable((_, result)), argument) => {
                for argument in argument.alternatives() {
                    if let Ty::Callable((_, other)) = argument {
                        self.solve(result, other, solution, depth + 1);
                    } else {
                        self.solve(result, &Ty::Unknown, solution, depth + 1);
                    }
                }
            }
            (Ty::Class((name, parts)), argument) if !parts.is_empty() => {
                for argument in argument.alternatives() {
                    let bindings = self.bindings_as(argument, *name);
                    for (number, part) in parts.iter().enumerate() {
                        let other = bindings.as_ref().and_then(|all| all.get(number));
                        let other = other.map_or(Ty::Unknown, |(_, ty)| ty.clone());
                        self.solve(part, &other, solution, depth + 1);
                    }
                }
            }
            (Ty::Intersection(parts), argument) => {
                for part in parts {
                    self.solve(part, argument, solution, depth + 1);
                }
            }
            _ => {}
        }
    }

    /// The argument says something about the type parameters in `parameter`, but not what.
    fn give_up(parameter: &Ty, solution: &mut Solution) {
        // The result is thrown away.
        let _ = parameter.map(&mut |part| {
            if let Ty::Parameter(key) = part {
                match solution.iter_mut().find(|(known, _)| known == key) {
                    Some((_, known)) => *known = Ty::Unknown,
                    None => solution.push((*key, Ty::Unknown)),
                }
            }
            None
        });
    }

    /// The type parameters of `parent` in a value of a type.
    pub(crate) fn bindings_as(&self, ty: &Ty, parent: Name) -> Option<Bindings> {
        let Ty::Class((name, arguments)) = ty else {
            return None;
        };
        let Choice::One(instance) = self.view.instance(*name, arguments) else {
            return None;
        };
        self.view.as_parent(&instance, parent)
    }

    /// Whether an argument can be meant for this alternative of a parameter.
    fn has_same_shape(&self, parameter: &Ty, argument: &Ty) -> bool {
        match (parameter, argument) {
            (Ty::ClassName(_), Ty::ClassName(_)) => true,
            (Ty::ClassName(_), Ty::Text(text)) => text.is_qualified,
            (parameter, argument) if parameter.is_plain() && argument.is_plain() => true,
            (Ty::Array(_) | Ty::Shape(_), Ty::Array(_) | Ty::Shape(_)) => true,
            (Ty::Callable(..), Ty::Callable(..)) => true,
            (Ty::Class((name, _)), Ty::Class((argument, _))) => {
                self.is_a(*argument, *name) == Some(true)
            }
            _ => false,
        }
    }

    /// Fills in what a call settles. What stays open is unknown.
    pub(crate) fn settle(
        &self,
        ty: &Ty,
        receiver: &Ty,
        solution: &Solution,
        bounds: &Bounds,
        argument: &dyn Fn(Name) -> Passed,
    ) -> Ty {
        if !self.view.budget.spend(ty.work()) {
            return Ty::Unknown;
        }
        let settled = ty.map(&mut |part| match part {
            Ty::Static(parts) => {
                let parts = parts.iter();
                let parts =
                    parts.map(|part| self.settle(part, receiver, solution, bounds, argument));
                Some(self.as_static(receiver, parts.collect()))
            }
            Ty::Parameter((scope, name)) => {
                let key = (*scope, *name);
                let known = solution.iter().find(|(known, _)| *known == key);
                let known = known.map(|(_, ty)| ty.clone());
                let bound = || {
                    let bound = bounds.iter().find(|(known, _)| *known == key);
                    let bound = bound.and_then(|(_, bound)| bound.clone());
                    bound.filter(|bound| {
                        !bound.has(&mut |ty| matches!(ty, Ty::Parameter(..) | Ty::Static(_)))
                    })
                };
                Some(known.or_else(bound).unwrap_or(Ty::Unknown))
            }
            Ty::Related((kind, of)) => {
                let of = self.settle(of, receiver, solution, bounds, argument);
                Some(self.view.related(*kind, &of))
            }
            Ty::Conditional(conditional) => {
                let Conditional {
                    subject,
                    test,
                    is_null,
                    is_negated,
                    yes,
                    no,
                } = &**conditional;
                let mut solution = solution.clone();
                let holds = match subject {
                    Subject::Argument(name) => match argument(*name) {
                        Passed::Value(ty) => self.holds(&ty, test, &mut solution),
                        Passed::Null if *is_null => Some(true),
                        Passed::Null
                            if matches!(test, Ty::Class(_) | Ty::ClassName(_) | Ty::Related(_)) =>
                        {
                            Some(false)
                        }
                        Passed::Default(ty) if *is_null && !ty.is_unknown() => Some(false),
                        Passed::Default(ty) => self.holds(&ty, test, &mut solution),
                        Passed::Null | Passed::Unknown => None,
                    },
                    Subject::Type(ty) => {
                        let ty = self.settle(ty, receiver, &solution, bounds, argument);
                        self.holds(&ty, test, &mut solution)
                    }
                };
                let settle = |ty: &Ty| self.settle(ty, receiver, &solution, bounds, argument);
                Some(match holds.map(|holds| holds != *is_negated) {
                    Some(true) => settle(yes),
                    Some(false) => settle(no),
                    None => settle(yes).or(settle(no)),
                })
            }
            _ => None,
        });
        settled.limited()
    }

    /// What `static` means for an object, where `parts` are for its type parameters.
    pub(crate) fn as_static(&self, object: &Ty, parts: Vec<Ty>) -> Ty {
        if parts.is_empty() {
            return object.clone();
        }
        match object {
            // A class that extends the one with the type parameters can have others.
            Ty::Class((name, _)) => match self.view.class(*name) {
                Choice::One(class) if class.header.templates.len() == parts.len() => {
                    Ty::Class((*name, parts))
                }
                _ => Ty::Unknown,
            },
            _ => Ty::Unknown,
        }
    }

    /// Whether a type passes the test of a condition, if that is certain.
    fn holds(&self, ty: &Ty, test: &Ty, solution: &mut Solution) -> Option<bool> {
        match (ty, test) {
            (Ty::Scalar | Ty::AnyText | Ty::Text(_), Ty::Related(_)) => Some(true),
            (Ty::Array(_) | Ty::Shape(_) | Ty::Callable(_), Ty::Related(_)) => Some(false),
            (_, Ty::Union(tests)) => {
                let tests = tests.iter().map(|test| self.holds(ty, test, solution));
                let tests = tests.collect::<Vec<_>>();
                match tests.contains(&Some(true)) {
                    true => Some(true),
                    false => tests
                        .iter()
                        .all(|holds| *holds == Some(false))
                        .then_some(false),
                }
            }
            (Ty::Unknown | Ty::Parameter(..) | Ty::Union(_) | Ty::Intersection(_), _) => None,
            (Ty::ClassName(class), Ty::ClassName(wanted)) if matches!(**wanted, Ty::Class(_)) => {
                match (&**class, &**wanted) {
                    (Ty::Class((name, _)), Ty::Class((other, _))) => self.is_a(*name, *other),
                    _ => None,
                }
            }
            (Ty::ClassName(_), Ty::ClassName(_)) => {
                self.solve(test, ty, solution, 0);
                Some(true)
            }
            (Ty::Text(text), Ty::ClassName(wanted)) if matches!(**wanted, Ty::Class(_)) => {
                match (self.view.class(text.class), &**wanted) {
                    (Choice::One(_), Ty::Class((other, _))) => self.is_a(text.class, *other),
                    (Choice::Nothing, _) if !text.is_qualified => Some(false),
                    _ => None,
                }
            }
            (Ty::Text(text), Ty::ClassName(_)) => {
                let is_class =
                    text.is_qualified || matches!(self.view.class(text.class), Choice::One(_));
                if is_class {
                    self.solve(test, ty, solution, 0);
                }
                Some(is_class)
            }
            (Ty::Class((name, _)), Ty::Class((other, _))) => self.is_a(*name, *other),
            (Ty::ClassName(_), Ty::Scalar) => Some(false),
            (Ty::Class(..) | Ty::Array(_) | Ty::Shape(_), Ty::Scalar | Ty::AnyText) => Some(false),
            (Ty::Class(..), Ty::ClassName(_)) => Some(false),
            (Ty::Array(_) | Ty::Shape(_), Ty::Array(_)) => Some(true),
            (Ty::Class(..), Ty::Array(_)) => Some(false),
            (Ty::Scalar | Ty::AnyText | Ty::Text(_), Ty::Array(_) | Ty::Class(_)) => Some(false),
            _ => None,
        }
    }

    /// The keys and values that `foreach` gets from a value.
    pub(crate) fn iterated(&self, ty: &Ty) -> (Ty, Ty) {
        let unknown = (Ty::Unknown, Ty::Unknown);
        match ty {
            Ty::Array(_) | Ty::Shape(_) => ty.clone().items(),
            Ty::Class((name, arguments)) => {
                self.iterated_class(*name, arguments).unwrap_or(unknown)
            }
            Ty::Union(parts) => {
                let arrays = parts.iter().filter(|part| matches!(part, Ty::Array(_)));
                let has_array = arrays.count() > 0;
                let mut keys = Vec::new();
                let mut values = Vec::new();
                for part in parts {
                    if part.is_plain() || matches!(part, Ty::ClassName(_)) {
                        continue;
                    }
                    let (key, value) = self.iterated(part);
                    // `Collection|Item[]` is an old way to say what a collection has.
                    if value.is_unknown() && has_array && matches!(part, Ty::Class(..)) {
                        continue;
                    }
                    keys.push(key);
                    values.push(value);
                }
                match values.is_empty() {
                    true => unknown,
                    false => (Ty::union(keys), Ty::union(values)),
                }
            }
            Ty::Intersection(parts) => {
                let mut parts = parts.iter().map(|part| self.iterated(part));
                parts
                    .find(|(_, value)| !value.is_unknown())
                    .unwrap_or(unknown)
            }
            _ => unknown,
        }
    }

    fn iterated_class(&self, name: Name, arguments: &[Ty]) -> Option<(Ty, Ty)> {
        let Choice::One(instance) = self.view.instance(name, arguments) else {
            // `Collection<int, Item>` of another package has the values last.
            let value = arguments.last().cloned()?;
            let key = arguments.first().filter(|_| arguments.len() > 1);
            return Some((key.cloned().unwrap_or(Ty::Unknown), value));
        };
        for parent in ["iteratoraggregate", "iterator", "traversable"] {
            if let Some(bindings) = self.view.as_parent(&instance, class_name(parent))
                && let [(_, key), (_, value), ..] = &bindings[..]
                && !value.is_unknown()
            {
                return Some((key.clone(), value.clone()));
            }
        }
        // Without type parameters, the methods tell.
        for (method, interface) in [
            ("getiterator", "iteratoraggregate"),
            ("current", "iterator"),
        ] {
            // Without the interface, `foreach` goes through the properties.
            if self.is_a(name, class_name(interface)) != Some(true) {
                continue;
            }
            if let Lookup::Found(found) =
                self.view
                    .member(&instance, Space::Method, class_name(method), None)
                && let Some(ty) = self.type_through(&found, &Ty::class(name), false)
            {
                if method == "current" {
                    return Some((Ty::Unknown, ty));
                }
                if let Ty::Class((inner, arguments)) = &ty
                    && *inner != name
                    && !arguments.is_empty()
                {
                    return self
                        .view
                        .budget
                        .deeper(|| self.iterated_class(*inner, arguments))?;
                }
                return None;
            }
        }
        None
    }

    /// The value behind `$value[$key]`.
    pub(crate) fn element(&self, ty: &Ty, key: Option<Name>) -> Ty {
        match ty {
            Ty::Array(parts) => parts.1.clone(),
            Ty::Shape(parts) => match key {
                Some(key) => {
                    let part = parts.iter().find(|(known, _)| *known == key);
                    part.map_or(Ty::Unknown, |(_, ty)| ty.clone())
                }
                None => ty.clone().items().1,
            },
            Ty::Union(parts) => {
                let is_text = |part: &Ty| matches!(part, Ty::Scalar | Ty::AnyText);
                let parts = parts.iter().filter(|part| !is_text(part));
                let parts = parts.map(|part| self.element(part, key));
                match Ty::union(parts) {
                    Ty::Never => Ty::Unknown,
                    ty => ty,
                }
            }
            Ty::Class((name, arguments)) => {
                let Choice::One(instance) = self.view.instance(*name, arguments) else {
                    return Ty::Unknown;
                };
                if let Some(bindings) = self.view.as_parent(&instance, class_name("arrayaccess"))
                    && let [_, (_, value), ..] = &bindings[..]
                    && !value.is_unknown()
                {
                    return value.clone();
                }
                match self
                    .view
                    .member(&instance, Space::Method, class_name("offsetget"), None)
                {
                    Lookup::Found(found) => {
                        let ty = self.type_through(&found, ty, false).unwrap_or(Ty::Unknown);
                        self.settle(&ty, &Ty::Unknown, &Vec::new(), &Vec::new(), &|_| {
                            Passed::Unknown
                        })
                    }
                    _ => Ty::Unknown,
                }
            }
            Ty::Text(_) => Ty::AnyText,
            _ => Ty::Unknown,
        }
    }

    /// What a value of a type is after `instanceof` said yes.
    pub(crate) fn narrowed(&self, ty: &Ty, class: &Ty) -> Ty {
        let Ty::Class((target, _)) = class else {
            return match class {
                Ty::Union(parts) => Ty::union(parts.iter().map(|part| self.narrowed(ty, part))),
                _ => Ty::Unknown,
            };
        };
        let mut parts = Vec::new();
        for part in ty.alternatives() {
            match part {
                Ty::Class((name, _)) => {
                    if self.is_a(*name, *target) == Some(true) {
                        parts.push(part.clone());
                    } else if self.is_a(*target, *name) == Some(true) {
                        parts.push(class.clone());
                    } else if self.can_be_both(*name, *target) {
                        parts.push(Ty::intersection([class.clone(), part.clone()]));
                    }
                }
                Ty::Intersection(all) => {
                    let is_known = all.iter().any(|one| {
                        matches!(one, Ty::Class((name, _)) if self.is_a(*name, *target) == Some(true))
                    });
                    parts.push(match is_known {
                        true => part.clone(),
                        false => Ty::intersection([class.clone(), part.clone()]),
                    });
                }
                Ty::Parameter(..) => parts.push(Ty::intersection([part.clone(), class.clone()])),
                Ty::Unknown => parts.push(class.clone()),
                _ => {}
            }
        }
        match parts.is_empty() {
            true => class.clone(),
            false => Ty::union(parts),
        }
    }

    /// Whether an object can have both classes although none is a parent of the other.
    fn can_be_both(&self, one: Name, other: Name) -> bool {
        let is_real = |name| match self.view.class(name) {
            Choice::One(class) => {
                matches!(class.header.kind, ClassKind::Class | ClassKind::Enum)
            }
            _ => false,
        };
        !(is_real(one) && is_real(other))
    }

    /// What a value of a type is after `instanceof` said no.
    pub(crate) fn without(&self, ty: &Ty, class: &Ty) -> Ty {
        let Ty::Class((target, _)) = class else {
            return ty.clone();
        };
        let left = ty.alternatives().iter().filter(|part| match part {
            Ty::Class((name, _)) => self.is_a(*name, *target) != Some(true),
            _ => true,
        });
        match Ty::union(left.cloned()) {
            Ty::Never => Ty::Unknown,
            left => left,
        }
    }
}
