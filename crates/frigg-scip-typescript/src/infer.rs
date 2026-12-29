//! Types of declarations and expressions.

use rustc_hash::FxHashMap;

use std::rc::Rc;

use frigg_scip::Name;

use crate::calls::{COMMON, SUBTYPE, Signature};
use crate::checker::{At, Checker, Doubt, Meant, Sym};
use crate::ir::{Context, DeclKind, Expr, Keyword, Meaning, NONE, Type, WORDS, flags, some};
use crate::members::{Index, Lookup, Member};
use crate::memo::{Memo, Slot};
use crate::types::{Data, Env, Ty};

/// What was found out.
#[derive(Debug, Default)]
pub(crate) struct InferCache {
    nodes: Memo<At, Ty>,
    exprs: Memo<At, Ty>,
    decls: Memo<At, Ty>,
    contexts: Memo<At, Ty>,
    results: Memo<At, Ty>,
    expanded: Memo<Ty, Ty>,
    /// Unions without others in them.
    flat: Memo<Ty, Ty>,
    substituted: Memo<(Ty, Env), Ty>,
    /// The type arguments of a class or interface that a type is or extends.
    instances: Memo<(Ty, Sym), Option<Rc<[Ty]>>>,
    /// The type parameters in a type that depends on them.
    free: Memo<At, Rc<[At]>>,
}

/// Types with more parts than this say nothing useful.
pub(crate) const MAX_PARTS: usize = 512;
/// A longer list of types is not searched for those that extend others.
const MAX_MERGED: usize = 64;

/// So many types of arguments are compared with each other to find the one that a type parameter is.
const MAX_COMMON: usize = 8;

impl Checker<'_, '_> {
    /// A type that belongs to a place in the code.
    fn type_once(
        &mut self,
        memo: fn(&mut Self) -> &mut Memo<At, Ty>,
        at: At,
        find: impl FnOnce(&mut Self) -> Ty,
    ) -> Ty {
        match at.index {
            NONE => Ty::UNKNOWN,
            _ => self.once(memo, at, Ty::UNKNOWN, |this| this.deeper(Ty::UNKNOWN, find)),
        }
    }

    // Making types.

    pub(crate) fn parameter(&mut self, at: At) -> Ty {
        self.types.add_open(Data::Parameter(at), &[at])
    }

    /// An instance of a class or interface.
    pub(crate) fn named(&mut self, sym: Sym, arguments: &[Ty]) -> Ty {
        let arguments = self.arguments_for(sym, arguments);
        self.types
            .add_of(Data::Named(sym, Rc::clone(&arguments)), &arguments)
    }

    /// The type arguments of a symbol, with defaults for those that are not given.
    fn arguments_for(&mut self, sym: Sym, given: &[Ty]) -> Rc<[Ty]> {
        let decls = self.decls(sym);
        let mut decls = decls.iter().copied();
        let own = decls.find(|at| {
            let decl = self.decl(*at);
            !decl.type_parameters.is_empty()
                && matches!(
                    decl.kind,
                    DeclKind::Class | DeclKind::Interface | DeclKind::Alias
                )
        });
        let Some(own) = own else {
            // Additions such as `interface Request {}` can leave out the parameters of a package.
            return match self.is_outside(sym) {
                true => given.into(),
                false => Rc::default(),
            };
        };
        let parameters = &self.decl(own).type_parameters;
        let mut all = given.to_vec();
        all.truncate(parameters.len());
        for number in &parameters[all.len()..] {
            if !self.spend(1) {
                break;
            }
            let default = self.decl(own.to(*number)).default_type;
            let mut ty = Ty::UNKNOWN;
            if default != NONE {
                ty = self.type_at(own.to(default));
                if self.types.is_open(ty) {
                    let known = parameters.iter().map(|number| own.to(*number));
                    let known = known.zip(all.iter().copied()).collect();
                    let env = self.types.add_env(known);
                    ty = self.substitute(ty, env);
                }
            }
            all.push(ty);
        }
        all.into()
    }

    pub(crate) fn library_type(&mut self, name: Name, arguments: &[Ty]) -> Ty {
        match self.global(name) {
            Some(sym) => self.named(sym, arguments),
            None => Ty::UNKNOWN,
        }
    }

    pub(crate) fn array_of(&mut self, element: Ty) -> Ty {
        self.library_type(WORDS.array, &[element])
    }

    pub(crate) fn array_of_tuple(&mut self, parts: &[(Ty, bool)]) -> Ty {
        let parts = parts.iter().map(|(ty, _)| *ty).collect();
        let element = self.union(parts);
        self.array_of(element)
    }

    pub(crate) fn tuple(&mut self, parts: Vec<(Ty, bool)>) -> Ty {
        if parts.len() > MAX_PARTS {
            return Ty::UNKNOWN;
        }
        let types = parts.iter().map(|(ty, _)| *ty).collect::<Vec<_>>();
        self.types.add_of(Data::Tuple(parts.into()), &types)
    }

    pub(crate) fn function(&mut self, decls: &[At], env: Env) -> Ty {
        let around = self.parameters_around(decls[0]);
        let free = self.types.frees_of(&around, env);
        self.types
            .add_open(Data::Function(decls.into(), env), &free)
    }

    pub(crate) fn members_of(&mut self, at: At, env: Env) -> Ty {
        let around = self.parameters_around(at);
        let free = self.types.frees_of(&around, env);
        self.types.add_open(Data::Members(at, env), &free)
    }

    pub(crate) fn union(&mut self, parts: Vec<Ty>) -> Ty {
        let mut all = Vec::<Ty>::with_capacity(parts.len());
        let mut has_top = false;
        let mut waiting = parts;
        waiting.reverse();
        while let Some(part) = waiting.pop() {
            if !self.spend(1) || all.len() > MAX_PARTS {
                return Ty::UNKNOWN;
            }
            match self.types.data(part) {
                Data::Never => {}
                Data::Any => return Ty::ANY,
                Data::Top => has_top = true,
                Data::Union(parts) => waiting.extend(parts.iter().rev()),
                _ if all.len() < 16 && all.contains(&part) => {}
                _ => all.push(part),
            }
        }
        if has_top {
            return Ty::TOP;
        }
        if all.len() >= 16 {
            let mut seen = rustc_hash::FxHashSet::default();
            all.retain(|part| seen.insert(*part));
        }
        let is_nothing = |part: &Ty| matches!(*part, Ty::UNDEFINED | Ty::NULL);
        if self.is_strict == Some(false) && !all.iter().all(is_nothing) {
            all.retain(|part| !is_nothing(part));
        }
        if all.contains(&Ty::TRUE) && all.contains(&Ty::FALSE) {
            all.retain(|part| *part != Ty::TRUE && *part != Ty::FALSE);
            all.push(Ty::BOOLEAN);
        }
        match all[..] {
            [] => Ty::NEVER,
            [only] => only,
            _ => self.types.add_of(Data::Union(all.clone().into()), &all),
        }
    }

    /// The union of what several expressions give. Instances of a class count as those of the class
    /// that they extend, if that is there as well.
    pub(crate) fn merged(&mut self, parts: Vec<Ty>) -> Ty {
        if let [only] = parts[..] {
            return only;
        }
        let all = self.union(parts);
        let Data::Union(parts) = self.types.data(all) else {
            return all;
        };
        let parts = parts.to_vec();
        let left = self.without_lower(parts);
        self.union(left)
    }

    /// Leaves out types that extend another one in the list.
    pub(crate) fn without_lower(&mut self, all: Vec<Ty>) -> Vec<Ty> {
        let mut left = all.clone();
        if all.len() > MAX_MERGED || !self.spend(all.len() * all.len()) {
            return all;
        }
        for one in all {
            let is_lower = left
                .iter()
                .any(|other| one != *other && self.extends(one, *other));
            if is_lower {
                left.retain(|other| *other != one);
            }
        }
        left
    }

    /// What a type parameter is that got these types from arguments. A later one only counts if the
    /// first fits it, and an argument that fits neither is a mistake. It is all of them together if
    /// nobody knows which fit.
    pub(crate) fn common_type(
        &mut self,
        all: Vec<Ty>,
        call: Option<At>,
        keeps_literals: Option<bool>,
    ) -> Ty {
        let all = self.without_lower(all);
        let whole = self.union(all.clone());
        let with_nothing = |this: &mut Self, ty: Ty| {
            let mut parts = vec![ty];
            if let Data::Union(all) = this.types.data(whole) {
                let nothing = all.iter().copied();
                parts.extend(nothing.filter(|ty| matches!(*ty, Ty::UNDEFINED | Ty::NULL)));
            }
            this.union(parts)
        };
        let is_literal = |data: &Data| {
            matches!(
                data,
                Data::Text(_) | Data::Digits(_) | Data::True | Data::False | Data::EnumMember(_)
            )
        };
        if !(2..=MAX_COMMON).contains(&all.len())
            || all.iter().any(|ty| is_literal(self.types.data(*ty)))
        {
            return whole;
        }
        if let Some(only) = self.alike(&all, call, keeps_literals) {
            return with_nothing(self, only);
        }
        let mut left = Vec::new();
        let mut objects = Vec::new();
        for ty in all {
            let ty = self.non_null(ty);
            let is_object = matches!(
                *self.types.data(ty),
                Data::Members(at, _) if self.decl(at).kind == DeclKind::Object
            );
            match is_object {
                // Objects in the code are not mistakes for each other.
                true => {
                    if objects.is_empty() {
                        left.push(ty);
                    }
                    objects.push(ty);
                }
                false if ty == Ty::NEVER => {}
                false => left.push(ty),
            }
        }
        if objects.len() > 1 {
            let first = objects[0];
            let objects = self.union(objects);
            for ty in left.iter_mut().filter(|ty| **ty == first) {
                *ty = objects;
            }
        }
        let Some(first) = left.first().copied() else {
            return whole;
        };
        let mut best = first;
        let doubt = self.doubt.get();
        let mut fits_all = true;
        for other in left.iter().copied().filter(|other| *other != first) {
            if self.has_only_some(best, other, call, keeps_literals) {
                best = other;
                continue;
            }
            if self.has_only_some(other, best, call, keeps_literals) {
                continue;
            }
            let fits = (
                self.takes_all(other, best, call, keeps_literals, COMMON),
                self.takes_all(best, other, call, keeps_literals, COMMON),
            );
            match fits {
                (Some(true), Some(false)) => best = other,
                (Some(false), Some(fits)) => fits_all &= fits,
                _ => {
                    // All of them together are right without it.
                    self.doubt.set(doubt);
                    return whole;
                }
            }
        }
        if !fits_all {
            // What can only be read counts like the others then, and the last one that fits.
            best = first;
            for other in left {
                match self.takes_all(other, best, call, keeps_literals, SUBTYPE) {
                    Some(true) => best = other,
                    Some(false) => {}
                    None => {
                        self.doubt.set(doubt);
                        return whole;
                    }
                }
            }
        }
        with_nothing(self, best)
    }

    /// Whether a type is an object in the arguments of the call that leaves out members of another
    /// type. Then it is meant to be the other one, also if it is a mistake to leave them out.
    fn has_only_some(
        &mut self,
        ty: Ty,
        whole: Ty,
        call: Option<At>,
        keeps_literals: Option<bool>,
    ) -> bool {
        if !self.is_written(ty, call) || self.is_written(whole, call) {
            return false;
        }
        let (Some(own), Some(all)) = (self.property_names(ty), self.property_names(whole)) else {
            return false;
        };
        own.len() < all.len()
            && self.takes_all(ty, whole, call, keeps_literals, COMMON) == Some(true)
    }

    /// Whether a type is an object that stands in the arguments of a call.
    fn is_written(&self, ty: Ty, call: Option<At>) -> bool {
        match *self.types.data(ty) {
            Data::Members(at, _) if self.decl(at).kind == DeclKind::Object => {
                call.is_some_and(|call| self.is_in_arguments(at, call, None) == Some(true))
            }
            _ => false,
        }
    }

    /// Which of several types it is that have the same members: the first that is an object in the
    /// arguments of the call, or the last.
    fn alike(&mut self, all: &[Ty], call: Option<At>, keeps_literals: Option<bool>) -> Option<Ty> {
        let mut parts = Vec::new();
        for ty in all {
            let ty = self.non_null(*ty);
            match self.types.data(ty) {
                // Which part of a union stays there depends on the order of the text.
                Data::Union(_) => return None,
                _ => parts.push(ty),
            }
        }
        let first = *parts.first()?;
        if parts.len() > MAX_COMMON {
            return None;
        }
        let ways = match keeps_literals {
            Some(true) => &[true][..],
            Some(false) => &[false],
            None => &[false, true],
        };
        for other in &parts[1..] {
            let mut ways = ways.iter();
            if self.is_list(*other) || !ways.all(|keeps| self.is_like(first, *other, *keeps)) {
                return None;
            }
        }
        let written = parts.iter().find(|ty| self.is_written(**ty, call));
        written.or(parts.last()).copied()
    }

    /// Whether two types have the same members. Literals in an object count as any text or number if
    /// it does not keep them.
    pub(crate) fn is_like(&mut self, one: Ty, other: Ty, keeps_literals: bool) -> bool {
        let (one, other) = (self.expand(one), self.expand(other));
        if one == other {
            return one != Ty::UNKNOWN;
        }
        let has_no_calls = [one, other].iter().all(|ty| {
            [false, true]
                .into_iter()
                .all(|is_new| self.signatures(*ty, is_new).is_empty())
        });
        let mut names_of = |ty: Ty| {
            let is_open = !has_no_calls || self.is_list(ty);
            self.property_names(ty).filter(|_| !is_open)
        };
        let (Some(names), Some(others)) = (names_of(one), names_of(other)) else {
            if self.only_index(one).is_some() != self.only_index(other).is_some() {
                return false;
            }
            return self.is_subtype(one, other) == Some(true)
                && self.is_subtype(other, one) == Some(true);
        };
        names.len() == others.len()
            && self.spend(names.len())
            && names.iter().all(|name| {
                let (Lookup::Found(own), Lookup::Found(given)) =
                    (self.property(one, *name), self.property(other, *name))
                else {
                    return false;
                };
                let is_private = self.is_private(&own) || self.is_private(&given);
                let (own_type, given_type) = match keeps_literals {
                    true => (self.type_of_member(&own), self.type_of_member(&given)),
                    false => (self.written_type(&own), self.written_type(&given)),
                };
                let is_readonly = self.is_readonly(one, &own);
                is_readonly.is_some()
                    && is_readonly == self.is_readonly(other, &given)
                    && own.is_optional == given.is_optional
                    && (!is_private || own.decls.first() == given.decls.first())
                    && self.deeper(false, |this| {
                        this.is_like(own_type, given_type, keeps_literals)
                    })
            })
    }

    /// The type of a member, which is any text for `{ a: 'b' }` without `as const`. Unknown if
    /// nobody knows whether it is.
    pub(crate) fn written_type(&mut self, member: &Member) -> Ty {
        let ty = self.type_of_member(member);
        let Some((at, _)) = member.decls.first() else {
            return ty;
        };
        let decl = self.decl(*at);
        let object = self.parent(*at).map(|object| self.decl(object));
        let is_in_object = decl.kind == DeclKind::Property
            && decl.value != NONE
            && object.is_some_and(|object| {
                object.kind == DeclKind::Object && !object.has(flags::AS_CONST)
            });
        if !is_in_object {
            return ty;
        }
        let value = at.to(decl.value);
        let (wide, is_literal) = match self.expr_node(value) {
            Expr::Array {
                elements,
                is_const: false,
            } => {
                let element = self.element_of(ty);
                let wide = self.widen(element);
                if wide == element || !self.spend(elements.len()) {
                    return ty;
                }
                let mut all = elements.iter().map(|part| self.is_literal(value.to(*part)));
                let first = all.next().flatten();
                let is_literal = first.filter(|first| all.all(|other| other == Some(*first)));
                (self.array_of(wide), is_literal)
            }
            _ => (self.widen(ty), self.is_literal(value)),
        };
        match is_literal {
            _ if wide == ty => ty,
            Some(true) => wide,
            Some(false) => ty,
            None => Ty::UNKNOWN,
        }
    }

    /// Whether an expression has a literal type because a literal stands there, and not because
    /// something was declared like that. `None` if nobody knows.
    fn is_literal(&mut self, at: At) -> Option<bool> {
        match *self.expr_node(at) {
            Expr::Text(_) | Expr::Number(_) | Expr::Keyword(_) => Some(true),
            Expr::Choice { yes, no, .. }
            | Expr::Or {
                left: yes,
                right: no,
            } => {
                let both = [yes, no];
                let [yes, no] =
                    both.map(|part| self.deeper(None, |this| this.is_literal(at.to(part))));
                yes.filter(|_| yes == no)
            }
            Expr::Member { object, .. } => {
                // The members of an enum are literals.
                let object = self.type_of(at.to(object));
                let is_value = matches!(self.types.data(object), Data::Value(_));
                (!is_value).then_some(false)
            }
            Expr::Typed(_) | Expr::Same(_) | Expr::Call { .. } | Expr::NonNull(_) => Some(false),
            _ => None,
        }
    }

    /// Whether a member of a type can only be read. `None` if nobody knows.
    pub(crate) fn is_readonly(&mut self, ty: Ty, member: &Member) -> Option<bool> {
        if let Data::Members(at, _) = *self.types.data(ty)
            && self.decl(at).kind == DeclKind::Object
        {
            return Some(self.decl(at).has(flags::AS_CONST));
        }
        let (at, _) = member.decls.first()?;
        let decl = self.decl(*at);
        let is_known = member.is_declared() && decl.kind != DeclKind::Getter;
        is_known.then(|| decl.has(flags::CONST))
    }

    /// The union of what several expressions give, in the order of the text. TypeScript keeps the
    /// type that it met first of several with the same members. That is only certain for an object
    /// in one of the expressions with such a type before it. The same goes for lists of objects.
    fn reduced(&mut self, parts: Vec<Ty>, code: Vec<At>) -> Ty {
        let all = self.merged(parts);
        let Data::Union(parts) = self.types.data(all).clone() else {
            return all;
        };
        let (written, lists) = self.objects_in(code);
        let inside = lists
            .into_iter()
            .flat_map(|list| match self.expr_node(list) {
                Expr::Array { elements, .. } => {
                    elements.iter().map(|part| list.to(*part)).collect()
                }
                _ => Vec::new(),
            });
        let (inside, _) = self.objects_in(inside.collect());
        // The different ones: each with what is compared, and the object that it stands for.
        let mut left = Vec::<(Ty, Ty, Option<At>)>::new();
        for ty in parts.iter().copied() {
            let element = self.is_list(ty).then(|| self.element_of(ty));
            let written = if element.is_some() { &inside } else { &written };
            let own = element.unwrap_or(ty);
            let object = match *self.types.data(own) {
                Data::Members(at, _) if self.spend(written.len()) && written.contains(&at) => {
                    Some(at)
                }
                _ => None,
            };
            let is_same = object.is_some()
                && left.len() <= MAX_COMMON
                && left.iter().any(|(other, inner, _)| {
                    self.is_list(*other) == element.is_some() && self.is_like(*inner, own, false)
                });
            if !is_same {
                left.push((ty, own, object));
            }
        }
        if left.len() <= MAX_COMMON {
            let all = left.clone();
            left.retain(|(ty, own, object)| {
                let is_list = self.is_list(*ty);
                let mut others = all.iter().filter(|(other, ..)| other != ty);
                !others.any(|(other, inner, _)| {
                    self.is_list(*other) == is_list
                        && match object {
                            Some(object) => {
                                !self.is_like(*inner, *own, false)
                                    && self.takes_in(*inner, *object, false) == Some(true)
                            }
                            // An empty list.
                            None => is_list && *own == Ty::NEVER,
                        }
                })
            });
        }
        match left.len() == parts.len() {
            true => all,
            false => self.union(left.into_iter().map(|(ty, ..)| ty).collect()),
        }
    }

    /// Whether an object in the code is one of another type, so that a union only keeps that. `None`
    /// if it depends on something that is not known.
    pub(crate) fn takes_in(&mut self, other: Ty, object: At, keeps_literals: bool) -> Option<bool> {
        // `{}` does not take in `{ a: 1 }`, both stay with an `a` that can be missing.
        let is_written = matches!(
            *self.types.data(other),
            Data::Members(at, _) if self.decl(at).kind == DeclKind::Object
        );
        let own = self.type_of_decl(object);
        if is_written || own == other {
            return Some(false);
        }
        if !self.has_all_of(object, other)? {
            return Some(false);
        }
        if keeps_literals {
            return Some(true);
        }
        let mut is_sure = true;
        for member in &self.decl(object).members {
            if !self.spend(1) {
                return None;
            }
            let name = self.decl(object.to(*member)).name;
            let (Lookup::Found(own), Lookup::Found(wanted)) =
                (self.property(own, name), self.property(other, name))
            else {
                continue;
            };
            let (own, wanted) = (self.written_type(&own), self.type_of_member(&wanted));
            match self.is_assignable(own, wanted) {
                Some(true) => {}
                Some(false) => return Some(false),
                None => is_sure = false,
            }
        }
        is_sure.then_some(true)
    }

    /// The objects that stand in expressions and are what these give, and the lists.
    fn objects_in(&self, code: Vec<At>) -> (Vec<At>, Vec<At>) {
        let (mut found, mut lists) = (Vec::new(), Vec::new());
        let mut left = code;
        while let Some(at) = left.pop()
            && self.spend(1)
        {
            match *self.expr_node(at) {
                Expr::Declared(decl) if self.decl(at.to(decl)).kind == DeclKind::Object => {
                    found.push(at.to(decl));
                }
                Expr::Array {
                    is_const: false, ..
                } => lists.push(at),
                Expr::Same(inner) => left.push(at.to(inner)),
                Expr::Or {
                    left: one,
                    right: other,
                }
                | Expr::Choice {
                    yes: one,
                    no: other,
                    ..
                } => {
                    left.extend([at.to(one), at.to(other)]);
                }
                _ => {}
            }
        }
        (found, lists)
    }

    /// Whether a type is an instance of a class or interface, or of one that extends it. All parts
    /// of a union have to be, and one part of the other type is enough.
    fn extends(&mut self, ty: Ty, other: Ty) -> bool {
        match self.types.data(other).clone() {
            Data::Named(sym, arguments) => match self.types.data(ty).clone() {
                Data::Union(parts) => {
                    let mut parts = parts.iter();
                    self.spend(parts.len())
                        && parts
                            .all(|part| self.as_instance(*part, sym).as_ref() == Some(&arguments))
                }
                _ => self.as_instance(ty, sym) == Some(arguments),
            },
            Data::Union(others) => {
                let parts = match self.types.data(ty).clone() {
                    Data::Union(parts) => parts,
                    _ => Rc::new([ty]),
                };
                self.spend(parts.len() * others.len())
                    && parts.iter().all(|part| {
                        let mut others = others.iter();
                        others.any(|other| {
                            part == other || self.deeper(false, |this| this.extends(*part, *other))
                        })
                    })
            }
            _ => false,
        }
    }

    /// One of these types.
    pub(crate) fn choice(&mut self, parts: Vec<Ty>) -> Ty {
        let mut all = Vec::<Ty>::with_capacity(parts.len());
        for part in parts {
            let inner = match self.types.data(part) {
                Data::Choice(parts) => Rc::clone(parts),
                _ => Rc::from([part]),
            };
            for part in inner.iter() {
                if !self.spend(all.len() + 1) || all.len() > 32 || *part == Ty::UNKNOWN {
                    return Ty::UNKNOWN;
                }
                if !all.contains(part) {
                    all.push(*part);
                }
            }
        }
        match all[..] {
            [] => Ty::UNKNOWN,
            [only] => only,
            _ => self.types.add_of(Data::Choice(all.clone().into()), &all),
        }
    }

    pub(crate) fn intersection(&mut self, parts: Vec<Ty>) -> Ty {
        let mut all = Vec::<Ty>::with_capacity(parts.len());
        let mut waiting = parts;
        waiting.reverse();
        while let Some(part) = waiting.pop() {
            if !self.spend(all.len() + 1) || all.len() > MAX_PARTS {
                return Ty::UNKNOWN;
            }
            match self.types.data(part) {
                Data::Never => return Ty::NEVER,
                Data::Top => {}
                Data::Intersection(parts) => waiting.extend(parts.iter().rev()),
                _ if all.contains(&part) => {}
                _ => all.push(part),
            }
        }
        // Nothing is a string and a number.
        let mut kinds = all.iter().filter_map(|part| self.simple_kind(*part));
        let first = kinds.next();
        if kinds.any(|kind| Some(kind) != first) {
            return Ty::NEVER;
        }
        if let Some(value) = all.iter().copied().find(|part| self.is_value(*part)) {
            // `"a" & "b"` is nothing, and `string & "a"` is `"a"`.
            let is_other = |part: &Ty| match self.types.data(*part) {
                Data::Members(..) | Data::Named(..) | Data::Function(..) => {
                    matches!(value, Ty::UNDEFINED | Ty::NULL)
                }
                _ => *part != value && self.is_value(*part),
            };
            if all.iter().any(is_other) {
                return Ty::NEVER;
            }
            let wide = self.widen(value);
            all.retain(|part| *part != wide || wide == value);
        }
        match all[..] {
            [] => Ty::TOP,
            [only] => only,
            _ => self
                .types
                .add_of(Data::Intersection(all.clone().into()), &all),
        }
    }

    /// What kind of value a type stands for. Types of different kinds have no value in common.
    fn simple_kind(&self, ty: Ty) -> Option<Ty> {
        Some(match self.types.data(ty) {
            Data::String | Data::Text(_) => Ty::STRING,
            Data::Number | Data::Digits(_) => Ty::NUMBER,
            Data::Boolean | Data::True | Data::False => Ty::BOOLEAN,
            Data::Symbol | Data::Unique(_) => Ty::SYMBOL,
            Data::BigInt | Data::Undefined | Data::Null | Data::Object => ty,
            _ => return None,
        })
    }

    /// Whether a type only stands for certain values, as `"a" | "b"` does.
    fn has_only_values(&self, ty: Ty) -> bool {
        match self.types.data(ty) {
            Data::Boolean | Data::Enum(_) => true,
            Data::Union(parts) => {
                self.spend(parts.len()) && parts.iter().all(|part| self.has_only_values(*part))
            }
            _ => self.is_value(ty),
        }
    }

    /// Whether a type is one value that no other type like this can be.
    fn is_value(&self, ty: Ty) -> bool {
        matches!(
            self.types.data(ty),
            Data::Text(_)
                | Data::Digits(_)
                | Data::EnumMember(_)
                | Data::Unique(_)
                | Data::True
                | Data::False
                | Data::Undefined
                | Data::Null
        )
    }

    /// What something from outside gives back for these types. It can have them in it.
    pub(crate) fn outside_with(&mut self, arguments: &[Ty]) -> Ty {
        let is_plain = arguments.iter().all(|ty| self.is_plain(*ty));
        if is_plain { Ty::OUTSIDE } else { Ty::UNKNOWN }
    }

    /// Whether a type has certainly nothing of the project in it.
    pub(crate) fn is_plain(&mut self, ty: Ty) -> bool {
        match self.types.data(ty).clone() {
            Data::Unknown
            | Data::Alias(..)
            | Data::Enum(_)
            | Data::EnumMember(_)
            | Data::Value(_)
            | Data::Module(_)
            | Data::Members(..)
            | Data::Function(..)
            | Data::Parameter(_)
            | Data::Intersection(_)
            | Data::Choice(_)
            | Data::Node(..) => false,
            Data::Named(sym, arguments) => {
                self.decls(sym).iter().all(|at| self.is_library(*at))
                    && arguments
                        .iter()
                        .all(|ty| self.deeper(false, |this| this.is_plain(*ty)))
            }
            Data::Tuple(parts) => {
                let mut parts = parts.iter();
                parts.all(|(ty, _)| self.deeper(false, |this| this.is_plain(*ty)))
            }
            Data::Union(parts) => {
                let mut parts = parts.iter();
                parts.all(|ty| self.deeper(false, |this| this.is_plain(*ty)))
            }
            _ => true,
        }
    }

    /// `string` for `"a"`, and so on.
    pub(crate) fn widen(&mut self, ty: Ty) -> Ty {
        match self.types.data(ty).clone() {
            Data::Text(_) => Ty::STRING,
            Data::Digits(_) => Ty::NUMBER,
            Data::Unique(_) => Ty::SYMBOL,
            Data::True | Data::False => Ty::BOOLEAN,
            Data::EnumMember(at) => match self.parent(at) {
                Some(parent) => {
                    let sym = self.symbol_of(parent);
                    self.types.add(Data::Enum(sym))
                }
                None => ty,
            },
            Data::Union(parts) if self.spend(parts.len()) => {
                let parts = parts.iter().map(|part| match self.types.data(*part) {
                    Data::Union(_) => *part,
                    _ => self.widen(*part),
                });
                let parts = parts.collect();
                self.union(parts)
            }
            _ => ty,
        }
    }

    // Replacing type parameters.

    pub(crate) fn substitute(&mut self, ty: Ty, env: Env) -> Ty {
        if env == Env::EMPTY || !self.types.is_open(ty) {
            return ty;
        }
        if let Data::Parameter(at) = self.types.data(ty) {
            return self.types.find(env, *at).unwrap_or(ty);
        }
        let free = Rc::clone(self.types.free(ty));
        if !self.spend(free.len()) || free.iter().all(|at| self.types.find(env, *at).is_none()) {
            return ty;
        }
        self.once(
            |this| &mut this.inferred.substituted,
            (ty, env),
            Ty::UNKNOWN,
            |this| this.deeper(Ty::UNKNOWN, |this| this.substitute_parts(ty, env)),
        )
    }

    fn substitute_all(&mut self, all: &[Ty], env: Env) -> Vec<Ty> {
        _ = self.spend(all.len());
        all.iter().map(|ty| self.substitute(*ty, env)).collect()
    }

    /// Entries for exactly these parameters: what `inner` has for them, with `outer` applied to it,
    /// or what `outer` has.
    fn compose(&mut self, own: &[At], inner: Env, outer: Env) -> Env {
        let mut entries = Vec::new();
        for parameter in own {
            let ty = match self.types.find(inner, *parameter) {
                Some(ty) => Some(self.substitute(ty, outer)),
                None => self.types.find(outer, *parameter),
            };
            entries.extend(ty.map(|ty| (*parameter, ty)));
        }
        self.types.add_env(entries)
    }

    fn substitute_parts(&mut self, ty: Ty, env: Env) -> Ty {
        match self.types.data(ty).clone() {
            Data::Named(sym, arguments) => {
                let arguments = self.substitute_all(&arguments, env);
                self.named(sym, &arguments)
            }
            Data::Alias(sym, arguments) => {
                let arguments = self.substitute_all(&arguments, env);
                self.alias(sym, &arguments)
            }
            Data::Members(at, inner) => {
                let own = self.parameters_around(at);
                let env = self.compose(&own, inner, env);
                self.members_of(at, env)
            }
            Data::Function(decls, inner) => {
                let own = self.parameters_around(decls[0]);
                let env = self.compose(&own, inner, env);
                self.function(&decls, env)
            }
            Data::Node(at, inner) => {
                let own = self.free_in(at);
                let env = self.compose(&own, inner, env);
                self.node(at, env)
            }
            Data::Tuple(parts) => {
                let mut all = Vec::with_capacity(parts.len());
                for (part, is_rest) in parts.iter() {
                    let part = self.substitute(*part, env);
                    self.add_part(part, *is_rest, &mut all);
                }
                self.tuple(all)
            }
            Data::Union(parts) => {
                let parts = self.substitute_all(&parts, env);
                self.union(parts)
            }
            Data::Intersection(parts) => {
                let parts = self.substitute_all(&parts, env);
                self.intersection(parts)
            }
            Data::Choice(parts) => {
                let parts = self.substitute_all(&parts, env);
                self.choice(parts)
            }
            _ => ty,
        }
    }

    /// Adds a part to a tuple. `...[A, B]` adds two.
    fn add_part(&mut self, part: Ty, is_rest: bool, all: &mut Vec<(Ty, bool)>) {
        if is_rest {
            let inner = self.expand(part);
            if let Data::Tuple(parts) = self.types.data(inner).clone() {
                if self.spend(parts.len()) && all.len() <= MAX_PARTS {
                    all.extend_from_slice(&parts);
                }
                return;
            }
            if self.types.is_open(part) {
                all.push((part, true));
                return;
            }
            let element = self.element_of(inner);
            all.push((element, true));
        } else {
            all.push((part, false));
        }
    }

    pub(crate) fn alias(&mut self, sym: Sym, arguments: &[Ty]) -> Ty {
        let arguments = self.arguments_for(sym, arguments);
        self.types
            .add_of(Data::Alias(sym, Rc::clone(&arguments)), &arguments)
    }

    fn node(&mut self, at: At, env: Env) -> Ty {
        let own = self.free_in(at);
        let free = self.types.frees_of(&own, env);
        self.types.add_open(Data::Node(at, env), &free)
    }

    /// The type parameters in a type that depends on them, without those that it has itself.
    fn free_in(&mut self, at: At) -> Rc<[At]> {
        self.once(
            |this| &mut this.inferred.free,
            at,
            Rc::default(),
            |this| this.find_free(at).into(),
        )
    }

    fn find_free(&mut self, at: At) -> Vec<At> {
        let mut all = Vec::new();
        let mut own = Vec::new();
        let mut parts = Vec::new();
        match self.type_node(at) {
            Type::KeyOf(inner) => parts.push(*inner),
            Type::Access { object, index } => parts.extend([*object, *index]),
            Type::Conditional {
                check,
                extends,
                yes,
                no,
                inferred,
            } => {
                parts.extend([*check, *extends, *yes, *no]);
                own.extend(inferred.iter().map(|number| at.to(*number)));
            }
            Type::Mapped {
                parameter,
                over,
                renamed,
                template,
                ..
            } => {
                parts.extend([*over, *renamed, *template]);
                own.push(at.to(*parameter));
            }
            _ => {}
        }
        for part in parts {
            let ty = self.type_at(at.to(part));
            all.extend(self.types.free(ty).iter().copied());
        }
        all.retain(|parameter| !own.contains(parameter));
        all.sort_unstable();
        all.dedup();
        _ = self.spend(all.len());
        all
    }

    // Types in the code.

    pub(crate) fn type_at(&mut self, at: At) -> Ty {
        self.type_once(
            |this| &mut this.inferred.nodes,
            at,
            |this| this.find_type(at),
        )
    }

    /// The type at a place, if it was looked at before.
    pub(crate) fn known_type_at(&self, at: At) -> Option<Ty> {
        match self.inferred.nodes.get(&at) {
            Some(Slot::Known(ty, doubt)) if *doubt != Doubt::Cut => {
                self.add_doubt(*doubt);
                Some(*ty)
            }
            _ => None,
        }
    }

    pub(crate) fn types_at(&mut self, at: At, all: &[u32]) -> Vec<Ty> {
        _ = self.spend(all.len());
        all.iter()
            .map(|number| self.type_at(at.to(*number)))
            .collect()
    }

    fn find_type(&mut self, at: At) -> Ty {
        match self.type_node(at) {
            Type::Keyword(keyword) => keyword_type(*keyword),
            Type::Text(text) => self.types.add(Data::Text(*text)),
            Type::Number(text) => self.types.add(Data::Digits(*text)),
            Type::Template => Ty::STRING,
            Type::Lost => {
                self.cut();
                Ty::UNKNOWN
            }
            Type::Name(_) | Type::Qualified { .. } | Type::Import(_) => self.reference(at, &[]),
            Type::Reference { name, arguments } => {
                let arguments = self.types_at(at, arguments);
                self.reference(at.to(*name), &arguments)
            }
            Type::Query(expr) => self.type_of(at.to(*expr)),
            Type::ValueOf(name) => {
                let meant = self.entity(at.to(*name), Meaning::VALUE);
                self.type_of_meant(meant)
            }
            Type::Declared(decl) => {
                let decl = at.to(*decl);
                match self.decl(decl).kind {
                    DeclKind::FunctionType | DeclKind::ConstructorType => {
                        self.function(&[decl], Env::EMPTY)
                    }
                    _ => self.members_of(decl, Env::EMPTY),
                }
            }
            Type::Array(element) => {
                let element = self.type_at(at.to(*element));
                self.array_of(element)
            }
            Type::ReadonlyArray(element) => {
                let element = self.type_at(at.to(*element));
                self.library_type(WORDS.readonly_array, &[element])
            }
            Type::Tuple(parts) => {
                let mut all = Vec::with_capacity(parts.len());
                for part in parts {
                    if !self.spend(1) {
                        return Ty::UNKNOWN;
                    }
                    let ty = self.type_at(at.to(part.ty));
                    self.add_part(ty, part.is_rest, &mut all);
                }
                self.tuple(all)
            }
            Type::Union(parts) => {
                let parts = self.types_at(at, parts);
                self.union(parts)
            }
            Type::Intersection(parts) => {
                let parts = self.types_at(at, parts);
                self.intersection(parts)
            }
            Type::KeyOf(_)
            | Type::Access { .. }
            | Type::Conditional { .. }
            | Type::Mapped { .. } => self.node(at, Env::EMPTY),
            Type::Infer(decl) => self.parameter(at.to(*decl)),
            Type::Predicate { asserts: true, .. } => Ty::VOID,
            Type::Predicate { .. } => Ty::BOOLEAN,
            Type::This(owner) if *owner != NONE => self.parameter(at.to(*owner)),
            Type::This(_) => Ty::UNKNOWN,
        }
    }

    /// A name in a type, with type arguments.
    fn reference(&mut self, at: At, arguments: &[Ty]) -> Ty {
        let sym = match self.entity(at, Meaning::TYPE) {
            Meant::Symbol(sym) => sym,
            Meant::Outside => return self.outside_with(arguments),
            Meant::Module(_) | Meant::Unknown => return Ty::UNKNOWN,
        };
        let Some(own) = self.decl_with(sym, Meaning::TYPE) else {
            // `E.A` as a type.
            let first = self.decls(sym)[0];
            return match self.decl(first).kind {
                DeclKind::EnumMember => self.types.add(Data::EnumMember(first)),
                _ => {
                    self.cut();
                    Ty::UNKNOWN
                }
            };
        };
        match self.decl(own).kind {
            DeclKind::TypeParameter => self.parameter(own),
            DeclKind::Alias => self.alias(sym, arguments),
            DeclKind::Enum => self.types.add(Data::Enum(sym)),
            DeclKind::Class | DeclKind::Interface => self.named(sym, arguments),
            _ => Ty::UNKNOWN,
        }
    }

    /// Looks into aliases and into types that can be worked out.
    pub(crate) fn expand(&mut self, ty: Ty) -> Ty {
        if !matches!(self.types.data(ty), Data::Alias(..) | Data::Node(..)) {
            return ty;
        }
        self.once(
            |this| &mut this.inferred.expanded,
            ty,
            Ty::UNKNOWN,
            |this| {
                this.deeper(Ty::UNKNOWN, |this| {
                    let next = this.expand_once(ty);
                    if next == ty { ty } else { this.expand(next) }
                })
            },
        )
    }

    /// Like [`Self::expand`], but no part of a union is one itself.
    pub(crate) fn flat(&mut self, ty: Ty) -> Ty {
        let ty = self.expand(ty);
        if !matches!(
            self.types.data(ty),
            Data::Union(_) | Data::Intersection(_) | Data::Node(..)
        ) {
            return ty;
        }
        self.once(
            |this| &mut this.inferred.flat,
            ty,
            ty,
            |this| this.deeper(Ty::UNKNOWN, |this| this.flatten(ty)),
        )
    }

    fn flatten(&mut self, ty: Ty) -> Ty {
        let mut waiting = vec![ty];
        let mut seen = rustc_hash::FxHashSet::default();
        let mut all = Vec::new();
        while let Some(part) = waiting.pop() {
            if !self.spend(1) || seen.len() + waiting.len() > MAX_PARTS {
                self.cut();
                return Ty::UNKNOWN;
            }
            let inner = self.expand(part);
            if !seen.insert(inner) {
                continue;
            }
            match self.variants(inner) {
                Some(parts) => waiting.extend(parts.into_iter().rev()),
                None if self.is_impossible(inner) => {}
                None => all.push(part),
            }
        }
        self.union(all)
    }

    /// Whether nothing can be of a type because of a member, as in `{ kind: "a" } & { kind: "b" }`.
    /// Only members that certain values are written for tell this. Two objects do not.
    fn is_impossible(&mut self, ty: Ty) -> bool {
        let Data::Intersection(parts) = self.types.data(ty).clone() else {
            return false;
        };
        let mut all = Vec::with_capacity(parts.len());
        for part in parts.iter() {
            let part = self.expand(*part);
            if self.has_members(part) && self.spend(1) {
                all.push((self.some_names(part), part));
            }
        }
        all.sort_by_key(|(names, _)| names.len());
        // What only the last one has cannot contradict another.
        let Some((_, before)) = all.split_last() else {
            return false;
        };
        let names = before.iter().flat_map(|(names, _)| names.iter());
        let names = names.copied().collect::<rustc_hash::FxHashSet<_>>();
        names.into_iter().any(|name| {
            let mut types = Vec::with_capacity(all.len());
            let mut is_optional = true;
            for (_, part) in &all {
                if !self.spend(1) {
                    return false;
                }
                if let Lookup::Found(member) = self.property(*part, name) {
                    is_optional &= member.is_optional;
                    let ty = self.type_of_member(&member);
                    types.push(self.expand(ty));
                }
            }
            if is_optional
                || types.len() < 2
                || types.contains(&Ty::NEVER)
                || !types.iter().any(|ty| self.has_only_values(*ty))
            {
                return false;
            }
            let ty = self.intersection(types);
            self.flat(ty) == Ty::NEVER
        })
    }

    /// The parts of a union. `A & (B | C)` is `A & B | A & C`, and `{ [K in keyof T]: ... }` for a
    /// union is one such type for each of its parts.
    fn variants(&mut self, ty: Ty) -> Option<Vec<Ty>> {
        match self.types.data(ty).clone() {
            Data::Union(parts) => Some(parts.to_vec()),
            Data::Intersection(parts) => {
                if !self.spend(parts.len()) {
                    return None;
                }
                let parts = parts.iter().map(|part| {
                    let flat = self.flat(*part);
                    // Names of types with members stay as they are.
                    match self.has_members(flat) {
                        true => *part,
                        false => flat,
                    }
                });
                let parts = parts.collect::<Vec<_>>();
                let found = parts.iter().enumerate().find_map(|(index, part)| {
                    match self.types.data(*part) {
                        Data::Union(inner) => Some((index, Rc::clone(inner))),
                        _ => None,
                    }
                });
                let Some((index, inner)) = found else {
                    let own = self.intersection(parts);
                    let is_simple = own == Ty::NEVER || self.is_value(own);
                    return is_simple.then(|| vec![own]);
                };
                if !self.spend(parts.len() * inner.len()) {
                    return None;
                }
                let one = |this: &mut Self, part: &Ty| {
                    let mut parts = parts.clone();
                    parts[index] = *part;
                    this.intersection(parts)
                };
                Some(inner.iter().map(|part| one(self, part)).collect())
            }
            Data::Node(at, env) => {
                let Type::Mapped { over, .. } = *self.type_node(at) else {
                    return None;
                };
                let Type::KeyOf(inner) = *self.type_node(at.to(over)) else {
                    return None;
                };
                let source = self.type_at(at.to(inner));
                let Data::Parameter(parameter) = *self.types.data(source) else {
                    return None;
                };
                let source = self.types.find(env, parameter)?;
                let source = self.flat(source);
                let Data::Union(parts) = self.types.data(source).clone() else {
                    return None;
                };
                let one = |this: &mut Self, part: &Ty| {
                    if matches!(*part, Ty::UNDEFINED | Ty::NULL) {
                        return *part;
                    }
                    let mut entries = vec![(parameter, *part)];
                    entries.extend(this.types.env(env).iter().copied());
                    let env = this.types.add_env(entries);
                    this.node(at, env)
                };
                _ = self.spend(parts.len());
                Some(parts.iter().map(|part| one(self, part)).collect())
            }
            _ => None,
        }
    }

    fn expand_once(&mut self, ty: Ty) -> Ty {
        match self.types.data(ty).clone() {
            Data::Alias(sym, arguments) => {
                let Some(own) = self.decl_with(sym, Meaning::TYPE) else {
                    return Ty::UNKNOWN;
                };
                if self.is_library(own)
                    && self.decl(own).name == WORDS.awaited
                    && let Some(inner) = arguments.first()
                {
                    return self.awaited(*inner);
                }
                let decl = self.decl(own);
                let body = self.type_at(own.to(decl.ty));
                let parameters = decl.type_parameters.iter().map(|number| own.to(*number));
                let entries = parameters.zip(arguments.iter().copied()).collect();
                let env = self.types.add_env(entries);
                self.substitute(body, env)
            }
            Data::Node(at, env) => match self.type_node(at) {
                Type::KeyOf(inner) => {
                    let inner = self.type_at(at.to(*inner));
                    let inner = self.substitute(inner, env);
                    self.keys_of(inner).unwrap_or(ty)
                }
                Type::Access { object, index } => {
                    let object = self.type_at(at.to(*object));
                    let object = self.substitute(object, env);
                    let index = self.type_at(at.to(*index));
                    let index = self.substitute(index, env);
                    if self.types.is_open(index) {
                        return ty;
                    }
                    if self.types.is_open(object) {
                        // `A<T>["a"]` is what `a` has as its type, with `T` in it.
                        let found = match self.has_members(object) {
                            true => self.access(object, index),
                            false => Ty::UNKNOWN,
                        };
                        return if found == Ty::UNKNOWN { ty } else { found };
                    }
                    self.access(object, index)
                }
                Type::Conditional { .. } => self.conditional(at, env).unwrap_or(ty),
                _ => ty,
            },
            _ => ty,
        }
    }

    /// The names of all members as a type.
    fn keys_of(&mut self, ty: Ty) -> Option<Ty> {
        let inner = self.expand(ty);
        match self.types.data(inner) {
            Data::Parameter(_) => return None,
            Data::Top | Data::Undefined | Data::Null | Data::Void => return Some(Ty::NEVER),
            _ => {}
        }
        let names = self.property_names(inner)?;
        let names = names.iter().map(|name| self.types.add(Data::Text(*name)));
        let names = names.collect();
        Some(self.union(names))
    }

    /// `object[index]` as a type.
    pub(crate) fn access(&mut self, object: Ty, index: Ty) -> Ty {
        let index = self.expand(index);
        match self.types.data(index).clone() {
            // The lists of a package can have things of the project in them, such as the calls that
            // a mock remembers.
            Data::Digits(_) if self.expand(object) == Ty::OUTSIDE => Ty::UNKNOWN,
            Data::Text(name) | Data::Digits(name) => self.property_type(object, name),
            Data::Union(parts) => {
                let parts = parts
                    .iter()
                    .map(|part| self.deeper(Ty::UNKNOWN, |this| this.access(object, *part)));
                let parts = parts.collect();
                self.union(parts)
            }
            Data::Choice(parts) => self.each(&parts, |this, part| this.access(object, part)),
            Data::Never => Ty::NEVER,
            Data::Number => self.element_of(object),
            Data::String => self.indexed(object, Index::Text),
            Data::Symbol => self.indexed(object, Index::Symbol),
            Data::Enum(_) | Data::EnumMember(_) => self.indexed(object, Index::Either),
            Data::Node(at, _) if matches!(self.type_node(at), Type::KeyOf(_)) => {
                self.indexed(object, Index::Either)
            }
            _ => Ty::UNKNOWN,
        }
    }

    /// What an index signature gives.
    fn indexed(&mut self, object: Ty, index: Index) -> Ty {
        let object = self.expand(object);
        match self.types.data(object).clone() {
            Data::Members(at, env) => {
                let shape = self.shape(at);
                match self.index_type(&shape, index) {
                    Some(ty) => self.substitute(ty, env),
                    None => Ty::UNKNOWN,
                }
            }
            Data::Named(sym, arguments) => {
                let shape = self.symbol_shape(sym);
                if let Some(ty) = self.index_type(&shape, index) {
                    return self.with_arguments(ty, sym, &arguments, object);
                }
                for base in self.bases(sym).iter() {
                    let base = self.with_arguments(*base, sym, &arguments, object);
                    let found = self.deeper(Ty::UNKNOWN, |this| this.indexed(base, index));
                    if found != Ty::UNKNOWN {
                        return found;
                    }
                }
                Ty::UNKNOWN
            }
            Data::Union(parts) => {
                let parts = parts
                    .iter()
                    .filter(|part| !matches!(**part, Ty::UNDEFINED | Ty::NULL));
                let parts = parts.copied().collect::<Vec<_>>();
                let parts = parts
                    .into_iter()
                    .map(|part| self.deeper(Ty::UNKNOWN, |this| this.indexed(part, index)));
                let parts = parts.collect();
                self.union(parts)
            }
            Data::Intersection(parts) => {
                let parts = parts.iter().filter_map(|part| {
                    let ty = self.deeper(Ty::UNKNOWN, |this| this.indexed(*part, index));
                    (ty != Ty::UNKNOWN).then_some(ty)
                });
                let parts = parts.collect::<Vec<_>>();
                match parts.is_empty() {
                    true => Ty::UNKNOWN,
                    false => self.intersection(parts),
                }
            }
            Data::Parameter(at) => {
                let bound = self.bound_of(at);
                self.deeper(Ty::UNKNOWN, |this| this.indexed(bound, index))
            }
            Data::Node(at, env) => {
                let Type::Mapped {
                    parameter,
                    over,
                    renamed: NONE,
                    template,
                    ..
                } = *self.type_node(at)
                else {
                    return Ty::UNKNOWN;
                };
                let keys = self.type_at(at.to(over));
                let keys = self.substitute(keys, env);
                let template = self.type_at(at.to(template));
                let mut entries = vec![(at.to(parameter), keys)];
                entries.extend(self.types.env(env).iter().copied());
                let env = self.types.add_env(entries);
                self.substitute(template, env)
            }
            Data::Tuple(_) | Data::String | Data::Text(_) => self.element_of(object),
            _ => Ty::UNKNOWN,
        }
    }

    /// `C extends E ? A : B`. Returns `None` if it depends on type parameters.
    fn conditional(&mut self, at: At, env: Env) -> Option<Ty> {
        let Type::Conditional {
            check,
            extends,
            yes,
            no,
            inferred,
        } = self.type_node(at)
        else {
            return None;
        };
        let own = self.type_at(at.to(*check));
        let checked = self.substitute(own, env);
        // The keys of `A<T>` are known without `T`.
        let checked = self.flat(checked);
        if self.types.is_open(checked) {
            return None;
        }
        let branch = |this: &mut Self, node: u32, entries: Vec<(At, Ty)>| {
            let ty = this.type_at(at.to(node));
            let mut all = entries;
            all.extend(this.types.env(env).iter().copied());
            let env = this.types.add_env(all);
            this.substitute(ty, env)
        };
        // A type parameter goes over all parts of a union.
        if let Data::Parameter(parameter) = *self.types.data(own) {
            match self.types.data(checked).clone() {
                Data::Never => return Some(Ty::NEVER),
                Data::Union(parts) => {
                    let mut all = Vec::with_capacity(parts.len());
                    for part in parts.iter() {
                        if !self.spend(1) {
                            return Some(Ty::UNKNOWN);
                        }
                        let mut entries = vec![(parameter, *part)];
                        entries.extend(self.types.env(env).iter().copied());
                        let env = self.types.add_env(entries);
                        let one = self.deeper(None, |this| this.conditional(at, env));
                        all.push(one.unwrap_or(Ty::UNKNOWN));
                    }
                    return Some(self.union(all));
                }
                _ => {}
            }
        }
        let extended = self.type_at(at.to(*extends));
        let extended = self.substitute(extended, env);
        let parameters = inferred.iter().map(|number| at.to(*number));
        let parameters = parameters.collect::<Vec<_>>();
        let entries = self.infer_from(&parameters, extended, checked);
        let fits = self.condition(at, env);
        let is_never = |this: &Self, node: u32| {
            matches!(this.type_node(at.to(node)), Type::Keyword(Keyword::Never))
        };
        let fits = match fits {
            // The code uses the result, so it is not `never`.
            None if is_never(self, *no) => Some(true),
            None if is_never(self, *yes) => Some(false),
            fits => fits,
        };
        Some(match fits {
            Some(true) => branch(self, *yes, entries),
            Some(false) => branch(self, *no, Vec::new()),
            None => {
                let first = branch(self, *yes, entries);
                let second = branch(self, *no, Vec::new());
                if first == second { first } else { Ty::UNKNOWN }
            }
        })
    }

    /// Whether the first type in a conditional type extends the second. `None` if that is not
    /// certain.
    pub(crate) fn condition(&mut self, at: At, env: Env) -> Option<bool> {
        let Type::Conditional { check, extends, .. } = *self.type_node(at) else {
            return None;
        };
        let checked = self.type_at(at.to(check));
        let checked = self.substitute(checked, env);
        let extended = self.type_at(at.to(extends));
        let extended = self.substitute(extended, env);
        self.is_assignable(checked, extended)
    }

    /// What a type that depends on type parameters can be at most.
    pub(crate) fn bound_of_node(&mut self, at: At, env: Env) -> Ty {
        match self.type_node(at) {
            Type::KeyOf(_) => Ty::STRING,
            Type::Access { object, index } => {
                let object = self.type_at(at.to(*object));
                let object = self.substitute(object, env);
                let object = self.at_most(object);
                let index = self.type_at(at.to(*index));
                let index = self.substitute(index, env);
                let index = self.at_most(index);
                self.access(object, index)
            }
            _ => Ty::UNKNOWN,
        }
    }

    /// The bound of a type parameter, or the type itself.
    pub(crate) fn at_most(&mut self, ty: Ty) -> Ty {
        let ty = self.expand(ty);
        match *self.types.data(ty) {
            Data::Parameter(at) => {
                let bound = self.bound_of(at);
                self.deeper(Ty::UNKNOWN, |this| this.at_most(bound))
            }
            Data::Node(at, env) if !matches!(self.type_node(at), Type::Mapped { .. }) => {
                self.deeper(Ty::UNKNOWN, |this| this.bound_of_node(at, env))
            }
            _ => ty,
        }
    }

    // Elements and promises.

    /// The type arguments of a class or interface that a type is or extends.
    pub(crate) fn as_instance(&mut self, ty: Ty, wanted: Sym) -> Option<Rc<[Ty]>> {
        let ty = self.expand(ty);
        self.once(
            |this| &mut this.inferred.instances,
            (ty, wanted),
            None,
            |this| this.deeper(None, |this| this.find_instance(ty, wanted)),
        )
    }

    fn find_instance(&mut self, ty: Ty, wanted: Sym) -> Option<Rc<[Ty]>> {
        match self.types.data(ty).clone() {
            Data::Named(sym, arguments) if sym == wanted => Some(arguments),
            Data::Named(sym, arguments) => {
                for base in self.bases(sym).iter() {
                    if !self.spend(1) {
                        return None;
                    }
                    let base = self.with_arguments(*base, sym, &arguments, ty);
                    let found = self.as_instance(base, wanted);
                    if found.is_some() {
                        return found;
                    }
                }
                None
            }
            Data::Intersection(parts) => {
                let mut found: Option<Rc<[Ty]>> = None;
                for part in parts.iter() {
                    let Some(own) = self.as_instance(*part, wanted) else {
                        continue;
                    };
                    found = Some(match found {
                        Some(other) if other != own => {
                            let both = other.iter().zip(own.iter());
                            let both = both.map(|(one, two)| self.intersection(vec![*one, *two]));
                            both.collect()
                        }
                        _ => own,
                    });
                }
                found
            }
            Data::Parameter(at) => {
                let bound = self.bound_of(at);
                self.as_instance(bound, wanted)
            }
            _ => None,
        }
    }

    /// What is in an array, or what a loop with `of` gets.
    pub(crate) fn element_of(&mut self, ty: Ty) -> Ty {
        let ty = self.expand(ty);
        match self.types.data(ty).clone() {
            Data::Any => Ty::ANY,
            Data::String | Data::Text(_) => Ty::STRING,
            Data::Tuple(parts) => {
                let parts = parts.iter().map(|(ty, _)| *ty).collect();
                self.union(parts)
            }
            Data::Union(parts) => {
                let parts = parts
                    .iter()
                    .filter(|part| !matches!(**part, Ty::UNDEFINED | Ty::NULL));
                let parts = parts.copied().collect::<Vec<_>>();
                let parts = parts
                    .into_iter()
                    .map(|part| self.deeper(Ty::UNKNOWN, |this| this.element_of(part)));
                let parts = parts.collect();
                self.union(parts)
            }
            Data::Choice(parts) => self.each(&parts, |this, part| this.element_of(part)),
            Data::Members(..) | Data::Node(..) => self.indexed(ty, Index::Number),
            Data::Parameter(at) => {
                let bound = self.bound_of(at);
                self.deeper(Ty::UNKNOWN, |this| this.element_of(bound))
            }
            Data::Named(..) | Data::Intersection(_) => {
                for name in [WORDS.readonly_array, WORDS.array, WORDS.iterable] {
                    if let Some(sym) = self.global(name)
                        && let Some(arguments) = self.as_instance(ty, sym)
                    {
                        return arguments.first().copied().unwrap_or(Ty::UNKNOWN);
                    }
                }
                self.deeper(Ty::UNKNOWN, |this| {
                    let iterator = this.called_property(ty, WORDS.iterator);
                    if iterator == Ty::UNKNOWN {
                        // Something like an array has an index signature.
                        return this.indexed(ty, Index::Number);
                    }
                    let own = this.global(WORDS.iterable);
                    if let Some(sym) = own
                        && let Some(arguments) = this.as_instance(iterator, sym)
                    {
                        return arguments.first().copied().unwrap_or(Ty::UNKNOWN);
                    }
                    let next = this.called_property(iterator, WORDS.next);
                    this.property_type(next, WORDS.value)
                })
            }
            _ => Ty::UNKNOWN,
        }
    }

    /// What a loop with `for await` gets.
    fn async_element_of(&mut self, ty: Ty) -> Ty {
        let ty = self.expand(ty);
        if let Some(sym) = self.global(WORDS.async_iterable)
            && let Some(arguments) = self.as_instance(ty, sym)
        {
            return arguments.first().copied().unwrap_or(Ty::UNKNOWN);
        }
        if let Lookup::Found(member) = self.property(ty, WORDS.async_iterator) {
            let function = self.type_of_member(&member);
            let iterator = self.called(function);
            if let Some(sym) = self.global(WORDS.async_iterable)
                && let Some(arguments) = self.as_instance(iterator, sym)
            {
                return arguments.first().copied().unwrap_or(Ty::UNKNOWN);
            }
            let next = self.called_property(iterator, WORDS.next);
            let next = self.awaited(next);
            return self.property_type(next, WORDS.value);
        }
        let element = self.element_of(ty);
        self.awaited(element)
    }

    /// What a function without arguments returns.
    fn called(&mut self, function: Ty) -> Ty {
        let signatures = self.signatures(function, false);
        let mut fitting = signatures.iter();
        let fitting = fitting.find(|signature| self.needed_arguments(signature) == 0);
        match fitting.or(signatures.first()) {
            Some(signature) => self.result_with(signature, &[]),
            None if function == Ty::OUTSIDE => Ty::OUTSIDE,
            None => Ty::UNKNOWN,
        }
    }

    fn called_property(&mut self, ty: Ty, name: Name) -> Ty {
        let function = self.property_type(ty, name);
        self.called(function)
    }

    /// What `await` gives.
    pub(crate) fn awaited(&mut self, ty: Ty) -> Ty {
        let ty = self.expand(ty);
        match self.types.data(ty).clone() {
            Data::Union(parts) => {
                let parts = parts
                    .iter()
                    .map(|part| self.deeper(Ty::UNKNOWN, |this| this.awaited(*part)));
                let parts = parts.collect();
                self.union(parts)
            }
            Data::Choice(parts) => self.each(&parts, Self::awaited),
            Data::Named(..) | Data::Intersection(_) => {
                for name in [WORDS.promise, WORDS.promise_like] {
                    if let Some(sym) = self.global(name)
                        && let Some(arguments) = self.as_instance(ty, sym)
                    {
                        let inner = arguments.first().copied().unwrap_or(Ty::UNKNOWN);
                        return self.deeper(Ty::UNKNOWN, |this| this.awaited(inner));
                    }
                }
                // Something with an own `then`.
                match self.property(ty, WORDS.then) {
                    Lookup::No => ty,
                    Lookup::Outside | Lookup::Unknown => ty,
                    Lookup::Found(member) => {
                        let then = self.type_of_member(&member);
                        let mut results = Vec::new();
                        let signatures = self.signatures(then, false);
                        for signature in signatures.iter() {
                            let callback = self.parameter_type(signature, 0);
                            for signature in self.signatures(callback, false).iter() {
                                results.push(self.parameter_type(signature, 0));
                            }
                        }
                        match results.is_empty() {
                            true if signatures.is_empty() => ty,
                            true => Ty::UNKNOWN,
                            false => self.union(results),
                        }
                    }
                }
            }
            _ => ty,
        }
    }

    pub(crate) fn promise_of(&mut self, ty: Ty) -> Ty {
        self.library_type(WORDS.promise, &[ty])
    }

    /// Without `null` and `undefined`.
    pub(crate) fn non_null(&mut self, ty: Ty) -> Ty {
        let ty = self.expand(ty);
        match self.types.data(ty).clone() {
            Data::Union(parts) => {
                let parts = parts
                    .iter()
                    .filter(|part| !matches!(**part, Ty::UNDEFINED | Ty::NULL | Ty::VOID));
                let parts = parts.copied().collect();
                self.union(parts)
            }
            Data::Choice(parts) => self.each(&parts, Self::non_null),
            _ => ty,
        }
    }

    /// Does something with every type that is possible.
    fn each(&mut self, parts: &[Ty], mut change: impl FnMut(&mut Self, Ty) -> Ty) -> Ty {
        let mut all = Vec::with_capacity(parts.len());
        for part in parts {
            all.push(self.deeper(Ty::UNKNOWN, |this| change(this, *part)));
        }
        self.choice(all)
    }

    // Declarations.

    pub(crate) fn type_of_meant(&mut self, meant: Meant) -> Ty {
        match meant {
            Meant::Symbol(sym) => self.type_of_symbol(sym),
            Meant::Module(space) => self.types.add(Data::Module(space)),
            Meant::Outside => Ty::OUTSIDE,
            Meant::Unknown => Ty::UNKNOWN,
        }
    }

    pub(crate) fn type_of_symbol(&mut self, sym: Sym) -> Ty {
        let decls = self.decls(sym);
        self.type_of_decls(&decls)
    }

    /// The type of something with several declarations.
    pub(crate) fn type_of_decls(&mut self, decls: &[At]) -> Ty {
        if !self.spend(decls.len()) {
            return Ty::UNKNOWN;
        }
        let kinds = |this: &Self, wanted: &[DeclKind]| {
            let mut all = decls.iter().copied();
            all.find(|at| wanted.contains(&this.decl(*at).kind))
        };
        if let Some(value) = kinds(
            self,
            &[
                DeclKind::Variable,
                DeclKind::Parameter,
                DeclKind::Property,
                DeclKind::Getter,
                DeclKind::ExportedValue,
                DeclKind::EnumMember,
            ],
        ) {
            return self.type_of_decl(value);
        }
        if let Some(own) = kinds(
            self,
            &[DeclKind::Class, DeclKind::Enum, DeclKind::Namespace],
        ) {
            let sym = self.symbol_of(own);
            return self.types.add(Data::Value(sym));
        }
        let functions = decls.iter().copied().filter(|at| {
            let kind = self.decl(*at).kind;
            matches!(kind, DeclKind::Function | DeclKind::Method)
        });
        let functions = functions.collect::<Vec<_>>();
        if !functions.is_empty() {
            return self.function(&functions, Env::EMPTY);
        }
        match kinds(self, &[DeclKind::Setter]) {
            Some(setter) => self.type_of_decl(setter),
            None => Ty::UNKNOWN,
        }
    }

    pub(crate) fn type_of_decl(&mut self, at: At) -> Ty {
        self.type_once(
            |this| &mut this.inferred.decls,
            at,
            |this| this.find_type_of_decl(at),
        )
    }

    fn find_type_of_decl(&mut self, at: At) -> Ty {
        let decl = self.decl(at);
        match decl.kind {
            DeclKind::Variable | DeclKind::Property if self.is_unique_symbol(at) => {
                self.types.add(Data::Unique(at))
            }
            DeclKind::Variable | DeclKind::ExportedValue => {
                if decl.ty != NONE {
                    return self.type_at(at.to(decl.ty));
                }
                if self.is_library(at) {
                    return Ty::OUTSIDE;
                }
                if decl.value != NONE && !decl.results.is_empty() {
                    // A list that was empty at first.
                    let results = self.values_given(at);
                    let code = decl.results.iter().map(|result| at.to(*result));
                    let element = self.reduced(results, code.collect());
                    return self.array_of(element);
                }
                if decl.value != NONE {
                    if self.is_empty_list(at.to(decl.value)) {
                        // It gets its type from something that is not understood.
                        return self.array_of(Ty::UNKNOWN);
                    }
                    let ty = self.type_of(at.to(decl.value));
                    // What a `const` stands for can never be something else.
                    return match decl.has(flags::CONST) {
                        true => ty,
                        false => self.widen(ty),
                    };
                }
                if decl.results.is_empty() {
                    return if decl.has(flags::AMBIENT) {
                        Ty::ANY
                    } else {
                        Ty::UNKNOWN
                    };
                }
                let results = self.values_given(at);
                self.union(results)
            }
            DeclKind::Parameter => self.type_of_parameter(at),
            DeclKind::Property => {
                if decl.ty != NONE {
                    return self.type_at(at.to(decl.ty));
                }
                if decl.value == NONE {
                    // A signature without a type is `any`. The constructor of a class can say
                    // more, but not in a way that others see.
                    return Ty::UNKNOWN;
                }
                let ty = self.type_of(at.to(decl.value));
                let is_in_class = self
                    .parent(at)
                    .is_some_and(|parent| self.decl(parent).kind == DeclKind::Class);
                match is_in_class && !decl.has(flags::CONST) {
                    true => self.widen(ty),
                    false => ty,
                }
            }
            DeclKind::Getter => self.result_of(at),
            DeclKind::Setter => match decl.members.first() {
                Some(parameter) => self.type_of_decl(at.to(*parameter)),
                None => Ty::UNKNOWN,
            },
            DeclKind::IndexSignature => match some(decl.ty) {
                Some(ty) => self.type_at(at.to(ty)),
                None => Ty::ANY,
            },
            DeclKind::EnumMember => self.types.add(Data::EnumMember(at)),
            DeclKind::Class | DeclKind::Enum | DeclKind::Namespace => {
                let sym = self.symbol_of(at);
                self.types.add(Data::Value(sym))
            }
            DeclKind::Object | DeclKind::ObjectType => self.members_of(at, Env::EMPTY),
            kind if kind.is_function() => self.function(&[at], Env::EMPTY),
            _ => Ty::UNKNOWN,
        }
    }

    /// Whether an expression is `[]`.
    pub(crate) fn is_empty_list(&self, at: At) -> bool {
        matches!(self.expr_node(at), Expr::Array { elements, .. } if elements.is_empty())
    }

    /// The types of what a variable gets behind its declaration.
    fn values_given(&mut self, at: At) -> Vec<Ty> {
        let results = self.decl(at).results.iter().map(|result| {
            let ty = self.type_of(at.to(*result));
            self.widen(ty)
        });
        results.collect()
    }

    /// `const a: unique symbol` or `const a = Symbol()`.
    fn is_unique_symbol(&self, at: At) -> bool {
        let decl = self.decl(at);
        if decl.ty != NONE {
            let ty = self.type_node(at.to(decl.ty));
            return matches!(ty, Type::Keyword(Keyword::UniqueSymbol));
        }
        decl.has(flags::CONST)
            && matches!(
                self.expr_node(at.to(decl.value)),
                Expr::Call { callee, .. } if matches!(
                    self.expr_node(at.to(*callee)),
                    Expr::Name { binding, .. }
                        if binding.name == WORDS.symbol && binding.local == NONE
                )
            )
    }

    fn type_of_parameter(&mut self, at: At) -> Ty {
        let decl = self.decl(at);
        if decl.ty != NONE {
            return self.type_at(at.to(decl.ty));
        }
        let context = self.parameter_from_context(at);
        if context != Ty::UNKNOWN {
            return context;
        }
        if decl.value != NONE {
            let ty = self.type_of(at.to(decl.value));
            return self.widen(ty);
        }
        Ty::UNKNOWN
    }

    /// The type that the place of a function gives its parameter.
    fn parameter_from_context(&mut self, at: At) -> Ty {
        let decl = self.decl(at);
        // A property that a parameter declares has the class around it, not the constructor.
        let Some(function) = self
            .parent(at)
            .filter(|_| !decl.has(flags::PARAMETER_PROPERTY))
        else {
            return Ty::UNKNOWN;
        };
        let around = self.decl(function);
        if around.kind == DeclKind::Setter {
            let Some(class) = self.parent(function) else {
                return Ty::UNKNOWN;
            };
            let shape = self.shape(class);
            let mut same = shape.instance.get(&around.name).into_iter().flatten();
            let getter = same.find(|other| self.decl(**other).kind == DeclKind::Getter);
            return getter.map_or(Ty::UNKNOWN, |getter| self.result_of(*getter));
        }
        let is_this = |this: &Self, number: u32| this.decl(function.to(number)).name == WORDS.this;
        let own = around.members.iter().copied();
        let own = own.filter(|number| !is_this(self, *number));
        let Some(index) = own.clone().position(|number| number == at.index) else {
            return Ty::UNKNOWN;
        };
        let is_rest = decl.has(flags::REST);
        self.told_by_context(function, |this, signature| match is_rest {
            true => this.rest_type(signature, index),
            false => this.parameter_type(signature, index),
        })
    }

    /// Something that the place of a function says about it.
    fn told_by_context(
        &mut self,
        function: At,
        mut find: impl FnMut(&mut Self, &Signature) -> Ty,
    ) -> Ty {
        let signatures = self.signatures_from_context(function);
        let mut possible = Vec::with_capacity(signatures.len());
        for all in &signatures {
            let types = all.iter().map(|signature| find(self, signature));
            let types = types.collect::<Vec<_>>();
            possible.push(match types.contains(&Ty::UNKNOWN) {
                true => Ty::UNKNOWN,
                false => self.union(types),
            });
        }
        self.choice(possible)
    }

    /// Whether an object is the result of a function, and one of the types that are expected for that
    /// function is not known.
    pub(crate) fn is_result_for_unknown(&mut self, context: At) -> bool {
        let mut context = context;
        if let Context::Object { context: outer, .. } = *self.context_node(context) {
            context = context.to(outer);
        }
        let Context::Result(function) = *self.context_node(context) else {
            return false;
        };
        let decl = self.decl(context.to(function));
        if decl.ty != NONE || decl.context == NONE {
            return false;
        }
        let ty = self.context_type(context.to(decl.context));
        let ty = self.expand(ty);
        match self.types.data(ty) {
            Data::Union(parts) => self.spend(parts.len() / 4) && parts.contains(&Ty::UNKNOWN),
            _ => false,
        }
    }

    /// The type that the place of a function gives to what `this` is in it.
    fn this_from_context(&mut self, function: At) -> Ty {
        self.told_by_context(function, Self::this_type)
    }

    // What functions return.

    /// What a function returns, with its type parameters in it.
    pub(crate) fn result_of(&mut self, at: At) -> Ty {
        self.type_once(
            |this| &mut this.inferred.results,
            at,
            |this| this.find_result(at),
        )
    }

    fn find_result(&mut self, at: At) -> Ty {
        let decl = self.decl(at);
        if decl.ty != NONE {
            return self.type_at(at.to(decl.ty));
        }
        if !decl.has(flags::HAS_BODY) {
            return Ty::ANY;
        }
        if decl.has(flags::BROKEN) {
            self.cut();
            return Ty::UNKNOWN;
        }
        let is_async = decl.has(flags::ASYNC);
        if decl.has(flags::GENERATOR) {
            let parts = decl.yields.iter().map(|value| {
                let ty = self.type_of(at.to(*value));
                self.widen(ty)
            });
            let parts = parts.collect();
            let element = self.union(parts);
            let name = if is_async {
                WORDS.async_generator
            } else {
                WORDS.generator
            };
            return self.library_type(name, &[element]);
        }
        let results = decl.results.iter().map(|result| {
            let ty = self.type_of(at.to(*result));
            match is_async {
                true => self.awaited(ty),
                false => ty,
            }
        });
        let results = results.collect::<Vec<_>>();
        let is_in_object = || {
            decl.kind == DeclKind::Method && self.decl(at.to(decl.parent)).kind == DeclKind::Object
        };
        let result = match results.is_empty() {
            // Declarations and the methods of classes have to say it.
            true if !decl.has(flags::ENDS) && (decl.has(flags::EXPRESSION) || is_in_object()) => {
                Ty::NEVER
            }
            true => Ty::VOID,
            // Literals stay as they are, which only makes the type more precise.
            false => {
                let code = decl.results.iter().map(|result| at.to(*result));
                self.reduced(results, code.collect())
            }
        };
        if is_async {
            self.promise_of(result)
        } else {
            result
        }
    }

    // Expressions.

    pub(crate) fn type_of(&mut self, at: At) -> Ty {
        self.type_once(
            |this| &mut this.inferred.exprs,
            at,
            |this| this.find_type_of(at),
        )
    }

    /// The type of the instance or class that `this` is in a member of a class, or in a function.
    fn type_of_this(&mut self, owner: At) -> Ty {
        let mut at = owner;
        while at.index != NONE && self.spend(1) {
            let decl = self.decl(at);
            match decl.kind {
                DeclKind::Class => {
                    // A static block.
                    let sym = self.symbol_of(at);
                    return self.types.add(Data::Value(sym));
                }
                kind if kind.is_function() || kind == DeclKind::Property => {
                    let own = decl.members.first().map(|number| at.to(*number));
                    if let Some(own) = own.filter(|own| self.decl(*own).name == WORDS.this) {
                        return self.type_of_decl(own);
                    }
                    let Some(parent) = self.parent(at) else {
                        return self.this_from_context(at);
                    };
                    let around = self.decl(parent);
                    return match around.kind {
                        DeclKind::Class if decl.kind != DeclKind::Function => {
                            if decl.has(flags::STATIC) {
                                let sym = self.symbol_of(parent);
                                self.types.add(Data::Value(sym))
                            } else {
                                self.parameter(parent)
                            }
                        }
                        DeclKind::Object if decl.kind != DeclKind::Function => {
                            self.this_in_object(parent)
                        }
                        // `a: function () {}` in an object.
                        DeclKind::Property => {
                            let from_context = self.this_from_context(at);
                            let object = self.parent(parent);
                            let object =
                                object.filter(|object| self.decl(*object).kind == DeclKind::Object);
                            match object {
                                Some(object) if from_context == Ty::UNKNOWN => {
                                    self.this_in_object(object)
                                }
                                _ => from_context,
                            }
                        }
                        _ => self.this_from_context(at),
                    };
                }
                _ => match self.parent(at) {
                    Some(parent) => at = parent,
                    None => return Ty::UNKNOWN,
                },
            }
        }
        Ty::UNKNOWN
    }

    /// What `this` is in the methods of an object.
    fn this_in_object(&mut self, object: At) -> Ty {
        // The nearest `ThisType` around it counts, and without one the type that is expected.
        let mut expected = Ty::UNKNOWN;
        let mut next = Some(object);
        while let Some(at) = next {
            let context = self.decl(at).context;
            if context != NONE {
                let context = self.context_type(at.to(context));
                let this = self.this_in(context);
                if this != Ty::UNKNOWN {
                    return this;
                }
                let context = self.non_null(context);
                let context = self.at_most(context);
                if matches!(context, Ty::UNKNOWN | Ty::OUTSIDE) {
                    return Ty::UNKNOWN;
                }
                if at == object {
                    expected = context;
                }
            }
            next = self.parent(at);
            if let Some(property) = next
                && self.decl(property).kind == DeclKind::Property
            {
                next = self.parent(property);
            }
            next = next.filter(|at| self.spend(1) && self.decl(*at).kind == DeclKind::Object);
        }
        match self.types.data(expected) {
            Data::Named(..)
            | Data::Members(..)
            | Data::Node(..)
            | Data::Intersection(_)
            | Data::Union(_) => expected,
            _ => self.members_of(object, Env::EMPTY),
        }
    }

    /// `T` for a type with `ThisType<T>` in it.
    fn this_in(&mut self, ty: Ty) -> Ty {
        let ty = self.expand(ty);
        match self.types.data(ty).clone() {
            Data::Named(sym, arguments) => {
                let first = self.decls(sym)[0];
                let is_marker = self.is_library(first) && self.decl(first).name == WORDS.this_type;
                match arguments.first() {
                    Some(ty) if is_marker => *ty,
                    _ => Ty::UNKNOWN,
                }
            }
            Data::Intersection(parts) => {
                let mut found = Ty::UNKNOWN;
                for part in parts.iter() {
                    let this = self.deeper(Ty::UNKNOWN, |this| this.this_in(*part));
                    if found != Ty::UNKNOWN && !matches!(this, Ty::UNKNOWN) && this != found {
                        return Ty::UNKNOWN;
                    }
                    if this != Ty::UNKNOWN {
                        found = this;
                    }
                }
                found
            }
            _ => Ty::UNKNOWN,
        }
    }

    /// The class around a member, and whether the member is static.
    pub(crate) fn class_around(&self, owner: At) -> Option<(At, bool)> {
        let mut at = owner;
        let mut is_static = false;
        while at.index != NONE && self.spend(1) {
            let decl = self.decl(at);
            if decl.kind == DeclKind::Class {
                return Some((at, is_static || at == owner));
            }
            is_static = decl.has(flags::STATIC);
            at = self.parent(at)?;
        }
        None
    }

    fn find_type_of(&mut self, at: At) -> Ty {
        match self.expr_node(at) {
            Expr::Lost => {
                self.cut();
                Ty::UNKNOWN
            }
            Expr::Unknown | Expr::Spread(_) => Ty::UNKNOWN,
            Expr::Keyword(keyword) => keyword_type(*keyword),
            Expr::Text(text) => self.types.add(Data::Text(*text)),
            Expr::Number(text) => self.types.add(Data::Digits(*text)),
            Expr::Name { flow, .. }
            | Expr::This { flow, .. }
            | Expr::Member { flow, .. }
            | Expr::Element { flow, .. } => {
                let declared = self.declared_type(at);
                self.narrowed(at, declared, at.to(*flow))
            }
            Expr::Super(owner) => {
                let Some((class, is_static)) = self.class_around(at.to(*owner)) else {
                    return Ty::UNKNOWN;
                };
                let decl = self.decl(class);
                if is_static {
                    return self.type_of(class.to(decl.value));
                }
                let sym = self.symbol_of(class);
                let bases = self.bases(sym);
                bases.first().copied().unwrap_or(Ty::UNKNOWN)
            }
            Expr::Call { .. } | Expr::New { .. } => self.call_result(at),
            Expr::Jsx { .. } => self.jsx_type(WORDS.element),
            Expr::Declared(decl) => self.type_of_decl(at.to(*decl)),
            Expr::Array { elements, is_const } => {
                let mut parts = Vec::new();
                for element in elements {
                    if !self.spend(1) {
                        return Ty::UNKNOWN;
                    }
                    match self.expr_node(at.to(*element)) {
                        Expr::Spread(inner) => {
                            let ty = self.type_of(at.to(*inner));
                            match is_const {
                                true => self.add_part(ty, true, &mut parts),
                                false => parts.push((self.element_of(ty), true)),
                            }
                        }
                        _ => {
                            let ty = self.type_of(at.to(*element));
                            parts.push((ty, false));
                        }
                    }
                }
                if *is_const {
                    return self.tuple(parts);
                }
                let parts = parts.into_iter().map(|(ty, _)| self.widen(ty));
                let parts = parts.collect::<Vec<_>>();
                let element = match parts.is_empty() {
                    true => Ty::NEVER,
                    false => {
                        let code = elements.iter().map(|element| at.to(*element));
                        self.reduced(parts, code.collect())
                    }
                };
                self.array_of(element)
            }
            Expr::Typed(ty) => self.type_at(at.to(*ty)),
            Expr::Same(inner) => self.type_of(at.to(*inner)),
            Expr::NonNull(inner) => {
                let ty = self.type_of(at.to(*inner));
                match self.non_null(ty) {
                    // Whoever writes this knows more than the conditions say.
                    Ty::NEVER | Ty::UNDEFINED | Ty::NULL | Ty::VOID => {
                        let ty = self.declared_type(at.to(*inner));
                        self.non_null(ty)
                    }
                    ty => ty,
                }
            }
            Expr::Instantiated {
                function,
                arguments,
            } => {
                let function = self.type_of(at.to(*function));
                let arguments = self.types_at(at, arguments);
                self.instantiated(function, &arguments)
            }
            Expr::Await(inner) => {
                let ty = self.type_of(at.to(*inner));
                self.awaited(ty)
            }
            Expr::Not(_) | Expr::Equals { .. } | Expr::InstanceOf { .. } | Expr::In { .. } => {
                Ty::BOOLEAN
            }
            Expr::TypeOf(_) => Ty::STRING,
            Expr::And { left, right } => {
                let left = self.type_of(at.to(*left));
                let right = self.type_of(at.to(*right));
                let falsy = self.falsy_part(left);
                self.union(vec![right, falsy])
            }
            Expr::Or { left, right } => {
                let left = self.type_of(at.to(*left));
                let left = self.non_null(left);
                let right = at.to(*right);
                let types = vec![left, self.type_of(right)];
                // An object on the left is never replaced by what stands on the right.
                self.reduced(types, vec![right])
            }
            Expr::Choice { yes, no, .. } => {
                let code = vec![at.to(*yes), at.to(*no)];
                let types = code.iter().map(|expr| self.type_of(*expr)).collect();
                self.reduced(types, code)
            }
            Expr::Plus { left, right } => {
                let left = self.type_of(at.to(*left));
                let left = self.widen(left);
                let right = self.type_of(at.to(*right));
                let right = self.widen(right);
                match (left, right) {
                    (Ty::NUMBER, Ty::NUMBER) => Ty::NUMBER,
                    (Ty::STRING, _) | (_, Ty::STRING) => Ty::STRING,
                    _ => Ty::ANY,
                }
            }
            Expr::Import(specifier) => {
                let module = self.target_in(at.unit, *specifier);
                let module = self.type_of_meant(module);
                self.promise_of(module)
            }
            Expr::Parameter(decl) => self.type_of_decl(at.to(*decl)),
            Expr::Picked {
                source,
                name,
                default,
            } => {
                let source = self.type_of(at.to(*source));
                let receiver = self.expand(source);
                let ty = self.read_property(source, *name, receiver);
                self.with_default(ty, at.to(*default))
            }
            Expr::Indexed {
                source,
                index,
                default,
            } => {
                let source = at.to(*source);
                let ty = match self.element_in(source, *index) {
                    Some(element) => self.type_of(element),
                    None => {
                        let source = self.type_of(source);
                        self.element_at(source, *index)
                    }
                };
                self.with_default(ty, at.to(*default))
            }
            // Members that were taken before are not asked for in code that compiles.
            Expr::Rest { source, .. } => self.type_of(at.to(*source)),
            Expr::RestElements(source) => {
                let source = self.type_of(at.to(*source));
                let element = self.element_of(source);
                self.array_of(element)
            }
            Expr::Iterated { over, is_async } => {
                let over = self.type_of(at.to(*over));
                match is_async {
                    true => self.async_element_of(over),
                    false => self.element_of(over),
                }
            }
        }
    }

    /// The element of an array in the code, if it is certain which one it is.
    fn element_in(&self, array: At, index: u32) -> Option<At> {
        let Expr::Array { elements, .. } = self.expr_node(array) else {
            return None;
        };
        let before = elements.get(..=index as usize)?;
        _ = self.spend(before.len());
        let mut before = before.iter().map(|element| array.to(*element));
        let is_moved = before.any(|element| matches!(self.expr_node(element), Expr::Spread(_)));
        (!is_moved).then(|| array.to(elements[index as usize]))
    }

    fn falsy_part(&mut self, ty: Ty) -> Ty {
        let ty = self.expand(ty);
        match self.types.data(ty).clone() {
            Data::Union(parts) => {
                let parts = parts.iter().filter(|part| {
                    matches!(**part, Ty::UNDEFINED | Ty::NULL | Ty::FALSE | Ty::UNKNOWN)
                });
                let parts = parts.copied().collect();
                self.union(parts)
            }
            Data::Undefined | Data::Null | Data::False => ty,
            Data::Boolean => Ty::FALSE,
            _ => Ty::NEVER,
        }
    }

    fn with_default(&mut self, ty: Ty, default: At) -> Ty {
        if default.index == NONE {
            return ty;
        }
        let ty = self.non_null(ty);
        let default = self.type_of(default);
        let default = self.widen(default);
        match ty {
            // The default alone would say too little.
            Ty::UNKNOWN => Ty::UNKNOWN,
            _ => self.merged(vec![ty, default]),
        }
    }

    pub(crate) fn element_at(&mut self, ty: Ty, index: u32) -> Ty {
        let ty = self.expand(ty);
        match self.types.data(ty).clone() {
            Data::Tuple(parts) => {
                _ = self.spend(parts.len().min(index as usize) / 4);
                for (number, (part, is_rest)) in parts.iter().enumerate() {
                    if *is_rest || number as u32 == index {
                        return *part;
                    }
                }
                Ty::UNDEFINED
            }
            Data::Union(parts) => {
                let parts = parts
                    .iter()
                    .filter(|part| !matches!(**part, Ty::UNDEFINED | Ty::NULL));
                let parts = parts.copied().collect::<Vec<_>>();
                let parts = parts
                    .into_iter()
                    .map(|part| self.deeper(Ty::UNKNOWN, |this| this.element_at(part, index)));
                let parts = parts.collect();
                self.union(parts)
            }
            Data::Choice(parts) => self.each(&parts, |this, part| this.element_at(part, index)),
            Data::Parameter(at) => {
                let bound = self.bound_of(at);
                self.deeper(Ty::UNKNOWN, |this| this.element_at(bound, index))
            }
            // A mapped tuple such as the one of `Promise.all`.
            Data::Node(..) => match self.property(ty, Name::of(&index.to_string())) {
                Lookup::Found(member) => self.type_of_member(&member),
                _ => self.element_of(ty),
            },
            _ => self.element_of(ty),
        }
    }

    /// The type of a name or member without what is known at its place.
    pub(crate) fn declared_type(&mut self, at: At) -> Ty {
        match self.expr_node(at) {
            Expr::Name { binding, .. } => {
                let meant = self.binding(at, binding, Meaning::VALUE);
                let ty = self.type_of_meant(meant);
                let is_optional = matches!(meant, Meant::Symbol(sym) if {
                    let decl = self.decl(self.decls(sym)[0]);
                    decl.kind == DeclKind::Parameter && decl.has(flags::OPTIONAL)
                });
                self.or_nothing(ty, is_optional)
            }
            Expr::This { owner, .. } => self.type_of_this(at.to(*owner)),
            Expr::Member {
                object,
                name,
                is_chain,
                ..
            } => {
                let object = at.to(*object);
                let ty = self.type_of(object);
                // `super` has the members of the base, but `this` stays the same in them.
                let receiver = match self.expr_node(object) {
                    Expr::Super(owner) => self.type_of_this(object.to(*owner)),
                    _ => self.expand(ty),
                };
                let found = self.read_property(ty, *name, receiver);
                let is_missing = *is_chain && self.can_be_nothing(ty);
                self.or_nothing(found, is_missing)
            }
            Expr::Element { object, index, .. } => {
                let object = self.type_of(at.to(*object));
                let object = self.non_null(object);
                let index = self.type_of(at.to(*index));
                let index = self.at_most(index);
                match index {
                    Ty::UNKNOWN | Ty::OUTSIDE | Ty::ANY => match self.element_of(object) {
                        Ty::UNKNOWN => self.indexed(object, Index::Either),
                        element => element,
                    },
                    index => self.access(object, index),
                }
            }
            Expr::Same(inner) | Expr::NonNull(inner) => {
                self.deeper(Ty::UNKNOWN, |this| this.declared_type(at.to(*inner)))
            }
            _ => self.type_of(at),
        }
    }

    /// The type of a member that is read, which can be missing.
    fn read_property(&mut self, ty: Ty, name: Name, receiver: Ty) -> Ty {
        let ty = self.expand(ty);
        match self.property_on(ty, name, receiver) {
            Lookup::Found(member) => {
                let ty = self.type_of_member(&member);
                self.or_nothing(ty, member.is_optional)
            }
            Lookup::Outside => self.type_in_outside(ty),
            Lookup::No | Lookup::Unknown => Ty::UNKNOWN,
        }
    }

    /// Adds `undefined` to the type of something that can be missing.
    pub(crate) fn or_nothing(&mut self, ty: Ty, can_miss: bool) -> Ty {
        match ty {
            Ty::UNKNOWN | Ty::OUTSIDE | Ty::ANY => ty,
            ty if can_miss => self.union(vec![ty, Ty::UNDEFINED]),
            ty => ty,
        }
    }

    pub(crate) fn can_be_nothing(&self, ty: Ty) -> bool {
        let is_nothing = |ty: Ty| matches!(ty, Ty::UNDEFINED | Ty::NULL);
        match self.types.data(ty) {
            Data::Union(parts) => parts.iter().any(|part| is_nothing(*part)),
            _ => is_nothing(ty),
        }
    }

    // What is expected at a place.

    pub(crate) fn context_type(&mut self, at: At) -> Ty {
        self.type_once(
            |this| &mut this.inferred.contexts,
            at,
            |this| this.find_context(at),
        )
    }

    fn find_context(&mut self, at: At) -> Ty {
        match self.context_node(at) {
            Context::Type(ty) => self.type_at(at.to(*ty)),
            Context::Argument { call, index } => self.argument_context(at.to(*call), *index),
            Context::Object { context, object } => {
                let context = self.context_type(at.to(*context));
                self.fitting(context, at.to(*object))
            }
            Context::Property { object, name } => match self.context_type(at.to(*object)) {
                Ty::TOP => Ty::TOP,
                object => self.property_type(object, *name),
            },
            Context::Element { array, index } => match self.context_type(at.to(*array)) {
                Ty::TOP => Ty::TOP,
                array => self.element_at(array, *index),
            },
            Context::Result(function) => {
                let function = at.to(*function);
                let decl = self.decl(function);
                let result = match some(decl.ty) {
                    Some(ty) => self.type_at(at.to(ty)),
                    None => self.told_by_context(function, |this, one| this.result_with(one, &[])),
                };
                match decl.has(flags::ASYNC) {
                    true => self.awaited(result),
                    false => result,
                }
            }
            Context::Target(expr) => self.declared_type(at.to(*expr)),
        }
    }

    /// The parts of a union that an object can be. `{ type: "a" }` is not `{ type: "b" }`. If that
    /// is not known for a part, it is one of these.
    pub(crate) fn fitting(&mut self, ty: Ty, object: At) -> Ty {
        let flat = self.flat(ty);
        let mut parts = match self.types.data(flat).clone() {
            Data::Union(parts) => parts.to_vec(),
            Data::Choice(parts) => {
                let parts = parts.iter();
                let parts =
                    parts.map(|part| self.deeper(Ty::UNKNOWN, |this| this.fitting(*part, object)));
                let parts = parts.collect();
                return self.choice(parts);
            }
            _ => return ty,
        };
        let count = parts.len();
        parts.retain(|part| !matches!(*part, Ty::NULL | Ty::UNDEFINED));
        if parts.is_empty() {
            return ty;
        }
        let mut is_sure = FxHashMap::default();
        for number in &self.decl(object).members {
            let member = object.to(*number);
            let decl = self.decl(member);
            if !self.spend(1) || parts.len() < 2 {
                break;
            }
            if decl.kind != DeclKind::Property || !decl.has(flags::NAMED) {
                continue;
            }
            let Some(value) = self.single_value(member.to(decl.value)) else {
                continue;
            };
            if !self.spend(parts.len()) || !self.tells_apart(flat, decl.name) {
                continue;
            }
            let mut kept = parts.clone();
            kept.retain(|part| match self.property(*part, decl.name) {
                Lookup::Found(wanted) => {
                    let value = self.if_given(value, wanted.is_optional);
                    let wanted = self.type_of_member(&wanted);
                    let fits = self.is_assignable(value, wanted);
                    let is_known = fits.is_some() || !self.is_telling(wanted);
                    *is_sure.entry(*part).or_insert(true) &= is_known;
                    fits != Some(false)
                }
                _ => true,
            });
            if !kept.is_empty() {
                parts = kept;
            }
        }
        let told = parts.iter().filter_map(|part| is_sure.get(part));
        let told = told.collect::<Vec<_>>();
        if told.len() > 1 && told.contains(&&false) {
            return self.choice(parts);
        }
        match parts.len() == count {
            true => ty,
            false => self.union(parts),
        }
    }

    /// The type of an expression if only one value has it, or if nobody knows the type.
    fn single_value(&mut self, at: At) -> Option<Ty> {
        let mut at = at;
        while let Expr::Same(inner) = self.expr_node(at)
            && self.spend(1)
        {
            at = at.to(*inner);
        }
        let can_be = matches!(
            self.expr_node(at),
            Expr::Text(_)
                | Expr::Number(_)
                | Expr::Keyword(_)
                | Expr::Name { .. }
                | Expr::Member { .. }
        );
        if !can_be {
            return None;
        }
        let ty = self.type_of(at);
        let ty = self.expand(ty);
        let is_single = matches!(
            self.types.data(ty),
            Data::Text(_)
                | Data::Digits(_)
                | Data::Unique(_)
                | Data::EnumMember(_)
                | Data::True
                | Data::False
                | Data::Null
                | Data::Undefined
                | Data::Unknown
        );
        is_single.then_some(ty)
    }

    /// A type in the namespace `JSX`.
    pub(crate) fn jsx_type(&mut self, name: Name) -> Ty {
        let namespace = self.jsx_namespace();
        if namespace == Meant::Unknown && !self.is_declared(WORDS.jsx) {
            return Ty::OUTSIDE;
        }
        match self.entity_member(namespace, name) {
            Meant::Symbol(sym) if self.decl_with(sym, Meaning::TYPE).is_some() => {
                let own = self.decl_with(sym, Meaning::TYPE);
                match own.map(|own| self.decl(own).kind) {
                    Some(DeclKind::Alias) => self.alias(sym, &[]),
                    _ => self.named(sym, &[]),
                }
            }
            Meant::Outside => Ty::OUTSIDE,
            _ => Ty::UNKNOWN,
        }
    }
}

fn keyword_type(keyword: Keyword) -> Ty {
    match keyword {
        Keyword::Any => Ty::ANY,
        Keyword::Unknown => Ty::TOP,
        Keyword::Never => Ty::NEVER,
        Keyword::Void => Ty::VOID,
        Keyword::Undefined => Ty::UNDEFINED,
        Keyword::Null => Ty::NULL,
        Keyword::String => Ty::STRING,
        Keyword::Number => Ty::NUMBER,
        Keyword::Boolean => Ty::BOOLEAN,
        Keyword::BigInt => Ty::BIGINT,
        Keyword::Symbol | Keyword::UniqueSymbol => Ty::SYMBOL,
        Keyword::Object => Ty::OBJECT,
        Keyword::True => Ty::TRUE,
        Keyword::False => Ty::FALSE,
    }
}
