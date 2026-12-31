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
    /// Built-in fallback when no project overload matches.
    BuiltIn,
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

/// Assumes a valid call: the sole remaining candidate wins even with incomplete types.
/// Otherwise its worst possible rank must beat every rival's best rank.
pub fn choose(call: &Call, all: &[&Signature], rival: Rival) -> Choice {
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
        return if fits.is_empty() && rival != Rival::Unknown {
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
        Rival::BuiltIn => worst.is_some_and(|worst| worst < TO_FLOAT && is_best(worst)),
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

/// Instantiates the argument types passed to a trailing block.
pub fn passed(signature: &Signature, types: &[Type]) -> Option<Vec<Type>> {
    // The last unbound non-integer type parameter represents the block.
    let mut parameters = signature.type_parameters.iter().zip(types).rev();
    let block = parameters.find(|(parameter, ty)| !parameter.is_integer && **ty == Type::Unknown);
    let receives = block?.0.receives.as_ref()?;
    Some(receives.iter().map(|ty| ty.with(types)).collect())
}

/// Returns the possible match ranks and inferred type arguments, or `None` for a mismatch.
fn fit(signature: &Signature, call: &Call) -> Option<(Fit, Vec<Type>)> {
    let parameters = &signature.parameters;
    let arguments = &call.arguments;
    let required = parameters
        .iter()
        .take_while(|parameter| !parameter.has_default)
        .count();
    // Functions come after all other arguments.
    let mut given = arguments.len().min(parameters.len());
    while given > required && arguments[given - 1] == Type::Function {
        given -= 1;
    }
    if given < required || call.types.len() > signature.type_parameters.len() {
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
