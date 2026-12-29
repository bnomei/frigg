//! References to functions and properties, as in `on::name`.

use frigg_scip::{Key, Name};

use crate::ast::{ClassKind, Expr, ExprId, Flags, Ident, MemberKind, Span};
use crate::calls::{Calling, Choice, Passed, What};
use crate::code::{Coder, Doubt, Local, On, Shape};
use crate::names::{extends, is_value};
use crate::types::{Args, Likely, Null, Ty};
use crate::view::{Candidate, Link, Meaning, Reach};

/// What a name can mean at one distance from the code.
#[derive(Default)]
struct Group<'p> {
    found: Vec<Candidate<'p>>,
    /// The class with the name, if they are its constructors.
    class: Option<Key>,
    /// How doubtful they are, because something nearer is not known completely.
    doubt: Doubt,
    /// Whether nobody knows what is meant here.
    is_open: bool,
    /// Whether there can be more that nobody knows.
    has_more: bool,
    /// Whether the name is imported from something that the project does not declare.
    is_outside: bool,
    /// The object around the code that they extend.
    on: Option<Front>,
}

/// What is in front of `::`.
struct Front {
    ty: Ty,
    /// Whether an object of the type is the first thing that is passed.
    is_unbound: bool,
}

fn is_static(found: &Candidate<'_>) -> bool {
    found.info.flags.has(Flags::STATIC)
}

impl<'p> Coder<'_, '_, 'p> {
    /// Follows `on::name` somewhere in an argument.
    pub(super) fn expr_reference(&mut self, id: ExprId, shape: &Shape) -> On {
        let code = self.code();
        let Some(Expr::Reference { on, .. }) = code.exprs.get(id.at()) else {
            return On::Open;
        };
        let on = on.map(|on| self.qualifier(on));
        self.reference(id, on, shape).into()
    }

    /// `on::name`, where `on` was followed already.
    pub(super) fn reference(&mut self, id: ExprId, on: Option<On>, shape: &Shape) -> Ty {
        let code = self.code();
        let Some(Expr::Reference {
            name, is_for_null, ..
        }) = code.exprs.get(id.at())
        else {
            return Ty::Unknown;
        };
        let Some(name) = *name else {
            return self.constructor_reference(on, shape);
        };
        let before = std::mem::take(&mut self.doubt);
        let ty = match on {
            Some(on) => self.reference_on(on, name, *is_for_null, shape),
            None => {
                let groups = self.groups_around(name.name, shape);
                self.refer(name, None, &groups, shape)
            }
        };
        self.doubt = before;
        ty
    }

    /// Members of what is in front come first, and the extensions of Kotlin after them.
    fn reference_on(&mut self, on: On, name: Ident, is_for_null: bool, shape: &Shape) -> Ty {
        let view = self.view;
        let mut null = Null::Never;
        let mut reach = Reach::Object;
        let mut is_unbound = true;
        let mut nested = None;
        let on_class = match on {
            On::Class(class) => Some(class),
            _ => None,
        };
        let ty = match on {
            On::Class(class) => {
                nested = view.nested(class, name.name);
                let info = view.info(class);
                let is_object = info.is_some_and(|info| info.kind == ClassKind::Object);
                is_unbound = !(is_object && view.is_kotlin());
                Ty::Class(class, view.own_args(class))
            }
            On::Value(value) => {
                is_unbound = false;
                null = value.null;
                reach = value.reach();
                value.ty
            }
            On::Builtin(builtin) => view.type_with(&Meaning::Builtin(builtin), Args::NONE),
            On::Outside(path) => Ty::Outside(path, Args::NONE),
            On::Package(_) | On::Open => Ty::Unknown,
        };
        if is_for_null {
            null = Null::Can;
        }
        let members = match on_class {
            Some(class) => self.members_of(class, name.name),
            None => view.members_on(&ty, name.name, reach),
        };
        let mut found = members.found;
        found.retain(|found| match view.is_kotlin() {
            true => !extends(found) && Self::has_name(found, name.name),
            // The properties of Kotlin have a getter for Java.
            false => found.info.kind == MemberKind::Method || found.info.name != name.name,
        });
        let is_rivaled = self.is_rivaled_for_null(&found, name.name, null, &|coder, other| {
            coder.accepts(other, &ty) != Likely::No
        });
        let mut groups = vec![Group {
            found,
            is_open: is_rivaled,
            has_more: members.is_open,
            ..Group::default()
        }];
        if !view.is_kotlin() {
            return self.refer(name, Some(&Front { ty, is_unbound }), &groups, shape);
        }
        let nested = nested.or_else(|| self.inner_class(&ty, name.name).map(Meaning::Class));
        groups.extend(nested.map(|nested| self.group_of(&nested)));
        let doubt = match members.is_open {
            true => Doubt::Full,
            false => Doubt::None,
        };
        let locals = self.locals_named(name.name);
        let locals = locals.filter_map(|(_, local)| match local {
            Local::Function { key, .. } => view.plain(*key),
            Local::Variable { .. } => None,
        });
        let locals = locals.map(|found| (vec![found], false));
        let tiers = self.tiers(name.name);
        let tiers = tiers.iter().map(|tier| (tier.found.clone(), tier.is_open));
        let tiers = locals.chain(tiers).collect::<Vec<_>>();
        let extensions = |on: &Ty| {
            let mut tiers = tiers.clone();
            for (found, _) in &mut tiers {
                found.retain(|found| extends(found) && self.accepts(found, on) != Likely::No);
            }
            tiers
        };
        groups.extend(extensions(&ty).into_iter().map(|(found, is_open)| Group {
            found,
            doubt,
            is_open,
            ..Group::default()
        }));
        // Without all of that, the name of a class is its companion.
        let companion = on_class.and_then(|class| view.info(class)?.companion);
        if let Some(companion) = companion {
            let companion = Ty::Class(companion, Args::NONE);
            let mut found = view.members(&companion, name.name).found;
            found.retain(|found| !extends(found) && Self::has_name(found, name.name));
            let tiers = extensions(&companion);
            for (found, is_open) in std::iter::once((found, false)).chain(tiers) {
                groups.push(Group {
                    found,
                    doubt,
                    is_open,
                    on: Some(Front {
                        ty: companion.clone(),
                        is_unbound: false,
                    }),
                    ..Group::default()
                });
            }
        }
        self.refer(name, Some(&Front { ty, is_unbound }), &groups, shape)
    }

    fn has_name(found: &Candidate<'p>, name: Name) -> bool {
        match found.info.kind {
            MemberKind::Method => found.info.name == name,
            kind => is_value(kind),
        }
    }

    /// What a name without anything in front can mean, from the nearest place outwards.
    fn groups_around(&self, name: Name, shape: &Shape) -> Vec<Group<'p>> {
        let view = self.view;
        let plain = |found: Vec<Candidate<'p>>| {
            let mut found = found;
            found.retain(|found| !extends(found) && Self::has_name(found, name));
            found
        };
        let mut groups = Vec::new();
        let mut last = None;
        for (_, local) in self.locals_named(name) {
            if let Local::Function { key, scope } = local {
                let found = plain(view.plain(*key).into_iter().collect());
                match groups.last_mut() {
                    Some(Group { found: same, .. }) if last == Some(*scope) => same.extend(found),
                    _ => groups.push(Group {
                        found,
                        ..Group::default()
                    }),
                }
                last = Some(*scope);
            }
        }
        let mut doubt = Doubt::None;
        let mut extensions = None;
        for (index, (level, is_static_only)) in (0..self.levels.len()).rev().zip(self.around()) {
            let (members, statics) = self.members_at(index, name);
            let mut found = plain(members.found);
            found.retain(|_| !is_static_only);
            let before = doubt;
            groups.push(Group {
                found,
                doubt,
                has_more: members.is_open && !level.is_foreign,
                ..Group::default()
            });
            if members.is_open && !level.is_possible {
                doubt = doubt.max(self.doubt_in(&self.this_at(index).ty));
            }
            if !is_static_only && !level.is_possible {
                let ty = self.this_at(index).ty;
                let all = extensions.get_or_insert_with(|| self.extensions(name));
                for tier in &all.tiers {
                    let mut found = tier.found.clone();
                    found.retain(|found| {
                        extends(found)
                            && Self::has_name(found, name)
                            && self.accepts(found, &ty) != Likely::No
                    });
                    if tier.is_open || !found.is_empty() {
                        groups.push(Group {
                            found,
                            doubt,
                            is_open: tier.is_open,
                            on: Some(Front {
                                ty: ty.clone(),
                                is_unbound: false,
                            }),
                            ..Group::default()
                        });
                    }
                }
            }
            let found = plain(statics);
            if !found.is_empty() {
                groups.push(Group {
                    found,
                    doubt: before,
                    has_more: members.is_open && !level.is_foreign,
                    ..Group::default()
                });
            }
            doubt = doubt.max(self.doubt_of(index, members.is_open));
        }
        for tier in self.tiers(name).iter() {
            groups.push(Group {
                found: plain(tier.found.clone()),
                doubt: match tier.is_import {
                    true => doubt.after_import(),
                    false => doubt,
                },
                is_open: tier.is_open,
                is_outside: tier.is_import && tier.is_outside,
                ..Group::default()
            });
        }
        let can_make = |found: &Meaning| match found {
            Meaning::Class(class) => self.can_be_made(*class),
            _ => true,
        };
        // A class further outside can have the constructor that is wanted.
        let fits = |found: &Meaning| {
            can_make(found)
                && match found {
                    Meaning::Class(class) => {
                        let constructors = self.constructors(*class);
                        let mut found = constructors.found.iter();
                        constructors.is_open
                            || constructors.found.is_empty()
                            || !view.spend(constructors.found.len() * (shape.values.len() * 4 + 4))
                            || found.any(|found| self.refers(found, None, shape) != Likely::No)
                    }
                    _ => true,
                }
        };
        let class = match view.find_type_for(self.place, name, &fits) {
            Meaning::Outside(path) if path.len() == 1 => {
                view.find_type_for(self.place, name, &can_make)
            }
            class => class,
        };
        let is_certain = |class: Key| {
            let constructors = self.constructors(class);
            let has_none = constructors.found.is_empty() && !constructors.is_open;
            let mut found = constructors.found.iter();
            shape.is_known
                && (has_none && shape.values.is_empty()
                    || found.any(|found| self.refers(found, None, shape) == Likely::Yes))
        };
        let is_other = |found: &Meaning| fits(found) && *found != class;
        let has_rival = !shape.is_free
            && matches!(class, Meaning::Class(class) if !is_certain(class))
            && matches!(
                view.find_type_for(self.place, name, &is_other),
                Meaning::Class(_) | Meaning::Alias(_) | Meaning::Open
            );
        let mut group = self.group_of(&class);
        group.is_open |= has_rival;
        groups.push(group);
        groups
    }

    /// Whether a class has constructors that others can use.
    fn can_be_made(&self, class: Key) -> bool {
        let info = self.view.info(class);
        !info.is_some_and(|info| {
            matches!(
                info.kind,
                ClassKind::Enum | ClassKind::Object | ClassKind::Interface
            )
        })
    }

    /// The constructors of a class.
    fn group_of(&self, meaning: &Meaning) -> Group<'p> {
        match meaning {
            Meaning::Class(class) if !self.can_be_made(*class) => Group::default(),
            Meaning::Class(class) => {
                let constructors = self.constructors(*class);
                Group {
                    found: constructors.found,
                    class: Some(*class),
                    has_more: constructors.is_open,
                    ..Group::default()
                }
            }
            meaning => Group {
                is_open: *meaning == Meaning::Open,
                is_outside: matches!(meaning, Meaning::Outside(path) if path.len() > 1),
                ..Group::default()
            },
        }
    }

    /// The types that are passed to something behind `::`, without the object in front.
    fn passed_to<'s>(
        &self,
        front: Option<&Front>,
        found: &Candidate<'p>,
        shape: &'s Shape,
    ) -> &'s [Ty] {
        match found.info.owner {
            Some(class) if found.info.kind == MemberKind::Constructor => {
                self.passed_to_new(front, class, shape)
            }
            _ => Self::behind_object(front, !is_static(found), shape),
        }
    }

    /// The types that are passed to the constructor of a class.
    fn passed_to_new<'s>(&self, front: Option<&Front>, class: Key, shape: &'s Shape) -> &'s [Ty] {
        let is_inner = self.view.is_kotlin() && self.view.flags_of(class).has(Flags::INNER);
        Self::behind_object(front, is_inner, shape)
    }

    fn behind_object<'s>(front: Option<&Front>, has_object: bool, shape: &'s Shape) -> &'s [Ty] {
        match front {
            Some(front) if front.is_unbound && has_object => {
                shape.values.get(1..).unwrap_or_default()
            }
            _ => &shape.values,
        }
    }

    /// Whether something has another result than the one that is wanted.
    fn has_other_result(&self, found: &Candidate<'p>, shape: &Shape) -> bool {
        // Java converts numbers.
        if !self.view.is_kotlin() || matches!(shape.result, Ty::Unknown | Ty::Void) {
            return false;
        }
        let result = self.free_bounds(found, &self.type_of(found.key));
        self.view.is_subtype(&result, &shape.result) == Likely::No
    }

    /// Whether something has the type that is wanted.
    fn refers(&self, found: &Candidate<'p>, front: Option<&Front>, shape: &Shape) -> Likely {
        let accepts = match front {
            Some(front) if extends(found) => self.accepts(found, &front.ty),
            _ => Likely::Yes,
        };
        if !shape.is_known {
            return accepts.and(Likely::when(shape.is_free).or(Likely::Maybe));
        }
        if self.has_other_result(found, shape) {
            return Likely::No;
        }
        let values = self.passed_to(front, found, shape);
        if is_value(found.info.kind) {
            return accepts.and(Likely::when(values.is_empty()));
        }
        // Only a call makes an object of an interface from a function.
        let own = found.types.map_or(&[][..], |types| &types.values);
        let mut pairs = own.iter().zip(values);
        if pairs.any(|(own, value)| {
            matches!((own, value), (Ty::Class(..), Ty::Function { .. }))
                && self.view.function_type(own).is_some()
        }) {
            return Likely::No;
        }
        let fits = self.fits(found, &self.with_values(Ident::default(), values));
        // What has a value of its own can be left out in some places.
        let is_exact = values.len() == found.info.values.len();
        let most = Likely::when(is_exact).or(Likely::Maybe);
        accepts.and(fits).and(most)
    }

    /// Whether the compiler can pass over something that has the type that is wanted: a function
    /// with `vararg` where that type depends on the reference, or a value whose own type does.
    fn is_odd(&self, found: &Candidate<'p>) -> bool {
        match is_value(found.info.kind) {
            true => self.view.is_kotlin() && self.type_of(found.key).is_unknown(),
            false => self.view.is_kotlin() && found.info.values.iter().any(|own| own.is_vararg),
        }
    }

    /// Says what a name behind `::` means. It is the nearest thing with the type that is wanted.
    fn refer(
        &mut self,
        name: Ident,
        front: Option<&Front>,
        groups: &[Group<'p>],
        shape: &Shape,
    ) -> Ty {
        let count = groups.iter().map(|group| group.found.len()).sum::<usize>();
        if !self.view.spend((count + 1) * (shape.values.len() * 4 + 4)) {
            self.not_found(name, true);
            return Ty::Unknown;
        }
        let around = front;
        // The same thing can be there twice, as with two imports.
        let could_be = |coder: &Self, group: &Group<'p>, but: &[Candidate<'p>]| {
            let front = group.on.as_ref().or(around);
            let is_new = |found: &&Candidate<'p>| but.iter().all(|other| other.key != found.key);
            let mut found = group.found.iter().filter(is_new);
            group.is_open
                || found.any(|found| coder.refers(found, front, shape) != Likely::No)
                || group.class.is_some_and(|class| {
                    let values = coder.passed_to_new(front, class, shape);
                    group.found.is_empty() && (values.is_empty() || !shape.is_known)
                })
        };
        for (index, group) in groups.iter().enumerate() {
            let front = group.on.as_ref().or(around);
            let mut kept = self.without_overridden(&group.found);
            let mut best = Likely::No;
            kept.retain(|found| {
                let fit = self.refers(found, front, shape);
                best = best.max(fit);
                fit != Likely::No
            });
            if group.is_open {
                self.not_found(name, true);
                return Ty::Unknown;
            }
            if group.is_outside && kept.is_empty() {
                self.say(name.span, Link::Outside);
                return Ty::Unknown;
            }
            if let Some(class) = group.class
                && could_be(self, group, &[])
            {
                return self.class_reference(name, class, front, shape);
            }
            if kept.is_empty() {
                continue;
            }
            if !self.view.spend(kept.len() * count) {
                self.not_found(name, true);
                return Ty::Unknown;
            }
            let later = &groups[index + 1..];
            let is_unclear = later.iter().any(|later| {
                (best == Likely::Maybe || later.class.is_some()) && could_be(self, later, &kept)
            });
            let is_open = is_unclear
                || best == Likely::Maybe && group.has_more
                || count > kept.len() && kept.iter().any(|found| self.is_odd(found));
            let chosen = match (is_open, &*kept) {
                (true, _) => None,
                (false, [only]) => Some(only.clone()),
                (false, several)
                    if several
                        .iter()
                        .all(|found| !found.info.is_top && is_value(found.info.kind)) =>
                {
                    let value = self.value_among(several, name.name);
                    value.filter(|value| !value.is_doubtful)
                }
                (false, several) => {
                    let first = &several[0];
                    let values = self.passed_to(front, first, shape);
                    let calling = self.with_values(Ident::default(), values);
                    let extended = front.filter(|_| extends(first)).map(|front| &front.ty);
                    let is_like = |found: &Candidate<'p>| {
                        !is_value(found.info.kind) && is_static(found) == is_static(first)
                    };
                    match several.iter().all(is_like) && shape.is_known {
                        true => match self.choose(several, extended, &calling) {
                            Choice::One(best) => Some(best),
                            _ => None,
                        },
                        false => None,
                    }
                }
            };
            return match chosen {
                Some(only) => self.say_reference(name, front, &only, group.doubt, shape),
                None => {
                    self.not_found(name, true);
                    let first = self.type_of(kept[0].key);
                    let is_same = kept[1..]
                        .iter()
                        .all(|found| self.type_of(found.key) == first);
                    match is_same && !is_open && shape.is_known {
                        true => Ty::function(false, shape.values.iter().cloned().chain([first])),
                        false => Ty::Unknown,
                    }
                }
            };
        }
        // The code is right, so the only thing with the name is meant, whatever its type is here.
        let has_any = |group: &&Group<'p>| !group.found.is_empty() || group.class.is_some();
        let mut all = groups.iter().filter(has_any);
        let only = all.next().filter(|_| all.next().is_none());
        let has_more = groups.iter().any(|group| group.has_more);
        let front = only.and_then(|only| only.on.as_ref()).or(around);
        match only.map(|group| (&*group.found, group.class, group.doubt)) {
            Some((_, Some(class), _)) if !has_more => {
                self.class_reference(name, class, front, shape)
            }
            Some(([only], None, doubt)) if !has_more => {
                self.say_reference(name, front, only, doubt, shape)
            }
            _ => {
                let doubt = groups.last().map_or(Doubt::None, |group| group.doubt);
                let is_open = count > 0 || has_more || doubt != Doubt::None || front.is_none();
                self.not_found(name, is_open);
                Ty::Unknown
            }
        }
    }

    fn say_reference(
        &mut self,
        name: Ident,
        front: Option<&Front>,
        only: &Candidate<'p>,
        doubt: Doubt,
        shape: &Shape,
    ) -> Ty {
        if !only.info.is_std || self.view.declares(name.name) {
            self.doubt = doubt;
        }
        self.say_member(name, only);
        let calling = self.with_values(name, self.passed_to(front, only, shape));
        let Some(front) = front else {
            let result = self.apply(only, None, &calling);
            return self.function_like(shape, None, only, result);
        };
        let is_first = front.is_unbound && !is_static(only);
        let receiver = match shape.values.first() {
            Some(first) if is_first => self.receiver_like(&front.ty, first),
            _ => front.ty.clone(),
        };
        // The type arguments are those of the object, and not of its class.
        let bound = self.view.members(&receiver, name.name).found;
        let bound = bound.into_iter().find(|found| found.key == only.key);
        let result = self.apply(bound.as_ref().unwrap_or(only), Some(&receiver), &calling);
        self.function_like(shape, is_first.then_some(receiver), only, result)
    }

    /// `::Type` makes an object.
    fn class_reference(
        &mut self,
        name: Ident,
        class: Key,
        front: Option<&Front>,
        shape: &Shape,
    ) -> Ty {
        self.say(name.span, self.view.link_to(class));
        let constructors = self.constructors(class);
        let values = self.passed_to_new(front, class, shape);
        let calling = self.with_values(Ident::default(), values);
        match self.choose_constructor(&constructors, &calling) {
            _ if constructors.found.is_empty() && !constructors.is_open => {}
            Choice::One(only) if shape.is_known || constructors.found.len() == 1 => {
                self.say_constructor(name.span, &only);
            }
            _ => self.say_open_constructor(name.span, class),
        }
        self.constructor_like(class, &calling, shape)
    }

    // Types of references.

    fn receiver_like(&self, ty: &Ty, first: &Ty) -> Ty {
        match ty {
            Ty::Class(class, _) => match self.view.as_class(first, *class) {
                Some(args) => Ty::Class(*class, args),
                None => Ty::Class(*class, Args::NONE),
            },
            _ => ty.clone(),
        }
    }

    /// A call with values of these types.
    fn with_values(&self, name: Ident, values: &[Ty]) -> Calling {
        let passed = values.iter().map(|ty| Passed {
            name: None,
            is_spread: false,
            what: What::Value(ty.clone().into()),
        });
        Calling {
            name: Ident {
                span: Span::NONE,
                ..name
            },
            passed: passed.collect(),
            ..Calling::default()
        }
    }

    /// The type of a reference to a function.
    fn function_like(
        &self,
        shape: &Shape,
        receiver: Option<Ty>,
        found: &Candidate<'p>,
        result: Ty,
    ) -> Ty {
        if shape.is_known {
            return Ty::function(false, shape.values.iter().cloned().chain([result]));
        }
        let values = found.types.map_or(&[][..], |types| &types.values);
        let values = values.iter().map(|_| Ty::Unknown);
        Ty::function(false, receiver.into_iter().chain(values).chain([result]))
    }

    /// `T::new` in Java, or `::T` in Kotlin.
    fn constructor_reference(&mut self, on: Option<On>, shape: &Shape) -> Ty {
        let Some(On::Class(class)) = on else {
            return Ty::Unknown;
        };
        let calling = self.with_values(Ident::default(), &shape.values);
        self.constructor_like(class, &calling, shape)
    }

    /// The type of a reference to a constructor.
    fn constructor_like(&mut self, class: Key, calling: &Calling, shape: &Shape) -> Ty {
        let found = self.constructors(class);
        let mut result = Ty::Class(class, Args::NONE);
        if shape.is_known
            && let Choice::One(found) = self.choose_constructor(&found, calling)
        {
            result = self.apply(&found, None, calling);
        }
        Ty::function(false, shape.values.iter().cloned().chain([result]))
    }
}
