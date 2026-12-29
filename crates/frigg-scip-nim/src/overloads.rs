//! Chooses between routines with the same name, as the part "Overload resolution" of the manual
//! describes it.
//!
//! Types are often not known here. So there are three answers to whether something fits, and a
//! routine is chosen only if nothing that is unknown could make another one better.

use std::cmp::Ordering;

use frigg_scip::{Key, Name};
use rustc_hash::FxHashSet;

use crate::engine::{Again, Candidates, DeclRef, Engine};
use crate::expressions::numbers;
use crate::facts::{Pointer, RoutineKind};
use crate::project::{Answer, Question};
use crate::types::{Basic, Decl, Id, Meaning, Nominal, RoutineDecl, Ty};

/// How well an argument fits a parameter. Later ones are better, except for the first two. The
/// manual has fewer levels than the compiler, whose order this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Fit {
    No,
    Unknown,
    /// A pointer for `pointer`, or a value of a range for a type that the range is not made of.
    Far,
    /// A converter of the project makes it fit.
    Converted,
    /// To another size, from a number to `float`, or from `string` to `cstring`.
    Conversion,
    /// A `seq` or an `array` for `openArray`.
    List,
    /// A `string` for `openArray[char]`, or something for `varargs` that is converted by it.
    Loose,
    /// One of several arguments for `varargs`.
    Element,
    /// `int64` for `int`
    Narrow,
    /// `int8` for `range[0..5]`
    SmallToRange,
    /// `int8` for `int`
    ToInt,
    /// `int` for `range[0..5]`
    ToRange,
    /// `int` for `int64`
    Widened,
    /// `1` for `int8`
    Literal,
    Subtype,
    /// A value of a range for the type that the range is made of, or `nil`.
    Within,
    Generic,
    Exact,
}

impl Fit {
    /// Counts for the choice between routines. The compiler does not tell some of them apart, and
    /// even fewer for templates and macros.
    fn level(self, is_meta: bool) -> usize {
        match self {
            Self::Converted | Self::List => Self::Conversion as usize,
            Self::Narrow | Self::ToInt | Self::Widened if is_meta => Self::Conversion as usize,
            Self::SmallToRange | Self::ToRange if is_meta => Self::Element as usize,
            Self::Loose => Self::Element as usize,
            fit => fit as usize,
        }
    }

    /// Whether the value stays what it is.
    fn is_direct(self) -> bool {
        self > Self::Conversion && self != Self::Loose
    }
}

/// An argument of a call.
#[derive(Debug, Clone)]
pub(crate) struct Argument {
    /// `name = value`
    pub name: Option<Name>,
    pub ty: Ty,
    /// A block of code after the call.
    pub is_block: bool,
    /// A literal that follows the name without parentheses.
    pub is_bare_literal: bool,
}

/// A routine that a call can mean.
#[derive(Debug, Clone)]
pub(crate) struct Chosen<'p> {
    pub decl: DeclRef<'p>,
    /// The parameter of each argument.
    pub places: Vec<usize>,
    pub fits: Vec<Fit>,
    /// What the type parameters stand for.
    pub bound: Vec<Ty>,
}

#[derive(Debug)]
pub(crate) enum Selection<'p> {
    /// The routine, and whether nothing else can be meant.
    One(Chosen<'p>, bool),
    /// One of these.
    Several(Vec<Chosen<'p>>),
    None,
}

/// What the type parameters of a routine stand for while its arguments are compared.
struct Call<'c> {
    constraints: &'c [Ty],
    bound: Vec<Ty>,
}

impl Call<'_> {
    /// For types without parameters.
    fn none() -> Self {
        Self {
            constraints: &[],
            bound: Vec::new(),
        }
    }
}

/// About how many steps it takes to compare a call with a routine.
pub(crate) fn cost(routine: &RoutineDecl, arguments: &[Argument]) -> usize {
    let (parameters, generics) = (routine.parameters.len(), routine.constraints.len());
    let named = arguments
        .iter()
        .filter(|argument| argument.name.is_some())
        .count();
    1 + arguments.len() + 2 * (parameters + generics) + named * parameters / 4
}

/// Which parameter each argument is for, or `None` if the numbers do not fit.
pub(crate) fn places(routine: &RoutineDecl, arguments: &[Argument]) -> Option<Vec<usize>> {
    let parameters = &routine.parameters;
    let is_list = |ty: &Ty| {
        matches!(
            ty,
            Ty::Basic {
                kind: Basic::Varargs,
                ..
            }
        )
    };
    let blocks = arguments
        .iter()
        .filter(|argument| argument.is_block)
        .count();
    let first_block = parameters.len().checked_sub(blocks)?;
    let mut places = Vec::with_capacity(arguments.len());
    let mut is_given = vec![false; parameters.len()];
    let (mut next, mut block) = (0, first_block);
    for (number, argument) in arguments.iter().enumerate() {
        let place = if let Some(name) = argument.name {
            parameters
                .iter()
                .position(|parameter| parameter.name == name)?
        } else if argument.is_block {
            block += 1;
            block - 1
        } else {
            let place = next;
            let parameter = parameters.get(place);
            if parameter.is_some_and(|parameter| is_list(&parameter.ty)) {
                // The arguments behind it are for the last parameters. In `f(a, b, c)` with
                // `x: varargs[int], y: int`, `c` is for `y`. In `f(a, b)` with `y = 1, z = 1`, `b` is
                // for `z`.
                let end = parameters.len() + number + 1;
                next = next.max(end.saturating_sub(arguments.len()));
            } else {
                next += 1;
            }
            place
        };
        let is_repeated = std::mem::replace(is_given.get_mut(place)?, true);
        if is_repeated && !is_list(&parameters[place].ty) {
            return None;
        }
        places.push(place);
    }
    let mut rest = parameters.iter().zip(&is_given);
    let is_complete = rest
        .all(|(parameter, is_given)| *is_given || parameter.has_default || is_list(&parameter.ty));
    is_complete.then_some(places)
}

/// The type that an argument has to fit: of `varargs`, only one part.
pub(crate) fn wanted(ty: &Ty) -> &Ty {
    match ty {
        Ty::Basic {
            kind: Basic::Varargs,
            arguments,
        } => arguments.first().unwrap_or(ty),
        ty => ty,
    }
}

pub(crate) fn has_parameter(ty: &Ty) -> bool {
    match ty {
        Ty::Param(_) => true,
        Ty::Ref(ty)
        | Ty::Ptr(ty)
        | Ty::Var(ty)
        | Ty::Typedesc(ty)
        | Ty::Below(ty)
        | Ty::Not(ty) => has_parameter(ty),
        Ty::Basic { arguments, .. } | Ty::Named { arguments, .. } | Ty::Or(arguments) => {
            arguments.iter().any(has_parameter)
        }
        Ty::Tuple(parts) => parts.iter().any(|part| has_parameter(&part.ty)),
        Ty::Routine(signature) => {
            has_parameter(&signature.result) || signature.parameters.iter().any(has_parameter)
        }
        _ => false,
    }
}

fn is_auto(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Basic {
            kind: Basic::Auto,
            ..
        }
    )
}

/// Whether a type says nothing about what fits it.
fn is_any(ty: &Ty) -> bool {
    let is_untyped = matches!(
        ty,
        Ty::Unknown
            | Ty::Basic {
                kind: Basic::Untyped | Basic::Typed,
                ..
            }
    );
    is_untyped || is_auto(ty)
}

impl<'p> Engine<'_, 'p> {
    /// Whether a type is, or contains, one that the project declares. A type parameter is one if
    /// it stands only for such types.
    fn is_own(&self, ty: &Ty, constraints: &[Ty]) -> bool {
        let any = |types: &[Ty]| types.iter().any(|ty| self.is_own(ty, constraints));
        let is_own = self.budget().deeper(|| match &self.expanded(ty) {
            Ty::Param(number) => {
                let constraint = constraints.get(*number as usize);
                constraint.is_some_and(|constraint| self.is_own(constraint, &[]))
            }
            Ty::Ref(ty) | Ty::Ptr(ty) | Ty::Var(ty) | Ty::Typedesc(ty) | Ty::Below(ty) => {
                self.is_own(ty, constraints)
            }
            Ty::Named { id, arguments } => {
                self.type_decl(*id).is_some_and(|decl| !decl.is_library) || any(arguments)
            }
            Ty::Basic { arguments, .. } => any(arguments),
            _ => false,
        });
        is_own.unwrap_or(false)
    }

    /// Whether a type is, or contains, one that only the project can have values of.
    fn is_ours(&self, ty: &Ty) -> bool {
        let is_ours = self.budget().deeper(|| match self.expanded(ty) {
            ty @ Ty::Named { .. } if self.is_nominal(&ty) => self.is_own(&ty, &[]),
            Ty::Named { arguments, .. } | Ty::Basic { arguments, .. } => {
                arguments.iter().any(|ty| self.is_ours(ty))
            }
            Ty::Ref(ty) | Ty::Ptr(ty) | Ty::Var(ty) | Ty::Below(ty) => self.is_ours(&ty),
            Ty::Tuple(parts) => parts.iter().any(|part| self.is_ours(&part.ty)),
            _ => false,
        });
        is_ours.unwrap_or(false)
    }

    /// How much a type says about what fits it.
    fn complexity(&self, ty: &Ty, constraints: &[Ty]) -> u32 {
        const NAME: u32 = 12;
        let all = |types: &mut dyn Iterator<Item = &Ty>| {
            types.fold(NAME, |sum, ty| {
                sum.saturating_add(self.complexity(ty, constraints))
            })
        };
        let complexity = self.budget().deeper(|| match &self.expanded(ty) {
            Ty::Unknown | Ty::Outside => 0,
            Ty::Param(number) => match constraints.get(*number as usize) {
                None
                | Some(
                    Ty::Basic {
                        kind: Basic::Auto, ..
                    }
                    | Ty::Not(_),
                ) => 2,
                // It says as much as a parameter of the same type without a name for it.
                Some(ty) => match self.expanded(ty) {
                    Ty::Or(_) => 5,
                    ty => self.complexity(&ty, &[]),
                },
            },
            Ty::Basic { kind, arguments } => match kind {
                Basic::Untyped | Basic::Typed => 0,
                Basic::Ordinal => 1,
                Basic::Auto => 2,
                Basic::Object
                | Basic::Enum
                | Basic::Tuple
                | Basic::Proc
                | Basic::Ref
                | Basic::Ptr
                | Basic::Distinct
                | Basic::Iterator => 5,
                _ => all(&mut arguments.iter()),
            },
            Ty::Named { arguments, .. } => all(&mut arguments.iter()),
            Ty::Ref(ty) | Ty::Ptr(ty) => self.complexity(ty, constraints).saturating_add(4),
            Ty::Var(ty) | Ty::Typedesc(ty) => self.complexity(ty, constraints).saturating_add(1),
            // As much as the one of them that says most.
            Ty::Or(types) => {
                let types = types.iter().map(|ty| self.complexity(ty, constraints));
                types.max().unwrap_or(0)
            }
            Ty::Not(_) => 1,
            Ty::Tuple(parts) => all(&mut parts.iter().map(|part| &part.ty)),
            _ => NAME,
        });
        complexity.unwrap_or(0)
    }

    /// Which of two parameters says more about an argument that fits both equally well.
    /// `None` if that is not known.
    fn compare_types(&self, one: (&Ty, &[Ty]), other: (&Ty, &[Ty])) -> Option<Ordering> {
        let fits =
            |wanted: &Ty, given: &Ty| self.fit(wanted.plain(), given.plain(), &mut Call::none());
        let (to, from) = (fits(one.0, other.0), fits(other.0, one.0));
        if from == Fit::Subtype {
            return Some(Ordering::Greater);
        }
        if to == Fit::Subtype {
            return Some(Ordering::Less);
        }
        // The type that something has to have, and whether it stands behind a `T`.
        let taken = |(ty, constraints): (&Ty, &[Ty])| match self.expanded(ty.plain()) {
            Ty::Param(number) => {
                let constraint = constraints.get(number as usize);
                (constraint.map_or(Ty::Unknown, |ty| self.expanded(ty)), true)
            }
            ty => (ty, false),
        };
        let is_choice = |ty: &Ty| matches!(ty, Ty::Or(_) | Ty::Not(_));
        let accepts = |wide: &Ty, (ty, is_parameter): &(Ty, bool)| {
            is_choice(wide)
                && !is_parameter
                && !is_any(ty)
                && matches!(
                    self.fit(wide, ty, &mut Call::none()),
                    Fit::Exact | Fit::Generic
                )
        };
        let (first, second) = (taken(one), taken(other));
        let is_vague = |ty: &Ty| is_any(ty) || matches!(ty, Ty::Not(_));
        let said = |(ty, constraints): (&Ty, &[Ty]), (taken, is_parameter): &(Ty, bool)| {
            // `T: int` says as much as `int`, but only where it is not a part of another type.
            match *is_parameter && !is_vague(taken) {
                true => self.complexity(taken, &[]),
                false => self.complexity(ty.plain(), constraints),
            }
        };
        let (says, says_other) = (said(one, &first), said(other, &second));
        let [is_var, is_other_var] = [one.0, other.0].map(|ty| matches!(ty, Ty::Var(_)));
        let is_same = first.0 == second.0 && (!has_parameter(&first.0) || one.1 == other.1);
        // A `var` says only a little more, and with another type behind it that can go both ways.
        let has_type = !is_vague(&first.0) || !is_vague(&second.0);
        if is_var != is_other_var && says == says_other && !is_same && has_type {
            return None;
        }
        // One of the types of the other one says more than all of them, but not behind a `T`.
        let (is_wide, is_narrow) = (accepts(&first.0, &second), accepts(&second.0, &first));
        if is_wide != is_narrow {
            return Some(is_narrow.cmp(&is_wide));
        }
        if matches!(
            (&first, &second),
            ((Ty::Not(_), _), (Ty::Or(_), false)) | ((Ty::Or(_), false), (Ty::Not(_), _))
        ) {
            return Some(is_var.cmp(&is_other_var));
        }
        let [says, says_other] = [(says, is_var), (says_other, is_other_var)]
            .map(|(says, is_var)| says.saturating_add(is_var.into()));
        Some(says.cmp(&says_other))
    }

    fn fit(&self, wanted: &Ty, given: &Ty, call: &mut Call<'_>) -> Fit {
        // It takes as long as several other steps.
        let budget = self.budget();
        let fit = budget
            .spend(3)
            .then(|| budget.deeper(|| self.compare(wanted, given, call)));
        fit.flatten().unwrap_or(Fit::Unknown)
    }

    fn compare(&self, wanted: &Ty, given: &Ty, call: &mut Call<'_>) -> Fit {
        if let Ty::Var(wanted) = wanted {
            return match given {
                Ty::Var(given) => match self.fit(wanted, given, call) {
                    // Someone could put a reference to another type there.
                    Fit::Subtype if self.object(wanted).1 => Fit::No,
                    fit @ (Fit::List | Fit::Loose) => fit,
                    fit @ (Fit::Unknown
                    | Fit::Literal
                    | Fit::Subtype
                    | Fit::Within
                    | Fit::Generic
                    | Fit::Exact) => fit,
                    // The value would be another one.
                    _ => Fit::No,
                },
                Ty::Unknown | Ty::Outside => self.fit(wanted, given, call).min(Fit::Unknown),
                _ => Fit::No,
            };
        }
        let value = match given {
            Ty::Var(value) => value,
            given => given,
        };
        if let Ty::Below(given) = value {
            // The wanted type can be the one that it is.
            let fit = match self.fit(wanted, given, call) {
                Fit::No => return self.fit_child(wanted, given, call),
                fit => fit,
            };
            return fit.min(Fit::Subtype);
        }
        let given = given.plain();
        match (wanted, given) {
            (Ty::Unknown, _) => return Fit::Unknown,
            (
                Ty::Basic {
                    kind: Basic::Untyped | Basic::Typed,
                    ..
                },
                _,
            ) => return Fit::Generic,
            (
                Ty::Basic {
                    kind: Basic::Auto, ..
                }
                | Ty::Param(_),
                Ty::Typedesc(_),
            ) => return Fit::No,
            (
                Ty::Basic {
                    kind: Basic::Auto, ..
                },
                _,
            ) => return Fit::Generic,
            (_, Ty::Unknown) => return Fit::Unknown,
            (_, Ty::Choice(types)) => {
                let mut best = Fit::No;
                for ty in types.iter() {
                    best = best.max(self.fit(wanted, ty, call));
                }
                return best;
            }
            (Ty::Param(number), _) => return self.fit_parameter(*number as usize, given, call),
            // Which type it stands for is known only where the routine around it is called.
            (_, Ty::Param(_)) => return Fit::Unknown,
            (Ty::Typedesc(wanted), Ty::Typedesc(given)) => {
                return match **wanted {
                    Ty::Unknown => Fit::Generic,
                    // What is wanted of the type says more than that it can be any.
                    Ty::Param(number) => {
                        let fit = self.fit_parameter(number as usize, given, call);
                        match call.constraints.get(number as usize) {
                            Some(constraint) if fit == Fit::Generic && !is_auto(constraint) => {
                                self.fit(constraint, given, call)
                            }
                            _ => fit,
                        }
                    }
                    _ => self.fit(wanted, given, call),
                };
            }
            (Ty::Typedesc(_), Ty::Outside) => return Fit::Unknown,
            (Ty::Typedesc(_), _) | (_, Ty::Typedesc(_)) => return Fit::No,
            _ => {}
        }
        let is_same = match (wanted, given) {
            (Ty::Named { id, .. }, Ty::Named { id: other, .. }) => Some(id == other),
            _ => None,
        };
        let (wanted, given) = (self.expanded(wanted), self.expanded(given));
        if given == Ty::Outside && !matches!(wanted, Ty::Or(_)) {
            return match self.is_ours(&wanted) {
                true => Fit::No,
                false => Fit::Unknown,
            };
        }
        let is_generic = has_parameter(&wanted);
        let as_generic = |fit: Fit| match fit {
            Fit::Exact if is_generic => Fit::Generic,
            fit => fit,
        };
        match (&wanted, &given) {
            (Ty::Unknown | Ty::Outside | Ty::Value | Ty::Number(_), _)
            | (_, Ty::Unknown | Ty::Value) => Fit::Unknown,
            // Two ranges can have different ends.
            (
                Ty::Basic {
                    kind: Basic::Range, ..
                },
                Ty::Basic {
                    kind: Basic::Range, ..
                },
            ) => match is_same {
                Some(true) => Fit::Exact,
                Some(false) => self.fit_basic(Basic::Range, wanted.arguments(), &given, call),
                None => Fit::Unknown,
            },
            // One of these types, and only a call of the routine around it says which one.
            (_, Ty::Or(types)) => {
                let fit = |ty| self.fit(&wanted, ty, call).min(Fit::Generic);
                let mut fits = types.iter().map(fit);
                let first = fits.next().unwrap_or(Fit::Unknown);
                // Another routine can be better for some of them.
                match fits.all(|fit| fit == first) {
                    true => first,
                    false => Fit::Unknown,
                }
            }
            (Ty::Not(ty), _) => match self.fit(ty, &given, call) {
                Fit::No => Fit::Generic,
                Fit::Unknown => Fit::Unknown,
                _ => Fit::No,
            },
            (Ty::Or(types), _) => {
                let mut best = Fit::No;
                let mut is_known = true;
                for ty in types.iter() {
                    // `var int|string` asks for no variable, but `int8` is no `var int`.
                    let fit = match (ty, &given) {
                        (Ty::Var(_), Ty::Nil) => Fit::No,
                        (Ty::Var(_), _) => self.fit(ty, &Ty::Var(given.clone().into()), call),
                        _ => self.fit(ty, &given, call),
                    };
                    is_known &= fit != Fit::Unknown;
                    best = best.max(fit);
                }
                match best {
                    Fit::Exact | Fit::Generic => Fit::Generic,
                    _ if !is_known => Fit::Unknown,
                    Fit::Literal => Fit::Generic,
                    Fit::ToInt => Fit::Widened,
                    Fit::ToRange | Fit::Widened | Fit::Subtype | Fit::Within => best,
                    _ => Fit::No,
                }
            }
            (Ty::Basic { kind, arguments }, _) => self.fit_basic(*kind, arguments, &given, call),
            (Ty::Ref(one), Ty::Ref(other)) | (Ty::Ptr(one), Ty::Ptr(other)) => {
                match self.fit(one, other, call) {
                    fit @ (Fit::Unknown | Fit::Subtype | Fit::Generic | Fit::Exact) => fit,
                    _ => Fit::No,
                }
            }
            (Ty::Ref(one) | Ty::Ptr(one), Ty::Nil)
                if matches!(
                    **one,
                    Ty::Param(_)
                        | Ty::Basic {
                            kind: Basic::Object,
                            ..
                        }
                ) =>
            {
                Fit::No
            }
            (Ty::Ref(_) | Ty::Ptr(_) | Ty::Routine(_), Ty::Nil) => Fit::Within,
            (Ty::Ref(one), Ty::Named { .. }) => match self.pointer(&given) {
                Some(Pointer::Ref) => match **one {
                    // It stands for the object behind the reference, and that has no name.
                    Ty::Param(number) => match call.constraints.get(number as usize) {
                        Some(constraint) if !is_auto(constraint) => Fit::Unknown,
                        _ => self.fit_parameter(number as usize, &given, call),
                    },
                    Ty::Basic {
                        kind: Basic::Object,
                        ..
                    } => Fit::Generic,
                    _ => self.fit_parent(one, &given, call),
                },
                None if !self.is_nominal(&given) => Fit::Unknown,
                _ => Fit::No,
            },
            (
                Ty::Named { id, arguments },
                Ty::Named {
                    id: other,
                    arguments: own,
                },
            ) if id == other => as_generic(self.fit_all(arguments, own, call)),
            (Ty::Named { .. }, Ty::Named { .. }) => match self.pointer(&wanted) {
                pointer @ Some(_) if pointer == self.pointer(&given) => {
                    self.fit_parent(&wanted, &given, call)
                }
                Some(_) if self.is_nominal(&given) => Fit::No,
                Some(_) => Fit::Unknown,
                None => match self.is_nominal(&wanted) {
                    true => Fit::No,
                    false => Fit::Unknown,
                },
            },
            (Ty::Named { .. }, Ty::Nil) => match self.pointer(&wanted) {
                Some(Pointer::Ref | Pointer::Ptr) => Fit::Within,
                None if !self.is_nominal(&wanted) => Fit::Unknown,
                _ => Fit::No,
            },
            (Ty::Named { .. }, _) => match self.is_nominal(&wanted) {
                true => Fit::No,
                false => Fit::Unknown,
            },
            (Ty::Tuple(one), Ty::Tuple(other)) => {
                if one.len() != other.len() {
                    return Fit::No;
                }
                let mut worst = Fit::Exact;
                for (one, other) in one.iter().zip(other.iter()) {
                    worst = worst.min(match self.fit(&one.ty, &other.ty.of_variable(), call) {
                        fit @ (Fit::Unknown | Fit::Generic | Fit::Exact) => fit,
                        _ => Fit::No,
                    });
                }
                as_generic(worst)
            }
            (Ty::Routine(one), Ty::Routine(other)) => {
                if one.parameters.len() != other.parameters.len() {
                    return Fit::No;
                }
                let mut worst = Fit::Exact;
                for (one, other) in one.parameters.iter().zip(&other.parameters) {
                    worst = worst.min(self.fit(one.plain(), other, call));
                }
                worst = worst.min(self.fit(&one.result, &other.result, call));
                match worst {
                    Fit::Exact | Fit::Generic => as_generic(worst),
                    _ => Fit::Unknown,
                }
            }
            (Ty::Void, Ty::Void) => Fit::Exact,
            _ => Fit::No,
        }
    }

    fn fit_parameter(&self, number: usize, given: &Ty, call: &mut Call<'_>) -> Fit {
        let constraints = call.constraints;
        let Some(constraint) = constraints.get(number) else {
            return Fit::Unknown;
        };
        let mut fit = Fit::Generic;
        // The length of an array has no type that says something about it.
        if !is_auto(constraint) && !matches!(given, Ty::Value) {
            // A constraint can refer to the parameter itself.
            fit = match self.fit(constraint, given, call) {
                Fit::No => return Fit::No,
                Fit::Exact | Fit::Subtype => Fit::Generic,
                Fit::Within if *given == Ty::Nil => Fit::Generic,
                Fit::Literal => Fit::Generic,
                Fit::Narrow => Fit::Conversion,
                Fit::ToInt => Fit::Widened,
                fit => fit,
            };
        }
        let literal = given;
        let given = given.of_variable();
        match call.bound.get(number).cloned() {
            None | Some(Ty::Unknown) => {
                if let Some(bound) = call.bound.get_mut(number) {
                    *bound = given;
                }
                fit
            }
            // Two types from outside do not have to be the same.
            Some(Ty::Outside) if given == Ty::Outside => Fit::Unknown,
            Some(known) if known == given => fit,
            // What comes later can become what comes first.
            Some(known) => fit.min(self.fit(&known, literal, &mut Call::none())),
        }
    }

    /// Types between `[` and `]` have to be the same.
    fn fit_all(&self, wanted: &[Ty], given: &[Ty], call: &mut Call<'_>) -> Fit {
        if wanted.is_empty() || given.is_empty() {
            let is_any = |ty: &Ty| {
                matches!(ty, Ty::Param(number)
                if call.constraints.get(*number as usize).is_none_or(is_auto))
            };
            return match (wanted.len() == given.len(), wanted.iter().all(is_any)) {
                (true, _) => Fit::Exact,
                (false, true) => Fit::Generic,
                // Nobody knows whether the arguments are those that are wanted.
                (false, false) => Fit::Unknown,
            };
        }
        let mut worst = Fit::Exact;
        for (one, other) in wanted.iter().zip(given) {
            worst = worst.min(match (one, other) {
                (Ty::Number(one), Ty::Number(other)) if one == other => Fit::Exact,
                (Ty::Number(_), Ty::Number(_)) => Fit::No,
                (Ty::Param(number), Ty::Number(_)) => match call.bound.get_mut(*number as usize) {
                    Some(bound) if bound.is_unknown() || bound == other => {
                        *bound = other.clone();
                        Fit::Generic
                    }
                    Some(Ty::Number(_)) => Fit::No,
                    _ => Fit::Unknown,
                },
                (Ty::Param(_), Ty::Value) => Fit::Generic,
                _ => match self.fit(one, other, call) {
                    fit @ (Fit::Exact | Fit::Generic | Fit::Unknown) => fit,
                    _ => Fit::No,
                },
            });
        }
        worst
    }

    /// Whether the wanted type inherits from the one that is given. Then it can be what a macro
    /// makes of it, but does not have to.
    fn fit_child(&self, wanted: &Ty, given: &Ty, call: &mut Call<'_>) -> Fit {
        let (mut at, _) = self.object(wanted);
        for _ in 0..64 {
            let Some(parent) = self.parent(&at) else {
                break;
            };
            if matches!(
                self.fit(&parent, given, call),
                Fit::Unknown | Fit::Generic | Fit::Exact
            ) {
                return Fit::Unknown;
            }
            (at, _) = self.object(&parent);
        }
        self.after_parents(&at)
    }

    /// What is known when no parent up to this type fits. There can be more than were looked at.
    fn after_parents(&self, last: &Ty) -> Fit {
        match self.parent(last) {
            Some(_) => Fit::Unknown,
            None => Fit::No,
        }
    }

    /// Whether the object that `given` is, or refers to, inherits from the wanted one.
    fn fit_parent(&self, wanted: &Ty, given: &Ty, call: &mut Call<'_>) -> Fit {
        let (wanted, _) = self.object(wanted);
        let (mut at, _) = self.object(given);
        for _ in 0..64 {
            let Some(parent) = self.parent(&at) else {
                break;
            };
            let (parent, _) = self.object(&parent);
            if parent == Ty::Unknown {
                return Fit::Unknown;
            }
            if let (
                Ty::Named { id, arguments },
                Ty::Named {
                    id: other,
                    arguments: own,
                },
            ) = (&wanted, &parent)
                && id == other
            {
                return match arguments.is_empty() && !own.is_empty() {
                    // The compiler takes some of these.
                    true => Fit::Unknown,
                    false => self.fit_all(arguments, own, call).min(Fit::Subtype),
                };
            }
            at = parent;
        }
        self.after_parents(&at)
    }

    /// How an object type is declared, or `None` if it is something else.
    fn pointer(&self, ty: &Ty) -> Option<Pointer> {
        let Ty::Named { id, .. } = ty else {
            return None;
        };
        match self.type_decl(*id)?.meaning {
            Meaning::Type(Nominal::Object { pointer, .. }) => Some(pointer),
            _ => None,
        }
    }

    /// Whether only this type itself fits it.
    pub(crate) fn is_nominal(&self, ty: &Ty) -> bool {
        let Ty::Named { id, .. } = ty else {
            return false;
        };
        self.type_decl(*id).is_some_and(|decl| {
            matches!(
                decl.meaning,
                Meaning::Type(Nominal::Object { .. } | Nominal::Enum | Nominal::Distinct(_))
            )
        })
    }

    fn fit_basic(&self, kind: Basic, wanted: &[Ty], given: &Ty, call: &mut Call<'_>) -> Fit {
        let when = |is_true: bool, fit: Fit| if is_true { fit } else { Fit::No };
        let nominal = || {
            let Ty::Named { id, .. } = given else {
                return None;
            };
            match &self.type_decl(*id)?.meaning {
                Meaning::Type(nominal) => Some(nominal.clone()),
                _ => None,
            }
        };
        let is_unclear = || matches!(nominal(), Some(Nominal::Unknown | Nominal::Concept));
        // Kinds of types.
        match kind {
            Basic::Object | Basic::Ref | Basic::Ptr => {
                let pointer = match given {
                    Ty::Ref(_) => Some(Pointer::Ref),
                    Ty::Ptr(_) => Some(Pointer::Ptr),
                    _ => self.pointer(given),
                };
                let expected = match kind {
                    Basic::Object => Pointer::None,
                    Basic::Ref => Pointer::Ref,
                    _ => Pointer::Ptr,
                };
                return match pointer {
                    Some(pointer) => when(pointer == expected, Fit::Generic),
                    None => when(is_unclear(), Fit::Unknown),
                };
            }
            Basic::Enum => {
                return match nominal() {
                    Some(Nominal::Enum) => Fit::Generic,
                    Some(Nominal::Unknown | Nominal::Concept) => Fit::Unknown,
                    _ => Fit::No,
                };
            }
            Basic::Distinct => {
                return when(
                    matches!(nominal(), Some(Nominal::Distinct(_))),
                    Fit::Generic,
                );
            }
            Basic::Tuple => return when(matches!(given, Ty::Tuple(_)), Fit::Generic),
            Basic::Proc | Basic::Iterator => {
                let Ty::Routine(signature) = given else {
                    return Fit::No;
                };
                return when(
                    signature.is_iterator == (kind == Basic::Iterator),
                    Fit::Generic,
                );
            }
            Basic::Ordinal => {
                return match given {
                    Ty::Number(_) => Fit::Generic,
                    Ty::Basic { kind: other, .. } => {
                        let is_ordinal = other.integer().is_some()
                            || matches!(other, Basic::Bool | Basic::Char | Basic::Range);
                        when(is_ordinal, Fit::Generic)
                    }
                    _ => match nominal() {
                        Some(Nominal::Enum) => Fit::Generic,
                        Some(Nominal::Distinct(base)) => self.fit(&Ty::basic(kind), &base, call),
                        Some(Nominal::Unknown | Nominal::Concept) => Fit::Unknown,
                        _ => Fit::No,
                    },
                };
            }
            Basic::Range => return self.fit_range(wanted, given, call),
            Basic::Iterable => return Fit::Unknown,
            _ => {}
        }
        match given {
            Ty::Number(number) => match (kind, kind.integer()) {
                (Basic::Int, _) => Fit::Exact,
                (_, Some((size, is_signed))) => {
                    let size = u32::from(size) - u32::from(is_signed);
                    let is_negative = *number < 0 && !is_signed;
                    let bits = i64::BITS - (number ^ (number >> 63)).leading_zeros();
                    when(!is_negative && bits <= size, Fit::Literal)
                }
                _ => when(kind.is_float(), Fit::Conversion),
            },
            Ty::FloatLiteral => match kind {
                Basic::Float | Basic::Float64 => Fit::Exact,
                _ => when(kind == Basic::Float32, Fit::Conversion),
            },
            Ty::Nil => when(
                matches!(kind, Basic::Pointer | Basic::Cstring),
                Fit::Subtype,
            ),
            Ty::Ptr(_) => when(kind == Basic::Pointer, Fit::Far),
            Ty::Basic {
                kind: other,
                arguments: given,
            } => {
                if *other == Basic::Range {
                    let base = given.first().cloned().unwrap_or(Ty::Unknown);
                    return self.fit_basic_range(kind, &base);
                }
                self.fit_basics(kind, wanted, *other, given, call)
            }
            Ty::Named { .. } => when(is_unclear(), Fit::Unknown),
            _ => Fit::No,
        }
    }

    /// A value of a range fits the type that the range is made of.
    fn fit_basic_range(&self, wanted: Basic, base: &Ty) -> Fit {
        let is_number = |kind: Basic| kind.integer().is_some() || kind.is_float();
        match base {
            Ty::Basic { kind, .. } if *kind == wanted => Fit::Within,
            Ty::Basic {
                kind: Basic::Int, ..
            } if wanted.integer().is_some_and(|(_, is_signed)| is_signed) => Fit::Far,
            Ty::Basic { .. } => Fit::No,
            _ if is_number(wanted) || wanted == Basic::Char => Fit::Unknown,
            _ => Fit::No,
        }
    }

    /// Whether something fits a range of values.
    fn fit_range(&self, wanted: &[Ty], given: &Ty, call: &mut Call<'_>) -> Fit {
        let is_range = matches!(
            given,
            Ty::Basic {
                kind: Basic::Range,
                ..
            }
        );
        let Some(base) = wanted.first() else {
            return if is_range { Fit::Generic } else { Fit::No };
        };
        let base_kind = match base {
            Ty::Basic { kind, .. } => *kind,
            _ => return Fit::Unknown,
        };
        match given {
            Ty::Basic {
                kind: Basic::Range,
                arguments,
            } => match arguments.first() {
                Some(Ty::Basic { kind, .. }) if *kind == base_kind => Fit::Narrow,
                Some(Ty::Basic { .. }) => Fit::No,
                _ => Fit::Unknown,
            },
            Ty::Basic { kind, .. } if base_kind.integer().is_some() && kind.integer().is_some() => {
                match kind {
                    Basic::Int => Fit::ToRange,
                    _ => Fit::SmallToRange,
                }
            }
            _ => match self.fit(base, given, call) {
                fit @ (Fit::No | Fit::Unknown) => fit,
                _ => Fit::ToRange,
            },
        }
    }

    fn fit_basics(
        &self,
        kind: Basic,
        wanted: &[Ty],
        other: Basic,
        given: &[Ty],
        call: &mut Call<'_>,
    ) -> Fit {
        if kind == other {
            let fit = self.fit_all(wanted, given, call);
            return match wanted.iter().any(has_parameter) && fit == Fit::Exact {
                true => Fit::Generic,
                false => fit,
            };
        }
        if let (Some((to, to_signed)), Some((from, from_signed))) =
            (kind.integer(), other.integer())
        {
            return match (kind, other) {
                _ if to_signed != from_signed || to < from => Fit::No,
                (Basic::Int | Basic::Uint, _) if from == 64 => Fit::Narrow,
                (Basic::Int | Basic::Uint, _) => Fit::ToInt,
                (_, Basic::Int | Basic::Uint) => Fit::Widened,
                _ => Fit::Conversion,
            };
        }
        if kind.is_float() && other.is_float() {
            return match (kind, other) {
                (Basic::Float32, _) => Fit::Conversion,
                (_, Basic::Float32) => Fit::Widened,
                _ => Fit::Exact,
            };
        }
        let element = given.last();
        match (kind, other) {
            (
                Basic::OpenArray | Basic::Varargs,
                Basic::Seq | Basic::Array | Basic::OpenArray | Basic::Varargs,
            ) => {
                let (Some(wanted), Some(element)) = (wanted.first(), element) else {
                    return Fit::List;
                };
                match self.fit(wanted, element, call) {
                    Fit::Exact | Fit::Generic => Fit::List,
                    Fit::Unknown => Fit::Unknown,
                    _ => Fit::No,
                }
            }
            (Basic::OpenArray, Basic::String) => {
                let element = Ty::basic(Basic::Char);
                match wanted
                    .first()
                    .map(|wanted| self.fit(wanted, &element, call))
                {
                    Some(Fit::Exact | Fit::Generic) | None => Fit::Loose,
                    Some(_) => Fit::No,
                }
            }
            (Basic::Cstring, Basic::String) | (Basic::Pointer, Basic::Cstring) => Fit::Conversion,
            _ => Fit::No,
        }
    }

    /// The declared types that a value has: its own one and those that this inherits from. `None`
    /// if it can have others.
    fn declared_types(&self, ty: &Ty) -> Option<Vec<Id>> {
        if matches!(ty.of_variable(), Ty::Below(_)) {
            return None;
        }
        let (mut at, _) = self.object(ty);
        let mut found = Vec::new();
        loop {
            match at {
                Ty::Named { id, .. } if self.is_nominal(&at) && found.len() < 64 => found.push(id),
                Ty::Basic { .. }
                | Ty::Tuple(_)
                | Ty::Routine(_)
                | Ty::Number(_)
                | Ty::FloatLiteral => return Some(found),
                _ => return None,
            }
            let Some(parent) = self.parent(&at) else {
                return Some(found);
            };
            (at, _) = self.object(&parent);
        }
    }

    /// Whether a converter makes an argument fit.
    fn convert(&self, wanted: &Ty, given: &Ty) -> Fit {
        let mut best = Fit::No;
        let converters = self.converters();
        if converters.is_empty() {
            return best;
        }
        // Whatever takes only another declared type does not take this one.
        let found = match self.declared_types(given) {
            Some(types) => {
                let types = types.into_iter().map(Some).chain([None]);
                types.filter_map(|id| converters.get(&id)).collect()
            }
            None => converters.values().collect::<Vec<_>>(),
        };
        let count = found.iter().map(|some| some.len()).sum::<usize>();
        if !self.budget().spend(16 * count) {
            return Fit::Unknown;
        }
        for routine in found
            .into_iter()
            .flatten()
            .filter_map(|decl| decl.routine())
        {
            let Some(parameter) = routine.parameters.first() else {
                continue;
            };
            let mut call = Call {
                constraints: &routine.constraints,
                bound: vec![Ty::Unknown; routine.constraints.len()],
            };
            let first = self.fit(&parameter.ty, given, &mut call);
            if first == Fit::No {
                continue;
            }
            let result = routine.result.with(&call.bound, self.budget());
            best = best.max(match self.fit(wanted, &result, &mut Call::none()) {
                Fit::No => continue,
                Fit::Unknown => Fit::Unknown,
                _ if first == Fit::Unknown => Fit::Unknown,
                _ => Fit::Converted,
            });
        }
        best
    }

    /// Compares the arguments of a call with a routine.
    fn try_routine(
        &self,
        decl: &DeclRef<'p>,
        arguments: &[Argument],
        explicit: &[Ty],
    ) -> Option<Chosen<'p>> {
        let routine = decl.routine()?;
        if !self.budget().spend(cost(routine, arguments)) {
            return None;
        }
        let places = places(routine, arguments)?;
        let mut call = Call {
            constraints: &routine.constraints,
            bound: vec![Ty::Unknown; routine.constraints.len()],
        };
        for (bound, ty) in call.bound.iter_mut().zip(explicit) {
            *bound = ty.clone();
        }
        let budget = self.budget();
        // Arguments for the same parameter follow each other.
        let is_alone = |number: usize| {
            let before = number.checked_sub(1).map(|before| places[before]);
            before != Some(places[number]) && places.get(number + 1) != Some(&places[number])
        };
        let fits = places.iter().zip(arguments).enumerate().map(|(number, (place, argument))| {
            let parameter = &routine.parameters[*place].ty;
            let one = wanted(parameter);
            if argument.is_block && argument.ty == Ty::Unknown {
                return match parameter {
                    Ty::Basic { kind: Basic::Untyped | Basic::Typed, .. } => Fit::Generic,
                    _ => Fit::Unknown,
                };
            }
            if std::ptr::eq(one, parameter) {
                return match self.fit(one, &argument.ty, &mut call) {
                    Fit::No => self.convert(one, &argument.ty),
                    fit => fit,
                };
            }
            if matches!(one, Ty::Basic { kind: Basic::Untyped | Basic::Typed, .. }) {
                return Fit::Element;
            }
            // One list can stand for all arguments.
            if is_alone(number) && budget.spend(call.bound.len()) {
                let bound = call.bound.clone();
                match self.fit(parameter, &argument.ty, &mut call) {
                    fit @ (Fit::Unknown | Fit::Exact | Fit::Generic | Fit::List) => return fit,
                    _ => call.bound = bound,
                }
            }
            match self.fit(one, &argument.ty, &mut call) {
                Fit::Exact | Fit::Generic | Fit::Literal => Fit::Element,
                fit @ (Fit::Unknown | Fit::Subtype) => fit,
                fit @ Fit::Within if argument.ty == Ty::Nil => fit,
                // A conversion can be written next to the type: `varargs[string, `$`]`.
                _ if matches!(parameter, Ty::Basic { arguments, .. } if arguments.len() > 1) => Fit::Loose,
                _ => self.convert(one, &argument.ty),
            }
        });
        let fits = fits.collect();
        Some(Chosen {
            decl: decl.clone(),
            places,
            fits,
            bound: call.bound,
        })
    }

    /// Whether one routine is better than another one for the same arguments. `None` if this
    /// depends on something that is not known. The other one also wins if it fits as well and
    /// `is_outer` says that this one is further outside.
    fn better(&self, one: &Chosen<'p>, other: &Chosen<'p>, is_outer: bool) -> Option<Ordering> {
        let (first, second) = (one.decl.routine()?, other.decl.routine()?);
        let parameter = |routine: &RoutineDecl, chosen: &Chosen<'p>, number: usize| {
            let ty = &routine.parameters[chosen.places[number]].ty;
            match chosen.fits[number] {
                Fit::List | Fit::Generic | Fit::Exact => ty.clone(),
                // `varargs[string, `$`]` takes more than a `string`.
                Fit::Unknown if ty.arguments().len() > 1 => ty.clone(),
                _ => wanted(ty).clone(),
            }
        };
        let mut counts = [0i32; Fit::Exact as usize + 1];
        let mut pairs = Vec::new();
        let (mut is_guess, mut is_other_guess) = (false, false);
        for number in 0..one.places.len() {
            let types = (
                parameter(first, one, number),
                parameter(second, other, number),
            );
            let (fit, against) = (one.fits[number], other.fits[number]);
            if !self.budget().spend(4 * types.0.size()) {
                return None;
            }
            if types.0 == types.1 && fit == against && !has_parameter(&types.0) {
                continue;
            }
            // It fits exactly at best. Then the other one has to be better or the code would not
            // compile.
            is_guess |= fit == Fit::Unknown;
            is_other_guess |= against == Fit::Unknown;
            let best = |fit| if fit == Fit::Unknown { Fit::Exact } else { fit };
            counts[best(fit).level(first.is_meta())] += 1;
            counts[best(against).level(second.is_meta())] -= 1;
            if fit == Fit::Unknown || against == Fit::Unknown {
                continue;
            }
            // How far a parent is away counts, but only one of the types has it.
            let is_or = |ty: &Ty| matches!(ty, Ty::Or(_));
            if (fit, against) == (Fit::Subtype, Fit::Subtype) && is_or(&types.0) != is_or(&types.1)
            {
                return None;
            }
            pairs.push(types);
        }
        let count = counts.iter().rev().find(|count| **count != 0);
        let mut order = count.map_or(Ordering::Equal, |count| count.cmp(&0));
        if order != Ordering::Equal {
            pairs.clear();
        }
        for (ty, against) in pairs {
            let this =
                self.compare_types((&ty, &first.constraints), (&against, &second.constraints))?;
            match (order, this) {
                (Ordering::Equal, _) => order = this,
                (_, Ordering::Equal) => {}
                // Each is better for another argument.
                _ if order != this => return None,
                _ => {}
            }
        }
        match (order, is_guess, is_other_guess) {
            // The inner scope counts more if they are equal, which only the caller knows.
            (order, false, false) => Some(order),
            (Ordering::Equal, false, true) if is_outer => None,
            (Ordering::Equal | Ordering::Greater, false, true) => Some(Ordering::Greater),
            (Ordering::Equal | Ordering::Less, true, false) => Some(Ordering::Less),
            _ => None,
        }
    }

    /// Finds the routine that a call means.
    pub(crate) fn select(
        &self,
        candidates: &Candidates<'p>,
        arguments: &[Argument],
        explicit: &[Ty],
        is_loop: bool,
    ) -> Selection<'p> {
        let routines = candidates
            .all
            .iter()
            .filter(|(_, decl)| decl.routine().is_some());
        let is_iterator = |decl: &DeclRef<'p>| {
            decl.routine()
                .is_some_and(|routine| routine.kind == RoutineKind::Iterator)
        };
        let mut fitting = Vec::new();
        let mut count = 0;
        let mut only = None;
        for (depth, decl) in routines {
            count += 1;
            if let Some(chosen) = self.try_routine(decl, arguments, explicit) {
                only = Some(chosen.clone());
                if !chosen.fits.contains(&Fit::No) {
                    fitting.push((*depth, chosen));
                }
            }
        }
        // Only a loop can use an iterator, and it prefers one.
        let has_iterator = fitting.iter().any(|(_, chosen)| is_iterator(&chosen.decl));
        let has_other = fitting.iter().any(|(_, chosen)| !is_iterator(&chosen.decl));
        if has_iterator && has_other {
            fitting.retain(|(_, chosen)| is_iterator(&chosen.decl) == is_loop);
        }
        if fitting.is_empty() {
            // The code compiles, so if there is only one it is meant although a type looks wrong.
            // A template can also mean something that is declared where it is called.
            return match only {
                Some(chosen)
                    if count == 1
                        && !candidates.is_open
                        && !candidates.is_behind
                        && self.again != Again::Dotted =>
                {
                    Selection::One(chosen, true)
                }
                _ => Selection::None,
            };
        }
        let best = (0..fitting.len()).find(|number| {
            let (depth, chosen) = &fitting[*number];
            let mut others = fitting
                .iter()
                .enumerate()
                .filter(|(other, _)| other != number);
            others.all(|(_, (other_depth, other))| {
                let is_counted = self.budget().spend(1 + chosen.places.len());
                let better = || self.better(chosen, other, depth < other_depth);
                match is_counted.then(better).flatten() {
                    Some(Ordering::Greater) => true,
                    Some(Ordering::Equal) => depth > other_depth,
                    _ => false,
                }
            })
        });
        let Some(best) = best else {
            let chosen = fitting.into_iter().map(|(_, chosen)| chosen);
            return Selection::Several(chosen.collect());
        };
        let is_only = fitting.len() == 1;
        let (_, chosen) = fitting.swap_remove(best);
        if (!is_only || candidates.is_behind) && candidates.is_maybe(&chosen.decl) {
            return Selection::One(chosen, false);
        }
        let is_open = candidates.is_open || candidates.is_behind || self.is_dirty;
        let is_certain = !is_open || self.is_certain(&chosen, candidates, arguments, count);
        Selection::One(chosen, is_certain)
    }

    /// Whether a template looks a name up again where it is used, in any case.
    fn is_late(&self, candidates: &Candidates<'p>) -> bool {
        self.again == Again::Dotted && (self.is_dirty || candidates.is_late)
    }

    /// Whether a name in a template can mean something that only the code around the call has.
    pub(crate) fn can_be_replaced(&self, decl: &Decl, candidates: &Candidates<'p>) -> bool {
        self.is_late(candidates) && self.has_other(decl, false)
    }

    /// Whether some code that uses the current template could have something else with the name of
    /// what a module declares. Who sees whom does not matter, because templates can use others.
    fn has_other(&self, decl: &Decl, is_routine: bool) -> bool {
        let Id::Key(of) = decl.id else {
            return false;
        };
        let question = Question::HasOther {
            of,
            name: decl.name,
            is_routine,
        };
        self.ask(question).is_some()
    }

    /// Whether a routine that is not seen here can fit better where the code around the call is
    /// used. Templates and generic routines look some names up again there.
    pub(crate) fn has_rival(
        &self,
        chosen: &Chosen<'p>,
        candidates: &Candidates<'p>,
        arguments: &[Argument],
        explicit: &[Ty],
        has_receiver: bool,
    ) -> bool {
        let is_shared = || candidates.all.len() > 1;
        if match self.again {
            Again::Never => true,
            Again::Shared => !is_shared(),
            Again::Dotted => !has_receiver && !self.is_late(candidates) && !is_shared(),
        } {
            return false;
        }
        // Templates also see the routines that only the code around the call has.
        if self.again == Again::Dotted && self.has_other(&chosen.decl, true) {
            return true;
        }
        let is_iterator = |decl: &Decl| {
            let routine = decl.routine();
            routine.is_some_and(|routine| routine.kind == RoutineKind::Iterator)
        };
        let is_rival = |decl: &Decl| {
            decl.id != chosen.decl.id && is_iterator(decl) == is_iterator(&chosen.decl)
        };
        let is_better = |decl: &DeclRef<'p>, arguments: &[Argument]| {
            let other = self.try_routine(decl, arguments, explicit);
            other.is_some_and(|other| {
                // If both are equal then the one is taken that is there where the code is used.
                !other.fits.contains(&Fit::No)
                    && self.better(chosen, &other, false) != Some(Ordering::Greater)
            })
        };
        // What a template gets can be a variable, and then `x: var T` fits better.
        if self.again == Again::Dotted {
            let variables = arguments.iter().map(|argument| Argument {
                ty: match argument.ty {
                    Ty::Number(_) | Ty::FloatLiteral | Ty::Nil => argument.ty.clone(),
                    _ => argument.ty.clone().var(),
                },
                ..*argument
            });
            let variables = variables.collect::<Vec<_>>();
            let takes_variable = |decl: &DeclRef<'p>| {
                let parameters = decl.routine().map(|routine| routine.parameters.iter());
                let mut types = parameters.into_iter().flatten().map(|one| &one.ty);
                types.any(|ty| matches!(ty, Ty::Var(_)))
            };
            let others = candidates.all.iter().map(|(_, decl)| decl);
            let mut others = others.filter(|decl| is_rival(decl) && takes_variable(decl));
            if others.any(|decl| is_better(decl, &variables)) {
                return true;
            }
        }
        let Some(Answer::Names(names)) = self.ask(Question::Routines(chosen.decl.name)) else {
            return false;
        };
        if names.is_open || !self.budget().spend(names.decls.len()) {
            return true;
        }
        let known = candidates.all.iter().map(|(_, decl)| decl.id);
        let known = known.collect::<FxHashSet<_>>();
        let others = names.decls.iter();
        let mut others = others.filter(|decl| is_rival(decl) && !known.contains(&decl.id));
        others.any(|decl| is_better(&DeclRef::Project(decl), arguments))
    }

    /// Whether a routine that nobody knows about could not fit better. It does not know the types
    /// of the project, and if it fits as well as this one then the code does not compile.
    ///
    /// Names that the standard library does not have are in several packages only by accident.
    /// But in the code for a macro, such a name can be a word that only the macro knows. Those are
    /// written as in `get "/": code`, without parentheses.
    fn is_certain(
        &self,
        chosen: &Chosen<'p>,
        candidates: &Candidates<'p>,
        arguments: &[Argument],
        count: usize,
    ) -> bool {
        if self.is_dirty && chosen.fits.contains(&Fit::Unknown) {
            return false;
        }
        let Some(routine) = chosen.decl.routine() else {
            return false;
        };
        let is_exact = chosen.fits.iter().all(|fit| *fit == Fit::Exact);
        // What a template declares around its call can be a routine for types of the project.
        let is_generic = self.again_in(routine) == Again::Shared;
        if candidates.is_behind && (!is_exact || is_generic) {
            return false;
        }
        // Other packages do not change what the standard library does with its own types.
        if chosen.decl.is_library && chosen.fits.iter().all(|fit| fit.is_direct()) {
            return true;
        }
        let mut fits = chosen.places.iter().zip(&chosen.fits);
        let is_own = fits.any(|(place, fit)| {
            (*fit >= Fit::Subtype || *fit == Fit::List)
                && self.is_own(&routine.parameters[*place].ty, &routine.constraints)
        });
        let mut shown = arguments
            .iter()
            .filter(|argument| !argument.is_bare_literal && !argument.is_block);
        // A template that wants code is no such word.
        let is_word = self.macros > 0
            && !arguments.is_empty()
            && shown.next().is_none()
            && !(routine.is_meta() && arguments.iter().any(|argument| argument.is_block));
        let fits = match candidates.is_common {
            true => is_exact,
            false => !chosen.fits.contains(&Fit::Converted),
        };
        // One of several routines can be left only because nobody understood its parameter.
        let is_left = count > 1
            && (0..arguments.len()).any(|number| {
                let is_unclear = |ty: &Ty| matches!(ty, Ty::Unknown | Ty::Outside);
                let parameter = wanted(&routine.parameters[chosen.places[number]].ty);
                *parameter == Ty::Unknown && !is_unclear(&arguments[number].ty)
            });
        is_own || (fits && !is_word && !is_left)
    }

    /// The type of what a call returns.
    pub(crate) fn result(&self, chosen: &Chosen<'p>) -> Ty {
        let Some(routine) = chosen.decl.routine() else {
            return Ty::Unknown;
        };
        let result = match &routine.result {
            Ty::Basic {
                kind: Basic::Untyped | Basic::Typed | Basic::Auto,
                ..
            } => self.found_type(chosen.decl.id),
            Ty::Unknown => self.found_type(chosen.decl.id),
            result => result,
        };
        match result.with(&chosen.bound, self.budget()) {
            // `high(array)` is one of the numbers up to the length that the array has.
            Ty::Number(_) => numbers(),
            result => result,
        }
    }

    /// Finds out more about the type parameters, now that the type of an argument is known.
    pub(crate) fn learn(&self, chosen: &mut Chosen<'p>, argument: usize, given: &Ty) {
        if let (Some(routine), Some(place)) = (chosen.decl.routine(), chosen.places.get(argument)) {
            let mut call = Call {
                constraints: &routine.constraints,
                bound: std::mem::take(&mut chosen.bound),
            };
            self.fit(wanted(&routine.parameters[*place].ty), given, &mut call);
            chosen.bound = call.bound;
        }
    }

    /// The methods that a method takes the place of for a type further down.
    pub(crate) fn overridden(&mut self, decl: &Decl, routine: &RoutineDecl) -> Vec<Key> {
        let Some(first) = routine.parameters.first() else {
            return Vec::new();
        };
        let candidates = self.candidates(decl.name, true);
        let methods = candidates
            .all
            .iter()
            .filter(|(_, other)| other.id != decl.id);
        let mut found = Vec::new();
        for (_, other) in methods {
            let Some(base) = other
                .routine()
                .filter(|base| base.kind == RoutineKind::Method)
            else {
                continue;
            };
            let mut none = Call::none();
            if let Some(parameter) = base.parameters.first()
                && base.parameters.len() == routine.parameters.len()
                && self.fit(parameter.ty.plain(), first.ty.plain(), &mut none) == Fit::Subtype
                && let Id::Key(key) = other.id
                && !other.is_library
            {
                found.push(key);
            }
        }
        found
    }

    /// Whether a value of this type fits, for one of several enumerations.
    pub(crate) fn is_type(&self, wanted: &Ty, given: &Ty) -> bool {
        let mut none = Call::none();
        self.fit(wanted, given, &mut none) >= Fit::Subtype
    }
}
