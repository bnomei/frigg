//! Lexical bindings, shadowing and recovery from ambiguous declarations in Go functions.
//! An unclear binding still shadows outer names. Only an absent binding lets lookup
//! continue to file imports and package declarations.

use rustc_hash::FxHashMap;

use crate::names::Name;
use crate::resolver::Target;
use crate::types::{Owner, Ty};

#[derive(Debug, Clone, Copy)]
pub(crate) enum Entity {
    /// A variable, parameter or constant.
    Value { target: Target, ty: Ty },
    Type {
        target: Target,
        ty: Ty,
        generic: Option<Owner>,
    },
    /// Skipped text may declare this name.
    Unclear,
}

#[derive(Debug, Clone, Copy)]
struct Binding {
    name: Name,
    entity: Entity,
    level: u32,
    /// Binding restored on block exit.
    before: Option<u32>,
    /// Distinguishes a definite duplicate from a possible declaration in skipped text.
    is_repeated: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Scope {
    bindings: Vec<Binding>,
    current: FxHashMap<Name, u32>,
    level: u32,
}

impl Scope {
    pub(crate) fn enter(&mut self) {
        self.level += 1;
    }

    pub(crate) fn leave(&mut self) {
        while let Some(last) = self.bindings.pop_if(|last| last.level == self.level) {
            match last.before {
                Some(before) => self.current.insert(last.name, before),
                None => self.current.remove(&last.name),
            };
        }
        self.level = self.level.saturating_sub(1);
    }

    /// Duplicate declarations in the same block leave the binding ambiguous.
    pub(crate) fn declare(&mut self, name: Name, entity: Entity) {
        if name.is_blank() {
            return;
        }
        let before = self.current.insert(name, self.bindings.len() as u32);
        let other = before.map(|before| self.bindings[before as usize]);
        let is_repeated = other.is_some_and(|other| {
            let is_certain = other.is_repeated || !matches!(other.entity, Entity::Unclear);
            other.level == self.level && is_certain
        });
        self.bindings.push(Binding {
            name,
            entity: if is_repeated { Entity::Unclear } else { entity },
            level: self.level,
            before,
            is_repeated,
        });
    }

    /// Masks even a known binding when error recovery loses its scope boundary.
    pub(crate) fn lose(&mut self, name: Name) {
        let before = self.current.insert(name, self.bindings.len() as u32);
        self.bindings.push(Binding {
            name,
            entity: Entity::Unclear,
            level: self.level,
            before,
            is_repeated: false,
        });
    }

    /// Completes an alias after resolving its right side in the new scope.
    pub(crate) fn settle(&mut self, name: Name, right: Ty) {
        if let Some(number) = self.current.get(&name)
            && let Entity::Type { ty, .. } = &mut self.bindings[*number as usize].entity
        {
            *ty = right;
        }
    }

    pub(crate) fn get(&self, name: Name) -> Option<Entity> {
        let number = self.current.get(&name)?;
        Some(self.bindings[*number as usize].entity)
    }

    fn here(&self, name: Name) -> Option<Entity> {
        let binding = &self.bindings[*self.current.get(&name)? as usize];
        (binding.level == self.level).then_some(binding.entity)
    }

    pub(crate) fn has_here(&self, name: Name) -> bool {
        matches!(self.here(name), Some(Entity::Value { .. }))
    }

    pub(crate) fn is_unclear_here(&self, name: Name) -> bool {
        matches!(self.here(name), Some(Entity::Unclear))
    }
}
