//! Which function a call means.

use crate::builtins;
use crate::project::Signature;
use crate::types::{EXACT, Fit, GENERIC, ListKind, TO_FLOAT, Type};

/// What a call writes.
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
    /// Whether this is something like `list.push(1)`, for which the project cannot declare anything.
    pub fn is_of_array(&self, name: &str) -> bool {
        let is_array = self.arguments.first().is_some_and(Type::is_array);
        self.has_receiver && is_array && builtins::is_of_arrays(name)
    }

    /// What [`choose`] costs.
    pub fn steps(&self, all: &[&Signature]) -> usize {
        all.len().saturating_mul(self.arguments.len() + 1)
    }
}

/// What else the call could mean besides the functions that are known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rival {
    Nothing,
    /// What the language has itself. It is used if no function fits.
    BuiltIn,
    /// Functions from code that nobody knows.
    Unknown,
}

#[derive(Debug, PartialEq)]
pub enum Choice {
    /// The position of the function, and what its type parameters stand for.
    One(usize, Vec<Type>),
    /// One function for every variant of an enum, of which the value selects one.
    Cases(Vec<usize>),
    /// No function fits.
    Nothing,
    Unclear,
}

/// Selects one of several functions with the same name, as the compiler does.
///
/// The code is expected to be correct, so what remains when all others are ruled out is the right
/// one, even if not everything is known about it.
pub fn choose(call: &Call, all: &[&Signature], rival: Rival) -> Choice {
    let fits = all.iter().enumerate();
    let mut fits = fits
        .filter_map(|(position, signature)| {
            let (fit, types) = fit(signature, call)?;
            Some((position, fit, types))
        })
        .collect::<Vec<_>>();
    // An integer becomes a floating-point number only if there is no other way.
    if fits.iter().all(|(_, fit, _)| fit.best == TO_FLOAT)
        && let Some(cases) = cases(call, all)
    {
        // Code that nobody knows could have the function for another variant.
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
        // Another function that fits exactly would be the same one. Code from outside does not
        // know the types of the project, so it can only be generic for them.
        Rival::Unknown => worst.is_some_and(|worst| {
            let has_own = || call.arguments.iter().any(Type::is_of_project);
            (worst == EXACT || worst == GENERIC && has_own()) && is_best(worst)
        }),
    };
    if !is_certain {
        return Choice::Unclear;
    }
    let (position, _, types) = fits.swap_remove(best);
    Choice::One(position, types)
}

/// What a function passes to the block of a call, if that is known. `types` is what its type
/// parameters stand for.
pub fn passed(signature: &Signature, types: &[Type]) -> Option<Vec<Type>> {
    // The last type parameter that is left stands for the block.
    let mut parameters = signature.type_parameters.iter().zip(types).rev();
    let block = parameters.find(|(parameter, ty)| !parameter.is_integer && **ty == Type::Unknown);
    let receives = block?.0.receives.as_ref()?;
    Some(receives.iter().map(|ty| ty.with(types)).collect())
}

/// Whether a call can mean a function, and what its type parameters stand for then.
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
    // Constants take the type that the other arguments give to a type parameter.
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
    // Whatever type parameters are left stand for the functions.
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
            // `[]` and `null` tell no type.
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

/// Finds the functions for the variants of an enum that is an argument.
fn cases(call: &Call, all: &[&Signature]) -> Option<Choice> {
    let mut found = None;
    for (number, argument) in call.arguments.iter().enumerate() {
        let Type::Named(of) = argument.target() else {
            continue;
        };
        if !of.is_enum {
            continue;
        }
        let mut variants = Vec::new();
        let mut cases = Vec::new();
        for (position, signature) in all.iter().enumerate() {
            let parameter = signature.parameters.get(number);
            let ty = parameter.and_then(|parameter| parameter.ty.as_ref());
            let Some(Type::Variant(variant)) = ty.map(Type::target) else {
                continue;
            };
            let mut arguments = call.arguments.clone();
            arguments[number] = Type::Variant(variant.clone());
            let call = Call {
                types: call.types.clone(),
                arguments,
                has_block: call.has_block,
                has_receiver: call.has_receiver,
            };
            let is_whole = signature.parameters.len() == call.arguments.len();
            if variant.of.key == of.key && is_whole && fit(signature, &call).is_some() {
                variants.push(variant.key);
                cases.push(position);
            }
        }
        if cases.is_empty() {
            continue;
        }
        variants.sort_unstable();
        let is_clear = variants.windows(2).all(|pair| pair[0] != pair[1]) && found.is_none();
        found = Some(if is_clear {
            Choice::Cases(cases)
        } else {
            Choice::Unclear
        });
    }
    found
}
