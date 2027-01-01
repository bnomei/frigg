//! Resolves qualified and unqualified Java and Kotlin names.
//!
//! Java searches enclosing classes before imports. Kotlin searches locals, then members
//! and extensions of each implicit receiver, then top-level declarations. Explicit imports
//! precede the current package. A missing receiver type can turn an otherwise unique
//! match into a search hint rather than a link or an inferred result type.

use std::rc::Rc;
use std::sync::LazyLock;

use frigg_scip::{Key, Name};

use crate::ast::MAX_PATH;
use crate::ast::{Call, ClassKind, Flags, Ident, Language, MemberKind, Owner, Primitive};
use crate::calls::{Calling, Choice, Passed, What};
use crate::code::{Coder, Doubt, Level, Local, On, Shape, Stable, Step, Value};
use crate::project::{Answer, MemberInfo, Proto, Question};
use crate::types::{Args, Likely, Null, Path, Ty};
use crate::view::{
    BUILTIN, Builtin, Candidate, Candidates, Link, Meaning, More, Reach, View, path_of,
};

/// Implicit enum method names.
static OF_ENUMS: LazyLock<[Name; 2]> = LazyLock::new(|| ["values", "valueOf"].map(Name::of));

/// Top-level candidates with equal lookup priority.
#[derive(Default)]
pub(super) struct Tier<'p> {
    pub found: Vec<Candidate<'p>>,
    /// The import names an external declaration.
    pub is_outside: bool,
    /// Whether this is an import of exactly this name.
    pub is_import: bool,
    pub is_open: bool,
}

/// Lookup tiers in decreasing priority.
pub(super) type Tiers<'p> = Rc<[Rc<Tier<'p>>]>;

/// Visible extensions in receiver and import order.
#[derive(Clone, Default)]
pub(super) struct Extensions<'p> {
    /// Library extensions modeled as members by Kotlin.
    members: Vec<Candidate<'p>>,
    pub tiers: Vec<Rc<Tier<'p>>>,
    /// Number of tiers preceding the first incompletely known implicit receiver.
    certain: Option<usize>,
    /// Candidates that may be supplied by that receiver.
    possible: Vec<Candidate<'p>>,
}

static OF_JAVA: LazyLock<[Name; 3]> = LazyLock::new(|| ["java", "javax", "android"].map(Name::of));

pub(super) fn is_value(kind: MemberKind) -> bool {
    matches!(
        kind,
        MemberKind::Field | MemberKind::Property | MemberKind::EnumConstant
    )
}

fn is_static(candidate: &Candidate<'_>) -> bool {
    candidate.info.flags.has(Flags::STATIC)
}

/// Potential Java getter for a Kotlin property.
fn could_get(info: &MemberInfo, name: Name) -> bool {
    info.kind == MemberKind::Method && info.is_known_as(name) && info.values.is_empty()
}

fn is_java_static(candidate: &Candidate<'_>) -> bool {
    is_static(candidate) && candidate.info.language == Language::Java
}

/// Java methods and overrides can implement operators without the Kotlin `operator` modifier.
fn is_operator(found: &Candidate<'_>) -> bool {
    let info = found.info;
    info.is_std
        || info.language == Language::Java
        || info.flags.has(Flags::OPERATOR)
        || info.flags.has(Flags::OVERRIDE)
}

/// Only operator methods can make a Kotlin value callable.
pub(super) fn is_invoke(found: &Candidate<'_>) -> bool {
    found.info.kind == MemberKind::Method
        && found.info.name == Name::of("invoke")
        && (!is_static(found) || found.info.is_top)
        && is_operator(found)
}

pub(super) fn extends(found: &Candidate<'_>) -> bool {
    found.types.is_some_and(|types| types.receiver.is_some())
}

/// Nullable receiver compatibility.
pub(super) fn takes_null(found: &Candidate<'_>) -> Likely {
    let types = found.types.filter(|types| types.receiver.is_some());
    match types.map_or(Null::Never, |types| types.receiver_null) {
        Null::Never => Likely::No,
        Null::Unknown => Likely::Maybe,
        Null::Can => Likely::Yes,
    }
}

/// Property stability required for Kotlin smart casts.
fn is_fixed(view: &View<'_, '_>, info: &MemberInfo) -> bool {
    let flags = info.flags;
    let changing = [Flags::VAR, Flags::DELEGATED, Flags::GETTER, Flags::EXPECT];
    if info.kind == MemberKind::Method || changing.iter().any(|flag| flags.has(*flag)) {
        return false;
    }
    let is_open = flags.has(Flags::OPEN)
        || flags.has(Flags::ABSTRACT)
        || flags.has(Flags::OVERRIDE) && !flags.has(Flags::FINAL);
    let owner = info
        .owner
        .filter(|_| is_open)
        .and_then(|owner| view.info(owner));
    owner.is_none_or(|owner| {
        !matches!(owner.kind, ClassKind::Interface | ClassKind::Enum)
            && !owner.flags.has(Flags::OPEN)
            && !owner.flags.has(Flags::ABSTRACT)
    })
}

impl<'p> Coder<'_, '_, 'p> {
    /// Extend a stable path only through properties eligible for smart casts.
    fn step(&self, stable: Option<&Stable>, member: Key) -> Option<Stable> {
        let stable = stable.filter(|stable| self.view.is_kotlin() && stable.len() < 6)?;
        let (info, _) = self.view.member(member)?;
        if !is_fixed(self.view, info) {
            return None;
        }
        let steps = stable.iter().copied().chain([Step::Member(member)]);
        Some(steps.collect::<Rc<[Step]>>())
    }

    fn link_value(&mut self, name: Ident, found: &Candidate<'p>, on: Option<&Stable>) -> Value {
        self.say_member(name, found);
        if self.last == Link::Open {
            return Value::default();
        }
        let ty = self.type_of(found.key);
        let ty = ty.with(found.parameters, &found.args);
        let null = found.types.map_or(Null::Unknown, |types| types.null);
        self.narrowed(ty, null, self.step(on, found.key))
    }

    /// Look for a value or Java getter in subclass-first order.
    pub(super) fn value_among(&self, found: &[Candidate<'p>], name: Name) -> Option<Candidate<'p>> {
        let is_kotlin = self.view.is_kotlin();
        let is_own = |found: &&Candidate<'p>| {
            !extends(found) && is_value(found.info.kind) && (is_kotlin || found.info.name == name)
        };
        let mut all = found.iter().filter(is_own).collect::<Vec<_>>();
        if all.is_empty() && is_kotlin {
            let is_getter = |found: &&Candidate<'p>| {
                let info = found.info;
                info.parameters.is_empty()
                    && !is_static(found)
                    && could_get(info, name)
                    && (info.language == Language::Java || self.gets_for_java(info, name))
            };
            all.extend(found.iter().filter(is_getter));
        }
        let mut best = (*all.first()?).clone();
        for (index, other) in all.iter().enumerate().skip(1) {
            if !is_kotlin
                || all[..index]
                    .iter()
                    .any(|before| self.is_below(before, other))
            {
                continue;
            }
            match self.gives_closer(other, &best) {
                Likely::Yes => best = (*other).clone(),
                Likely::Maybe => best.is_doubtful = true,
                Likely::No => {}
            }
        }
        Some(best)
    }

    /// Check for a Kotlin override of a Java getter, allowing for incomplete library signatures.
    fn gets_for_java(&self, own: &MemberInfo, name: Name) -> bool {
        let Some(class) = own.owner else {
            return false;
        };
        let known = self.view.members(&Ty::Class(class, Args::NONE), own.name);
        let is_java = |found: &Candidate<'_>| found.info.language == Language::Java;
        let is_new = |found: &&Candidate<'_>| {
            found.info.values.is_empty()
                && (is_java(found) || !found.info.flags.has(Flags::OVERRIDE))
        };
        let mut declared = known.found.iter().filter(is_new).peekable();
        if declared.peek().is_some() {
            return declared.any(|method| {
                let class = method.info.owner.filter(|_| is_java(method));
                let same = class.map(|class| self.view.members_of(class, name));
                same.is_some_and(|same| same.found.iter().any(|found| found.key == method.key))
            });
        }
        let above = self.view.above(class);
        let mut outside = above.outside.iter().filter_map(|path| path.first());
        let mut classes = above.classes.iter();
        let object = self.view.known.object;
        self.view.spend(above.classes.len() + above.outside.len())
            && (outside.any(|package| OF_JAVA.contains(package))
                || classes.any(|(class, _)| {
                    let info = self.view.info(*class).filter(|_| *class != object);
                    info.is_some_and(|info| info.is_std && info.language == Language::Java)
                }))
    }

    pub(super) fn say_member(&mut self, at: Ident, found: &Candidate<'_>) {
        let member = found.key;
        let is_open = found.is_doubtful
            || match self.doubt {
                Doubt::None => false,
                Doubt::Little => self.is_shared(at.name, member),
                Doubt::Library | Doubt::Full => true,
            };
        let link = match is_open {
            true => Link::Open,
            false => self.view.link_to_member(member),
        };
        match found.is_veiled && link == Link::Outside {
            true => self.say_veiled(at),
            false => self.say(at.span, link),
        }
    }

    /// Treat the result as external for subsequent lookup, but keep possible project links open.
    fn say_veiled(&mut self, at: Ident) {
        self.not_found(at, true);
        self.last = Link::Outside;
    }

    /// Could an unknown project class override an Object method?
    fn veils(&self, receiver: &Ty) -> bool {
        match receiver {
            Ty::Unknown => true,
            Ty::Class(..) => self.doubt_in(receiver) == Doubt::Full,
            _ => false,
        }
    }

    /// Shadowing risk after a failed lookup on an implicit receiver.
    pub(super) fn doubt_of(&self, level: usize, is_open: bool) -> Doubt {
        let level = &self.levels[level];
        if level.is_foreign {
            Doubt::None
        } else if level.is_possible {
            Doubt::Little
        } else if is_open || matches!(level.ty, Ty::Outside(..)) {
            self.doubt_in(&level.ty)
        } else {
            Doubt::None
        }
    }

    /// Estimate whether unindexed members could change lookup on this type.
    pub(super) fn doubt_in(&self, ty: &Ty) -> Doubt {
        let is_from_library = match ty {
            Ty::Class(class, _) => {
                let above = self.view.above(*class);
                !(above.is_unknown || above.is_cut || above.has_more)
            }
            Ty::Outside(path, _) => path.len() > 1,
            _ => false,
        };
        match is_from_library {
            true => Doubt::Library,
            false => Doubt::Full,
        }
    }

    /// An incomplete enclosing class may declare a member that shadows imports.
    pub(super) fn is_unfinished(&self, level: &Level) -> bool {
        match &level.ty {
            Ty::Class(class, _) => self.view.above(*class).is_cut,
            ty => level.is_written && ty.is_unknown(),
        }
    }

    fn trust(&mut self, tier: &Tier<'p>) {
        if tier.is_import {
            self.doubt = self.doubt.after_import();
        }
    }

    /// Whether other classes of the project have a member with the same name, or could.
    fn is_shared(&self, name: Name, member: Key) -> bool {
        if self.view.has_gap(name) {
            return true;
        }
        match self.view.ask(Question::OnlyMember(name)) {
            Some(Answer::Key(only)) => only != member,
            Some(_) => true,
            None => false,
        }
    }

    // Unqualified names.

    /// `is_type_allowed` says whether it can also be a class or package.
    pub(super) fn name(&mut self, name: Ident, is_type_allowed: bool) -> On {
        let before = std::mem::take(&mut self.doubt);
        let found = match self.view.is_kotlin() {
            true => self.kotlin_name(name, is_type_allowed),
            false => self.java_name(name, is_type_allowed),
        };
        self.doubt = before;
        found
    }

    fn local_value(&mut self, name: Ident) -> Option<(Value, usize)> {
        let mut locals = self.locals_named(name.name);
        let (number, level) = locals.find_map(|(number, local)| match local {
            Local::Variable { level, .. } => Some((number, *level)),
            Local::Function { .. } => None,
        })?;
        drop(locals);
        Some((self.use_local(name, number), level))
    }

    fn use_local(&mut self, name: Ident, number: u32) -> Value {
        let Some(Local::Variable { ty, null, link, .. }) = self.locals.get(number as usize) else {
            return Value::default();
        };
        let (ty, null, link) = (ty.clone(), *null, *link);
        self.say(name.span, link);
        self.recall(number, ty, null)
    }

    fn java_name(&mut self, name: Ident, is_type_allowed: bool) -> On {
        let level = match self.local(name.name) {
            Some((_, Local::Variable { level, .. })) => Some(*level),
            _ => None,
        };
        for index in (level.unwrap_or(0)..self.levels.len()).rev() {
            let ty = self.levels[index].ty.clone();
            let found = self.view.members(&ty, name.name);
            if let Some(found) = self.value_among(&found.found, name.name) {
                return On::Value(self.link_value(name, &found, None));
            }
            self.doubt = self.doubt.max(self.doubt_of(index, found.is_open));
        }
        if self.doubt >= Doubt::Library && level.is_some() {
            // A class that is not known completely can have a field with the name of a variable.
            self.say(name.span, Link::Open);
            return On::Open;
        }
        if let Some((value, _)) = self.local_value(name) {
            return On::Value(value);
        }
        let imports = self.static_imports(name.name);
        if let Some(found) = self.value_among(&imports.found, name.name) {
            let found = found.clone();
            let mut values = imports
                .found
                .iter()
                .filter(|other| is_value(other.info.kind));
            if values.any(|other| other.key != found.key) {
                self.not_found(name, true);
                return On::Open;
            }
            self.trust(&imports);
            return On::Value(self.link_value(name, &found, None));
        }
        if !is_type_allowed {
            self.not_found(name, true);
            return On::Open;
        }
        self.type_name(name, true)
    }

    /// Explicit static imports precede wildcard imports.
    fn static_imports(&self, name: Name) -> Tier<'p> {
        let view = self.view;
        let members = |path: &[Name], name: Name| match view.class_at_path(path) {
            Some((Meaning::Class(class), used)) if used == path.len() => {
                view.members(&Ty::Class(class, Args::NONE), name)
            }
            Some((Meaning::Open, _)) => Candidates {
                is_open: true,
                ..Candidates::default()
            },
            _ => Candidates::default(),
        };
        // A nearer value hides inherited values of the same name.
        let nearest = |found: Vec<Candidate<'p>>| {
            let mut has_value = false;
            let mut found = found;
            found.retain(|found| {
                !is_value(found.info.kind) || !std::mem::replace(&mut has_value, true)
            });
            found
        };
        let mut exact = Tier {
            is_import: true,
            ..Tier::default()
        };
        for index in view.imports_of(name) {
            let path = view.import_path(*index as usize);
            if view.facts.imports[*index as usize].is_static
                && let Some((name, class)) = path.split_last()
            {
                let found = members(class, *name);
                // Several classes can add methods with the same name.
                exact.is_open |= found.is_open || found.found.iter().all(|found| found.info.is_std);
                exact.found.extend(nearest(found.found));
            }
        }
        if !exact.found.is_empty() {
            return exact;
        }
        let mut all = Tier::default();
        for star in view.stars() {
            if star.is_static {
                let found = members(&star.path, name);
                all.is_open |= found.is_open;
                all.found.extend(nearest(found.found));
            }
        }
        all
    }

    fn type_name(&mut self, name: Ident, is_type_allowed: bool) -> On {
        let has_object = |found: &Meaning| match self.on_type(found.clone()) {
            On::Class(class) => {
                let info = self.view.info(class);
                is_type_allowed
                    || info.is_none_or(|info| {
                        info.kind == ClassKind::Object || self.view.companion(class).is_some()
                    })
            }
            _ => true,
        };
        let view = self.view;
        let found = view.find_type_for(self.place, name.name, &has_object);
        if let Meaning::Outside(path) = &found
            && path.len() == 1
        {
            let path = [name.name];
            if self.view.has_package(&path) {
                self.say(name.span, Link::Nothing);
                return On::Package(path.to_vec());
            }
            self.not_found(name, true);
            // Generated and same-package classes may have no import.
            return On::Open;
        }
        self.say(name.span, self.view.link(&found));
        self.on_type(found)
    }

    pub(super) fn on_type(&self, found: Meaning) -> On {
        match found {
            Meaning::Class(class) => On::Class(class),
            Meaning::Builtin(builtin) => On::Builtin(builtin),
            Meaning::Outside(path) => On::Outside(path),
            Meaning::Alias(_) => match self.view.type_with(&found, Args::NONE) {
                Ty::Class(class, _) => On::Class(class),
                Ty::Outside(path, _) => On::Outside(path),
                _ => On::Open,
            },
            Meaning::Parameter(_) | Meaning::Open => On::Open,
        }
    }

    fn kotlin_name(&mut self, name: Ident, is_type_allowed: bool) -> On {
        if let Some((value, _)) = self.local_value(name) {
            return On::Value(value);
        }
        let tiers = self.tiers(name.name);
        let mut extensions = None;
        let mut is_static_only = false;
        for index in (0..self.levels.len()).rev() {
            let level = self.levels[index].clone();
            let this = self.this_at(index);
            let (members, statics) = self.members_at(index, name.name);
            let is_static_here = level.is_static_here(is_static_only);
            if !is_static_here && let Some(found) = self.value_among(&members.found, name.name) {
                let is_value = |coder: &Self, other: &Candidate<'p>| {
                    is_value(other.info.kind) && coder.accepts(other, &this.ty) != Likely::No
                };
                let own = std::slice::from_ref(&found);
                if this.null == Null::Can && self.has_outer_value(index, name.name)
                    || self.is_rivaled_for_null(own, name.name, this.null, &is_value)
                {
                    self.not_found(name, true);
                    return On::Open;
                }
                // A callback can have a receiver even when only its shape is known.
                // An unknown or library receiver may shadow the class's private val.
                if self.doubt >= Doubt::Library
                    && is_type_allowed
                    && !self.is_operator
                    && let Some(class) = level.class
                    && found.info.owner == Some(class)
                    && found.info.name == name.name
                    && found.info.kind == MemberKind::Property
                    && found.info.flags.has(Flags::PRIVATE)
                    && !found.info.flags.has(Flags::VAR)
                    && let Some(ty) = found.types.and_then(|types| types.ty.as_ref())
                    && ty.is_complete()
                    && !found.is_doubtful
                    && !found.is_far
                    && !members.is_unknown
                    && members.found.len() == 1
                    && tiers.is_empty()
                    && self.local(name.name).is_none()
                    && self.levels[index + 1..].iter().all(|inner| {
                        !inner.is_written
                            && inner.proto.is_none()
                            && (inner.ty.is_unknown() || self.view.is_foreign(&inner.ty))
                    })
                {
                    self.say(name.span, Link::Open);
                    self.sink.candidate(name.span, found.key);
                    return On::OpenProperty(found.key);
                }
                return On::Value(self.link_value(name, &found, this.stable.as_ref()));
            }
            // Do not leak an outer DSL's properties into another receiver's block.
            if index + 1 == self.levels.len()
                && this.ty.is_unknown()
                && self.view.proto_field(level.proto, name.name)
            {
                self.say(name.span, Link::Open);
                return On::Open;
            }
            let doubt = self.doubt;
            if members.is_open && !level.is_possible {
                self.doubt = self.doubt.max(self.doubt_in(&this.ty));
            }
            if let Some(class) = level.class
                && let Some(entries) = self.entries(class, name)
            {
                return entries.into();
            }
            if !is_static_here && !level.is_possible {
                let all = extensions.get_or_insert_with(|| self.extensions(name.name));
                let all = all.clone();
                let receiver = this.ty;
                let needs_value = |found: &Candidate<'p>| {
                    is_value(found.info.kind)
                        && takes_null(found) != Likely::Yes
                        && self.accepts(found, &receiver) != Likely::No
                };
                let mut found = all.tiers.iter().flat_map(|tier| &tier.found);
                if this.null == Null::Can
                    && found.any(needs_value)
                    && self.has_outer_value(index, name.name)
                {
                    self.not_found(name, true);
                    return On::Open;
                }
                if let Some(value) = self.extension_value(name, &receiver, this.null, &all, false) {
                    return On::Value(value);
                }
            }
            if let Some(found) = self.value_among(&statics, name.name) {
                self.doubt = doubt;
                return On::Value(self.link_value(name, &found, this.stable.as_ref()));
            }
            is_static_only |= self.hides_outer(index);
            self.doubt = self.doubt.max(self.doubt_of(index, members.is_open));
        }
        for tier in tiers.iter() {
            let plain = tier.found.iter().filter(|found| {
                is_value(found.info.kind) && !extends(found)
                    || found.info.kind == MemberKind::Method && self.is_getter(found, name.name)
            });
            let mut plain = plain.cloned();
            if let Some(found) = plain.next() {
                // Duplicate imports can name the same declaration.
                if tier.is_open || plain.any(|other| other.key != found.key) {
                    self.not_found(name, true);
                    return On::Open;
                }
                self.trust(tier);
                // An unindexed library member can shadow even a unique package constant.
                // Hint at the declaration without resolving the name or inferring its type.
                if self.doubt == Doubt::Library
                    && found.info.kind == MemberKind::Property
                    && found.info.flags.has(Flags::CONST)
                    && !found.info.flags.has(Flags::VAR)
                    && found.info.is_top
                    && !found.info.is_std
                    && !found.is_far
                    && found.info.package == self.view.keys.package
                {
                    self.sink.candidate(name.span, found.key);
                }
                return On::Value(self.link_value(name, &found, None));
            }
            if tier.is_open {
                self.not_found(name, true);
                return On::Open;
            }
            if tier.is_import {
                break;
            }
        }
        if (self.doubt != Doubt::None || self.levels.iter().any(|level| level.is_foreign))
            && let Some(value) = {
                let all = self.extensions(name.name);
                self.extension_value(name, &Ty::Unknown, Null::Unknown, &all, true)
            }
        {
            return On::Value(value);
        }
        self.type_name(name, is_type_allowed)
    }

    fn has_outer_value(&self, level: usize, name: Name) -> bool {
        let is_outer = |found: &Candidate<'p>| is_value(found.info.kind) && !extends(found);
        let mut levels = self.levels[..level].iter();
        let tiers = self.tiers(name);
        let mut tiers = tiers.iter().flat_map(|tier| &tier.found);
        tiers.any(is_outer)
            || levels.any(|level| {
                let members = self.view.members(&level.ty, name);
                members.found.iter().any(is_outer)
            })
    }

    fn is_getter(&self, found: &Candidate<'_>, name: Name) -> bool {
        found.info.name != name && found.info.values.is_empty()
    }

    /// Companions available to unqualified lookup.
    pub(super) fn companions(&self, own: Key) -> Vec<Ty> {
        let above = self.view.above(own);
        let companions = above.classes.iter().filter_map(|(class, _)| {
            let info = self.view.info(*class)?;
            // Interface companions are not inherited.
            let is_there = *class == own || info.kind != ClassKind::Interface;
            let companion = self.view.companion(*class).filter(|_| is_there)?;
            Some(Ty::Class(companion, Args::NONE))
        });
        companions.collect()
    }

    pub(super) fn tiers(&self, name: Name) -> Tiers<'p> {
        let _ = self.view.spend(4);
        if let Some(known) = self.tiers.borrow().get(&name) {
            return known.clone();
        }
        // A miss during construction makes the result unsafe to cache.
        let misses = self.view.misses();
        // Top-level lookup is file-wide, independent of the current declaration.
        let here = self.view.here.replace(Owner::File);
        let tiers = self.find_tiers(name).into_iter().map(Rc::new);
        let tiers = tiers.collect::<Tiers<'p>>();
        self.view.here.set(here);
        if misses == self.view.misses() && self.view.spend(64) {
            self.tiers.borrow_mut().insert(name, tiers.clone());
        }
        tiers
    }

    fn find_tiers(&self, name: Name) -> Vec<Tier<'p>> {
        let view = self.view;
        let mut tiers = Vec::new();
        let mut exact = Tier {
            is_import: true,
            ..Tier::default()
        };
        let mut has_import = false;
        for index in view.imports_of(name) {
            has_import = true;
            let path = view.import_path(*index as usize);
            let Some((own, before)) = path.split_last() else {
                continue;
            };
            let functions = view.functions_in(&before.into(), *own);
            exact.is_open |= functions.is_open;
            exact.found.extend(view.plain_all(&functions));
            let mut is_found = !functions.is_empty();
            let class = view.class_at_path(&path);
            let is_class =
                class.is_some_and(|(class, used)| used == path.len() && class != Meaning::Open);
            // `import a.Object.member`.
            match view.class_at_path(before) {
                Some((Meaning::Class(class), used)) if used == before.len() => {
                    let found = view.members(&Ty::Class(class, Args::NONE), *own);
                    let is_open = !is_class && found.found.is_empty() && found.is_open;
                    exact.is_open |= is_open && view.declares(*own);
                    is_found |= !found.found.is_empty() || is_open;
                    exact.found.extend(found.found);
                }
                Some((Meaning::Open, _)) => {
                    is_found = true;
                    exact.is_open = true;
                }
                _ => {}
            }
            if !is_found && !is_class {
                match view.imports_own(*index as usize) {
                    true => exact.is_open = true,
                    false => exact.is_outside = true,
                }
            }
        }
        // An explicit external import can compete with a same-named project import.
        exact.is_open |= exact.is_outside && !exact.found.is_empty();
        if has_import {
            tiers.push(exact);
        }
        let mut add = |found: Vec<Candidate<'p>>, is_open: bool| {
            if !found.is_empty() || is_open {
                tiers.push(Tier {
                    found,
                    is_open,
                    ..Tier::default()
                });
            }
        };
        let plain = |package: &Path| {
            let functions = view.functions_in(package, name);
            (view.plain_all(&functions), functions.is_open)
        };
        let (own, is_open) = plain(&view.keys.package);
        let mut all = Vec::<Candidate<'p>>::new();
        let mut any_open = false;
        for star in view.stars() {
            match view.class_of(star) {
                Some(Meaning::Class(class)) => {
                    let found = view.members(&Ty::Class(class, Args::NONE), name);
                    any_open |= found.is_cut;
                    all.extend(found.found);
                }
                Some(meaning) => any_open |= meaning == Meaning::Open,
                None => {
                    let (found, is_open) = plain(&star.path);
                    all.extend(found);
                    any_open |= is_open;
                }
            }
        }
        // Uncertain package visibility can let a wildcard import win.
        let is_far = own.iter().any(|found| found.is_far) && all.iter().any(|found| !found.is_far);
        add(own, is_open || is_far);
        add(all, any_open);
        let mut all = Vec::new();
        for package in view.implicit() {
            all.extend(plain(package).0);
        }
        add(all, false);
        tiers
    }

    pub(super) fn accepts(&self, found: &Candidate<'p>, receiver: &Ty) -> Likely {
        let limits = self.limits(found);
        let is_within = match found.types.and_then(|types| types.receiver.as_deref()) {
            Some(wanted) if !limits.is_empty() => self.is_within(&limits, wanted, receiver),
            _ => Likely::Yes,
        };
        self.is_for(found, receiver).and(is_within)
    }

    /// Receiver compatibility without checking type parameter bounds.
    fn is_for(&self, found: &Candidate<'p>, receiver: &Ty) -> Likely {
        let Some(wanted) = found.types.and_then(|types| types.receiver.as_deref()) else {
            return Likely::No;
        };
        let wanted = self.free_bounds(found, wanted);
        if matches!(receiver, Ty::Function { .. }) && self.view.is_reflected(&wanted) {
            return Likely::Yes;
        }
        self.view.is_subtype(receiver, &wanted)
    }

    fn extension_value(
        &mut self,
        name: Ident,
        receiver: &Ty,
        null: Null,
        all: &Extensions<'p>,
        is_open: bool,
    ) -> Option<Value> {
        let mut members = all.members.iter();
        let member = members.find(|found| {
            is_value(found.info.kind) && self.accepts(found, receiver) == Likely::Yes
        });
        if let Some(found) = member {
            let found = Candidate {
                is_veiled: self.veils(receiver),
                ..found.clone()
            };
            self.say_member(name, &found);
            let ty = self.apply(&found, Some(receiver), &Calling::default());
            return Some(self.result(ty));
        }
        for (index, tier) in all.tiers.iter().enumerate() {
            if tier.is_open {
                self.not_found(name, true);
                return Some(Value::default());
            }
            let values = tier.found.iter().filter(|found| is_value(found.info.kind));
            let fitting = values.filter_map(|found| {
                let fit = self.accepts(found, receiver);
                (fit != Likely::No).then_some((found, fit))
            });
            let mut fitting = fitting.collect::<Vec<_>>();
            if !Self::keep_for_null(&mut fitting, null, |(found, _)| *found) {
                self.not_found(name, true);
                return Some(Value::default());
            }
            let (found, fit) = match fitting.as_slice() {
                [] => continue,
                [only] => *only,
                [first, rest @ ..] => {
                    let mut rest = rest.iter();
                    let is_best = rest.all(|other| self.is_receiver_closer(first.0, other.0));
                    match is_best && first.1 == Likely::Yes {
                        true => *first,
                        false => {
                            self.not_found(name, true);
                            return Some(Value::default());
                        }
                    }
                }
            };
            // A member with the name comes first, and so do extensions that certainly fit.
            let is_known = fit == Likely::Yes && !is_open
                || found.info.is_std && !self.view.declares(name.name);
            let could_fit = |other: &Candidate<'p>| {
                is_value(other.info.kind) && self.accepts(other, receiver) != Likely::No
            };
            let is_far = found.is_far && fitting.iter().any(|(other, _)| !other.is_far);
            let is_known = is_known && !is_far;
            if !is_known || self.is_doubtful(all, index, tier.found.as_slice(), could_fit) {
                self.not_found(name, true);
                return Some(Value::default());
            }
            self.say_member(name, found);
            let ty = self.apply(found, Some(receiver), &Calling::default());
            return Some(self.result(ty));
        }
        None
    }

    /// Visible project candidates keep a failed lookup open unless an explicit external
    /// import accounts for the name.
    fn is_visible(&self, name: Name, is_behind: bool) -> bool {
        let tiers = self.tiers(name);
        let is_own = |found: &Candidate<'p>| !found.info.is_std && extends(found) == is_behind;
        !tiers.iter().any(|tier| tier.is_import && tier.is_outside)
            && tiers.iter().flat_map(|tier| &tier.found).any(is_own)
    }

    fn is_receiver_closer(&self, one: &Candidate<'p>, other: &Candidate<'p>) -> bool {
        let receiver = |found: &Candidate<'p>| {
            let receiver = found.types.and_then(|types| types.receiver.as_deref());
            receiver.map(|receiver| self.free_bounds(found, receiver))
        };
        match (receiver(one), receiver(other)) {
            (Some(one), Some(other)) => self.view.is_subtype(&one, &other) == Likely::Yes,
            _ => false,
        }
    }

    // Names behind a dot.

    pub(super) fn field(&mut self, on: On, name: Ident, is_type_allowed: bool) -> On {
        match on {
            On::Value(value) => On::Value(self.value_field(&value, name)),
            On::Class(class) => self.class_field(class, name, is_type_allowed),
            On::Builtin(Builtin::Primitive(primitive)) if self.view.is_kotlin() => {
                let class = self.view.known.numbers.of(primitive);
                self.class_field(class, name, is_type_allowed)
            }
            On::Builtin(Builtin::Unit) if self.view.is_kotlin() => {
                On::Value(self.value_field(&Ty::Void.into(), name))
            }
            On::Builtin(_) => {
                self.not_found(name, self.is_visible(name.name, true));
                On::Open
            }
            On::Package(path) if path.len() >= MAX_PATH => {
                self.not_found(name, true);
                On::Open
            }
            On::Package(path) => {
                let path = path.into_iter().chain([name.name]).collect::<Vec<_>>();
                match self.view.class_at_path(&path) {
                    Some((found, used)) if used == path.len() => {
                        self.say(name.span, self.view.link(&found));
                        self.on_type(found)
                    }
                    _ if self.view.has_package(&path) => {
                        self.say(name.span, Link::Nothing);
                        On::Package(path)
                    }
                    _ => self.top_value(name, path),
                }
            }
            On::Outside(path) if path.len() >= MAX_PATH => {
                self.not_found(name, true);
                On::Open
            }
            On::Outside(path) => {
                if self.view.is_kotlin() {
                    // Properties can extend an object from outside, or the companion of a class.
                    let receiver = Ty::Outside(path.clone(), Args::NONE);
                    let all = self.extensions(name.name);
                    let found = self.extension_value(name, &receiver, Null::Never, &all, false);
                    if let Some(found) = found.filter(|_| self.last != Link::Outside) {
                        return On::Value(found);
                    }
                }
                self.say(name.span, Link::Outside);
                On::Outside(path.iter().copied().chain([name.name]).collect())
            }
            On::Open | On::OpenProperty(_) => {
                let value = Value::default();
                On::Value(self.value_field(&value, name))
            }
        }
    }

    /// `a.b.property` with the name of a package.
    fn top_value(&mut self, name: Ident, path: Vec<Name>) -> On {
        let (own, package) = path.split_last().unwrap_or((&name.name, &[]));
        let functions = self.view.functions_in(&package.into(), *own);
        let found = self.view.plain_all(&functions).into_iter();
        let mut found = found.filter(|found| is_value(found.info.kind));
        let is_open = functions.is_open || self.view.is_own(package);
        match (found.next(), found.next()) {
            (Some(found), None) => On::Value(self.link_value(name, &found, None)),
            (found, _) if is_open || found.is_some() => {
                self.not_found(name, true);
                On::Open
            }
            _ => {
                self.say(name.span, Link::Outside);
                On::Outside(path.into())
            }
        }
    }

    /// Kotlin excludes static members from value-qualified access.
    fn members_behind(&self, ty: &Ty, name: Name, reach: Reach) -> Candidates<'p> {
        let mut members = self.view.members_on(ty, name, reach);
        if self.view.is_kotlin() {
            members.found.retain(|found| !is_static(found));
        }
        members
    }

    /// Kotlin classes do not inherit static members for qualified access.
    pub(super) fn members_of(&self, class: Key, name: Name) -> Candidates<'p> {
        let mut members = self.view.members_of(class, name);
        let info = self.view.info(class);
        if info.is_some_and(|info| info.language == Language::Kotlin) && self.view.is_kotlin() {
            members.found.retain(|found| !is_java_static(found));
        }
        members
    }

    /// Separate static candidates for lookup after extensions. Only class scopes expose
    /// statics, and companion members shadow inherited Java statics.
    pub(super) fn members_at(
        &self,
        level: usize,
        name: Name,
    ) -> (Candidates<'p>, Vec<Candidate<'p>>) {
        let class = self.levels[level].class;
        let mut members = self.view.members(&self.this_at(level).ty, name);
        let all = std::mem::take(&mut members.found);
        let (mut statics, found) = all.into_iter().partition::<Vec<_>, _>(is_static);
        members.found = found;
        let info = class.and_then(|class| self.view.info(class));
        if info.is_none() {
            statics.clear();
        } else if !statics.is_empty()
            && let Some(companion) = class.and_then(|class| self.view.companion(class))
        {
            let companion = Ty::Class(companion, Args::NONE);
            if !self.view.members(&companion, name).found.is_empty() {
                statics.retain(|found| !is_java_static(found));
            }
        }
        (members, statics)
    }

    fn value_field(&mut self, value: &Value, name: Ident) -> Value {
        if value.ty == Ty::Nothing {
            // `Nothing` is a subtype of every type, so `TODO().name` has no clear receiver.
            self.not_found(name, true);
            return Value::default();
        }
        if !self.view.is_kotlin()
            && matches!(value.ty, Ty::Array(_))
            && name.name == Name::of("length")
        {
            self.say(name.span, Link::Outside);
            return Ty::Primitive(Primitive::Int).into();
        }
        let members = self.members_behind(&value.ty, name.name, value.reach());
        if let Some(found) = self.value_among(&members.found, name.name) {
            let is_value = |coder: &Self, other: &Candidate<'p>| {
                is_value(other.info.kind) && coder.accepts(other, &value.ty) != Likely::No
            };
            let found = std::slice::from_ref(&found);
            if self.is_rivaled_for_null(found, name.name, value.null, &is_value) {
                self.not_found(name, true);
                return Value::default();
            }
            return self.link_value(name, &found[0], value.stable.as_ref());
        }
        let mut is_open = members.is_open || self.is_lost(&value.ty, name.name);
        if self.view.is_kotlin() {
            let proto = self.proto_on(&value.ty, value.stable.as_ref());
            if self.view.proto_field(proto, name.name) {
                self.say(name.span, Link::Open);
                return Value::default();
            }
            let all = self.extensions(name.name);
            let found = self.extension_value(name, &value.ty, value.null, &all, members.is_open);
            if let Some(found) = found {
                return found;
            }
            is_open |= self.is_visible(name.name, true);
            is_open |= self.is_doubtful(&all, usize::MAX, &[], |other| {
                is_value(other.info.kind) && self.accepts(other, &value.ty) != Likely::No
            });
        }
        self.not_found(name, is_open);
        Value::default()
    }

    /// A missing member can indicate a lost smart cast, as after assigning to `Any`.
    /// Exclude explicit external imports and library types other than `Any`, whose
    /// member lists may be incomplete.
    pub(super) fn is_lost(&self, ty: &Ty, name: Name) -> bool {
        let is_added = |tier: &Rc<Tier<'p>>| tier.is_import && tier.is_outside;
        let is_known = |class: Key| class == self.view.known.object || !self.view.is_std(class);
        matches!(self.view.bound(ty), Ty::Class(class, _) if is_known(class))
            && !(self.view.is_kotlin() && self.tiers(name).iter().any(is_added))
    }

    /// Implicit receivers from innermost out, with static-only access where required.
    pub(super) fn around(&self) -> impl Iterator<Item = (&Level, bool)> {
        let mut is_static_only = false;
        self.levels.iter().rev().map(move |level| {
            let is_static_here = level.is_static_here(is_static_only);
            is_static_only |= level.hides_outer;
            (level, is_static_here)
        })
    }

    /// Member extensions of implicit receivers precede top-level extensions.
    pub(super) fn extensions(&self, name: Name) -> Extensions<'p> {
        let members = self.view.functions_in(&path_of(BUILTIN), name).near;
        let members = members.iter().filter_map(|key| self.view.plain(*key));
        let mut all = Extensions {
            members: members.collect(),
            ..Extensions::default()
        };
        let locals = self
            .locals_named(name)
            .filter_map(|(_, local)| match local {
                Local::Function { key, .. } => self.view.plain(*key),
                Local::Variable { .. } => None,
            });
        for found in locals {
            if extends(&found) {
                all.tiers.push(Rc::new(Tier {
                    found: vec![found],
                    ..Tier::default()
                }));
            }
        }
        for (level, is_static_only) in self.around() {
            let mut members = self.view.members(&level.ty, name);
            if is_static_only {
                members.found.retain(is_static);
                members.is_open = false;
            }
            let mut found = members.found;
            found.retain(extends);
            if !found.is_empty() || members.is_cut {
                all.tiers.push(Rc::new(Tier {
                    found,
                    is_open: members.is_cut,
                    ..Tier::default()
                }));
            }
            if members.is_open && !level.is_foreign && all.certain.is_none() {
                all.certain = Some(all.tiers.len());
            }
        }
        if all.certain.is_some() {
            match self.view.ask(Question::Extensions(name)) {
                Some(Answer::Keys(keys)) => {
                    let possible = keys.iter().filter_map(|key| self.view.plain(*key));
                    all.possible.extend(possible);
                }
                Some(_) => all.tiers.push(Rc::new(Tier {
                    is_open: true,
                    ..Tier::default()
                })),
                None => {}
            }
        }
        all.tiers.extend(self.tiers(name).iter().cloned());
        all
    }

    /// An incomplete nearer receiver can hide a lower-priority extension.
    fn is_doubtful(
        &self,
        all: &Extensions<'p>,
        index: usize,
        found: &[Candidate<'p>],
        fits: impl Fn(&Candidate<'p>) -> bool,
    ) -> bool {
        if all.certain.is_none_or(|certain| index < certain) || all.possible.is_empty() {
            return false;
        }
        let known = |found: &Candidate<'p>| {
            let expected = self.view.expected(found.key, found.info.flags);
            expected.unwrap_or(found.key)
        };
        let found = found.iter().map(known).collect::<Vec<_>>();
        let mut possible = all.possible.iter();
        !self.view.spend(found.len() * possible.len())
            || possible.any(|other| !found.contains(&known(other)) && fits(other))
    }

    pub(super) fn assigned_field(&mut self, on: On, name: Ident) -> Value {
        if let On::Value(value) = &on {
            let view = self.view;
            let members = view.members_on(&value.ty, name.name, value.reach());
            let members = members.found;
            let setter = members.iter().find(|found| {
                found.info.kind == MemberKind::Method
                    && found.info.name != name.name
                    && found.info.values.len() == 1
            });
            // Without a getter it is not a property.
            if let Some(found) = setter
                && self
                    .value_among(&members, name.name)
                    .is_some_and(|found| found.info.kind == MemberKind::Method)
            {
                self.say_member(name, found);
                let ty = found.types.and_then(|types| types.values.first());
                let ty = ty.map(|ty| ty.with(found.parameters, &found.args));
                return ty.unwrap_or_default().into();
            }
        }
        let found = self.field(on, name, false);
        self.value_of(found)
    }

    fn class_field(&mut self, class: Key, name: Ident, is_type_allowed: bool) -> On {
        let view = self.view;
        let Some(info) = view.info(class) else {
            self.not_found(name, true);
            return On::Open;
        };
        let is_kotlin = view.is_kotlin();
        if is_kotlin && let Some(nested) = view.nested(class, name.name) {
            self.say(name.span, view.link(&nested));
            return self.on_type(nested);
        }
        let own = self.members_of(class, name.name);
        if let Some(found) = self.value_among(&own.found, name.name)
            && (!is_kotlin || info.kind == ClassKind::Object || is_static(&found))
        {
            return On::Value(self.link_value(name, &found, None));
        }
        if !is_kotlin && name.name == Name::of("INSTANCE") && info.kind == ClassKind::Object {
            self.say(name.span, view.link_to(class));
            return Ty::Class(class, Args::NONE).into();
        }
        let mut is_open = own.is_open;
        // Java can access static companion fields through the class or a subclass.
        let companions = (!is_kotlin).then(|| self.companions(class));
        for ty in companions.into_iter().flatten() {
            let found = view.members(&ty, name.name);
            is_open |= found.is_open;
            if let Some(found) = self.value_among(&found.found, name.name) {
                return On::Value(self.link_value(name, &found, None));
            }
        }
        if (is_type_allowed || is_kotlin)
            && let Some(nested) = view.nested_behind(class, name.name)
        {
            self.say(name.span, view.link(&nested));
            return self.on_type(nested);
        }
        if is_kotlin {
            if let Some(entries) = self.entries(class, name) {
                return entries.into();
            }
            let object = self.object(class);
            if !object.ty.is_unknown() {
                return On::Value(self.value_field(&object, name));
            }
            if let Some(companion) = view.foreign_companion(class) {
                let companion = Ty::Outside(companion, Args::NONE);
                let all = self.extensions(name.name);
                let value = self.extension_value(name, &companion, Null::Never, &all, false);
                if let Some(value) = value {
                    return On::Value(value);
                }
            }
        }
        self.not_found(
            name,
            is_open || is_kotlin && self.is_visible(name.name, true),
        );
        On::Open
    }

    // Calls.

    pub(super) fn callable<'f>(
        found: impl IntoIterator<Item = &'f Candidate<'p>>,
        name: Name,
        is_kotlin: bool,
    ) -> Vec<Candidate<'p>>
    where
        'p: 'f,
    {
        let all = found.into_iter().filter(|found| match found.info.kind {
            MemberKind::Method => {
                // `getX` is known under `x` too, but not for calls.
                found.info.name == name || found.info.language == crate::ast::Language::Kotlin
            }
            MemberKind::Property => !is_kotlin && found.info.is_known_as(name),
            _ => !is_kotlin && found.info.is_component(),
        });
        let mut all = all.cloned().collect::<Vec<_>>();
        if all.len() > 1 && all.iter().any(|found| found.info.is_component()) {
            // A data class can explicitly declare a component method.
            let is_written = |found: &Candidate<'p>| {
                found.info.kind == MemberKind::Method && found.info.values.is_empty()
            };
            if all.iter().any(is_written) {
                all.retain(|found| !found.info.is_component());
            }
        }
        all
    }

    pub(super) fn call_by_name(&mut self, call: &Call, is_alone: bool, is_qualifier: bool) -> On {
        let name = call.name;
        let types = call.types.iter().map(|ty| self.ty(*ty)).collect::<Vec<_>>();
        let mut calling = self.calling(name, &types, &call.arguments, call.has_trailing);
        calling.opening = call.opening;
        calling.is_alone = is_alone;
        calling.is_qualifier = is_qualifier;
        self.null = Null::Unknown;
        self.implied = None;
        let before = std::mem::take(&mut self.doubt);
        let ty = match self.view.is_kotlin() {
            true => {
                let ty = self.kotlin_call(&mut calling);
                self.require(&calling);
                ty
            }
            false => self.java_call(&calling),
        };
        self.doubt = before;
        On::Value(self.result(ty))
    }

    fn java_call(&mut self, calling: &Calling) -> Ty {
        let name = calling.name;
        let mut is_open = false;
        for index in (0..self.levels.len()).rev() {
            let ty = self.levels[index].ty.clone();
            let members = self.view.members(&ty, name.name);
            let found = Self::callable(&members.found, name.name, false);
            is_open |= members.is_open;
            let class = self.levels[index].class;
            if let Some(ty) = class.and_then(|class| self.call_enum(class, calling)) {
                return ty;
            }
            if found.is_empty() {
                self.doubt = self.doubt.max(self.doubt_of(index, members.is_open));
                continue;
            }
            // A class further outside is only used if this one has nothing with the name.
            return self.call_one_of(found, Some(&ty), calling, members.more());
        }
        let imports = self.static_imports(name.name);
        let found = Self::callable(&imports.found, name.name, false);
        if imports.is_open && found.iter().any(|found| !found.info.is_std) {
            self.not_found(name, true);
            self.loose(calling);
            return Ty::Unknown;
        }
        if !found.is_empty() {
            self.trust(&imports);
            return self.call_one_of(found, None, calling, More::Nothing);
        }
        self.not_found(name, is_open || self.view.declares(name.name));
        self.loose(calling);
        Ty::Unknown
    }

    fn can_be_other(
        &self,
        found: &Candidate<'p>,
        among: &[Candidate<'p>],
        receiver: Option<&Ty>,
        calling: &Calling,
        more: More,
    ) -> bool {
        match more {
            // After excluding instance overloads, Java's sole-candidate shortcut in `choose`
            // is not proof that a Kotlin static bridge accepts the supplied arguments.
            More::Nothing if !self.view.is_kotlin() && found.info.flags.has(Flags::JVM_STATIC) => {
                return self.fits(found, calling) != Likely::Yes;
            }
            More::Nothing => return false,
            More::Project => return !self.is_exact(found, calling),
            More::Library => {}
        }
        let fits = self.fits(found, calling);
        if fits != Likely::Maybe {
            return fits == Likely::No;
        }
        // An unknown argument alone need not hide a fixed-arity method declared
        // on the receiver itself just because its base is external.
        let (Some(Ty::Class(class, _)), Some(types)) = (receiver, found.types) else {
            return true;
        };
        let info = found.info;
        let direct = info.owner == Some(*class)
            && !info.is_std
            && info.values.len() == calling.count()
            && !info.values.iter().any(|value| value.is_vararg)
            && types.values.iter().all(Ty::is_complete);
        if !direct {
            return true;
        }
        let args = calling.passed.as_slice();
        if info.language == Language::Java {
            if among.len() != 1 {
                return true;
            }
            // The hierarchy between two library classes may be missing. Accept this
            // uncertainty for a sole Java static method, not to rank overloads.
            let external = |ty: &Ty| match ty {
                Ty::Outside(path, args) => path.len() > 1 && args.is_empty(),
                _ => false,
            };
            let mut pairs = args.iter().zip(&types.values);
            let static_call = !self.view.is_kotlin()
                && is_static(found)
                && pairs.all(|(arg, wanted)| {
                    matches!(&arg.what, What::Value(value)
                        if value.ty == *wanted || external(&value.ty) && external(wanted))
                });
            return !static_call
                && !args
                    .iter()
                    .any(|arg| matches!(&arg.what, What::Value(value) if value.ty.is_unknown()));
        }

        // Kotlin overrides often delegate on `this`: f(x) calls f(x, make(...)).
        // Require an exact positional prefix and an unknown final value.
        let (Owner::Member(index), [prefix @ .., last]) = (self.place.owner, args) else {
            return true;
        };
        let here = self.view.keys.members[index.at()];
        let wanted = types.values.iter().zip(&types.values_null);
        let mut passed = prefix.iter().zip(wanted);
        let delegates = self.view.is_kotlin()
            && info.flags.has(Flags::OVERRIDE)
            && info.parameters.is_empty()
            && matches!(calling.stable.as_deref(), Some([Step::This(_)]))
            && !prefix.is_empty()
            && matches!(&last.what, What::Value(value) if value.ty.is_unknown())
            && args.iter().all(|arg| arg.name.is_none() && !arg.is_spread)
            && passed.all(|(arg, (ty, null))| {
                matches!(&arg.what, What::Value(value) if value.ty == *ty && value.null == *null)
            })
            && among.iter().any(|other| {
                other.key == here && other.info.owner == info.owner && other.info.values.len() == prefix.len()
            });
        // Even a different arity can compete through defaults or varargs.
        !delegates
            || !self.view.spend(among.len() * calling.steps())
            || among
                .iter()
                .any(|other| other.key != found.key && self.places(other, calling).is_some())
    }

    /// A low-priority overload must yield to other applicable candidates in the same scope.
    fn is_last(
        &self,
        found: &Candidate<'p>,
        among: &[Candidate<'p>],
        receiver: Option<&Ty>,
        calling: &Calling,
    ) -> bool {
        if !found.info.flags.has(Flags::LAST) || !self.view.is_kotlin() {
            return false;
        }
        let name = calling.name.name;
        let mut others = self.all_functions(name).found;
        others.extend_from_slice(among);
        others.extend(
            receiver
                .into_iter()
                .flat_map(|on| self.view.members(on, name).found),
        );
        !self.view.spend(others.len() * calling.steps())
            || others.iter().any(|other| {
                !other.info.flags.has(Flags::LAST)
                    && self.fits(other, calling) != Likely::No
                    && receiver.is_none_or(|receiver| {
                        !extends(other) || self.accepts(other, receiver) != Likely::No
                    })
            })
    }

    fn call_one_of(
        &mut self,
        found: Vec<Candidate<'p>>,
        receiver: Option<&Ty>,
        calling: &Calling,
        more: More,
    ) -> Ty {
        let choice = self.choose(&found, receiver, calling);
        self.call_chosen(choice, &found, receiver, calling, more)
    }

    fn call_chosen(
        &mut self,
        choice: Choice<'p>,
        found: &[Candidate<'p>],
        receiver: Option<&Ty>,
        calling: &Calling,
        more: More,
    ) -> Ty {
        match choice {
            // An unknown overload can still be more specific.
            Choice::One(only)
                if self.can_be_other(&only, found, receiver, calling, more)
                    || self.is_last(&only, found, receiver, calling) =>
            {
                self.not_found(calling.name, true);
                self.loose(calling);
                Ty::Unknown
            }
            Choice::One(found) => {
                // Fragment's bundled signature leaves some interfaces unmodeled. Don't
                // extend this trust to a project class inheriting an unknown library API.
                let known_bases = |level: &Level| {
                    let Ty::Class(class, _) = level.ty else {
                        return false;
                    };
                    let above = self.view.above(class);
                    !above.is_open
                        || above.classes.iter().all(|(key, _)| {
                            let Some((info, Some(types))) = self.view.header(*key) else {
                                return false;
                            };
                            info.is_std
                                || self.view.spend(types.supers.len())
                                    && types.supers.iter().all(|ty| matches!(ty, Ty::Class(..)))
                        })
                };
                // Keep the selected stdlib signature for a lazy delegate or a single
                // project value. A competing declaration or parse gap blocks both.
                let keeps_type = |arg: &Passed| {
                    let info = found.info;
                    let kotlin = Name::of("kotlin");
                    if calling.has_trailing {
                        return info.name == Name::of("lazy")
                            && info.package.as_ref() == [kotlin]
                            && matches!(self.place.owner, Owner::Member(index)
                                if self.view.facts.members[index.at()].flags.has(Flags::DELEGATED));
                    }
                    let check =
                        info.name == Name::of("checkNotNull") && info.package.as_ref() == [kotlin];
                    let list = info.name == Name::of("listOf")
                        && info.package.as_ref() == [kotlin, Name::of("collections")];
                    let imports = &self.view.facts.imports;
                    (check || list)
                        && !calling.has_receiver
                        && calling.types.is_empty()
                        && arg.name.is_none()
                        && !arg.is_spread
                        && matches!(&arg.what, What::Value(value)
                            if self.view.declared_class(&value.ty).is_some() && value.ty.is_complete())
                        && self.view.spend(imports.len())
                        && !imports.iter().any(|import| import.is_star)
                        && self.levels.iter().all(known_bases)
                };
                if self.doubt == Doubt::Library
                    && !found.is_doubtful
                    && found.info.is_std
                    && found.info.is_top
                    && let [only] = &*calling.passed
                    && keeps_type(only)
                    && self.local(calling.name.name).is_none()
                    && !self.view.declares(calling.name.name)
                {
                    self.say(calling.name.span, Link::Outside);
                } else {
                    self.say_member(calling.name, &found);
                }
                if self.last == Link::Open {
                    self.loose(calling);
                    return Ty::Unknown;
                }
                self.apply(&found, receiver, calling)
            }
            Choice::Open(among) => {
                let is_std = among.iter().all(|found| found.info.is_std);
                match is_std {
                    true if among.iter().any(|found| found.is_veiled) => {
                        self.say_veiled(calling.name);
                    }
                    true => self.say(calling.name.span, Link::Outside),
                    false => self.not_found(calling.name, true),
                }
                self.apply_any(&among, calling)
            }
            Choice::None => {
                // Bundled signatures can omit library overloads.
                let is_std = found.iter().all(|found| found.info.is_std);
                self.not_found(calling.name, !is_std || more != More::Nothing);
                self.loose(calling);
                Ty::Unknown
            }
        }
    }

    fn try_call(
        &mut self,
        found: Vec<Candidate<'p>>,
        receiver: Option<&Ty>,
        calling: &Calling,
        more: More,
    ) -> Option<Ty> {
        if found.is_empty() {
            return None;
        }
        match self.choose(&found, receiver, calling) {
            Choice::None => None,
            choice => Some(self.call_chosen(choice, &found, receiver, calling, more)),
        }
    }

    fn call_local(&mut self, calling: &Calling) -> Option<Ty> {
        let name = calling.name;
        let locals = self.locals_named(name.name);
        let locals = locals.map(|(number, local)| (number, local.clone()));
        let locals = locals.collect::<Vec<_>>();
        let mut last = None;
        for (index, (number, local)) in locals.iter().enumerate() {
            let rest = &locals[index + 1..];
            let (ty, null) = match local {
                Local::Function { scope, .. } if last == Some(*scope) => continue,
                Local::Function { scope, .. } => {
                    last = Some(*scope);
                    let same = locals[index..].iter().filter_map(|(_, local)| match local {
                        Local::Function { key, scope: other } if other == scope => Some(*key),
                        _ => None,
                    });
                    let found = self.plain_functions(same);
                    let is_unclear = self.is_unclear(&found, calling, |coder| {
                        let rest = rest.iter().filter_map(|(_, local)| match local {
                            Local::Function { key, .. } => Some(*key),
                            Local::Variable { .. } => None,
                        });
                        let mut others = coder.all_functions(name.name);
                        others.found.extend(coder.plain_functions(rest));
                        others
                    });
                    if is_unclear {
                        self.not_found(name, true);
                        self.loose(calling);
                        return Some(Ty::Unknown);
                    }
                    if let Some(ty) = self.try_call(found, None, calling, More::Nothing) {
                        return Some(ty);
                    }
                    continue;
                }
                Local::Variable { ty, null, .. } => (ty, *null),
            };
            let has_more = || {
                let mut rest = rest.iter();
                rest.any(|(_, local)| match local {
                    Local::Function { .. } => true,
                    Local::Variable { ty, .. } => self.can_invoke(ty, calling) != Likely::No,
                })
            };
            let is_invoked = match self.can_invoke(ty, calling) {
                Likely::No => Some(false),
                _ if self.is_rivaled_as_null(null, name.name)
                    || null == Null::Can && has_more() =>
                {
                    None
                }
                Likely::Maybe => match self.has_function(name.name) {
                    _ if has_more() => None,
                    Likely::No => Some(true),
                    // Prefer a known function to a value with no known function signature.
                    Likely::Yes if !matches!(ty, Ty::Unknown | Ty::Function { .. }) => Some(false),
                    _ => None,
                },
                Likely::Yes => Some(true),
            };
            match is_invoked {
                None => {
                    self.say(name.span, Link::Open);
                    self.loose(calling);
                    return Some(Ty::Unknown);
                }
                Some(true) => {
                    let value = self.use_local(name, *number);
                    return Some(self.invoke(&value.ty, calling));
                }
                Some(false) => {}
            }
        }
        None
    }

    /// Local functions without extension receivers.
    fn plain_functions(&self, keys: impl Iterator<Item = Key>) -> Vec<Candidate<'p>> {
        let found = keys.filter_map(|key| self.view.plain(key));
        found.filter(|found| !extends(found)).collect()
    }

    /// Candidates for an unqualified call.
    fn all_functions(&self, name: Name) -> Candidates<'p> {
        let mut all = self.constructors_named(name);
        all.found.extend(Self::callable_in(&self.tiers(name), name));
        for level in &self.levels {
            let members = self.view.members(&level.ty, name);
            all.found.extend(Self::callable(&members.found, name, true));
        }
        all
    }

    fn kotlin_call(&mut self, calling: &mut Calling) -> Ty {
        let name = calling.name;
        if let Some(ty) = self.call_local(calling) {
            return ty;
        }
        let tiers = self.tiers(name.name);
        let mut extensions = None;
        let mut is_static_only = false;
        let mut is_open = false;
        let mut is_unfinished = false;
        for index in (0..self.levels.len()).rev() {
            let level = self.levels[index].clone();
            let this = self.this_at(index);
            let receiver = this.ty;
            let (members, statics) = self.members_at(index, name.name);
            is_unfinished |= self.is_unfinished(&level);
            let mut found = Self::callable(&members.found, name.name, true);
            is_open |= members.is_open && !level.is_foreign;
            let is_static_here = level.is_static_here(is_static_only);
            found.retain(|found| !extends(found) && !is_static_here);
            if !is_static_here && let Some(ty) = self.call_data(&receiver, &found, calling) {
                return ty;
            }
            let later = |coder: &mut Self| {
                let mut others = coder.constructors_named(name.name);
                others
                    .found
                    .extend(Self::callable(&statics, name.name, true));
                others.found.extend(Self::callable_in(&tiers, name.name));
                let mut tiers = tiers.iter();
                others.is_open |= tiers.any(|tier| tier.is_import && tier.is_outside);
                for level in &coder.levels[..index] {
                    let members = coder.view.members(&level.ty, name.name);
                    let more = Self::callable(&members.found, name.name, true);
                    others.found.extend(more);
                }
                others
            };
            calling.on = this.null;
            calling.stable = this.stable;
            let can_be_null = calling.on == Null::Can && {
                let mut others = later(self);
                others.found.retain(|other| !extends(other));
                others.is_open
                    || others
                        .found
                        .iter()
                        .any(|other| self.fits(other, calling) != Likely::No)
            };
            let fits_too = |coder: &Self, other: &Candidate<'p>| {
                coder.accepts(other, &receiver) != Likely::No
                    && coder.fits(other, calling) != Likely::No
            };
            if can_be_null && !found.is_empty()
                || self.is_rivaled_for_null(&found, name.name, calling.on, &fits_too)
                || self.is_unclear(&found, calling, later)
                || self.is_rivaled(&found, &members.found, calling)
            {
                self.not_found(name, true);
                self.loose(calling);
                return Ty::Unknown;
            }
            if let Some(ty) = self.try_call(found, Some(&receiver), calling, members.more()) {
                // An unknown argument could select an unindexed base overload. Hint only
                // at the innermost class's own private method or protected abstract hook,
                // never an outer receiver or a subclass implementation.
                if self.last == Link::Open
                    && !self.is_operator
                    && members.more() == More::Library
                    && index + 1 == self.levels.len()
                    && let Some(class) = level.class
                    && let [only] = members.found.as_slice()
                    && only.info.owner == Some(class)
                    && only.info.name == name.name
                    && (only.info.flags.has(Flags::PRIVATE)
                        || only.info.flags.has(Flags::PROTECTED)
                            && only.info.flags.has(Flags::ABSTRACT))
                    && !only.is_doubtful
                    && self.local(name.name).is_none()
                    && only.info.parameters.is_empty()
                    && only.info.values.len() == calling.count()
                    && self.view.spend(calling.steps())
                    && !only.info.values.iter().any(|param| param.is_vararg)
                    && let Some(types) = only.types
                    && types.values.iter().all(Ty::is_complete)
                    && calling.passed.iter().all(|arg| {
                        arg.name.is_none() && !arg.is_spread && matches!(arg.what, What::Value(_))
                    })
                    && calling
                        .passed
                        .iter()
                        .any(|arg| matches!(&arg.what, What::Value(value) if value.ty.is_unknown()))
                {
                    self.sink.candidate(name.span, only.key);
                }
                return ty;
            }
            if !is_static_here
                && let Some(value) = self.value_among(&members.found, name.name)
                && value.info.kind != MemberKind::Method
                && !self.is_itself(&value)
                && let is_invoked @ (Likely::Yes | Likely::Maybe) =
                    self.can_invoke(&self.type_of(value.key), calling)
            {
                return self.invoke_value(&value, is_invoked, calling);
            }
            let doubt = self.doubt;
            if members.is_open && !level.is_possible {
                self.doubt = self.doubt.max(self.doubt_in(&receiver));
            }
            if let Some(class) = level.class
                && let Some(ty) = self.call_enum(class, calling)
            {
                return ty;
            }
            if !is_static_here
                && !level.is_possible
                && let Some(ty) = {
                    let all = extensions.get_or_insert_with(|| self.extensions(name.name));
                    self.call_extension(&receiver, &all.clone(), calling, None)
                }
            {
                return ty;
            }
            if !statics.is_empty() {
                let raised = std::mem::replace(&mut self.doubt, doubt);
                let mut found = Self::callable(&statics, name.name, true);
                found.retain(|found| !extends(found));
                if self.is_unclear(&found, calling, later)
                    || self.is_rivaled(&found, &statics, calling)
                {
                    self.not_found(name, true);
                    self.loose(calling);
                    return Ty::Unknown;
                }
                if let Some(ty) = self.try_call(found, Some(&receiver), calling, members.more()) {
                    return ty;
                }
                if let Some(value) = self.value_among(&statics, name.name)
                    && !self.is_itself(&value)
                    && let is_invoked @ (Likely::Yes | Likely::Maybe) =
                        self.can_invoke(&self.type_of(value.key), calling)
                {
                    return self.invoke_value(&value, is_invoked, calling);
                }
                self.doubt = raised;
            }
            is_static_only |= self.hides_outer(index);
            self.doubt = self.doubt.max(self.doubt_of(index, members.is_open));
        }
        let can_mean = |found: &Meaning| self.can_make(found, calling);
        let view = self.view;
        let meaning = view.find_type_for(self.place, name.name, &can_mean);
        let class = match self.on_type(meaning.clone()) {
            On::Class(class) => Some(class),
            _ => None,
        };
        // An object around the code can have an inner class with the name.
        let mut levels = self.levels.iter().filter(|level| level.class.is_none());
        let inner = levels.find_map(|level| self.inner_class(&level.ty, name.name));
        match (inner, class) {
            (Some(inner), None) => {
                self.say(name.span, self.view.link_to(inner));
                return self.construct_class(inner, calling);
            }
            (Some(inner), Some(class)) if inner != class => {
                self.not_found(name, true);
                self.loose(calling);
                return Ty::Unknown;
            }
            _ => {}
        }
        if (self.doubt != Doubt::None || self.levels.iter().any(|level| level.is_foreign))
            && class.is_none()
        {
            let all = self.extensions(name.name);
            if let Some(ty) = self.call_extension(&Ty::Unknown, &all, calling, Some(true)) {
                // An unknown lambda may supply a receiver, not necessarily this one. A
                // unique visible package extension is a search hint, never a type or link.
                if self.last == Link::Open
                    && !self.is_operator
                    && let Some(level) = self.levels.last()
                    && level.is_possible
                    && level.proto.is_none()
                    && all.possible.is_empty()
                    && all.members.is_empty()
                    && let [tier] = all.tiers.as_slice()
                    && !tier.is_open
                    && !tier.is_import
                    && let [only] = tier.found.as_slice()
                    && only.info.is_top
                    && !only.info.is_std
                    && !only.is_far
                    && only.info.package == self.view.keys.package
                    && only.info.kind == MemberKind::Method
                    && let Some(receiver) = only.types.and_then(|types| types.receiver.as_deref())
                    && !receiver.is_unknown()
                    && (!level.is_foreign || self.view.is_foreign(receiver))
                    && self.view.spend(calling.steps())
                    && self.fits(only, calling) == Likely::Yes
                {
                    self.sink.candidate(name.span, only.key);
                }
                return ty;
            }
        }
        for (index, tier) in tiers.iter().enumerate() {
            let mut found = Self::callable(&tier.found, name.name, true);
            found.retain(|found| !extends(found));
            let mut is_unknown = tier.is_open;
            if let (Some(class), false) = (class, found.is_empty())
                && self.takes_types(&meaning, class, calling)
            {
                // Functions can have the name of the class that they return.
                let constructors = self.constructors(class);
                is_unknown |= constructors.is_open;
                let is_far = found.iter().any(|found| found.is_far) && self.view.is_far(class);
                let constructors = constructors.found.into_iter();
                found.extend(constructors.map(|found| Candidate { is_far, ..found }));
            }
            let is_unclear = self.is_unclear(&found, calling, |_| {
                let mut others = Self::callable_in(&tiers[index + 1..], name.name);
                others.retain(|found| !extends(found));
                Candidates {
                    found: others,
                    is_open: tiers[index + 1..].iter().any(|tier| tier.is_open),
                    ..Candidates::default()
                }
            });
            if is_unclear || is_unknown {
                self.not_found(name, true);
                self.loose(calling);
                return Ty::Unknown;
            }
            self.trust(tier);
            if let Some(ty) = self.try_call(found, None, calling, More::Nothing) {
                // Without argument names, require an exact fixed-arity match on
                // immutable values captured from the immediately enclosing lambda.
                let captured = |arg: &Passed| {
                    let What::Value(value) = &arg.what else {
                        return false;
                    };
                    let Some([Step::Local(number)]) = value.stable.as_deref() else {
                        return false;
                    };
                    arg.name.is_none()
                        && value.null != Null::Can
                        && value.ty.is_complete()
                        && matches!(self.locals.get(*number as usize),
                            Some(Local::Variable { level, is_fixed: true, .. })
                            if *level + 1 == self.levels.len())
                };
                // A library receiver can hide even the sole applicable package function.
                // Keep the call open and its result untyped.
                if self.doubt == Doubt::Library
                    && !self.is_operator
                    && let Some(level) = self.levels.last()
                    && !level.is_written
                    && level.proto.is_none()
                    && matches!(&meaning, Meaning::Outside(path) if path.len() == 1)
                    && tiers.len() == 1
                    && !tier.is_import
                    && let [only] = tier.found.as_slice()
                    && only.info.is_top
                    && !only.info.is_std
                    && !only.is_far
                    && !only.is_doubtful
                    && only.info.package == self.view.keys.package
                    && !calling.passed.is_empty()
                    && (calling.passed.iter().all(|arg| arg.name.is_some())
                        && (level.is_possible
                            || matches!(&level.ty, Ty::Outside(path, _) if path.len() > 1))
                        || level.is_possible
                            && calling.count() > 1
                            && calling.count() == only.info.values.len()
                            && matches!(self.levels.as_slice(), [.., outer, _]
                                if outer.is_possible && outer.proto.is_none())
                            && self.view.spend(calling.steps())
                            && !only.info.values.iter().any(|param| param.is_vararg)
                            && calling.passed.iter().all(captured)
                            && self.is_exact(only, calling))
                    && self.local(name.name).is_none()
                    && !self.is_shared(name.name, only.key)
                {
                    self.sink.candidate(name.span, only.key);
                }
                return ty;
            }
            let mut values = tier.found.iter();
            let value = values.find(|found| is_value(found.info.kind) && !extends(found));
            let value = value.filter(|value| !self.is_itself(value));
            let value = value.map(|value| {
                let ty = self.type_of(value.key);
                (value, self.can_invoke(&ty, calling))
            });
            if let Some((value, is_invoked)) = value.filter(|(_, likely)| *likely != Likely::No) {
                let others = || Self::callable_in(&tiers[index + 1..], name.name);
                if is_invoked == Likely::Maybe && others().iter().any(|other| !extends(other)) {
                    self.not_found(name, true);
                    self.loose(calling);
                    return Ty::Unknown;
                }
                return self.invoke_value(value, Likely::Yes, calling);
            }
            if tier.is_open {
                self.not_found(name, true);
                self.loose(calling);
                return Ty::Unknown;
            }
            if tier.is_import && tier.is_outside {
                // If what is imported does not fit, Kotlin looks further.
                let mut others = Self::callable_in(&tiers[index + 1..], name.name);
                others.retain(|other| {
                    !other.info.is_std && !extends(other) && self.fits(other, calling) != Likely::No
                });
                let has_other = is_unfinished
                    || !others.is_empty()
                    || self
                        .view
                        .class_in(&self.view.keys.package, name.name)
                        .is_some();
                self.not_found(name, has_other);
                self.loose(calling);
                return Ty::Unknown;
            }
        }
        if let Some(class) = class {
            let link = self.view.link(&meaning);
            self.say(name.span, link);
            return self.construct_class(class, calling);
        }
        match meaning {
            Meaning::Outside(path) if path.len() > 1 => {
                // An annotation cannot be called, and does not hide a class of the package.
                let own = self.view.class_in(&self.view.keys.package, name.name);
                self.not_found(name, own.is_some());
                self.loose(calling);
                Ty::Outside(path, Args::NONE)
            }
            _ => {
                let mut levels = self.levels.iter();
                let is_foreign = !is_open
                    && meaning != Meaning::Open
                    && self.doubt == Doubt::None
                    && levels.any(|level| level.is_foreign)
                    && !self.is_visible(name.name, false)
                    && !self.view.has_gap(name.name);
                self.not_found(name, !is_foreign);
                let shape = self.foreign_shape(calling, is_foreign);
                self.loose_like(calling, &shape);
                Ty::Unknown
            }
        }
    }

    fn callable_in(tiers: &[Rc<Tier<'p>>], name: Name) -> Vec<Candidate<'p>> {
        Self::callable(tiers.iter().flat_map(|tier| &tier.found), name, true)
    }

    fn can_make(&self, found: &Meaning, calling: &Calling) -> bool {
        let On::Class(class) = self.on_type(found.clone()) else {
            return true;
        };
        let constructors = self.constructors(class);
        let Some(info) = self.view.info(class) else {
            return true;
        };
        let invoke = Name::of("invoke");
        // An inner class requires an enclosing instance.
        let mut levels = self.levels.iter();
        if info.flags.has(Flags::INNER)
            && let Some(outer) = info.owner
            && levels.all(|level| {
                self.view
                    .is_subtype(&level.ty, &Ty::Class(outer, Args::NONE))
                    == Likely::No
            })
        {
            return false;
        }
        // Only an enum itself makes its constants.
        self.takes_types(found, class, calling)
            && !matches!(
                info.kind,
                ClassKind::Enum | ClassKind::Object | ClassKind::Interface
            )
            && (constructors.is_open
                || calling.count() == 0 && !self.view.has_constructor(class)
                || !self.view.spend(constructors.found.len() * calling.steps())
                || constructors
                    .found
                    .iter()
                    .any(|found| self.fits(found, calling) != Likely::No))
            || calling.is_function() && self.is_functional(class)
            || {
                let object = self
                    .view
                    .companion(class)
                    .or((info.kind == ClassKind::Object).then_some(class));
                object.is_some_and(|object| {
                    let object = Ty::Class(object, Args::NONE);
                    self.can_invoke(&object, calling) != Likely::No
                        || self.view.members(&object, invoke).is_open
                })
            }
    }

    /// Check whether a lambda can construct a functional interface.
    fn is_functional(&self, class: Key) -> bool {
        self.view.info(class).is_some_and(|info| {
            info.kind == ClassKind::Interface
                && match info.language {
                    Language::Kotlin => info.flags.has(Flags::FUN),
                    Language::Java => {
                        info.is_std
                            || self.view.above(class).is_open
                            || self
                                .view
                                .function_type(&Ty::Class(class, Args::NONE))
                                .is_some()
                    }
                }
        })
    }

    /// Check explicit type argument count against the alias, which can differ from its class.
    fn takes_types(&self, found: &Meaning, class: Key, calling: &Calling) -> bool {
        let info = self.view.info(class);
        calling.types.is_empty()
            || matches!(found, Meaning::Alias(_))
            || info.is_none_or(|info| calling.types.len() == info.parameters.len())
    }

    fn constructors_named(&self, name: Name) -> Candidates<'p> {
        match self.on_type(self.view.find_type(self.place, name)) {
            On::Class(class) => self.constructors(class),
            _ => Candidates::default(),
        }
    }

    /// Incomplete argument types may allow a candidate in a later scope to win.
    fn is_unclear(
        &mut self,
        found: &[Candidate<'p>],
        calling: &Calling,
        others: impl FnOnce(&mut Self) -> Candidates<'p>,
    ) -> bool {
        let steps = calling.steps();
        let mut best = Likely::No;
        for found in found {
            if !self.view.spend(steps) {
                return true;
            }
            best = best.max(self.fits(found, calling));
            if best == Likely::Yes {
                // A bound reference may fit only a function in a later scope.
                if !calling.has_unknown_reference() {
                    return false;
                }
                break;
            }
        }
        if best == Likely::No {
            return false;
        }
        let others = others(self);
        others.is_open
            || !self.view.spend(others.found.len() * steps)
            || others.found.iter().any(|other| {
                found.iter().all(|found| found.key != other.key)
                    && self.fits(other, calling) != Likely::No
            })
    }

    /// Check for a callable value competing with methods in the same class.
    fn is_rivaled(
        &self,
        found: &[Candidate<'p>],
        among: &[Candidate<'p>],
        calling: &Calling,
    ) -> bool {
        let value = self.value_among(among, calling.name.name);
        let value = value.filter(|value| value.info.kind != MemberKind::Method);
        let Some(value) = value.filter(|_| !found.is_empty()) else {
            return false;
        };
        let ty = self.type_of(value.key);
        // Do not assume an unknown or external value is callable.
        !matches!(ty, Ty::Unknown | Ty::Outside(..))
            && self.can_invoke(&ty, calling) != Likely::No
            && (!self.view.spend(found.len() * calling.steps())
                || found
                    .iter()
                    .any(|found| self.fits(found, calling) != Likely::No))
    }

    /// Check for competing nullable-receiver extensions. Library candidates such as
    /// `toString` compete only when the receiver is known to be nullable.
    pub(super) fn is_rivaled_for_null(
        &self,
        found: &[Candidate<'p>],
        name: Name,
        null: Null,
        fits: &dyn Fn(&Self, &Candidate<'p>) -> bool,
    ) -> bool {
        if null == Null::Never || found.is_empty() || !self.view.is_kotlin() {
            return false;
        }
        if found.iter().all(|found| takes_null(found) == Likely::Yes) {
            return false;
        }
        let all = self.extensions(name);
        let tiers = all.tiers.iter().flat_map(|tier| &tier.found);
        let mut others = all.members.iter().chain(tiers).filter(|other| {
            takes_null(other) != Likely::No
                && (null == Null::Can || !other.info.is_std)
                && found.iter().all(|found| found.key != other.key)
        });
        others.any(|other| !self.view.spend(8) || fits(self, other))
    }

    /// Prefer extensions accepting nullable receivers. Return `false` if nullability
    /// cannot distinguish competing project links.
    pub(super) fn keep_for_null<T>(
        found: &mut Vec<T>,
        null: Null,
        candidate: impl Fn(&T) -> &Candidate<'p>,
    ) -> bool {
        let takes = |found: &T| takes_null(candidate(found));
        let (least, most) = found
            .iter()
            .fold((Likely::Yes, Likely::No), |(least, most), found| {
                (least.min(takes(found)), most.max(takes(found)))
            });
        if null == Null::Never || least == most && least != Likely::Maybe || found.len() < 2 {
            return true;
        }
        // No project link depends on distinguishing library-only candidates.
        if found.iter().all(|found| candidate(found).info.is_std) {
            return true;
        }
        if null == Null::Unknown || found.iter().any(|found| takes(found) == Likely::Maybe) {
            return false;
        }
        found.retain(|found| takes(found) == Likely::Yes);
        true
    }

    /// An outer function may outrank a property callable only through an `invoke` extension.
    fn invoke_value(&mut self, value: &Candidate<'p>, is_invoked: Likely, calling: &Calling) -> Ty {
        let null = value.types.map_or(Null::Unknown, |types| types.null);
        let is_rivaled = is_invoked == Likely::Maybe
            && match self.has_function(calling.name.name) {
                Likely::No => false,
                Likely::Maybe => matches!(self.type_of(value.key), Ty::Unknown | Ty::Outside(..)),
                Likely::Yes => true,
            };
        if is_rivaled || self.is_rivaled_as_null(null, calling.name.name) {
            self.not_found(calling.name, true);
            self.loose(calling);
            return Ty::Unknown;
        }
        let value = self.link_value(calling.name, value, None);
        self.invoke(&value.ty, calling)
    }

    /// In `val text = text("")`, the initializer cannot call the property being inferred.
    fn is_itself(&self, found: &Candidate<'p>) -> bool {
        let Owner::Member(index) = self.place.owner else {
            return false;
        };
        self.view.keys.members[index.at()] == found.key
            && is_value(found.info.kind)
            && found.types.is_none_or(|types| types.ty.is_none())
    }

    /// A nullable callable value can lose to a function of the same name.
    fn is_rivaled_as_null(&self, null: Null, name: Name) -> bool {
        null == Null::Can && self.has_function(name) != Likely::No
    }

    fn has_function(&self, name: Name) -> Likely {
        let is_callable = |found: &[Candidate<'p>]| !Self::callable(found, name, true).is_empty();
        let mut has_function = Likely::when(!Self::callable_in(&self.tiers(name), name).is_empty());
        for level in &self.levels {
            let members = self.view.members(&level.ty, name);
            let is_open = members.is_open
                && !level.is_foreign
                && (!level.is_possible || self.view.ask(Question::OnlyMember(name)).is_some());
            has_function = has_function.or(match is_callable(&members.found) {
                true => Likely::Yes,
                false if is_open => Likely::Maybe,
                false => Likely::No,
            });
        }
        has_function
    }

    /// Check whether a value can compete with a same-named function.
    fn can_invoke(&self, ty: &Ty, calling: &Calling) -> Likely {
        match ty {
            // Assume external `java`, `javax` and `android` types lack an `invoke` operator.
            Ty::Outside(path, _) if path.len() > 1 && OF_JAVA.contains(&path[0]) => Likely::No,
            Ty::Function { .. } => self.fits_value(ty, calling),
            Ty::Unknown | Ty::Outside(..) => Likely::Maybe,
            Ty::Class(..) | Ty::Parameter(_) | Ty::All(_) => {
                let name = Name::of("invoke");
                let members = self.view.members(ty, name);
                let tiers = self.tiers(name);
                let extensions = tiers.iter().flat_map(|tier| &tier.found);
                let extensions = extensions.filter(|found| self.accepts(found, ty) != Likely::No);
                // A nearer function can take precedence over an `invoke` extension.
                let extensions = extensions.map(|found| (found, Likely::Maybe));
                let members = members.found.iter().filter(|found| !extends(found));
                let members = members.map(|found| (found, Likely::Yes));
                let found = members.chain(extensions);
                let found = found.filter(|(found, _)| is_invoke(found));
                let found = found.collect::<Vec<_>>();
                if !self.view.spend(found.len() * calling.steps()) {
                    return Likely::Maybe;
                }
                let fits = found
                    .iter()
                    .map(|(found, most)| self.fits(found, calling).and(*most));
                fits.max().unwrap_or(Likely::No)
            }
            _ => Likely::No,
        }
    }

    /// Resolve an extension, returning `None` if none applies. `is_open` accounts for
    /// missing members on explicit receivers; implicit receivers use `self.doubt`.
    fn call_extension(
        &mut self,
        receiver: &Ty,
        all: &Extensions<'p>,
        calling: &Calling,
        is_open: Option<bool>,
    ) -> Option<Ty> {
        let mut members = Self::callable(&all.members, calling.name.name, true);
        members.retain(|found| self.accepts(found, receiver) == Likely::Yes);
        if !members.is_empty() && self.veils(receiver) {
            members.iter_mut().for_each(|found| found.is_veiled = true);
        }
        if let Some(ty) = self.try_call(members, Some(receiver), calling, More::Nothing) {
            return Some(ty);
        }
        for (index, tier) in all.tiers.iter().enumerate() {
            if tier.is_open {
                self.not_found(calling.name, true);
                self.loose(calling);
                return Some(Ty::Unknown);
            }
            let accepts = |found: &Candidate<'p>| {
                self.accepts(found, receiver) == Likely::Yes
                    && self.agrees(found, receiver, calling)
            };
            let mut found = Self::callable(&tier.found, calling.name.name, true);
            if !self.view.spend(found.len() * calling.steps()) {
                self.not_found(calling.name, true);
                return Some(Ty::Unknown);
            }
            let is_operator_only = self.is_operator;
            found.retain(|found| {
                (!is_operator_only || is_operator(found))
                    && self.accepts(found, receiver) != Likely::No
                    && self.fits(found, calling) != Likely::No
            });
            if found.is_empty() {
                continue;
            }
            if !Self::keep_for_null(&mut found, calling.on, |found| found) {
                self.not_found(calling.name, true);
                self.loose(calling);
                return Some(Ty::Unknown);
            }
            let is_other = |coder: &Self, other: &Candidate<'p>| {
                coder.accepts(other, receiver) != Likely::No
                    && coder.fits(other, calling) != Likely::No
            };
            let null = calling.on;
            if self.is_rivaled_for_null(&found, calling.name.name, null, &is_other)
                || is_open.is_none()
                    && null == Null::Can
                    && found.iter().any(|found| takes_null(found) != Likely::Yes)
                    && {
                        let all = self.all_functions(calling.name.name).found;
                        let mut others = all.iter().filter(|other| !extends(other));
                        others.any(|other| self.fits(other, calling) != Likely::No)
                    }
            {
                self.not_found(calling.name, true);
                self.loose(calling);
                return Some(Ty::Unknown);
            }
            // Uncertain applicability does not give this tier priority over later tiers.
            if !found.iter().any(accepts) {
                let later = &all.tiers[index + 1..];
                let mut others = Self::callable_in(later, calling.name.name);
                if is_open.is_none() {
                    // Unqualified calls can also resolve to ordinary functions.
                    others.extend(Self::callable(&tier.found, calling.name.name, true));
                }
                others.retain(|other| found.iter().all(|found| found.key != other.key));
                let is_plain = |other: &Candidate<'p>| {
                    let receiver = other.types.map(|types| types.receiver.is_some());
                    is_open.is_none() && receiver == Some(false)
                };
                let is_other = |other: &Candidate<'p>| {
                    (is_plain(other) || self.accepts(other, receiver) != Likely::No)
                        && self.fits(other, calling) != Likely::No
                };
                if later.iter().any(|tier| tier.is_open)
                    || !self.view.spend(others.len() * calling.steps())
                    || others.iter().any(is_other)
                {
                    self.not_found(calling.name, true);
                    self.loose(calling);
                    return Some(Ty::Unknown);
                }
            }
            // An unknown type can have a member with the name.
            let is_certain = |found: &Candidate<'p>| {
                let is_open = is_open == Some(true);
                tier.is_import && !is_open
                    || self.is_for(found, receiver) == Likely::Yes
                        && (found.info.is_std || !is_open)
                    || found.info.is_std && !self.view.declares(calling.name.name)
            };
            if !found.iter().all(is_certain) {
                if let Choice::None = self.choose(&found, Some(receiver), calling) {
                    continue;
                }
                self.not_found(calling.name, true);
                // A call on an unknown result may use the enclosing class's extension.
                // After ruling out rivals, hint at it without linking or inferring its result.
                if receiver.is_unknown()
                    && calling.has_receiver
                    && self.last == Link::Open
                    && !self.is_operator
                    && all.members.is_empty()
                    && all.possible.is_empty()
                    && !tier.is_import
                    && !all.tiers.iter().any(|tier| tier.is_outside)
                    && let [only] = found.as_slice()
                    && let Some(class) = self.levels.last().and_then(|level| level.class)
                    && only.info.owner == Some(class)
                    && !only.is_far
                    && !only.is_doubtful
                    && let Some(wanted) = only.types.and_then(|types| types.receiver.as_deref())
                    && !wanted.is_unknown()
                    && self.view.spend(calling.steps())
                    && self.fits(only, calling) == Likely::Yes
                {
                    self.sink.candidate(calling.name.span, only.key);
                }
                // An unknown member can shadow `run` or `apply`; neither establishes a receiver type.
                let shape = Shape {
                    is_known: false,
                    ..Self::shape_among(&found, calling)
                };
                self.loose_like(calling, &shape);
                return Some(Ty::Unknown);
            }
            let could_fit = |other: &Candidate<'p>| {
                other.info.kind == MemberKind::Method
                    && self.accepts(other, receiver) != Likely::No
                    && self.fits(other, calling) != Likely::No
            };
            if self.is_doubtful(all, index, &tier.found, could_fit) {
                self.not_found(calling.name, true);
                self.loose(calling);
                return Some(Ty::Unknown);
            }
            let later = &all.tiers[index + 1..];
            let is_unclear = self.is_unclear(&found, calling, |coder| {
                let name = calling.name.name;
                let mut others = Self::callable_in(later, name);
                others.retain(|other| coder.accepts(other, receiver) != Likely::No);
                if is_open.is_none() {
                    let all = coder.all_functions(name).found.into_iter();
                    others.extend(all.filter(|other| !extends(other)));
                }
                Candidates {
                    found: others,
                    is_open: later.iter().any(|tier| tier.is_open),
                    ..Candidates::default()
                }
            });
            if is_unclear {
                self.not_found(calling.name, true);
                self.loose(calling);
                return Some(Ty::Unknown);
            }
            self.trust(tier);
            if let Some(ty) = self.try_call(found, Some(receiver), calling, More::Nothing) {
                return Some(ty);
            }
        }
        None
    }

    pub(super) fn call_on(&mut self, on: On, call: &Call, is_qualifier: bool) -> On {
        let types = call.types.iter().map(|ty| self.ty(*ty)).collect::<Vec<_>>();
        let mut calling = self.calling(call.name, &types, &call.arguments, call.has_trailing);
        calling.opening = call.opening;
        calling.is_qualifier = is_qualifier;
        calling.has_receiver = true;
        let name = call.name;
        self.null = Null::Unknown;
        self.implied = None;
        match on {
            On::Value(value) => {
                calling.on = value.null;
                calling.is_on_foreign = matches!(value.ty, Ty::Outside(..));
                calling.stable = value.stable.clone();
                let ty = self.call_through(&value.ty, value.reach(), &calling, None);
                On::Value(self.result(ty))
            }
            On::OpenProperty(key) => {
                if call.is_safe {
                    calling.on = Null::Never;
                }
                let ty = self.call_through(&Ty::Unknown, Reach::Object, &calling, Some(key));
                On::Value(self.result(ty))
            }
            On::Class(class) => {
                let ty = self.call_static(class, &calling);
                On::Value(self.result(ty))
            }
            On::Builtin(Builtin::Primitive(primitive)) if self.view.is_kotlin() => {
                let ty = self.call_static(self.view.known.numbers.of(primitive), &calling);
                On::Value(self.result(ty))
            }
            On::Builtin(Builtin::Unit) if self.view.is_kotlin() => {
                self.call_method(&Ty::Void, &calling).into()
            }
            On::Builtin(_) => {
                self.not_found(name, self.is_visible(name.name, true));
                self.loose(&calling);
                Ty::Unknown.into()
            }
            On::Package(path) => {
                let functions = self.view.functions_in(&path.clone().into(), name.name);
                let found = self.view.plain_all(&functions);
                if functions.is_open {
                    self.not_found(name, true);
                    self.loose(&calling);
                    return On::Open;
                }
                if !found.is_empty() {
                    return self
                        .call_one_of(found, None, &calling, More::Nothing)
                        .into();
                }
                let path = path.into_iter().chain([name.name]).collect::<Vec<_>>();
                match self.view.class_at_path(&path) {
                    Some((Meaning::Class(class), used)) if used == path.len() => {
                        self.say(name.span, self.view.link_to(class));
                        self.construct_class(class, &calling).into()
                    }
                    _ => {
                        let package = &path[..path.len() - 1];
                        self.not_found(name, self.view.is_own(package));
                        self.loose(&calling);
                        Ty::Unknown.into()
                    }
                }
            }
            On::Outside(path) => {
                if self.view.is_kotlin() {
                    // Functions can extend the companion of a class from outside.
                    let receiver = Ty::Outside(path, Args::NONE);
                    return self.call_method(&receiver, &calling).into();
                }
                self.say(name.span, Link::Outside);
                self.loose(&calling);
                Ty::Unknown.into()
            }
            On::Open => self.call_method(&Ty::Unknown, &calling).into(),
        }
    }

    pub(super) fn call_method(&mut self, receiver: &Ty, calling: &Calling) -> Ty {
        self.call_through(receiver, Reach::Object, calling, None)
    }

    fn call_through(
        &mut self,
        receiver: &Ty,
        reach: Reach,
        calling: &Calling,
        property_hint: Option<Key>,
    ) -> Ty {
        let name = calling.name;
        if *receiver == Ty::Nothing {
            self.not_found(name, true);
            self.loose(calling);
            return Ty::Unknown;
        }
        let is_kotlin = self.view.is_kotlin();
        let members = self.members_behind(receiver, name.name, reach);
        let mut found = Self::callable(&members.found, name.name, is_kotlin);
        let has_own = found.iter().any(|found| !found.info.is_std);
        let is_operator_only = self.is_operator;
        found.retain(|found| {
            !is_kotlin || !extends(found) && (!is_operator_only || is_operator(found))
        });
        if !is_kotlin {
            if found.is_empty() {
                self.not_found(name, members.is_open || self.is_lost(receiver, name.name));
                self.loose(calling);
                return match receiver {
                    // `clone()` of an array has the type of the array.
                    Ty::Array(_) if name.name == Name::of("clone") => receiver.clone(),
                    _ => Ty::Unknown,
                };
            }
            return self.call_one_of(found, Some(receiver), calling, members.more());
        }
        if let Some(ty) = self.call_data(receiver, &found, calling) {
            return ty;
        }
        let is_unclear = self.is_unclear(&found, calling, |coder| {
            let all = coder.extensions(name.name);
            let mut others = Self::callable_in(&all.tiers, name.name);
            others.retain(|other| coder.accepts(other, receiver) != Likely::No);
            // An explicit import can supply an extension with an unindexed signature.
            let mut tiers = all.tiers.iter();
            Candidates {
                found: others,
                is_open: tiers.any(|tier| tier.is_open || tier.is_import && tier.is_outside),
                ..Candidates::default()
            }
        });
        let is_unclear = is_unclear
            || self.is_rivaled(&found, &members.found, calling)
            || self.is_rivaled_for_null(&found, name.name, calling.on, &|coder, other| {
                coder.accepts(other, receiver) != Likely::No
                    && coder.fits(other, calling) != Likely::No
            });
        if is_unclear {
            self.not_found(name, true);
            self.loose(calling);
            return Ty::Unknown;
        }
        if let Some(ty) = self.try_call(found.clone(), Some(receiver), calling, members.more()) {
            return ty;
        }
        if let Some(value) = self.value_among(&members.found, name.name)
            && value.info.kind != MemberKind::Method
            && !self.is_itself(&value)
            && let is_invoked @ (Likely::Yes | Likely::Maybe) =
                self.can_invoke(&self.type_of(value.key), calling)
        {
            // The object could have a function with the name.
            let has_rival = || members.is_open || self.has_extension(receiver, calling);
            if is_invoked == Likely::Maybe && has_rival() {
                self.not_found(name, true);
                self.loose(calling);
                return Ty::Unknown;
            }
            return self.invoke_value(&value, Likely::Yes, calling);
        }
        if let Some(inner) = self.inner_class(receiver, name.name) {
            self.say(name.span, self.view.link_to(inner));
            return self.construct_class(inner, calling);
        }
        let all = self.extensions(name.name);
        if let (false, Some(value)) = (members.is_open, self.function_for(receiver, calling)) {
            let mut others = Self::callable_in(&all.tiers, name.name);
            others.retain(|other| {
                !other.info.is_std
                    && self.accepts(other, receiver) != Likely::No
                    && self.fits(other, calling) != Likely::No
            });
            if others.is_empty() {
                let value = self.link_value(name, &value, None);
                return self.invoke(&value.ty, calling);
            }
            // Unknown declaration distances prevent selecting the nearest candidate.
            self.not_found(name, true);
            self.loose(calling);
            return Ty::Unknown;
        }
        if let Some(ty) = self.call_extension(receiver, &all, calling, Some(members.is_open)) {
            // An exact import is evidence for a search hint even across modules, not
            // a winner over an unknown member or implicit library extensions. Check
            // after normal lookup so the hinted signature never types the call.
            if receiver.is_unknown()
                && ty.is_unknown()
                && calling.has_receiver
                && self.last == Link::Open
                && !self.is_operator
                && property_hint.is_none()
                && self.local(name.name).is_none()
                && all.members.is_empty()
                && all.possible.is_empty()
                && let [tier, later @ ..] = all.tiers.as_slice()
                && tier.is_import
                && !tier.is_open
                && let [only] = tier.found.as_slice()
                && only.info.is_top
                && !only.info.is_std
                && !only.info.flags.has(Flags::PRIVATE)
                && only.info.kind == MemberKind::Method
                && let Some(wanted) = only.types.and_then(|types| types.receiver.as_deref())
                && !wanted.is_unknown()
                && (calling.on != Null::Can || takes_null(only) == Likely::Yes)
                && later.iter().all(|tier| {
                    !tier.is_open
                        && self.view.spend(tier.found.len())
                        && tier
                            .found
                            .iter()
                            .all(|other| other.info.is_std || other.key == only.key)
                })
                && self.view.spend(calling.steps())
                && self.fits(only, calling) == Likely::Yes
            {
                self.sink.candidate(name.span, only.key);
            }
            return ty;
        }
        if name.name == Name::of("invoke") && matches!(receiver, Ty::Function { .. }) {
            self.say(name.span, Link::Outside);
            return self.invoke(receiver, calling);
        }
        // A variable can hold a function that is called on a value.
        let mut locals = self.locals_named(name.name);
        let local = locals.find_map(|(number, local)| match local {
            Local::Variable { ty, .. } => {
                let is_right = matches!(
                    ty,
                    Ty::Function {
                        has_receiver: true,
                        ..
                    }
                );
                is_right.then_some(number)
            }
            Local::Function { .. } => None,
        });
        drop(locals);
        if let Some(number) = local {
            let value = self.use_local(name, number);
            return self.invoke(&value.ty, calling);
        }
        // Only a failed lookup on a schema-typed receiver can introduce a generated DSL.
        if name.name == Name::of("copy")
            && calling.types.is_empty()
            && let [only] = &*calling.passed
            && only.name.is_none()
            && !only.is_spread
            && matches!(
                only.what,
                What::Lambda {
                    count: None | Some(0),
                    own: None,
                    ..
                }
            )
            && self.view.imports_of(name.name).is_empty()
            && let Some(Proto::Message(at)) = self.proto_on(receiver, calling.stable.as_ref())
        {
            self.say(name.span, Link::Open);
            let shape = Shape {
                proto_dsl: Some(at),
                ..Shape::default()
            };
            self.loose_like(calling, &shape);
            return Ty::Unknown;
        }
        let could_fit = |other: &Candidate<'p>| {
            self.accepts(other, receiver) != Likely::No && self.fits(other, calling) != Likely::No
        };
        let is_open = members.is_open
            || has_own
            || self.is_lost(receiver, name.name)
            || self.is_visible(name.name, true)
            || self.is_doubtful(&all, usize::MAX, &[], could_fit);
        // Reject impossible guesses here: SCIP method suffixes encode overload order, not arity.
        self.not_found_with_arity(name, is_open, Some(calling.count()));
        // Only after ordinary lookup failed, try the hinted property's declared type.
        // Argument types can be unknown, but every parameter must be named and fit.
        // Never apply this method's signature to the arguments or the result.
        if let Some(property) = property_hint
            && self.last == Link::Open
            && all.members.is_empty()
            && all.possible.is_empty()
            && all.tiers.is_empty()
            && self.local(name.name).is_none()
            && !calling.passed.is_empty()
            && self.view.spend(calling.steps())
            && calling.passed.iter().all(|arg| {
                arg.name.is_some() && !arg.is_spread && matches!(arg.what, What::Value(_))
            })
            && let Some((_, Some(signature))) = self.view.member(property)
            && signature.null == Null::Never
            && let Some(ty) = &signature.ty
            && let Some(class) = self.view.declared_class(ty)
        {
            let members = self.members_behind(ty, name.name, Reach::Object);
            if members.more() == More::Nothing
                && let [only] = members.found.as_slice()
                && only.info.owner == Some(class)
                && only.info.name == name.name
                && only.info.kind == MemberKind::Method
                && only.info.language == Language::Kotlin
                && !only.is_doubtful
                && only.info.parameters.is_empty()
                && only.info.values.len() == calling.count()
                && !only.info.values.iter().any(|p| p.is_vararg || p.is_context)
                && let Some(types) = only.types
                && types.receiver.is_none()
                && types.values.iter().all(Ty::is_complete)
                && self.fits(only, calling) != Likely::No
            {
                self.sink.candidate(name.span, only.key);
            }
        }
        self.loose(calling);
        Ty::Unknown
    }

    pub(super) fn has_extension(&self, receiver: &Ty, calling: &Calling) -> bool {
        let all = self.extensions(calling.name.name);
        let mut tiers = all.tiers.iter();
        let found = Self::callable_in(&all.tiers, calling.name.name);
        tiers.any(|tier| tier.is_open || tier.is_import && tier.is_outside)
            || !self.view.spend(found.len() * calling.steps())
            || found.iter().any(|found| {
                self.accepts(found, receiver) != Likely::No
                    && self.fits(found, calling) != Likely::No
            })
    }

    /// A property around the code with a function that needs the receiver, as in `other.block()`.
    fn function_for(&self, receiver: &Ty, calling: &Calling) -> Option<Candidate<'p>> {
        let name = calling.name.name;
        let fits = |found: &Candidate<'p>| {
            let ty = self.type_of(found.key).with(found.parameters, &found.args);
            self.fits_on(receiver, &ty, calling) != Likely::No
        };
        for (level, is_static_only) in self.around() {
            if is_static_only {
                continue;
            }
            let members = self.members_behind(&level.ty, name, Reach::Object);
            let value = self.value_among(&members.found, name).filter(fits);
            if value.is_some() || members.is_open && !level.is_foreign {
                return value;
            }
        }
        let tiers = self.tiers(name);
        let mut found = tiers.iter().flat_map(|tier| &tier.found);
        let found = found.find(|found| is_value(found.info.kind) && !extends(found) && fits(found));
        found.cloned()
    }

    /// Resolve an inner class through its enclosing instance.
    pub(super) fn inner_class(&self, on: &Ty, name: Name) -> Option<Key> {
        let Ty::Class(class, _) = on else {
            return None;
        };
        match self.view.nested_type(*class, name)? {
            Meaning::Class(inner) => {
                let is_inner = self.view.flags_of(inner).has(Flags::INNER);
                is_inner.then_some(inner)
            }
            _ => None,
        }
    }

    fn call_static(&mut self, class: Key, calling: &Calling) -> Ty {
        let view = self.view;
        let name = calling.name;
        let is_kotlin = view.is_kotlin();
        let ty = Ty::Class(class, Args::NONE);
        let info = view.info(class);
        let is_object = info.is_some_and(|info| info.kind == ClassKind::Object);
        if is_kotlin && let Some(nested) = view.nested(class, name.name) {
            self.say(name.span, view.link(&nested));
            let Meaning::Class(nested) = nested else {
                self.loose(calling);
                return Ty::Unknown;
            };
            return self.construct_class(nested, calling);
        }
        if let Some(ty) = self.call_enum(class, calling) {
            return ty;
        }
        let object = is_kotlin.then(|| self.object(class).ty);
        if let Some(object) = object.filter(|object| !object.is_unknown())
            && let Some(value) = self.function_for(&object, calling)
            && matches!(
                self.type_of(value.key),
                Ty::Function {
                    has_receiver: true,
                    ..
                }
            )
        {
            // A property of extension function type can shadow an object's member.
            self.not_found(name, true);
            self.loose(calling);
            return Ty::Unknown;
        }
        let members = self.members_of(class, name.name);
        let mut found = Self::callable(&members.found, name.name, is_kotlin);
        // In Java `C.Companion.f()` explicitly names the instance, unlike `C.f()`.
        let instance = match is_kotlin {
            true => is_object,
            false => info.is_some_and(|info| info.flags.has(Flags::COMPANION)),
        };
        found.retain(|found| {
            instance
                || is_static(found)
                || !is_kotlin && (found.info.is_top || found.info.flags.has(Flags::JVM_STATIC))
        });
        if let Some(found) = self.try_call(found, Some(&ty), calling, members.more()) {
            return found;
        }
        let mut could_have = members.is_open || !members.found.is_empty();
        // Java needs `@JvmStatic` to call a companion method through the class or a subclass.
        let companions = (!is_kotlin).then(|| self.companions(class));
        for companion in companions.into_iter().flatten() {
            let members = view.members(&companion, name.name);
            let mut found = Self::callable(&members.found, name.name, is_kotlin);
            could_have |= members.is_open || found.iter().any(|found| !found.info.is_std);
            found.retain(|found| found.info.flags.has(Flags::JVM_STATIC));
            if let Some(ty) = self.try_call(found, Some(&companion), calling, members.more()) {
                return ty;
            }
        }
        if is_kotlin {
            let object = self.object(class);
            if !object.ty.is_unknown() {
                return self.call_method(&object.ty, calling);
            }
            if let Some(companion) = view.foreign_companion(class) {
                let companion = Ty::Outside(companion, Args::NONE);
                let all = self.extensions(name.name);
                if let Some(ty) = self.call_extension(&companion, &all, calling, Some(false)) {
                    return ty;
                }
            }
        }
        self.not_found(
            name,
            could_have || is_kotlin && self.is_visible(name.name, true),
        );
        self.loose(calling);
        Ty::Unknown
    }

    /// Implicit enum `values()` and `valueOf(String)` coexist with explicit non-string overloads.
    fn call_enum(&mut self, class: Key, calling: &Calling) -> Option<Ty> {
        let name = calling.name;
        let is_value_of = match calling.count() {
            0 if name.name == OF_ENUMS[0] => false,
            1 if name.name == OF_ENUMS[1] => true,
            _ => return None,
        };
        let class = self.enum_of(class)?;
        let ty = Ty::Class(class, Args::NONE);
        if is_value_of {
            match self.takes_constant(calling) {
                Likely::No => return None,
                Likely::Maybe if self.has_own(class, name.name) => {
                    self.not_found(name, true);
                    self.loose(calling);
                    return Some(Ty::Unknown);
                }
                _ => {}
            }
        }
        self.say(name.span, Link::Outside);
        self.loose(calling);
        self.null = Null::Never;
        Some(match is_value_of {
            true => ty,
            false => Ty::array(ty),
        })
    }

    /// Whether the one argument of a call can be the name of a constant.
    fn takes_constant(&self, calling: &Calling) -> Likely {
        let text = Ty::Class(self.view.known.text, Args::NONE);
        match &*calling.passed {
            [passed]
                if passed
                    .name
                    .is_none_or(|name| name.name == Name::of("value")) =>
            {
                match (&passed.what, self.takes(&passed.what, &text, 0)) {
                    (What::Value(value), Likely::Yes) if value.null == Null::Can => Likely::Maybe,
                    (_, fits) => fits,
                }
            }
            _ => Likely::No,
        }
    }

    /// The enum itself, or the one above a constant with a body.
    fn enum_of(&self, class: Key) -> Option<Key> {
        let above = self.view.above(class);
        let mut classes = above.classes.iter().map(|(class, _)| *class);
        classes.find(|class| {
            let info = self.view.info(*class);
            info.is_some_and(|info| info.kind == ClassKind::Enum)
        })
    }

    /// Check for explicit overloads of implicit enum methods such as `E::valueOf`.
    /// Unqualified references search enclosing classes.
    pub(super) fn has_own_of_enum(&self, on: Option<&On>, name: Name) -> bool {
        if !OF_ENUMS.contains(&name) {
            return false;
        }
        let has_own = |class| {
            let class = self.enum_of(class);
            class.is_some_and(|class| self.has_own(class, name))
        };
        match on {
            Some(On::Class(class)) => has_own(*class),
            Some(_) => false,
            None => self
                .levels
                .iter()
                .filter_map(|level| level.class)
                .any(has_own),
        }
    }

    fn has_own(&self, class: Key, name: Name) -> bool {
        let has_one = |members: &Candidates<'p>| {
            members.more() == More::Project || members.found.iter().any(|found| !found.info.is_std)
        };
        let extends = |companion: &Ty| {
            let all = self.extensions(name);
            let found = Self::callable_in(&all.tiers, name);
            !self.view.spend(found.len() + 1)
                || all.tiers.iter().any(|tier| tier.is_open)
                || found
                    .iter()
                    .any(|found| self.accepts(found, companion) != Likely::No)
        };
        has_one(&self.view.members_of(class, name))
            || self.companions(class).iter().any(|companion| {
                has_one(&self.view.members(companion, name))
                    || self.view.is_kotlin() && extends(companion)
            })
    }

    /// Implicit Kotlin enum `entries` property.
    fn entries(&mut self, class: Key, name: Ident) -> Option<Ty> {
        if name.name != Name::of("entries") || self.view.info(class)?.kind != ClassKind::Enum {
            return None;
        }
        self.say(name.span, Link::Outside);
        let list = self.view.find_type(self.place, Name::of("List"));
        let element = Args::new([Ty::Class(class, Args::NONE)]).unwrap_or_default();
        Some(self.view.type_with(&list, element))
    }

    fn hides_outer(&self, level: usize) -> bool {
        self.levels[level].hides_outer
    }
}
