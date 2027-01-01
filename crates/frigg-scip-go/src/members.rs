//! Go member promotion, method sets and interface matching across embedding paths.

use std::collections::hash_map::Entry;
use std::ops::ControlFlow;
use std::rc::Rc;

use frigg_scip::Key;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::{SmallVec, smallvec};

use crate::ast::Direction;
use crate::names::{Name, Word};
use crate::project::{self, Answer, Kind, Package, Picked, Question, TypeName};
use crate::resolver::{Resolver, Target};
use crate::types::{Form, Owner, Ty, Tys};

/// Work charged per visited embedding.
const LEVEL_WORK: usize = 30;

/// Work charged for retaining an implementation pair across indexes.
const PAIR_WORK: usize = 30;

/// Bound breadth and depth because each file repeats the embedding search.
const MAX_EMBEDDED: usize = 200;
const MAX_LEVELS: usize = 50;

const MAX_INTERFACES: usize = 200;

/// A promoted method can satisfy interfaces through many embedding types.
const MAX_FOR_METHOD: usize = 1_000;

impl Package {
    /// Standard library declarations use external targets, never project definitions.
    pub(crate) fn target(self, target: Target) -> Target {
        match (self.is_std, target) {
            (false, target) => target,
            (true, Target::Key(key)) => Target::Std(key),
            (true, _) => Target::Outside,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Found {
    Member {
        target: Target,
        ty: Ty,
        generic: Option<Owner>,
        is_method: bool,
    },
    Outside,
    /// Ambiguous or incomplete lookup, distinct from a known absence.
    Unclear,
    Missing,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SetMethod {
    target: Target,
    ty: Ty,
}

/// Unexported names include their declaring package in member identity.
pub(crate) type MemberName = (Name, Option<Key>);

fn member_name(name: Name, package: Package) -> MemberName {
    (name, (!name.is_exported()).then_some(package.key))
}

#[derive(Debug)]
pub(crate) struct OwnMethods {
    /// Ambiguous names retain a slot to prevent promotion from a deeper level.
    all: Vec<(MemberName, Option<SetMethod>)>,
    is_whole: bool,
}

#[derive(Debug, Default)]
pub(crate) struct MethodSet {
    methods: FxHashMap<MemberName, SetMethod>,
    /// Fields and ambiguous names also hide deeper methods of the same name.
    hidden: FxHashSet<MemberName>,
    /// Additional methods may be unknown.
    is_open: bool,
}

/// The flag marks multiple shortest embedding paths, which prevent unqualified promotion.
type Embedded = (Ty, bool);
type Embeddings = SmallVec<[Embedded; 4]>;

#[derive(Default)]
struct Level {
    found: SmallVec<[Found; 1]>,
    next: Embeddings,
    has_outside: bool,
    has_unknown: bool,
    is_elsewhere: bool,
}

/// Merge equal-depth paths, excluding types already seen at shallower depths.
fn once(level: Embeddings, seen: &mut FxHashMap<Ty, usize>) -> Embeddings {
    // Discovery numbers from this depth index `all`; older numbers hide the type.
    let first = seen.len();
    let mut all = Embeddings::new();
    for (ty, has_several) in level {
        match seen.entry(ty) {
            Entry::Vacant(entry) => {
                entry.insert(first + all.len());
                all.push((ty, has_several));
            }
            Entry::Occupied(entry) if *entry.get() >= first => all[*entry.get() - first].1 = true,
            Entry::Occupied(_) => {}
        }
    }
    all
}

#[derive(Debug, Default)]
pub(crate) struct Needed {
    interface: Option<Key>,
    is_std: bool,
    owner: Option<Owner>,
    /// Sorted by name. Incomplete method sets contribute no requirements.
    methods: Vec<(MemberName, SetMethod)>,
}

struct Candidate {
    pairs: Vec<(Target, Target)>,
    /// A missing embedding or an unknown signature component prevents proof.
    is_open: bool,
}

/// Implemented interfaces and pairs of concrete and required method keys.
#[derive(Debug, Default)]
pub(crate) struct Implements {
    pub interfaces: Vec<Key>,
    pub methods: Vec<(Key, Key)>,
    /// Interface and method targets that could have additional implementations.
    pub open: Vec<Key>,
}

impl Resolver<'_, '_> {
    /// Follows named types, substituting type arguments at each declaration.
    pub(crate) fn underlying(&mut self, mut ty: Ty) -> Ty {
        // Invalid declarations can form cycles.
        for _ in 0..50 {
            ty = match self.form(ty) {
                Form::Foreign(..) => return self.outside(ty),
                Form::Named(key, args) => {
                    let params = self.params_of(key);
                    let right = self.right_side(key);
                    self.replace(right, params, args)
                }
                Form::Local(number, args) => {
                    let local = &self.local_types[number as usize];
                    let (right, params) = (local.ty, local.params);
                    self.replace(right, params, args)
                }
                _ => return ty,
            };
            if !self.spend(1) {
                break;
            }
        }
        Ty::UNKNOWN
    }

    pub(crate) fn is_interface(&mut self, ty: Ty) -> bool {
        let under = self.underlying(ty);
        matches!(under, Ty::ANY | Ty::ERROR | Ty::COMPARABLE)
            || matches!(self.form(under), Form::Interface(..))
    }

    /// Type parameters use the shared underlying type of their constraint, if known.
    pub(crate) fn core(&mut self, ty: Ty) -> Ty {
        match self.form(ty) {
            Form::Param(owner, number) => self.nested(Ty::UNKNOWN, |this| {
                let constraint = this.constraint(owner, number);
                let core = this.core_of_constraint(constraint);
                core.map_or(Ty::UNKNOWN, |(_, ty)| this.underlying(ty))
            }),
            _ => self.underlying(ty),
        }
    }

    /// Common constraint type and whether `~` permits derived types.
    pub(crate) fn core_of_constraint(&mut self, constraint: Ty) -> Option<(bool, Ty)> {
        self.nested(None, |this| {
            let under = this.underlying(constraint);
            let Form::Interface(number, args) = this.form(under) else {
                return None;
            };
            let params = this.interface_info(number).params;
            for element in this.unions(number).iter() {
                let mut core: Option<(bool, Ty)> = None;
                let mut is_same = true;
                for (is_tilde, ty) in element {
                    let _ = this.spend(1);
                    let ty = this.replace(*ty, params, args);
                    if this.is_interface(ty) {
                        match this.core_of_constraint(ty) {
                            Some(inner) if core.is_none() => core = Some(inner),
                            _ => is_same = false,
                        }
                        continue;
                    }
                    match core {
                        None => core = Some((*is_tilde, ty)),
                        Some((_, other)) => {
                            let (one, other) = (this.underlying(ty), this.underlying(other));
                            is_same &= one == other;
                            core = Some((true, one));
                        }
                    }
                }
                if let Some(core) = core.filter(|_| is_same) {
                    return Some(core);
                }
            }
            None
        })
    }

    fn name_of(&self, key: Key) -> Option<(Package, Name)> {
        let declared = self.declared(key)?;
        Some((declared.package, declared.name))
    }

    fn is_visible(&self, name: Name, package: Package) -> bool {
        package == self.env.package || name.is_exported()
    }

    /// Breadth-first lookup requires a unique member at the shallowest matching depth.
    pub(crate) fn member(&mut self, ty: Ty, name: Name) -> Found {
        if name.is_blank() {
            return Found::Missing;
        }
        let mut level = smallvec![(self.behind_pointer(ty), false)];
        let mut seen = FxHashMap::default();
        let (mut has_outside, mut has_unknown) = (false, false);
        let mut is_elsewhere = false;
        let mut levels = 0;
        while !level.is_empty() {
            let mut found = SmallVec::<[Found; 1]>::new();
            let mut next = Embeddings::new();
            let is_too_much = levels > MAX_LEVELS || seen.len() + level.len() > MAX_EMBEDDED;
            if is_too_much || !self.spend(LEVEL_WORK * level.len()) {
                return Found::Unclear;
            }
            levels += 1;
            for (ty, has_several) in once(level, &mut seen) {
                let mut here = Level::default();
                self.members_here(ty, name, &mut here, 0);
                if has_several {
                    here.found.fill(Found::Unclear);
                    here.next.iter_mut().for_each(|next| next.1 = true);
                }
                // Unknown embeddings cannot hide a direct member or supply an unexported name.
                if here.found.is_empty() {
                    has_outside |= here.has_outside && name.is_exported();
                    has_unknown |= here.has_unknown;
                }
                is_elsewhere |= here.is_elsewhere;
                found.append(&mut here.found);
                next.append(&mut here.next);
            }
            match found[..] {
                // An unknown embedding at this depth or closer may compete for the name.
                [_, ..] if has_outside || has_unknown => return Found::Unclear,
                [found] => return found,
                [_, ..] => return Found::Unclear,
                [] => {}
            }
            level = next;
        }
        match (has_unknown || is_elsewhere, has_outside) {
            (true, _) => Found::Unclear,
            (_, true) => Found::Outside,
            _ => Found::Missing,
        }
    }

    fn behind_pointer(&mut self, ty: Ty) -> Ty {
        match self.form(ty) {
            Form::Pointer(inner) => inner,
            _ => ty,
        }
    }

    fn members_here(&mut self, ty: Ty, name: Name, level: &mut Level, depth: u32) {
        if depth > 20 {
            level.has_unknown = true;
            return;
        }
        match self.form(ty) {
            Form::Basic(_) => match ty {
                Ty::UNKNOWN => level.has_unknown = true,
                Ty::OUTSIDE => level.has_outside = true,
                Ty::ERROR if name.word() == Word::ErrorMethod => {
                    let ty = self.error_method();
                    level.found.push(Found::Member {
                        target: Target::Outside,
                        ty,
                        generic: None,
                        is_method: true,
                    });
                }
                _ => {}
            },
            // Type arguments may introduce project members into an external type.
            Form::Foreign(..) => match self.types.has_own(ty) {
                true => level.has_unknown = true,
                false => level.has_outside = true,
            },
            Form::Named(key, args) => {
                let Some((package, own)) = self.name_of(key) else {
                    level.has_unknown = true;
                    return;
                };
                let method = self.method_of(package, own, name);
                match method {
                    Some(Picked::One(method)) if self.is_visible(name, package) => {
                        let value = self.found_value(method);
                        let params = self.params_of(key);
                        let ty = self.replace(value.ty, params, args);
                        let target = package.target(Target::Key(method.key));
                        return level.found.push(Found::Member {
                            target,
                            ty,
                            generic: value.generic,
                            is_method: true,
                        });
                    }
                    Some(Picked::Unclear) => return level.found.push(Found::Unclear),
                    Some(Picked::Elsewhere) => level.is_elsewhere = true,
                    _ => {}
                }
                let count = level.found.len();
                self.members_behind(ty, name, level, depth);
                // An unknown method can shadow promoted fields but not a direct field.
                if method == Some(Picked::Unread) && level.found.len() == count {
                    level.found.push(Found::Unclear);
                }
            }
            Form::Local(..) => self.members_behind(ty, name, level, depth),
            Form::Param(owner, number) => {
                let constraint = self.constraint(owner, number);
                let count = level.found.len();
                self.members_here(constraint, name, level, depth + 1);
                if level.found.len() == count
                    && let Some((_, ty)) = self.core_of_constraint(constraint)
                {
                    let ty = self.behind_pointer(ty);
                    self.members_here(ty, name, level, depth + 1);
                }
            }
            Form::Struct(number, args) => self.fields_here(number, args, name, level),
            Form::Interface(number, args) => {
                self.interface_member(number, args, name, level, depth);
            }
            _ => {}
        }
    }

    fn members_behind(&mut self, ty: Ty, name: Name, level: &mut Level, depth: u32) {
        let mut under = self.underlying(ty);
        // A defined pointer type inherits access to fields, not methods.
        if let Form::Pointer(inner) = self.form(under) {
            under = self.underlying(inner);
        }
        self.members_here(under, name, level, depth + 1);
    }

    fn fields_here(&mut self, number: u32, args: Tys, name: Name, level: &mut Level) {
        let info = self.struct_info(number);
        let package = info.package;
        let (named, embedded) = (info.with_name(name), info.embedded.clone());
        level.has_unknown |= !info.is_whole;
        let is_too_much = embedded.len() > MAX_EMBEDDED && named.is_empty();
        if is_too_much || !self.spend(1 + named.len() + embedded.len()) {
            level.has_unknown = true;
            return;
        }
        if self.is_visible(name, package) {
            for at in named {
                let target = self.struct_info(number).fields[at].target;
                let ty = self.field_type(number, at, args);
                level.found.push(Found::Member {
                    target: package.target(target),
                    ty,
                    generic: None,
                    is_method: false,
                });
            }
        }
        for at in embedded.iter() {
            let ty = self.field_type(number, *at, args);
            let ty = self.behind_pointer(ty);
            level.next.push((ty, false));
        }
    }

    fn interface_member(
        &mut self,
        number: u32,
        args: Tys,
        name: Name,
        level: &mut Level,
        depth: u32,
    ) {
        let elements = self.unions(number);
        let info = self.interface_info(number);
        let (count, package, params) = (info.methods.len(), info.package, info.params);
        let is_whole = info.is_whole;
        if !self.spend(1 + count / 4 + elements.len()) {
            level.has_unknown = true;
            return;
        }
        let mut own = (0..count).filter(|at| info.methods[*at].name == name);
        if let Some(at) = own.next()
            && self.is_visible(name, package)
        {
            if own.next().is_some() {
                return level.found.push(Found::Unclear);
            }
            let target = self.interface_info(number).methods[at].target;
            let ty = self.interface_method_type(number, at, args);
            return level.found.push(Found::Member {
                target: package.target(target),
                ty,
                generic: None,
                is_method: true,
            });
        }
        if !is_whole {
            level.has_unknown = true;
            return;
        }
        // Go merges identical embedded methods and selects the first declaration.
        let mut is_first = true;
        for element in elements.iter() {
            let [(false, ty)] = element[..] else { continue };
            let ty = self.replace(ty, params, args);
            if !self.is_interface(ty) && !self.underlying(ty).is_vague() {
                continue;
            }
            let mut inner = Level::default();
            self.members_here(ty, name, &mut inner, depth + 1);
            level.has_outside |= inner.has_outside;
            level.has_unknown |= inner.has_unknown;
            if !inner.found.is_empty() {
                level.found.push(match inner.found[..] {
                    [found] if is_first => found,
                    _ => Found::Unclear,
                });
                return;
            }
            // An unknown earlier embedding may supply the same method.
            is_first &= !(inner.has_unknown || inner.has_outside && name.is_exported());
        }
    }

    fn error_method(&mut self) -> Ty {
        let results = self.list(&[Ty::STRING]);
        self.make(Form::Function {
            params: Tys::NONE,
            results,
            is_variadic: false,
        })
    }

    // Method sets

    /// Methods known to be callable through a pointer to the type.
    fn method_set(&mut self, ty: Ty) -> MethodSet {
        let mut set = MethodSet::default();
        let mut level = smallvec![(ty, false)];
        let mut seen = FxHashMap::default();
        let (mut has_outside, mut has_unknown) = (false, false);
        let mut levels = 0;
        while !level.is_empty() {
            let mut next = Embeddings::new();
            // Equal-depth duplicates prevent promotion.
            let mut here = FxHashMap::<MemberName, Option<SetMethod>>::default();
            if levels > MAX_LEVELS || seen.len() + level.len() > MAX_EMBEDDED {
                self.is_cut = true;
                return set;
            }
            if !self.spend(LEVEL_WORK * level.len()) {
                return set;
            }
            for (ty, has_several) in once(level, &mut seen) {
                let mut own = Vec::new();
                let mut is_whole = true;
                if let Form::Named(key, args) = self.form(ty) {
                    let Some(methods) = self.own_methods(key) else {
                        return set;
                    };
                    if !self.spend(methods.all.len()) {
                        return set;
                    }
                    is_whole = methods.is_whole;
                    let params = self.params_of(key);
                    for (name, method) in &methods.all {
                        let method = method.map(|method| SetMethod {
                            ty: self.replace(method.ty, params, args),
                            ..method
                        });
                        own.push((*name, method));
                    }
                }
                let under = self.underlying(ty);
                match self.form(under) {
                    Form::Struct(number, args) => {
                        let info = self.struct_info(number);
                        let (count, package) = (info.fields.len(), info.package);
                        has_unknown |= !is_whole || !info.is_whole;
                        let has_too_many = info.embedded.len() > MAX_EMBEDDED;
                        if !self.spend(count) {
                            return set;
                        }
                        for at in 0..count {
                            let field = self.struct_info(number).fields[at];
                            own.push((member_name(field.name, package), None));
                            if field.is_embedded && !has_too_many {
                                let ty = self.field_type(number, at, args);
                                next.push((self.behind_pointer(ty), has_several));
                            }
                        }
                        self.is_cut |= has_too_many;
                        has_unknown |= has_too_many;
                    }
                    _ if self.is_interface(under) => {
                        let mut inner = MethodSet::default();
                        self.interface_methods(under, &mut inner, 0);
                        has_unknown |= inner.is_open;
                        let methods = inner.methods.into_iter();
                        own.extend(methods.map(|(name, method)| (name, Some(method))));
                    }
                    _ => {
                        set.is_open |= levels > 0 && under.is_vague();
                        has_outside |= under == Ty::OUTSIDE;
                        has_unknown |= under == Ty::UNKNOWN || !is_whole;
                    }
                }
                for (name, method) in own {
                    let method = method.filter(|_| !has_several);
                    here.entry(name)
                        .and_modify(|found| *found = None)
                        .or_insert(method);
                }
            }
            for (name, method) in here {
                // Only exported names can collide with an unknown external embedding.
                let is_certain = levels == 0 || !has_unknown && !(has_outside && name.1.is_none());
                if set.hidden.insert(name)
                    && is_certain
                    && let Some(method) = method
                {
                    set.methods.insert(name, method);
                }
            }
            if has_unknown {
                break;
            }
            level = next;
            levels += 1;
        }
        set
    }

    /// Cache direct methods across repeated visits from embedding types.
    fn own_methods(&mut self, key: Key) -> Option<Rc<OwnMethods>> {
        if let Some(all) = self.own_methods.get(&key) {
            return all.clone();
        }
        let all = self.find_own_methods(key).map(Rc::new);
        self.own_methods.insert(key, all.clone());
        all
    }

    fn find_own_methods(&mut self, key: Key) -> Option<OwnMethods> {
        let mut all = Vec::new();
        let (package, own) = self.name_of(key)?;
        let (names, is_whole) = self.method_names(package, own)?;
        for name in names {
            if !self.spend(4) {
                return None;
            }
            let method = match self.method_of(package, own, *name) {
                Some(Picked::One(method)) => method,
                Some(Picked::Unclear) => {
                    all.push((member_name(*name, package), None));
                    continue;
                }
                Some(Picked::Elsewhere | Picked::Unread) | None => continue,
            };
            let value = self.found_value(method);
            let own = SetMethod {
                target: package.target(Target::Key(method.key)),
                // Generic methods cannot satisfy an interface requirement.
                ty: if value.generic.is_some() {
                    Ty::UNKNOWN
                } else {
                    value.ty
                },
            };
            all.push((member_name(*name, package), Some(own)));
        }
        Some(OwnMethods { all, is_whole })
    }

    fn interface_methods(&mut self, interface: Ty, set: &mut MethodSet, depth: u32) {
        let under = self.underlying(interface);
        if under == Ty::ERROR {
            let ty = self.error_method();
            let method = SetMethod {
                target: Target::Outside,
                ty,
            };
            set.methods
                .entry((Name::of("Error"), None))
                .or_insert(method);
            return;
        }
        let Form::Interface(number, args) = self.form(under) else {
            set.is_open |= under != Ty::ANY && under != Ty::COMPARABLE;
            return;
        };
        if depth > 20 || !self.spend(1) {
            set.is_open = true;
            return;
        }
        let info = self.interface_info(number);
        set.is_open |= !info.is_whole;
        let (count, package, params) = (info.methods.len(), info.package, info.params);
        let elements = self.unions(number);
        // Account for the caller's subsequent traversal of these methods.
        if !self.spend(count * 8 + elements.len()) {
            set.is_open = true;
            return;
        }
        let mut names = FxHashSet::default();
        for at in 0..count {
            let method = self.interface_info(number).methods[at];
            set.is_open |= !names.insert(method.name);
            let ty = self.interface_method_type(number, at, args);
            let own = SetMethod {
                target: package.target(method.target),
                ty,
            };
            set.methods
                .entry(member_name(method.name, package))
                .or_insert(own);
        }
        for element in elements.iter() {
            match element[..] {
                [(false, ty)] => {
                    let ty = self.replace(ty, params, args);
                    self.interface_methods(ty, set, depth + 1);
                }
                // Type terms require more than a method-set check.
                _ => set.is_open = true,
            }
        }
    }

    /// For interface declarations, report only explicitly embedded interfaces.
    pub(crate) fn implements(&mut self, found: project::Found) -> Rc<Implements> {
        if let Some(all) = self.implemented.get(&found.key) {
            return all.clone();
        }
        let all = Rc::new(self.find_implemented(found));
        self.implemented.insert(found.key, all.clone());
        all
    }

    fn find_implemented(&mut self, found: project::Found) -> Implements {
        let mut all = Implements::default();
        if !found.kind.is_type() || found.kind == Kind::Alias {
            return all;
        }
        let ty = self.type_of(found);
        let under = self.underlying(ty);
        if let Form::Interface(number, _) = self.form(under) {
            for element in self.unions(number).iter() {
                if let [(false, ty)] = element[..]
                    && let Form::Named(key, _) = self.form(ty)
                    && self.types.is_own(ty)
                    // Other elements are type terms, not embedded interfaces.
                    && key != found.key
                    && self.is_interface(ty)
                {
                    all.interfaces.push(key);
                }
            }
            return all;
        }
        if self.is_interface(under) {
            return all;
        }
        let set = self.method_set(ty);
        self.implemented_with(&set, None)
    }

    /// `own` restricts reported method pairs to the requested declarations.
    fn implemented_with(&mut self, set: &MethodSet, own: Option<&FxHashSet<Key>>) -> Implements {
        let mut all = Implements::default();
        let names = set.methods.keys().map(|(name, _)| *name).collect();
        // Only a missing embedding can supply a missing method name.
        let check_missing = set.is_open && own.is_none();
        self.each_interface(names, check_missing, |this, needed| {
            let Some(candidate) = this.has_needed(needed, set, check_missing && !needed.is_std)
            else {
                return ControlFlow::Continue(false);
            };
            // Only the concrete type's document reports uncertainty, not reverse searches.
            if needed.is_std || candidate.is_open && own.is_some() {
                return ControlFlow::Continue(true);
            }
            let mut pairs = candidate.pairs;
            if candidate.is_open {
                // No edges until every requirement is proven. Only known project methods
                // could be missing from the results for the corresponding requirements.
                if !this.spend(PAIR_WORK * (1 + pairs.len())) {
                    return ControlFlow::Break(());
                }
                let has_all_names = pairs.len() == needed.methods.len();
                let before = all.open.len();
                for (own, target) in pairs {
                    if let (Target::Key(own), Target::Key(target)) = (own, target)
                        && own != target
                    {
                        all.open.push(target);
                    }
                }
                if !has_all_names && all.open.len() == before {
                    return ControlFlow::Continue(false);
                }
                all.open.extend(needed.interface);
                return ControlFlow::Continue(true);
            }
            if let Some(own) = own {
                pairs.retain(|(method, _)| matches!(method, Target::Key(key) if own.contains(key)));
            }
            // Filtered searches charge separately for newly retained pairs.
            let work = if own.is_some() { 1 } else { PAIR_WORK };
            let is_full = all.interfaces.len() == MAX_INTERFACES;
            this.is_cut |= is_full;
            if is_full || !this.spend(work * (1 + pairs.len())) {
                return ControlFlow::Break(());
            }
            all.interfaces.extend(needed.interface);
            for (own, target) in pairs {
                if let (Target::Key(own), Target::Key(target)) = (own, target)
                    && own != target
                {
                    all.methods.push((own, target));
                }
            }
            ControlFlow::Continue(true)
        });
        all
    }

    /// `Continue(true)` expands the search to interfaces that embed this candidate
    /// without adding methods. `Break` stops the search.
    fn each_interface(
        &mut self,
        mut names: Vec<Name>,
        check_open: bool,
        mut look: impl FnMut(&mut Self, &Needed) -> ControlFlow<(), bool>,
    ) {
        names.sort_unstable();
        let mut waiting = Vec::<TypeName>::new();
        let add = |this: &Self, waiting: &mut Vec<TypeName>, question| {
            if let Some(Answer::Types(types)) = this.ask(question)
                && this.spend(types.len())
            {
                waiting.extend(types);
            }
        };
        for name in names {
            add(self, &mut waiting, Question::ByMethod(name));
            if check_open {
                add(self, &mut waiting, Question::ByOtherMethod(name));
            }
            // The predeclared `error` interface has no indexed source declaration.
            if name.word() == Word::ErrorMethod {
                add(self, &mut waiting, Question::ByEmbedded(Name::of("error")));
            }
        }
        let mut seen = FxHashSet::default();
        let mut at = 0;
        while let Some(name) = waiting.get(at).copied() {
            at += 1;
            if !self.spend(1) {
                return;
            }
            if !seen.insert(name) {
                continue;
            }
            let needed = self.needed(name);
            match look(self, &needed) {
                ControlFlow::Continue(true) => {
                    add(self, &mut waiting, Question::ByEmbedded(name.1));
                }
                ControlFlow::Continue(false) => {}
                ControlFlow::Break(()) => return,
            }
        }
    }

    /// Cheap superset of method names for candidate filtering. Returns `None` on overflow.
    fn possible_methods(&mut self, ty: Ty) -> Option<FxHashSet<MemberName>> {
        let mut names = FxHashSet::default();
        let mut seen = FxHashSet::default();
        let mut waiting = vec![(ty, 0)];
        while let Some((ty, levels)) = waiting.pop() {
            let is_too_much = levels > MAX_LEVELS || seen.len() > MAX_EMBEDDED;
            if is_too_much || !self.spend(LEVEL_WORK) {
                return None;
            }
            if !seen.insert(ty) {
                continue;
            }
            if let Form::Named(key, _) = self.form(ty)
                && let Some((package, own)) = self.name_of(key)
                && let Some((methods, _)) = self.method_names(package, own)
            {
                if !self.spend(methods.len()) {
                    return None;
                }
                names.extend(methods.iter().map(|name| member_name(*name, package)));
            }
            let under = self.underlying(ty);
            match self.form(under) {
                Form::Struct(number, args) => {
                    let embedded = self.struct_info(number).embedded.clone();
                    if embedded.len() > MAX_EMBEDDED {
                        return None;
                    }
                    for at in embedded.iter() {
                        let ty = self.field_type(number, *at, args);
                        waiting.push((self.behind_pointer(ty), levels + 1));
                    }
                }
                _ if self.is_interface(under) => {
                    let mut inner = MethodSet::default();
                    self.interface_methods(under, &mut inner, 0);
                    names.extend(inner.methods.into_keys());
                }
                _ => {}
            }
        }
        Some(names)
    }

    /// Avoid computing a full method set when every possible pair is already known
    /// or incompatible. Generic matches may still depend on the embedder.
    fn can_add(
        &mut self,
        names: &FxHashSet<MemberName>,
        own: &FxHashMap<MemberName, SetMethod>,
        settled: &mut FxHashSet<(Key, Key)>,
    ) -> bool {
        let mut can_add = false;
        let all = names.iter().map(|(name, _)| *name).collect();
        self.each_interface(all, false, |this, needed| {
            let methods = &needed.methods;
            let _ = this.spend(methods.len() / 8);
            if methods.is_empty() || !methods.iter().all(|(name, _)| names.contains(name)) {
                return ControlFlow::Continue(false);
            }
            if needed.is_std {
                return ControlFlow::Continue(true);
            }
            for (name, other) in methods {
                let Some(own) = own.get(name) else { continue };
                let (Target::Key(one), Target::Key(target)) = (own.target, other.target) else {
                    continue;
                };
                if one == target || settled.contains(&(one, target)) {
                    continue;
                }
                // Generic compatibility can depend on the embedding type.
                if needed.owner.is_some() || this.matches(other.ty, own.ty) {
                    can_add = true;
                    return ControlFlow::Break(());
                }
                if this.spend(PAIR_WORK) {
                    settled.insert((one, target));
                }
            }
            ControlFlow::Continue(true)
        });
        can_add
    }

    fn embedders(&self, package: Package, ty: Name) -> &[TypeName] {
        let question = Question::Embedders {
            package: package.key,
            name: ty,
        };
        match self.ask(question) {
            Some(Answer::Types(types)) => types,
            _ => &[],
        }
    }

    /// Includes methods that satisfy an interface only when promoted into another type.
    pub(crate) fn method_implements(
        &mut self,
        package: Package,
        ty: Name,
        methods: &[(Name, Key)],
    ) -> FxHashSet<(Key, Key)> {
        let mut pairs = FxHashSet::default();
        let Some(Picked::One(found)) = self.in_package(package, ty) else {
            return pairs;
        };
        let implemented = self.implements(found);
        if !self.spend(implemented.methods.len()) {
            return pairs;
        }
        pairs.extend(&implemented.methods);
        let mut waiting = self.embedders(package, ty).to_vec();
        if waiting.is_empty() {
            return pairs;
        }
        // Track breadth-first layer boundaries for the depth limit.
        let (mut end, mut levels) = (waiting.len(), 0);
        // Skip the reverse embedding search if no interface requires these names.
        let methods = methods.iter().copied();
        let required = methods.filter(|(name, _)| self.ask(Question::Required(*name)).is_some());
        let mut keys = required.map(|(_, key)| key).collect::<FxHashSet<_>>();
        if keys.is_empty() {
            return pairs;
        }
        let own_type = self.type_of(found);
        let mut own = match self.is_interface(own_type) {
            true => {
                let mut set = MethodSet::default();
                self.interface_methods(own_type, &mut set, 0);
                set.methods
            }
            false => self.method_set(own_type).methods,
        };
        own.retain(|_, method| matches!(method.target, Target::Key(key) if keys.contains(&key)));
        let mut settled = pairs.clone();
        let mut counts = FxHashMap::<Key, usize>::default();
        for (method, _) in &pairs {
            *counts.entry(*method).or_default() += 1;
        }
        let mut seen = FxHashSet::from_iter([(package, ty)]);
        let mut at = 0;
        while let Some((package, ty)) = waiting.get(at).copied() {
            if at == end {
                (end, levels) = (waiting.len(), levels + 1);
            }
            at += 1;
            if !seen.insert((package, ty)) {
                continue;
            }
            let before = self.spent.get();
            if levels > MAX_LEVELS || self.embedder_steps == 0 || !self.spend(1) {
                self.is_cut = true;
                break;
            }
            let embedder = match self.in_package(package, ty) {
                Some(Picked::One(embedder)) => self.type_of(embedder),
                _ => Ty::UNKNOWN,
            };
            if !embedder.is_vague() && !self.is_interface(embedder) {
                let Some(names) = self.possible_methods(embedder) else {
                    self.is_cut = true;
                    break;
                };
                // Each embedder can instantiate generic methods differently.
                if found.is_generic || self.can_add(&names, &own, &mut settled) {
                    let set = self.method_set(embedder);
                    for pair in self.implemented_with(&set, Some(&keys)).methods {
                        if pairs.contains(&pair) {
                            continue;
                        }
                        let count = counts.entry(pair.0).or_default();
                        if *count == MAX_FOR_METHOD {
                            keys.remove(&pair.0);
                            self.is_cut = true;
                            continue;
                        }
                        *count += 1;
                        pairs.insert(pair);
                        if self.spend(PAIR_WORK) {
                            settled.insert(pair);
                        }
                    }
                    let is_open = |method: &SetMethod| match method.target {
                        Target::Key(key) => keys.contains(&key),
                        _ => false,
                    };
                    own.retain(|_, method| is_open(method));
                    if own.is_empty() {
                        break;
                    }
                }
            }
            waiting.extend(self.embedders(package, ty));
            let steps = self.spent.get() - before;
            self.embedder_steps = self.embedder_steps.saturating_sub(steps);
        }
        pairs
    }

    fn needed(&mut self, name: TypeName) -> Rc<Needed> {
        if let Some(needed) = self.needed.get(&name) {
            return needed.clone();
        }
        let mut needed = Needed {
            is_std: name.0.is_std,
            ..Needed::default()
        };
        if let Some(Picked::One(found)) = self.in_package(name.0, name.1)
            && matches!(found.kind, Kind::Interface | Kind::Type)
        {
            let ty = self.type_of(found);
            if found.kind == Kind::Interface || self.is_interface(ty) {
                let mut set = MethodSet::default();
                self.interface_methods(ty, &mut set, 0);
                needed.interface = Some(found.key);
                needed.owner = self.owner_of(found);
                if !set.is_open {
                    needed.methods = set.methods.into_iter().collect();
                    needed.methods.sort_unstable_by_key(|(name, _)| *name);
                }
            }
        }
        let needed = Rc::new(needed);
        self.needed.insert(name, needed.clone());
        needed
    }

    /// Reject known mismatches even if a different requirement is uncertain.
    fn has_needed(
        &mut self,
        needed: &Needed,
        set: &MethodSet,
        check_missing: bool,
    ) -> Option<Candidate> {
        // Keep the cheap name filter for complete sets and reverse searches.
        let _ = self.spend(needed.methods.len() / 8);
        let has = |(name, _): &(MemberName, SetMethod)| set.methods.contains_key(name);
        if needed.methods.is_empty() || !check_missing && !needed.methods.iter().all(has) {
            return None;
        }
        let params = needed
            .owner
            .map_or(Tys::NONE, |owner| self.owner(owner).params);
        let mut types = vec![None; self.types.list(params).len()];
        let mut pairs = Vec::with_capacity(needed.methods.len());
        let mut is_open = false;
        for (name, other) in &needed.methods {
            let Some(own) = set.methods.get(name) else {
                if !name.0.is_exported() || set.hidden.contains(name) {
                    return None;
                }
                is_open = true;
                continue;
            };
            if !self.compatible(other.ty, own.ty, needed.owner, &mut types, &mut is_open, 0) {
                return None;
            }
            pairs.push((own.target, other.target));
        }
        for (number, ty) in types.into_iter().enumerate() {
            if let (Some(ty), Some(owner)) = (ty, needed.owner)
                && !self.allows(owner, number as u32, ty)
            {
                return None;
            }
        }
        Some(Candidate { pairs, is_open })
    }

    /// Proves only `any`, empty interfaces and `comparable` constraints.
    fn allows(&mut self, owner: Owner, number: u32, ty: Ty) -> bool {
        let constraint = self.constraint(owner, number);
        let constraint = self.underlying(constraint);
        match self.form(constraint) {
            Form::Interface(number, _) => {
                let info = self.interface_info(number);
                info.is_whole && info.methods.is_empty() && self.unions(number).is_empty()
            }
            _ => constraint == Ty::ANY || constraint == Ty::COMPARABLE && self.is_comparable(ty),
        }
    }

    fn is_comparable(&mut self, ty: Ty) -> bool {
        self.nested(false, |this| {
            let under = this.underlying(ty);
            match this.form(under) {
                Form::Basic(_) => !under.is_vague(),
                Form::Pointer(_) | Form::Chan(..) => true,
                Form::Array(element, _) => this.is_comparable(element),
                Form::Struct(number, args) => {
                    let info = this.struct_info(number);
                    let count = info.fields.len();
                    info.is_whole
                        && this.spend(count)
                        && (0..count).all(|at| {
                            let ty = this.field_type(number, at, args);
                            this.is_comparable(ty)
                        })
                }
                _ => this.is_interface(under),
            }
        })
    }

    /// Inference and reverse searches require proven identity.
    pub(crate) fn matches(&mut self, one: Ty, other: Ty) -> bool {
        let mut is_open = false;
        self.compatible(one, other, None, &mut [], &mut is_open, 0) && !is_open
    }

    /// Check identity under a consistent substitution for `owner`'s parameters. An unknown
    /// component leaves the comparison open; continue checking the rest for contradictions.
    fn compatible(
        &mut self,
        one: Ty,
        other: Ty,
        owner: Option<Owner>,
        types: &mut [Option<Ty>],
        is_open: &mut bool,
        depth: u32,
    ) -> bool {
        if depth > 30 || !self.spend(1) {
            return false;
        }
        if one.is_vague() || other.is_vague() {
            *is_open = true;
            return true;
        }
        if let Form::Param(own, number) = self.form(one)
            && Some(own) == owner
        {
            if !self.types.is_certain(other) {
                *is_open = true;
                return true;
            }
            return match types.get_mut(number as usize) {
                Some(Some(ty)) => *ty == other,
                Some(empty) => {
                    *empty = Some(other);
                    true
                }
                None => false,
            };
        }
        // Interned IDs suffice when no parameters or structural literals need comparison.
        if one == other && !self.types.has_params(one) {
            *is_open |= !self.types.is_certain(one);
            return true;
        }
        let mut compare = |this: &mut Self, one, other| {
            this.compatible(one, other, owner, types, is_open, depth + 1)
        };
        let mut all = |this: &mut Self, one: Tys, other: Tys| {
            let (one, other) = (
                this.types.list(one).to_vec(),
                this.types.list(other).to_vec(),
            );
            one.len() == other.len()
                && one
                    .into_iter()
                    .zip(other)
                    .all(|(one, other)| compare(this, one, other))
        };
        match (self.form(one), self.form(other)) {
            (Form::Param(..), Form::Param(..)) => one == other,
            (Form::Foreign(one, name, args), Form::Foreign(other, other_name, others)) => {
                (one, name) == (other, other_name) && all(self, args, others)
            }
            (Form::Named(one, args), Form::Named(other, others)) => {
                one == other && all(self, args, others)
            }
            (Form::Pointer(one), Form::Pointer(other)) | (Form::Slice(one), Form::Slice(other)) => {
                compare(self, one, other)
            }
            (Form::Array(one, length), Form::Array(other, other_length)) => {
                let unknown = length == u64::MAX || other_length == u64::MAX;
                let compatible = (unknown || length == other_length) && compare(self, one, other);
                *is_open |= unknown;
                compatible
            }
            (Form::Chan(way, one), Form::Chan(other_way, other)) => {
                way == other_way && compare(self, one, other)
            }
            (Form::Map(key, value), Form::Map(other_key, other_value)) => {
                compare(self, key, other_key) && compare(self, value, other_value)
            }
            (
                Form::Function {
                    params,
                    results,
                    is_variadic,
                },
                Form::Function {
                    params: other_params,
                    results: other_results,
                    is_variadic: is_other_variadic,
                },
            ) => {
                is_variadic == is_other_variadic
                    && all(self, params, other_params)
                    && all(self, results, other_results)
            }
            (Form::Struct(one, args), Form::Struct(other, others)) => {
                let count = |number: u32| self.struct_info(number).fields.len();
                let is_whole = |number: u32| self.struct_info(number).is_whole;
                let is_same = count(one) == count(other) && is_whole(one) && is_whole(other);
                if !is_same || !self.spend(4 * count(one)) {
                    return false;
                }
                // Struct tags affect identity, but only their presence was retained.
                let shape = |this: &Self, number: u32| {
                    let info = this.struct_info(number);
                    let fields = info.fields.iter().map(|field| {
                        let name = member_name(field.name, info.package);
                        (!field.has_tag).then_some((name, field.is_embedded))
                    });
                    fields.collect::<Option<Vec<_>>>()
                };
                let Some(fields) = shape(self, one) else {
                    return false;
                };
                shape(self, other).as_ref() == Some(&fields)
                    && (0..fields.len()).all(|at| {
                        let one = self.field_type(one, at, args);
                        let other = self.field_type(other, at, others);
                        compare(self, one, other)
                    })
            }
            (Form::Interface(..), Form::Interface(..)) => {
                let (mut one_set, mut other_set) = (MethodSet::default(), MethodSet::default());
                self.interface_methods(one, &mut one_set, 0);
                self.interface_methods(other, &mut other_set, 0);
                !one_set.is_open
                    && !other_set.is_open
                    && one_set.methods.len() == other_set.methods.len()
                    && {
                        let mut names = one_set.methods.keys().copied().collect::<Vec<_>>();
                        names.sort_unstable();
                        names.into_iter().all(|name| {
                            other_set.methods.get(&name).is_some_and(|other| {
                                let one = one_set.methods[&name].ty;
                                compare(self, one, other.ty)
                            })
                        })
                    }
            }
            _ => false,
        }
    }

    /// Key and element types for indexing or iteration.
    pub(crate) fn parts(&mut self, ty: Ty) -> Option<(Ty, Ty)> {
        let core = self.core(ty);
        let core = match self.form(core) {
            Form::Pointer(inner) => {
                let array = self.core(inner);
                match self.form(array) {
                    Form::Array(..) => array,
                    _ if array.is_vague() => array,
                    _ => return None,
                }
            }
            _ => core,
        };
        Some(match self.form(core) {
            Form::Slice(element) | Form::Array(element, _) => (Ty::INT, element),
            Form::Map(key, value) => (key, value),
            Form::Chan(direction, element) if direction != Direction::Send => (element, element),
            _ => match core {
                Ty::STRING | Ty::UNTYPED_STRING => (Ty::INT, Ty::UINT8),
                _ if core.is_vague() => (core, core),
                _ => return None,
            },
        })
    }
}
