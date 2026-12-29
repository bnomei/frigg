//! Finds out the types in a function body: variables, traits, methods.
//!
//! The code is known to compile, so nothing here reports type errors. What matters is to notice
//! when the known facts do not settle an answer: every question about a trait can end in "maybe",
//! and a method whose lookup passes a "maybe" stays open.

use std::sync::Arc;

use crate::ast::{ItemData, Name, PathId, SelfKind};
use crate::project::{DefId, Head, ModuleId, Primitive, Space};
use crate::types::{Args, Bound, Bounds, DefTypes, MAX_SIZE, Projection, Signature, Ty, View};

#[derive(Debug, Clone)]
enum Variable {
    Free,
    Integer,
    Float,
    Same(Ty),
}

/// Something that helps to find out types once more of them are known.
#[derive(Debug, Clone)]
struct Pending {
    fact: Fact,
    tries: u8,
    depth: u8,
}

#[derive(Debug, Clone)]
enum Fact {
    Implements(Ty, Bound),
    /// The variable stands for the projection.
    Equals(u32, Arc<Projection>),
}

struct Closure {
    parameters: Args,
    result: Ty,
}

pub(crate) struct Infer<'v, 'p> {
    pub view: &'v View<'p>,
    variables: Vec<Variable>,
    /// For each variable whether it stands for something that is not understood.
    doubted: Vec<bool>,
    /// Earlier values of variables and of `doubted`, to undo an attempt.
    log: Vec<(u32, Variable, bool)>,
    pending: Vec<Pending>,
    /// What the signature of the function promises about types.
    environment: Vec<(Ty, Bound)>,
    closures: Vec<Closure>,
    /// Traits that are in scope because the code is in an impl of them.
    traits_around: Vec<DefId>,
    has_foreign_around: bool,
    /// What was taken for true without being known.
    doubt: Doubt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Doubt {
    None,
    /// A condition on a trait from outside the repository.
    Condition,
    /// A type that is not understood.
    Type,
}

#[derive(Debug, Clone, Copy)]
struct Mark {
    doubt: Doubt,
    log: usize,
    pending: usize,
    variables: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Truth {
    No,
    Maybe,
    /// Everything holds apart from traits from outside the repository, which cannot be checked.
    /// That is enough where an impl is for one type: another impl with the same item would overlap.
    Likely,
    Yes,
}

/// Why a type implements a trait.
#[derive(Debug, Clone)]
pub(crate) enum Choice {
    /// An impl with its arguments, and whether all its conditions are known to hold.
    Impl(DefId, Args, bool),
    /// A bound on a type parameter or trait object.
    Bound(Bound),
    /// Built into the language or derived.
    Builtin,
    /// Not known, because the signatures of the standard library leave it out.
    Unchecked,
    Maybe,
    No,
}

/// A function or constant that belongs to a type.
#[derive(Debug, Clone)]
pub(crate) struct Associated {
    /// The item whose signature counts.
    pub item: DefId,
    /// The item that a reference leads to: the one of the impl if there is one. `None` if it is
    /// not known which impl is meant.
    pub target: Option<DefId>,
    /// Arguments of the trait or impl around `item`.
    pub arguments: Vec<Ty>,
}

#[derive(Debug, Clone)]
pub(crate) enum Lookup {
    Found(Associated),
    /// There can be something that is not known.
    Open,
    Absent,
}

const MAX_DEPTH: u8 = 7;
const MAX_TRIES: u8 = 12;
/// What it costs to look at a member that a name could mean.
const CANDIDATE_COST: usize = 16;

struct Candidate {
    member: DefId,
    source: Source,
}

enum Source {
    Impl(DefId),
    Bound(Ty, Bound),
    Trait(DefId),
}

impl<'v, 'p> Infer<'v, 'p> {
    pub(crate) fn new(view: &'v View<'p>, owner: Option<DefId>) -> Self {
        let (traits_around, has_foreign_around) = view.traits_around(owner);
        let mut infer = Self {
            view,
            variables: Vec::new(),
            log: Vec::new(),
            pending: Vec::new(),
            environment: Vec::new(),
            closures: Vec::new(),
            traits_around,
            has_foreign_around,
            doubt: Doubt::None,
            doubted: Vec::new(),
        };
        let mut around = owner;
        while let Some(def) = around {
            let types = view.types(def);
            view.spend(types.predicates.len());
            infer.environment.extend(types.predicates.iter().cloned());
            if view.is_trait(def) {
                let arguments = (1..types.parameters).map(Ty::Parameter).collect();
                infer.environment.push((
                    Ty::Parameter(0),
                    Bound {
                        arguments,
                        ..Bound::plain(def)
                    },
                ));
            }
            around = view.def(def).container;
        }
        let mut at = 0;
        while at < infer.environment.len() && at < 200 {
            let (own, bound) = infer.environment[at].clone();
            for required in infer.required_by(&own, &bound) {
                if !view.spend(infer.environment.len()) {
                    return infer;
                }
                if !infer.environment.contains(&required) {
                    infer.environment.push(required);
                }
            }
            at += 1;
        }
        infer
    }

    /// What follows from `own: bound`.
    fn required_by(&self, own: &Ty, bound: &Bound) -> Vec<(Ty, Bound)> {
        let Some(implemented) = bound.implemented else {
            return Vec::new();
        };
        let types = self.view.types(implemented);
        if !self.view.spend(types.predicates.len()) {
            return Vec::new();
        }
        let mut arguments = vec![own.clone()];
        arguments.extend(bound.arguments.iter().cloned());
        types
            .predicates
            .iter()
            .map(|(ty, required)| {
                let mut required = required.substitute(&arguments);
                // `trait A: Iterator` with `A<Item = u8>` says what the item of the iterator is.
                if ty == &Ty::Parameter(0) && !bound.bindings.is_empty() {
                    let mut bindings = required.bindings.to_vec();
                    bindings.extend(bound.bindings.iter().cloned());
                    required.bindings = bindings.into();
                }
                (ty.substitute(&arguments), required)
            })
            .collect()
    }

    // Variables

    fn add_variable(&mut self, variable: Variable) -> Ty {
        self.variables.push(variable);
        self.doubted.push(false);
        Ty::Var(self.variables.len() as u32 - 1)
    }

    pub(crate) fn fresh(&mut self) -> Ty {
        self.add_variable(Variable::Free)
    }

    pub(crate) fn fresh_integer(&mut self) -> Ty {
        self.add_variable(Variable::Integer)
    }

    pub(crate) fn fresh_float(&mut self) -> Ty {
        self.add_variable(Variable::Float)
    }

    fn fresh_list(&mut self, count: usize) -> Vec<Ty> {
        (0..count).map(|_| self.fresh()).collect()
    }

    fn mark(&self) -> Mark {
        Mark {
            doubt: self.doubt,
            log: self.log.len(),
            pending: self.pending.len(),
            variables: self.variables.len(),
        }
    }

    fn undo(&mut self, mark: Mark) {
        for (variable, old, was_doubted) in self.log.drain(mark.log..).rev() {
            self.variables[variable as usize] = old;
            self.doubted[variable as usize] = was_doubted;
        }
        self.doubt = mark.doubt;
        self.pending.truncate(mark.pending);
        self.variables.truncate(mark.variables);
        self.doubted.truncate(mark.variables);
    }

    /// The type without a variable at its outside, if that is known.
    pub(crate) fn shallow(&self, ty: &Ty) -> Ty {
        let mut ty = ty;
        let mut passed = 0;
        while let Ty::Var(number) = ty {
            match &self.variables[*number as usize] {
                Variable::Same(other) => ty = other,
                _ => break,
            }
            passed += 1;
        }
        self.view.spend(passed / 16);
        ty.clone()
    }

    /// The type with everything that is known by now.
    pub(crate) fn resolve(&self, ty: &Ty) -> Ty {
        // Variables can stand for types with variables, so a small type can be a very large one.
        let mut left = MAX_SIZE;
        let mut parts = 0;
        let resolved = self.resolve_within(ty, &mut left, &mut parts);
        // Every part is looked at, also in a type without variables.
        self.view.spend(1 + MAX_SIZE - left + parts);
        if left == 0 { Ty::Unknown } else { resolved }
    }

    fn resolve_within(&self, ty: &Ty, left: &mut usize, parts: &mut usize) -> Ty {
        let change = &mut |ty: &Ty| {
            *parts += 1;
            match ty {
                Ty::Var(_) => match self.shallow(ty) {
                    Ty::Var(_) => None,
                    _ if *left == 0 => Some(Ty::Unknown),
                    known => {
                        *left -= 1;
                        Some(self.resolve_within(&known, left, parts))
                    }
                },
                _ => None,
            }
        };
        ty.change(change).unwrap_or_else(|| ty.clone())
    }

    fn has_variables(&self, ty: &Ty) -> bool {
        let mut left = MAX_SIZE;
        let mut parts = 0;
        let found = self.has_variables_within(ty, &mut left, &mut parts);
        self.view.spend(1 + MAX_SIZE - left + parts);
        found
    }

    /// Whether there is a variable in a type of which nothing is known.
    fn has_free(&self, ty: &Ty) -> bool {
        self.resolve(ty).any(&mut |part| {
            matches!(part, Ty::Var(variable)
                if matches!(self.variables[*variable as usize], Variable::Free))
        })
    }

    fn has_variables_within(&self, ty: &Ty, left: &mut usize, parts: &mut usize) -> bool {
        ty.any(&mut |ty| {
            *parts += 1;
            match ty {
                Ty::Var(_) => match self.shallow(ty) {
                    Ty::Var(_) => true,
                    _ if *left == 0 => true,
                    known => {
                        *left -= 1;
                        self.has_variables_within(&known, left, parts)
                    }
                },
                _ => false,
            }
        })
    }

    fn set(&mut self, variable: u32, value: Variable) {
        let old = std::mem::replace(&mut self.variables[variable as usize], value);
        self.log.push((variable, old, self.is_doubted(variable)));
    }

    fn is_doubted(&self, variable: u32) -> bool {
        self.doubted[variable as usize]
    }

    fn set_doubted(&mut self, variable: u32, is_doubted: bool) {
        let old = std::mem::replace(&mut self.doubted[variable as usize], is_doubted);
        if old != is_doubted {
            let value = self.variables[variable as usize].clone();
            self.log.push((variable, value, old));
        }
    }

    fn bind(&mut self, variable: u32, ty: &Ty) -> bool {
        let fits = match (&self.variables[variable as usize], ty) {
            (_, Ty::Never) => return true,
            (Variable::Free, _) => true,
            (Variable::Integer, Ty::Primitive(primitive)) => primitive.is_integer(),
            (Variable::Float, Ty::Primitive(primitive)) => primitive.is_float(),
            _ => false,
        };
        if !fits {
            return false;
        }
        let resolved = self.resolve(ty);
        if resolved.any(&mut |part| *part == Ty::Var(variable)) {
            return false;
        }
        if self.is_doubted(variable) {
            self.doubt = Doubt::Type;
        }
        self.set(variable, Variable::Same(resolved));
        true
    }

    /// Makes two types equal where they are not known. Returns whether they can be equal.
    pub(crate) fn unify(&mut self, left: &Ty, right: &Ty) -> bool {
        self.unify_within(left, right, &mut { 2 * MAX_SIZE })
    }

    /// `budget` is how many parts can still be compared. What is not compared could be equal.
    fn unify_within(&mut self, left: &Ty, right: &Ty, budget: &mut usize) -> bool {
        if *budget == 0 || !self.view.spend(1) {
            self.doubt = Doubt::Type;
            return true;
        }
        *budget -= 1;
        let (left, right) = (self.shallow(left), self.shallow(right));
        match (&left, &right) {
            // A type from outside cannot be one that the repository declares.
            (Ty::External, Ty::Adt(def, _)) | (Ty::Adt(def, _), Ty::External) => {
                self.view.is_std(*def)
            }
            (Ty::Unknown, Ty::Var(variable)) | (Ty::Var(variable), Ty::Unknown) => {
                self.set_doubted(*variable, true);
                true
            }
            (Ty::Unknown, _) | (_, Ty::Unknown) => {
                self.doubt = Doubt::Type;
                true
            }
            (Ty::External, _) | (_, Ty::External) => true,
            (Ty::Var(one), Ty::Var(other)) => {
                if one == other {
                    return true;
                }
                if self.is_doubted(*one) || self.is_doubted(*other) {
                    self.set_doubted(*one, true);
                    self.set_doubted(*other, true);
                }
                let kinds = (
                    &self.variables[*one as usize],
                    &self.variables[*other as usize],
                );
                // The elements of an array all lead to one variable, not each to the next.
                match kinds {
                    (Variable::Free, _)
                    | (Variable::Integer, Variable::Integer)
                    | (Variable::Float, Variable::Float) => self.set(*one, Variable::Same(right)),
                    (_, Variable::Free) => self.set(*other, Variable::Same(left)),
                    _ => return false,
                }
                true
            }
            (Ty::Var(variable), other) | (other, Ty::Var(variable)) => self.bind(*variable, other),
            (Ty::Never, Ty::Never) => true,
            (Ty::Primitive(one), Ty::Primitive(other)) => one == other,
            (Ty::Adt(one, own), Ty::Adt(other, others)) => {
                one == other && self.unify_all(own, others, budget)
            }
            (Ty::Ref(one, own), Ty::Ref(other, others))
            | (Ty::Pointer(one, own), Ty::Pointer(other, others)) => {
                one == other && self.unify_within(own, others, budget)
            }
            (Ty::Array(_, Some(one)), Ty::Array(_, Some(other))) if one != other => false,
            (Ty::Array(own, one), Ty::Array(others, other)) => {
                if one.is_some() != other.is_some() {
                    self.doubt = Doubt::Type;
                }
                self.unify_within(own, others, budget)
            }
            (Ty::Slice(own), Ty::Slice(others)) => self.unify_within(own, others, budget),
            (Ty::Tuple(own), Ty::Tuple(others)) | (Ty::Function(own), Ty::Function(others)) => {
                own.len() == others.len() && self.unify_all(own, others, budget)
            }
            (Ty::Dyn(own), Ty::Dyn(others)) | (Ty::Impl(own), Ty::Impl(others)) => {
                match (own.first(), others.first()) {
                    (Some(one), Some(other)) => {
                        one.implemented == other.implemented
                            && self.unify_all(&one.arguments, &other.arguments, budget)
                    }
                    _ => false,
                }
            }
            (Ty::Parameter(one), Ty::Parameter(other)) => one == other,
            (Ty::Closure(one), Ty::Closure(other)) => one == other,
            (Ty::Projection(one), Ty::Projection(other)) => {
                one.name == other.name
                    && one.through == other.through
                    && self.unify_within(&one.own, &other.own, budget)
            }
            _ => false,
        }
    }

    fn unify_all(&mut self, one: &Args, other: &Args, budget: &mut usize) -> bool {
        let pairs = one.iter().zip(other.iter());
        pairs.fold(true, |fits, (one, other)| {
            self.unify_within(one, other, budget) && fits
        })
    }

    /// Like [`Self::unify`], but changes nothing if the types differ.
    pub(crate) fn try_unify(&mut self, left: &Ty, right: &Ty) -> bool {
        let mark = self.mark();
        let fits = self.unify(left, right);
        if !fits {
            self.undo(mark);
        }
        fits
    }

    // Traits

    fn is_callable_trait(&self, id: DefId) -> bool {
        let lang = &self.view.lang;
        let id = Some(id);
        id == lang.fn_once || id == lang.fn_mut || id == lang.fn_shared
    }

    fn is_async_callable_trait(&self, id: DefId) -> bool {
        let lang = &self.view.lang;
        let id = Some(id);
        id == lang.async_fn || id == lang.async_fn_mut || id == lang.async_fn_once
    }

    /// Traits that a type parameter, trait object or associated type is declared to implement.
    pub(crate) fn declared_bounds(&self, ty: &Ty) -> Vec<Bound> {
        let mut bounds = Vec::<Bound>::new();
        let resolved = self.resolve(ty);
        self.view.spend(self.environment.len());
        for (own, bound) in &self.environment {
            if *own == resolved {
                bounds.push(bound.clone());
            }
        }
        let written: Bounds = match &resolved {
            Ty::Dyn(written) | Ty::Impl(written) => written.clone(),
            Ty::Projection(projection) => self.bounds_of_projection(projection),
            _ => return bounds,
        };
        let mut found = written.to_vec();
        let mut at = 0;
        while at < found.len() && at < 40 {
            for (own, required) in self.required_by(&resolved, &found[at].clone()) {
                if own == resolved && !found.contains(&required) {
                    found.push(required);
                }
            }
            at += 1;
        }
        bounds.extend(found);
        bounds
    }

    fn has_declared_bounds(&self, ty: &Ty) -> bool {
        if matches!(
            ty,
            Ty::Parameter(_) | Ty::Projection(_) | Ty::Dyn(_) | Ty::Impl(_)
        ) {
            return true;
        }
        // `where &'a T: Read`.
        let written = self.environment.iter().map(|(own, _)| own);
        let mut written =
            written.filter(|own| !matches!(own, Ty::Parameter(_) | Ty::Projection(_)));
        written.any(|own| *own == self.resolve(ty))
    }

    fn bounds_of_projection(&self, projection: &Projection) -> Bounds {
        let member = self
            .view
            .member(projection.through, projection.name, Space::Types);
        let Some(member) = member else {
            return Bounds::default();
        };
        let Signature::Associated(bounds) = &self.view.types(member).signature else {
            return Bounds::default();
        };
        let mut arguments = vec![projection.own.clone()];
        arguments.extend(projection.arguments.iter().cloned());
        bounds
            .iter()
            .map(|bound| bound.substitute(&arguments))
            .collect()
    }

    /// Finds out whether and why a type implements a trait. When there is one answer, what follows
    /// from it for the variables is applied.
    pub(crate) fn choose(
        &mut self,
        own: &Ty,
        wanted: DefId,
        arguments: &[Ty],
        depth: u8,
    ) -> Choice {
        let lang = &self.view.lang;
        let is = |item: Option<DefId>| item == Some(wanted);
        if is(lang.sized) || is(lang.send) || is(lang.sync) || is(lang.unpin) {
            return Choice::Builtin;
        }
        if depth > MAX_DEPTH || !self.view.spend(1) {
            return Choice::Maybe;
        }
        let own = self.shallow(own);
        let mut heads = vec![None];
        match &own {
            Ty::Var(variable) => match self.variables[*variable as usize] {
                Variable::Integer => {
                    let integers = (0..12).map(|number| Some(Head::Primitive(Primitive(number))));
                    heads.extend(integers);
                }
                Variable::Float => {
                    heads.push(Some(Head::Primitive(Primitive::F32)));
                    heads.push(Some(Head::Primitive(Primitive::F64)));
                }
                _ => return Choice::Maybe,
            },
            Ty::Unknown | Ty::External => return Choice::Maybe,
            Ty::Closure(_) | Ty::Function(_)
                if self.is_callable_trait(wanted) || self.is_async_callable_trait(wanted) =>
            {
                return Choice::Builtin;
            }
            Ty::Closure(_) | Ty::Function(_) | Ty::Never | Ty::Tuple(_)
                if is(lang.clone) || is(lang.copy) =>
            {
                return Choice::Builtin;
            }
            Ty::Adt(def, parts) if self.view.derives(*def, wanted) => {
                // What is derived compares a type with itself. It can be written for others.
                let written = self.view.trait_impls(wanted, own.head());
                if !written.is_empty() && !arguments.is_empty() {
                    let mark = self.mark();
                    let is_derived = arguments.iter().all(|other| self.unify(other, &own));
                    self.undo(mark);
                    let choice = self.choose_impl(&own, wanted, arguments, &[own.head()], depth);
                    match choice {
                        Choice::No if is_derived => {}
                        _ if is_derived => return Choice::Maybe,
                        choice => return choice,
                    }
                }
                for part in parts.iter() {
                    let mark = self.mark();
                    let choice = self.choose(part, wanted, &[], depth + 1);
                    self.undo(mark);
                    if matches!(choice, Choice::No) {
                        return Choice::No;
                    }
                }
                return Choice::Builtin;
            }
            _ if self.has_declared_bounds(&own) => {
                let mut is_foreign = false;
                let mut found = Vec::<Bound>::new();
                for bound in self.declared_bounds(&own) {
                    if bound.implemented != Some(wanted) {
                        is_foreign |= bound.implemented.is_none();
                        continue;
                    }
                    let mark = self.mark();
                    let mut pairs = bound.arguments.iter().zip(arguments);
                    let fits = pairs.all(|(one, other)| self.unify(one, other));
                    self.undo(mark);
                    if fits && !found.contains(&bound) {
                        found.push(bound);
                    }
                }
                match found.as_slice() {
                    [] if is_foreign => return Choice::Maybe,
                    [] => {}
                    [first, others @ ..] => {
                        let is_same = |other: &Bound| other.arguments == first.arguments;
                        if !others.iter().all(is_same) {
                            return Choice::Maybe;
                        }
                        for (one, other) in first.arguments.iter().zip(arguments) {
                            self.unify(one, other);
                        }
                        // The one that says most about associated types.
                        let best = found.iter().max_by_key(|bound| bound.bindings.len());
                        return Choice::Bound(best.unwrap_or(first).clone());
                    }
                }
                heads.extend(own.head().map(Some));
            }
            _ => heads.extend(own.head().map(Some)),
        }
        let choice = self.choose_impl(&own, wanted, arguments, &heads, depth);
        let derives_more = matches!(own, Ty::Adt(def, _) if self.view.derives_more(def));
        let is_left_out = self.is_left_out(&own, wanted);
        // `#[from]` of `thiserror` writes impls next to those in the code.
        let is_conversion = [lang.from, lang.try_from, lang.as_ref].contains(&Some(wanted));
        match choice {
            // It is the only one that is known, but nothing says that it is the one that fits.
            Choice::Impl(id, ..)
                if (is_left_out || derives_more && is_conversion)
                    && (self.has_unknown_header(id)
                        || arguments.iter().any(|ty| match self.shallow(ty) {
                            Ty::Unknown => true,
                            Ty::Var(variable) => self.is_doubted(variable),
                            _ => false,
                        })) =>
            {
                Choice::Maybe
            }
            Choice::No if derives_more => Choice::Maybe,
            Choice::No if is_left_out => Choice::Unchecked,
            choice => choice,
        }
    }

    /// Whether a part of what an impl is for is not known, so that it can be anything.
    fn has_unknown_header(&self, id: DefId) -> bool {
        let is_unknown = |ty: &Ty| ty.any(&mut |ty| matches!(ty, Ty::Unknown | Ty::External));
        match &self.view.types(id).signature {
            Signature::Impl { own, implemented } => {
                let mut bounds = implemented.iter().flat_map(|bound| bound.arguments.iter());
                is_unknown(own) || bounds.any(is_unknown)
            }
            _ => true,
        }
    }

    /// Whether the signatures of the standard library leave out impls of this trait.
    fn is_left_out(&self, own: &Ty, wanted: DefId) -> bool {
        let is_own = matches!(own, Ty::Adt(def, _) if !self.view.is_std(*def));
        if is_own || !self.view.is_std(wanted) {
            return false;
        }
        match self.view.names.text(self.view.item(wanted).name) {
            // Those between primitive types.
            "From" | "TryFrom" => matches!(own, Ty::Primitive(_)),
            "Copy" | "Eq" | "PartialEq" | "Hash" | "Debug" | "UnwindSafe" | "RefUnwindSafe"
            | "UpperHex" | "LowerHex" | "UpperExp" | "LowerExp" | "Octal" | "Binary"
            | "Pointer" | "Drop" | "FusedIterator" | "Sum" | "Product" | "Add" | "Sub" | "Mul"
            | "Div" | "Rem" | "Not" | "Neg" | "BitAnd" | "BitOr" | "BitXor" | "Shl" | "Shr" => true,
            _ => false,
        }
    }

    fn choose_impl(
        &mut self,
        own: &Ty,
        wanted: DefId,
        arguments: &[Ty],
        heads: &[Option<Head>],
        depth: u8,
    ) -> Choice {
        let mut sure = None;
        let mut possible = None;
        let mut is_likely = false;
        let mut count = 0;
        for head in heads {
            for id in self.view.trait_impls(wanted, *head) {
                // Also for the many that `cfg` can remove.
                self.view.spend(1);
                if !self.view.keeps(self.view.def(*id).removal) {
                    continue;
                }
                let mark = self.mark();
                let (truth, _) = self.try_impl(*id, own, arguments, depth);
                self.undo(mark);
                match truth {
                    Truth::No => continue,
                    Truth::Likely if head.is_some() => {
                        is_likely = true;
                        sure = Some(*id);
                    }
                    Truth::Maybe | Truth::Likely => possible = Some(*id),
                    Truth::Yes => sure = Some(*id),
                }
                count += 1;
                if count > 1 {
                    return Choice::Maybe;
                }
            }
        }
        let Some(id) = sure.or(possible) else {
            return Choice::No;
        };
        let (_, own_arguments) = self.try_impl(id, own, arguments, depth);
        if is_likely {
            self.doubt = self.doubt.max(Doubt::Condition);
        }
        Choice::Impl(id, own_arguments, sure.is_some())
    }

    /// Searches once more among everything that `cfg` removes if nothing else fits. The code
    /// compiles for somebody, so then it is for other conditions than the ones assumed here.
    pub(crate) fn or_removed<T>(
        &mut self,
        search: impl Fn(&mut Self) -> T,
        is_nothing: impl Fn(&T) -> bool,
    ) -> T {
        let outer = self.view.replace_skipped(false);
        let mut found = search(self);
        let has_skipped = self.view.replace_skipped(false);
        if is_nothing(&found) && has_skipped {
            self.view.allow_removed(true);
            found = search(self);
            self.view.allow_removed(false);
        }
        self.view.replace_skipped(outer || has_skipped);
        found
    }

    fn choose_any(&mut self, own: &Ty, wanted: DefId, arguments: &[Ty], depth: u8) -> Choice {
        self.or_removed(
            |infer| infer.choose(own, wanted, arguments, depth),
            |choice| matches!(choice, Choice::No),
        )
    }

    fn try_impl(&mut self, id: DefId, own: &Ty, wanted: &[Ty], depth: u8) -> (Truth, Args) {
        let types = self.view.types(id);
        self.view.spend(1 + types.parameters as usize);
        let arguments: Args = self.fresh_list(types.parameters as usize).into();
        let Signature::Impl {
            own: implementing,
            implemented: Some(bound),
        } = &types.signature
        else {
            return (Truth::No, arguments);
        };
        let implementing = self.instantiate(implementing, &arguments, depth);
        if !self.unify(&implementing, own) {
            return (Truth::No, arguments);
        }
        for (written, wanted) in bound.arguments.iter().zip(wanted) {
            let written = self.instantiate(written, &arguments, depth);
            if !self.unify(&written, wanted) {
                return (Truth::No, arguments);
            }
        }
        (self.conditions_hold(types, &arguments, depth), arguments)
    }

    fn conditions_hold(&mut self, types: &DefTypes, arguments: &[Ty], depth: u8) -> Truth {
        let mut truth = Truth::Yes;
        for (ty, bound) in &types.predicates {
            let ty = self.instantiate(ty, arguments, depth + 1);
            let bound = bound.substitute(arguments);
            truth = truth.min(self.holds(&ty, &bound, depth + 1));
            if truth == Truth::No {
                break;
            }
        }
        truth
    }

    fn holds(&mut self, own: &Ty, bound: &Bound, depth: u8) -> Truth {
        let Some(wanted) = bound.implemented else {
            return Truth::Likely;
        };
        let bound = bound.map(&mut |ty| match ty {
            Ty::Projection(projection) => Some(self.project(projection, depth)),
            _ => None,
        });
        let choice = self.choose(own, wanted, &bound.arguments, depth);
        let truth = match choice {
            Choice::No => return Truth::No,
            Choice::Maybe => return Truth::Maybe,
            Choice::Unchecked => return Truth::Likely,
            Choice::Impl(_, _, is_sure) => {
                if is_sure {
                    Truth::Yes
                } else {
                    Truth::Maybe
                }
            }
            Choice::Bound(_) => Truth::Yes,
            Choice::Builtin => {
                if self.is_callable_trait(wanted) {
                    return match self.unify_call(own, &bound) {
                        true => Truth::Yes,
                        false => Truth::No,
                    };
                }
                Truth::Yes
            }
        };
        let mut truth = truth;
        for (name, expected) in bound.bindings.iter() {
            let found = self.bound_type(own, wanted, &bound.arguments, *name, depth);
            match expected {
                // `Item: Clone` in the place of `Item = Type`.
                Ty::Impl(bounds) => {
                    for bound in bounds.iter() {
                        truth = truth.min(self.holds(&found, bound, depth + 1));
                    }
                }
                _ if self.unify(&found, expected) => {}
                _ => truth = Truth::No,
            }
            if truth == Truth::No {
                break;
            }
        }
        truth
    }

    /// The associated type `name` of a type that implements `wanted`. The trait can have it from
    /// one that it requires, as `DerefMut` has `Target`.
    fn bound_type(
        &mut self,
        own: &Ty,
        wanted: DefId,
        arguments: &Args,
        name: Name,
        depth: u8,
    ) -> Ty {
        let member = self.view.member_of_trait(wanted, name, Space::Types);
        let through = member.and_then(|member| self.view.def(member).container);
        let through = through.unwrap_or(wanted);
        let arguments = if through == wanted {
            arguments.clone()
        } else {
            let count = self.view.item(through).generics.parameters.len();
            vec![Ty::Unknown; count].into()
        };
        let projection = Projection {
            own: own.clone(),
            through,
            arguments,
            name,
        };
        self.project(&projection, depth)
    }

    /// Applies `own: Fn(A) -> B` for a type that can be called.
    fn unify_call(&mut self, own: &Ty, bound: &Bound) -> bool {
        let Some((parameters, result)) = self.callable(own) else {
            return true;
        };
        let mut fits = true;
        if let Some(expected) = bound.arguments.first() {
            fits &= self.unify(&Ty::Tuple(parameters), expected);
        }
        for (name, expected) in bound.bindings.iter() {
            if *name == Name::OUTPUT {
                fits &= self.try_unify(&result, expected)
                    || matches!(self.shallow(&result), Ty::Never)
                    // The result of a closure can still be coerced.
                    || matches!(self.shallow(own), Ty::Closure(_));
            }
        }
        fits
    }

    // Associated types

    pub(crate) fn instantiate(&mut self, ty: &Ty, arguments: &[Ty], depth: u8) -> Ty {
        self.normalize(&ty.substitute(arguments), depth)
    }

    /// Replaces associated types by what they stand for.
    pub(crate) fn normalize(&mut self, ty: &Ty, depth: u8) -> Ty {
        let change = &mut |ty: &Ty| {
            self.view.spend(1);
            match ty {
                Ty::Projection(projection) => Some(self.project(projection, depth)),
                _ => None,
            }
        };
        ty.change(change).unwrap_or_else(|| ty.clone())
    }

    fn project(&mut self, projection: &Projection, depth: u8) -> Ty {
        let own = self.normalize(&projection.own, depth);
        let own = self.shallow(&own);
        let arguments = projection.arguments.iter();
        let arguments = arguments
            .map(|ty| self.normalize(ty, depth))
            .collect::<Args>();
        let normal = Projection {
            own,
            arguments,
            ..*projection
        };
        let through = projection.through;
        match normal.own {
            Ty::Unknown | Ty::External | Ty::Never => return Ty::Unknown,
            Ty::Var(variable) if matches!(self.variables[variable as usize], Variable::Free) => {
                return self.wait_for(normal, depth);
            }
            _ => {}
        }
        if projection.name == Name::OUTPUT && self.is_callable_trait(through) {
            return match self.callable(&normal.own) {
                Some((_, result)) => result,
                None => Ty::Unknown,
            };
        }
        match self.choose_any(&normal.own, through, &normal.arguments, depth + 1) {
            Choice::Impl(id, arguments, _) => {
                let Some(member) = self.view.member(id, projection.name, Space::Types) else {
                    return Ty::Unknown;
                };
                match &self.view.types(member).signature {
                    Signature::Value(value) => self.instantiate(value, &arguments, depth + 1),
                    _ => Ty::Unknown,
                }
            }
            Choice::Bound(bound) => {
                let mut bindings = bound.bindings.iter();
                match bindings.find(|(name, _)| *name == projection.name) {
                    Some((_, ty)) if depth < MAX_DEPTH => {
                        let ty = ty.clone();
                        // `T: Iterator<Item = T::Item>` leads nowhere.
                        if matches!(&ty, Ty::Projection(other) if other.name == projection.name
                            && other.own == projection.own)
                        {
                            return ty;
                        }
                        self.normalize(&ty, depth + 1)
                    }
                    _ => self.equal_projection(normal, depth),
                }
            }
            Choice::Builtin | Choice::Unchecked | Choice::No => Ty::Unknown,
            Choice::Maybe => {
                if self.has_variables(&normal.own)
                    || normal.arguments.iter().any(|ty| self.has_variables(ty))
                {
                    self.wait_for(normal, depth)
                } else {
                    Ty::Unknown
                }
            }
        }
    }

    /// A projection that only the signature of the function says something about.
    fn equal_projection(&self, projection: Projection, _depth: u8) -> Ty {
        let resolved = Projection {
            own: self.resolve(&projection.own),
            ..projection
        };
        Ty::project(resolved)
    }

    fn wait_for(&mut self, projection: Projection, depth: u8) -> Ty {
        let ty = self.fresh();
        if let Ty::Var(variable) = ty {
            self.set_doubted(variable, true);
            self.pending.push(Pending {
                fact: Fact::Equals(variable, Arc::new(projection)),
                tries: 0,
                depth,
            });
        }
        ty
    }

    /// Remembers that a type implements a trait, if that can tell something about variables.
    pub(crate) fn expect_bound(&mut self, own: Ty, bound: Bound, depth: u8) {
        if bound.implemented.is_none() || depth > MAX_DEPTH {
            return;
        }
        let is_open = self.has_variables(&own)
            || bound.arguments.iter().any(|ty| self.has_variables(ty))
            || bound.bindings.iter().any(|(_, ty)| self.has_variables(ty));
        if is_open {
            self.pending.push(Pending {
                fact: Fact::Implements(own, bound),
                tries: 0,
                depth,
            });
        }
    }

    /// Uses the pending facts whose types are known by now.
    pub(crate) fn settle(&mut self) {
        for _ in 0..6 {
            if !self.view.spend(self.pending.len()) {
                self.pending.clear();
                return;
            }
            let before = (self.log.len(), self.pending.len());
            let pending = std::mem::take(&mut self.pending);
            for mut each in pending {
                let is_done = match &each.fact {
                    Fact::Implements(own, bound) => self.apply_bound(own, bound, each.depth),
                    Fact::Equals(variable, projection) => {
                        let is_free = matches!(self.shallow(&projection.own), Ty::Var(variable)
                            if matches!(self.variables[variable as usize], Variable::Free));
                        if is_free {
                            false
                        } else {
                            let waiting = self.pending.len();
                            let found = self.project(projection, each.depth);
                            self.set_doubted(*variable, false);
                            self.unify(&Ty::Var(*variable), &found);
                            // The same question was asked again, so nothing is new.
                            if self.pending.len() > waiting && each.tries < MAX_TRIES {
                                for new in &mut self.pending[waiting..] {
                                    new.tries = each.tries + 1;
                                }
                            }
                            true
                        }
                    }
                };
                each.tries = each.tries.saturating_add(1);
                if !is_done && each.tries < MAX_TRIES || !is_done && self.is_waiting(&each.fact) {
                    self.pending.push(each);
                }
            }
            let mut pending = std::mem::take(&mut self.pending);
            pending.retain(|each| each.tries < MAX_TRIES || self.is_waiting(&each.fact));
            self.pending = pending;
            if (self.log.len(), self.pending.len()) == before {
                break;
            }
        }
    }

    /// Whether the type that a fact is about is not known at all.
    fn is_waiting(&self, fact: &Fact) -> bool {
        let own = match fact {
            Fact::Implements(own, _) => own,
            Fact::Equals(_, projection) => &projection.own,
        };
        matches!(self.shallow(own), Ty::Var(_))
    }

    /// Returns whether there is nothing more to learn.
    fn apply_bound(&mut self, own: &Ty, bound: &Bound, depth: u8) -> bool {
        let own = self.shallow(own);
        match own {
            Ty::Var(_) => return false,
            Ty::Unknown | Ty::External | Ty::Never => return true,
            _ => {}
        }
        let Some(wanted) = bound.implemented else {
            return true;
        };
        if self.is_callable_trait(wanted) {
            self.unify_call(&own, bound);
            return true;
        }
        if self.is_async_callable_trait(wanted) {
            if let Some((parameters, _)) = self.callable(&own)
                && let Some(expected) = bound.arguments.first()
            {
                self.unify(&Ty::Tuple(parameters), expected);
            }
            return true;
        }
        match self.choose_any(&own, wanted, &bound.arguments, depth) {
            Choice::Impl(id, arguments, _) => {
                let types = self.view.types(id);
                for (ty, required) in &types.predicates {
                    let ty = self.instantiate(ty, &arguments, depth + 1);
                    let required = self.instantiate_bound(required, &arguments, depth + 1);
                    self.expect_bound(ty, required, depth + 1);
                }
            }
            Choice::Bound(_) | Choice::Builtin => {}
            Choice::Unchecked | Choice::No => return true,
            Choice::Maybe => return false,
        }
        for (name, expected) in bound.bindings.iter() {
            let found = self.bound_type(&own, wanted, &bound.arguments, *name, depth);
            match expected {
                Ty::Impl(bounds) => {
                    for bound in bounds.iter() {
                        self.expect_bound(found.clone(), bound.clone(), depth + 1);
                    }
                }
                _ => drop(self.try_unify(&found, expected)),
            }
        }
        true
    }

    pub(crate) fn instantiate_bound(
        &mut self,
        bound: &Bound,
        arguments: &[Ty],
        depth: u8,
    ) -> Bound {
        let bound = bound.substitute(arguments);
        bound.map(&mut |ty| match ty {
            Ty::Projection(projection) => Some(self.project(projection, depth)),
            _ => None,
        })
    }

    // Calls

    pub(crate) fn add_closure(&mut self, parameters: Vec<Ty>, result: Ty) -> Ty {
        self.closures.push(Closure {
            parameters: parameters.into(),
            result,
        });
        Ty::Closure(self.closures.len() as u32 - 1)
    }

    /// Parameters and result of a type that can be called.
    pub(crate) fn callable(&mut self, ty: &Ty) -> Option<(Args, Ty)> {
        let mut ty = self.shallow(ty);
        for _ in 0..6 {
            match &ty {
                Ty::Function(parts) => {
                    let (result, parameters) = parts.split_last()?;
                    return Some((parameters.into(), result.clone()));
                }
                Ty::Closure(number) => {
                    let closure = &self.closures[*number as usize];
                    return Some((closure.parameters.clone(), closure.result.clone()));
                }
                Ty::Var(variable) => {
                    let wanted = Ty::Var(*variable);
                    self.view.spend(self.pending.len());
                    let bounds = self.pending.iter().filter_map(|each| match &each.fact {
                        Fact::Implements(own, bound) if self.shallow(own) == wanted => {
                            Some(bound.clone())
                        }
                        _ => None,
                    });
                    let bounds = bounds.collect::<Vec<_>>();
                    return self.call_from_bounds(&bounds);
                }
                Ty::Parameter(_) | Ty::Projection(_) | Ty::Dyn(_) | Ty::Impl(_) => {
                    let bounds = self.declared_bounds(&ty);
                    if let Some(found) = self.call_from_bounds(&bounds) {
                        return Some(found);
                    }
                }
                _ => {}
            }
            match self.deref(&ty) {
                Step::Next(next) => ty = self.shallow(&next),
                _ => return None,
            }
        }
        None
    }

    fn call_from_bounds(&mut self, bounds: &[Bound]) -> Option<(Args, Ty)> {
        for bound in bounds {
            let Some(implemented) = bound.implemented else {
                continue;
            };
            let is_async = self.is_async_callable_trait(implemented);
            if !is_async && !self.is_callable_trait(implemented) {
                continue;
            }
            let Some(Ty::Tuple(parameters)) = bound.arguments.first().map(|ty| self.shallow(ty))
            else {
                continue;
            };
            let parameters = parameters.iter().map(|ty| self.normalize(ty, 1)).collect();
            let mut bindings = bound.bindings.iter();
            let result = bindings.find(|(name, _)| *name == Name::OUTPUT);
            let result = result.map_or(Ty::Unknown, |(_, result)| result.clone());
            let result = if is_async {
                self.future_of(result)
            } else {
                self.normalize(&result, 1)
            };
            return Some((parameters, result));
        }
        None
    }

    /// `impl Future<Output = result>`.
    pub(crate) fn future_of(&self, result: Ty) -> Ty {
        match self.view.lang.future {
            Some(future) => Ty::Impl(
                vec![Bound {
                    bindings: Arc::from([(Name::OUTPUT, result)]),
                    ..Bound::plain(future)
                }]
                .into(),
            ),
            None => Ty::Unknown,
        }
    }

    /// Parameters and result of a function whose container has these arguments. `own` are the
    /// arguments of the function itself, if the code writes them.
    pub(crate) fn call(&mut self, id: DefId, mut arguments: Vec<Ty>, own: &[Ty]) -> Ty {
        let types = self.view.types(id);
        if !self.view.spend(4 * types.parameters as usize) {
            return Ty::Unknown;
        }
        arguments.extend(own.iter().cloned());
        while arguments.len() < types.parameters as usize {
            arguments.push(self.fresh());
        }
        if let Some(container) = self.view.def(id).container {
            let around = self.view.types(container);
            self.expect_all(around, &arguments);
            if self.view.is_trait(container) {
                let count = around.parameters as usize;
                let bound = Bound {
                    arguments: arguments[1.min(count)..count].into(),
                    ..Bound::plain(container)
                };
                self.expect_bound(arguments[0].clone(), bound, 0);
            }
        }
        self.expect_all(types, &arguments);
        match &types.signature {
            Signature::Function {
                parameters, result, ..
            } => {
                let mut parts = Vec::with_capacity(parameters.len() + 1);
                for parameter in parameters.iter().chain([result]) {
                    parts.push(self.instantiate(parameter, &arguments, 0));
                }
                Ty::Function(parts.into())
            }
            Signature::Value(ty) => self.instantiate(ty, &arguments, 0),
            _ => Ty::Unknown,
        }
    }

    fn expect_all(&mut self, types: &DefTypes, arguments: &[Ty]) {
        for (ty, bound) in &types.predicates {
            if bound.implemented.is_none() {
                continue;
            }
            let ty = self.instantiate(ty, arguments, 0);
            let bound = self.instantiate_bound(bound, arguments, 0);
            self.expect_bound(ty, bound, 0);
        }
    }

    /// Lets a value flow to a place of another type.
    pub(crate) fn coerce(&mut self, from: &Ty, to: &Ty) {
        let (from, to) = (self.shallow(from), self.shallow(to));
        match (&from, &to) {
            (Ty::Unknown, Ty::Var(variable)) => {
                self.set_doubted(*variable, true);
            }
            (Ty::Unknown | Ty::External | Ty::Never, _) | (_, Ty::Unknown | Ty::External) => {}
            (_, Ty::Impl(bounds)) => {
                if from != to {
                    for bound in bounds.iter() {
                        let bound = self.instantiate_bound(bound, &[], 0);
                        if self.is_callable_bound(&bound) && !matches!(from, Ty::Var(_)) {
                            self.unify_call(&from, &bound);
                        } else {
                            self.expect_bound(from.clone(), bound, 0);
                        }
                    }
                }
            }
            (Ty::Ref(from_mutable, inner), Ty::Ref(to_mutable, wanted))
                if *from_mutable || !*to_mutable =>
            {
                let known = self.shallow(inner);
                let target = self.shallow(wanted);
                if let Ty::Var(_) = known {
                    // Dereferencing can still happen when the type becomes known.
                    if let Ty::Var(_) = target {
                        self.unify(&known, &target);
                    }
                    return;
                }
                if matches!(target, Ty::Dyn(_)) && !matches!(known, Ty::Dyn(_)) {
                    return;
                }
                let mut step = known;
                for _ in 0..6 {
                    if self.try_unify(&step, &target) {
                        return;
                    }
                    if let (Ty::Array(element, _), Ty::Slice(wanted)) = (&step, &target) {
                        self.unify(element, wanted);
                        return;
                    }
                    match self.deref(&step) {
                        Step::Next(next) => step = self.shallow(&next),
                        _ => return,
                    }
                }
            }
            (Ty::Closure(_), Ty::Function(parts)) | (Ty::Function(parts), Ty::Closure(_)) => {
                let closure = if matches!(from, Ty::Closure(_)) {
                    &from
                } else {
                    &to
                };
                if let Some((parameters, result)) = self.callable(closure)
                    && let Some((last, first)) = parts.split_last()
                {
                    for (one, other) in parameters.iter().zip(first) {
                        self.try_unify(one, other);
                    }
                    self.try_unify(&result, last);
                }
            }
            (Ty::Adt(one, own), Ty::Adt(other, others)) if one == other => {
                for (from, to) in own.iter().zip(others.iter()) {
                    // `Box<T>` becomes `Box<dyn Trait>`, and `Box<[T; 2]>` becomes `Box<[T]>`.
                    match (self.shallow(from), self.shallow(to)) {
                        (_, Ty::Dyn(_)) => {}
                        (Ty::Array(from, _), Ty::Slice(to)) => drop(self.try_unify(&from, &to)),
                        (from, to) => drop(self.try_unify(&from, &to)),
                    }
                }
            }
            _ => drop(self.try_unify(&from, &to)),
        }
    }

    fn is_callable_bound(&self, bound: &Bound) -> bool {
        bound
            .implemented
            .is_some_and(|id| self.is_callable_trait(id))
    }

    // Members of types

    /// The type that `*value` has.
    pub(crate) fn deref(&mut self, ty: &Ty) -> Step {
        let ty = self.shallow(ty);
        match &ty {
            Ty::Ref(_, inner) => Step::Next(inner.ty()),
            Ty::Unknown | Ty::External | Ty::Var(_) => Step::Unknown,
            Ty::Adt(..) | Ty::Parameter(_) | Ty::Projection(_) | Ty::Impl(_) => {
                let Some(deref) = self.view.lang.deref else {
                    return Step::End;
                };
                if let Ty::Adt(def, arguments) = &ty {
                    if Some(*def) == self.view.lang.boxed {
                        return Step::Next(arguments.first().cloned().unwrap_or(Ty::Unknown));
                    }
                    let has_impl = !self
                        .view
                        .trait_impls(deref, Some(Head::Adt(*def)))
                        .is_empty();
                    if !has_impl {
                        return match self.view.derives_more(*def) {
                            true => Step::Unknown,
                            false => Step::End,
                        };
                    }
                }
                let mark = self.mark();
                match self.choose(&ty, deref, &[], 1) {
                    Choice::No => return Step::End,
                    Choice::Maybe => return Step::Unknown,
                    _ => {}
                }
                self.undo(mark);
                let target = self.project(
                    &Projection {
                        own: ty.clone(),
                        through: deref,
                        arguments: Args::default(),
                        name: Name::TARGET,
                    },
                    1,
                );
                match self.shallow(&target) {
                    Ty::Unknown | Ty::External => Step::Unknown,
                    target => Step::Next(target),
                }
            }
            _ => Step::End,
        }
    }

    /// The type and everything it dereferences to, and whether that is all.
    pub(crate) fn steps(&mut self, ty: &Ty) -> (Vec<Ty>, bool) {
        let mut steps = vec![self.shallow(ty)];
        loop {
            let last = steps[steps.len() - 1].clone();
            if let Ty::Array(element, _) = &last {
                steps.push(Ty::Slice(element.clone()));
                return (steps, true);
            }
            match self.deref(&last) {
                Step::Next(next) => {
                    let next = self.shallow(&next);
                    if steps.len() > 10 || steps.contains(&next) {
                        return (steps, true);
                    }
                    steps.push(next);
                }
                Step::End => return (steps, true),
                Step::Unknown => return (steps, false),
            }
        }
    }

    /// Finds the method in `receiver.name()`.
    pub(crate) fn find_method(&mut self, receiver: &Ty, name: Name, scope: ModuleId) -> Lookup {
        if self.has_free(receiver) {
            self.settle();
        }
        self.find_settled_method(receiver, name, scope)
    }

    /// Like [`Self::find_method`], but for an attempt that can be undone.
    fn find_settled_method(&mut self, receiver: &Ty, name: Name, scope: ModuleId) -> Lookup {
        // What is not inferred by now could be inferred by Rust, and be another type than the one
        // that a method asks for.
        let mut trusted = Vec::new();
        self.resolve(receiver).any(&mut |part| {
            if let Ty::Var(variable) = part
                && matches!(self.variables[*variable as usize], Variable::Free)
                && !self.is_doubted(*variable)
            {
                trusted.push(*variable);
            }
            false
        });
        for variable in &trusted {
            self.set_doubted(*variable, true);
        }
        let found = self.or_removed(
            |infer| infer.search_method(receiver, name, scope),
            |found| matches!(found, Lookup::Absent),
        );
        for variable in trusted {
            self.set_doubted(variable, false);
        }
        self.unless_spent(found)
    }

    /// Finds the method in `receiver.name()` if `behind` is the type of the receiver or what that
    /// refers to. It has to be the same one for both.
    pub(crate) fn find_method_behind(
        &mut self,
        behind: &Ty,
        name: Name,
        scope: ModuleId,
    ) -> Lookup {
        // Settling replaces facts by new ones. Undoing would not bring back the old ones, and would
        // remove the variables that the new ones are about. So it is done before the attempts.
        self.settle();
        let mut others = Vec::new();
        for is_mutable in [false, true] {
            let mark = self.mark();
            let receiver = Ty::Ref(is_mutable, behind.clone().into());
            let found = self.find_settled_method(&receiver, name, scope);
            if let Lookup::Found(found) = &found {
                let arguments = found.arguments.iter().map(|ty| self.resolve(ty));
                others.push((found.item, found.target, arguments.collect::<Vec<_>>()));
            }
            self.undo(mark);
        }
        let found = self.find_settled_method(behind, name, scope);
        let Lookup::Found(mut found) = found else {
            return Lookup::Open;
        };
        let is_same = |(item, target, _): &(DefId, Option<DefId>, Vec<Ty>)| {
            (*item, *target) == (found.item, found.target)
        };
        if others.len() < 2 || !others.iter().all(is_same) {
            return Lookup::Open;
        }
        // `into_iter` is the same method for a list and a reference to it, but not of one type.
        let arguments = found.arguments.iter().map(|ty| self.resolve(ty));
        let arguments = arguments.collect::<Vec<_>>();
        if others.iter().any(|(_, _, others)| *others != arguments) {
            found.arguments.fill(Ty::Unknown);
        }
        Lookup::Found(found)
    }

    /// What `receiver.name()` is if the receiver is a number and nobody knows of which type. It is
    /// `None` if the method is no method of numbers themselves.
    ///
    /// Rust does not compile this, so the type follows from something that was not understood here.
    pub(crate) fn method_of_a_number(
        &mut self,
        receiver: &Ty,
        name: Name,
        scope: ModuleId,
    ) -> Option<Ty> {
        let receiver = self.shallow(receiver);
        if !matches!(receiver, Ty::Var(_)) || !self.is_number(&receiver) {
            return None;
        }
        let mark = self.mark();
        let found = self.find_method(&receiver, name, scope);
        self.undo(mark);
        let Lookup::Found(found) = found else {
            return None;
        };
        let container = self.view.def(found.item).container?;
        if self.view.header(container)?.is_trait {
            return None;
        }
        Some(match &self.view.types(found.item).signature {
            Signature::Function {
                result: Ty::Primitive(Primitive::I32 | Primitive::F64),
                ..
            } => receiver,
            _ => Ty::Unknown,
        })
    }

    /// Without work left, other candidates were not looked at any more.
    fn unless_spent(&self, found: Lookup) -> Lookup {
        match self.view.is_spent() {
            true => Lookup::Open,
            false => found,
        }
    }

    fn search_method(&mut self, receiver: &Ty, name: Name, scope: ModuleId) -> Lookup {
        let (steps, is_complete) = self.steps(receiver);
        let mut candidates = Vec::new();
        let mut foreign_steps = Vec::new();
        for step in &steps {
            foreign_steps.push(self.add_inherent(step, name, scope, &mut candidates));
        }
        let inherent = candidates.len();
        self.add_traits(name, scope, &mut candidates);
        candidates.retain(|candidate| self.has_receiver(candidate.member));
        let inherent = candidates
            .iter()
            .take(inherent)
            .filter(|each| !matches!(each.source, Source::Trait(_)))
            .count();
        let is_settled = is_complete
            && !foreign_steps.contains(&true)
            && !self.has_foreign_around
            && !self.view.may_have_foreign_traits(scope);

        // A derive macro from outside could implement `Deref`, but that is no reason for doubt.
        let is_derived = |ty: &Ty| {
            let (Ty::Adt(def, _), Some(deref)) = (ty, self.view.lang.deref) else {
                return false;
            };
            let impls = self.view.trait_impls(deref, Some(Head::Adt(*def)));
            impls.is_empty()
        };
        let may_go_on = !is_complete && !steps.last().is_some_and(is_derived);

        for (step, has_foreign_bound) in steps.iter().zip(foreign_steps) {
            if matches!(step, Ty::Unknown | Ty::External)
                || matches!(step, Ty::Var(variable)
                    if matches!(self.variables[*variable as usize], Variable::Free))
            {
                return if candidates.is_empty() && self.is_unknown_to_project(name) {
                    Lookup::Absent
                } else {
                    Lookup::Open
                };
            }
            // A trait from outside can also be implemented for references, boxes and so on. What it
            // offers for those comes before what it offers for the type behind them.
            let before = steps.iter().take_while(|before| *before != step);
            let is_behind_foreign = self.can_be_foreign(before);
            for adjusted in adjustments(step) {
                if adjusted == *step && self.skips_into_iter(step, name, scope) {
                    continue;
                }
                for (range, may_be_foreign) in [
                    (0..inherent, has_foreign_bound),
                    (inherent..candidates.len(), false),
                ] {
                    let before_pick = self.mark();
                    match self.pick(&candidates[range.clone()], &adjusted) {
                        Lookup::Absent if may_be_foreign => return Lookup::Open,
                        Lookup::Absent => {}
                        Lookup::Found(found) if is_behind_foreign && self.is_foreign(&found) => {
                            return Lookup::Open;
                        }
                        Lookup::Found(_) if self.doubt == Doubt::Type && may_go_on => {
                            return Lookup::Open;
                        }
                        Lookup::Found(found) if self.doubt != Doubt::None => {
                            let doubt = self.doubt;
                            self.undo(before_pick);
                            return match self.has_other(&found, doubt, &steps, &candidates) {
                                true => Lookup::Open,
                                false => self.pick(&candidates[range], &adjusted),
                            };
                        }
                        Lookup::Found(found) => return Lookup::Found(found),
                        _ if is_settled => return self.only_possible(&steps, &candidates),
                        _ => return Lookup::Open,
                    }
                }
            }
        }
        if is_complete {
            Lookup::Absent
        } else {
            Lookup::Open
        }
    }

    /// Before 2021 `array.into_iter()` borrows, and before 2024 that of a boxed slice does.
    fn skips_into_iter(&self, step: &Ty, name: Name, scope: ModuleId) -> bool {
        let edition = self.view.crate_at(scope).edition;
        let is_slice = |ty: &Ty| matches!(self.shallow(ty), Ty::Slice(_));
        let skips = match step {
            Ty::Array(..) => edition < 2021,
            Ty::Adt(def, parts) => {
                edition < 2024
                    && Some(*def) == self.view.lang.boxed
                    && parts.first().is_some_and(is_slice)
            }
            _ => false,
        };
        skips
            && self
                .view
                .names
                .texts()
                .get(name.0 as usize)
                .is_some_and(|name| &**name == "into_iter")
    }

    /// Whether an item is from an impl of a trait from outside the repository.
    fn is_foreign(&self, found: &Associated) -> bool {
        let container = self.view.def(found.item).container;
        let header = container.and_then(|container| self.view.header(container));
        header.is_some_and(|header| header.is_trait && header.implemented.is_none())
    }

    /// Whether an impl outside of the repository can be for one of these types.
    fn can_be_foreign<'t>(&self, mut steps: impl Iterator<Item = &'t Ty>) -> bool {
        steps.any(|step| !matches!(step, Ty::Adt(def, _) if !self.view.is_std(*def)))
    }

    /// The one method that is not ruled out for any step. The call compiles, so there has to be one.
    fn only_possible(&mut self, steps: &[Ty], candidates: &[Candidate]) -> Lookup {
        let mut possible = None::<(usize, Ty, usize)>;
        for (at, step) in steps.iter().enumerate() {
            for adjusted in adjustments(step) {
                for (number, candidate) in candidates.iter().enumerate() {
                    let mark = self.mark();
                    let (truth, _) = self.try_candidate(candidate, Some(&adjusted), None);
                    self.undo(mark);
                    match possible {
                        _ if truth == Truth::No => {}
                        None => possible = Some((number, adjusted.clone(), at)),
                        Some((other, ..)) if other != number => return Lookup::Open,
                        Some(_) => {}
                    }
                }
            }
        }
        let Some((number, adjusted, at)) = possible else {
            return Lookup::Open;
        };
        match self
            .try_candidate(&candidates[number], Some(&adjusted), None)
            .1
        {
            Some(found) if self.is_foreign(&found) && self.can_be_foreign(steps[..at].iter()) => {
                Lookup::Open
            }
            found => found.map_or(Lookup::Open, Lookup::Found),
        }
    }

    /// Whether something else fits too, for this type or one behind it.
    fn has_other(
        &mut self,
        found: &Associated,
        doubt: Doubt,
        steps: &[Ty],
        candidates: &[Candidate],
    ) -> bool {
        let is_condition = doubt == Doubt::Condition;
        // Everything fits a type that is not known. That is no reason to doubt what was found.
        let is_known = |step: &&Ty| {
            let step = self.shallow(step);
            !is_condition || !matches!(step, Ty::External | Ty::Unknown | Ty::Var(_))
        };
        let steps = steps.iter().filter(is_known).collect::<Vec<_>>();
        for adjusted in steps.into_iter().flat_map(adjustments) {
            for candidate in candidates {
                let mark = self.mark();
                let (truth, other) = self.try_candidate(candidate, Some(&adjusted), None);
                self.undo(mark);
                if truth == Truth::No {
                    continue;
                }
                let is_other = other.is_none_or(|other| {
                    other.target != found.target
                        && !(is_condition && self.meets_condition(found.item, other.item))
                });
                if is_other {
                    return true;
                }
            }
        }
        false
    }

    /// Whether an item is in the impl that another one requires: `impl<T: Stream> Wrapper<T>` is
    /// meant for a type because of its `impl Stream`, even if that trait is from outside.
    fn meets_condition(&self, required_by: DefId, item: DefId) -> bool {
        let container = |id: DefId| self.view.def(id).container;
        let (Some(wrapper), Some(inner)) = (container(required_by), container(item)) else {
            return false;
        };
        let ItemData::Impl {
            implemented: Some(path),
            ..
        } = self.view.item(inner).data
        else {
            return false;
        };
        let name = |id: DefId, path: PathId| {
            let last = self.view.ast(id).segments(path).last();
            last.map(|last| last.name)
        };
        let bounds = self.view.item(wrapper).generics.bounds();
        let mut bounds = bounds.flat_map(|list| &self.view.ast(wrapper).bounds[list.range()]);
        bounds.any(|bound| name(wrapper, *bound) == name(inner, path))
    }

    fn is_unknown_to_project(&self, name: Name) -> bool {
        !self.view.declares(name)
    }

    /// Finds the function or constant in `Type::name`.
    pub(crate) fn find_associated(&mut self, ty: &Ty, name: Name, scope: ModuleId) -> Lookup {
        let found = self.or_removed(
            |infer| infer.search_associated(ty, name, scope),
            |found| matches!(found, Lookup::Absent),
        );
        self.unless_spent(found)
    }

    fn search_associated(&mut self, ty: &Ty, name: Name, scope: ModuleId) -> Lookup {
        let ty = self.shallow(ty);
        match &ty {
            Ty::Unknown | Ty::External => return Lookup::Open,
            Ty::Var(variable) if matches!(self.variables[*variable as usize], Variable::Free) => {
                return Lookup::Open;
            }
            _ => {}
        }
        let mut candidates = Vec::new();
        let has_foreign_bound = self.add_inherent(&ty, name, scope, &mut candidates);
        let inherent = candidates.len();
        self.add_traits(name, scope, &mut candidates);
        let is_lonely = candidates.len() == 1 && !has_foreign_bound;
        match self.pick_for(&candidates[..inherent], &ty, is_lonely) {
            Lookup::Absent if has_foreign_bound => Lookup::Open,
            Lookup::Absent => self.pick_for(&candidates[inherent..], &ty, is_lonely),
            found => found,
        }
    }

    fn has_receiver(&self, member: DefId) -> bool {
        matches!(&self.view.item(member).data, ItemData::Function { receiver, .. }
            if *receiver != SelfKind::None)
    }

    /// Adds what belongs to the type itself. Returns whether a trait from outside the repository
    /// could add more.
    fn add_inherent(
        &mut self,
        ty: &Ty,
        name: Name,
        scope: ModuleId,
        candidates: &mut Vec<Candidate>,
    ) -> bool {
        let ty = match ty {
            Ty::Var(variable) => match self.variables[*variable as usize] {
                Variable::Integer => &Ty::Primitive(Primitive::I32),
                Variable::Float => &Ty::Primitive(Primitive::F64),
                _ => ty,
            },
            _ => ty,
        };
        let mut is_foreign = false;
        if let Some(head) = ty.head() {
            let found = self.view.inherent(head, name).iter().copied();
            self.view.spend(CANDIDATE_COST * found.len());
            let found = found.filter(|(container, member)| {
                if matches!(self.view.item(*member).data, ItemData::MacroCall { .. }) {
                    is_foreign = true;
                    return false;
                }
                let is_trait = self
                    .view
                    .header(*container)
                    .is_some_and(|header| header.is_trait);
                (is_trait || self.view.sees_item(scope, *member))
                    && self.view.keeps(self.view.def(*member).removal)
            });
            candidates.extend(found.map(|(container, member)| Candidate {
                member,
                source: Source::Impl(container),
            }));
        }
        if !matches!(
            ty,
            Ty::Parameter(_) | Ty::Projection(_) | Ty::Dyn(_) | Ty::Impl(_)
        ) {
            return is_foreign;
        }
        for bound in self.declared_bounds(ty) {
            let Some(implemented) = bound.implemented else {
                is_foreign = true;
                continue;
            };
            if let Some(member) = self.view.member(implemented, name, Space::Values) {
                let is_known = candidates.iter().any(|other| other.member == member);
                if !is_known {
                    candidates.push(Candidate {
                        member,
                        source: Source::Bound(ty.clone(), bound),
                    });
                }
            }
        }
        is_foreign
    }

    fn add_traits(&mut self, name: Name, scope: ModuleId, candidates: &mut Vec<Candidate>) {
        let traits = self.view.traits_with(name);
        self.view.spend(CANDIDATE_COST * traits.len());
        for (implemented, member) in traits {
            if (self.traits_around.contains(implemented)
                || self.view.is_trait_in_scope(scope, *implemented))
                && self.view.keeps(self.view.def(*member).removal)
            {
                candidates.push(Candidate {
                    member: *member,
                    source: Source::Trait(*implemented),
                });
            }
        }
    }

    /// Chooses among candidates that are equally close. `adjusted` is the type of the receiver.
    fn pick(&mut self, candidates: &[Candidate], adjusted: &Ty) -> Lookup {
        self.pick_with(candidates, false, |infer, candidate| {
            infer.try_candidate(candidate, Some(adjusted), None)
        })
    }

    fn pick_for(&mut self, candidates: &[Candidate], own: &Ty, is_lonely: bool) -> Lookup {
        self.pick_with(candidates, is_lonely, |infer, candidate| {
            infer.try_candidate(candidate, None, Some(own))
        })
    }

    fn pick_with(
        &mut self,
        candidates: &[Candidate],
        is_lonely: bool,
        attempt: impl Fn(&mut Self, &Candidate) -> (Truth, Option<Associated>),
    ) -> Lookup {
        let mut found = Vec::new();
        let mut is_open = false;
        for candidate in candidates {
            let mark = self.mark();
            let (truth, _) = attempt(self, candidate);
            self.undo(mark);
            match truth {
                Truth::Likely | Truth::Yes => found.push(candidate),
                Truth::Maybe if is_lonely => found.push(candidate),
                Truth::Maybe => is_open = true,
                Truth::No => {}
            }
        }
        // Methods of the type itself come before those of traits from outside the repository.
        if found.len() > 1 {
            let is_own = |candidate: &&Candidate| match candidate.source {
                Source::Impl(id) => self.view.header(id).is_some_and(|header| !header.is_trait),
                _ => false,
            };
            if found.iter().filter(|candidate| is_own(candidate)).count() == 1 {
                found.retain(|candidate| is_own(candidate));
            }
        }
        match found[..] {
            [] if is_open => Lookup::Open,
            [] => Lookup::Absent,
            [only] if !is_open => {
                self.doubt = Doubt::None;
                let (truth, found) = attempt(self, only);
                if truth == Truth::Likely {
                    self.doubt = self.doubt.max(Doubt::Condition);
                }
                found.map_or(Lookup::Open, Lookup::Found)
            }
            _ => Lookup::Open,
        }
    }

    /// Checks a candidate against the type of the receiver, or against the type in front of `::`.
    fn try_candidate(
        &mut self,
        candidate: &Candidate,
        receiver: Option<&Ty>,
        own: Option<&Ty>,
    ) -> (Truth, Option<Associated>) {
        let types = self.view.types(candidate.member);
        self.view
            .spend(4 * CANDIDATE_COST + types.parameters as usize);
        let first = |types: &DefTypes| match &types.signature {
            Signature::Function { parameters, .. } => parameters.first().cloned(),
            _ => None,
        };
        let (container, mut arguments) = match &candidate.source {
            Source::Impl(id) | Source::Trait(id) => {
                let count = self.view.types(*id).parameters as usize;
                (*id, self.fresh_list(count))
            }
            Source::Bound(ty, bound) => {
                let mut arguments = vec![ty.clone()];
                arguments.extend(bound.arguments.iter().cloned());
                let Some(implemented) = bound.implemented else {
                    return (Truth::No, None);
                };
                (implemented, arguments)
            }
        };
        let around = self.view.types(container);
        while arguments.len() < types.parameters as usize {
            arguments.push(self.fresh());
        }
        if let Some(receiver) = receiver {
            let Some(written) = first(types) else {
                return (Truth::No, None);
            };
            let written = self.instantiate(&written, &arguments, 1);
            if !self.unify(&written, receiver) {
                return (Truth::No, None);
            }
        }
        if let Some(own) = own {
            let implementing = match (&candidate.source, &around.signature) {
                (Source::Impl(_), Signature::Impl { own, .. }) => {
                    self.instantiate(own, &arguments, 1)
                }
                _ => arguments[0].clone(),
            };
            if !self.unify(&implementing, own) {
                return (Truth::No, None);
            }
        }
        let mut truth = Truth::Yes;
        let mut target = Some(candidate.member);
        match &candidate.source {
            Source::Impl(_) => truth = self.conditions_hold(around, &arguments, 1),
            Source::Bound(..) => {}
            Source::Trait(implemented) => {
                let own = arguments[0].clone();
                let trait_arguments = arguments[1..around.parameters as usize].to_vec();
                match self.choose(&own, *implemented, &trait_arguments, 1) {
                    Choice::Impl(id, _, is_sure) => {
                        if !is_sure {
                            truth = Truth::Maybe;
                        }
                        let name = self.view.item(candidate.member).name;
                        let member = self.view.member(id, name, Space::Values);
                        target = Some(member.unwrap_or(candidate.member));
                    }
                    Choice::Bound(_) | Choice::Builtin => {}
                    Choice::Unchecked | Choice::Maybe => (truth, target) = (Truth::Maybe, None),
                    Choice::No => return (Truth::No, None),
                }
            }
        }
        if truth != Truth::No && receiver.is_some() {
            // `where Self: Sized` and conditions on the parameters of the type.
            for (ty, bound) in &types.predicates {
                let ty = self.instantiate(ty, &arguments, 2);
                if self.has_variables(&ty) {
                    continue;
                }
                let bound = bound.substitute(&arguments);
                if self.holds(&ty, &bound, 2) == Truth::No {
                    return (Truth::No, None);
                }
            }
        }
        arguments.truncate(around.parameters as usize);
        let found = Associated {
            item: candidate.member,
            target,
            arguments,
        };
        (truth, Some(found))
    }

    /// The item of a trait that `Trait::name` means, for a type that is not known yet.
    pub(crate) fn find_in_trait(&mut self, implemented: DefId, name: Name) -> Option<Associated> {
        let member = self
            .view
            .member_of_trait(implemented, name, Space::Values)?;
        let container = self.view.def(member).container?;
        let count = self.view.types(container).parameters as usize;
        Some(Associated {
            item: member,
            target: None,
            arguments: self.fresh_list(count),
        })
    }

    /// The item of the impl that a trait item means for a type, if that is known by now.
    pub(crate) fn implementing(&mut self, member: DefId, arguments: &[Ty]) -> Option<DefId> {
        let implemented = self.view.def(member).container?;
        if !self.view.is_trait(implemented) {
            return Some(member);
        }
        let mark = self.mark();
        let own = self.shallow(arguments.first()?);
        let choice = match own {
            Ty::Var(_) => Choice::Maybe,
            _ => self.choose_any(&own, implemented, &arguments[1..], 1),
        };
        self.undo(mark);
        let found = match choice {
            Choice::Impl(id, ..) => {
                let name = self.view.item(member).name;
                Some(self.view.member(id, name, Space::Values).unwrap_or(member))
            }
            Choice::Bound(_) | Choice::Builtin => Some(member),
            Choice::Unchecked | Choice::Maybe | Choice::No => None,
        };
        found.filter(|_| !self.view.is_spent())
    }

    /// An associated type of a type through a trait of the standard library.
    pub(crate) fn output_of(
        &mut self,
        own: &Ty,
        through: Option<DefId>,
        arguments: Args,
        name: Name,
    ) -> Ty {
        let Some(through) = through else {
            return Ty::Unknown;
        };
        self.project(
            &Projection {
                own: own.clone(),
                through,
                arguments,
                name,
            },
            0,
        )
    }

    /// Whether a type is an integer, known or not.
    pub(crate) fn is_integer(&self, ty: &Ty) -> bool {
        match self.shallow(ty) {
            Ty::Primitive(primitive) => primitive.is_integer(),
            Ty::Var(variable) => matches!(self.variables[variable as usize], Variable::Integer),
            _ => false,
        }
    }

    pub(crate) fn is_number(&self, ty: &Ty) -> bool {
        match self.shallow(ty) {
            Ty::Primitive(primitive) => primitive.is_integer() || primitive.is_float(),
            Ty::Var(variable) => !matches!(self.variables[variable as usize], Variable::Free),
            _ => false,
        }
    }
}

/// The types that a receiver can be passed as.
fn adjustments(step: &Ty) -> [Ty; 3] {
    [
        step.clone(),
        Ty::Ref(false, step.clone().into()),
        Ty::Ref(true, step.clone().into()),
    ]
}

pub(crate) enum Step {
    Next(Ty),
    End,
    /// The type may lead further, but it is not known where.
    Unknown,
}
