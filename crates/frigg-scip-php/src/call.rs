//! Calls: which parameter an argument is for, and what a call gives.

use frigg_scip::{Budget, Name};

use crate::facts::{Parameter, Space};
use crate::infer::{Bounds, Infer, Passed, Solution, Wanted};
use crate::inherit::{Found, Way};
use crate::project::Origin;
use crate::types::{Scope, Ty};

/// What a call goes to.
pub(crate) struct Callee<'v> {
    pub parameters: &'v [Parameter],
    pub types: Vec<Ty>,
    pub result: Ty,
    /// What `static` means in the result.
    pub receiver: Ty,
    pub bounds: Bounds,
    pub origin: Origin,
    /// Whether it ends the program or throws something, whatever extends its class.
    pub is_never: bool,
    /// Whether an array that it gets as a reference has nothing new inside afterwards.
    pub keeps_elements: bool,
}

pub(crate) struct Argument {
    pub name: Option<Name>,
    pub ty: Ty,
    /// Whether it is `...$values`, which can be any number of arguments.
    pub is_unpacked: bool,
}

impl<'v> Callee<'v> {
    /// The parameter that an argument is for.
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
    /// What a call of a method goes to.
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
        // Laravel gives the query to a scope, and the call only what comes after it.
        let first = usize::from(found.way == Way::Scope).min(signature.parameters.len());
        let types = self.method_parameters(found);
        Callee {
            parameters: &signature.parameters[first..],
            types: types.into_iter().skip(first).collect(),
            result: self
                .type_through(found, receiver, is_exact)
                .unwrap_or(Ty::Unknown),
            receiver: receiver.clone(),
            bounds: bounds.collect(),
            origin: found.origin,
            // Of comments, a class that extends this one can say something else.
            is_never: signature.native == Some(Ty::Never)
                || signature.doc == Some(Ty::Never) && found.member.facts.is_private(),
            keeps_elements: false,
        }
    }

    /// What the type parameters of a function stand for in a call.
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

    /// The argument that a call has for a parameter.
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

    /// The type of what `$object->method()` gives, with these arguments, in the code of the class
    /// `from`.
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

    /// The type of what a call gives. `own` says what type parameters around the call stand for.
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

/// The type parameters of the class around stand for themselves, if a call says nothing else.
pub(crate) fn add_own(solution: &mut Solution, own: &Solution) {
    for (key, ty) in own {
        if key.0 == Scope::Class && !solution.iter().any(|(known, _)| known == key) {
            solution.push((*key, ty.clone()));
        }
    }
}
