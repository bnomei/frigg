//! PHP argument binding and call-site inference for generic and conditional returns.

use frigg_scip::{Budget, Key, Name};

use crate::facts::{Parameter, Space};
use crate::infer::{Bounds, Infer, Passed, Solution, Wanted};
use crate::inherit::{Found, Way};
use crate::project::Origin;
use crate::types::{Scope, Ty};

/// Signature specialized for the receiver, before call-site generic substitution.
pub(crate) struct Callee<'v> {
    pub parameters: &'v [Parameter],
    /// Declaring class of a uniquely resolved constructor called by `new`.
    pub constructor: Option<Key>,
    pub types: Vec<Ty>,
    pub result: Ty,
    /// Late-bound receiver for `static` in the result type.
    pub receiver: Ty,
    pub bounds: Bounds,
    pub origin: Origin,
    /// No possible override can return normally.
    pub is_never: bool,
    /// A by-reference array argument gains no unmodeled element types.
    pub keeps_elements: bool,
}

pub(crate) struct Argument {
    pub name: Option<Name>,
    pub ty: Ty,
    /// `...$values` supplies an unknown number of arguments.
    pub is_unpacked: bool,
}

impl<'v> Callee<'v> {
    /// Named arguments bypass position. Excess positional arguments require a variadic tail.
    pub(crate) fn parameter(
        &self,
        position: usize,
        name: Option<Name>,
        budget: &Budget,
    ) -> Option<usize> {
        if let Some(name) = name {
            budget.spend(1 + self.parameters.len() / 8).then_some(())?;
            return self
                .parameters
                .iter()
                .position(|parameter| parameter.name == name);
        }
        match self.parameters.get(position) {
            Some(_) => Some(position),
            None => {
                let last = self.parameters.len().checked_sub(1)?;
                self.parameters[last].is_variadic.then_some(last)
            }
        }
    }
}

impl<'v> Infer<'v, '_> {
    pub(crate) fn method_callee(
        &self,
        found: &Found<'v>,
        receiver: &Ty,
        is_exact: bool,
    ) -> Callee<'v> {
        let signature = &found.member.facts.signature;
        let templates = signature.templates.iter();
        let bounds = templates.map(|template| {
            let bound = template.bound.as_ref();
            let bound = bound.map(|bound| self.view.fill(bound, &found.of));
            ((Scope::Function, template.name), bound)
        });
        // Laravel injects the query into a scope before the caller's arguments.
        let first = usize::from(found.way == Way::Scope).min(signature.parameters.len());
        let types = self.method_parameters(found);
        Callee {
            parameters: &signature.parameters[first..],
            constructor: None,
            types: types.into_iter().skip(first).collect(),
            result: self
                .type_through(found, receiver, is_exact)
                .unwrap_or(Ty::Unknown),
            receiver: receiver.clone(),
            bounds: bounds.collect(),
            origin: found.origin,
            // A subclass may override a PHPDoc-only `never` unless the method is private.
            is_never: signature.native == Some(Ty::Never)
                || signature.doc == Some(Ty::Never) && found.member.facts.is_private(),
            keeps_elements: false,
        }
    }

    /// Infers generic arguments from explicit values and defaults. Unpacking prevents
    /// distinguishing omitted parameters from supplied ones.
    pub(crate) fn solution(&self, callee: &Callee<'v>, arguments: &[Argument]) -> Solution {
        let mut solution = Vec::new();
        for (position, argument) in arguments.iter().enumerate() {
            if let Some(at) = callee.parameter(position, argument.name, self.view.budget)
                && let Some(parameter) = callee.types.get(at)
                && parameter.has(&mut |ty| matches!(ty, Ty::Parameter(_)))
            {
                self.solve(parameter, &argument.ty, &mut solution, 0);
            }
        }
        if arguments.iter().any(|argument| argument.is_unpacked) {
            return solution;
        }
        let missing = callee.parameters.iter().zip(&callee.types).enumerate();
        for (at, (parameter, ty)) in missing {
            if let Some(default) = &parameter.default
                && ty.has(&mut |ty| matches!(ty, Ty::Parameter(_)))
                && self.argument_for(callee, arguments, at).is_none()
            {
                self.solve(ty, default, &mut solution, 0);
            }
        }
        solution
    }

    fn argument_for<'a>(
        &self,
        callee: &Callee<'v>,
        arguments: &'a [Argument],
        at: usize,
    ) -> Option<&'a Argument> {
        self.view
            .budget
            .spend(1 + arguments.len() / 8)
            .then_some(())?;
        let mut arguments = arguments.iter().enumerate();
        let found = arguments.find(|(position, argument)| {
            callee.parameter(*position, argument.name, self.view.budget) == Some(at)
        });
        found.map(|(_, argument)| argument)
    }

    /// Resolves a method call with `from` as the visibility context. Incomplete lookup
    /// or exhausted work budget yields `Ty::Unknown`.
    pub(crate) fn call(
        &self,
        object: &Ty,
        method: &str,
        arguments: &[(Option<Name>, Ty)],
        from: Name,
    ) -> Ty {
        let wanted = Wanted::new(Space::Method, method, Some(from));
        let targets = self.members(object, wanted, &Vec::new());
        let work = arguments.iter().map(|(_, ty)| 1 + ty.work());
        if !targets.is_complete() || !self.view.budget.spend(work.sum()) {
            return Ty::Unknown;
        }
        let arguments = arguments.iter().map(|(name, ty)| Argument {
            name: *name,
            ty: ty.clone(),
            is_unpacked: false,
        });
        let arguments = arguments.collect::<Vec<_>>();
        let found = targets.found.iter().map(|(found, receiver)| {
            let callee = self.method_callee(found, receiver, targets.is_exact);
            self.result(&callee, &arguments, &Vec::new())
        });
        match Ty::union(found.chain(targets.known.iter().cloned())) {
            Ty::Never => Ty::Unknown,
            ty => ty,
        }
    }

    /// Instantiates the result using the receiver, arguments and enclosing class bindings.
    pub(crate) fn result(&self, callee: &Callee<'v>, arguments: &[Argument], own: &Solution) -> Ty {
        let is_plain = !callee.result.has(&mut |ty| {
            matches!(
                ty,
                Ty::Parameter(..) | Ty::Static(_) | Ty::Conditional(_) | Ty::Related(_)
            )
        });
        if is_plain {
            return callee.result.clone();
        }
        let mut solution = self.solution(callee, arguments);
        add_own(&mut solution, own);
        let argument = |name: Name| {
            let is_unpacked = arguments.iter().any(|argument| argument.is_unpacked);
            let mut parameters = callee.parameters.iter();
            let at = parameters.position(|parameter| parameter.name == name);
            let Some(at) = at.filter(|_| !is_unpacked) else {
                return Passed::Unknown;
            };
            match (
                self.argument_for(callee, arguments, at),
                &callee.parameters[at],
            ) {
                (Some(argument), _) => Passed::Value(argument.ty.clone()),
                (None, parameter) if parameter.is_null => Passed::Null,
                (None, parameter) => match &parameter.default {
                    Some(ty) => Passed::Default(ty.clone()),
                    None => Passed::Unknown,
                },
            }
        };
        let result = &callee.result;
        self.settle(
            result,
            &callee.receiver,
            &solution,
            &callee.bounds,
            &argument,
        )
    }
}

/// Enclosing class bindings fill gaps but never override call-site inference.
pub(crate) fn add_own(solution: &mut Solution, own: &Solution) {
    for (key, ty) in own {
        if key.0 == Scope::Class && !solution.iter().any(|(known, _)| known == key) {
            solution.push((*key, ty.clone()));
        }
    }
}
