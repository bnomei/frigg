//! Lexical scope and shadowing rules for Goose locals and nested overloads.

use std::rc::Rc;

use frigg_scip::{Budget, Key};
use rustc_hash::FxHashMap;

use crate::project::Signature;
use crate::types::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Variable,
    /// Payload of a callback result; an observed variant is not a static type.
    Payload(Option<Key>),
    /// Position in the declaring item's type parameter list.
    TypeParameter(u32),
    /// `const for` bindings carry the last block ID before entering the expansion.
    Constant(u32),
    Field(u32),
    Variant(u32),
    ExpandedType(u32),
    /// Implicit block parameter `it`.
    Implicit,
    /// Blocks fallback without identifying a target, e.g. when `it` might
    /// refer to an enclosing variable rather than a block parameter.
    Unclear,
}

impl Kind {
    fn expanded_after(self) -> Option<u32> {
        match self {
            Self::Constant(block)
            | Self::Field(block)
            | Self::Variant(block)
            | Self::ExpandedType(block) => Some(block),
            _ => None,
        }
    }

    pub fn is_type_parameter(self) -> bool {
        matches!(self, Self::TypeParameter(_) | Self::ExpandedType(_))
    }
}

#[derive(Debug, Clone)]
pub struct Local {
    /// File-local symbol number. `Implicit` and `Unclear` use zero as a
    /// placeholder, not a reference to the first source declaration.
    pub number: u32,
    pub kind: Kind,
    pub ty: Type,
}

#[derive(Debug, Clone)]
pub struct Nested {
    pub number: u32,
    pub signature: Rc<Signature>,
    pub start: usize,
    /// Block ID and enclosing function depth.
    pub block: u32,
    pub level: u32,
}

impl Nested {
    /// Nested functions see forward declarations; the block itself sees only preceding ones.
    fn is_visible(&self, at: usize, level: u32) -> bool {
        self.level < level || self.start < at
    }
}

#[derive(Default)]
pub struct Scopes<'a> {
    locals: FxHashMap<&'a str, Vec<Local>>,
    functions: FxHashMap<&'a str, Vec<Nested>>,
    /// Insertion log for rollback; the flag distinguishes functions from locals.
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

    /// Returns a checkpoint for [`close`](Self::close).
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

    pub fn local(&self, name: &str) -> Option<&Local> {
        self.locals.get(name)?.last()
    }

    /// A visible function inside a `const for` prevents substitution in expressions.
    /// Ordinary variables and parameters still take precedence over functions (§11.1).
    pub fn expression(&self, name: &str, at: usize, level: u32, budget: &Budget) -> Option<&Local> {
        let locals = self.locals.get(name)?;
        let local = locals.last()?;
        let Some(outer) = local.kind.expanded_after() else {
            return Some(local);
        };
        let all = self.functions.get(name).map_or(&[][..], Vec::as_slice);
        for function in all
            .iter()
            .rev()
            .take_while(|function| function.block > outer)
        {
            if !budget.spend(1) {
                return None;
            }
            if function.is_visible(at, level) {
                if !budget.spend(locals.len()) {
                    return None;
                }
                return locals
                    .iter()
                    .rev()
                    .find(|one| one.kind.expanded_after().is_none());
            }
        }
        Some(local)
    }

    /// Variables do not hide types.
    pub fn type_parameter(&self, name: &str) -> Option<&Local> {
        let mut all = self.locals.get(name)?.iter().rev();
        // Both `fields<V>` and `has_default<A>` parse their arguments as types.
        all.find(|local| {
            local.kind.is_type_parameter()
                || matches!(local.kind, Kind::Field(_) | Kind::Variant(_))
        })
    }

    /// Selects overloads from the innermost matching block.
    pub fn functions(&self, name: &str, at: usize, level: u32, budget: &Budget) -> Vec<&Nested> {
        let all = self.functions.get(name).map_or(&[][..], Vec::as_slice);
        if !budget.spend(all.len()) {
            return Vec::new();
        }
        let is_seen = |function: &&Nested| function.is_visible(at, level);
        let mut seen = all.iter().rev().filter(is_seen).peekable();
        let Some(block) = seen.peek().map(|function| function.block) else {
            return Vec::new();
        };
        let mut found = Vec::<&Nested>::new();
        'next: for function in seen.take_while(|function| function.block == block) {
            for chosen in &mut found {
                if !budget.spend(function.signature.parameters.len() + 1) {
                    return Vec::new();
                }
                if chosen.signature.takes_the_same(&function.signature) {
                    // No sibling can fall between a function's declaration and a use in
                    // its body. Walking backwards, replace only forward matches (§7.5).
                    if chosen.start > at {
                        *chosen = function;
                    }
                    continue 'next;
                }
            }
            found.push(function);
        }
        found
    }
}
