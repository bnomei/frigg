//! Copy-on-write snapshots of PHP variable and access-path types at control-flow boundaries.

use std::rc::Rc;

use frigg_scip::Budget;
use rustc_hash::FxHashMap;

use crate::types::Ty;

/// Variables sharing a large inferred type need only one allocation for it.
type Types = FxHashMap<Rc<str>, Rc<Ty>>;

pub(crate) const VARIABLE: usize = 4;

#[derive(Debug, Clone, Default)]
pub(crate) struct Flow {
    variables: Rc<Types>,
    /// Property and element refinements keyed by access path, e.g. `this->name`.
    paths: Rc<Types>,
    /// Missing variables may have been assigned by untracked code.
    is_forgotten: bool,
    pub is_dead: bool,
}

/// Sentinel for a write through an unknown property name.
pub(crate) const ANY_PROPERTY: &str = "?->";

fn is_next_step(rest: &str) -> bool {
    rest.starts_with(['-', '[', ':'])
}

fn is_below(path: &str, root: &str) -> bool {
    path.strip_prefix(root).is_some_and(is_next_step)
}

fn property(path: &str) -> Option<&str> {
    let at = path.rfind("->").max(path.rfind("::"))?;
    Some(&path[at..])
}

/// Match a property anywhere in a path, independent of the receiver.
fn has_property(path: &str, property: &str) -> bool {
    path.match_indices(property).any(|(at, _)| {
        let rest = &path[at + property.len()..];
        rest.is_empty() || is_next_step(rest)
    })
}

pub(crate) fn is_path(name: &str) -> bool {
    name.contains(['-', '[', ':'])
}

fn is_same(one: &Rc<Ty>, other: &Rc<Ty>) -> bool {
    Rc::ptr_eq(one, other) || one == other
}

fn either(known: &mut Rc<Ty>, other: &Rc<Ty>) {
    if !is_same(known, other) {
        *known = Rc::new((**known).clone().or((**other).clone()));
    }
}

impl Flow {
    pub(crate) fn dead() -> Self {
        Self {
            is_dead: true,
            ..Self::default()
        }
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Ty> {
        match is_path(name) {
            true => self.paths.get(name).map(|ty| &**ty),
            false => self.variables.get(name).map(|ty| &**ty),
        }
    }

    /// A property write invalidates the same property through possible object aliases.
    pub(crate) fn set(&mut self, name: &str, ty: Ty, budget: &Budget) {
        if name == ANY_PROPERTY {
            return self.forget_paths();
        }
        match property(name) {
            Some(property) => self.forget_property(property, budget),
            None => self.forget_below(name, budget),
        }
        self.narrow(name, ty, budget);
    }

    /// Refine a type without invalidating paths as a write would.
    pub(crate) fn narrow(&mut self, name: &str, ty: Ty, budget: &Budget) {
        let types = match is_path(name) {
            true => &mut self.paths,
            false => &mut self.variables,
        };
        if types.get(name).is_some_and(|known| **known == ty) {
            return;
        }
        if Rc::strong_count(types) > 1 && !budget.spend(1 + types.len() * VARIABLE) {
            return self.forget_all();
        }
        let types = Rc::make_mut(types);
        let ty = Rc::new(ty);
        match types.get_mut(name) {
            Some(known) => *known = ty,
            None => {
                types.insert(name.into(), ty);
            }
        }
    }

    pub(crate) fn forget_below(&mut self, root: &str, budget: &Budget) {
        if self.paths.is_empty() {
            return;
        }
        if !budget.spend(self.paths.len()) {
            return self.forget_all();
        }
        if self.paths.keys().any(|path| is_below(path, root)) {
            Rc::make_mut(&mut self.paths).retain(|path, _| !is_below(path, root));
        }
    }

    fn forget_property(&mut self, property: &str, budget: &Budget) {
        if !budget.spend(self.paths.len() * VARIABLE) {
            return self.forget_all();
        }
        if self.paths.keys().any(|path| has_property(path, property)) {
            Rc::make_mut(&mut self.paths).retain(|path, _| !has_property(path, property));
        }
    }

    pub(crate) fn forget_paths(&mut self) {
        self.paths = Rc::default();
    }

    pub(crate) fn forget(&mut self, path: &str, budget: &Budget) {
        self.forget_below(path, budget);
        if self.paths.contains_key(path) {
            Rc::make_mut(&mut self.paths).remove(path);
        }
    }

    pub(crate) fn forget_all(&mut self) {
        self.variables = Rc::default();
        self.paths = Rc::default();
        self.is_forgotten = true;
    }

    /// Merge reachable flows, widening types at control-flow joins.
    pub(crate) fn join(self, other: Self, budget: &Budget) -> Self {
        if self.is_dead {
            return other;
        }
        if other.is_dead {
            return self;
        }
        let mut joined = self;
        if !Rc::ptr_eq(&joined.variables, &other.variables) {
            if !budget.spend((joined.variables.len() + other.variables.len()) * VARIABLE) {
                joined.forget_all();
                return joined;
            }
            let mut variables = (*joined.variables).clone();
            if other.is_forgotten {
                variables.retain(|name, _| other.variables.contains_key(name));
            }
            for (name, ty) in &*other.variables {
                match variables.get_mut(name) {
                    Some(known) => either(known, ty),
                    None if joined.is_forgotten => {}
                    // Retain a one-sided definition unless the other branch lost track of writes.
                    None => {
                        variables.insert(name.clone(), ty.clone());
                    }
                }
            }
            joined.variables = Rc::new(variables);
        }
        joined.is_forgotten |= other.is_forgotten;
        if !Rc::ptr_eq(&joined.paths, &other.paths) {
            if !budget.spend(joined.paths.len() * VARIABLE) {
                joined.forget_all();
                return joined;
            }
            // Path refinements must hold on both branches.
            let paths = joined.paths.iter().filter_map(|(path, ty)| {
                let mut ty = ty.clone();
                either(&mut ty, other.paths.get(path)?);
                Some((path.clone(), ty))
            });
            joined.paths = Rc::new(paths.collect());
        }
        joined
    }

    /// Loop convergence depends on changed or lost bindings, not newly introduced ones.
    pub(crate) fn has_changed(&self, before: &Self) -> bool {
        let is_other = |now: &Types, before: &Types| {
            let mut before = before.iter();
            before.any(|(name, ty)| now.get(name).is_none_or(|now| !is_same(now, ty)))
        };
        !Rc::ptr_eq(&self.variables, &before.variables)
            && is_other(&self.variables, &before.variables)
            || !Rc::ptr_eq(&self.paths, &before.paths) && is_other(&self.paths, &before.paths)
    }
}
