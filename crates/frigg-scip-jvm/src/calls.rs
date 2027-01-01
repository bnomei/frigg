//! Selects overloads under the caller's Java or Kotlin rules and infers call results.
//!
//! Defer lambda bodies and callable references until the target signature is known.
//! If unknown argument types prevent a choice, the call stays open but can still
//! supply a result type for the next lookup when all remaining candidates agree.

use std::sync::LazyLock;

use frigg_scip::{Key, Name};
use smallvec::{SmallVec, smallvec};

use crate::ast::{
    Argument, ClassKind, Construct, Constructed, Expr, ExprId, Flags, Ident, Lambda,
    MAX_PARAMETERS, MemberKind, New, Primitive, Span, TypeRef,
};
use crate::code::{Coder, Hint, Implied, On, Shape, Stable, Value};
use crate::names::{extends, is_invoke};
use crate::project::CONSTRUCTOR;
use crate::references::Behind;
use crate::types::{Args, Likely, Null, Ty, Wild};
use crate::view::{Candidate, Candidates, Link, Meaning};

const COPY: &str = "copy";

/// Call-site information available before overload selection.
#[derive(Debug, Default)]
pub(super) struct Calling {
    pub name: Ident,
    pub opening: Span,
    pub types: Vec<Ty>,
    pub passed: Vec<Passed>,
    pub has_trailing: bool,
    /// No explicit receiver or expected result type constrains generic inference.
    pub is_alone: bool,
    /// A Java invocation used as a qualifier cannot infer type arguments from a target type.
    pub is_qualifier: bool,
    /// A written receiver, rather than a possible implicit receiver of a lambda.
    pub has_receiver: bool,
    /// Receiver nullability.
    pub on: Null,
    /// Receiver type is external to the project.
    pub is_on_foreign: bool,
    /// Stable path to the receiver for flow-sensitive checks.
    pub stable: Option<Stable>,
}

#[derive(Debug)]
pub(super) struct Passed {
    pub name: Option<Ident>,
    pub is_spread: bool,
    pub what: What,
}

#[derive(Debug)]
pub(super) enum What {
    Value(Value),
    /// A contextually typed lambda. An omitted parameter list leaves its arity unknown.
    Lambda {
        id: ExprId,
        count: Option<usize>,
        /// Explicit parameter types, if present.
        written: Vec<Option<Ty>>,
        /// Explicit signature of an anonymous function (`fun(..) { .. }`).
        own: Option<Ty>,
    },
    Reference {
        id: ExprId,
        /// See [`Coder::behind`].
        behind: Option<Vec<Behind>>,
    },
}

impl What {
    fn is_function(&self) -> bool {
        match self {
            Self::Value(value) => matches!(value.ty, Ty::Function { .. }),
            _ => true,
        }
    }
}

impl Calling {
    /// Work estimate for testing one candidate.
    pub(super) fn steps(&self) -> usize {
        self.passed.len() * 8 + 8
    }

    pub(super) fn count(&self) -> usize {
        self.passed.len()
    }

    /// The sole argument is a lambda or callable reference.
    pub(super) fn is_function(&self) -> bool {
        matches!(&*self.passed, [only] if !matches!(only.what, What::Value(_)))
    }

    /// An unresolved callable reference cannot rule out a function type.
    pub(super) fn has_unknown_reference(&self) -> bool {
        self.passed
            .iter()
            .any(|passed| matches!(passed.what, What::Reference { behind: None, .. }))
    }

    pub(super) fn first(&self) -> Option<&Value> {
        match &self.passed.first()?.what {
            What::Value(value) => Some(value),
            _ => None,
        }
    }
}

pub(super) enum Choice<'p> {
    One(Candidate<'p>),
    /// Remaining candidates when no unique target is certain.
    Open(Vec<Candidate<'p>>),
    None,
}

/// Partial substitution of type parameters at a call site.
struct Bindings {
    free: Vec<Key>,
    /// `None` can still take a type from a function input. `Some(Ty::Unknown)` records
    /// an existing constraint that the input must not overwrite.
    found: Vec<Option<Ty>>,
    /// Explicit type arguments such as `listOf<Any>(..)` disable inference.
    is_written: bool,
}

impl Bindings {
    fn index(&self, key: Key) -> Option<usize> {
        self.free.iter().position(|free| *free == key)
    }

    fn put_into(&self, ty: &Ty) -> Ty {
        if self.free.is_empty() {
            return ty.clone();
        }
        ty.replace(&|key| {
            let index = self.index(key)?;
            Some(self.found[index].clone().unwrap_or_default())
        })
    }
}

/// `None` maps a Java argument to a Kotlin extension receiver, not a value parameter.
type ArgumentPlaces = SmallVec<[Option<usize>; 2]>;

/// Argument mapping and applicability for one candidate.
struct Fit {
    places: ArgumentPlaces,
    /// Java tries fixed arity without boxing, then with boxing, then expanded varargs.
    /// Kotlin uses only the first slot, with its own conversion rules.
    phases: [Likely; 3],
    /// Parameters without a supplied argument.
    missing: usize,
}

const NO_FIT: [Likely; 3] = [Likely::No; 3];

impl Fit {
    fn first(&self, at_least: Likely) -> Option<usize> {
        self.phases.iter().position(|likely| *likely >= at_least)
    }
}

/// Java primitive widening conversions.
fn widens(one: Primitive, other: Primitive) -> bool {
    use Primitive::{Boolean, Byte, Char, Double, Float, Int, Long, Short};
    let rank = |primitive| match primitive {
        Byte => 0,
        Short | Char => 1,
        Int => 2,
        Long => 3,
        Float => 4,
        Double => 5,
        Boolean => 6,
    };
    one == other || one != Boolean && other != Boolean && other != Char && rank(one) < rank(other)
}

impl<'p> Coder<'_, '_, 'p> {
    /// Defer arguments whose types depend on overload selection.
    pub(super) fn calling(
        &mut self,
        name: Ident,
        types: &[Ty],
        arguments: &[Argument],
        has_trailing: bool,
    ) -> Calling {
        let mut passed = Vec::with_capacity(arguments.len());
        for argument in arguments {
            passed.push(Passed {
                name: argument.name,
                is_spread: argument.is_spread,
                what: self.what(argument.value),
            });
        }
        Calling {
            name,
            types: types.to_vec(),
            passed,
            has_trailing,
            ..Calling::default()
        }
    }

    fn what(&mut self, id: ExprId) -> What {
        let code = self.code();
        let expr = match code.exprs.get(id.at()) {
            Some(Expr::Labeled { body, .. }) => code.exprs.get(body.at()),
            expr => expr,
        };
        match expr {
            Some(Expr::Lambda(lambda)) => What::Lambda {
                id,
                count: lambda.has_parameters.then_some(lambda.parameters.len()),
                written: self.written_types(lambda),
                own: self.own_type(lambda),
            },
            Some(Expr::Reference { .. }) => What::Reference {
                id,
                behind: self.behind(id),
            },
            _ => {
                let value = self.expr(id, &Ty::Unknown);
                // In `is ? () -> 1 : () -> 2`, the lambdas get their type from the method.
                let is_vague = !self.view.is_kotlin() && matches!(value.ty, Ty::Function { .. });
                What::Value(if is_vague { Value::default() } else { value })
            }
        }
    }

    fn own_type(&self, lambda: &Lambda) -> Option<Ty> {
        let function = lambda.function.as_deref()?;
        let ty = |id| {
            let mut silent = |_, _| {};
            self.view
                .resolve_type(self.place, self.code(), id, &mut silent)
        };
        let result = match function.result {
            Some(result) => ty(result),
            None if function.is_value => Ty::Unknown,
            None => Ty::Void,
        };
        let written = self.written_types(lambda).into_iter();
        let written = written.map(Option::unwrap_or_default);
        let receiver = function.receiver.map(ty);
        let parts = receiver.into_iter().chain(written).chain([result]);
        Some(Ty::function(function.receiver.is_some(), parts))
    }

    pub(super) fn shape_of(&self, ty: &Ty) -> Shape {
        match self.view.function_type(ty) {
            Some((mut values, result)) => Shape {
                contexts: values.drain(..ty.contexts().min(values.len())).collect(),
                values,
                result,
                has_receiver: matches!(
                    ty,
                    Ty::Function {
                        has_receiver: true,
                        ..
                    }
                ),
                is_known: true,
                ..Shape::default()
            },
            None => Shape {
                is_free: *ty == Ty::Void,
                ..Shape::default()
            },
        }
    }

    /// Substitute upper bounds for free method type parameters.
    pub(super) fn free_bounds(&self, found: &Candidate<'p>, ty: &Ty) -> Ty {
        let ty = ty.with(found.parameters, &found.args);
        match &ty {
            Ty::Parameter(key) if found.info.parameters.iter().any(|own| own.key == *key) => {
                self.view.bound(&ty)
            }
            _ => ty,
        }
    }

    // Choosing.

    /// Map arguments to parameters before comparing types, accounting for defaults and varargs.
    pub(super) fn places(
        &self,
        found: &Candidate<'p>,
        calling: &Calling,
    ) -> Option<(ArgumentPlaces, usize)> {
        let values = &found.info.values;
        let passed = &calling.passed;
        let is_kotlin = self.view.is_kotlin();
        let (types, parameters) = (calling.types.len(), found.info.parameters.len());
        // Java permits explicit type arguments on non-generic methods.
        let is_ignored = !is_kotlin && parameters == 0;
        if types > 0 && types != parameters && found.info.kind == MemberKind::Method && !is_ignored
        {
            return None;
        }
        let mut places = ArgumentPlaces::with_capacity(passed.len());
        let mut is_given: SmallVec<[bool; 8]> = smallvec![false; values.len()];
        let mut next = 0;
        let has_receiver = found.types.is_some_and(|types| types.receiver.is_some());
        if has_receiver && !is_kotlin && passed.is_empty() {
            return None;
        }
        for (index, argument) in passed.iter().enumerate() {
            if index == 0 && has_receiver && !is_kotlin {
                // `UserKt.greet(user, text)` calls the extension `user.greet(text)`.
                places.push(None);
                continue;
            }
            while values.get(next).is_some_and(|value| value.is_context) {
                is_given[next] = true;
                next += 1;
            }
            let is_trailing = calling.has_trailing && index + 1 == passed.len();
            let place = if is_trailing {
                values.len().checked_sub(1)?
            } else if let Some(name) = argument.name {
                let mut names = values.iter();
                names.position(|value| value.name == name.name)?
            } else {
                next
            };
            let value = values.get(place)?;
            if (is_given[place] || argument.is_spread) && !value.is_vararg
                || is_trailing && value.is_vararg
            {
                return None;
            }
            is_given[place] = true;
            places.push(Some(place));
            if !is_trailing {
                next = if value.is_vararg { place } else { place + 1 };
            }
        }
        // Omitted `copy` arguments retain their original property values.
        let is_copy =
            found.info.kind == MemberKind::Constructor && calling.name.name == Name::of(COPY);
        let mut missing = 0;
        for (place, (value, is_given)) in values.iter().zip(is_given).enumerate() {
            if is_given || value.is_context {
                continue;
            }
            // A Kotlin default alone does not generate a shorter method for Java.
            if !is_kotlin
                && found.info.kind == MemberKind::Method
                && !value.is_vararg
                && !(found.info.has_jvm_overloads && value.has_default)
            {
                return None;
            }
            let has_default = value.has_default || value.is_vararg || is_copy;
            if !has_default && self.inherits_default(found, place) == Likely::No {
                return None;
            }
            missing += 1;
        }
        Some((places, missing))
    }

    /// Kotlin overrides can inherit default argument values.
    fn inherits_default(&self, found: &Candidate<'p>, place: usize) -> Likely {
        let info = found.info;
        let Some(owner) = info.owner else {
            return Likely::No;
        };
        if !info.flags.has(Flags::OVERRIDE) || info.language != crate::ast::Language::Kotlin {
            return Likely::No;
        }
        let above = self.view.same_above(owner, found.key);
        // The overridden declaration is unknown, so inherited defaults remain possible.
        if above.is_empty() {
            return Likely::Maybe;
        }
        let mut above = above.iter().filter_map(|key| self.view.member(*key));
        Likely::when(above.any(|(info, _)| {
            let value = info.values.get(place);
            value.is_some_and(|value| value.has_default)
        }))
    }

    /// Check that every omitted parameter has a known default.
    fn defaults(&self, found: &Candidate<'p>, places: &[Option<usize>]) -> Likely {
        if !found.info.flags.has(Flags::OVERRIDE) {
            return Likely::Yes;
        }
        let values = found.info.values.iter().enumerate();
        let mut left = values.filter(|(place, value)| {
            !(value.has_default || value.is_vararg || value.is_context)
                && !places.contains(&Some(*place))
        });
        match left.all(|(place, _)| self.inherits_default(found, place) == Likely::Yes) {
            true => Likely::Yes,
            false => Likely::Maybe,
        }
    }

    fn wanted(&self, found: &Candidate<'p>, place: Option<usize>, is_element: bool) -> Ty {
        let Some(types) = found.types else {
            return Ty::Unknown;
        };
        let Some(place) = place else {
            return types.receiver.as_deref().cloned().unwrap_or_default();
        };
        let ty = types.values.get(place).cloned().unwrap_or_default();
        let is_vararg = found.info.values[place].is_vararg;
        // Java stores the vararg array type; Kotlin stores its element type.
        let is_written_as_array = found.info.language == crate::ast::Language::Java;
        match (is_vararg, is_written_as_array, is_element) {
            (true, true, true) => match ty {
                Ty::Array(element) => element.get(0).cloned().unwrap_or_default(),
                other => other,
            },
            (true, false, false) => Ty::array_like(ty, false),
            _ => ty,
        }
    }

    fn fit(&self, found: &Candidate<'p>, calling: &Calling) -> Option<Fit> {
        let (places, missing) = self.places(found, calling)?;
        // Omitted parameters may inherit defaults.
        let most = match missing > 0 && self.defaults(found, &places) == Likely::Maybe {
            true => Likely::Maybe,
            false => Likely::Yes,
        };
        let most = most.and(self.has_contexts(found));
        let has_vararg = found
            .info
            .values
            .last()
            .is_some_and(|value| value.is_vararg);
        let mut phases = NO_FIT;
        let limits = self.limits(found);
        let fits = |phase: usize, is_element: bool| {
            let mut all = most;
            for (argument, place) in calling.passed.iter().zip(&places) {
                let is_element = match self.view.is_kotlin() {
                    true => !argument.is_spread,
                    false => is_element,
                };
                let wanted = self.wanted(found, *place, is_element);
                if let (What::Value(value), false) = (&argument.what, limits.is_empty()) {
                    all = all.and(self.is_within(&limits, &wanted, &value.ty));
                }
                let wanted = self.free_bounds(found, &wanted);
                all = all.and(self.takes(&argument.what, &wanted, phase));
                if let What::Lambda { written, .. } = &argument.what {
                    all = all.and(self.takes_written(found, written, &wanted));
                }
                if let (What::Value(value), Some(types), Some(place)) =
                    (&argument.what, found.types, place)
                    && types.values_null.get(*place) == Some(&Null::Never)
                    && self.view.is_kotlin()
                {
                    all = all.and(match value.null {
                        _ if value.ty == Ty::Null => Likely::No,
                        // A flow condition may already exclude null.
                        Null::Can => Likely::Maybe,
                        _ => Likely::Yes,
                    });
                }
                if all == Likely::No {
                    break;
                }
            }
            all
        };
        if self.view.is_kotlin() {
            phases[0] = fits(1, true);
        } else {
            if places.len() == found.info.values.len() || !has_vararg {
                phases[0] = fits(0, false);
                phases[1] = fits(1, false);
            }
            if has_vararg {
                phases[2] = fits(1, true);
            }
        }
        Some(Fit {
            places,
            phases,
            missing,
        })
    }

    /// Check whether the surrounding scope supplies the required `context(..)` values.
    fn has_contexts(&self, found: &Candidate<'p>) -> Likely {
        let values = found.info.values.iter();
        let mut contexts = values.enumerate().filter(|(_, value)| value.is_context);
        let mut all = Likely::Yes;
        while let (Some((place, _)), true) = (contexts.next(), all > Likely::No) {
            let wanted = self.free_bounds(found, &self.wanted(found, Some(place), true));
            let levels = self.levels.iter().map(|level| &level.ty);
            let given = levels.chain(&self.contexts);
            let fits = given.map(|ty| self.view.is_subtype(ty, &wanted));
            all = all.and(fits.fold(Likely::No, Likely::or));
        }
        all
    }

    /// Match explicitly typed lambda parameters against the expected inputs.
    fn takes_written(&self, found: &Candidate<'p>, written: &[Option<Ty>], wanted: &Ty) -> Likely {
        let Some((values, _)) = self.view.function_type(wanted) else {
            return Likely::Yes;
        };
        let values = &values[wanted.contexts().min(values.len())..];
        // The receiver is not among the parameters.
        let values = &values[values.len().saturating_sub(written.len())..];
        let is_own = |key: Key| found.info.parameters.iter().any(|own| own.key == key);
        let pairs = values.iter().zip(written);
        let pairs = pairs.filter_map(|(value, written)| Some((value, written.as_ref()?)));
        pairs.fold(Likely::Yes, |all, (value, written)| {
            all.and(match value.mentions(&is_own) {
                // Inference can narrow the bound to the explicit lambda parameter type.
                true => {
                    let value = self.free_bounds(found, value);
                    match self.view.is_subtype(written, &value) {
                        Likely::No => self.view.is_subtype(&value, written),
                        likely => likely,
                    }
                }
                false => self.view.is_subtype(value, written),
            })
        })
    }

    /// Non-Object class bounds, with generic arguments erased.
    pub(super) fn limits(&self, found: &Candidate<'p>) -> Vec<(Key, Ty)> {
        let own = found.info.parameters.iter();
        let bounds = found.types.map_or(&[][..], |types| &types.bounds);
        let limits = own.zip(bounds).filter_map(|(own, bound)| match bound {
            Ty::Class(class, _) if *class != self.view.known.object => {
                Some((own.key, Ty::Class(*class, Args::NONE)))
            }
            _ => None,
        });
        limits.collect()
    }

    /// Check inferred type arguments against their bounds.
    pub(super) fn is_within(&self, limits: &[(Key, Ty)], wanted: &Ty, passed: &Ty) -> Likely {
        let mut bindings = Bindings {
            free: limits.iter().map(|(key, _)| *key).collect(),
            found: vec![None; limits.len()],
            is_written: false,
        };
        self.bind(wanted, passed, &mut bindings);
        let found = bindings.found.iter().zip(limits);
        let all = found.map(|(found, (key, bound))| match found {
            Some(ty) => self.view.is_subtype(ty, bound),
            None if matches!(passed, Ty::Null | Ty::Nothing) => Likely::Yes,
            None => match wanted.mentions(&|other| other == *key) {
                true => Likely::Maybe,
                false => Likely::Yes,
            },
        });
        let wild = match passed {
            Ty::Class(_, args) if !self.view.is_kotlin() => args.wild(),
            _ => Wild::default(),
        };
        let is_generic = |bound: &Ty| match bound {
            Ty::Class(class, _) => {
                let info = self.view.info(*class);
                info.is_none_or(|info| !info.parameters.is_empty())
            }
            _ => false,
        };
        // `? super B` can stand for `? super T`, but not surely for `T`.
        let taken = match (wanted, passed) {
            (Ty::Class(wanted, args), Ty::Class(own, _)) if wanted == own => args.wild().ins,
            _ => 0,
        };
        // `? extends Integer` alone cannot establish `T : Comparable<T>`.
        let is_unclear = wild.ins & !taken != 0
            || wild != Wild::default() && limits.iter().any(|(_, bound)| is_generic(bound));
        match all.fold(Likely::Yes, Likely::and) {
            // A `Comparator<Object>` is one of numbers, too.
            Likely::No if self.view.has_in(wanted) => Likely::Maybe,
            Likely::Yes if is_unclear && !limits.is_empty() => Likely::Maybe,
            fits => fits,
        }
    }

    /// Check dependent bounds such as `V : T` in `<T, E : Id<T>, V : T> List<E>.find(id: V)`.
    /// A shared supertype for `T` can still satisfy an apparent mismatch.
    fn follows_others(
        &self,
        found: &Candidate<'p>,
        receiver: Option<&Ty>,
        calling: &Calling,
    ) -> Likely {
        let own = &found.info.parameters;
        let place_of = |bound: &Ty| match bound {
            Ty::Parameter(key) => own.iter().position(|own| own.key == *key),
            _ => None,
        };
        let bounds = found.types.map_or(&[][..], |types| &types.bounds);
        if !self.view.is_kotlin() || !bounds.iter().any(|bound| place_of(bound).is_some()) {
            return Likely::Yes;
        }
        let Some((places, _)) = self.places(found, calling) else {
            return Likely::Maybe;
        };
        let mut bindings = Bindings {
            found: vec![None; own.len()],
            is_written: false,
            free: own.iter().map(|own| own.key).collect(),
        };
        let extended = found.types.and_then(|types| types.receiver.as_deref());
        if let (Some(extended), Some(receiver)) = (extended, receiver) {
            self.bind(extended, receiver, &mut bindings);
        }
        for (argument, place) in calling.passed.iter().zip(places) {
            if let What::Value(value) = &argument.what {
                let wanted = self.wanted(found, place, !argument.is_spread);
                self.bind(&wanted, &value.ty, &mut bindings);
            }
        }
        for (index, bound) in bounds.iter().enumerate() {
            if let (None, Some(ty)) = (place_of(bound), bindings.found[index].clone()) {
                self.bind(bound, &ty, &mut bindings);
            }
        }
        let bound = bounds.iter().enumerate().filter_map(|(index, bound)| {
            let ty = bindings.found[index].as_ref()?;
            let limit = bindings.found[place_of(bound)?].as_ref();
            let fits = limit.map_or(Likely::Maybe, |limit| self.view.is_subtype(ty, limit));
            Some(fits.or(Likely::Maybe))
        });
        bound.fold(Likely::Yes, Likely::and)
    }

    pub(super) fn fits_value(&self, value: &Ty, calling: &Calling) -> Likely {
        let Ty::Function {
            has_receiver,
            parts,
            ..
        } = value
        else {
            return Likely::Maybe;
        };
        let (contexts, has_receiver) = (value.contexts(), *has_receiver);
        let Some((_, values)) = parts.as_slice().split_last() else {
            return Likely::Maybe;
        };
        let takes = |values: &[Ty]| {
            let passed = calling.passed.iter().zip(values);
            passed.fold(Likely::Yes, |all, (argument, wanted)| {
                // Function types omit per-parameter nullability.
                let is_null = matches!(&argument.what, What::Value(value) if value.ty == Ty::Null);
                let most = Likely::when(!is_null).or(Likely::Maybe);
                all.and(self.takes(&argument.what, wanted, 1)).and(most)
            })
        };
        let count = calling.passed.len();
        let mut found = Likely::when(count == values.len()).and(takes(values));
        let values = &values[contexts.min(values.len())..];
        if contexts > 0 && count == values.len() {
            found = found.or(takes(values));
        }
        if let ([receiver, rest @ ..], true) = (values, has_receiver)
            && count == rest.len()
        {
            // An implicit receiver may match, but its own members take precedence.
            let levels = self.levels.iter().map(|level| match level.is_possible {
                true => Likely::Maybe,
                false => self.view.is_subtype(&level.ty, receiver),
            });
            let has_one = levels.fold(Likely::No, Likely::or).and(Likely::Maybe);
            found = found.or(has_one.and(takes(rest)));
        }
        found
    }

    /// Check a function value's receiver against the supplied receiver type.
    pub(super) fn fits_on(&self, receiver: &Ty, value: &Ty, calling: &Calling) -> Likely {
        let Ty::Function {
            has_receiver: true,
            parts,
            ..
        } = value
        else {
            return Likely::No;
        };
        let [wanted, values @ .., _] = &parts.as_slice()[value.contexts().min(parts.len())..]
        else {
            return Likely::No;
        };
        let passed = calling.passed.iter().zip(values);
        passed.fold(
            Likely::when(calling.passed.len() == values.len())
                .and(self.view.is_subtype(receiver, wanted)),
            |all, (argument, wanted)| all.and(self.takes(&argument.what, wanted, 1)),
        )
    }

    pub(super) fn fits(&self, found: &Candidate<'p>, calling: &Calling) -> Likely {
        let fit = self.fit(found, calling);
        fit.map_or(Likely::No, |fit| {
            fit.phases.into_iter().fold(Likely::No, Likely::or)
        })
    }

    pub(super) fn is_exact(&self, found: &Candidate<'p>, calling: &Calling) -> bool {
        let Some((places, _)) = self.places(found, calling) else {
            return false;
        };
        let mut passed = calling.passed.iter().zip(places);
        passed.all(|(argument, place)| {
            let wanted = self.wanted(found, place, !argument.is_spread);
            let wanted = wanted.with(found.parameters, &found.args);
            matches!(&argument.what, What::Value(value) if value.ty == wanted)
                && !wanted.is_unknown()
        })
    }

    /// Java's first applicability phase excludes boxing.
    pub(super) fn takes(&self, what: &What, wanted: &Ty, phase: usize) -> Likely {
        match what {
            What::Value(value) => self.takes_value(value, wanted, phase),
            What::Lambda { own: Some(own), .. } => {
                let is_like = self.view.is_subtype(own, wanted) != Likely::No;
                Likely::when(is_like).or(self.takes_function(wanted))
            }
            What::Lambda { .. } if self.view.is_reflected(wanted) => Likely::No,
            What::Lambda { count, .. } => match self.view.function_type(wanted) {
                Some((values, _)) => {
                    let taken = values.len().saturating_sub(wanted.contexts());
                    let has_receiver = matches!(
                        wanted,
                        Ty::Function {
                            has_receiver: true,
                            ..
                        }
                    );
                    let taken = taken - usize::from(has_receiver).min(taken);
                    Likely::when(match count {
                        Some(count) => *count == taken,
                        None => taken <= 1,
                    })
                }
                None => self.takes_function(wanted),
            },
            What::Reference { behind, .. } => match self.view.function_type(wanted) {
                Some((values, result)) => {
                    let behind = behind.as_ref();
                    let is_like =
                        |behind: &Vec<_>| self.can_be_like(behind, &values, &result, false);
                    Likely::when(behind.is_none_or(is_like))
                }
                None if self.view.is_reflected(wanted) => Likely::Yes,
                None => self.takes_function(wanted),
            },
        }
    }

    /// Agreement on shared type arguments favors an extension but is not required:
    /// a common supertype can satisfy the receiver and argument together.
    pub(super) fn agrees(&self, found: &Candidate<'p>, receiver: &Ty, calling: &Calling) -> bool {
        let own = found.types.and_then(|types| types.receiver.as_deref());
        let (Some(own), Some((places, _)), false) = (
            own,
            self.places(found, calling),
            found.info.parameters.is_empty(),
        ) else {
            return true;
        };
        let free = found.info.parameters.iter().map(|own| own.key);
        let mut bindings = Bindings {
            found: vec![None; found.info.parameters.len()],
            is_written: false,
            free: free.collect(),
        };
        self.bind(own, receiver, &mut bindings);
        let loose = |wanted: &Ty| {
            let ty = wanted.replace(&|key| {
                let bound = bindings.found[bindings.index(key)?].as_ref()?;
                // A type parameter in the type of the receiver is one of the code around the call.
                // Only the same type is certain to fit there.
                Some(bound.replace(&|_| Some(Ty::Unknown)))
            });
            self.free_bounds(found, &ty)
        };
        let mut passed = calling.passed.iter().zip(places);
        passed.all(|(argument, place)| {
            let wanted = self.wanted(found, place, !argument.is_spread);
            let is_same = match &argument.what {
                What::Value(value) => value.ty == bindings.put_into(&wanted),
                _ => false,
            };
            is_same || self.takes(&argument.what, &loose(&wanted), 1) == Likely::Yes
        })
    }

    /// Could an unresolved parameter type accept a function?
    fn takes_function(&self, wanted: &Ty) -> Likely {
        match wanted {
            Ty::Class(class, _) => {
                let known = self.view.known;
                let is_any =
                    [known.object, known.function].contains(class) && self.view.is_kotlin();
                let info = self.view.info(*class);
                let is_interface = info.is_none_or(|info| info.kind == ClassKind::Interface);
                match is_interface && self.view.above(*class).is_open {
                    true => Likely::Maybe,
                    false => Likely::when(is_any),
                }
            }
            Ty::Unknown | Ty::Outside(..) | Ty::Parameter(_) | Ty::All(_) => Likely::Maybe,
            _ => Likely::No,
        }
    }

    fn takes_value(&self, value: &Value, wanted: &Ty, phase: usize) -> Likely {
        let is_kotlin = self.view.is_kotlin();
        if is_kotlin {
            match (&value.ty, wanted) {
                (Ty::Primitive(_), Ty::Primitive(wanted)) if value.is_literal => {
                    use Primitive::{Byte, Int, Long, Short};
                    return match wanted {
                        Byte | Short if value.is_computed => Likely::Maybe,
                        wanted => Likely::when(matches!(wanted, Byte | Short | Int | Long)),
                    };
                }
                (Ty::Class(..), Ty::Class(wanted, _)) if value.is_literal => {
                    let info = self.view.info(*wanted);
                    let unsigned = ["UByte", "UShort", "UInt", "ULong"].map(Name::of);
                    if info.is_some_and(|info| info.is_std && unsigned.contains(&info.name)) {
                        return Likely::Yes;
                    }
                }
                _ => {}
            }
            return self.view.is_subtype(&value.ty, wanted);
        }
        match (&value.ty, wanted) {
            (Ty::Unknown, _) | (_, Ty::Unknown) => Likely::Maybe,
            (Ty::Primitive(one), Ty::Primitive(other)) => Likely::when(widens(*one, *other)),
            (Ty::Primitive(_), _) if phase == 0 => Likely::No,
            (one, Ty::Primitive(other)) => match (phase, self.view.unboxed(one)) {
                (0, _) => match one {
                    Ty::Outside(..) | Ty::Class(..) | Ty::Array(_) | Ty::Null => Likely::No,
                    _ => Likely::Maybe,
                },
                (_, Some(one)) => Likely::when(widens(one, *other)),
                (_, None) => match one {
                    Ty::Parameter(_) | Ty::All(_) => Likely::Maybe,
                    _ => Likely::No,
                },
            },
            (one, wanted) => self.view.is_subtype(one, wanted),
        }
    }

    pub(super) fn is_below(&self, one: &Candidate<'p>, other: &Candidate<'p>) -> bool {
        let (Some(own), Some(theirs)) = (one.info.owner, other.info.owner) else {
            return false;
        };
        let above = self.view.above(own);
        let mut classes = above.classes.iter();
        !self.view.spend(above.classes.len()) || classes.any(|(class, _)| *class == theirs)
    }

    /// Kotlin prefers the more specific result type on an intersection receiver, falling
    /// back to declaration order. Java fields cannot be overridden.
    pub(super) fn gives_closer(&self, one: &Candidate<'p>, other: &Candidate<'p>) -> Likely {
        let is_field = |found: &Candidate<'p>| found.info.kind == MemberKind::Field;
        if is_field(one) != is_field(other) {
            return Likely::when(is_field(one));
        }
        let ty = |found: &Candidate<'p>| {
            let ty = self.type_of(found.key).with(found.parameters, &found.args);
            let has_no_code = [Flags::ABSTRACT, Flags::EXPECT].iter();
            let mut has_no_code = has_no_code.map(|flag| found.info.flags.has(*flag));
            if ty.is_unknown() && has_no_code.any(|has| has) {
                // No body is available for inference on abstract or `expect` members.
                return Ty::Void;
            }
            let own = |key: Key| found.info.parameters.iter().any(|own| own.key == key);
            // Each function has type parameters of its own.
            ty.replace(&|key| own(key).then_some(Ty::Void))
        };
        let (own, theirs) = (ty(one), ty(other));
        if self.view.is_some(&own) || self.view.is_some(&theirs) {
            return Likely::No;
        }
        // Kotlin prefers explicit nullability over a Java platform type.
        let is_vague = |found: &Candidate<'p>, ty: &Ty| {
            found.info.language == crate::ast::Language::Java
                && !matches!(ty, Ty::Primitive(_) | Ty::Void)
        };
        let is_vaguer = !is_vague(one, &own) && is_vague(other, &theirs);
        let plain = |ty: Ty| self.view.unboxed(&ty).map_or(ty, Ty::Primitive);
        let (own, theirs) = (plain(own), plain(theirs));
        if own == theirs && !own.is_unknown() {
            let null = |found: &Candidate<'p>| found.types.map(|types| types.null);
            let is_closer = null(one) == Some(Null::Never) && null(other) == Some(Null::Can);
            return Likely::when(is_closer || is_vaguer);
        }
        let is_like = self.view.is_subtype(&own, &theirs);
        match self.view.is_subtype(&theirs, &own) {
            Likely::Yes => Likely::No,
            Likely::Maybe => is_like.and(Likely::Maybe),
            Likely::No => is_like,
        }
    }

    fn hides(&self, one: &Candidate<'p>, other: &Candidate<'p>) -> bool {
        if self.view.is_same_method(one, other) != Likely::Yes {
            return false;
        }
        if one.info.owner.is_none() || other.info.owner.is_none() {
            return false;
        }
        if self.is_below(one, other) {
            return true;
        }
        // Unrelated receiver types can intersect. Only identical parameter types unify methods.
        let types = |found: &Candidate<'p>| {
            let values = found.types.map_or(&[][..], |types| &types.values);
            let values = values.iter();
            let values = values.map(|ty| ty.with(found.parameters, &found.args));
            values.collect::<Vec<_>>()
        };
        types(one) == types(other)
            && (!self.view.is_kotlin() || self.gives_closer(other, one) == Likely::No)
    }

    /// Candidates arrive subclass first. Budget exhaustion makes override filtering inconclusive.
    pub(super) fn without_overridden(&self, found: &[Candidate<'p>]) -> Vec<Candidate<'p>> {
        let mut kept = Vec::<Candidate<'p>>::new();
        for candidate in found {
            let owner = candidate.info.owner;
            let is_member = owner.is_some() && !candidate.info.is_top;
            let is_other = |other: &&Candidate<'p>| is_member && other.info.owner != owner;
            let count = kept.iter().filter(is_other).count();
            if !self.view.spend(count * 8 + kept.len() / 4 + 4) {
                break;
            }
            if count > 0 {
                // In `A & B`, a member of `B` can override one `A` inherits from an interface.
                let is_hidden = |other: &Candidate<'p>| {
                    self.is_below(candidate, other) && self.hides(candidate, other)
                };
                kept.retain(|other| !(is_other(&other) && is_hidden(other)));
            }
            let mut others = kept.iter().filter(is_other);
            if !others.any(|other| self.hides(other, candidate)) {
                kept.push(candidate.clone());
            }
        }
        kept
    }

    pub(super) fn choose(
        &self,
        found: &[Candidate<'p>],
        receiver: Option<&Ty>,
        calling: &Calling,
    ) -> Choice<'p> {
        let mut kept = self.without_overridden(found);
        if !self.view.spend(kept.len() * calling.steps()) {
            return Choice::Open(kept);
        }
        let mut fits = Vec::with_capacity(kept.len());
        kept.retain(|found| match self.fit(found, calling) {
            Some(mut fit) => {
                // Cap extension applicability at the certainty of the receiver match.
                let extends = found.types.is_some_and(|types| types.receiver.is_some());
                if let (Some(receiver), true, true) = (receiver, extends, self.view.is_kotlin()) {
                    let accepts = self.accepts(found, receiver);
                    fit.phases = fit.phases.map(|likely| likely.and(accepts));
                }
                let follows = self.follows_others(found, receiver, calling);
                fit.phases = fit.phases.map(|likely| likely.and(follows));
                fits.push(fit);
                true
            }
            None => false,
        });
        if let ([only], false) = (&*kept, self.view.is_kotlin()) {
            // Assume valid Java: incomplete type information cannot rule out the sole candidate.
            return Choice::One(only.clone());
        }
        let mut fitting = kept.into_iter().zip(fits);
        let fitting = fitting
            .by_ref()
            .filter(|(_, fit)| fit.first(Likely::Maybe).is_some());
        let mut fitting = fitting.collect::<Vec<_>>();
        if let [(only, _)] = &*fitting {
            return Choice::One(only.clone());
        }
        if self.view.is_kotlin() {
            let is_last = |(found, _): &(Candidate<'p>, Fit)| found.info.flags.has(Flags::LAST);
            let (last, first): (Vec<_>, Vec<_>) = fitting.into_iter().partition(is_last);
            let is_sure = first.iter().any(|(_, fit)| fit.phases[0] == Likely::Yes);
            if !is_sure && !last.is_empty() && !first.is_empty() {
                let all = first.into_iter().chain(last);
                return Choice::Open(all.map(|(found, _)| found).collect());
            }
            fitting = if first.is_empty() { last } else { first };
            if let [(only, _)] = &*fitting {
                return Choice::One(only.clone());
            }
        }
        // Kotlin prefers direct matches over argument adaptation.
        if self.view.is_kotlin() {
            let is_made = |(found, fit): &(Candidate<'p>, Fit)| self.adapts(found, fit, calling);
            let (made, plain): (Vec<_>, Vec<_>) = fitting.into_iter().partition(is_made);
            let best = plain.iter().map(|(_, fit)| fit.phases[0]).max();
            let best = match calling.has_unknown_reference() {
                true => best.min(Some(Likely::Maybe)),
                false => best,
            };
            fitting = plain;
            if best != Some(Likely::Yes) {
                fitting.extend(made.into_iter().map(|(found, mut fit)| {
                    fit.phases[0] = fit.phases[0].and(best.map_or(Likely::Yes, |_| Likely::Maybe));
                    (found, fit)
                }));
            }
            if let [(only, _)] = &*fitting {
                return Choice::One(only.clone());
            }
        }
        if self.depends_on_code(&fitting, calling) {
            for (_, fit) in &mut fitting {
                fit.phases = fit.phases.map(|likely| likely.and(Likely::Maybe));
            }
        }
        let certain = fitting.iter().filter_map(|(_, fit)| fit.first(Likely::Yes));
        let Some(phase) = certain.min() else {
            let all = fitting.into_iter().map(|(found, _)| found);
            let all = all.collect::<Vec<_>>();
            return match all.is_empty() {
                true => Choice::None,
                false => Choice::Open(all),
            };
        };
        let rivals = fitting
            .iter()
            .filter(|(_, fit)| fit.first(Likely::Maybe).is_some_and(|first| first <= phase));
        let mut rivals = rivals.collect::<Vec<_>>();
        // Charge the full pairwise comparison before ranking: a prefix can have a false winner.
        if !self.view.spend(rivals.len() * rivals.len()) {
            return Choice::Open(Vec::new());
        }
        let find = |rivals: &[&(Candidate<'p>, Fit)]| {
            rivals.iter().enumerate().position(|(index, one)| {
                one.1.phases[phase] == Likely::Yes
                    && rivals.iter().enumerate().all(|(at, other)| {
                        at == index || self.is_better(one, other, receiver, calling, index < at)
                    })
            })
        };
        // Java looks at a later phase only if nothing fits in an earlier one.
        let is_early = |(_, fit): &&(Candidate<'p>, Fit)| fit.first(Likely::Maybe) < Some(phase);
        if !self.view.is_kotlin() && rivals.iter().any(is_early) {
            return Choice::Open(rivals.iter().map(|(found, _)| found.clone()).collect());
        }
        let mut best = find(&rivals);
        if best.is_none() && self.view.is_kotlin() {
            // Prefer candidates accepting the function without adaptation.
            let plain = rivals.iter().copied();
            let plain = plain.filter(|(found, fit)| !self.makes_object(found, fit, calling));
            let plain = plain.collect::<Vec<_>>();
            best = find(&plain);
            if best.is_some() {
                rivals = plain;
            }
        }
        // Erasing type parameters can hide distinctions such as `List<T>` versus `List<T?>`.
        let is_like = |one: &(Candidate<'p>, Fit), other: &(Candidate<'p>, Fit)| {
            let types = |found: &Candidate<'p>| {
                let types = found.types?;
                let receiver = types.receiver.as_deref().into_iter();
                let types = receiver.chain(&*types.values);
                let own = |key: Key| found.info.parameters.iter().any(|own| own.key == key);
                let plain = |ty: &Ty| ty.replace(&|key| own(key).then_some(Ty::Unknown));
                Some(types.map(plain).collect::<Vec<_>>())
            };
            one.0.info.is_top && other.0.info.is_top && types(&one.0) == types(&other.0)
        };
        let is_unclear = rivals.len() > 2
            && self.view.is_kotlin()
            && rivals.iter().enumerate().any(|(index, one)| {
                let mut others = rivals[index + 1..].iter();
                others.any(|other| is_like(one, other))
            });
        // Unknown parameter types can hide a subclass override.
        let is_overridden = |best: &Candidate<'p>, before: &[&(Candidate<'p>, Fit)]| {
            let is_member = best.info.owner.is_some() && !best.info.is_top;
            let mut before = before.iter().filter(|_| is_member);
            before.any(|(other, _)| self.view.is_same_method(other, best) == Likely::Maybe)
        };
        // Use a potentially inaccessible overload only as a fallback.
        let is_far =
            |best: &Candidate<'p>| best.is_far && fitting.iter().any(|(other, _)| !other.is_far);
        match best.map(|index| (index, &rivals[index].0)) {
            Some((index, best))
                if !is_unclear && !is_far(best) && !is_overridden(best, &rivals[..index]) =>
            {
                Choice::One(best.clone())
            }
            _ => Choice::Open(rivals.iter().map(|(found, _)| found.clone()).collect()),
        }
    }

    /// Does the argument require conversion to a functional interface?
    fn makes_object(&self, found: &Candidate<'p>, fit: &Fit, calling: &Calling) -> bool {
        let mut passed = calling.passed.iter().zip(&fit.places);
        passed.any(|(argument, place)| {
            let wanted = || self.free_bounds(found, &self.wanted(found, *place, true));
            argument.what.is_function() && self.as_function(wanted()).is_some()
        })
    }

    /// Check for Java functional interface conversion or adaptation of a callable
    /// reference by omitting arguments or discarding its result.
    fn adapts(&self, found: &Candidate<'p>, fit: &Fit, calling: &Calling) -> bool {
        let is_kotlin = found.info.language == crate::ast::Language::Kotlin;
        let mut passed = calling.passed.iter().zip(&fit.places);
        passed.any(|(argument, place)| {
            argument.what.is_function() && {
                let wanted = self.free_bounds(found, &self.wanted(found, *place, true));
                let info = match wanted {
                    Ty::Class(class, _) => self.view.info(class),
                    _ => None,
                };
                let is_java = info.is_some_and(|info| info.language == crate::ast::Language::Java);
                (is_kotlin && is_java || matches!(argument.what, What::Reference { .. }))
                    && self
                        .view
                        .function_type(&wanted)
                        .is_some_and(|(values, result)| {
                            let is_like = |behind: &Vec<_>| {
                                let result = &result;
                                self.can_be_like(behind, &values, result, true)
                            };
                            is_kotlin && is_java
                                || match &argument.what {
                                    What::Reference { behind, .. } => {
                                        !behind.as_ref().is_none_or(is_like)
                                    }
                                    _ => false,
                                }
                        })
            }
        })
    }

    /// Function type for a Kotlin call's functional interface conversion.
    fn as_function(&self, ty: Ty) -> Option<Ty> {
        match ty {
            Ty::Class(..) if self.view.is_kotlin() && !self.view.is_reflected(&ty) => {
                let (values, result) = self.view.function_type(&ty)?;
                Some(Ty::function(false, values.into_iter().chain([result])))
            }
            _ => None,
        }
    }

    /// Differing target signatures may require inspecting a lambda body or callable reference.
    fn depends_on_code(&self, fitting: &[(Candidate<'p>, Fit)], calling: &Calling) -> bool {
        let passed = calling.passed.iter().enumerate();
        let mut functions = passed.filter(|(_, passed)| match passed.what {
            What::Value(_) => false,
            // Kotlin overload selection here does not inspect lambda bodies.
            What::Lambda { .. } => !self.view.is_kotlin(),
            What::Reference { .. } => true,
        });
        functions.any(|(index, _)| {
            let wanted = fitting.iter().map(|(found, fit)| {
                let ty = self.wanted(found, fit.places[index], true);
                let (values, result) = self.view.function_type(&ty)?;
                // Java checks lambda results against type parameter bounds.
                let limits = match self.view.is_kotlin() {
                    true => Vec::new(),
                    false => self.limits(found),
                };
                let own = |key: Key| {
                    let mut own = found.info.parameters.iter();
                    own.any(|own| own.key == key).then(|| {
                        let limit = limits.iter().find(|limit| limit.0 == key);
                        limit.map_or(Ty::Unknown, |(_, limit)| limit.clone())
                    })
                };
                let parts = values.into_iter().chain([result]).map(|ty| {
                    let ty = ty.with(found.parameters, &found.args);
                    ty.replace(&own)
                });
                Some(parts.collect::<Vec<_>>())
            });
            // An unresolved Kotlin callable reference may still select an `Any` overload.
            let is_unknown = matches!(
                calling.passed[index].what,
                What::Reference { behind: None, .. }
            );
            let has_any = self.view.is_kotlin() && is_unknown;
            let mut wanted = wanted.filter(|wanted| has_any || wanted.is_some());
            let first = wanted.next();
            first.is_some_and(|first| wanted.any(|other| other != first))
        })
    }

    fn is_better(
        &self,
        one: &(Candidate<'p>, Fit),
        other: &(Candidate<'p>, Fit),
        receiver: Option<&Ty>,
        calling: &Calling,
        is_first: bool,
    ) -> bool {
        let is_element = self.view.is_kotlin() || one.1.first(Likely::Yes) == Some(2);
        let written = |found: &(Candidate<'p>, Fit), index: usize| {
            self.wanted(&found.0, found.1.places[index], is_element)
        };
        let is_own = |found: &Candidate<'p>, ty: &Ty| {
            ty.mentions(&|key| found.info.parameters.iter().any(|own| own.key == key))
        };
        let (limits, other_limits) = (self.limits(&one.0), self.limits(&other.0));
        let mut is_closer = true;
        let mut is_other_closer = true;
        let mut compare = |one: &Ty, other: &Ty, argument: Option<&What>| {
            is_closer &= self.is_closer(one, other, argument);
            is_other_closer &= self.is_closer(other, one, argument);
        };
        let mut nulls = Vec::new();
        // Compare the number of functional interface conversions.
        let mut made = (0, 0);
        let mut is_within = true;
        let mut is_other_within = true;
        for (index, argument) in calling.passed.iter().enumerate() {
            let (own, others) = (written(one, index), written(other, index));
            is_within &= self.is_within(&other_limits, &others, &own) != Likely::No;
            is_other_within &= self.is_within(&limits, &own, &others) != Likely::No;
            // A function that calls itself can be inside of its own type parameters.
            let is_free = is_own(&one.0, &own) || is_own(&other.0, &others);
            let mut own = self.free_bounds(&one.0, &own);
            let mut others = self.free_bounds(&other.0, &others);
            if argument.what.is_function() {
                let functions = [&own, &others].map(|ty| self.as_function(ty.clone()));
                let [function, other_function] = functions;
                made.0 += usize::from(function.is_some());
                made.1 += usize::from(other_function.is_some());
                own = function.unwrap_or(own);
                others = other_function.unwrap_or(others);
            }
            compare(&own, &others, (!is_free).then_some(&argument.what));
            let null = |found: &(Candidate<'p>, Fit)| {
                let types = found.0.types?;
                types.values_null.get(found.1.places[index]?).copied()
            };
            // Untracked `suspend` differences can outrank function nullability.
            if self.view.is_kotlin() && own == others && !matches!(own, Ty::Function { .. }) {
                nulls.push((null(one), null(other)));
            }
        }
        if receiver.is_some() {
            let extended = |found: &Candidate<'p>| {
                let receiver = found.types.and_then(|types| types.receiver.as_deref());
                receiver.map(|receiver| self.free_bounds(found, receiver))
            };
            let (own, others) = (extended(&one.0), extended(&other.0));
            if let (Some(one), Some(other)) = (&own, &others) {
                compare(one, other, None);
            }
            let null = |found: &Candidate<'p>| {
                let null = found.types?.receiver_null;
                (null != Null::Unknown).then_some(null)
            };
            if self.view.is_kotlin() && own == others {
                nulls.push((null(&one.0), null(&other.0)));
            }
        }
        // Java varargs specificity can depend on the next unsupplied parameter.
        let count = calling.passed.len();
        if !self.view.is_kotlin() && one.1.first(Likely::Yes) == Some(2) {
            let next = |found: &(Candidate<'p>, Fit)| {
                let last = found.0.info.values.len().checked_sub(1);
                let ty = self.wanted(&found.0, last.map(|last| last.min(count)), true);
                (last == Some(count), self.free_bounds(&found.0, &ty))
            };
            let ((has_next, own), (has_other_next, others)) = (next(one), next(other));
            is_closer &= !has_other_next || self.is_closer(&own, &others, None);
            is_other_closer &= !has_next || self.is_closer(&others, &own, None);
        }
        // Break ties between equal types in favor of non-null parameters.
        for pair in nulls {
            let is_vague = |one, other| one == Some(Null::Unknown) && other == Some(Null::Never);
            if is_vague(pair.0, pair.1) || is_vague(pair.1, pair.0) {
                return false;
            }
            is_closer &= pair != (Some(Null::Can), Some(Null::Never));
            is_other_closer &= pair != (Some(Null::Never), Some(Null::Can));
        }
        match (is_closer && is_within, is_other_closer && is_other_within) {
            (true, false) => true,
            (false, _) => false,
            (true, true) => {
                // For equal types, prefer the Kotlin overload requiring fewer adaptations.
                let needs = |found: &(Candidate<'p>, Fit)| {
                    let has_vararg = found.0.info.values.iter().any(|value| value.is_vararg);
                    let is_generic = !found.0.info.parameters.is_empty();
                    (has_vararg, found.1.missing, is_generic)
                };
                // Nested uses of `T` lose nullability information.
                let is_vague = |found: &(Candidate<'p>, Fit)| {
                    let types = found.0.types.into_iter();
                    let mut types = types.flat_map(|types| {
                        let is_part = |ty: &&Ty| !matches!(ty, Ty::Parameter(_));
                        let receiver = types.receiver.as_deref().into_iter();
                        receiver.chain(types.values.iter().filter(is_part))
                    });
                    types.any(|ty| is_own(&found.0, ty))
                };
                if made.0 != made.1 {
                    return made.0 < made.1;
                }
                let (own, others) = (needs(one), needs(other));
                if self.view.is_kotlin() && own.2 && !others.2 && own < others && is_vague(one) {
                    return false;
                }
                let is_member = !one.0.info.is_top && !other.0.info.is_top;
                match own.cmp(&others) {
                    std::cmp::Ordering::Less => true,
                    std::cmp::Ordering::Greater => false,
                    // Two interfaces ask for the same method.
                    std::cmp::Ordering::Equal => {
                        let (one, other) = (&one.0, &other.0);
                        is_member
                            && one.info.owner != other.info.owner
                            && match self.view.is_kotlin()
                                && !self.is_below(one, other)
                                && !self.is_below(other, one)
                            {
                                true if is_first => self.gives_closer(other, one) == Likely::No,
                                true => self.gives_closer(one, other) == Likely::Yes,
                                false => is_first,
                            }
                    }
                }
            }
        }
    }

    fn is_closer(&self, one: &Ty, other: &Ty, argument: Option<&What>) -> bool {
        if one == other {
            return !one.is_unknown();
        }
        if let Some(What::Value(value)) = argument
            && !value.ty.is_unknown()
        {
            if value.ty == *one {
                return true;
            }
            if value.ty == *other {
                return false;
            }
        }
        match (one, other) {
            (Ty::Primitive(one), Ty::Primitive(other)) => match self.view.is_kotlin() {
                true => *one == Primitive::Int,
                false => widens(*one, *other),
            },
            _ => self.view.is_subtype(one, other) == Likely::Yes,
        }
    }

    // Results.

    /// Resolve deferred arguments against the chosen signature and infer the result type.
    pub(super) fn apply(
        &mut self,
        found: &Candidate<'p>,
        receiver: Option<&Ty>,
        calling: &Calling,
    ) -> Ty {
        let is_constructor = found.info.kind == MemberKind::Constructor;
        let mut free = Vec::new();
        if is_constructor && found.args.is_empty() {
            free.extend(found.parameters.iter().map(|own| own.key));
        }
        free.extend(found.info.parameters.iter().map(|own| own.key));
        let mut bindings = Bindings {
            found: vec![None; free.len()],
            is_written: calling.types.len() == free.len(),
            free,
        };
        if bindings.is_written {
            bindings.found = calling.types.iter().cloned().map(Some).collect();
        }
        let places = self.places(found, calling);
        let (places, _) = places.unwrap_or_else(|| (smallvec![None; calling.passed.len()], 0));
        // Parameters of the class are free only while a new object is made.
        let known = |ty: Ty| match is_constructor && found.args.is_empty() {
            true => ty,
            false => ty.with(found.parameters, &found.args),
        };
        if let Some(own) = found.types.and_then(|types| types.receiver.as_deref())
            && let Some(receiver) = receiver
        {
            self.bind(&known(own.clone()), receiver, &mut bindings);
        }
        let is_expanded = places.len() != found.info.values.len();
        let wanted = calling.passed.iter().zip(&places).map(|(argument, place)| {
            let is_element = match self.view.is_kotlin() {
                true => !argument.is_spread,
                false => is_expanded || !matches!(&argument.what, What::Value(value) if matches!(value.ty, Ty::Array(_))),
            };
            known(self.wanted(found, *place, is_element))
        });
        let all_wanted = wanted.collect::<Vec<_>>();
        // Use function parameter types only when other arguments leave a binding unresolved.
        let is_function = |what: &What| matches!(what, What::Value(value) if matches!(value.ty, Ty::Function { .. }));
        let pairs = || calling.passed.iter().zip(&all_wanted);
        let plain = pairs().filter(|(argument, _)| !is_function(&argument.what));
        let functions = pairs().filter(|(argument, _)| is_function(&argument.what));
        for (argument, wanted) in plain.chain(functions) {
            match &argument.what {
                What::Value(value) => self.bind(wanted, &value.ty, &mut bindings),
                What::Lambda { written, .. } => {
                    let written = written.iter().cloned().collect::<Option<Vec<_>>>();
                    if let Some(written) = written.filter(|written| !written.is_empty()) {
                        let written = written.into_iter().chain([Ty::Nothing]);
                        self.bind(wanted, &Ty::function(false, written), &mut bindings);
                    }
                }
                What::Reference { .. } => {}
            }
        }
        // In `<S, T : S>`, infer an unbound `S` from `T`.
        let bounds = found.types.map_or(&[][..], |types| &types.bounds);
        for (own, bound) in found.info.parameters.iter().zip(bounds) {
            let Ty::Parameter(above) = bound else {
                continue;
            };
            if let (Some(own), Some(above)) = (bindings.index(own.key), bindings.index(*above))
                && bindings.found[above].is_none()
            {
                bindings.found[above] = bindings.found[own].clone();
            }
        }
        for ((argument, wanted), place) in calling.passed.iter().zip(&all_wanted).zip(&places) {
            if let Some(name) = argument.name {
                self.say_value(name, found, *place);
            }
            let mut shape = match &argument.what {
                What::Value(_) => continue,
                _ => self.shape_of(&bindings.put_into(wanted)),
            };
            if let Ty::Function { parts, .. } = wanted
                && let Some(first @ Ty::Parameter(_)) = parts.get(wanted.contexts())
            {
                // `run`, `let` and `with` propagate receiver or argument nullability to the lambda.
                let passed = calling.passed.iter().zip(&all_wanted);
                let passed = passed.filter(|(_, wanted)| *wanted == first);
                let passed = passed.map(|(passed, _)| match &passed.what {
                    What::Value(value) => value.null,
                    _ => Null::Unknown,
                });
                let extended = found.types.and_then(|types| types.receiver.as_deref());
                let on = (extended == Some(first)).then_some(calling.on);
                shape.null = passed.chain(on).max().unwrap_or_default();
            }
            let ty = match argument.what {
                What::Lambda { id, .. } => self.lambda(id, &shape, Some(calling.name.name)),
                What::Reference { id, .. } => match self.expr_reference(id, &shape) {
                    On::Value(value) => value.ty,
                    _ => Ty::Unknown,
                },
                What::Value(_) => continue,
            };
            self.bind(wanted, &ty, &mut bindings);
        }
        self.null = match (is_constructor, found.types) {
            (true, _) => Null::Never,
            (false, Some(types)) => types.null,
            (false, None) => Null::Unknown,
        };
        self.implied = self.promises(found, calling);
        let result = self.type_of(found.key);
        // In Java's `B<T extends B<T>>`, a method returning T still exposes B's
        // members when the receiver supplies no concrete T. Check before substitution
        // loses the parameter, and substitute into the bound just once.
        if let Ty::Parameter(key) = result
            && found.info.language == crate::ast::Language::Java
            && let Some(index) = found
                .parameters
                .iter()
                .position(|own| own.key == key && own.is_bounded)
            && found.args.get(index).is_none_or(Ty::is_unknown)
            && let Ty::Class(class, args) = self.view.bound(&result)
            && Some(class) == found.info.owner
            && args.get(index) == Some(&result)
        {
            return known(Ty::Class(class, args));
        }
        let result = known(result);
        // In `fetch(i).method()` with `<T> T fetch(int i)`, only T's upper bound
        // constrains inference. An unknown argument to `<T> T fetch(T i)` is different.
        if calling.is_qualifier
            && !self.view.is_kotlin()
            && calling.types.is_empty()
            && let [parameter] = &*found.info.parameters
            && result == Ty::Parameter(parameter.key)
            && let Some(types) = found.types
            && types.receiver.is_none()
            && types
                .values
                .iter()
                .all(|ty| ty.is_complete() && !ty.mentions(&|key| key == parameter.key))
        {
            return self.view.bound(&result).with(found.parameters, &found.args);
        }
        let ty = bindings.put_into(&result);
        match (&ty, receiver.map(|receiver| self.view.bound(receiver))) {
            // `a.getClass()` is a `Class<? extends A>`.
            (Ty::Class(class, _), Some(Ty::Class(own, _)))
                if *class == self.view.known.class
                    && found.info.is_std
                    && found.info.name == Name::of("getClass") =>
            {
                let args = Args::new([Ty::Class(own, Args::NONE)]).unwrap_or_default();
                Ty::Class(*class, args.with_wild(Wild { outs: 1, ins: 0 }))
            }
            _ => ty,
        }
    }

    /// Apply known library null checks. Project `implies` contracts invalidate smart casts
    /// on the receiver and arguments because their predicates are not interpreted.
    fn promises(&mut self, found: &Candidate<'p>, calling: &Calling) -> Option<Box<Implied>> {
        static OF_NULL: LazyLock<[Name; 2]> =
            LazyLock::new(|| ["isNullOrEmpty", "isNullOrBlank"].map(Name::of));
        if found.info.is_std {
            let stable = calling.stable.clone()?;
            let is_about_null = OF_NULL.contains(&found.info.name);
            return is_about_null.then(|| Implied::when_false(Hint::Present(stable)));
        }
        if !found.info.flags.has(Flags::CONTRACT) {
            return None;
        }
        let passed = calling
            .passed
            .iter()
            .filter_map(|passed| match &passed.what {
                What::Value(value) => value.stable.clone(),
                _ => None,
            });
        let hints = passed
            .chain(calling.stable.clone())
            .map(|of| Hint::Cast(of, Ty::Unknown, Null::Unknown))
            .collect::<Vec<_>>();
        self.apply_hints(&hints);
        Some(Implied::always(hints))
    }

    fn say_value(&mut self, name: Ident, found: &Candidate<'p>, place: Option<usize>) {
        let value = place.and_then(|place| found.info.values.get(place));
        match value {
            Some(_) if found.info.is_std => self.say(name.span, Link::Outside),
            Some(value) => {
                if let Some(property) = value.property {
                    self.say(name.span, Link::Key(property));
                }
                self.say(name.span, Link::Key(value.key));
            }
            None => self.not_found(name, true),
        }
    }

    /// Infer type arguments by matching a parameter against the supplied value.
    fn bind(&self, wanted: &Ty, passed: &Ty, bindings: &mut Bindings) {
        if bindings.free.is_empty() || bindings.is_written || !self.view.spend(1) {
            return;
        }
        let pairs = |wanted: &Args, passed: &Args, bindings: &mut Bindings| {
            for (wanted, passed) in wanted.as_slice().iter().zip(passed.as_slice()) {
                self.bind(wanted, passed, bindings);
            }
        };
        match (wanted, passed) {
            (_, Ty::Null | Ty::Nothing) => {}
            (Ty::Parameter(key), passed) => {
                let Some(index) = bindings.index(*key) else {
                    return;
                };
                let passed = self.view.boxed(passed.clone());
                bindings.found[index] = Some(match bindings.found[index].take() {
                    Some(known) => self.join([known, passed]),
                    None => passed,
                });
            }
            (Ty::Class(..), Ty::Function { parts, .. }) => {
                let Some((values, result)) = self.view.function_type(wanted) else {
                    return;
                };
                for (index, (wanted, passed)) in values
                    .iter()
                    .chain([&result])
                    .zip(parts.as_slice())
                    .enumerate()
                {
                    match index == values.len() {
                        true => self.bind(wanted, passed, bindings),
                        false => self.bind_taken(wanted, passed, bindings),
                    }
                }
            }
            (Ty::Class(_, args), Ty::Unknown) => {
                // `list + unknown` can have other elements than the list.
                for wanted in args.as_slice() {
                    self.bind(wanted, passed, bindings);
                }
            }
            (Ty::Class(class, args), passed) => {
                if let Some(found) = self.view.as_class(passed, *class) {
                    let is_unclear = found.as_slice().iter().any(Ty::is_unknown);
                    // `compareBy { .. }` compares whatever the call around it wants.
                    if !is_unclear || self.view.function_type(wanted).is_none() {
                        pairs(args, &found, bindings);
                    }
                    // An empty argument list supplies no element type, as in `list ?: emptyList()`.
                    if found.as_slice().is_empty() {
                        for wanted in args.as_slice() {
                            self.bind(wanted, &Ty::Unknown, bindings);
                        }
                    }
                }
            }
            (Ty::Array(one), Ty::Array(other)) => pairs(one, other, bindings),
            (Ty::Outside(one, args), Ty::Outside(other, found)) if one == other => {
                pairs(args, found, bindings);
            }
            (Ty::Function { parts: one, .. }, Ty::Function { parts: other, .. }) => {
                // The result comes last, also when a receiver is missing.
                let (one, other) = (one.as_slice(), other.as_slice());
                if one.len() == other.len() {
                    for (index, (wanted, passed)) in one.iter().zip(other).enumerate() {
                        match index + 1 == one.len() {
                            true => self.bind(wanted, passed, bindings),
                            false => self.bind_taken(wanted, passed, bindings),
                        }
                    }
                } else if let (Some(wanted), Some(passed)) = (one.last(), other.last()) {
                    self.bind(wanted, passed, bindings);
                }
            }
            _ => {}
        }
    }

    /// Function inputs are contravariant: the parameter can accept a wider type.
    fn bind_taken(&self, wanted: &Ty, passed: &Ty, bindings: &mut Bindings) {
        let is_bound = match wanted {
            Ty::Parameter(key) => {
                let index = bindings.index(*key);
                index.is_some_and(|index| bindings.found[index].is_some())
            }
            _ => false,
        };
        if !is_bound && !passed.is_unknown() {
            self.bind(wanted, passed, bindings);
        }
    }

    /// Keep the result type of an ambiguous call only when all candidates agree.
    pub(super) fn apply_any(&mut self, among: &[Candidate<'p>], calling: &Calling) -> Ty {
        let written = Args::new(calling.types.iter().cloned()).unwrap_or_default();
        let mut results = among.iter().map(|found| {
            let ty = self.type_of(found.key);
            let ty = match written.as_slice().len() == found.info.parameters.len() {
                true => ty.with(&found.info.parameters, &written),
                false => ty,
            };
            let ty = ty.with(found.parameters, &found.args);
            let is_free = ty.mentions(&|key| {
                let mut own = found.info.parameters.iter();
                own.any(|own| own.key == key)
            });
            if is_free { Ty::Unknown } else { ty }
        });
        let first = results.next().unwrap_or_default();
        let is_same = !first.is_unknown() && results.all(|other| other == first);
        self.loose_like(calling, &Self::shape_among(among, calling));
        if is_same { first } else { Ty::Unknown }
    }

    /// For a single lambda, keep only the arity and receiver presence shared by all
    /// candidates' final parameters. Leave input and result types unknown.
    pub(super) fn shape_among(among: &[Candidate<'p>], calling: &Calling) -> Shape {
        let is_lambda = |passed: &&Passed| matches!(passed.what, What::Lambda { .. });
        let mut shapes = among.iter().map(|found| {
            let last = found.types.and_then(|types| types.values.last());
            match last {
                Some(Ty::Function {
                    contexts: 0,
                    has_receiver,
                    parts,
                }) => Some((*has_receiver, parts.len())),
                _ => None,
            }
        });
        match shapes.next().flatten() {
            Some((has_receiver, count))
                if shapes.all(|shape| shape == Some((has_receiver, count)))
                    && calling.passed.iter().filter(is_lambda).count() == 1 =>
            {
                Shape {
                    values: vec![Ty::Unknown; count - 1],
                    result: Ty::Unknown,
                    has_receiver,
                    is_known: true,
                    ..Shape::default()
                }
            }
            _ => Shape::default(),
        }
    }

    /// Resolve arguments without a known callee.
    pub(super) fn loose(&mut self, calling: &Calling) {
        let name = calling.name.name;
        let is_imported = || {
            let tiers = self.tiers(name);
            let first = tiers.first();
            first.is_some_and(|tier| tier.is_outside && !tier.is_open && tier.found.is_empty())
        };
        let is_foreign = self.last == Link::Outside && (!self.view.declares(name) || is_imported());
        let shape = self.foreign_shape(calling, is_foreign);
        self.loose_like(calling, &shape);
    }

    /// Only a standalone library call without project inputs can imply a foreign lambda.
    /// In `mock<A> { .. }`, for example, the receiver may be the project type `A`.
    pub(super) fn foreign_shape(&self, calling: &Calling, is_foreign: bool) -> Shape {
        if !is_foreign || !calling.is_alone || !calling.types.is_empty() {
            return Shape::default();
        }
        let mut lambdas = 0;
        let has_own = calling.passed.iter().any(|passed| match &passed.what {
            What::Value(value) => !self.view.is_foreign(&value.ty),
            What::Lambda { .. } => {
                lambdas += 1;
                false
            }
            What::Reference { .. } => true,
        });
        match has_own || lambdas != 1 {
            true => Shape::default(),
            false => Shape {
                result: Ty::Void,
                is_foreign: true,
                ..Shape::default()
            },
        }
    }

    pub(super) fn loose_like(&mut self, calling: &Calling, shape: &Shape) {
        // No data class declares `copy`, but it takes the names of the constructor.
        let can_be_own = calling.name.name == Name::of(COPY) && !calling.is_on_foreign;
        let is_outside = self.last == Link::Outside && !can_be_own;
        for argument in &calling.passed {
            if let Some(name) = argument.name {
                self.not_found(name, !is_outside);
            }
            match argument.what {
                What::Value(_) => {}
                What::Lambda { id, .. } => {
                    self.lambda(id, shape, Some(calling.name.name));
                }
                What::Reference { id, .. } => {
                    self.expr_reference(id, &Shape::default());
                }
            }
        }
        self.null = Null::Unknown;
        self.implied = None;
    }

    pub(super) fn invoke(&mut self, value: &Ty, calling: &Calling) -> Ty {
        match value {
            Ty::Function { parts, .. } => {
                let Some((result, values)) = parts.as_slice().split_last() else {
                    return Ty::Unknown;
                };
                // The receiver can be in front of the dot.
                let offset = values.len().saturating_sub(calling.passed.len());
                for (index, argument) in calling.passed.iter().enumerate() {
                    if let Some(name) = argument.name {
                        self.not_found(name, true);
                    }
                    let wanted = values.get(offset + index).cloned().unwrap_or_default();
                    let shape = self.shape_of(&wanted);
                    match argument.what {
                        What::Value(_) => {}
                        What::Lambda { id, .. } => {
                            self.lambda(id, &shape, None);
                        }
                        What::Reference { id, .. } => {
                            self.expr_reference(id, &shape);
                        }
                    }
                }
                self.null = Null::Unknown;
                self.implied = None;
                result.clone()
            }
            Ty::Unknown => {
                self.last = Link::Open;
                self.loose(calling);
                Ty::Unknown
            }
            value => {
                let name = Ident {
                    name: Name::of("invoke"),
                    span: calling.opening,
                };
                let mut members = self.view.members(value, name.name);
                members
                    .found
                    .retain(|found| is_invoke(found) && !extends(found));
                let mut is_open = members.is_open;
                let found = match self.choose(&members.found, Some(value), calling) {
                    Choice::One(found) => found,
                    Choice::Open(among) => return self.apply_any(&among, calling),
                    Choice::None => {
                        let tiers = self.tiers(name.name);
                        is_open |= tiers.iter().any(|tier| tier.is_open || tier.is_outside);
                        let extensions = tiers.iter().flat_map(|tier| &tier.found);
                        let extensions = extensions
                            .filter(|found| is_invoke(found))
                            .filter(|found| self.accepts(found, value) == Likely::Yes)
                            .cloned()
                            .collect::<Vec<_>>();
                        let Choice::One(found) = self.choose(&extensions, Some(value), calling)
                        else {
                            self.loose(calling);
                            return Ty::Unknown;
                        };
                        found
                    }
                };
                // The identifier already links to the value. Only a unique project operator
                // gets a second occurrence, on the call delimiter rather than on that name.
                if !is_open && !found.is_doubtful && !found.info.is_std {
                    // An implicit receiver can shadow an extension, but not a member
                    // of the value whose name we already resolved.
                    if extends(&found) {
                        self.say_member(name, &found);
                    } else {
                        self.say(name.span, self.view.link_to_member(found.key));
                    }
                }
                self.apply(&found, Some(value), calling)
            }
        }
    }

    // Operators.

    pub(super) fn operator(
        &mut self,
        name: &str,
        at: Span,
        on: &Ty,
        arguments: &[ExprId],
        values: &[Value],
    ) -> Ty {
        let mut passed = Vec::with_capacity(arguments.len() + values.len());
        for argument in arguments {
            passed.push(self.what(*argument));
        }
        passed.extend(values.iter().cloned().map(What::Value));
        let passed = passed.into_iter().map(|what| Passed {
            name: None,
            is_spread: false,
            what,
        });
        let calling = Calling {
            name: Ident {
                name: Name::of(name),
                span: at,
            },
            passed: passed.collect(),
            ..Calling::default()
        };
        let is_built_in = match on {
            Ty::Unknown | Ty::Nothing => true,
            Ty::Primitive(_) => !self.extends_operator(on, calling.name.name),
            _ => false,
        };
        if !self.view.is_kotlin() || is_built_in {
            self.last = Link::Outside;
            self.loose(&calling);
            return Ty::Unknown;
        }
        let before = std::mem::replace(&mut self.is_operator, true);
        // Only function arguments still need contextual typing.
        let ty = self.call_method(on, &calling);
        self.is_operator = before;
        ty
    }

    pub(super) fn own_operator(
        &mut self,
        name: &str,
        at: Span,
        on: &Ty,
        values: &[Value],
    ) -> Option<Ty> {
        if matches!(on, Ty::Unknown) {
            return None;
        }
        let own = Name::of(name);
        let has_member = !self.view.members(on, own).found.is_empty();
        if !has_member && !self.extends_operator(on, own) {
            return None;
        }
        Some(self.operator(name, at, on, &[], values))
    }

    /// Whether a function with the name of an operator extends a type.
    fn extends_operator(&self, on: &Ty, name: Name) -> bool {
        let tiers = self.tiers(name);
        let mut all = tiers.iter().flat_map(|tier| &tier.found);
        all.any(|found| extends(found) && self.accepts(found, on) == Likely::Yes)
    }

    pub(super) fn infix(&mut self, left: &Value, name: Ident, right: ExprId) -> Ty {
        let calling = Calling {
            name,
            passed: vec![Passed {
                name: None,
                is_spread: false,
                what: self.what(right),
            }],
            ..Calling::default()
        };
        let calling = Calling {
            on: left.null,
            ..calling
        };
        self.call_method(&left.ty, &calling)
    }

    // Constructors.

    /// Resolve generated data-class `componentN` and `copy` against the primary constructor.
    /// `own` contains explicit declarations competing for the same name.
    pub(super) fn call_data(
        &mut self,
        of: &Ty,
        own: &[Candidate<'p>],
        calling: &Calling,
    ) -> Option<Ty> {
        static PARTS: LazyLock<[Name; MAX_PARAMETERS]> =
            LazyLock::new(|| std::array::from_fn(|at| Name::of(&format!("component{}", at + 1))));
        let Ty::Class(class, args) = of else {
            return None;
        };
        let name = calling.name;
        let is_copy = name.name == Name::of(COPY);
        if !is_copy && calling.count() > 0 || !self.view.info(*class)?.flags.has(Flags::DATA) {
            return None;
        }
        let part = PARTS.iter().position(|part| *part == name.name);
        if !is_copy && part.is_none() {
            return None;
        }
        let found = self.view.own_members(*class, args, Name::of(CONSTRUCTOR));
        let mut found = found.found.into_iter();
        let found = found.find(|found| found.info.flags.has(Flags::PRIMARY))?;
        if let Some(part) = part {
            let ty = found.types?.values.get(part)?;
            self.say(name.span, Link::Outside);
            self.null = Null::Unknown;
            return Some(ty.clone().with(found.parameters, &found.args));
        }
        let fits = self.fits(&found, calling);
        let has_own = own.iter().any(|own| self.fits(own, calling) != Likely::No);
        // A function without parameters is called before one that has values for all of them.
        if fits == Likely::No || has_own && calling.count() == 0 {
            return None;
        }
        if has_own || fits == Likely::Maybe && self.has_extension(of, calling) {
            self.not_found(name, true);
            self.loose(calling);
            return Some(Ty::Unknown);
        }
        self.say(name.span, Link::Outside);
        self.apply(&found, None, calling);
        Some(of.clone())
    }

    pub(super) fn constructors(&self, class: Key) -> Candidates<'p> {
        self.view.constructors(class, &Args::NONE)
    }

    pub(super) fn choose_constructor(
        &self,
        among: &Candidates<'p>,
        calling: &Calling,
    ) -> Choice<'p> {
        match among.is_open {
            true => Choice::Open(Vec::new()),
            false => self.choose(&among.found, None, calling),
        }
    }

    /// Resolve a constructor after linking the class name.
    pub(super) fn construct_class(&mut self, class: Key, calling: &Calling) -> Ty {
        let plain = Ty::class(class, calling.types.iter().cloned());
        let constructors = self.constructors(class);
        let name = calling.name;
        match self.choose_constructor(&constructors, calling) {
            Choice::One(found) => {
                self.say_constructor(name.span, &found);
                let ty = self.apply(&found, None, calling);
                return if ty.is_unknown() { plain } else { ty };
            }
            Choice::Open(among) => {
                self.say_open_constructor(name.span, class);
                self.apply_any(&among, calling);
                self.null = Null::Never;
                return plain;
            }
            Choice::None => {}
        }
        let info = self.view.info(class);
        if info.is_some_and(|info| info.kind == ClassKind::Interface)
            && let [only] = &*calling.passed
            && let What::Lambda { id, .. } = only.what
        {
            let shape = self.shape_of(&plain);
            if shape.is_known {
                self.lambda(id, &shape, Some(name.name));
                return plain;
            }
        }
        // `operator fun invoke` of the companion or object.
        let object = self.object(class);
        let invoke = Name::of("invoke");
        let found = match object.ty.is_unknown() {
            true => Vec::new(),
            false => self.view.members(&object.ty, invoke).found,
        };
        match self.choose(&found, Some(&object.ty), calling) {
            Choice::One(found) => {
                self.say_member(name, &found);
                self.apply(&found, Some(&object.ty), calling)
            }
            Choice::Open(among) => self.apply_any(&among, calling),
            Choice::None => {
                self.last = match self.view.is_std(class) {
                    true => Link::Outside,
                    false => Link::Open,
                };
                self.loose(calling);
                self.null = Null::Never;
                plain
            }
        }
    }

    fn link_like(ty: &Ty) -> Link {
        match ty.is_unknown() {
            true => Link::Open,
            false => Link::Outside,
        }
    }

    /// Follows the arguments of an annotation. In Java their names are those of methods.
    pub(super) fn annotate(&mut self, ty: &Ty, calling: &Calling) {
        let Ty::Class(class, _) = ty else {
            self.last = Self::link_like(ty);
            return self.loose(calling);
        };
        let constructors = self.constructors(*class);
        if let ([only], false) = (&*constructors.found, constructors.is_open) {
            self.apply(only, None, calling);
            return;
        }
        for argument in &calling.passed {
            if let Some(name) = argument.name {
                let own = self.view.own_members(*class, &Args::NONE, name.name);
                match &*own.found {
                    [only] => self.say_member(name, only),
                    _ => self.not_found(name, !self.view.is_std(*class)),
                }
            }
        }
    }

    pub(super) fn say_constructor(&mut self, at: Span, found: &Candidate<'p>) {
        let link = self.view.link_to_member(found.key);
        if link != Link::Outside {
            self.say(at, link);
        }
    }

    /// The class is known, but not which of its constructors this calls.
    pub(super) fn say_open_constructor(&mut self, at: Span, class: Key) {
        if !self.view.is_std(class) {
            self.say(at, Link::Open);
        }
    }

    /// `new T(..)`. Returns the type that it names.
    pub(super) fn new_type(&mut self, new: &New) -> Ty {
        let code = self.code();
        let outer = new.outer.map(|outer| self.expr(outer, &Ty::Unknown));
        let last = match code.types.get(new.ty.at()) {
            Some(TypeRef::Named(parts)) => parts.last().map(|part| part.name),
            _ => None,
        };
        let name = last.unwrap_or_default();
        let ty = match (outer, last) {
            (Some(Value { ty, .. }), Some(name)) => {
                let nested = match &ty {
                    Ty::Class(class, _) => self.view.nested_type(*class, name.name),
                    _ => None,
                };
                if let Some(TypeRef::Named(parts)) = code.types.get(new.ty.at()) {
                    let arguments = parts.iter().flat_map(|part| &part.arguments);
                    for argument in arguments {
                        self.ty(*argument);
                    }
                }
                match nested {
                    Some(Meaning::Class(nested)) => {
                        self.say(name.span, self.view.link_to(nested));
                        Ty::Class(nested, Args::NONE)
                    }
                    _ => {
                        self.not_found(name, true);
                        Ty::Unknown
                    }
                }
            }
            _ => self.ty(new.ty),
        };
        let calling = self.calling(name, &[], &new.arguments, false);
        let Ty::Class(class, args) = &ty else {
            self.last = Self::link_like(&ty);
            self.loose(&calling);
            return ty;
        };
        let found = match new.class {
            // An anonymous subclass calls a constructor of the named superclass.
            Some(_) => self.view.own_members(*class, args, Name::of(CONSTRUCTOR)),
            None => self.view.constructors(*class, args),
        };
        let inferred = match self.choose_constructor(&found, &calling) {
            Choice::One(found) => {
                self.say_constructor(name.span, &found);
                self.apply(&found, None, &calling)
            }
            Choice::Open(among) => {
                self.say_open_constructor(name.span, *class);
                self.apply_any(&among, &calling);
                Ty::Unknown
            }
            Choice::None => {
                self.loose(&calling);
                Ty::Unknown
            }
        };
        match args.is_empty() && !inferred.is_unknown() {
            true => inferred,
            false => ty,
        }
    }

    /// `this(..)`, `super(..)`, and the arguments of an enum constant.
    pub(super) fn construct(&mut self, construct: &Construct) {
        if let Some(outer) = construct.outer {
            self.expr(outer, &Ty::Unknown);
        }
        let name = Ident {
            name: Name::of(CONSTRUCTOR),
            span: construct.span,
        };
        self.unmade(true, |coder| coder.construct_with(construct, name));
    }

    fn construct_with(&mut self, construct: &Construct, name: Ident) {
        let calling = self.calling(name, &[], &construct.arguments, false);
        let own = self.class_level();
        let mut otherwise = Link::Outside;
        let class = match construct.what {
            Constructed::This => own.map(|own| (own, self.view.own_args(own))),
            Constructed::Super | Constructed::SuperType => {
                let types = own.and_then(|own| self.view.header(own)?.1);
                let first = types.and_then(|types| types.supers.first());
                otherwise = first.map_or(otherwise, Self::link_like);
                match first {
                    Some(Ty::Class(class, args)) => Some((*class, args.clone())),
                    _ => None,
                }
            }
        };
        let found = match &class {
            Some((class, args)) => self.view.own_members(*class, args, name.name),
            None => Candidates::default(),
        };
        let choice = self.choose_constructor(&found, &calling);
        let is_java_super = construct.what == Constructed::Super && !self.view.is_kotlin();
        let link = match &choice {
            Choice::One(found) => self.view.link_to_member(found.key),
            _ => match class.and_then(|(class, _)| self.view.info(class)) {
                // With only `implements`, Java calls Object's constructor.
                Some(info) if is_java_super && info.kind == ClassKind::Interface => Link::Outside,
                Some(info) if !info.is_std => Link::Open,
                _ => otherwise,
            },
        };
        // A standalone `super` has no type occurrence to fall back on.
        if construct.what == Constructed::Super
            || link != Link::Outside && !matches!(choice, Choice::None)
        {
            self.say(name.span, link);
        }
        match choice {
            Choice::One(found) => {
                self.apply(&found, None, &calling);
            }
            Choice::Open(among) => {
                self.apply_any(&among, &calling);
            }
            Choice::None => {
                self.last = link;
                self.loose(&calling);
            }
        }
    }
}
