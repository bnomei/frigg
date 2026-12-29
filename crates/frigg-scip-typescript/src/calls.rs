//! Functions: their signatures, which overload a call means, and what types it has for the type
//! parameters.

use std::rc::Rc;

use rustc_hash::FxHashSet;

use frigg_scip::Name;

use crate::checker::{At, Checker, Doubt, Sym};
use crate::ir::{Context, DeclKind, Expr, Keyword, Meaning, NONE, Type, WORDS, flags, some};
use crate::members::{Lookup, Member};
use crate::memo::Memo;
use crate::types::{Data, Env, Ty};

/// One way to call something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Signature {
    /// The function. A class without a constructor has none.
    pub at: Option<At>,
    pub env: Env,
    /// What it returns, if that is not what the function says.
    result: Option<Ty>,
    /// The type parameters for which a call finds types.
    parameters: Rc<[At]>,
}

/// What is known about type parameters.
#[derive(Debug, Clone)]
struct Inference {
    /// The call that it is about.
    call: Option<At>,
    parameters: Vec<At>,
    /// For each rank the types of each parameter. They only count if there are none before. Every
    /// second rank has what functions take, as `X` for `T` in `(x: T) => void`.
    candidates: [Vec<Vec<Ty>>; 8],
    /// The rank of what is found now.
    rank: usize,
    /// How often something was found, also if it was known already.
    finds: usize,
    /// What was compared already for an argument. Types that contain each other would be compared
    /// again and again.
    seen: FxHashSet<(Ty, Ty, usize)>,
    /// Functions whose parameters have no types wait until all others were looked at.
    skips_sensitive: bool,
    /// The parameters are in a type itself, which does not say that it depends on them.
    is_pattern: bool,
    /// Those about which only what is expected for the result says something.
    expected: Vec<At>,
}

/// What was found for a type parameter.
#[derive(Debug, Clone, Copy)]
struct Candidates<'i> {
    parameter: At,
    given: &'i [Ty],
    /// What functions take.
    taken: &'i [Ty],
}

impl<'i> Candidates<'i> {
    fn is_empty(self) -> bool {
        self.given.is_empty() && self.taken.is_empty()
    }

    fn all(self) -> impl Iterator<Item = Ty> + 'i {
        self.given.iter().chain(self.taken).copied()
    }

    /// Whether only what functions take counts. An empty list says less than that.
    fn is_taken(self) -> bool {
        let says_nothing = |ty: &Ty| matches!(*ty, Ty::NEVER | Ty::ANY);
        !self.taken.is_empty() && self.given.iter().all(says_nothing)
    }

    /// Those that count first.
    fn best(self) -> &'i [Ty] {
        match self.is_taken() {
            true => self.taken,
            false => self.given,
        }
    }
}

/// The overloads that a call can mean, with what is known before arguments whose types depend on
/// the overload. There is at least one.
#[derive(Debug)]
struct Chosen(Vec<(Signature, Inference)>);

/// How two types are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Rules {
    /// The target comes from the source, so both have the same unknown types in them.
    inferred: bool,
    missing: Missing,
    /// The target is a part of an intersection, so it does not have all of the members.
    is_part: bool,
    /// One of the two is wanted that takes in the other. What can only be read takes in what can be
    /// written as well, and not the other way around.
    is_common: bool,
    /// `{ a: 'b' }` in the code stands for `{ a: string }`.
    is_widened: bool,
}

/// Where something that is optional in the target may be missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Missing {
    Everywhere,
    /// In objects that stand in the arguments of this call. Overloads are tried like this first.
    InArguments(At),
    /// In this object.
    In(At),
    Nowhere,
}

const LOOSE: Rules = Rules {
    inferred: false,
    missing: Missing::Everywhere,
    is_part: false,
    is_common: false,
    is_widened: false,
};
const INFERRED: Rules = Rules {
    inferred: true,
    ..LOOSE
};
pub(crate) const COMMON: Rules = Rules {
    is_common: true,
    ..SUBTYPE
};
/// The same, but it does not matter what can only be read.
pub(crate) const SUBTYPE: Rules = Rules {
    missing: Missing::Nowhere,
    ..LOOSE
};

#[derive(Debug, Default)]
pub(crate) struct CallCache {
    signatures: Memo<(Ty, bool), Rc<[Signature]>>,
    chosen: Memo<(At, Ty), Option<Rc<Chosen>>>,
    inferred: Memo<(At, Ty, u32, u32), Option<Rc<Inference>>>,
    predicates: Memo<At, Option<(usize, Ty)>>,
    taken: Memo<Sym, Rc<[Option<bool>]>>,
    assignable: Memo<(Ty, Ty, Rules), Option<bool>>,
    /// How many comparisons of types are around this one.
    comparing: u32,
    /// Arguments that decide themselves which type is expected for them.
    own: FxHashSet<(At, u32)>,
}

/// The parts of a call in the code.
struct CallParts<'v> {
    callee: At,
    arguments: &'v [u32],
    /// The attributes of an element.
    attributes: Option<At>,
    type_arguments: &'v [u32],
    /// The type that is expected for the result.
    context: Option<At>,
    is_new: bool,
}

/// Types that are compared inside of others, and those that are compared with each other to find
/// type parameters, only go this deep. Generated code could go on without end.
const MAX_INNER: u32 = 24;

/// Something with more overloads than this is not looked at, and the same goes for functions with
/// more type parameters, and for values that can be more functions.
const MAX_OVERLOADS: usize = 1_000;
const MAX_TYPE_PARAMETERS: usize = 64;
const MAX_CALLEES: usize = 64;

/// What an argument says about a type parameter can count less than what another one says. These
/// are the ranks behind the first, for `T | U`, `T extends U ? never : T` and
/// `{ [K in keyof T]: T[K] }`.
const IN_UNION: usize = 2;
const IN_CONDITION: usize = 4;
const IN_ALL_MEMBERS: usize = 6;
/// The bit of a rank for what functions take.
const IS_TAKEN: usize = 1;

/// A type with more variants is compared without taking it apart. All of them stay until the end.
const MAX_VARIANTS: usize = 32;

/// So many types are kept as what a type parameter could be.
const MAX_CANDIDATES: usize = 64;

/// Two types are only compared this deep. What differs further inside does not matter to people.
const MAX_COMPARED: u32 = 10;
/// Overloads are compared with each other if there are not more pairs.
const MAX_COMPARED_OVERLOADS: usize = 16;

/// Where an object belongs to.
enum Place {
    /// The path to it in the argument starts with what is inside.
    Argument {
        call: At,
        index: u32,
        path: Vec<At>,
    },
    Target(At),
}

impl Inference {
    fn new(parameters: &[At]) -> Self {
        Self {
            call: None,
            parameters: parameters.to_vec(),
            candidates: std::array::from_fn(|_| vec![Vec::new(); parameters.len()]),
            rank: 0,
            finds: 0,
            seen: FxHashSet::default(),
            skips_sensitive: false,
            is_pattern: false,
            expected: Vec::new(),
        }
    }

    fn add(&mut self, parameter: At, ty: Ty) -> bool {
        let Some(index) = self.parameters.iter().position(|own| *own == parameter) else {
            return false;
        };
        self.finds += 1;
        let all = &mut self.candidates[self.rank][index];
        if all.len() == MAX_CANDIDATES {
            // Too many to say anything.
            all.fill(Ty::UNKNOWN);
        } else if !all.contains(&ty) {
            all.push(ty);
        }
        true
    }

    fn count(&self) -> usize {
        self.candidates.iter().flatten().map(Vec::len).sum()
    }

    /// The parameters with the types that count for them.
    fn found(&self) -> impl Iterator<Item = Candidates<'_>> {
        let all = self.parameters.iter().enumerate();
        all.map(|(index, parameter)| {
            let ranks = self.candidates.chunks(2);
            let mut ranks = ranks.map(|both| (&both[0][index], &both[1][index]));
            let found = ranks.find(|(given, taken)| !(given.is_empty() && taken.is_empty()));
            Candidates {
                parameter: *parameter,
                given: found.map_or(&[], |(given, _)| given),
                taken: found.map_or(&[], |(_, taken)| taken),
            }
        })
    }

    /// From now on, what is found has a rank or one behind it. Gives the one before.
    fn lower(&mut self, rank: usize) -> usize {
        let before = self.rank;
        self.rank = before.max(rank | before & IS_TAKEN);
        before
    }
}

impl<'v> Checker<'v, '_> {
    // Signatures.

    pub(crate) fn signatures(&mut self, ty: Ty, is_new: bool) -> Rc<[Signature]> {
        let ty = self.expand(ty);
        self.once(
            |this| &mut this.calls.signatures,
            (ty, is_new),
            Rc::default(),
            |this| {
                let all = this.deeper(Vec::new(), |this| this.find_signatures(ty, is_new));
                if all.len() > MAX_OVERLOADS || !this.types.keep(48 * all.len()) {
                    this.cut();
                    return Rc::default();
                }
                all.into()
            },
        )
    }

    fn signatures_of(&mut self, decls: &[At], env: Env) -> Vec<Signature> {
        // The function behind overloads cannot be called itself.
        let has_overloads = decls.iter().any(|at| !self.decl(*at).has(flags::HAS_BODY));
        let mut all = Vec::new();
        for at in decls {
            let decl = self.decl(*at);
            if !self.spend(8 * decl.type_parameters.len() + 1) || all.len() > MAX_OVERLOADS {
                break;
            }
            if decl.type_parameters.len() > MAX_TYPE_PARAMETERS {
                self.cut();
                break;
            }
            if has_overloads && decls.len() > 1 && decl.has(flags::HAS_BODY) {
                continue;
            }
            let parameters = decl.type_parameters.iter().map(|number| at.to(*number));
            let parameters = parameters.filter(|at| self.types.find(env, *at).is_none());
            all.push(Signature {
                at: Some(*at),
                env,
                result: None,
                parameters: parameters.collect(),
            });
        }
        all
    }

    fn find_signatures(&mut self, ty: Ty, is_new: bool) -> Vec<Signature> {
        match self.types.data(ty).clone() {
            Data::Function(decls, env) => {
                let kind = self.decl(decls[0]).kind;
                let can_new = matches!(
                    kind,
                    DeclKind::ConstructorType | DeclKind::ConstructSignature
                );
                match can_new == is_new {
                    true => self.signatures_of(&decls, env),
                    false => Vec::new(),
                }
            }
            Data::Members(at, env) => {
                let shape = self.shape(at);
                let own = if is_new {
                    &shape.constructs
                } else {
                    &shape.calls
                };
                self.signatures_of(own, env)
            }
            Data::Named(sym, arguments) => {
                let shape = self.symbol_shape(sym);
                let own = if is_new {
                    &shape.constructs
                } else {
                    &shape.calls
                };
                if !own.is_empty() {
                    let env = self.env_of(sym, &arguments, ty);
                    return self.signatures_of(own, env);
                }
                if shape.is_broken {
                    self.cut();
                    return Vec::new();
                }
                for base in self.bases(sym).iter() {
                    let base = self.with_arguments(*base, sym, &arguments, ty);
                    let found = self.signatures(base, is_new);
                    if !found.is_empty() {
                        return found.to_vec();
                    }
                }
                Vec::new()
            }
            Data::Value(sym) if is_new => {
                let Some(class) = self.decl_with(sym, Meaning::VALUE) else {
                    return Vec::new();
                };
                let decl = self.decl(class);
                if decl.kind != DeclKind::Class {
                    return Vec::new();
                }
                if decl.type_parameters.len() > MAX_TYPE_PARAMETERS {
                    self.cut();
                    return Vec::new();
                }
                let parameters = decl.type_parameters.iter().map(|number| class.to(*number));
                let parameters = parameters.collect::<Vec<_>>();
                let arguments = parameters.iter().map(|at| self.parameter(*at));
                let arguments = arguments.collect::<Vec<_>>();
                let result = Some(self.named(sym, &arguments));
                let shape = self.symbol_shape(sym);
                let mut all = self.signatures_of(&shape.constructors, Env::EMPTY);
                if all.is_empty() && shape.is_broken {
                    self.cut();
                    return Vec::new();
                }
                if all.is_empty() && decl.value != NONE {
                    let base = self.type_of(class.to(decl.value));
                    let given = self.types_at(class, &decl.base_arguments);
                    for signature in self.signatures(base, true).iter() {
                        let entries = signature.parameters.iter().copied();
                        let entries = entries.zip(given.iter().copied()).collect();
                        let env = self.joined(entries, signature.env);
                        all.push(Signature {
                            env,
                            ..signature.clone()
                        });
                    }
                }
                if all.is_empty() {
                    all.push(Signature {
                        at: None,
                        env: Env::EMPTY,
                        result: None,
                        parameters: Rc::default(),
                    });
                }
                for signature in &mut all {
                    signature.result = result;
                    signature.parameters = parameters.clone().into();
                }
                all
            }
            Data::Value(sym) => {
                let decls = self.decls(sym);
                let functions = decls.iter().copied();
                let functions = functions.filter(|at| self.decl(*at).kind == DeclKind::Function);
                let functions = functions.collect::<Vec<_>>();
                self.signatures_of(&functions, Env::EMPTY)
            }
            Data::Parameter(at) => {
                let bound = self.bound_of(at);
                self.signatures(bound, is_new).to_vec()
            }
            Data::Node(at, env) => {
                let bound = self.bound_of_node(at, env);
                self.signatures(bound, is_new).to_vec()
            }
            Data::Union(parts) | Data::Intersection(parts) => {
                let mut all = Vec::new();
                for part in parts.iter() {
                    let found = self.signatures(*part, is_new);
                    if !self.spend(found.len()) || all.len() > MAX_OVERLOADS {
                        break;
                    }
                    all.extend_from_slice(&found);
                }
                all
            }
            _ => Vec::new(),
        }
    }

    /// New entries in front of others.
    fn joined(&mut self, mut entries: Vec<(At, Ty)>, env: Env) -> Env {
        entries.extend(self.types.env(env).iter().copied());
        self.types.add_env(entries)
    }

    /// The parameters of a signature without `this`.
    fn parameters_of(&self, signature: &Signature) -> Vec<At> {
        let Some(at) = signature.at else {
            return Vec::new();
        };
        let all = self.decl(at).members.iter().map(|number| at.to(*number));
        let all = all.filter(|at| self.decl(*at).name != WORDS.this);
        let all = all.collect::<Vec<_>>();
        _ = self.spend(all.len());
        all
    }

    /// How many arguments a function needs at least.
    pub(crate) fn needed_arguments(&self, signature: &Signature) -> usize {
        let own = self.parameters_of(signature);
        let is_needed = |at: &At| {
            let decl = self.decl(*at);
            !decl.has(flags::OPTIONAL | flags::REST) && decl.value == NONE
        };
        own.iter().rposition(is_needed).map_or(0, |last| last + 1)
    }

    fn can_miss(&self, signature: &Signature, index: usize) -> bool {
        self.parameters_of(signature).get(index).is_some_and(|at| {
            let decl = self.decl(*at);
            decl.has(flags::OPTIONAL) || decl.value != NONE
        })
    }

    /// The type of something that is given where it `can_miss`. Then it can be `undefined`.
    pub(crate) fn if_given(&mut self, ty: Ty, can_miss: bool) -> Ty {
        match self.types.data(ty) {
            _ if !can_miss => ty,
            Data::Undefined => Ty::NEVER,
            Data::Union(parts) if parts.contains(&Ty::UNDEFINED) => {
                let left = parts.iter().filter(|part| **part != Ty::UNDEFINED);
                let left = left.copied().collect();
                self.union(left)
            }
            _ => ty,
        }
    }

    pub(crate) fn parameter_type(&mut self, signature: &Signature, index: usize) -> Ty {
        let all = self.parameters_of(signature);
        let last = all.len().wrapping_sub(1);
        let Some(at) = all.get(index).or_else(|| all.last()).copied() else {
            return Ty::UNKNOWN;
        };
        let ty = self.type_of_decl(at);
        let ty = self.substitute(ty, signature.env);
        if self.decl(at).has(flags::REST) {
            return self.element_at(ty, (index - last) as u32);
        }
        if index >= all.len() { Ty::UNKNOWN } else { ty }
    }

    /// The types of all parameters from one on, for `...rest`.
    pub(crate) fn rest_type(&mut self, signature: &Signature, index: usize) -> Ty {
        let all = self.parameters_of(signature);
        let mut parts = Vec::new();
        for (number, at) in all.iter().enumerate().skip(index) {
            let ty = self.type_of_decl(*at);
            let ty = self.substitute(ty, signature.env);
            let is_rest = self.decl(*at).has(flags::REST);
            if is_rest && number == index {
                return ty;
            }
            let ty = if is_rest { self.element_of(ty) } else { ty };
            parts.push((ty, is_rest));
        }
        self.tuple(parts)
    }

    pub(crate) fn this_type(&mut self, signature: &Signature) -> Ty {
        let Some(at) = signature.at else {
            return Ty::UNKNOWN;
        };
        let first = self.decl(at).members.first().map(|number| at.to(*number));
        match first.filter(|first| self.decl(*first).name == WORDS.this) {
            Some(first) => {
                let ty = self.type_of_decl(first);
                self.substitute(ty, signature.env)
            }
            None => Ty::UNKNOWN,
        }
    }

    /// What a signature returns with its type parameters as they are.
    fn result_type(&mut self, signature: &Signature) -> Ty {
        let ty = match (signature.result, signature.at) {
            (Some(result), _) => result,
            (None, Some(at)) => self.result_of(at),
            (None, None) => Ty::UNKNOWN,
        };
        self.substitute(ty, signature.env)
    }

    /// What a signature returns for some type arguments.
    pub(crate) fn result_with(&mut self, signature: &Signature, arguments: &[Ty]) -> Ty {
        let mut inference = Inference::new(&signature.parameters);
        for (parameter, ty) in signature.parameters.iter().zip(arguments) {
            inference.add(*parameter, *ty);
        }
        let signature = self.settle(signature, &inference);
        self.result_type(&signature)
    }

    /// The signature with the types that were found for its parameters.
    fn settle(&mut self, signature: &Signature, inference: &Inference) -> Signature {
        let entries = self.settled(inference, true, signature.env);
        Signature {
            env: self.joined(entries, signature.env),
            ..signature.clone()
        }
    }

    /// `x is T` as the result: which parameter it is about, or `None` for `this`, and `T`, which
    /// `asserts x` does not have.
    pub(crate) fn predicate_of(
        &mut self,
        signature: &Signature,
    ) -> Option<(Option<usize>, Option<Ty>)> {
        let at = signature.at?;
        let Type::Predicate { name, ty, .. } = *self.type_node(at.to(self.decl(at).ty)) else {
            let (index, ty) = self.inferred_predicate(at)?;
            return Some((Some(index), Some(self.substitute(ty, signature.env))));
        };
        let own = some(ty).map(|ty| {
            let ty = self.type_at(at.to(ty));
            self.substitute(ty, signature.env)
        });
        if name == WORDS.empty {
            return Some((None, own));
        }
        let all = self.parameters_of(signature);
        let index = all.iter().position(|at| self.decl(*at).name == name)?;
        Some((Some(index), own))
    }

    /// What a function without a written result says about a parameter if it returns `true`, such
    /// as `x => x !== null`.
    fn inferred_predicate(&mut self, at: At) -> Option<(usize, Ty)> {
        self.once(
            |this| &mut this.calls.predicates,
            at,
            None,
            |this| this.find_predicate(at),
        )
    }

    fn find_predicate(&mut self, at: At) -> Option<(usize, Ty)> {
        let decl = self.decl(at);
        let result = self.tested_result(at)?;
        let own = decl.members.iter().map(|number| at.to(*number));
        let own = own.filter(|at| self.decl(*at).name != WORDS.this);
        let own = own.collect::<Vec<_>>();
        own.into_iter().enumerate().find_map(|(index, parameter)| {
            if !self.is_tested(result, parameter) {
                return None;
            }
            let ty = self.type_of_decl(parameter);
            let ty = self.passes(ty, parameter, result)?;
            Some((index, ty))
        })
    }

    /// The only result of a function, if it can say something about a parameter.
    fn tested_result(&self, at: At) -> Option<At> {
        let decl = self.decl(at);
        let is_open = decl.ty == NONE && !decl.has(flags::ASYNC | flags::GENERATOR | flags::BROKEN);
        match decl.results[..] {
            [only] if is_open => Some(at.to(only)),
            _ => None,
        }
    }

    /// Whether an expression is `true` or `false`, and tests a parameter itself.
    fn is_tested(&self, at: At, parameter: At) -> bool {
        let is_it = |at: At| {
            let mut at = at;
            while let Expr::Same(inner) = self.expr_node(at)
                && self.spend(1)
            {
                at = at.to(*inner);
            }
            matches!(
                self.expr_node(at),
                Expr::Name { binding, .. } if binding.local == parameter.index
            )
        };
        let found = self.budget.deeper(|| match self.expr_node(at) {
            Expr::Same(inner) => self.is_tested(at.to(*inner), parameter),
            Expr::Not(inner) => is_it(at.to(*inner)) || self.is_tested(at.to(*inner), parameter),
            Expr::Equals { left, right, .. } => [left, right].into_iter().any(|side| {
                let side = at.to(*side);
                let inner = match self.expr_node(side) {
                    Expr::TypeOf(inner) => side.to(*inner),
                    Expr::Member { object, .. } => side.to(*object),
                    _ => side,
                };
                is_it(inner)
            }),
            Expr::InstanceOf { left, .. } => is_it(at.to(*left)),
            Expr::In { right, .. } => is_it(at.to(*right)),
            Expr::And { left, right } | Expr::Or { left, right } => {
                self.is_tested(at.to(*left), parameter) || self.is_tested(at.to(*right), parameter)
            }
            Expr::Call { arguments, .. } => {
                self.spend(arguments.len()) && arguments.iter().any(|one| is_it(at.to(*one)))
            }
            _ => false,
        });
        found.unwrap_or_else(|| {
            self.cut();
            false
        })
    }

    /// The signatures that can be expected where a function is. One of the lists is, and the
    /// function has to fit all in it.
    pub(crate) fn signatures_from_context(&mut self, function: At) -> Vec<Vec<Signature>> {
        let Some(context) = some(self.decl(function).context) else {
            return Vec::new();
        };
        let ty = self.context_type(function.to(context));
        let parts = match self.types.data(ty).clone() {
            Data::Choice(parts) => parts,
            _ => Rc::new([ty]),
        };
        let all = parts
            .iter()
            .map(|part| self.expected_signatures(function, *part));
        all.collect::<Option<Vec<_>>>().unwrap_or_default()
    }

    fn expected_signatures(&mut self, function: At, ty: Ty) -> Option<Vec<Signature>> {
        let ty = self.non_null(ty);
        let needed = self.needed_by(function);
        let all = self.signatures(ty, false);
        let all = all.iter().filter(|signature| {
            let own = self.parameters_of(signature);
            let has_rest = own.last().is_some_and(|at| self.decl(*at).has(flags::REST));
            has_rest || own.len() >= needed
        });
        let all = all.cloned().collect::<Vec<_>>();
        let first = all.first()?.clone();
        if all.len() > 1 && all.iter().any(|other| !other.parameters.is_empty()) {
            return None;
        }
        if !matches!(self.types.data(ty), Data::Union(_)) {
            return Some(all);
        }
        // It is one of them, which only helps if they say the same.
        for other in &all[1..] {
            let count = self.parameters_of(&first).len();
            if self.parameters_of(other).len() != count {
                return None;
            }
            for index in 0..count {
                let one = self.parameter_type(&first, index);
                if one != self.parameter_type(other, index) {
                    return None;
                }
            }
        }
        Some(vec![first])
    }

    /// How many parameters a function in the code needs to get.
    fn needed_by(&self, function: At) -> usize {
        let decl = self.decl(function);
        let needed = decl.members.iter().filter(|member| {
            let member = self.decl(function.to(**member));
            !member.has(flags::OPTIONAL | flags::REST) && member.value == NONE
        });
        needed.count()
    }

    /// A function with these type arguments.
    pub(crate) fn instantiated(&mut self, function: Ty, arguments: &[Ty]) -> Ty {
        let function = self.expand(function);
        let Data::Function(decls, env) = self.types.data(function).clone() else {
            return function;
        };
        let mut entries = Vec::new();
        for at in decls.iter() {
            let parameters = &self.decl(*at).type_parameters;
            let parameters = parameters.iter().map(|number| at.to(*number));
            entries.extend(parameters.zip(arguments.iter().copied()));
        }
        let env = self.joined(entries, env);
        self.function(&decls, env)
    }

    // Finding types for type parameters.

    /// The types that some parameters in `target` stand for if it is `source`.
    pub(crate) fn infer_from(
        &mut self,
        parameters: &[At],
        target: Ty,
        source: Ty,
    ) -> Vec<(At, Ty)> {
        if parameters.is_empty() {
            return Vec::new();
        }
        if parameters.len() > MAX_TYPE_PARAMETERS {
            self.cut();
            return Vec::new();
        }
        let mut inference = Inference::new(parameters);
        inference.is_pattern = true;
        self.unify(&mut inference, target, source, 0);
        let mut all = Vec::new();
        for candidates in inference.found() {
            let ty = match candidates.is_empty() {
                true => Ty::UNKNOWN,
                false => self.union(candidates.best().to_vec()),
            };
            all.push((candidates.parameter, ty));
        }
        all
    }

    /// The types that were found for the parameters. Those without one stay as they are, or get
    /// what they are at least if the call is `complete`.
    fn settled(&mut self, inference: &Inference, complete: bool, around: Env) -> Vec<(At, Ty)> {
        let mut entries = Vec::<(At, Ty)>::new();
        for candidates in inference.found() {
            let parameter = candidates.parameter;
            let decl = self.decl(parameter);
            if !candidates.is_empty() {
                let ty = self.type_from(candidates, inference.call);
                entries.push((parameter, ty));
                // Functions in an object can wait for this call to know their types.
                let is_waiting = matches!(
                    *self.types.data(ty),
                    Data::Members(at, _) if self.is_sensitive_decl(at)
                );
                if decl.ty != NONE && ty != Ty::UNKNOWN && !is_waiting {
                    let bound = self.type_at(parameter.to(decl.ty));
                    let env = self.joined(entries.clone(), around);
                    let bound = self.substitute(bound, env);
                    if self.is_assignable(ty, bound) == Some(false) {
                        // Then it is what the parameter is at least.
                        entries.pop();
                        entries.push((parameter, bound));
                    }
                }
            } else if complete {
                let known = match (decl.default_type, decl.ty) {
                    (NONE, NONE) => Ty::UNKNOWN,
                    (NONE, bound) => self.type_at(parameter.to(bound)),
                    (default, _) => self.type_at(parameter.to(default)),
                };
                let ty = match self.types.is_open(known) {
                    true => {
                        let env = self.joined(entries.clone(), around);
                        self.substitute(known, env)
                    }
                    false => known,
                };
                entries.push((parameter, ty));
            }
        }
        entries
    }

    /// What a type parameter is that got these types from a call.
    fn type_from(&mut self, candidates: Candidates<'_>, call: Option<At>) -> Ty {
        let decl = self.decl(candidates.parameter);
        let keeps_literals = match decl.has(flags::CONST) {
            true => Some(true),
            false => self.is_about_literals(candidates.parameter),
        };
        // In an object, a literal can also stay what it is because of what the parameter extends.
        let keeps_inside = match decl.ty {
            _ if decl.has(flags::CONST) => Some(true),
            NONE => Some(false),
            _ => None,
        };
        let best = candidates.best().iter().map(|ty| match keeps_literals {
            Some(true) => *ty,
            Some(false) => self.widen(*ty),
            None if self.widen(*ty) == *ty => *ty,
            None => Ty::UNKNOWN,
        });
        let best = best.collect::<Vec<_>>();
        if candidates.is_taken() {
            return self.narrowest_type(best);
        }
        let ty = self.common_type(best, call, keeps_inside);
        if candidates.taken.is_empty() {
            return ty;
        }
        // It has to be something that the functions take and that all others fit, or else it is what
        // the functions take.
        let mut is_unsure = self.has_strict_functions.is_none();
        let mut is_right = true;
        for given in candidates.given {
            match self.takes_all(ty, *given, call, keeps_inside, LOOSE) {
                Some(fits) => is_right &= fits,
                None => is_unsure = true,
            }
        }
        for taken in candidates.taken.iter().filter(|_| is_right) {
            match self.takes_all(*taken, ty, call, keeps_inside, LOOSE) {
                Some(true) if !is_unsure => return ty,
                Some(false) => {}
                _ => is_unsure = true,
            }
        }
        let taken = self.narrowest_type(candidates.taken.to_vec());
        match is_unsure && is_right {
            true => self.union(vec![ty, taken]),
            false => taken,
        }
    }

    /// The type that fits all others, or all of them together if nobody knows which one does.
    fn narrowest_type(&mut self, all: Vec<Ty>) -> Ty {
        let mut best = all[0];
        if all.len() > MAX_CANDIDATES || !self.spend(all.len()) {
            return Ty::UNKNOWN;
        }
        for other in &all[1..] {
            match self.is_subtype(*other, best) {
                Some(true) => best = *other,
                Some(false) => {}
                None => return self.union(all),
            }
        }
        best
    }

    /// Whether a type takes in another one, which comes from an argument of a call. Literals in an
    /// object can be kept or not.
    pub(crate) fn takes_all(
        &mut self,
        ty: Ty,
        source: Ty,
        call: Option<At>,
        keeps_literals: Option<bool>,
        rules: Rules,
    ) -> Option<bool> {
        let missing = match (rules.missing, call) {
            (Missing::Nowhere, Some(call)) => Missing::InArguments(call),
            (missing, _) => missing,
        };
        let mut found = None;
        for is_widened in [false, true] {
            if keeps_literals == Some(is_widened) {
                continue;
            }
            let rules = Rules {
                missing,
                is_widened,
                ..rules
            };
            let fits = self.relate(source, ty, rules)?;
            if *found.get_or_insert(fits) != fits {
                return None;
            }
        }
        found
    }

    /// Whether what a parameter extends has literals or other simple types. `None` if nobody knows.
    fn is_about_literals(&mut self, parameter: At) -> Option<bool> {
        let bound = self.decl(parameter).ty;
        if bound == NONE {
            return Some(false);
        }
        let ty = self.type_at(parameter.to(bound));
        self.has_literals(ty)
    }

    /// Whether a type has literals or other simple types as its parts. `None` if nobody knows.
    fn has_literals(&mut self, ty: Ty) -> Option<bool> {
        let ty = self.expand(ty);
        let is_simple = |data: &Data, this: &Self| match data {
            Data::String
            | Data::Number
            | Data::Boolean
            | Data::BigInt
            | Data::Symbol
            | Data::Text(_)
            | Data::Digits(_)
            | Data::True
            | Data::False
            | Data::Enum(_)
            | Data::EnumMember(_) => true,
            Data::Node(at, _) => matches!(this.type_node(*at), Type::KeyOf(_)),
            _ => false,
        };
        let parts = match self.types.data(ty) {
            Data::Union(parts) => Rc::clone(parts),
            _ => Rc::new([ty]),
        };
        _ = self.spend(parts.len());
        let mut data = parts.iter().map(|part| self.types.data(*part));
        match data.any(|data| is_simple(data, self)) {
            true => Some(true),
            false => (!parts.contains(&Ty::UNKNOWN)).then_some(false),
        }
    }

    /// Nothing is known about what these parameters stand for.
    fn add_everywhere(&mut self, inference: &mut Inference, target: Ty, ty: Ty) {
        let free = Rc::clone(self.types.free(target));
        _ = self.spend(free.len());
        for parameter in free.iter() {
            inference.add(*parameter, ty);
        }
    }

    fn unify(&mut self, inference: &mut Inference, target: Ty, source: Ty, depth: u32) {
        if depth == 0 {
            // More can be known than for the last argument.
            inference.seen.clear();
        }
        if !inference.is_pattern && !self.types.is_open(target) {
            return;
        }
        if !inference.seen.insert((target, source, inference.rank)) {
            inference.finds += 1;
            return;
        }
        if depth > MAX_INNER {
            // What is further inside could say more, and nobody knows what.
            return self.add_everywhere(inference, target, Ty::UNKNOWN);
        }
        _ = self.spend(1);
        self.deeper((), |this| {
            if this.spend(1) {
                this.unify_parts(inference, target, source, depth + 1);
            }
        });
    }

    fn unify_parts(&mut self, inference: &mut Inference, target: Ty, source: Ty, depth: u32) {
        // The same alias has the same meaning for its arguments.
        if let (Data::Alias(own, arguments), Data::Alias(other, others)) = (
            self.types.data(target).clone(),
            self.types.data(source).clone(),
        ) && own == other
        {
            return self.unify_arguments(inference, own, &arguments, &others, depth);
        }
        let target = self.expand(target);
        if let Data::Parameter(at) = *self.types.data(target) {
            if source != target {
                inference.add(at, source);
            }
            return;
        }
        let source = self.expand(source);
        if matches!(source, Ty::UNKNOWN | Ty::OUTSIDE | Ty::ANY) {
            return self.add_everywhere(inference, target, source);
        }
        if let Data::Choice(_) = self.types.data(source) {
            return self.add_everywhere(inference, target, Ty::UNKNOWN);
        }
        if let Data::Parameter(at) = *self.types.data(source) {
            let bound = self.bound_of(at);
            if bound != Ty::TOP {
                self.unify(inference, target, bound, depth);
            }
            return;
        }
        match self.types.data(target).clone() {
            Data::Named(sym, arguments) => {
                if let Data::Union(parts) = self.types.data(source).clone() {
                    for part in parts.iter() {
                        self.unify(inference, target, *part, depth);
                    }
                    return;
                }
                if let Some(others) = self.as_instance(source, sym) {
                    return self.unify_arguments(inference, sym, &arguments, &others, depth);
                }
                let first = self.decls(sym)[0];
                let name = self.decl(first).name;
                if self.is_library(first) {
                    let is_list = [
                        WORDS.array,
                        WORDS.readonly_array,
                        WORDS.iterable,
                        WORDS.array_like,
                    ];
                    let inner = if is_list.contains(&name) {
                        let element = self.element_of(source);
                        if element == Ty::UNKNOWN && self.property_names(source).is_some() {
                            // An object that is no list.
                            return;
                        }
                        Some(element)
                    } else if name == WORDS.promise || name == WORDS.promise_like {
                        let inner = self.awaited(source);
                        (inner != source).then_some(inner)
                    } else {
                        None
                    };
                    if let (Some(target), Some(inner)) = (arguments.first(), inner) {
                        return self.unify(inference, *target, inner, depth);
                    }
                }
                let signatures = self.signatures(target, false);
                if let Some(signature) = signatures.last().cloned() {
                    return self.unify_functions(inference, &signature, source, false, depth);
                }
                let names = self.some_names(target);
                self.unify_members(inference, target, &names, source, depth);
            }
            Data::Union(parts) => self.unify_union(inference, &parts, source, depth),
            Data::Intersection(parts) => {
                for part in parts.iter() {
                    self.unify(inference, *part, source, depth);
                }
            }
            Data::Function(decls, _) => {
                let is_new = self.decl(decls[0]).kind == DeclKind::ConstructorType;
                let signatures = self.signatures(target, is_new);
                if let Some(signature) = signatures.last().cloned() {
                    self.unify_functions(inference, &signature, source, is_new, depth);
                }
            }
            Data::Tuple(parts) => {
                for (index, (part, is_rest)) in parts.iter().enumerate() {
                    if !self.spend(1) {
                        return;
                    }
                    if *is_rest {
                        let rest = match self.types.data(source).clone() {
                            Data::Tuple(others) => {
                                let others = others.iter().skip(index).copied();
                                self.tuple(others.collect())
                            }
                            _ => source,
                        };
                        // `...T` stands for a list, `...T[]` for its elements.
                        let is_list = matches!(self.types.data(*part), Data::Parameter(_));
                        let rest = if is_list { rest } else { self.element_of(rest) };
                        self.unify(inference, *part, rest, depth);
                        break;
                    }
                    let element = self.element_at(source, index as u32);
                    self.unify(inference, *part, element, depth);
                }
            }
            Data::Members(at, env) => {
                let shape = self.shape(at);
                for (own, is_new) in [(&shape.calls, false), (&shape.constructs, true)] {
                    if own.is_empty() {
                        continue;
                    }
                    let own = self.signatures_of(own, env);
                    if let Some(signature) = own.last() {
                        self.unify_functions(inference, signature, source, is_new, depth);
                    }
                }
                let names = self.some_names(target);
                self.unify_members(inference, target, &names, source, depth);
                if let Some(index) = shape.indexes.first() {
                    let ty = self.type_of_decl(*index);
                    let ty = self.substitute(ty, env);
                    let values = self.values_of(source);
                    self.unify(inference, ty, values, depth);
                }
            }
            Data::Node(at, env) => {
                if let Type::Conditional { yes, no, .. } = *self.type_node(at) {
                    // The source is one of the two results.
                    for branch in [yes, no] {
                        let ty = self.type_at(at.to(branch));
                        let ty = self.substitute(ty, env);
                        // `T extends U ? never : T` says less about `T` than anything else.
                        let is_only = matches!(self.types.data(ty), Data::Parameter(_));
                        let before = inference.lower(if is_only { IN_CONDITION } else { 0 });
                        self.unify(inference, ty, source, depth);
                        inference.rank = before;
                    }
                    return;
                }
                let Type::Mapped {
                    parameter,
                    over,
                    renamed,
                    template,
                    ..
                } = *self.type_node(at)
                else {
                    return;
                };
                let whole = match self.type_node(at.to(over)) {
                    Type::KeyOf(inner) => {
                        let inner = self.type_at(at.to(*inner));
                        Some(self.substitute(inner, env))
                    }
                    _ => None,
                };
                let is_parameter =
                    whole.is_some_and(|ty| matches!(self.types.data(ty), Data::Parameter(_)));
                if !is_parameter && let Some(names) = self.property_names(target) {
                    return self.unify_members(inference, target, &names, source, depth);
                }
                if renamed != NONE {
                    return;
                }
                let over_type = self.type_at(at.to(over));
                let over_type = self.substitute(over_type, env);
                let value = self.type_at(at.to(template));
                let value = self.substitute(value, env);
                if let Some(inner) = whole {
                    let Data::Parameter(wanted) = *self.types.data(inner) else {
                        return;
                    };
                    // `T[K]` for every `K` of `T` is `T`.
                    let is_same = matches!(
                        self.type_node(at.to(template)),
                        Type::Access { object, index }
                            if self.type_at(at.to(*object)) == inner
                                && *self.types.data(self.type_at_known(at.to(*index)))
                                    == Data::Parameter(at.to(parameter))
                    );
                    let before = inference.lower(IN_ALL_MEMBERS);
                    inference.add(wanted, if is_same { source } else { Ty::UNKNOWN });
                    inference.rank = before;
                    return;
                }
                if let Data::Parameter(keys) = *self.types.data(over_type)
                    && inference.parameters.contains(&keys)
                {
                    let names = self.property_names(source);
                    let names = names.map(|names| {
                        let names = names.iter().map(|name| self.types.add(Data::Text(*name)));
                        let names = names.collect();
                        self.union(names)
                    });
                    inference.add(keys, names.unwrap_or(Ty::STRING));
                }
                let values = self.values_of(source);
                self.unify(inference, value, values, depth);
            }
            _ => {}
        }
    }

    /// Compares what the same generic type has for its type parameters.
    fn unify_arguments(
        &mut self,
        inference: &mut Inference,
        sym: Sym,
        arguments: &[Ty],
        others: &[Ty],
        depth: u32,
    ) {
        for (number, (target, source)) in arguments.iter().zip(others).enumerate() {
            if !inference.is_pattern && !self.types.is_open(*target) {
                continue;
            }
            let doubt = self.doubt.get();
            let bit = match self.taken_by(sym).get(number) {
                Some(Some(true)) => IS_TAKEN,
                Some(Some(false)) => {
                    // That is certain, also if something else was left out.
                    self.doubt.set(doubt);
                    0
                }
                Some(None) => {
                    self.cut();
                    0
                }
                None => 0,
            };
            inference.rank ^= bit;
            self.unify(inference, *target, *source, depth);
            inference.rank ^= bit;
        }
    }

    /// Which type parameters only stand where the functions of a type take something, as in
    /// `interface Handler<T> { on: (event: T) => void }`. `None` if nobody knows.
    fn taken_by(&mut self, sym: Sym) -> Rc<[Option<bool>]> {
        self.once(
            |this| &mut this.calls.taken,
            sym,
            Rc::default(),
            |this| this.deeper(Rc::default(), |this| this.find_taken(sym)),
        )
    }

    fn find_taken(&mut self, sym: Sym) -> Rc<[Option<bool>]> {
        let Some(at) = self.decl_with(sym, Meaning::TYPE) else {
            return Rc::default();
        };
        let decl = self.decl(at);
        let count = decl.type_parameters.len();
        if self.is_library(at) || count > MAX_TYPE_PARAMETERS || !self.spend(count) {
            return Rc::default();
        }
        // The type is compared with itself, with any type in place of the parameters.
        let parameters = decl.type_parameters.iter().map(|number| at.to(*number));
        let parameters = parameters.collect::<Vec<_>>();
        let own = parameters.iter().map(|at| self.parameter(*at));
        let own = own.collect::<Vec<_>>();
        let others = vec![Ty::STRING; count];
        let mut inference = Inference::new(&parameters);
        if decl.kind == DeclKind::Alias {
            let target = self.type_at(at.to(decl.ty));
            let env = parameters.iter().copied().zip(others).collect();
            let env = self.types.add_env(env);
            let source = self.substitute(target, env);
            self.unify(&mut inference, target, source, 0);
        } else {
            let (target, source) = (self.named(sym, &own), self.named(sym, &others));
            if let Some(signature) = self.signatures(target, false).last().cloned() {
                self.unify_functions(&mut inference, &signature, source, false, 0);
            }
            let names = self.some_names(target);
            self.unify_members(&mut inference, target, &names, source, 0);
        }
        let is_cut = self.is_cut();
        let found = inference.found().map(|found| match found.given {
            [] if is_cut => None,
            [] => Some(!found.taken.is_empty()),
            _ => Some(false),
        });
        found.collect()
    }

    /// A type at a place that was looked at before.
    fn type_at_known(&self, at: At) -> Ty {
        self.known_type_at(at).unwrap_or(Ty::UNKNOWN)
    }

    /// The types of all members together.
    fn values_of(&mut self, ty: Ty) -> Ty {
        let Some(names) = self.property_names(ty) else {
            return self.access(ty, Ty::STRING);
        };
        _ = self.spend(names.len());
        let values = names.iter().map(|name| self.property_type(ty, *name));
        let values = values.collect::<Vec<_>>();
        match values.is_empty() {
            true => Ty::UNKNOWN,
            false => self.union(values),
        }
    }

    fn unify_members(
        &mut self,
        inference: &mut Inference,
        target: Ty,
        names: &[Name],
        source: Ty,
        depth: u32,
    ) {
        for name in names {
            if !self.spend(1) {
                return;
            }
            let Lookup::Found(own) = self.property(target, *name) else {
                continue;
            };
            let own = self.type_of_member(&own);
            if !inference.is_pattern && !self.types.is_open(own) {
                continue;
            }
            match self.property(source, *name) {
                Lookup::Found(other) => {
                    let other = self.type_of_member(&other);
                    self.unify(inference, own, other, depth);
                }
                Lookup::Unknown => self.add_everywhere(inference, own, Ty::UNKNOWN),
                Lookup::Outside => self.add_everywhere(inference, own, Ty::OUTSIDE),
                // `infer X` stands for `unknown` if nothing says more.
                Lookup::No if inference.is_pattern => {
                    let before = inference.lower(IN_ALL_MEMBERS);
                    self.add_everywhere(inference, own, Ty::TOP);
                    inference.rank = before;
                }
                Lookup::No => {}
            }
        }
    }

    fn unify_union(&mut self, inference: &mut Inference, parts: &Rc<[Ty]>, source: Ty, depth: u32) {
        let sources = match self.types.data(source).clone() {
            Data::Union(parts) => parts.to_vec(),
            _ => vec![source],
        };
        let (mut simple, mut others) = (Vec::new(), Vec::new());
        for part in parts.iter() {
            match *self.types.data(*part) {
                Data::Parameter(at) if inference.parameters.contains(&at) => simple.push(at),
                _ => others.push(*part),
            }
        }
        let mut left = Vec::new();
        for source in sources {
            if !self.spend(others.len() + 1) {
                return;
            }
            if others.contains(&source) {
                continue;
            }
            let finds = inference.finds;
            for other in &others {
                self.unify(inference, *other, source, depth);
            }
            // `T | Promise<T>` takes a promise apart, and everything else as it is.
            let fits = others
                .iter()
                .any(|other| self.types.is_open(*other) && self.is_same_kind(*other, source));
            if inference.finds == finds || !fits {
                left.push(source);
            }
        }
        if left.is_empty() || simple.is_empty() {
            return;
        }
        let ty = self.union(left);
        // Each of several could be all of it.
        let before = inference.lower(if simple.len() > 1 { IN_UNION } else { 0 });
        for parameter in simple {
            inference.add(parameter, ty);
        }
        inference.rank = before;
    }

    /// Whether two types are made in the same way, so that one can stand for the other.
    fn is_same_kind(&mut self, target: Ty, source: Ty) -> bool {
        let target = self.expand(target);
        let source = self.expand(source);
        match (
            self.types.data(target).clone(),
            self.types.data(source).clone(),
        ) {
            (Data::Named(sym, _), _) => {
                let first = self.decls(sym)[0];
                let name = self.decl(first).name;
                let is_promise =
                    self.is_library(first) && (name == WORDS.promise || name == WORDS.promise_like);
                self.as_instance(source, sym).is_some()
                    || (is_promise && self.awaited(source) != source)
                    || (matches!(self.types.data(source), Data::Tuple(_)) && self.is_list(target))
            }
            (Data::Function(..), Data::Function(..)) | (Data::Tuple(_), Data::Tuple(_)) => true,
            (Data::Members(..) | Data::Node(..), Data::Members(..) | Data::Named(..)) => true,
            _ => false,
        }
    }

    pub(crate) fn is_list(&mut self, ty: Ty) -> bool {
        let lists = [WORDS.array, WORDS.readonly_array, WORDS.iterable];
        lists.into_iter().any(|name| {
            let sym = self.global(name);
            sym.is_some_and(|sym| self.as_instance(ty, sym).is_some())
        })
    }

    fn unify_functions(
        &mut self,
        inference: &mut Inference,
        target: &Signature,
        source: Ty,
        is_new: bool,
        depth: u32,
    ) {
        if inference.skips_sensitive && self.is_sensitive_function(source) {
            return;
        }
        let signatures = self.signatures(source, is_new);
        let Some(source) = signatures.last().cloned() else {
            return;
        };
        let own = self.parameters_of(target);
        let others = self.parameters_of(&source);
        let has_type = others.iter().map(|at| !self.decl(*at).has(flags::UNTYPED));
        let has_type = has_type.collect::<Vec<_>>();
        // The parameters of methods can be used in both directions.
        let is_method = target
            .at
            .is_some_and(|at| self.decl(at).kind == DeclKind::Method);
        let is_both = is_method || self.has_strict_functions == Some(false);
        let taken = if is_both { 0 } else { IS_TAKEN };
        for (index, at) in own.iter().enumerate() {
            if self.decl(*at).has(flags::REST) {
                let ty = self.type_of_decl(*at);
                let ty = self.substitute(ty, target.env);
                if has_type.iter().skip(index).all(|has_type| *has_type) {
                    let rest = self.rest_type(&source, index);
                    inference.rank ^= taken;
                    self.unify(inference, ty, rest, depth);
                    inference.rank ^= taken;
                }
                break;
            }
            if has_type.get(index) == Some(&true) {
                let ty = self.parameter_type(target, index);
                let other = self.parameter_type(&source, index);
                inference.rank ^= taken;
                self.unify(inference, ty, other, depth);
                inference.rank ^= taken;
            }
        }
        if let (Some((_, Some(own))), Some((_, Some(other)))) =
            (self.predicate_of(target), self.predicate_of(&source))
        {
            return self.unify(inference, own, other, depth);
        }
        let own = self.result_type(target);
        if inference.is_pattern || self.types.is_open(own) {
            let other = match source.parameters.is_empty() {
                true => self.result_type(&source),
                false => self.result_with(&source, &[]),
            };
            self.unify(inference, own, other, depth);
        }
    }

    // Calls.

    fn call_parts(&self, at: At) -> Option<CallParts<'v>> {
        Some(match self.expr_node(at) {
            Expr::Call {
                callee,
                arguments,
                type_arguments,
                context,
                ..
            } => CallParts {
                callee: at.to(*callee),
                arguments,
                attributes: None,
                type_arguments,
                context: some(*context).map(|context| at.to(context)),
                is_new: false,
            },
            Expr::New {
                callee,
                arguments,
                type_arguments,
                context,
            } => CallParts {
                callee: at.to(*callee),
                arguments,
                attributes: None,
                type_arguments,
                context: some(*context).map(|context| at.to(context)),
                is_new: true,
            },
            Expr::Jsx {
                tag,
                attributes,
                type_arguments,
            } => CallParts {
                callee: at.to(*tag),
                arguments: &[],
                attributes: Some(at.to(*attributes)),
                type_arguments,
                context: None,
                is_new: false,
            },
            _ => return None,
        })
    }

    /// Whether the types in an expression depend on where it is.
    fn is_sensitive(&self, at: At) -> bool {
        let found = self.budget.deeper(|| match self.expr_node(at) {
            Expr::Declared(decl) => self.is_sensitive_decl(at.to(*decl)),
            Expr::Choice { yes, no, .. } => {
                self.is_sensitive(at.to(*yes)) || self.is_sensitive(at.to(*no))
            }
            Expr::Or { left, right } | Expr::And { left, right } => {
                self.is_sensitive(at.to(*left)) || self.is_sensitive(at.to(*right))
            }
            Expr::Array { elements, .. } => {
                let mut elements = elements.iter();
                elements.any(|element| self.is_sensitive(at.to(*element)))
            }
            Expr::Same(inner) => self.is_sensitive(at.to(*inner)),
            _ => false,
        });
        found.unwrap_or(true)
    }

    fn is_sensitive_decl(&self, at: At) -> bool {
        let decl = self.decl(at);
        if !self.spend(decl.members.len()) {
            return true;
        }
        let mut members = decl.members.iter().map(|member| at.to(*member));
        match decl.kind {
            DeclKind::Object => members.any(|member| {
                let own = self.decl(member);
                match own.kind {
                    DeclKind::Property if own.value != NONE => {
                        self.is_sensitive(member.to(own.value))
                    }
                    kind if kind.is_function() => self.is_sensitive_decl(member),
                    _ => false,
                }
            }),
            kind if kind.is_function() => {
                members.any(|member| self.decl(member).has(flags::UNTYPED))
            }
            _ => false,
        }
    }

    fn is_sensitive_function(&mut self, ty: Ty) -> bool {
        match self.types.data(ty).clone() {
            Data::Function(decls, _) => decls.iter().any(|at| {
                let decl = self.decl(*at);
                decl.context != NONE && self.is_sensitive_decl(*at)
            }),
            _ => false,
        }
    }

    /// The type of an argument for a parameter. Arrays are tuples if the parameter wants one.
    fn argument_type(&mut self, argument: At, parameter: Ty) -> Ty {
        if let Expr::Array {
            elements,
            is_const: false,
        } = self.expr_node(argument)
            && elements.len() <= 64
            && self.wants_tuple(parameter)
        {
            let mut parts = Vec::with_capacity(elements.len());
            for element in elements {
                match self.expr_node(argument.to(*element)) {
                    Expr::Spread(inner) => {
                        let inner = self.type_of(argument.to(*inner));
                        parts.push((self.element_of(inner), true));
                    }
                    _ => parts.push((self.type_of(argument.to(*element)), false)),
                }
            }
            return self.tuple(parts);
        }
        self.type_of(argument)
    }

    fn wants_tuple(&mut self, ty: Ty) -> bool {
        let ty = self.expand(ty);
        match self.types.data(ty).clone() {
            Data::Tuple(_) => true,
            Data::Union(parts) => {
                let mut parts = parts.iter();
                parts.any(|part| self.deeper(false, |this| this.wants_tuple(*part)))
            }
            Data::Parameter(at) => {
                let is_const = self.decl(at).has(flags::CONST);
                let bound = self.bound_of(at);
                is_const || self.deeper(false, |this| this.wants_tuple(bound))
            }
            // `{ [K in keyof T]: ... }` for a `T` that is a tuple.
            Data::Node(at, env) => match *self.type_node(at) {
                Type::Mapped { over, .. } => match *self.type_node(at.to(over)) {
                    Type::KeyOf(inner) => {
                        let inner = self.type_at(at.to(inner));
                        let inner = self.substitute(inner, env);
                        self.deeper(false, |this| this.wants_tuple(inner))
                    }
                    _ => false,
                },
                _ => false,
            },
            _ => false,
        }
    }

    /// Whether the number of arguments fits. A spread one can be any number.
    fn takes(&self, signature: &Signature, parts: &CallParts<'_>, call: At) -> bool {
        if parts.attributes.is_some() {
            return true;
        }
        let own = self.parameters_of(signature);
        let needed = self.needed_arguments(signature);
        let has_rest = own.last().is_some_and(|at| self.decl(*at).has(flags::REST));
        let mut arguments = parts.arguments.iter();
        let has_spread =
            arguments.any(|argument| matches!(self.expr_node(call.to(*argument)), Expr::Spread(_)));
        let count = parts.arguments.len();
        has_spread || (count >= needed && (count <= own.len() || has_rest))
    }

    fn choose(&mut self, call: At, callee: Ty) -> Option<Rc<Chosen>> {
        let key = (call, callee);
        self.once(
            |this| &mut this.calls.chosen,
            key,
            None,
            |this| {
                let found = this.deeper(None, |this| this.find_chosen(call, callee));
                found.map(Rc::new)
            },
        )
    }

    fn find_chosen(&mut self, call: At, callee: Ty) -> Option<Chosen> {
        let parts = self.call_parts(call)?;
        let mut signatures = self.signatures(callee, parts.is_new);
        if signatures.is_empty() && parts.attributes.is_some() {
            signatures = self.signatures(callee, true);
        }
        let given = self.types_at(call, parts.type_arguments);
        let fitting = signatures.iter().filter(|signature| {
            self.takes(signature, &parts, call) && signature.parameters.len() >= given.len()
        });
        let mut fitting = fitting.cloned().collect::<Vec<_>>();
        if fitting.is_empty() {
            // Then the rules above are wrong for this call, and only a single way is certain.
            let [only] = &signatures[..] else {
                return None;
            };
            fitting.push(only.clone());
        }
        let is_only = fitting.len() == 1;
        // The flag says that it only counts if none fits best.
        let mut possible = Vec::new();
        let (mut certain, mut fallbacks) = (Vec::new(), Vec::new());
        for signature in fitting {
            if !self.spend(certain.len() + 1) {
                return None;
            }
            if self.is_behind(&signature, &certain) {
                continue;
            }
            let inference = self.first_pass(call, &parts, &signature, &given);
            if is_only {
                possible.push((signature, inference, false));
                break;
            }
            let fits = self.fits(call, &parts, &signature, &inference, INFERRED);
            let is_behind = self.is_behind(&signature, &fallbacks);
            if fits == Some(false) {
                continue;
            }
            if fits.is_none() && !is_behind {
                possible.push((signature, inference, false));
                continue;
            }
            let best = Rules {
                missing: Missing::InArguments(call),
                ..INFERRED
            };
            let is_best = self.fits(call, &parts, &signature, &inference, best);
            if fits.is_some() && is_best == Some(true) {
                certain.extend(signature.at);
            } else if is_behind {
                if is_best == Some(false) {
                    continue;
                }
            } else {
                fallbacks.extend(signature.at);
            }
            possible.push((signature, inference, is_best == Some(false)));
        }
        possible.retain(|(.., is_fallback)| certain.is_empty() || !is_fallback);
        let possible = possible
            .into_iter()
            .map(|(signature, inference, _)| (signature, inference))
            .collect::<Vec<_>>();
        (!possible.is_empty()).then_some(Chosen(possible))
    }

    /// Whether the call means one of the signatures that `certain`ly fit before this one.
    fn is_behind(&self, signature: &Signature, certain: &[At]) -> bool {
        let is_before = |first: &At| signature.at.is_none_or(|at| self.has_order(*first, at));
        certain.iter().any(is_before)
    }

    fn first_pass(
        &mut self,
        call: At,
        parts: &CallParts<'_>,
        signature: &Signature,
        given: &[Ty],
    ) -> Inference {
        _ = self.types.keep(64 * signature.parameters.len());
        let mut inference = Inference::new(&signature.parameters);
        inference.call = Some(call);
        if !given.is_empty() {
            // Written types count, and nothing else is inferred.
            for (candidates, ty) in inference.candidates[0].iter_mut().zip(given) {
                candidates.push(*ty);
            }
            // Those that the list leaves out have defaults.
            let all = self.settled(&inference, true, signature.env);
            for (candidates, (_, ty)) in inference.candidates[0].iter_mut().zip(all) {
                *candidates = vec![ty];
            }
            return inference;
        }
        if inference.parameters.is_empty() {
            return inference;
        }
        inference.skips_sensitive = true;
        let this = self.this_type(signature);
        if self.types.is_open(this)
            && let Expr::Member { object, .. } = self.expr_node(parts.callee)
        {
            let object = self.type_of(call.to(*object));
            self.unify(&mut inference, this, object, 0);
        }
        if let Some(attributes) = parts.attributes {
            let parameter = self.parameter_type(signature, 0);
            let ty = self.type_of_decl(attributes);
            self.unify(&mut inference, parameter, ty, 0);
        }
        for (index, argument) in parts.arguments.iter().enumerate() {
            let argument = call.to(*argument);
            let parameter = self.parameter_type(signature, index);
            if let Expr::Spread(inner) = self.expr_node(argument) {
                let ty = self.type_of(argument.to(*inner));
                let element = self.element_of(ty);
                self.unify(&mut inference, parameter, element, 0);
                break;
            }
            if !self.types.is_open(parameter) {
                continue;
            }
            let ty = self.argument_type(argument, parameter);
            self.unify(&mut inference, parameter, ty, 0);
        }
        self.infer_rest(&mut inference, call, parts, signature, false);
        inference.skips_sensitive = false;
        inference.seen = FxHashSet::default();
        inference
    }

    /// In `f<T extends any[]>(...all: T)`, `T` is a list with the types of all arguments. If one of
    /// them is a function whose types depend on `T`, this waits until the call is `complete`.
    fn infer_rest(
        &mut self,
        inference: &mut Inference,
        call: At,
        parts: &CallParts<'_>,
        signature: &Signature,
        complete: bool,
    ) {
        let own = self.parameters_of(signature);
        let Some(last) = own.last().filter(|at| self.decl(**at).has(flags::REST)) else {
            return;
        };
        let ty = self.type_of_decl(*last);
        let ty = self.substitute(ty, signature.env);
        let Data::Parameter(parameter) = *self.types.data(ty) else {
            return;
        };
        let arguments = parts.arguments.get(own.len() - 1..).unwrap_or_default();
        let mut waiting = arguments.iter();
        let is_waiting = waiting.any(|argument| self.is_sensitive(call.to(*argument)));
        if is_waiting != complete || !inference.parameters.contains(&parameter) {
            return;
        }
        let bound = self.bound_of(parameter);
        let element = self.element_of(bound);
        let keeps_literals = self.has_literals(element);
        let mut all = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let argument = call.to(*argument);
            if let Expr::Spread(inner) = self.expr_node(argument) {
                let ty = self.type_of(argument.to(*inner));
                if arguments.len() == 1 {
                    inference.add(parameter, ty);
                    return;
                }
                all.push((self.element_of(ty), true));
                continue;
            }
            let ty = self.argument_type(argument, element);
            let wide = self.widen(ty);
            let ty = match keeps_literals {
                Some(true) => ty,
                None if wide != ty => Ty::UNKNOWN,
                _ => wide,
            };
            all.push((ty, false));
        }
        let all = self.tuple(all);
        inference.add(parameter, all);
    }

    fn fits(
        &mut self,
        call: At,
        parts: &CallParts<'_>,
        signature: &Signature,
        inference: &Inference,
        rules: Rules,
    ) -> Option<bool> {
        let signature = self.settle(signature, inference);
        let mut is_unsure = self.has_unsure_bounds(&signature, inference);
        for (index, argument) in parts.arguments.iter().enumerate() {
            let argument = call.to(*argument);
            if matches!(self.expr_node(argument), Expr::Spread(_)) {
                is_unsure = true;
                break;
            }
            let parameter = self.parameter_type(&signature, index);
            let fits = match self.is_sensitive(argument) {
                _ if self.has_excess(argument, parameter) => Some(false),
                true => self.could_fit(argument, parameter, rules),
                false => {
                    let ty = self.argument_type(argument, parameter);
                    let ty = self.if_given(ty, self.can_miss(&signature, index));
                    match self.is_no_parameter(ty, parameter, &signature) {
                        true => Some(false),
                        false => self.relate(ty, parameter, rules),
                    }
                }
            };
            match fits {
                Some(true) => {}
                Some(false) => return Some(false),
                None => is_unsure = true,
            }
        }
        (!is_unsure).then_some(true)
    }

    /// Whether a call wants a value of a type parameter from around it, and gets something that
    /// has a type of its own. Whoever calls the code around it can choose another type.
    fn is_no_parameter(&mut self, ty: Ty, wanted: Ty, signature: &Signature) -> bool {
        let wanted = self.expand(wanted);
        let Data::Parameter(at) = *self.types.data(wanted) else {
            return false;
        };
        let ty = self.flat(ty);
        let is_own = matches!(
            self.types.data(ty),
            Data::String
                | Data::Text(_)
                | Data::Number
                | Data::Digits(_)
                | Data::Boolean
                | Data::True
                | Data::False
                | Data::Tuple(_)
                | Data::Members(..)
                | Data::Function(..)
                | Data::Named(..)
        );
        is_own && self.is_listed(at) && !signature.parameters.contains(&at)
    }

    /// Whether something was found for a type parameter that may not be what it has to extend.
    fn has_unsure_bounds(&mut self, signature: &Signature, inference: &Inference) -> bool {
        let found = inference.found().filter(|found| !found.is_empty());
        let found = found.map(|found| found.parameter).collect::<Vec<_>>();
        found.into_iter().any(|parameter| {
            let bound = self.decl(parameter).ty;
            if bound == NONE || !self.spend(1) {
                return false;
            }
            let bound = self.type_at(parameter.to(bound));
            let bound = self.substitute(bound, signature.env);
            let ty = self.types.find(signature.env, parameter);
            let is_unknown = |data: &Data| matches!(data, Data::Unknown);
            ty.is_some_and(|ty| {
                self.has_part(bound, is_unknown) && self.relate(ty, bound, INFERRED).is_none()
            })
        })
    }

    /// Whether an object in the code, or one in it, has a property that the type of a parameter
    /// does not have.
    fn has_excess(&mut self, argument: At, parameter: Ty) -> bool {
        match self.expr_node(argument) {
            Expr::Array { elements, .. } => {
                let parameter = self.non_null(parameter);
                let element = self.element_of(parameter);
                self.spend(elements.len())
                    && elements.iter().any(|part| {
                        self.deeper(false, |this| this.has_excess(argument.to(*part), element))
                    })
            }
            Expr::Declared(object) => {
                let object = argument.to(*object);
                self.decl(object).kind == DeclKind::Object && self.has_other(object, parameter)
            }
            _ => false,
        }
    }

    fn has_other(&mut self, object: At, parameter: Ty) -> bool {
        let shape = self.shape(object);
        let parameter = self.non_null(parameter);
        let mut wanted = FxHashSet::default();
        if !self.collect_names(parameter, &mut wanted) || !self.spend(shape.order.len()) {
            return false;
        }
        shape.order.iter().any(|name| {
            if !wanted.contains(name) {
                return true;
            }
            let Some(own) = shape.instance.get(name).and_then(|own| own.first()) else {
                return false;
            };
            let value = self.decl(*own).value;
            let is_nested = value != NONE
                && match self.expr_node(own.to(value)) {
                    Expr::Array { .. } => true,
                    Expr::Declared(inner) => self.decl(own.to(*inner)).kind == DeclKind::Object,
                    _ => false,
                };
            is_nested && {
                let ty = self.property_type(parameter, *name);
                self.deeper(false, |this| this.has_excess(own.to(value), ty))
            }
        })
    }

    /// The names that an object in the code can have if it has a type. It is `false` if it can
    /// have any.
    fn collect_names(&mut self, ty: Ty, names: &mut FxHashSet<Name>) -> bool {
        let ty = self.expand(ty);
        if let Data::Union(parts) | Data::Intersection(parts) = self.types.data(ty).clone() {
            let mut parts = parts.iter();
            return self.spend(parts.len())
                && parts.all(|part| self.deeper(false, |this| this.collect_names(*part, names)));
        }
        match self.property_names(ty) {
            // Without names it is `{}`, which takes everything.
            Some(own) if !own.is_empty() && self.spend(own.len()) => {
                names.extend(own.iter().copied());
                true
            }
            _ => false,
        }
    }

    /// Whether something with functions whose types are not known yet can be passed for a parameter.
    fn could_fit(&mut self, argument: At, parameter: Ty, rules: Rules) -> Option<bool> {
        let Expr::Declared(decl) = self.expr_node(argument) else {
            return None;
        };
        let decl = argument.to(*decl);
        match self.decl(decl).kind {
            DeclKind::Object => {
                self.deeper(None, |this| this.could_object_fit(decl, parameter, rules))
            }
            kind if kind.is_function() => self.could_function_fit(decl, parameter),
            _ => None,
        }
    }

    fn could_object_fit(&mut self, object: At, parameter: Ty, rules: Rules) -> Option<bool> {
        let parameter = self.non_null(parameter);
        if let Data::Union(parts) = self.types.data(parameter).clone() {
            let mut fits = Some(false);
            for part in parts.iter() {
                match self.deeper(None, |this| this.could_object_fit(object, *part, rules)) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => fits = None,
                }
            }
            return fits;
        }
        let is_called = [false, true]
            .into_iter()
            .any(|is_new| !self.signatures(parameter, is_new).is_empty());
        if is_called || self.is_primitive(parameter) {
            return Some(false);
        }
        let shape = self.shape(object);
        let mut is_unsure = !shape.spreads.is_empty()
            || shape.has_computed
            || self.property_names(parameter).is_none();
        for name in self.some_names(parameter).iter() {
            if !self.spend(1) {
                return None;
            }
            let Lookup::Found(wanted) = self.property(parameter, *name) else {
                is_unsure = true;
                continue;
            };
            let Some(own) = shape.instance.get(name).and_then(|own| own.first()) else {
                let is_missing = shape.spreads.is_empty() && !shape.has_computed;
                if is_missing && !wanted.is_optional {
                    return Some(false);
                }
                continue;
            };
            let can_miss = wanted.is_optional;
            let wanted = self.type_of_member(&wanted);
            let decl = self.decl(*own);
            let fits = match decl.kind {
                DeclKind::Property if decl.value != NONE => {
                    let value = own.to(decl.value);
                    match self.is_sensitive(value) {
                        true => self.could_fit(value, wanted, rules),
                        false => {
                            let ty = self.type_of(value);
                            let ty = self.if_given(ty, can_miss);
                            self.relate(ty, wanted, rules)
                        }
                    }
                }
                kind if kind.is_function() => self.could_function_fit(*own, wanted),
                _ => None,
            };
            match fits {
                Some(true) => {}
                Some(false) => return Some(false),
                None => is_unsure = true,
            }
        }
        (!is_unsure).then_some(true)
    }

    fn could_function_fit(&mut self, function: At, parameter: Ty) -> Option<bool> {
        let parameter = self.non_null(parameter);
        let signatures = self.signatures(parameter, false);
        if signatures.is_empty() {
            return match self.types.data(parameter) {
                _ if self.is_primitive(parameter) => Some(false),
                Data::Named(..) | Data::Members(..) => {
                    // An object without a way to call it.
                    match self.property_names(parameter) {
                        Some(names) if !names.is_empty() => Some(false),
                        _ => None,
                    }
                }
                _ => None,
            };
        };
        let mut fits = Some(false);
        for signature in signatures.iter() {
            match self.could_be_called(function, signature) {
                Some(true) => return Some(true),
                Some(false) => {}
                None => fits = None,
            }
        }
        fits
    }

    /// Whether a type has neither objects nor functions in it.
    fn is_primitive(&self, ty: Ty) -> bool {
        matches!(
            self.types.data(ty),
            Data::String
                | Data::Number
                | Data::Boolean
                | Data::Text(_)
                | Data::Digits(_)
                | Data::True
                | Data::False
                | Data::Never
        )
    }

    /// Whether a function whose types are not known yet can be called like this.
    fn could_be_called(&self, function: At, signature: &Signature) -> Option<bool> {
        let decl = self.decl(function);
        let own = self.parameters_of(signature);
        let has_rest = own.last().is_some_and(|at| self.decl(*at).has(flags::REST));
        if !has_rest && self.needed_by(function) > own.len() {
            return Some(false);
        }
        if !self.has_written_predicate(signature) || self.is_predicate(function.to(decl.ty)) {
            return Some(true);
        }
        // It can have one without saying so, but that depends on the types.
        let result = self.tested_result(function)?;
        let mut own = decl.members.iter().map(|number| function.to(*number));
        match own.any(|parameter| self.is_tested(result, parameter)) {
            true => None,
            false => Some(false),
        }
    }

    /// Whether a function says `asserts x` or `asserts x is T`.
    pub(crate) fn is_assertion(&self, signature: &Signature) -> bool {
        signature.at.is_some_and(|at| {
            let result = self.type_node(at.to(self.decl(at).ty));
            matches!(result, Type::Predicate { asserts: true, .. })
        })
    }

    fn is_predicate(&self, ty: At) -> bool {
        matches!(self.type_node(ty), Type::Predicate { asserts: false, .. })
    }

    fn has_written_predicate(&self, signature: &Signature) -> bool {
        signature
            .at
            .is_some_and(|at| self.is_predicate(at.to(self.decl(at).ty)))
    }

    /// Whether all functions that are passed say about their parameters what the signature wants
    /// to know from them. `None` if it wants nothing.
    fn has_predicates(&mut self, call: At, signature: &Signature) -> Option<bool> {
        let parts = self.call_parts(call)?;
        let mut found = None;
        for (index, argument) in parts.arguments.iter().enumerate() {
            let wanted = self.parameter_type(signature, index);
            let wanted = self.non_null(wanted);
            let wanted = self.signatures(wanted, false);
            if !matches!(&wanted[..], [only] if self.has_written_predicate(only)) {
                continue;
            }
            let given = self.type_of(call.to(*argument));
            let given = self.signatures(given, false);
            let given = given.iter().map(|given| self.predicate_of(given).is_some());
            let given = given.collect::<Vec<_>>();
            if !given.is_empty() && !given.contains(&true) {
                return Some(false);
            }
            found = Some(true);
        }
        found
    }

    /// What is known about the type parameters of an overload before an argument whose types
    /// depend on them.
    fn inferred_before(
        &mut self,
        call: At,
        callee: Ty,
        overload: u32,
        index: u32,
    ) -> Option<Rc<Inference>> {
        let key = (call, callee, overload, index);
        self.once(
            |this| &mut this.calls.inferred,
            key,
            None,
            |this| {
                let found = this.find_inferred_before(call, callee, overload, index);
                found.map(Rc::new)
            },
        )
    }

    fn find_inferred_before(
        &mut self,
        call: At,
        callee: Ty,
        overload: u32,
        index: u32,
    ) -> Option<Inference> {
        let chosen = self.choose(call, callee)?;
        let (signature, inference) = chosen.0.get(overload as usize)?;
        _ = self
            .types
            .keep(64 * inference.parameters.len() + 4 * inference.count());
        let mut inference = inference.clone();
        let parts = self.call_parts(call)?;
        if !inference.parameters.is_empty() && parts.type_arguments.is_empty() {
            for (number, argument) in parts.arguments.iter().enumerate().take(index as usize) {
                let argument = call.to(*argument);
                if !self.is_sensitive(argument) || !self.spend(1) {
                    continue;
                }
                let parameter = self.parameter_type(signature, number);
                let ty = self.argument_type(argument, parameter);
                self.unify(&mut inference, parameter, ty, 0);
            }
            if index == u32::MAX {
                self.infer_rest(&mut inference, call, &parts, signature, true);
            }
            if let Some(context) = parts.context {
                self.infer_from_result(&mut inference, signature, context);
            }
        }
        inference.seen = FxHashSet::default();
        Some(inference)
    }

    /// Finds types for parameters that no argument says something about, from what the result is
    /// expected to be.
    fn infer_from_result(&mut self, inference: &mut Inference, signature: &Signature, at: At) {
        let missing = inference.found();
        let missing = missing.filter(|candidates| candidates.is_empty());
        let missing = missing.map(|candidates| candidates.parameter);
        let missing = missing.collect::<Vec<_>>();
        if missing.is_empty() {
            return;
        }
        let result = self.result_type(signature);
        let free = Rc::clone(self.types.free(result));
        if !missing.iter().any(|parameter| free.contains(parameter)) {
            return;
        }
        let (expected, is_circular) = self.watch_circles(|this| this.context_type(at));
        if is_circular || self.types.is_open(expected) {
            // It is expected by something that waits for this call.
            return;
        }
        let mut own = Inference::new(&missing);
        self.unify(&mut own, result, expected, 0);
        for candidates in own.found() {
            let parameter = candidates.parameter;
            let mut all = candidates.best().iter();
            if all.any(|ty| *ty == Ty::UNKNOWN) && self.decl(parameter).default_type != NONE {
                // Often it waits for this call, and then the default counts.
                continue;
            }
            for ty in candidates.best() {
                inference.add(parameter, *ty);
            }
            if !candidates.is_empty() {
                inference.expected.push(parameter);
            }
        }
    }

    fn callee_type(&mut self, parts: &CallParts<'_>) -> Ty {
        let ty = self.type_of(parts.callee);
        self.non_null(ty)
    }

    /// What type an argument is expected to have.
    pub(crate) fn argument_context(&mut self, call: At, index: u32) -> Ty {
        let Some(parts) = self.call_parts(call) else {
            return Ty::UNKNOWN;
        };
        if parts.attributes.is_some()
            && let Expr::Text(tag) = *self.expr_node(parts.callee)
        {
            let all = self.jsx_type(WORDS.intrinsic_elements);
            return self.property_type(all, tag);
        }
        let callee = self.callee_type(&parts);
        let (callees, is_choice) = match self.types.data(callee).clone() {
            Data::Union(parts) => (parts.to_vec(), false),
            Data::Choice(parts) => (parts.to_vec(), true),
            _ => (vec![callee], false),
        };
        if callees.len() > MAX_CALLEES {
            return Ty::UNKNOWN;
        }
        let mut all = Vec::new();
        for callee in callees {
            let Some(chosen) = self.choose(call, callee) else {
                continue;
            };
            let mut overloads = chosen.0.iter();
            let first = overloads.next().map(|(signature, _)| signature.clone());
            let Some(first) = first else {
                continue;
            };
            let ty = self.parameter_type(&first, index as usize);
            let is_same =
                overloads.all(|(other, _)| self.parameter_type(other, index as usize) == ty);
            let count = if is_same { 1 } else { chosen.0.len() };
            let mut possible = Vec::with_capacity(count);
            for (number, (signature, _)) in chosen.0.iter().enumerate().take(count) {
                let inference = self.inferred_before(call, callee, number as u32, index);
                let Some(inference) = inference else {
                    continue;
                };
                let mut entries = self.settled(&inference, false, signature.env);
                let mut waiting = Vec::new();
                if parts.type_arguments.is_empty()
                    && let Some(argument) = parts.arguments.get(index as usize)
                {
                    let argument = call.to(*argument);
                    if let Some(own) = self.decided_by(signature, &inference, argument, index) {
                        self.calls.own.insert((call, index));
                        waiting.push(own);
                    } else if self.is_sensitive(argument) {
                        let mut inside = entries.iter();
                        while let Some((parameter, ty)) = inside.next()
                            && self.spend(1)
                        {
                            if self.decl(*parameter).ty != NONE
                                && let Data::Members(at, _) = *self.types.data(*ty)
                                && self.is_in_arguments(at, call, Some(index)) == Some(true)
                                && self.is_sensitive_decl(at)
                            {
                                waiting.push(*parameter);
                            }
                        }
                    }
                }
                if !waiting.is_empty() {
                    entries.retain(|(parameter, _)| !waiting.contains(parameter));
                    let known = entries.iter().map(|(parameter, _)| *parameter);
                    let known = known.collect::<Vec<_>>();
                    let others = signature.parameters.iter().filter(|at| !known.contains(at));
                    let others = others.map(|at| (*at, Ty::UNKNOWN));
                    let all = entries.iter().copied().chain(others).collect();
                    let env = self.joined(all, signature.env);
                    for own in waiting {
                        let bound = self.bound_of(own);
                        entries.push((own, self.substitute(bound, env)));
                    }
                }
                let signature = Signature {
                    env: self.joined(entries, signature.env),
                    ..signature.clone()
                };
                let ty = self.parameter_type(&signature, index as usize);
                let is_component = parts.attributes.is_some() && signature.result.is_some();
                possible.push(match ty {
                    // A component without a constructor tells its attributes as `props`.
                    Ty::UNKNOWN if is_component => {
                        let instance = self.result_type(&signature);
                        self.property_type(instance, WORDS.props)
                    }
                    ty => ty,
                });
            }
            all.push(self.choice(possible));
        }
        match all.is_empty() {
            true => Ty::UNKNOWN,
            false if is_choice => self.choice(all),
            // It has to fit all of them.
            false => self.intersection(all),
        }
    }

    /// The type parameter that an argument stands for, if nothing else says what it is. Then only
    /// what the parameter extends is expected for the argument.
    fn decided_by(
        &mut self,
        signature: &Signature,
        inference: &Inference,
        argument: At,
        index: u32,
    ) -> Option<At> {
        let ty = self.parameter_type(signature, index as usize);
        let ty = self.non_null(ty);
        let inner = if self.is_list(ty) {
            self.element_of(ty)
        } else {
            ty
        };
        let Data::Parameter(own) = *self.types.data(inner) else {
            return None;
        };
        if !signature.parameters.contains(&own) || self.decl(own).ty == NONE {
            return None;
        }
        self.is_only_from(inference, own, ty, argument)
            .then_some(own)
    }

    /// Whether nothing but an argument says what a type parameter is. What is expected for the
    /// result counts less than any argument.
    fn is_only_from(&mut self, inference: &Inference, own: At, ty: Ty, argument: At) -> bool {
        if inference.expected.contains(&own) {
            return true;
        }
        let mut alone = Inference::new(&[own]);
        let given = self.argument_type(argument, ty);
        self.unify(&mut alone, ty, given, 0);
        let mut found = inference.found();
        let found = found.find(|found| found.parameter == own);
        let (Some(all), Some(own_types)) = (found, alone.found().next()) else {
            return false;
        };
        let is_own = |ty: Ty| own_types.all().any(|own| own == ty);
        all.all().all(is_own)
    }

    /// Whether an object is a part of an argument or of a new member of a function, and decides its
    /// type itself. Then its properties are declared there, and not in the type that is expected.
    pub(crate) fn is_decided_here(&mut self, context: At) -> bool {
        match self.place_of(context) {
            Some(Place::Argument { call, index, path }) => {
                self.calls.own.contains(&(call, index)) || self.decides(call, index, &path)
            }
            Some(Place::Target(target)) => self.is_added(target),
            None => false,
        }
    }

    fn place_of(&self, context: At) -> Option<Place> {
        let mut context = context;
        let mut path = Vec::new();
        while self.spend(1) {
            let next = match *self.context_node(context) {
                Context::Argument { call, index } => {
                    let call = context.to(call);
                    return Some(Place::Argument { call, index, path });
                }
                Context::Object { context, .. } => context,
                Context::Property { object, .. } => object,
                Context::Element { array, .. } => array,
                Context::Result(function) => {
                    let function = self.decl(context.to(function));
                    match function.ty {
                        NONE => function.context,
                        _ => return None,
                    }
                }
                Context::Target(target) => return Some(Place::Target(context.to(target))),
                Context::Type(_) => return None,
            };
            if next == NONE {
                return None;
            }
            if path.len() == MAX_INNER as usize {
                self.cut();
                return None;
            }
            path.push(context);
            context = context.to(next);
        }
        None
    }

    /// The types that take in an object that decides a type parameter, like the declared type of
    /// `one` in `list.map(it => it ? { a: 1 } : one)`.
    pub(crate) fn takers(&mut self, context: At, object: At) -> Option<Ty> {
        let Some(Place::Argument { call, index, path }) = self.place_of(context) else {
            return None;
        };
        let parts = self.call_parts(call)?;
        let callee = self.callee_type(&parts);
        let chosen = self.choose(call, callee)?;
        let [(signature, _)] = &chosen.0[..] else {
            return None;
        };
        let whole = self.parameter_type(signature, index as usize);
        let (own, _, steps) = self.parameter_at(signature, whole, &path)?;
        let before = self.inferred_before(call, callee, 0, index)?;
        let keeps_literals = before.expected.contains(&own);
        let inference = self.inferred_before(call, callee, 0, u32::MAX)?;
        let mut found = inference.found();
        let candidates = found.find(|found| found.parameter == own)?;
        let given = self.union(candidates.given.to_vec());
        let (ty, is_open) = self.follow(given, path.iter().rev().skip(steps))?;
        let parts = match self.types.data(ty).clone() {
            Data::Union(parts) => parts,
            _ => Rc::new([ty]),
        };
        let is_first = self.is_in_first_list(object, &path);
        let own = self.type_of_decl(object);
        let mut all = Vec::new();
        for part in parts.iter() {
            if !self.spend(1) {
                return Some(Ty::UNKNOWN);
            }
            match self.takes_in(*part, object, keeps_literals) {
                Some(true) if !(is_first && self.is_like(*part, own, false)) => all.push(*part),
                Some(_) => {}
                None => return Some(Ty::UNKNOWN),
            }
        }
        if all.is_empty() {
            return is_open.then_some(Ty::UNKNOWN);
        }
        let all = self.union(all);
        Some(self.fitting(all, object))
    }

    /// Whether an object is in the first list of `() => a ? [{ b: 1 }] : [c]`. If the types of the
    /// lists have the same members, TypeScript keeps the first one there, and nowhere else.
    fn is_in_first_list(&self, object: At, path: &[At]) -> bool {
        let mut functions = path.iter().filter_map(|at| match self.context_node(*at) {
            Context::Result(function) => Some(at.to(*function)),
            _ => None,
        });
        let Some(function) = functions.next() else {
            return false;
        };
        let decl = self.decl(function);
        let [result] = decl.results[..] else {
            return false;
        };
        let Expr::Choice { yes, no, .. } = *self.expr_node(function.to(result)) else {
            return false;
        };
        let (Expr::Array { elements, .. }, Expr::Array { .. }) = (
            self.expr_node(function.to(yes)),
            self.expr_node(function.to(no)),
        ) else {
            return false;
        };
        let mut elements = elements
            .iter()
            .map(|part| self.expr_node(function.to(*part)));
        decl.has(flags::EXPRESSION)
            && self.spend(elements.len())
            && elements.any(|part| matches!(part, Expr::Declared(at) if function.to(*at) == object))
    }

    /// What else is expected for an object that decides a type parameter, like `Settings` for
    /// `T & Settings`.
    pub(crate) fn beside(&mut self, context: At) -> Option<(Ty, bool)> {
        let Some(Place::Argument { call, index, path }) = self.place_of(context) else {
            return None;
        };
        let parts = self.call_parts(call)?;
        let callee = self.callee_type(&parts);
        let chosen = self.choose(call, callee)?;
        let mut all = Vec::with_capacity(chosen.0.len());
        let mut is_open = false;
        for (number, (signature, _)) in chosen.0.iter().enumerate() {
            let whole = self.parameter_type(signature, index as usize);
            let found = self.parameter_at(signature, whole, &path);
            let Some((_, others, steps)) = found.filter(|(_, others, _)| !others.is_empty()) else {
                continue;
            };
            let inference = self.inferred_before(call, callee, number as u32, u32::MAX)?;
            let entries = self.settled(&inference, false, signature.env);
            let env = self.joined(entries, signature.env);
            let others = others.into_iter().map(|ty| self.substitute(ty, env));
            let others = others.collect();
            let ty = self.intersection(others);
            let (ty, is_unsure) = self.follow(ty, path.iter().rev().skip(steps))?;
            is_open |= is_unsure;
            all.push(ty);
        }
        match all.is_empty() {
            true => None,
            false => Some((self.choice(all), is_open)),
        }
    }

    /// Whether an assignment adds a member to a function, as in `Menu.Item = Item`.
    fn is_added(&mut self, target: At) -> bool {
        let Expr::Member { object, name, .. } = *self.expr_node(target) else {
            return false;
        };
        let object = self.type_of(target.to(object));
        matches!(self.types.data(object), Data::Function(..))
            && matches!(self.property(object, name), Lookup::No | Lookup::Unknown)
    }

    /// Whether an argument decides what a type parameter is that stands at a place in it, as in
    /// `list.map(() => ({ a: 1 }))`. The path to the place starts with what is inside.
    fn decides(&mut self, call: At, index: u32, path: &[At]) -> bool {
        let Some(parts) = self.call_parts(call) else {
            return false;
        };
        let Some(argument) = parts.arguments.get(index as usize) else {
            return false;
        };
        if !parts.type_arguments.is_empty() {
            return false;
        }
        let callee = self.callee_type(&parts);
        let Some(chosen) = self.choose(call, callee) else {
            return false;
        };
        chosen.0.iter().enumerate().all(|(number, (signature, _))| {
            let whole = self.parameter_type(signature, index as usize);
            let Some((own, ..)) = self.parameter_at(signature, whole, path) else {
                return false;
            };
            let inference = self.inferred_before(call, callee, number as u32, index);
            inference.is_some_and(|inference| {
                self.is_only_from(&inference, own, whole, call.to(*argument))
            })
        })
    }

    /// The type parameter of a signature that stands at a place in the type of an argument, what
    /// stands beside it, and how many steps lead to it.
    fn parameter_at(
        &mut self,
        signature: &Signature,
        ty: Ty,
        path: &[At],
    ) -> Option<(At, Vec<Ty>, usize)> {
        let mut ty = ty;
        for (steps, step) in path.iter().rev().enumerate() {
            // A list that is passed for `T | T[]` is not a `T`.
            if let Context::Element { .. } = self.context_node(*step)
                && let Data::Union(parts) = self.types.data(ty).clone()
                && self.spend(parts.len())
            {
                let mut lists = parts.to_vec();
                lists.retain(|part| self.is_list(*part));
                if !lists.is_empty() {
                    ty = self.union(lists);
                }
            }
            // What is further inside belongs to it as well.
            let found = self.parameter_in(signature, ty);
            if !self.spend(1) || found.is_some() {
                return found.map(|(found, others)| (found, others, steps));
            }
            ty = self.step(ty, *step)?;
        }
        let found = self.parameter_in(signature, ty);
        found.map(|(found, others)| (found, others, path.len()))
    }

    /// The type of a part of something at the end of a path, and whether something that nobody
    /// knows could say more about it.
    fn follow<'p>(&mut self, ty: Ty, path: impl Iterator<Item = &'p At>) -> Option<(Ty, bool)> {
        let mut ty = ty;
        let mut is_open = false;
        for step in path {
            if let Context::Property { name, .. } = *self.context_node(*step) {
                let object = self.non_null(ty);
                let object = self.expand(object);
                let found = self.property(object, name);
                is_open |= matches!(found, Lookup::Found(member) if member.is_open);
            }
            let Some(next) = self.step(ty, *step) else {
                // Nobody knows whether it is a function either.
                return (is_open || ty == Ty::UNKNOWN).then_some((Ty::UNKNOWN, true));
            };
            ty = next;
        }
        Some((ty, is_open))
    }

    /// The type of a part of something, as a context leads to it.
    fn step(&mut self, ty: Ty, step: At) -> Option<Ty> {
        let ty = self.non_null(ty);
        Some(match *self.context_node(step) {
            Context::Property { name, .. } => self.property_type(ty, name),
            Context::Element { index, .. } => self.element_at(ty, index),
            Context::Result(function) => {
                let signatures = self.signatures(ty, false);
                let [only] = &signatures[..] else {
                    return None;
                };
                let result = self.result_type(only);
                match self.decl(step.to(function)).has(flags::ASYNC) {
                    true => self.awaited(result),
                    false => result,
                }
            }
            _ => ty,
        })
    }

    /// The type parameter of a signature that a type is, or that is a part of a union or of
    /// `T & Settings`, and `Settings`. There, `T` has all members of an object that is passed.
    fn parameter_in(&mut self, signature: &Signature, ty: Ty) -> Option<(At, Vec<Ty>)> {
        let ty = self.non_null(ty);
        let parts = match self.types.data(ty).clone() {
            Data::Union(parts) => parts,
            _ => Rc::new([ty]),
        };
        let own = |this: &Self, part: Ty| match *this.types.data(part) {
            Data::Parameter(at) if signature.parameters.contains(&at) => Some(at),
            _ => None,
        };
        for part in parts.iter() {
            if !self.spend(1) {
                break;
            }
            let part = self.expand(*part);
            if let Some(found) = own(self, part) {
                return Some((found, Vec::new()));
            }
            if let Data::Intersection(inner) = self.types.data(part).clone()
                && self.spend(inner.len())
            {
                let mut found = None;
                let mut others = inner.to_vec();
                others.retain(|part| {
                    let part = self.expand(*part);
                    let own = own(self, part);
                    found = found.or(own);
                    own.is_none()
                });
                if let Some(found) = found {
                    return Some((found, others));
                }
            }
        }
        None
    }

    pub(crate) fn call_result(&mut self, call: At) -> Ty {
        let Some(parts) = self.call_parts(call) else {
            return Ty::UNKNOWN;
        };
        if !parts.is_new && matches!(self.expr_node(parts.callee), Expr::Super(_)) {
            return Ty::VOID;
        }
        let callee = self.callee_type(&parts);
        if let Expr::Call {
            is_loading: true, ..
        } = self.expr_node(call)
            && (callee == Ty::UNKNOWN || self.is_plain(callee))
        {
            self.add_doubt(Doubt::Unread);
            return Ty::UNKNOWN;
        }
        let (callees, is_choice) = match self.types.data(callee).clone() {
            Data::Union(parts) => (parts.to_vec(), false),
            Data::Choice(parts) => (parts.to_vec(), true),
            _ => (vec![callee], false),
        };
        if callees.len() > MAX_CALLEES {
            return Ty::UNKNOWN;
        }
        let mut all = Vec::new();
        for callee in callees {
            let ty = match callee {
                Ty::ANY => Ty::ANY,
                Ty::OUTSIDE => {
                    let mut types = self.types_at(call, parts.type_arguments);
                    for argument in parts.arguments {
                        types.push(self.type_of(call.to(*argument)));
                    }
                    self.outside_with(&types)
                }
                callee => match self.plain_class(callee).filter(|_| parts.is_new) {
                    Some(sym) => self.named(sym, &[]),
                    None => self.result_for(call, callee),
                },
            };
            all.push(ty);
        }
        let result = match all[..] {
            [only] => only,
            _ if is_choice => self.choice(all),
            _ => self.merged(all),
        };
        let is_missing = match (self.expr_node(call), self.expr_node(parts.callee)) {
            (Expr::Call { is_chain: true, .. }, _) => {
                let callee = self.type_of(parts.callee);
                self.can_be_nothing(callee)
            }
            (
                _,
                Expr::Member {
                    object,
                    is_chain: true,
                    ..
                },
            ) => {
                let object = self.type_of(call.to(*object));
                self.can_be_nothing(object)
            }
            _ => false,
        };
        self.or_nothing(result, is_missing)
    }

    /// The class that a value is, if all of its constructors make the same type.
    fn plain_class(&self, value: Ty) -> Option<Sym> {
        let Data::Value(sym) = *self.types.data(value) else {
            return None;
        };
        let decl = self.decl(self.decl_with(sym, Meaning::VALUE)?);
        (decl.kind == DeclKind::Class && decl.type_parameters.is_empty()).then_some(sym)
    }

    fn result_for(&mut self, call: At, callee: Ty) -> Ty {
        let mut all = Vec::new();
        for signature in self.settled_overloads(call, callee) {
            // `this` is what the method was called on, which the lookup already put in.
            all.push(self.result_type(&signature));
        }
        self.choice(all)
    }

    /// The signature of a call, if there is only one that it can mean, with all types in it.
    pub(crate) fn called_signature(&mut self, call: At) -> Option<Signature> {
        let parts = self.call_parts(call)?;
        let callee = self.callee_type(&parts);
        let mut all = self.settled_overloads(call, callee);
        let only = all.pop();
        only.filter(|_| all.is_empty())
    }

    /// Whether nothing runs after a call, because the function says that it returns `never`.
    pub(crate) fn never_returns(&mut self, call: At) -> bool {
        let Some(parts) = self.call_parts(call) else {
            return false;
        };
        let callee = self.callee_type(&parts);
        let says_never = |this: &Self, signature: &Signature| {
            signature.at.is_some_and(|at| {
                let result = this.type_node(at.to(this.decl(at).ty));
                matches!(result, Type::Keyword(Keyword::Never))
            })
        };
        let all = self.signatures(callee, false);
        let count = all.iter().filter(|one| says_never(self, one)).count();
        match count {
            0 => false,
            count if count == all.len() => true,
            _ => {
                let called = self.called_signature(call);
                called.is_some_and(|signature| says_never(self, &signature))
            }
        }
    }

    /// The overloads that a call can mean, with all types in them.
    fn settled_overloads(&mut self, call: At, callee: Ty) -> Vec<Signature> {
        let Some(chosen) = self.choose(call, callee) else {
            return Vec::new();
        };
        let mut all = Vec::with_capacity(chosen.0.len());
        let mut certain = Vec::new();
        for (number, (signature, _)) in chosen.0.iter().enumerate() {
            // Overloads are tried in their order.
            if !self.spend(certain.len()) || self.is_behind(signature, &certain) {
                continue;
            }
            let inference = self.inferred_before(call, callee, number as u32, u32::MAX);
            let Some(inference) = inference else {
                continue;
            };
            let signature = self.settle(signature, &inference);
            let fits = match chosen.0.len() {
                1 => None,
                _ => self.has_predicates(call, &signature),
            };
            if fits == Some(true) {
                certain.extend(signature.at);
            }
            if fits != Some(false) {
                all.push(signature);
            }
        }
        all
    }

    // Comparing types.

    /// Whether a value of a type can be used as another. `None` if that is not certain.
    pub(crate) fn is_assignable(&mut self, source: Ty, target: Ty) -> Option<bool> {
        self.relate(source, target, LOOSE)
    }

    /// Whether a type has everything that another has, even what is optional there.
    pub(crate) fn is_subtype(&mut self, source: Ty, target: Ty) -> Option<bool> {
        let rules = Rules {
            missing: Missing::Nowhere,
            ..LOOSE
        };
        self.relate(source, target, rules)
    }

    /// Like [`Self::is_subtype`] for an object in the code. What is optional can be missing there.
    pub(crate) fn has_all_of(&mut self, object: At, target: Ty) -> Option<bool> {
        let source = self.type_of_decl(object);
        let rules = Rules {
            missing: Missing::In(object),
            ..LOOSE
        };
        self.relate(source, target, rules)
    }

    fn relate(&mut self, source: Ty, target: Ty, rules: Rules) -> Option<bool> {
        if source == target {
            return (rules.inferred || self.is_known(source)).then_some(true);
        }
        if self.calls.comparing >= MAX_COMPARED {
            return None;
        }
        // Types that contain themselves fit if everything else does.
        let key = (source, target, rules);
        self.calls.comparing += 1;
        let fits = self.once(
            |this| &mut this.calls.assignable,
            key,
            Some(true),
            |this| {
                this.deeper(None, |this| {
                    this.spend(1).then(|| this.compare(source, target, rules))?
                })
            },
        );
        self.calls.comparing -= 1;
        fits
    }

    /// Whether a type is the same wherever it stands. Two types that nobody knows can differ.
    fn is_known(&mut self, ty: Ty) -> bool {
        !self.has_part(ty, |data| {
            matches!(data, Data::Unknown | Data::Outside | Data::Choice(_))
        })
    }

    /// Whether a type or one that it is made of is of a kind, or it is too long to tell.
    fn has_part(&mut self, ty: Ty, is_kind: fn(&Data) -> bool) -> bool {
        let data = self.types.data(ty);
        if is_kind(data) {
            return true;
        }
        let parts = match data {
            Data::Named(_, parts)
            | Data::Alias(_, parts)
            | Data::Union(parts)
            | Data::Intersection(parts) => Rc::clone(parts),
            Data::Tuple(parts) => parts.iter().map(|(part, _)| *part).collect(),
            _ => return false,
        };
        let mut parts = parts.iter();
        parts.any(|part| !self.spend(1) || self.deeper(true, |this| this.has_part(*part, is_kind)))
    }

    /// Whether an object can be several parts of a union at once, like `{ kind: "a" | "b" }`. It
    /// can fit the union without fitting any part of it.
    fn has_variants(&mut self, ty: Ty, union: Ty) -> bool {
        match *self.types.data(ty) {
            Data::Members(..) | Data::Intersection(_) | Data::Node(..) => {}
            Data::Named(sym, _) if !self.is_library(self.decls(sym)[0]) => {}
            _ => return false,
        }
        let names = self.some_names(ty);
        if names.iter().any(|name| self.is_nowhere(ty, *name, union)) {
            return false;
        }
        let is_open = self.property_names(ty).is_none();
        is_open
            || names.iter().any(|name| {
                let ty = self.property_type(ty, *name);
                let ty = self.expand(ty);
                self.spend(1)
                    && matches!(self.types.data(ty), Data::Union(_) | Data::Boolean)
                    && self.differs(union, *name)
                    && self.tells_apart(union, *name)
            })
    }

    /// Whether a member can have a value that it cannot have in any part of a union.
    fn is_nowhere(&mut self, ty: Ty, name: Name, union: Ty) -> bool {
        let Data::Union(parts) = self.types.data(union).clone() else {
            return false;
        };
        let own = self.property_type(ty, name);
        let own = self.flat(own);
        let Data::Union(values) = self.types.data(own).clone() else {
            return false;
        };
        if !self.spend(values.len() * parts.len()) {
            return false;
        }
        values.iter().any(|value| {
            parts.iter().all(|part| match self.property(*part, name) {
                Lookup::Found(wanted) if !wanted.is_optional => {
                    let wanted = self.type_of_member(&wanted);
                    self.relate(*value, wanted, INFERRED) == Some(false)
                }
                _ => false,
            })
        })
    }

    /// Whether a member is not the same in every part of a union.
    fn differs(&mut self, union: Ty, name: Name) -> bool {
        let Data::Union(parts) = self.types.data(union).clone() else {
            return false;
        };
        let mut first = None;
        for part in parts.iter() {
            let own = match self.property(*part, name) {
                _ if !self.spend(1) => return true,
                Lookup::Unknown | Lookup::Outside => return true,
                Lookup::No => None,
                Lookup::Found(member) => Some(self.type_of_member(&member)),
            };
            if own == Some(Ty::UNKNOWN) || *first.get_or_insert(own) != own {
                return true;
            }
        }
        false
    }

    /// Whether everything about the members of a type is known from its members.
    pub(crate) fn has_members(&mut self, ty: Ty) -> bool {
        let ty = self.expand(ty);
        match self.types.data(ty).clone() {
            Data::Members(..) | Data::Named(..) => true,
            Data::Node(at, _) => matches!(self.type_node(at), Type::Mapped { .. }),
            Data::Intersection(parts) => {
                self.spend(parts.len())
                    && self.deeper(false, |this| {
                        parts.iter().all(|part| this.has_members(*part))
                    })
            }
            _ => false,
        }
    }

    /// `A & C | B & C` for `(A | B) & C`, if that is not much.
    fn with_few_variants(&mut self, ty: Ty) -> Ty {
        let Data::Intersection(parts) = self.types.data(ty).clone() else {
            return ty;
        };
        let mut count = 1;
        for part in parts.iter() {
            let part = self.expand(*part);
            if let Data::Union(inner) = self.types.data(part) {
                count *= inner.len();
            }
            if count > MAX_VARIANTS || !self.spend(1) {
                return ty;
            }
        }
        if count > 1 { self.flat(ty) } else { ty }
    }

    fn compare(&mut self, source: Ty, target: Ty, mut rules: Rules) -> Option<bool> {
        let source = self.expand(source);
        let source = self.with_few_variants(source);
        let target = self.expand(target);
        let is_part = std::mem::take(&mut rules.is_part);
        if source == target {
            return (rules.inferred || self.is_known(source)).then_some(true);
        }
        let all = |results: &mut dyn Iterator<Item = Option<bool>>| {
            let mut is_unsure = false;
            for result in results {
                match result {
                    Some(true) => {}
                    Some(false) => return Some(false),
                    None => is_unsure = true,
                }
            }
            (!is_unsure).then_some(true)
        };
        let any = |results: &mut dyn Iterator<Item = Option<bool>>| {
            let mut is_unsure = false;
            for result in results {
                match result {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => is_unsure = true,
                }
            }
            if is_unsure { None } else { Some(false) }
        };
        let (own, other) = (
            self.types.data(source).clone(),
            self.types.data(target).clone(),
        );
        match (&own, &other) {
            (_, Data::Top | Data::Any) | (Data::Never, _) => return Some(true),
            (Data::Unknown | Data::Outside | Data::Any | Data::Choice(_), _)
            | (_, Data::Unknown | Data::Outside | Data::Choice(_)) => return None,
            // What `infer` declares takes everything.
            (_, Data::Parameter(at)) if !self.is_listed(*at) => return Some(true),
            (Data::Union(parts), _) => {
                let mut parts = parts.iter();
                return all(&mut parts.by_ref().map(|part| self.relate(*part, target, rules)));
            }
            (Data::Intersection(_), Data::Never) => return self.is_empty(source),
            (Data::Parameter(_) | Data::Node(..), Data::Never) => return None,
            (_, Data::Never) => return Some(false),
            (_, Data::Union(parts)) => {
                rules.is_part = is_part;
                let mut parts = parts.iter();
                let found = any(&mut parts.by_ref().map(|part| self.relate(source, *part, rules)));
                return match found {
                    Some(false) if self.has_variants(source, target) => None,
                    found => found,
                };
            }
            (_, Data::Intersection(parts)) => {
                if !is_part && self.is_unrelated(source, target) {
                    return Some(false);
                }
                rules.is_part = true;
                let mut parts = parts.iter();
                return all(&mut parts.by_ref().map(|part| self.relate(source, *part, rules)));
            }
            (Data::Top, _) => {
                // `{}` with `null` and `undefined` is everything too.
                let names = self.property_names(target);
                return names.is_none_or(|names| !names.is_empty()).then_some(false);
            }
            (Data::Undefined, Data::Void) => return Some(true),
            (Data::Undefined | Data::Null, _) => return self.is_strict.map(|is_strict| !is_strict),
            (Data::Void, _) | (_, Data::Undefined | Data::Null | Data::Void) => return Some(false),
            (Data::Intersection(parts), _) => {
                let mut is_whole = self.has_members(target);
                for part in parts.iter() {
                    if self.relate(*part, target, rules) == Some(true) {
                        return self.fits_beside(source, *part, target, rules);
                    }
                    is_whole = is_whole && self.has_members(*part);
                }
                // All of them together can still have what the target needs, or not.
                if !is_whole {
                    return None;
                }
            }
            (Data::Parameter(at), _) => {
                let bound = self.bound_of(*at);
                let found = self.relate(bound, target, rules);
                return if found == Some(true) { found } else { None };
            }
            (_, Data::Parameter(_)) => return None,
            (Data::Text(name) | Data::Digits(name), Data::Node(..)) => {
                return self.has_key(target, *name);
            }
            _ => {}
        }
        let is_text = |data: &Data| matches!(data, Data::String | Data::Text(_));
        let is_number = |data: &Data| {
            matches!(
                data,
                Data::Number | Data::Digits(_) | Data::Enum(_) | Data::EnumMember(_)
            )
        };
        let is_truth = |data: &Data| matches!(data, Data::Boolean | Data::True | Data::False);
        let is_simple = |data: &Data| {
            is_text(data)
                || is_number(data)
                || is_truth(data)
                || matches!(data, Data::BigInt | Data::Symbol | Data::Unique(_))
        };
        match (&own, &other) {
            (Data::Unique(_), Data::Symbol)
            | (Data::Text(_), Data::String)
            | (Data::Digits(_), Data::Number)
            | (Data::True | Data::False, Data::Boolean) => return Some(true),
            (Data::EnumMember(at), Data::Enum(sym)) => {
                let parent = self.parent(*at);
                return Some(parent.is_some_and(|parent| self.symbol_of(parent) == *sym));
            }
            // Members of enums are numbers or texts, and which is not kept.
            (Data::Enum(_) | Data::EnumMember(_), Data::Number | Data::String) => return None,
            _ if is_simple(&own) && is_simple(&other) => return Some(false),
            (Data::Unique(_), Data::Unique(_)) => return Some(false),
            (_, Data::Object) => return Some(!is_simple(&own)),
            _ if is_simple(&other) => return Some(false),
            _ => {}
        }
        if self.only_index(target) == Some(Ty::ANY) {
            return Some(!is_simple(&own));
        }
        // The target is an object, a function or something like that.
        let is_new = match &other {
            Data::Function(decls, _) => self.decl(decls[0]).kind == DeclKind::ConstructorType,
            Data::Members(..) | Data::Named(..) => {
                self.signatures(target, false).is_empty()
                    && !self.signatures(target, true).is_empty()
            }
            _ => false,
        };
        let mut is_unsure = false;
        let wanted = self.signatures(target, is_new);
        if !wanted.is_empty() {
            if is_simple(&own) {
                return Some(false);
            }
            let given = self.signatures(source, is_new);
            if given.is_empty() {
                let is_known = matches!(own, Data::Members(..) | Data::Tuple(_))
                    || matches!(own, Data::Named(sym, _) if !self.is_outside(sym));
                return is_known.then_some(false);
            }
            if wanted.len() * given.len() > MAX_COMPARED_OVERLOADS {
                return None;
            }
            // Every way to call the target has to be one of the source.
            let fits = all(&mut wanted.iter().map(|wanted| {
                any(&mut given
                    .iter()
                    .map(|given| self.compare_functions(given, wanted, rules)))
            }));
            if fits == Some(false) || self.some_names(target).is_empty() {
                return fits;
            }
            is_unsure = fits.is_none();
        }
        let is_called = !wanted.is_empty();
        if let (Data::Named(sym, arguments), _) = (&other, &own) {
            if let Some(others) = self.as_instance(source, *sym) {
                let pairs = others.iter().zip(arguments.iter());
                let fits = all(&mut pairs.map(|(own, other)| self.relate(*own, *other, rules)));
                // Parameters can also be used the other way around.
                return if fits == Some(true) { fits } else { None };
            }
            let first = self.decls(*sym)[0];
            if self.is_library(first) {
                let name = self.decl(first).name;
                if name == WORDS.function {
                    let given = self.signatures(source, false);
                    return Some(!given.is_empty());
                }
                if name == WORDS.object {
                    return Some(true);
                }
                let has_elements = matches!(own, Data::Tuple(_));
                if name == WORDS.array && !has_elements && self.is_list(source) {
                    // A list that is only for reading, or something else that has elements.
                    return Some(false);
                }
                if self.is_list(target) && (has_elements || self.is_list(source)) {
                    let element = self.element_of(source);
                    let wanted = arguments.first().copied().unwrap_or(Ty::UNKNOWN);
                    return self.relate(element, wanted, rules);
                }
                let has_length = !matches!(self.property(source, WORDS.length), Lookup::No);
                if self.is_list(target) && !(has_length && matches!(own, Data::Named(..))) {
                    return Some(false);
                }
                // The library leaves members out, so something without them can still fit.
                if is_simple(&own) {
                    return Some(false);
                }
            }
        }
        if let (Data::Tuple(own), Data::Tuple(others)) = (&own, &other) {
            let has_rest = others.iter().any(|(_, is_rest)| *is_rest);
            if !has_rest && own.len() != others.len() {
                let mut missing = others.iter().skip(own.len());
                let can_miss = own.len() < others.len()
                    && missing.all(|(ty, _)| self.relate(Ty::UNDEFINED, *ty, rules) != Some(false));
                // `[A, B?]` and `[A, B | undefined]` are not told apart.
                return if can_miss { None } else { Some(false) };
            }
            let pairs = own.iter().zip(others.iter());
            return all(&mut pairs.map(|((own, _), (other, _))| self.relate(*own, *other, rules)));
        }
        if matches!(other, Data::Tuple(_)) {
            return if self.is_list(source) {
                None
            } else {
                Some(false)
            };
        }
        if let Some(wanted) = self.only_index(target) {
            return self.fits_index(source, wanted, rules);
        }
        if !is_part && self.is_unrelated(source, target) {
            return Some(false);
        }
        let can_miss = match (rules.missing, &own) {
            (Missing::Everywhere, _) => Some(true),
            (Missing::InArguments(call), Data::Members(at, _)) => {
                self.is_in_arguments(*at, call, None)
            }
            (Missing::In(object), Data::Members(at, _)) => Some(object == *at),
            _ => Some(false),
        };
        is_unsure |= self.property_names(target).is_none();
        if let Data::Named(sym, _) = other
            && rules.missing != Missing::Everywhere
        {
            // The library leaves members out.
            is_unsure |= self.is_library(self.decls(sym)[0]);
        }
        let is_dictionary = self.only_index(source).is_some();
        let names = self.some_names(target);
        for name in names.iter() {
            if !self.spend(1) {
                return None;
            }
            let Lookup::Found(wanted) = self.property(target, *name) else {
                is_unsure = true;
                continue;
            };
            match self.property(source, *name) {
                Lookup::Found(_) if is_dictionary && !wanted.is_optional => return Some(false),
                Lookup::Found(given) if given.is_optional && !wanted.is_optional => {
                    return Some(false);
                }
                Lookup::Found(given) if self.is_private(&wanted) => {
                    if given.decls.first() != wanted.decls.first() {
                        return Some(false);
                    }
                }
                Lookup::Found(given) => {
                    if rules.is_common {
                        let read = (
                            self.is_readonly(source, &given),
                            self.is_readonly(target, &wanted),
                        );
                        match read {
                            (Some(true), Some(false)) => return Some(false),
                            (Some(_), Some(_)) => {}
                            _ => is_unsure = true,
                        }
                    }
                    let types = match rules.is_widened {
                        true => (self.written_type(&given), self.written_type(&wanted)),
                        false => (self.type_of_member(&given), self.type_of_member(&wanted)),
                    };
                    let given = self.if_given(types.0, wanted.is_optional);
                    match self.relate(given, types.1, rules) {
                        Some(true) => {}
                        Some(false) => return Some(false),
                        None => is_unsure = true,
                    }
                }
                // The library has all members of functions, but the code can add some.
                Lookup::Unknown
                    if !matches!(own, Data::Function(..)) || (wanted.is_optional && !is_called) =>
                {
                    is_unsure = true;
                }
                Lookup::No | Lookup::Unknown if wanted.is_optional => match can_miss {
                    Some(true) => {}
                    Some(false) => return Some(false),
                    None => is_unsure = true,
                },
                Lookup::No | Lookup::Unknown => return Some(false),
                Lookup::Outside => is_unsure = true,
            }
        }
        (!is_unsure).then_some(true)
    }

    /// Whether the members fit that a part of an intersection does not have. The part itself fits,
    /// so they are optional.
    fn fits_beside(&mut self, whole: Ty, part: Ty, target: Ty, rules: Rules) -> Option<bool> {
        let mut is_unsure = false;
        for name in self.some_names(target).iter() {
            if !self.spend(1) {
                return None;
            }
            if !matches!(self.property(part, *name), Lookup::No) {
                continue;
            }
            if let (Lookup::Found(own), Lookup::Found(wanted)) =
                (self.property(whole, *name), self.property(target, *name))
            {
                let own = self.type_of_member(&own);
                let own = self.if_given(own, wanted.is_optional);
                let wanted = self.type_of_member(&wanted);
                match self.relate(own, wanted, rules) {
                    Some(true) => {}
                    Some(false) => return Some(false),
                    None => is_unsure = true,
                }
            }
        }
        (!is_unsure).then_some(true)
    }

    pub(crate) fn is_private(&self, member: &Member) -> bool {
        let first = member.decls.first();
        first.is_some_and(|(at, _)| self.decl(*at).has(flags::PRIVATE))
    }

    /// `T` if a type is `{ [key: string]: T }` or `Record<string, T>` and nothing else.
    pub(crate) fn only_index(&mut self, ty: Ty) -> Option<Ty> {
        let (at, env) = match *self.types.data(ty) {
            Data::Members(at, env) => (at, env),
            Data::Node(at, env) => {
                let Type::Mapped { over, .. } = *self.type_node(at) else {
                    return None;
                };
                let keys = self.type_at(at.to(over));
                let keys = self.substitute(keys, env);
                let keys = self.expand(keys);
                let is_every = match self.types.data(keys) {
                    Data::String | Data::Any => true,
                    Data::Union(parts) => {
                        parts.contains(&Ty::STRING)
                            && parts
                                .iter()
                                .all(|part| matches!(*part, Ty::STRING | Ty::NUMBER | Ty::SYMBOL))
                    }
                    _ => false,
                };
                return match is_every {
                    true => Some(self.access(ty, Ty::STRING)),
                    false => None,
                };
            }
            _ => return None,
        };
        let shape = self.shape(at);
        let is_more = !shape.order.is_empty()
            || !shape.spreads.is_empty()
            || shape.has_computed
            || shape.is_broken;
        let ([index], false) = (&shape.indexes[..], is_more) else {
            return None;
        };
        let key = index.to(self.decl(*index).default_type);
        if !matches!(self.type_node(key), Type::Keyword(Keyword::String)) {
            return None;
        }
        let ty = self.type_of_decl(*index);
        Some(self.substitute(ty, env))
    }

    /// Whether all members of something can be this type.
    fn fits_index(&mut self, source: Ty, wanted: Ty, rules: Rules) -> Option<bool> {
        let own = self.access(source, Ty::STRING);
        if own != Ty::UNKNOWN {
            return self.relate(own, wanted, rules);
        }
        let names = self.property_names(source)?;
        if let Data::Named(sym, _) = *self.types.data(source) {
            // Classes and interfaces have to say it, because others can add to them.
            let first = self.decls(sym)[0];
            return (!self.is_library(first)).then_some(false);
        }
        let mut is_unsure = false;
        for name in names.iter() {
            if !self.spend(1) {
                return None;
            }
            let ty = self.property_type(source, *name);
            match self.relate(ty, wanted, rules) {
                Some(true) => {}
                Some(false) => return Some(false),
                None => is_unsure = true,
            }
        }
        (!is_unsure).then_some(true)
    }

    /// Whether all members of an object type can be missing, and something has members but none of
    /// those. Then the one is not the other.
    fn is_unrelated(&mut self, source: Ty, target: Ty) -> bool {
        let target = self.expand(target);
        if let Data::Intersection(parts) | Data::Union(parts) = self.types.data(target).clone() {
            let mut parts = parts.iter();
            return self.spend(parts.len())
                && parts.all(|part| self.deeper(false, |this| this.is_unrelated(source, *part)));
        }
        let Some(names) = self
            .property_names(target)
            .filter(|names| !names.is_empty())
        else {
            return false;
        };
        let is_empty = match self.property_names(source) {
            Some(names) => names.is_empty(),
            // The members of `Partial<T>` are not known.
            None => matches!(self.types.data(source), Data::Node(..)),
        };
        if is_empty || !self.spend(names.len()) {
            return false;
        }
        names.iter().all(|name| {
            let is_optional = match self.property(target, *name) {
                // The library leaves members out, and those can be the ones that both have.
                Lookup::Found(wanted) => {
                    let mut decls = wanted.decls.iter();
                    wanted.is_optional && !decls.any(|(at, _)| self.is_library(*at))
                }
                _ => false,
            };
            is_optional && matches!(self.property(source, *name), Lookup::No)
        }) && [false, true]
            .into_iter()
            .all(|is_new| self.signatures(target, is_new).is_empty())
    }

    /// Whether an object in the code is an argument of a call or a part of one. `None` if it is
    /// behind `satisfies`, which does not say.
    pub(crate) fn is_in_arguments(
        &self,
        object: At,
        call: At,
        argument: Option<u32>,
    ) -> Option<bool> {
        let mut context = self.decl(object).context;
        for _ in 0..MAX_INNER {
            context = match *self.context_node(object.to(context)) {
                _ if context == NONE || !self.spend(1) => return Some(false),
                Context::Argument { call: own, index } => {
                    let is_there = argument.is_none_or(|wanted| wanted == index);
                    return Some(is_there && object.to(own) == call);
                }
                Context::Object { context, .. } => context,
                Context::Property { object, .. } => object,
                Context::Element { array, .. } => array,
                Context::Type(_) => return None,
                _ => return Some(false),
            };
        }
        None
    }

    fn compare_functions(
        &mut self,
        given: &Signature,
        wanted: &Signature,
        rules: Rules,
    ) -> Option<bool> {
        let mut is_unsure = false;
        if self.has_written_predicate(wanted) {
            let (_, own) = match self.predicate_of(given) {
                Some(own) => own,
                None => return Some(false),
            };
            let (_, other) = self.predicate_of(wanted)?;
            let fits = match (own, other) {
                (Some(own), Some(other)) => self.relate(own, other, rules),
                (own, other) => Some(own == other),
            };
            match fits {
                Some(true) => {}
                Some(false) => return Some(false),
                None => is_unsure = true,
            }
        }
        let own = self.parameters_of(given);
        let others = self.parameters_of(wanted);
        let has_rest = others
            .last()
            .is_some_and(|at| self.decl(*at).has(flags::REST));
        let needed = own.iter().filter(|at| {
            let decl = self.decl(**at);
            !decl.has(flags::OPTIONAL | flags::REST) && decl.value == NONE
        });
        if needed.count() > others.len() && !has_rest {
            return Some(false);
        }
        for index in 0..own.len().min(others.len()) {
            if self.decl(own[index]).has(flags::REST) || self.decl(others[index]).has(flags::REST) {
                break;
            }
            let one = self.parameter_type(given, index);
            let other = self.parameter_type(wanted, index);
            let one = self.if_given(one, self.can_miss(wanted, index));
            let other = self.if_given(other, self.can_miss(given, index));
            if self.relate(other, one, rules) != Some(true)
                && (rules.missing != Missing::Everywhere
                    || self.relate(one, other, rules) != Some(true))
            {
                is_unsure = true;
            }
        }
        let result = self.result_type(wanted);
        if result != Ty::VOID {
            let own = self.result_type(given);
            match self.relate(own, result, rules) {
                Some(true) => {}
                Some(false) if given.parameters.is_empty() => return Some(false),
                _ => is_unsure = true,
            }
        }
        (!is_unsure).then_some(true)
    }

    /// Whether a type parameter is in the list of something, and not from `infer`.
    fn is_listed(&self, at: At) -> bool {
        let decl = self.decl(at);
        if decl.kind != DeclKind::TypeParameter {
            return true;
        }
        let around = self.decl(at.to(decl.parent));
        self.spend(around.type_parameters.len() / 8 + 1)
            && around.type_parameters.contains(&at.index)
    }
}
