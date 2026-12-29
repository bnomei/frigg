//! Chooses the function that a call means, and finds the type of its result.
//!
//! Both languages look at the types of the arguments. When one of those is not known and several
//! functions could take it, the call stays open.

use frigg_scip::{Key, Name};

use crate::ast::{
    Argument, ClassKind, Construct, Constructed, Expr, ExprId, Flags, Ident, MemberKind, New,
    Primitive, Span, TypeRef,
};
use crate::code::{Coder, On, Shape, Value};
use crate::project::CONSTRUCTOR;
use crate::types::{Args, Likely, Null, Ty};
use crate::view::{Candidate, Candidates, Link, Meaning};

const COPY: &str = "copy";

/// A name with what is passed to it.
#[derive(Debug, Default)]
pub(super) struct Calling {
    pub name: Ident,
    pub types: Vec<Ty>,
    pub passed: Vec<Passed>,
    pub has_trailing: bool,
    /// Whether this is a call without a receiver whose result nobody asks for. Otherwise the code
    /// around it can decide what a generic function is about.
    pub is_alone: bool,
    /// Whether what it is called on can be `null`.
    pub on: Null,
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
    /// A lambda, whose parameters can depend on the function that gets it. The count is `None` if
    /// it does not say how many it has.
    Lambda {
        id: ExprId,
        count: Option<usize>,
        /// The types that it writes for its parameters.
        written: Vec<Option<Ty>>,
    },
    Reference(ExprId),
}

impl Calling {
    /// About how much work it is to compare it with a function.
    pub(super) fn steps(&self) -> usize {
        self.passed.len() * 4 + 4
    }

    pub(super) fn count(&self) -> usize {
        self.passed.len()
    }

    /// Whether nothing but a lambda or a reference to a function is passed.
    pub(super) fn is_function(&self) -> bool {
        matches!(&*self.passed, [only] if !matches!(only.what, What::Value(_)))
    }

    /// The first value that is passed.
    pub(super) fn first(&self) -> Option<&Value> {
        match &self.passed.first()?.what {
            What::Value(value) => Some(value),
            _ => None,
        }
    }
}

pub(super) enum Choice<'p> {
    One(Candidate<'p>),
    /// Any of these.
    Open(Vec<Candidate<'p>>),
    None,
}

/// What stands for the type parameters of a call, as far as it is known.
struct Bindings {
    free: Vec<Key>,
    found: Vec<Option<Ty>>,
    /// Whether the code says it, as in `listOf<Any>(..)`.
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

/// How the arguments of a call belong to the parameters of a function.
struct Fit {
    /// The parameter for every argument. The receiver has none.
    places: Vec<Option<usize>>,
    /// How well it fits in each of the phases in which Java looks for a method. Kotlin has one.
    phases: [Likely; 3],
    /// How many parameters get no argument.
    missing: usize,
}

const NO_FIT: [Likely; 3] = [Likely::No; 3];

impl Fit {
    fn first(&self, at_least: Likely) -> Option<usize> {
        self.phases.iter().position(|likely| *likely >= at_least)
    }
}

/// Whether Java turns a number into another one without being asked.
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
    /// Follows the arguments of a call, except for those that depend on the function.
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
            },
            Some(Expr::Reference { .. }) => What::Reference(id),
            _ => What::Value(self.expr(id, &Ty::Unknown)),
        }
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

    /// Puts what the type parameters of a function extend in their place.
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

    /// Which parameter gets which argument, and how many get none.
    fn places(
        &self,
        found: &Candidate<'p>,
        calling: &Calling,
    ) -> Option<(Vec<Option<usize>>, usize)> {
        let values = &found.info.values;
        let passed = &calling.passed;
        let is_kotlin = self.view.is_kotlin();
        let (types, parameters) = (calling.types.len(), found.info.parameters.len());
        // Java ignores types that are passed to a method without parameters for them.
        let is_ignored = !is_kotlin && parameters == 0;
        if types > 0 && types != parameters && found.info.kind == MemberKind::Method && !is_ignored
        {
            return None;
        }
        let mut places = Vec::with_capacity(passed.len());
        let mut is_given = vec![false; values.len()];
        let mut next = 0;
        let has_receiver = found.types.is_some_and(|types| types.receiver.is_some());
        if has_receiver && !is_kotlin && passed.is_empty() {
            return None;
        }
        for (index, argument) in passed.iter().enumerate() {
            if index == 0 && has_receiver && !is_kotlin {
                // Java sees the receiver as the first parameter.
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
            if is_given[place] && !value.is_vararg {
                return None;
            }
            is_given[place] = true;
            places.push(Some(place));
            if !is_trailing {
                next = if value.is_vararg { place } else { place + 1 };
            }
        }
        // All that `copy` is not told stays as it is.
        let is_copy =
            found.info.kind == MemberKind::Constructor && calling.name.name == Name::of(COPY);
        let mut missing = 0;
        for (place, (value, is_given)) in values.iter().zip(is_given).enumerate() {
            if is_given || value.is_context {
                continue;
            }
            let has_default = value.has_default || value.is_vararg || is_copy;
            if !has_default && self.inherits_default(found, place) == Likely::No {
                return None;
            }
            missing += 1;
        }
        Some((places, missing))
    }

    /// Whether a function that a Kotlin one overrides has a value for a parameter.
    fn inherits_default(&self, found: &Candidate<'p>, place: usize) -> Likely {
        let info = found.info;
        let Some(owner) = info.owner else {
            return Likely::No;
        };
        if !info.flags.has(Flags::OVERRIDE) || info.language != crate::ast::Language::Kotlin {
            return Likely::No;
        }
        let above = self.view.same_above(owner, found.key);
        // It says that it overrides something, but nobody knows what.
        if above.is_empty() {
            return Likely::Maybe;
        }
        let mut above = above.iter().filter_map(|key| self.view.member(*key));
        Likely::when(above.any(|(info, _)| {
            let value = info.values.get(place);
            value.is_some_and(|value| value.has_default)
        }))
    }

    /// Whether all parameters that get nothing certainly have a value of their own.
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

    /// The type that an argument has to have.
    fn wanted(&self, found: &Candidate<'p>, place: Option<usize>, is_element: bool) -> Ty {
        let Some(types) = found.types else {
            return Ty::Unknown;
        };
        let Some(place) = place else {
            return types.receiver.as_deref().cloned().unwrap_or_default();
        };
        let ty = types.values.get(place).cloned().unwrap_or_default();
        let is_vararg = found.info.values[place].is_vararg;
        // Java writes the type of the array, and Kotlin that of an element.
        let is_written_as_array = found.info.language == crate::ast::Language::Java;
        match (is_vararg, is_written_as_array, is_element) {
            (true, true, true) => match ty {
                Ty::Array(element) => element.get(0).cloned().unwrap_or_default(),
                other => other,
            },
            (true, false, false) => Ty::array(ty),
            _ => ty,
        }
    }

    fn fit(&self, found: &Candidate<'p>, calling: &Calling) -> Option<Fit> {
        let (places, missing) = self.places(found, calling)?;
        // What is left out can have a value further up.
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
                        // A condition around the code can say that it is not.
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

    /// Whether the code around a call has what the function needs as `context(..)`.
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

    /// Whether a lambda that writes the types of its parameters gets values that have them.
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
                // The call decides what the type parameter stands for.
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

    /// The type parameters of a function that stand for more than any object, with what they extend.
    fn limits(&self, found: &Candidate<'p>) -> Vec<(Key, Ty)> {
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

    /// Whether type parameters can stand for what a value makes of them.
    fn is_within(&self, limits: &[(Key, Ty)], wanted: &Ty, passed: &Ty) -> Likely {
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
        all.fold(Likely::Yes, Likely::and)
    }

    /// Whether a value with a function type can be called like this.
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
                // Function types do not say here which of their parts can be `null`.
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
            // The receiver can also be an object around the code. But its members come first.
            let levels = self.levels.iter().map(|level| match level.is_possible {
                true => Likely::Maybe,
                false => self.view.is_subtype(&level.ty, receiver),
            });
            let has_one = levels.fold(Likely::No, Likely::or).and(Likely::Maybe);
            found = found.or(has_one.and(takes(rest)));
        }
        found
    }

    /// Whether a value with a function for a receiver can be called on this one.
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

    /// Whether a function can be called like this.
    pub(super) fn fits(&self, found: &Candidate<'p>, calling: &Calling) -> Likely {
        let fit = self.fit(found, calling);
        fit.map_or(Likely::No, |fit| {
            fit.phases.into_iter().fold(Likely::No, Likely::or)
        })
    }

    /// Whether a function takes exactly the types that are passed.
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

    /// Whether a parameter takes an argument. In the first phase, Java puts nothing into boxes.
    fn takes(&self, what: &What, wanted: &Ty, phase: usize) -> Likely {
        match what {
            What::Value(value) => self.takes_value(value, wanted, phase),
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
                    let is_right = match count {
                        Some(count) => *count == taken || has_receiver && *count + 1 == taken,
                        None => taken <= 1 + usize::from(has_receiver),
                    };
                    Likely::when(is_right)
                }
                None => self.takes_function(wanted),
            },
            What::Reference(_) => match self.view.function_type(wanted) {
                // The number of parameters is looked at when nothing else tells.
                Some(_) => Likely::Yes,
                None => self.takes_function(wanted),
            },
        }
    }

    /// Whether the arguments fit to what an extension is called on, where both are about the same
    /// type parameter. It can be about a type above both, so this is not needed for a call.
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
        // A type parameter in the type of the receiver is one of the code around the call. Only
        // the same type is certain to fit there.
        let mut loose = Bindings {
            found: Vec::with_capacity(bindings.found.len()),
            is_written: false,
            free: bindings.free.clone(),
        };
        for (own, bound) in bindings.free.iter().zip(&bindings.found) {
            loose.found.push(Some(match bound {
                Some(ty) => ty.replace(&|_| Some(Ty::Unknown)),
                None => self.free_bounds(found, &Ty::Parameter(*own)),
            }));
        }
        let mut passed = calling.passed.iter().zip(places);
        passed.all(|(argument, place)| {
            let wanted = self.wanted(found, place, !argument.is_spread);
            let is_same = match &argument.what {
                What::Value(value) => value.ty == bindings.put_into(&wanted),
                _ => false,
            };
            is_same || self.takes(&argument.what, &loose.put_into(&wanted), 1) == Likely::Yes
        })
    }

    /// Whether something that is not known to be a type of functions could be one.
    fn takes_function(&self, wanted: &Ty) -> Likely {
        match wanted {
            Ty::Class(class, _) => {
                let is_any = *class == self.view.known.object && self.view.is_kotlin();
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
                    return Likely::when(matches!(wanted, Byte | Short | Int | Long));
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

    /// Whether the class of a member is below that of another one.
    pub(super) fn is_below(&self, one: &Candidate<'p>, other: &Candidate<'p>) -> bool {
        let (Some(own), Some(theirs)) = (one.info.owner, other.info.owner) else {
            return false;
        };
        let above = self.view.above(own);
        let mut classes = above.classes.iter();
        !self.view.spend(above.classes.len()) || classes.any(|(class, _)| *class == theirs)
    }

    /// Whether the value of a member has a closer type than that of the same member of another
    /// class. Kotlin takes that one from an object of both, and otherwise the first. Nothing
    /// overrides a field of Java.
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
                // Its type would be there.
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
        // Java does not say whether its values can be `null`, and Kotlin takes one that does.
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

    /// Whether a method can be the one that another class above has already.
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
        // Something can have the types of two classes that do not know each other. Their methods
        // are the same only with exactly the same types.
        let types = |found: &Candidate<'p>| {
            let values = found.types.map_or(&[][..], |types| &types.values);
            let values = values.iter();
            let values = values.map(|ty| ty.with(found.parameters, &found.args));
            values.collect::<Vec<_>>()
        };
        types(one) == types(other)
            && (!self.view.is_kotlin() || self.gives_closer(other, one) == Likely::No)
    }

    /// Leaves out what a class overrides. Members come from the class itself upwards. When the
    /// steps end, nothing is certain any more.
    pub(super) fn without_overridden(&self, found: &[Candidate<'p>]) -> Vec<Candidate<'p>> {
        let mut kept = Vec::<Candidate<'p>>::new();
        for candidate in found {
            if !self.view.spend(kept.len() * 4 + 4) {
                break;
            }
            let is_member = candidate.info.owner.is_some() && !candidate.info.is_top;
            let mut others = kept.iter();
            if !is_member || !others.any(|other| self.hides(other, candidate)) {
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
        if !self.view.spend(kept.len() * (calling.passed.len() + 1) * 4) {
            return Choice::Open(kept);
        }
        let mut fits = Vec::with_capacity(kept.len());
        kept.retain(|found| match self.fit(found, calling) {
            Some(mut fit) => {
                // Of several extensions, one fits only as surely as it is for this receiver.
                let extends = found.types.is_some_and(|types| types.receiver.is_some());
                if let (Some(receiver), true, true) = (receiver, extends, self.view.is_kotlin()) {
                    let accepts = self.accepts(found, receiver);
                    fit.phases = fit.phases.map(|likely| likely.and(accepts));
                }
                fits.push(fit);
                true
            }
            None => false,
        });
        if let ([only], false) = (&*kept, self.view.is_kotlin()) {
            // The code is right, so it fits even if a type here says otherwise.
            return Choice::One(only.clone());
        }
        let mut fitting = kept.into_iter().zip(fits);
        let fitting = fitting
            .by_ref()
            .filter(|(_, fit)| fit.first(Likely::Maybe).is_some());
        let fitting = fitting.collect::<Vec<_>>();
        if let [(only, _)] = &*fitting {
            return Choice::One(only.clone());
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
        let rivals = rivals.collect::<Vec<_>>();
        if !self.view.spend(rivals.len() * rivals.len()) {
            return Choice::Open(Vec::new());
        }
        let best = rivals.iter().enumerate().find(|(index, one)| {
            one.1.phases[phase] == Likely::Yes
                && rivals.iter().enumerate().all(|(at, other)| {
                    at == *index || self.is_better(one, other, receiver, calling, *index < at)
                })
        });
        // `List<T>` and `List<T?>` are different for the compiler, and it depends on that.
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
        // A class further down could override it with parameters whose types are not known.
        let is_overridden = |best: &Candidate<'p>, before: &[&(Candidate<'p>, Fit)]| {
            let is_member = best.info.owner.is_some() && !best.info.is_top;
            let mut before = before.iter().filter(|_| is_member);
            before.any(|(other, _)| self.view.is_same_method(other, best) == Likely::Maybe)
        };
        match best {
            Some((index, (best, _))) if !is_unclear && !is_overridden(best, &rivals[..index]) => {
                Choice::One(best.clone())
            }
            _ => Choice::Open(rivals.iter().map(|(found, _)| found.clone()).collect()),
        }
    }

    /// Whether a function is certainly preferred to another one that fits too.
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
        let mut is_within = true;
        let mut is_other_within = true;
        for (index, argument) in calling.passed.iter().enumerate() {
            let (own, others) = (written(one, index), written(other, index));
            // One that takes less is closer.
            is_within &= self.is_within(&other_limits, &others, &own) != Likely::No;
            is_other_within &= self.is_within(&limits, &own, &others) != Likely::No;
            // A function that calls itself can be inside of its own type parameters.
            let is_free = is_own(&one.0, &own) || is_own(&other.0, &others);
            let own = self.free_bounds(&one.0, &own);
            let others = self.free_bounds(&other.0, &others);
            compare(&own, &others, (!is_free).then_some(&argument.what));
            let null = |found: &(Candidate<'p>, Fit)| {
                let types = found.0.types?;
                types.values_null.get(found.1.places[index]?).copied()
            };
            if self.view.is_kotlin() && own == others {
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
                let receiver = found.types?.receiver.as_deref()?;
                match found.info.flags.has(Flags::FOR_NULL) {
                    true => Some(Null::Can),
                    false => (!matches!(receiver, Ty::Parameter(_))).then_some(Null::Never),
                }
            };
            if self.view.is_kotlin() && own == others {
                nulls.push((null(&one.0), null(&other.0)));
            }
        }
        // Of two equal types, the one that takes no `null` is closer.
        for pair in nulls {
            is_closer &= pair != (Some(Null::Can), Some(Null::Never));
            is_other_closer &= pair != (Some(Null::Never), Some(Null::Can));
        }
        match (is_closer && is_within, is_other_closer && is_other_within) {
            (true, false) => true,
            (false, _) => false,
            (true, true) => {
                // The same types. Kotlin prefers functions that need less.
                let needs = |found: &(Candidate<'p>, Fit)| {
                    let has_vararg = found.0.info.values.iter().any(|value| value.is_vararg);
                    let is_generic = !found.0.info.parameters.is_empty();
                    (has_vararg, found.1.missing, is_generic)
                };
                // Whether `T` takes `null` is only known if it is all of a type.
                let is_vague = |found: &(Candidate<'p>, Fit)| {
                    let types = found.0.types.into_iter();
                    let mut types = types.flat_map(|types| {
                        let is_part = |ty: &&Ty| !matches!(ty, Ty::Parameter(_));
                        let receiver = types.receiver.as_deref().into_iter();
                        receiver.chain(types.values.iter().filter(is_part))
                    });
                    types.any(|ty| is_own(&found.0, ty))
                };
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

    /// Whether a parameter of one type is a better one for an argument than another type.
    fn is_closer(&self, one: &Ty, other: &Ty, argument: Option<&What>) -> bool {
        if one == other {
            return !one.is_unknown();
        }
        // What has exactly the type of the argument is as close as can be.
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

    /// Follows what is passed to a function that is known, and returns the type of the result.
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
        let (places, _) = places.unwrap_or_else(|| (vec![None; calling.passed.len()], 0));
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
        let wanted = wanted.collect::<Vec<_>>();
        for (argument, wanted) in calling.passed.iter().zip(&wanted) {
            match &argument.what {
                What::Value(value) => self.bind(wanted, &value.ty, &mut bindings),
                What::Lambda { written, .. } => {
                    let written = written.iter().cloned().collect::<Option<Vec<_>>>();
                    if let Some(written) = written.filter(|written| !written.is_empty()) {
                        let written = written.into_iter().chain([Ty::Nothing]);
                        self.bind(wanted, &Ty::function(false, written), &mut bindings);
                    }
                }
                What::Reference(_) => {}
            }
        }
        // `S` of `<S, T : S>` is at least what `T` is.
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
        for ((argument, wanted), place) in calling.passed.iter().zip(&wanted).zip(&places) {
            if let Some(name) = argument.name {
                self.say_value(name, found, *place);
            }
            let mut shape = match &argument.what {
                What::Value(_) => continue,
                _ => self.shape_of(&bindings.put_into(wanted)),
            };
            if let (true, Some(own)) = (shape.has_receiver, shape.values.first()) {
                // The object that `run` and `with` hand on.
                let passed = calling
                    .passed
                    .iter()
                    .filter_map(|passed| match &passed.what {
                        What::Value(value) => Some((value.null, &value.ty)),
                        _ => None,
                    });
                let on = receiver.map(|receiver| (calling.on, receiver));
                let same = passed.chain(on).filter(|(_, ty)| *ty == own);
                shape.null = same.map(|(null, _)| null).max().unwrap_or_default();
            }
            let ty = match argument.what {
                What::Lambda { id, .. } => self.lambda(id, &shape, Some(calling.name.name)),
                What::Reference(id) => match self.expr_reference(id, &shape) {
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
        bindings.put_into(&known(self.type_of(found.key)))
    }

    /// The name of a parameter in front of an argument.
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

    /// Finds out what type parameters stand for, from what is passed.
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
            // With something unknown, it stands for something unknown.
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
                    if index == values.len() || !passed.is_unknown() {
                        self.bind(wanted, passed, bindings);
                    }
                }
            }
            (Ty::Class(class, args), passed) => {
                if let Some(found) = self.view.as_class(passed, *class) {
                    let is_unclear = found.as_slice().iter().any(Ty::is_unknown);
                    // `compareBy { .. }` compares whatever the call around it wants.
                    if !is_unclear || self.view.function_type(wanted).is_none() {
                        pairs(args, &found, bindings);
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
                        if index + 1 == one.len() || !passed.is_unknown() {
                            self.bind(wanted, passed, bindings);
                        }
                    }
                } else if let (Some(wanted), Some(passed)) = (one.last(), other.last()) {
                    self.bind(wanted, passed, bindings);
                }
            }
            _ => {}
        }
    }

    /// Follows what is passed to one of several functions. The result is known if all agree.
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
        let is_same = results.all(|other| other == first);
        self.loose_like(calling, &Self::shape_among(among, calling));
        if is_same { first } else { Ty::Unknown }
    }

    /// What several functions say in the same way about the only lambda that is passed to them.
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

    /// Follows what is passed to something that is not known.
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

    /// What there is to know about a lambda for a function from a library, if that cannot have to
    /// do with a type of the project. Otherwise it can be `mock<A> { .. }`, where the lambda has
    /// an `A` as its receiver.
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
            What::Reference(_) => true,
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

    /// The same with what there is to know about lambdas.
    pub(super) fn loose_like(&mut self, calling: &Calling, shape: &Shape) {
        let is_outside = self.last == Link::Outside;
        for argument in &calling.passed {
            if let Some(name) = argument.name {
                self.not_found(name, !is_outside);
            }
            match argument.what {
                What::Value(_) => {}
                What::Lambda { id, .. } => {
                    self.lambda(id, shape, Some(calling.name.name));
                }
                What::Reference(id) => {
                    self.expr_reference(id, &Shape::default());
                }
            }
        }
        self.null = Null::Unknown;
    }

    /// Calls a value.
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
                        What::Reference(id) => {
                            self.expr_reference(id, &shape);
                        }
                    }
                }
                self.null = Null::Unknown;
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
                    span: Span::NONE,
                };
                let found = self.view.members(value, name.name).found;
                match self.choose(&found, Some(value), calling) {
                    Choice::One(found) => self.apply(&found, Some(value), calling),
                    Choice::Open(among) => self.apply_any(&among, calling),
                    Choice::None => {
                        let tiers = self.tiers(name.name);
                        let extensions = tiers.iter().flat_map(|tier| &tier.found);
                        let extensions = extensions
                            .filter(|found| self.accepts(found, value) == Likely::Yes)
                            .cloned()
                            .collect::<Vec<_>>();
                        match self.choose(&extensions, Some(value), calling) {
                            Choice::One(found) => self.apply(&found, Some(value), calling),
                            _ => {
                                self.loose(calling);
                                Ty::Unknown
                            }
                        }
                    }
                }
            }
        }
    }

    // Operators.

    /// Calls the function behind an operator, and returns its result.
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
        if !self.view.is_kotlin() || matches!(on, Ty::Unknown | Ty::Primitive(_) | Ty::Nothing) {
            self.last = Link::Outside;
            self.loose(&calling);
            return Ty::Unknown;
        }
        let before = std::mem::replace(&mut self.is_operator, true);
        // What is passed was followed already, except for functions.
        let ty = self.call_method(on, &calling);
        self.is_operator = before;
        ty
    }

    /// Calls an operator if there is one with this name.
    pub(super) fn has_operator(&mut self, name: &str, at: Span, on: &Ty, values: &[Value]) -> bool {
        if matches!(on, Ty::Unknown) {
            return false;
        }
        let own = Name::of(name);
        let has_member = !self.view.members(on, own).found.is_empty();
        let has_extension = || {
            let tiers = self.tiers(own);
            let mut all = tiers.iter().flat_map(|tier| &tier.found);
            all.any(|found| self.accepts(found, on) == Likely::Yes)
        };
        if !has_member && !has_extension() {
            return false;
        }
        self.operator(name, at, on, &[], values);
        true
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
        let ty = self.call_method(&left.ty, &calling);
        match (&left.ty, ty) {
            // `and`, `shl` and others.
            (Ty::Primitive(_), Ty::Unknown) => left.ty.clone(),
            (_, ty) => ty,
        }
    }

    // Constructors.

    /// `copy` of a data class takes what the primary constructor does. Nothing declares it.
    pub(super) fn copy(&mut self, of: &Ty, calling: &Calling) -> Option<Ty> {
        let Ty::Class(class, args) = of else {
            return None;
        };
        let name = Name::of(COPY);
        if calling.name.name != name || !self.view.info(*class)?.flags.has(Flags::DATA) {
            return None;
        }
        let found = self.view.own_members(*class, args, Name::of(CONSTRUCTOR));
        let mut found = found.found.into_iter();
        let found = found.find(|found| found.info.flags.has(Flags::PRIMARY))?;
        self.say(calling.name.span, Link::Outside);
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

    /// Makes an object of a class whose name was said already.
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

    /// Follows the arguments of an annotation. In Java their names are those of methods.
    pub(super) fn annotate(&mut self, ty: &Ty, calling: &Calling) {
        let Ty::Class(class, _) = ty else {
            self.last = match ty.is_unknown() {
                true => Link::Open,
                false => Link::Outside,
            };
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
            self.last = Link::Outside;
            self.loose(&calling);
            return ty;
        };
        let found = match new.class {
            // That is a constructor for the class behind it.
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
        let class = match construct.what {
            Constructed::This => own.map(|own| (own, self.view.own_args(own))),
            Constructed::Super => {
                let types = own.and_then(|own| self.view.header(own)?.1);
                let first = types.and_then(|types| types.supers.first());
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
        match self.choose_constructor(&found, &calling) {
            Choice::One(found) => {
                self.say_constructor(name.span, &found);
                self.apply(&found, None, &calling);
            }
            Choice::Open(among) => {
                if let Some((class, _)) = &class {
                    self.say_open_constructor(name.span, *class);
                }
                self.apply_any(&among, &calling);
            }
            Choice::None => {
                self.last = match class {
                    Some((class, _)) if !self.view.is_std(class) => Link::Open,
                    _ => Link::Outside,
                };
                self.loose(&calling);
            }
        }
    }
}
