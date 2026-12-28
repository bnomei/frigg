//! What names mean inside of a function.

use std::rc::Rc;

use frigg_scip::Budget;
use rustc_hash::FxHashMap;

use crate::project::Signature;
use crate::types::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Variable,
    TypeParameter,
    /// Stands for a field or variant in `const for`.
    Accessor,
    /// `it`, which no code declares.
    Implicit,
    /// `it` in a block, where nobody knows whether it is a variable around that block.
    Unclear,
}

#[derive(Debug, Clone)]
pub struct Local {
    pub number: u32,
    pub kind: Kind,
    pub ty: Type,
}

/// A function in a block of another one.
#[derive(Debug, Clone)]
pub struct Nested {
    pub number: u32,
    pub signature: Rc<Signature>,
    pub start: usize,
    /// Number of the block, and how many functions are around it.
    pub block: u32,
    pub level: u32,
}

#[derive(Default)]
pub struct Scopes<'a> {
    locals: FxHashMap<&'a str, Vec<Local>>,
    functions: FxHashMap<&'a str, Vec<Nested>>,
    /// The names in the order in which they were added, and whether they are functions.
    added: Vec<(&'a str, bool)>,
}

impl<'a> Scopes<'a> {
    pub fn add(&mut self, name: &'a str, local: Local) {
        self.locals.entry(name).or_default().push(local);
        self.added.push((name, false));
    }

    pub fn add_function(&mut self, name: &'a str, function: Nested) {
        self.functions.entry(name).or_default().push(function);
        self.added.push((name, true));
    }

    /// A place to go back to with [`close`](Self::close).
    pub fn open(&self) -> usize {
        self.added.len()
    }

    pub fn close(&mut self, start: usize) {
        for (name, is_function) in self.added.drain(start..) {
            if is_function {
                self.functions.get_mut(name).map(Vec::pop);
            } else {
                self.locals.get_mut(name).map(Vec::pop);
            }
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.local(name).is_some() || self.functions.get(name).is_some_and(|all| !all.is_empty())
    }

    /// The innermost variable or type parameter with a name.
    pub fn local(&self, name: &str) -> Option<&Local> {
        self.locals.get(name)?.last()
    }

    /// Variables do not hide types.
    pub fn type_parameter(&self, name: &str) -> Option<&Local> {
        let mut all = self.locals.get(name)?.iter().rev();
        all.find(|local| matches!(local.kind, Kind::TypeParameter | Kind::Accessor))
    }

    /// The functions with a name in the innermost block that has any. The code of the block sees
    /// them after their declaration, and the functions in it see all of them.
    pub fn functions(&self, name: &str, at: usize, level: u32, budget: &Budget) -> Vec<&Nested> {
        let all = self.functions.get(name).map_or(&[][..], Vec::as_slice);
        if !budget.spend(all.len()) {
            return Vec::new();
        }
        let is_seen = |function: &&Nested| function.level < level || function.start < at;
        let mut seen = all.iter().rev().filter(is_seen).peekable();
        let Some(block) = seen.peek().map(|function| function.block) else {
            return Vec::new();
        };
        let mut found = Vec::<&Nested>::new();
        for function in seen.take_while(|function| function.block == block) {
            // One with the same parameters hides the earlier one.
            let is_hidden = |later: &&Nested| {
                budget.spend(function.signature.parameters.len())
                    && later.signature.takes_the_same(&function.signature)
            };
            if function.level < level || !found.iter().any(is_hidden) {
                found.push(function);
            }
        }
        found
    }
}
