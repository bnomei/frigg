//! Finds the types for the type parameters of a function from its arguments.

use crate::resolver::Resolver;
use crate::types::{Form, Owner, Ty, Tys};

/// How often to go through the constraints. One can tell a type that another one before it needs.
const MAX_ROUNDS: usize = 20;

/// What it costs to look at one constraint.
const ROUND_WORK: usize = 10;

/// What is known about type parameters so far.
struct Inference {
    owner: Owner,
    types: Vec<Option<Ty>>,
    /// Parameters for which there is an argument from outside of the repository.
    are_outside: Vec<bool>,
}

impl Resolver<'_, '_> {
    /// Types for all type parameters of a function, or [`Ty::UNKNOWN`] for some. `given` are those
    /// that the call has written, and `params` the types of the parameters.
    pub(crate) fn infer(
        &mut self,
        owner: Owner,
        given: Tys,
        params: Tys,
        is_variadic: bool,
        arguments: &[Ty],
    ) -> Tys {
        let own = self.owner(owner).params;
        let count = self.types.list(own).len();
        if !self.spend(count + arguments.len()) {
            return Tys::NONE;
        }
        let mut state = Inference {
            owner,
            types: vec![None; count],
            are_outside: vec![false; count],
        };
        for (ty, given) in state.types.iter_mut().zip(self.types.list(given)) {
            *ty = Some(*given);
        }
        let params = self.types.list(params).to_vec();
        let mut untyped = Vec::new();
        let mut has_unknown = false;
        for (number, argument) in arguments.iter().enumerate() {
            let last = params.len().saturating_sub(1);
            let param = match params.get(number.min(last)) {
                Some(param) if is_variadic && number >= last => match self.form(*param) {
                    Form::Slice(element) => element,
                    _ => *param,
                },
                Some(param) if number <= last => *param,
                _ => break,
            };
            if !self.types.has_params(param) {
                continue;
            }
            match *argument {
                Ty::UNKNOWN => has_unknown = true,
                Ty::NIL => {}
                ty if ty.is_untyped() => untyped.push((param, ty)),
                ty => self.unify(param, ty, &mut state, 0),
            }
        }
        // Constants only decide what nothing else does.
        for (param, ty) in untyped {
            if let Form::Param(own, number) = self.form(param)
                && own == owner
                && !has_unknown
                && let Some(at) = state.types.get_mut(number as usize)
                && !state.are_outside[number as usize]
            {
                // The largest kind of several constants counts.
                let ty = match *at {
                    Some(before) if before.is_untyped() => before.max(ty),
                    Some(before) => before,
                    None => ty,
                };
                *at = Some(ty);
            }
        }
        for ty in state.types.iter_mut().flatten() {
            *ty = ty.of_variable();
        }
        // A constraint such as `S ~[]E` tells one from another, and again others from that.
        let mut is_settled = false;
        for _ in 0..MAX_ROUNDS {
            if !self.spend(ROUND_WORK * count) {
                break;
            }
            let before = state.types.clone();
            for number in 0..count {
                let constraint = self.constraint(owner, number as u32);
                // The type also has the methods of its constraint.
                if let Some(ty) = state.types[number] {
                    let under = self.underlying(constraint);
                    if let Form::Interface(interface, args) = self.form(under) {
                        self.unify_methods(interface, args, ty, &mut state, 0);
                    }
                }
                let Some((is_tilde, core)) = self.core_of_constraint(constraint) else {
                    continue;
                };
                match state.types[number] {
                    Some(ty) => {
                        let ty = self.underlying(ty);
                        self.unify(core, ty, &mut state, 0);
                    }
                    None if !is_tilde && self.spend(count) => {
                        let known = self.known_types(&state);
                        let ty = self.replace(core, own, known);
                        if self.types.is_certain(ty) {
                            state.types[number] = Some(ty);
                        }
                    }
                    None => {}
                }
            }
            if before == state.types {
                is_settled = true;
                break;
            }
        }
        if !is_settled {
            // What is known so far could still change.
            state.types.fill(None);
        }
        self.known_types(&state)
    }

    /// The type for a type parameter with arguments of two types.
    fn either(&mut self, one: Ty, other: Ty) -> Ty {
        if one == other || one == Ty::UNKNOWN {
            return one;
        }
        let has_name = |ty| {
            matches!(
                self.form(ty),
                Form::Named(..) | Form::Local(..) | Form::Foreign(..)
            )
        };
        match (has_name(one), has_name(other)) {
            // One with a name can take the other.
            (true, false) if !matches!(self.form(other), Form::Basic(_)) => one,
            (false, true) if !matches!(self.form(one), Form::Basic(_)) => other,
            // They can be written in two places.
            _ if self.matches(one, other, None, &mut [], 0) => one,
            _ => Ty::UNKNOWN,
        }
    }

    fn known_types(&mut self, state: &Inference) -> Tys {
        let types = state.types.iter().zip(&state.are_outside);
        let types = types.map(|(ty, is_outside)| match (ty, is_outside) {
            (Some(ty), _) => *ty,
            (None, true) => Ty::OUTSIDE,
            (None, false) => Ty::UNKNOWN,
        });
        let types = types.collect::<Vec<_>>();
        self.list(&types)
    }

    fn mark_outside(&mut self, param: Ty, state: &mut Inference, depth: u32) {
        if depth > 30 || !self.types.has_params(param) || !self.spend(1) {
            return;
        }
        let mut lists = [Tys::NONE; 2];
        match self.form(param) {
            Form::Param(owner, number) if owner == state.owner => {
                if let Some(is_outside) = state.are_outside.get_mut(number as usize) {
                    *is_outside = true;
                }
            }
            Form::Basic(_) | Form::Param(..) => {}
            Form::Pointer(inner)
            | Form::Slice(inner)
            | Form::Array(inner, _)
            | Form::Chan(_, inner) => self.mark_outside(inner, state, depth + 1),
            Form::Map(key, value) => {
                self.mark_outside(key, state, depth + 1);
                self.mark_outside(value, state, depth + 1);
            }
            Form::Function {
                params, results, ..
            } => lists = [params, results],
            Form::Foreign(_, _, list)
            | Form::Named(_, list)
            | Form::Local(_, list)
            | Form::Tuple(list)
            | Form::Struct(_, list)
            | Form::Interface(_, list) => lists[0] = list,
        }
        for list in lists {
            for ty in self.types.list(list).to_vec() {
                self.mark_outside(ty, state, depth + 1);
            }
        }
    }

    /// Compares the type of a parameter with that of its argument.
    fn unify(&mut self, param: Ty, argument: Ty, state: &mut Inference, depth: u32) {
        if depth > 30 || !self.types.has_params(param) || !self.spend(1) {
            return;
        }
        match argument {
            Ty::UNKNOWN => return,
            Ty::OUTSIDE => return self.mark_outside(param, state, depth),
            _ => {}
        }
        let next = depth + 1;
        let mut lists = |this: &mut Self, param: Tys, argument: Tys| {
            let params = this.types.list(param).to_vec();
            let arguments = this.types.list(argument).to_vec();
            for (param, argument) in params.into_iter().zip(arguments) {
                this.unify(param, argument, state, next);
            }
        };
        match (self.form(param), self.form(argument)) {
            (Form::Param(owner, number), _) => {
                if owner == state.owner
                    && let Some(known) = state.types.get_mut(number as usize)
                {
                    *known = Some(known.map_or(argument, |known| self.either(known, argument)));
                }
            }
            (Form::Named(one, params), Form::Named(other, arguments)) if one == other => {
                lists(self, params, arguments);
            }
            (Form::Foreign(one, name, params), Form::Foreign(other, other_name, arguments))
                if (one, name) == (other, other_name) =>
            {
                lists(self, params, arguments);
            }
            (Form::Named(..), _) => {
                let under = self.underlying(param);
                match self.form(under) {
                    // The argument implements it.
                    Form::Interface(number, args) => {
                        self.unify_methods(number, args, argument, state, next);
                    }
                    _ if under != param => {
                        let argument = self.underlying(argument);
                        self.unify(under, argument, state, next);
                    }
                    _ => {}
                }
            }
            (Form::Interface(number, args), _) => {
                self.unify_methods(number, args, argument, state, next);
            }
            (_, Form::Named(..) | Form::Local(..) | Form::Foreign(..)) => {
                let under = self.underlying(argument);
                if under != argument {
                    self.unify(param, under, state, next);
                }
            }
            (Form::Pointer(param), Form::Pointer(argument))
            | (Form::Slice(param), Form::Slice(argument))
            | (Form::Array(param, _), Form::Array(argument, _))
            | (Form::Chan(_, param), Form::Chan(_, argument)) => {
                self.unify(param, argument, state, next);
            }
            (Form::Map(key, value), Form::Map(other_key, other_value)) => {
                self.unify(key, other_key, state, next);
                self.unify(value, other_value, state, next);
            }
            (
                Form::Function {
                    params, results, ..
                },
                Form::Function {
                    params: other_params,
                    results: other_results,
                    ..
                },
            ) => {
                lists(self, params, other_params);
                lists(self, results, other_results);
            }
            _ => {}
        }
    }

    fn unify_methods(
        &mut self,
        number: u32,
        args: Tys,
        argument: Ty,
        state: &mut Inference,
        depth: u32,
    ) {
        use crate::members::Found;

        for at in 0..self.interface_info(number).methods.len() {
            let name = self.interface_info(number).methods[at].name;
            let wanted = self.interface_method_type(number, at, args);
            if let Found::Member { ty, .. } = self.member(argument, name) {
                self.unify(wanted, ty, state, depth);
            }
        }
    }
}
