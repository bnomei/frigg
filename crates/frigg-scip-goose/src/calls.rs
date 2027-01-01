//! Goose overload ranking, generic argument inference and enum dispatch.

use frigg_scip::Key;

use crate::builtins;
use crate::project::Signature;
use crate::types::{CONVERTED, EXACT, Fit, GENERIC, ListKind, TO_FLOAT, Type};

pub struct Call {
    /// `f<i64>(…)`
    pub types: Vec<Type>,
    pub arguments: Vec<Type>,
    /// `f(…) { … }`
    pub has_block: bool,
    /// `x.f(…)`, where `x` is the first argument.
    pub has_receiver: bool,
}

impl Call {
    /// Array built-ins take precedence only with receiver syntax.
    pub fn is_of_array(&self, name: &str) -> bool {
        let is_array = self.arguments.first().is_some_and(Type::is_array);
        self.has_receiver && is_array && builtins::is_of_arrays(name)
    }

    /// Budget charge per signature and argument comparison.
    pub fn steps(&self, all: &[&Signature]) -> usize {
        all.len().saturating_mul(self.arguments.len() + 1)
    }
}

/// Candidates not represented by a known signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rival {
    Nothing,
    /// Without a visible overload in every program the built-in may win in some.
    BuiltIn {
        covers_all: bool,
    },
    /// Unavailable sources may contribute overloads.
    Unknown,
}

#[derive(Debug, PartialEq)]
pub enum Choice {
    /// Signature index and inferred type arguments.
    One(usize, Vec<Type>),
    /// Dispatch argument and the signature index for each possible tag.
    Cases(usize, Vec<(Key, usize)>),
    /// A closed set of tied possible matches, not necessarily valid dispatch.
    Alternatives(Vec<usize>),
    Nothing,
    Unclear,
}

/// Ranks visible signatures assuming a valid call. With no built-in or unknown
/// rival, a sole match wins even with incomplete types. Among several matches,
/// the winner's worst rank must beat every other candidate's best rank.
/// The caller still checks the winner's visibility across programs.
pub fn choose(
    call: &Call,
    all: &[&Signature],
    rival: Rival,
    is_forwarded_reference: impl FnOnce(usize) -> bool,
) -> Choice {
    let fits = all.iter().enumerate();
    let mut fits = fits
        .filter_map(|(position, signature)| {
            let (fit, types) = fit(signature, call)?;
            Some((position, fit, types))
        })
        .collect::<Vec<_>>();
    // Enum dispatch precedes integer-to-float conversion.
    if fits.iter().all(|(_, fit, _)| fit.best == TO_FLOAT)
        && let Some(cases) = cases(call, all)
    {
        // An unknown overload could handle another variant.
        return if fits.is_empty()
            && matches!(rival, Rival::Nothing | Rival::BuiltIn { covers_all: true })
        {
            cases
        } else {
            Choice::Unclear
        };
    }
    if fits.is_empty() {
        return Choice::Nothing;
    }
    let best = (0..fits.len()).min_by_key(|position| fits[*position].1.worst.unwrap_or(u8::MAX));
    let best = best.unwrap_or(0);
    let worst = fits[best].1.worst;
    let is_alone = fits.len() == 1;
    let is_best = |worst: u8| {
        let others = fits
            .iter()
            .enumerate()
            .filter(|(position, _)| *position != best);
        others.into_iter().all(|(_, (_, fit, _))| fit.best > worst)
    };
    let is_certain = match rival {
        Rival::Nothing => is_alone || worst.is_some_and(is_best),
        Rival::BuiltIn { covers_all: false } => false,
        Rival::BuiltIn { covers_all: true } => {
            worst.is_some_and(|worst| worst < TO_FLOAT && is_best(worst))
                || is_alone
                    && worst.is_none()
                    && forwarded_slot(call, all[fits[0].0]).is_some_and(is_forwarded_reference)
        }
        // Valid signatures cannot duplicate an exact match. External code can accept
        // project types only through generic parameters.
        Rival::Unknown => worst.is_some_and(|worst| {
            let has_own = || call.arguments.iter().any(Type::is_of_project);
            (worst == EXACT || worst == GENERIC && has_own()) && is_best(worst)
        }),
    };
    if !is_certain {
        // A common array-to-slice conversion can raise every candidate's rank.
        // Generic dispatch checks the individual arguments before linking.
        let rank = fits[0].1;
        if rival == Rival::Nothing
            && !call.has_receiver
            && !call.has_block
            && call.types.is_empty()
            && rank.worst.is_none()
            && (rank.best == EXACT
                || rank.best == CONVERTED && call.arguments.iter().any(Type::is_array))
            && fits.iter().all(|(index, fit, _)| {
                *fit == rank && all[*index].parameters.len() == call.arguments.len()
            })
        {
            return Choice::Alternatives(fits.into_iter().map(|(index, ..)| index).collect());
        }
        return Choice::Unclear;
    }
    let (position, _, types) = fits.swap_remove(best);
    Choice::One(position, types)
}

/// In `f<T>(x: T&, ticket: Ticket)`, a forwarded `S&` binds the fresh `T`
/// regardless of its owner. Require an exact project argument and no other
/// uncertainty before ruling out the built-in fallback (§7.1).
fn forwarded_slot(call: &Call, signature: &Signature) -> Option<usize> {
    if call.has_receiver
        || call.has_block
        || !call.types.is_empty()
        || signature.parameters.len() != call.arguments.len()
        || signature.type_parameters.len() != 1
        || signature.type_parameters[0].is_integer
    {
        return None;
    }
    let mut slot = None;
    let mut has_project = false;
    let pairs = signature.parameters.iter().zip(&call.arguments);
    for (i, (parameter, argument)) in pairs.enumerate() {
        let ty = parameter.ty.as_ref()?;
        if ty.mentions(0) {
            if slot.is_some() || !matches!(ty, Type::Reference(of) if **of == Type::Parameter(0)) {
                return None;
            }
            slot = Some(i);
        } else {
            if ty.fits(argument)? != Fit::EXACT {
                return None;
            }
            has_project |= ty.declared().is_some();
        }
    }
    slot.filter(|_| has_project)
}

/// Instantiates the argument types passed to a trailing block.
pub fn passed(signature: &Signature, types: &[Type]) -> Option<Vec<Type>> {
    // The last unbound non-integer type parameter represents the block.
    let mut parameters = signature.type_parameters.iter().zip(types).rev();
    let block = parameters.find(|(parameter, ty)| !parameter.is_integer && **ty == Type::Unknown);
    let receives = block?.0.receives.as_ref()?;
    Some(receives.iter().map(|ty| ty.with(types)).collect())
}

/// Functions follow the positional arguments, even when defaults were omitted.
fn value_count(signature: &Signature, arguments: &[Type]) -> Option<usize> {
    let parameters = &signature.parameters;
    let required = parameters
        .iter()
        .take_while(|parameter| !parameter.has_default)
        .count();
    let mut given = arguments.len().min(parameters.len());
    while given > required && arguments[given - 1] == Type::Function {
        given -= 1;
    }
    (given >= required).then_some(given)
}

/// Map trailing function arguments to type slots of an already selected overload.
/// An unknown inferred type can still be mentioned by a value parameter.
pub fn callbacks<'a>(
    signature: &'a Signature,
    explicit: usize,
    arguments: &'a [Type],
) -> impl Iterator<Item = (usize, u32)> + 'a {
    let given = value_count(signature, arguments).unwrap_or(arguments.len());
    let slots = (explicit..signature.type_parameters.len()).filter(move |&slot| {
        !signature.parameters[..given]
            .iter()
            .any(|p| p.ty.as_ref().is_some_and(|ty| ty.mentions(slot as u32)))
    });
    (given..arguments.len()).zip(slots.map(|slot| slot as u32))
}

/// Returns the possible match ranks and inferred type arguments, or `None` for a mismatch.
fn fit(signature: &Signature, call: &Call) -> Option<(Fit, Vec<Type>)> {
    let parameters = &signature.parameters;
    let arguments = &call.arguments;
    let given = value_count(signature, arguments)?;
    if call.types.len() > signature.type_parameters.len() {
        return None;
    }
    let mut fit = Fit::EXACT;
    for argument in &arguments[given..] {
        match argument {
            Type::Function => {}
            Type::Unknown => fit = fit.unsure(),
            _ => return None,
        }
    }
    let mut types = call.types.clone();
    types.resize(signature.type_parameters.len(), Type::Unknown);
    // Bind typed arguments before literals, which adapt to an existing binding.
    let is_later = |argument: &Type| match argument {
        Type::Float => 1,
        Type::Integer => 2,
        _ => 0,
    };
    let mut order = (0..given).collect::<Vec<_>>();
    order.sort_by_key(|position| is_later(&arguments[*position]));
    for position in order {
        let argument = &arguments[position];
        fit = fit.and(match &parameters[position].ty {
            Some(ty) => {
                if !ty.bind(argument, &mut types) {
                    return None;
                }
                ty.fits(argument)?
            }
            None if *argument == Type::Function => return None,
            None => Type::Parameter(u32::MAX).fits(argument)?,
        });
    }
    // Type parameters absent from the arguments correspond to trailing functions.
    let mut left = 0;
    for number in call.types.len()..signature.type_parameters.len() {
        let mut mentions = parameters[..given]
            .iter()
            .zip(arguments)
            .filter(|(parameter, _)| {
                let ty = parameter.ty.as_ref();
                ty.is_some_and(|ty| ty.mentions(number as u32))
            });
        let mut is_mentioned = false;
        let is_known = mentions.any(|(_, argument)| {
            is_mentioned = true;
            // Neither `[]` nor `null` constrains a type parameter.
            let is_empty = matches!(argument, Type::List(list) if *list.element == Type::Unknown && list.kind == ListKind::Fixed);
            !is_empty && *argument != Type::Null
        });
        if is_mentioned && !is_known {
            fit = fit.unsure();
        }
        left += usize::from(!is_mentioned);
    }
    let functions = arguments.len() - given + usize::from(call.has_block);
    (left == functions).then_some((fit, types))
}

/// Rejects duplicate matches for a variant or dispatch on more than one argument.
fn cases(call: &Call, all: &[&Signature]) -> Option<Choice> {
    let mut found = None;
    for (number, argument) in call.arguments.iter().enumerate() {
        let Type::Named(of) = argument.target() else {
            continue;
        };
        if !of.is_enum {
            continue;
        }
        let mut cases = Vec::new();
        for (position, signature) in all.iter().enumerate() {
            let parameter = signature.parameters.get(number);
            let ty = parameter.and_then(|parameter| parameter.ty.as_ref());
            let Some(Type::Variant(variant)) = ty.map(Type::target) else {
                continue;
            };
            let mut arguments = call.arguments.clone();
            // The tag comes from the case; the type arguments come from the caller.
            arguments[number] = Type::variant(of.clone(), variant.key);
            let call = Call {
                types: call.types.clone(),
                arguments,
                has_block: call.has_block,
                has_receiver: call.has_receiver,
            };
            let is_whole = signature.parameters.len() == call.arguments.len();
            if variant.of.key == of.key && is_whole && fit(signature, &call).is_some() {
                cases.push((variant.key, position));
            }
        }
        if cases.is_empty() {
            continue;
        }
        cases.sort_unstable();
        let is_clear = cases.windows(2).all(|pair| pair[0].0 != pair[1].0) && found.is_none();
        found = Some(if is_clear {
            Choice::Cases(number, cases)
        } else {
            Choice::Unclear
        });
    }
    found
}
