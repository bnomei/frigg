//! What a template declares in the code around its call, and which of the code that it gets sees it.
//!
//! In `template with(name, value, body: untyped) = (let name = value; body)` the first argument
//! becomes a variable. The third one can use it, and the second one cannot.

use std::collections::BTreeMap;
use std::ops::Range;

use frigg_scip::Name;
use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{Branch, Routine, is_certain, name_of};
use crate::lower::{Lower, alternatives, can_be_given, count_of_all, routine_kind};
use crate::syntax::{Kind, NodeExt};
use crate::types::MAX_INJECTS;

/// Where the code of a template sees something that it declares.
struct Reach {
    /// From the declaration to the end of the scope, or of the alternative of a `when`.
    seen: Range<usize>,
    /// The scope that it is in, unless that is the one of the call.
    scope: Option<Range<usize>>,
    /// The alternatives of every `when` around it in this scope.
    branches: Vec<Branch>,
    /// Where the outermost of these `when` ends. If each alternative declares it, it is seen
    /// from there on too.
    rest: usize,
}

/// How many alternatives each `when` has, or 0 without an `else`, and where they end.
type Whens = FxHashMap<usize, (u32, Vec<usize>)>;

impl Lower<'_> {
    /// Finds what a template declares in the code around its call.
    pub(crate) fn injected(&mut self, node: Node<'_>, body: Node<'_>, routine: &mut Routine) {
        let is_dirty = self.has_pragma(node, "dirty");
        let all = body.descendants();
        if !self.budget.spend(all.len()) {
            return;
        }
        // The first one with a name takes its place.
        let mut parameters = FxHashMap::default();
        for (position, parameter) in (0..).zip(&routine.parameters) {
            parameters.entry(parameter.name.name()).or_insert(position);
        }
        let mut found = FxHashSet::default();
        let mut names: FxHashMap<Name, bool> = FxHashMap::default();
        let (mut own, mut inner) = (FxHashSet::default(), FxHashSet::default());
        let mut has_inner = false;
        let (mut declared, mut used) = (Vec::new(), Vec::new());
        let mut whens = Whens::default();
        for symbol in all {
            let is_name = matches!(symbol.k(), Kind::Identifier | Kind::Quoted | Kind::Operator);
            if is_name && self.budget.spend(8) {
                let name = name_of(symbol.text(self.text));
                *names.entry(name).or_default() |= can_be_given(symbol);
                let position = parameters.get(&name);
                used.extend(position.map(|position| (symbol.start_byte(), *position)));
            }
            if symbol.k() == Kind::Infix {
                let mut given = FxHashSet::default();
                let is_arrow = self.given_names(symbol, &mut given);
                for (name, _) in given {
                    match parameters.get(&name) {
                        Some(position) => {
                            found.insert(name);
                            declared.push((*position, self.reach(symbol, body, &mut whens)));
                        }
                        // The code that the template puts after `=>` sees them in any case.
                        None if (is_dirty || is_arrow) && found.insert(name) => {
                            routine.injects.push(name);
                        }
                        None => {}
                    }
                }
            }
            let is_injected = match symbol.k() {
                Kind::Symbol | Kind::TypeSymbol => is_dirty || self.has_pragma(symbol, "inject"),
                kind => routine_kind(kind).is_some(),
            };
            let name = symbol.field("name").and_then(|name| self.ident(name));
            let Some(name) = name.map(|name| name.name()) else {
                continue;
            };
            own.insert(name);
            // A template in this one can make names of what it gets too.
            let list = symbol.parent().and_then(|symbols| symbols.parent());
            match list.filter(|list| list.k() == Kind::Parameter) {
                Some(list) => {
                    let owner = list.parent().and_then(|list| list.parent());
                    if owner.is_some_and(|owner| matches!(owner.k(), Kind::Template | Kind::Macro))
                    {
                        inner.insert(name);
                    }
                }
                None => has_inner |= inner.contains(&name),
            }
            match parameters.get(&name) {
                Some(position) => {
                    found.insert(name);
                    match routine_kind(symbol.k()) {
                        // What had the name before can still be meant.
                        Some(_) => routine.hides.push(*position),
                        None => declared.push((*position, self.reach(symbol, body, &mut whens))),
                    }
                }
                None if is_injected && found.insert(name) => routine.injects.push(name),
                None => {}
            }
        }
        if has_inner {
            let given = names.iter().filter(|(_, is_given)| **is_given);
            for (name, _) in given.filter(|(name, _)| !found.contains(*name)) {
                match parameters.get(name) {
                    Some(position) => routine.hides.push(*position),
                    None => routine.injects.push(*name),
                }
            }
        }
        routine.hides.sort_unstable();
        routine.hides.dedup();
        declared.retain(|(position, _)| routine.hides.binary_search(position).is_err());
        self.find_blind(&declared, &used, routine);
        names.retain(|name, _| !own.contains(name));
        routine.uses = names.into_iter().collect();
        routine.uses.sort_unstable();
        routine.injects.sort_unstable();
        routine.is_vast = routine.injects.len() > MAX_INJECTS;
        if routine.is_vast {
            routine.injects = Vec::new();
        }
    }

    /// Says which arguments become names, and which of the code that the template gets does not see
    /// all of them wherever the template uses it.
    fn find_blind(
        &self,
        declared: &[(u32, Option<Reach>)],
        used: &[(usize, u32)],
        routine: &mut Routine,
    ) {
        if declared.is_empty() || !self.budget.spend(16 * (declared.len() + used.len())) {
            routine
                .hides
                .extend(declared.iter().map(|(position, _)| position));
            return;
        }
        let mut is_inner: BTreeMap<u32, bool> = BTreeMap::new();
        let mut scopes: FxHashMap<_, Vec<&Reach>> = FxHashMap::default();
        let mut seen = Vec::new();
        for (position, reach) in declared {
            is_inner.insert(*position, true);
            if let Some(reach) = reach {
                let scope = scopes.entry((*position, reach.scope.clone()));
                scope.or_default().push(reach);
                seen.push((*position, reach.seen.clone()));
            }
        }
        for ((position, scope), all) in scopes {
            let branches = all.iter().map(|reach| &*reach.branches);
            if is_certain(&branches.collect::<Vec<_>>(), self.budget) {
                let rest = all.iter().map(|reach| reach.rest).max().unwrap_or(0);
                let end = scope.as_ref().map_or(usize::MAX, |scope| scope.end);
                seen.push((position, rest..end));
                if scope.is_none() {
                    is_inner.insert(position, false);
                }
            }
        }
        // Goes through the text once, and counts how many of the names are seen.
        seen.retain(|(_, range)| !range.is_empty());
        let starts = seen.iter().map(|(name, range)| (range.start, *name, true));
        let ends = seen.iter().map(|(name, range)| (range.end, *name, false));
        let mut edges = starts.chain(ends).collect::<Vec<_>>();
        edges.sort_unstable();
        let mut edges = edges.into_iter().peekable();
        let mut open: FxHashMap<u32, usize> = FxHashMap::default();
        for (at, position) in used {
            while let Some((_, name, is_start)) = edges.next_if(|(edge, ..)| edge <= at) {
                let count = open.entry(name).or_default();
                match is_start {
                    true => *count += 1,
                    false => *count -= 1,
                }
                if *count == 0 {
                    open.remove(&name);
                }
            }
            if open.len() < is_inner.len() && !is_inner.contains_key(position) {
                routine.blind.push(*position);
            }
        }
        routine.blind.sort_unstable();
        routine.blind.dedup();
        routine.declares = is_inner.into_iter().collect();
    }

    /// Where a template sees what it declares at a node. `None` says that this takes too long.
    fn reach(&self, declared: Node<'_>, body: Node<'_>, whens: &mut Whens) -> Option<Reach> {
        let mut from = declared.end_byte();
        let mut scope = None;
        if declared.k() == Kind::Infix {
            let sign = self.child(declared, "operator")?;
            if sign.text(self.text) == "=>" {
                from = sign.end_byte();
                scope = Some(from..declared.end_byte());
            }
        } else if self.has_pragma(declared, "gensym") {
            // Nobody else sees a name that is made for the template alone.
            scope = Some(from..from);
        }
        let (mut end, mut rest) = (None, None);
        let mut branches = Vec::new();
        let mut node = declared;
        while node != body && scope.is_none() {
            let parent = node.parent().filter(|_| self.budget.spend(4))?;
            let is_code = matches!(node.field_name(), Some("body" | "consequence"));
            let is_when = |node: Node<'_>| node.k() == Kind::When;
            scope = match parent.k() {
                // The value of a variable does not see it.
                Kind::Variable => {
                    from = parent.end_byte();
                    None
                }
                Kind::When => {
                    let (count, ends) = whens.entry(parent.start_byte()).or_insert_with(|| {
                        let ends = alternatives(parent).map(|code| code.end_byte());
                        (count_of_all(parent), ends.collect::<Vec<_>>())
                    });
                    let number = ends.partition_point(|end| *end < declared.end_byte());
                    branches.push(Branch {
                        when: parent.start_byte() as u32,
                        alternative: number as u32,
                        count: *count,
                    });
                    end.get_or_insert(node.end_byte());
                    rest = Some(parent.end_byte());
                    None
                }
                Kind::ElifBranch | Kind::ElseBranch if parent.parent().is_some_and(is_when) => None,
                // Code gets to a field only through its object.
                Kind::Fields => Some(from..from),
                Kind::For if !is_code => Some(self.child(parent, "body")?.byte_range()),
                Kind::ExceptBranch if !is_code => {
                    Some(self.child(parent, "consequence")?.byte_range())
                }
                // The parameters of a type.
                Kind::TypeDeclaration if node != declared => Some(parent.byte_range()),
                Kind::ProcValue
                | Kind::FuncValue
                | Kind::IteratorValue
                | Kind::ProcType
                | Kind::IteratorType
                | Kind::Do => Some(parent.byte_range()),
                Kind::If
                | Kind::ElifBranch
                | Kind::ElseBranch
                | Kind::Case
                | Kind::OfBranch
                | Kind::For
                | Kind::While
                | Kind::Block
                | Kind::Try
                | Kind::ExceptBranch
                | Kind::FinallyBranch
                | Kind::Call
                | Kind::Static
                | Kind::Defer => Some(node.byte_range()),
                Kind::Infix => {
                    let sign = self.child(parent, "operator")?;
                    (sign.text(self.text) == "=>").then(|| node.byte_range())
                }
                kind => routine_kind(kind).map(|_| parent.byte_range()),
            };
            node = parent;
        }
        branches.reverse();
        let last = scope.as_ref().map_or(usize::MAX, |scope| scope.end);
        let start = scope.as_ref().map_or(from, |scope| from.max(scope.start));
        Some(Reach {
            seen: start..end.unwrap_or(last).min(last),
            scope,
            branches,
            rest: rest.unwrap_or(start),
        })
    }

    /// The child in a field. Unlike [`NodeExt::field`] it does not look at the children of
    /// children, of which each can be something that the template declares. It counts all that it
    /// looks at, because there can be as many comments before it.
    fn child<'t>(&self, node: Node<'t>, name: &str) -> Option<Node<'t>> {
        let mut children = node.children().take_while(|_| self.budget.spend(1));
        children.find(|child| child.field_name() == Some(name))
    }
}
