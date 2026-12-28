//! What is known about variables at one point of a function.

use std::rc::Rc;

use frigg_scip::Budget;
use rustc_hash::FxHashMap;

use crate::types::Ty;

type Types = FxHashMap<Rc<str>, Ty>;

/// What it takes to copy or compare a variable with its type, in steps of the budget.
pub(crate) const VARIABLE: usize = 4;

/// Types of variables, and of properties and array elements that the code has checked or assigned.
///
/// Copies share their content until one of them changes.
#[derive(Debug, Clone, Default)]
pub(crate) struct Flow {
    variables: Rc<Types>,
    /// By the text of the way to them, such as `this->name`.
    paths: Rc<Types>,
    /// Whether variables that are missing here can have been set.
    is_forgotten: bool,
    /// Whether the code never gets here.
    pub is_dead: bool,
}

/// Whether a path leads through a variable or another path.
fn is_below(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.starts_with(['-', '[', ':']))
}

pub(crate) fn is_path(name: &str) -> bool {
    name.contains(['-', '[', ':'])
}

impl Flow {
    /// What is known where the code never gets.
    pub(crate) fn dead() -> Self {
        Self {
            is_dead: true,
            ..Self::default()
        }
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Ty> {
        match is_path(name) {
            true => self.paths.get(name),
            false => self.variables.get(name),
        }
    }

    pub(crate) fn set(&mut self, name: &str, ty: Ty, budget: &Budget) {
        self.forget_below(name, budget);
        self.narrow(name, ty, budget);
    }

    /// Learns more about something without changing what is inside of it.
    pub(crate) fn narrow(&mut self, name: &str, ty: Ty, budget: &Budget) {
        let types = match is_path(name) {
            true => &mut self.paths,
            false => &mut self.variables,
        };
        if types.get(name) == Some(&ty) {
            return;
        }
        if Rc::strong_count(types) > 1 && !budget.spend(1 + types.len() * VARIABLE) {
            return self.forget_all();
        }
        let types = Rc::make_mut(types);
        match types.get_mut(name) {
            Some(known) => *known = ty,
            None => {
                types.insert(name.into(), ty);
            }
        }
    }

    /// Forgets everything that is reached through a variable or path.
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

    /// Forgets a path and everything that is reached through it.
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

    /// Everything that can be true after either of two ways.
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
                    Some(known) if known == ty => {}
                    Some(known) => {
                        let old = std::mem::replace(known, Ty::Never);
                        *known = old.or(ty.clone());
                    }
                    None if joined.is_forgotten => {}
                    // Code that uses the variable expects that it was set.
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
            // What only one way has checked is not checked.
            let paths = joined.paths.iter().filter_map(|(path, ty)| {
                let other = other.paths.get(path)?;
                Some((path.clone(), ty.clone().or(other.clone())))
            });
            joined.paths = Rc::new(paths.collect());
        }
        joined
    }

    /// Whether this has other types than before for something that was known before.
    pub(crate) fn has_changed(&self, before: &Self) -> bool {
        let is_other =
            |now: &Types, before: &Types| before.iter().any(|(name, ty)| now.get(name) != Some(ty));
        !Rc::ptr_eq(&self.variables, &before.variables)
            && is_other(&self.variables, &before.variables)
            || !Rc::ptr_eq(&self.paths, &before.paths) && is_other(&self.paths, &before.paths)
    }
}
