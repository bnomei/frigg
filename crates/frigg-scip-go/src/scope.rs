//! What the names in a function mean at a place.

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
    /// The name is in text that could not be read, and that can declare it.
    Unclear,
}

#[derive(Debug, Clone, Copy)]
struct Binding {
    name: Name,
    entity: Entity,
    level: u32,
    /// What the name meant before.
    before: Option<u32>,
    /// Whether the same block has declared it before.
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

    /// Declares a name in the current block. If it does so twice, nobody knows what the name means.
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

    /// Leaves open what a name means from here on, whether the block has declared it or not.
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

    /// Tells the type of an alias that was just declared.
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

    /// What a name means that is declared directly in the current block.
    fn here(&self, name: Name) -> Option<Entity> {
        let binding = &self.bindings[*self.current.get(&name)? as usize];
        (binding.level == self.level).then_some(binding.entity)
    }

    /// Whether the current block declares a variable under a name.
    pub(crate) fn has_here(&self, name: Name) -> bool {
        matches!(self.here(name), Some(Entity::Value { .. }))
    }

    /// Whether text of the current block that could not be read can declare a name.
    pub(crate) fn is_unclear_here(&self, name: Name) -> bool {
        matches!(self.here(name), Some(Entity::Unclear))
    }
}
