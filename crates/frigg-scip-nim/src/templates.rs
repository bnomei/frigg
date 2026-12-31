//! Tracks which names a Nim template injects and where its arguments can see them.
//!
//! In `template with(name, value, body: untyped) = (let name = value; body)` the first argument
//! declares a variable visible in `body` but not in `value`.

use std::collections::BTreeMap;
use std::ops::Range;

use frigg_scip::Name;
use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::engine::Engine;
use crate::facts::{Branch, Injection, Routine, RoutineKind, is_certain, name_of};
use crate::lower::{Lower, alternatives, count_of_all, is_value_name, literal, routine_kind};
use crate::syntax::{Kind, NodeExt};
use crate::types::{Decl, Id, MAX_INJECTS, Meaning, Nominal, Ty};

/// A fixed `let` at the substitution site, not a name declared by an argument.
#[derive(Clone, Copy)]
pub(crate) struct FixedLocal {
    pub id: Id,
    /// `when parameter isnot Excluded` before the supplied block.
    pub except: Option<(Name, Name)>,
}

impl Engine<'_, '_> {
    /// A private dirty template in the final `when isMainModule` cannot be imported.
    /// If all uses are immediate sibling calls, they share the same module bindings.
    pub(crate) fn main_captures(
        &mut self,
        node: Node<'_>,
        decl: &Decl,
    ) -> Option<FxHashMap<Name, (Id, Ty)>> {
        let scope = node.parent()?;
        let when = scope.parent()?;
        let root = when.parent()?;
        let file = self.file?;
        let condition = when.field("condition")?;
        let main = Name::of("ismainmodule");
        let budget = self.budget();
        if root.k() != Kind::Source
            || root.has_error()
            || when.k() != Kind::When
            || when.field("consequence") != Some(scope)
            || condition.k() != Kind::Identifier
            || self.name_in(condition) != main
            || file.is_incomplete
            || file.home != self.path
            || !file.friends.is_empty()
            || !budget.spend(scope.descendants().len() + scope.byte_range().len() / 8)
        {
            return None;
        }
        let arity = decl.routine()?.parameters.len();
        let mut calls = scope
            .parts()
            .filter(|part| part.start_byte() > node.start_byte())
            .peekable();
        calls.peek()?;
        for call in calls {
            let function = call.field("function")?;
            let args = call.part(Kind::Arguments)?;
            if call.k() != Kind::Call
                || function.k() != Kind::Identifier
                || self.name_in(function) != decl.name
                || args.parts().count() != arity
                || !args.parts().all(|arg| literal(arg, self.text).is_some())
            {
                return None;
            }
        }
        // Exclude shadowed guards, overloads of the template and forwarding
        // through an earlier generic or template.
        let guard = self.candidates(main, true);
        let target = self.candidates(decl.name, true);
        let mut earlier = root
            .descendants()
            .take_while(|part| part.start_byte() < node.start_byte());
        if guard.is_open
            || !matches!(guard.all.as_slice(), [(_, test)] if test.is_library)
            || target.is_open
            || target.is_behind
            || !matches!(target.all.as_slice(), [(1, only)] if only.id == decl.id)
            || !budget.spend(4 * root.descendants().len() + self.text.len() / 8)
            || root.parts().last() != Some(when)
            || earlier.any(|part| part.is_name() && self.name_in(part) == decl.name)
        {
            return None;
        }
        // Only plain routine calls: a macro or another template could rebind an
        // argument. Keep the normal dirty-template checks for the callees.
        let mut captures = FxHashMap::default();
        for call in node.field("body")?.parts() {
            let function = call.field("function")?;
            if call.k() != Kind::Call || function.k() != Kind::Identifier {
                return None;
            }
            let found = self.candidates(self.name_in(function), true);
            if found.is_open
                || found.is_behind
                || found.is_late
                || found.all.is_empty()
                || found
                    .all
                    .iter()
                    .any(|(_, target)| target.routine().is_none_or(|routine| routine.is_meta()))
            {
                return None;
            }
            for arg in call.part(Kind::Arguments)?.parts() {
                if literal(arg, self.text).is_some() {
                    continue;
                }
                if arg.k() != Kind::Identifier {
                    return None;
                }
                let name = self.name_in(arg);
                let found = self.candidates(name, false);
                let [(depth, value)] = found.all.as_slice() else {
                    return None;
                };
                if found.is_late
                    || !found.maybe.is_empty()
                    || !matches!(value.meaning, Meaning::Value { .. })
                {
                    return None;
                }
                if *depth == 1 {
                    captures.insert(name, (value.id, self.value_type(value)));
                }
            }
        }
        Some(captures)
    }

    /// A parameterless local template can only expand inside its declaring proc.
    /// Require standalone calls and rule out rebinding anywhere in that proc's body,
    /// including inside the expansion itself. Unrelated local lets are harmless.
    pub(crate) fn parameter_captures(
        &mut self,
        node: Node<'_>,
        decl: &Decl,
    ) -> Option<FxHashMap<Name, (Id, Ty)>> {
        let scope = node.parent()?;
        let owner = scope.parent()?;
        let file = self.file?;
        let routine = decl.routine()?;
        let named = node.field("name")?;
        if owner.k() != Kind::Proc
            || owner.parent()?.k() != Kind::Source
            || !self.budget().spend(8 * owner.descendants().len())
            || owner.field("body") != Some(scope)
            || owner.has_error()
            || owner.part(Kind::Pragmas).is_some()
            || named.k() != Kind::Identifier
            || node.field("rewrite_pattern").is_some()
            || decl.is_generic
            || routine.is_vast
            || file.is_incomplete
            || file.home != self.path
            || !file.friends.is_empty()
        {
            return None;
        }
        let target = self.candidates(decl.name, true);
        if target.is_open
            || target.is_behind
            || !matches!(target.all.as_slice(), [(_, only)] if only.id == decl.id)
        {
            return None;
        }
        let (_, outer) = self.item(owner.field("name")?)?;
        let mut captures = FxHashMap::default();
        for param in &outer.routine()?.parameters {
            let found = self.candidates(param.name, false);
            if let [(_, value)] = found.all.as_slice()
                && value.id == param.id
                && found.maybe.is_empty()
                && routine.injects.binary_search(&param.name).is_err()
            {
                captures.insert(param.name, (param.id, self.value_type(value)));
            }
        }
        let mut called = false;
        for part in scope.descendants() {
            if captures.is_empty() || self.budget().is_spent() {
                return None;
            }
            if part == node || part == named {
                continue;
            }
            let name = match part.k() {
                Kind::Identifier | Kind::Operator => self.name_in(part),
                Kind::Bracket => Name::of("[]"),
                Kind::Statements if part != scope && part.parent()? != node => {
                    // No nested routine, compile-time branch or block argument.
                    match part.parent()?.k() {
                        Kind::If
                        | Kind::ElifBranch
                        | Kind::ElseBranch
                        | Kind::OfBranch
                        | Kind::While => continue,
                        _ => return None,
                    }
                }
                Kind::Assignment if part.field("left")?.k() != Kind::Identifier => return None,
                Kind::Call
                    if !matches!(part.field("function")?.k(), Kind::Identifier | Kind::Dot) =>
                {
                    return None;
                }
                Kind::Pragmas if part.parent()? == node && part.parts().count() == 1 => continue,
                Kind::Pragmas
                | Kind::Import
                | Kind::ImportFrom
                | Kind::Include
                | Kind::TypeSection
                | Kind::Bind
                | Kind::Mixin
                | Kind::Quoted
                | Kind::CodedString
                | Kind::Curly
                | Kind::DotGeneric => return None,
                kind if routine_kind(kind).is_some() => return None,
                _ => continue,
            };
            if name == decl.name {
                let call = part.parent()?;
                if part.start_byte() < node.end_byte()
                    || call.k() != Kind::Call
                    || call.field("function") != Some(part)
                    || call.part(Kind::Arguments)?.parts().next().is_some()
                    || call.parent()?.k() != Kind::Statements
                {
                    return None;
                }
                called = true;
                continue;
            }
            // A declaration anywhere, even in just one branch or using another
            // spelling, disqualifies that parameter but not its siblings.
            if !is_value_name(part) {
                captures.remove(&name);
            }
            // Even a bare name can invoke a template. Trust only bundled operator
            // templates (e.g. string indexing), not macros such as `=>`.
            let is_call = part.field_name() == Some("function")
                || part.field_name() == Some("right") && part.parent()?.k() == Kind::Dot;
            let found = self.candidates(name, true);
            if found.is_open
                || is_call && (found.is_late || found.is_behind || found.all.is_empty())
                || found.all.iter().any(|(_, other)| {
                    other.routine().is_some_and(|routine| match routine.kind {
                        RoutineKind::Macro => true,
                        RoutineKind::Template => !other.is_library || part.k() == Kind::Identifier,
                        _ => false,
                    })
                })
            {
                return None;
            }
        }
        called.then_some(captures)
    }

    /// A second substitution might see a different binding or none at all.
    pub(crate) fn unique_splice(&self, body: Node<'_>) -> Option<(usize, Id)> {
        let &(name, id) = self.placeholders.last()?;
        if self.is_silent || body.has_error() || !self.budget().spend(8 * body.descendants().len())
        {
            return None;
        }
        let mut uses = body
            .descendants()
            .filter(|part| part.is_name() && self.name_in(*part) == name);
        let node = uses.next()?;
        (node.parent()?.k() == Kind::Statements && uses.next().is_none())
            .then_some((node.start_byte(), id))
    }

    /// Capture the actual local IDs while resolving the template. A local ID has no
    /// meaning in another file, so these bindings never enter project facts.
    pub(crate) fn capture_locals(&mut self, node: Node<'_>) {
        let Some((at, id)) = self.frames.last().and_then(|frame| frame.splice) else {
            return;
        };
        if node.start_byte() != at
            || self.is_silent
            || self.macros != 0
            || !self.branches.is_empty()
        {
            return;
        }
        let Some(scope) = node.parent() else { return };
        let mut locals = FxHashMap::default();
        let mut seen = FxHashSet::default();
        // Restrict this proof to preceding siblings. A `when` shares that
        // scope; another `if`, trailing block, or nested routine does not.
        for statement in scope.parts().take_while(|part| part.start_byte() < at) {
            let (list, except) = match statement.k() {
                Kind::Let => (statement, None),
                Kind::When => {
                    let Some(guard) = self.exclusion(statement) else {
                        continue;
                    };
                    let Some(list) = statement.field("consequence") else {
                        continue;
                    };
                    (list, Some(guard))
                }
                _ => continue,
            };
            let lets = list.parts().filter(|part| part.k() == Kind::Let);
            let sections = lets.chain((list.k() == Kind::Let).then_some(list));
            let variables = sections
                .flat_map(NodeExt::parts)
                .filter(|part| part.k() == Kind::Variable);
            let symbols = variables
                .filter_map(|part| part.part(Kind::Symbols))
                .flat_map(NodeExt::parts);
            for symbol in symbols.filter(|part| part.k() == Kind::Symbol) {
                let Some(ident) = symbol.field("name") else {
                    continue;
                };
                let name = self.name_in(ident);
                if !seen.insert(name) {
                    locals.remove(&name);
                    continue;
                }
                if ident.k() != Kind::Identifier || symbol.part(Kind::Pragmas).is_some() {
                    continue;
                }
                let found = self.candidates(name, false);
                if let [(_, decl)] = found.all.as_slice()
                    && !found.is_behind
                    && matches!(decl.id, Id::Local(_))
                    && found.maybe.is_empty() == except.is_none()
                    && matches!(decl.meaning, Meaning::Value { .. })
                {
                    locals.insert(
                        name,
                        FixedLocal {
                            id: decl.id,
                            except,
                        },
                    );
                }
            }
        }
        if !locals.is_empty() && locals.len() <= MAX_INJECTS {
            self.fixed_locals.insert(id, locals);
        }
    }

    /// Only the left side may be substituted. The right must not be a local
    /// type in the template that caller-side lookup would resolve differently.
    fn exclusion(&mut self, node: Node<'_>) -> Option<(Name, Name)> {
        if alternatives(node).nth(1).is_some() || !self.budget().spend(self.placeholders.len()) {
            return None;
        }
        let condition = node
            .field("condition")
            .filter(|part| part.k() == Kind::Infix)?;
        let left = condition.field("left")?;
        let right = condition.field("right")?;
        if condition.field("operator")?.text(self.text) != "isnot"
            || left.k() != Kind::Identifier
            || right.k() != Kind::Identifier
        {
            return None;
        }
        let excluded = self.name_in(right);
        let found = self.candidates(excluded, false);
        if self.placeholders.iter().any(|(name, _)| *name == excluded)
            || found.implicit.is_some()
            || found
                .all
                .iter()
                .any(|(_, decl)| matches!(decl.id, Id::Local(_)))
        {
            return None;
        }
        Some((self.name_in(left), excluded))
    }

    /// Reject aliases, value arguments and conditional or competing declarations.
    pub(crate) fn guarded_local(&mut self, actual: Name, excluded: Name, local: Name) -> bool {
        if actual == excluded || self.file.is_none_or(|file| file.is_incomplete) {
            return false;
        }
        let [given, other] = [actual, excluded].map(|name| self.candidates(name, false));
        let is_nominal = |decl: &Decl| {
            matches!(
                decl.meaning,
                Meaning::Type(
                    Nominal::Object { parent: None, .. } | Nominal::Distinct(_) | Nominal::Enum
                )
            )
        };
        match (given.all.as_slice(), other.all.as_slice()) {
            ([(_, a)], [(_, b)]) => {
                given.maybe.is_empty()
                    && other.maybe.is_empty()
                    && a.id != b.id
                    && is_nominal(a)
                    && is_nominal(b)
            }
            // External macros can supply both types. This does not establish
            // type inequality: use the same valid-source rule as `is_maybe`
            // only when the conditional let is the sole visible target.
            ([], [])
                if given.is_open
                    && other.is_open
                    && given.implicit.is_none()
                    && other.implicit.is_none() =>
            {
                let outer = self.candidates(local, false);
                outer.all.is_empty() && outer.implicit.is_none()
            }
            _ => false,
        }
    }
}

/// Visibility of a single declaration within a template.
struct Reach {
    is_variable: bool,
    /// From the declaration to the end of its scope or `when` branch.
    seen: Range<usize>,
    /// `None` denotes the caller's scope.
    scope: Option<Range<usize>>,
    /// Enclosing `when` branches within this scope.
    branches: Vec<Branch>,
    /// Visibility resumes after the outermost `when` if every branch declares the name.
    rest: usize,
}

/// How many alternatives each `when` has, or 0 without an `else`, and where they end.
type Whens = FxHashMap<usize, (u32, Vec<usize>)>;

impl Lower<'_> {
    pub(crate) fn injected(&mut self, node: Node<'_>, body: Node<'_>, routine: &mut Routine) {
        let is_dirty = self.has_pragma(node, "dirty");
        let all = body.descendants();
        if !self.budget.spend(all.len()) {
            return;
        }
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
                let parent = symbol.parent().map(NodeExt::k);
                let is_value = is_value_name(symbol);
                // `f(x[key])` passes the expression, not the name `x`. A separate
                // nested template that declares arguments cannot bind that base.
                let is_argument = matches!(
                    parent,
                    Some(
                        Kind::Arguments
                            | Kind::Equal
                            | Kind::Colon
                            | Kind::Dot
                            | Kind::DotGeneric
                            | Kind::Infix
                            | Kind::Prefix
                            | Kind::Parenthesized
                            | Kind::List
                    )
                );
                *names.entry(name).or_default() |= is_value && is_argument;
                if let Some(position) = parameters.get(&name) {
                    used.push((symbol.start_byte(), *position, is_value));
                }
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
                        // Arrow parameters are visible after `=>` even in hygienic templates.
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
            // Nested templates can turn forwarded arguments into declarations.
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
                        // A new overload does not rule out an existing binding.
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

    /// Mark arguments used at least once outside the scope of an injected parameter.
    fn find_blind(
        &self,
        declared: &[(u32, Option<Reach>)],
        used: &[(usize, u32, bool)],
        routine: &mut Routine,
    ) {
        if declared.is_empty() || !self.budget.spend(16 * (declared.len() + used.len())) {
            routine
                .hides
                .extend(declared.iter().map(|(position, _)| position));
            return;
        }
        let mut injections = BTreeMap::new();
        let mut variables = FxHashSet::default();
        let mut scopes: FxHashMap<_, Vec<&Reach>> = FxHashMap::default();
        let mut seen = Vec::new();
        for (position, reach) in declared {
            injections.insert(
                *position,
                Injection {
                    is_inner: true,
                    reads_input: false,
                },
            );
            if let Some(reach) = reach {
                if reach.is_variable {
                    variables.insert(*position);
                }
                let scope = scopes.entry((*position, reach.scope.clone()));
                scope.or_default().push(reach);
                seen.push((*position, reach.seen.clone()));
            } else {
                routine.hides.push(*position);
            }
        }
        for ((position, scope), all) in scopes {
            let branches = all.iter().map(|reach| &*reach.branches);
            if scope.as_ref().is_some_and(Range::is_empty) {
                routine.hides.push(position);
            } else if is_certain(&branches.collect::<Vec<_>>(), self.budget) {
                let rest = all.iter().map(|reach| reach.rest).max().unwrap_or(0);
                let end = scope.as_ref().map_or(usize::MAX, |scope| scope.end);
                seen.push((position, rest..end));
                if scope.is_none()
                    && let Some(injection) = injections.get_mut(&position)
                {
                    injection.is_inner = false;
                }
            } else if scope.is_none() {
                // A conditional caller-scope declaration could outlive the call.
                routine.hides.push(position);
            }
        }
        // Sweep visibility intervals in source order; ranges for one name can overlap.
        seen.retain(|(_, range)| !range.is_empty());
        let starts = seen.iter().map(|(name, range)| (range.start, *name, true));
        let ends = seen.iter().map(|(name, range)| (range.end, *name, false));
        let mut edges = starts.chain(ends).collect::<Vec<_>>();
        edges.sort_unstable();
        let mut edges = edges.into_iter().peekable();
        let mut open: FxHashMap<u32, usize> = FxHashMap::default();
        for (at, position, is_value) in used {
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
            if let Some(injection) = injections.get_mut(position) {
                // In `var x = convert(x)` only the RHS consumes the caller's value.
                injection.reads_input |=
                    *is_value && variables.contains(position) && !open.contains_key(position);
            } else if open.len() < injections.len() {
                routine.blind.push(*position);
            }
        }
        routine.blind.sort_unstable();
        routine.blind.dedup();
        routine.hides.sort_unstable();
        routine.hides.dedup();
        routine.declares = injections
            .into_iter()
            .filter(|(position, _)| routine.hides.binary_search(position).is_err())
            .collect();
    }

    fn reach(&self, declared: Node<'_>, body: Node<'_>, whens: &mut Whens) -> Option<Reach> {
        let mut from = declared.end_byte();
        let mut is_variable = false;
        let mut scope = None;
        if declared.k() == Kind::Infix {
            let sign = self.child(declared, "operator")?;
            if sign.text(self.text) == "=>" {
                from = sign.end_byte();
                scope = Some(from..declared.end_byte());
            }
        } else if self.has_pragma(declared, "gensym") {
            // `gensym` names are private to the template.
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
                // A binding is not visible in its own initializer.
                Kind::Variable => {
                    is_variable = true;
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
                // Fields are not standalone bindings.
                Kind::Fields => Some(from..from),
                Kind::For if !is_code => Some(self.child(parent, "body")?.byte_range()),
                Kind::ExceptBranch if !is_code => {
                    Some(self.child(parent, "consequence")?.byte_range())
                }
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
            is_variable,
            seen: start..end.unwrap_or(last).min(last),
            scope,
            branches,
            rest: rest.unwrap_or(start),
        })
    }

    /// Search direct children only. Repeated field lookups must charge for skipped comments.
    fn child<'t>(&self, node: Node<'t>, name: &str) -> Option<Node<'t>> {
        let mut children = node.children().take_while(|_| self.budget.spend(1));
        children.find(|child| child.field_name() == Some(name))
    }
}
