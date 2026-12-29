//! What conditions and assignments before a place say about a name there.

use std::rc::Rc;

use frigg_scip::Name;

use crate::checker::{At, Checker};
use crate::ir::{DeclKind, Expr, Fact, Keyword, Meaning, NONE, WORDS, flags, name_bit, some};
use crate::members::Lookup;
use crate::types::{Data, Ty};

/// A name, or `this`, with the members behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Path {
    root: Root,
    /// From the outside to the inside.
    members: Vec<Name>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Root {
    This,
    /// A declaration in the unit, or a name of the module.
    Local(u32),
    Name(Name),
}

/// So many facts before a place are looked at.
const MAX_FACTS: usize = 256;
/// No code is nested so deep that it could have more members in a row.
const MAX_MEMBERS: usize = 256;

impl Checker<'_, '_> {
    fn path_of(&self, at: At) -> Option<Path> {
        let mut members = Vec::new();
        let mut at = at;
        loop {
            if members.len() > MAX_MEMBERS {
                self.cut();
                return None;
            }
            if !self.spend(1) {
                return None;
            }
            match self.expr_node(at) {
                Expr::Name { binding, .. } => {
                    let root = match some(binding.local) {
                        Some(local) => Root::Local(local),
                        None => Root::Name(binding.name),
                    };
                    return Some(Path { root, members });
                }
                Expr::This { .. } => {
                    return Some(Path {
                        root: Root::This,
                        members,
                    });
                }
                Expr::Member { object, name, .. } => {
                    members.push(*name);
                    at = at.to(*object);
                }
                Expr::Element { object, index, .. } => match self.expr_node(at.to(*index)) {
                    Expr::Number(name) | Expr::Text(name) => {
                        members.push(*name);
                        at = at.to(*object);
                    }
                    _ => return None,
                },
                Expr::Same(inner) | Expr::NonNull(inner) => at = at.to(*inner),
                _ => return None,
            }
        }
    }

    /// The bit of the name that a path begins with.
    fn bit_of(&self, path: &Path, at: At) -> u64 {
        name_bit(match path.root {
            Root::This => WORDS.this,
            Root::Local(local) => self.decl(at.to(local)).name,
            Root::Name(name) => name,
        })
    }

    /// Whether the value of a path can change before a function runs.
    fn can_change(&self, path: &Path, at: At) -> bool {
        match path.root {
            Root::Local(local) => {
                let decl = self.decl(at.to(local));
                !path.members.is_empty() || (decl.has(flags::REASSIGNED) && !decl.has(flags::CONST))
            }
            Root::This => true,
            Root::Name(_) => !path.members.is_empty(),
        }
    }

    /// The type of a name or member at a place, from the type that it was declared with.
    pub(crate) fn narrowed(&mut self, at: At, declared: Ty, flow: At) -> Ty {
        if flow.index == NONE {
            return declared;
        }
        let Some(path) = self.path_of(at) else {
            return declared;
        };
        let bit = self.bit_of(&path, at);
        // From the place back to where nothing is known.
        let mut facts = Vec::new();
        let mut next = flow;
        let mut assigned = None;
        for number in 0.. {
            if next.index == NONE || !self.spend(1) {
                break;
            }
            if number == MAX_FACTS {
                self.cut();
                break;
            }
            let own = self.flow_node(next);
            if own.names & bit == 0 {
                break;
            }
            match &own.fact {
                Fact::Join { names } => {
                    if names & bit != 0 {
                        break;
                    }
                }
                Fact::Ended { call, other } => {
                    if self.never_returns(at.to(*call)) {
                        next = next.to(*other);
                        continue;
                    }
                }
                Fact::Function => {
                    if self.can_change(&path, at) {
                        break;
                    }
                }
                Fact::Assigned { target, value } => {
                    if let Some(target) = self.path_of(at.to(*target))
                        && target.root == path.root
                        && path.members.ends_with(&target.members)
                    {
                        // What was assigned to `a` says nothing about `a.b`.
                        if target.members.len() == path.members.len() {
                            assigned = Some(at.to(*value));
                        }
                        break;
                    }
                }
                Fact::Condition { .. } | Fact::Asserted { .. } | Fact::Case { .. } => {
                    facts.push(next);
                }
            }
            next = next.to(own.before);
        }
        let mut ty = declared;
        if let Some(value) = assigned {
            ty = self.assigned_type(declared, value, self.is_untyped(&path, at));
        }
        for at in facts.into_iter().rev() {
            ty = match &self.flow_node(at).fact {
                Fact::Condition { condition, is_true } => {
                    self.test(ty, &path, at.to(*condition), *is_true)
                }
                Fact::Asserted { call } => {
                    let call = at.to(*call);
                    self.deeper(ty, |this| this.test_call(ty, &path, call, true, true))
                }
                Fact::Case {
                    subject,
                    values,
                    is_one,
                } => self.test_cases(ty, &path, at.to(*subject), values, *is_one),
                _ => ty,
            };
        }
        ty
    }

    /// Whether a path is a variable that has the type of what was assigned to it last.
    fn is_untyped(&self, path: &Path, at: At) -> bool {
        let Root::Local(local) = path.root else {
            return false;
        };
        let decl = self.decl(at.to(local));
        let value = at.to(decl.value);
        let has_nothing = matches!(
            self.expr_node(value),
            Expr::Unknown | Expr::Keyword(Keyword::Undefined | Keyword::Null)
        ) || self.is_empty_list(value);
        path.members.is_empty() && decl.kind == DeclKind::Variable && decl.ty == NONE && has_nothing
    }

    /// The part of the declared type that a value has.
    fn assigned_type(&mut self, declared: Ty, value: At, is_untyped: bool) -> Ty {
        let is_empty = self.is_empty_list(value);
        let value = self.type_of(value);
        if is_untyped {
            // What an empty list gets later is known for all of them together.
            return if is_empty {
                declared
            } else {
                self.widen(value)
            };
        }
        let parts = self.parts_of(declared);
        if parts.len() < 2 {
            return declared;
        }
        let values = self.parts_of(value);
        if !self.spend(parts.len() * values.len()) {
            return declared;
        }
        let fitting = parts.iter().copied().filter(|part| {
            let mut values = values.iter();
            values.any(|value| self.is_assignable(*value, *part) != Some(false))
        });
        let fitting = fitting.collect::<Vec<_>>();
        match fitting.is_empty() {
            true => declared,
            false => self.union(fitting),
        }
    }

    /// The parts of a union, or the type alone.
    fn parts_of(&mut self, ty: Ty) -> Rc<[Ty]> {
        let ty = self.flat(ty);
        match self.types.data(ty) {
            Data::Union(parts) => Rc::clone(parts),
            _ => Rc::new([ty]),
        }
    }

    /// The type of a parameter if a condition about it is true, if it is never that type when the
    /// condition is false.
    pub(crate) fn passes(&mut self, ty: Ty, parameter: At, condition: At) -> Option<Ty> {
        let path = Path {
            root: Root::Local(parameter.index),
            members: Vec::new(),
        };
        if matches!(ty, Ty::UNKNOWN | Ty::OUTSIDE | Ty::ANY) {
            return None;
        }
        let yes = self.test(ty, &path, condition, true);
        let no = self.test(ty, &path, condition, false);
        if yes == ty {
            return None;
        }
        if yes == Ty::UNKNOWN {
            // A function that nobody knows tests it.
            return Some(yes);
        }
        let (own, others) = (self.parts_of(yes), self.parts_of(no));
        let is_apart = self.spend(own.len() * others.len() / 8)
            && own.iter().all(|part| !others.contains(part));
        is_apart.then_some(yes)
    }

    /// Keeps the parts of a union for which something can be true. If there are none, the test was
    /// not understood.
    fn filter(&mut self, ty: Ty, mut keeps: impl FnMut(&mut Self, Ty) -> bool) -> Ty {
        let parts = self.parts_of(ty);
        if parts.len() < 2 || !self.spend(parts.len()) {
            return ty;
        }
        let kept = parts.iter().copied().filter(|part| keeps(self, *part));
        let kept = kept.collect::<Vec<_>>();
        if kept.is_empty() || kept.len() == parts.len() {
            return ty;
        }
        self.union(kept)
    }

    /// Like [`Self::filter`] for a test of a member. Parts with a member of a type that nobody knows
    /// may be meant or not, unless it is only one and the test holds for no other.
    fn filter_by(
        &mut self,
        ty: Ty,
        name: Name,
        mut keeps: impl FnMut(&mut Self, Lookup) -> bool,
    ) -> Ty {
        let mut unsure = Vec::new();
        let mut is_sure = false;
        let kept = self.filter(ty, |this, part| {
            let found = this.property(part, name);
            let is_known = match &found {
                Lookup::Found(member) => {
                    let ty = this.type_of_member(member);
                    let parts = this.parts_of(ty);
                    Some(!(parts.contains(&Ty::UNKNOWN) || parts.contains(&Ty::OUTSIDE)))
                }
                Lookup::No => None,
                Lookup::Unknown | Lookup::Outside => Some(false),
            };
            let is_kept = keeps(this, found);
            if is_kept && is_known == Some(false) {
                unsure.push(part);
            }
            is_sure |= is_kept && is_known == Some(true);
            is_kept
        });
        if unsure.is_empty() || unsure.len() == 1 && !is_sure {
            return kept;
        }
        let parts = self.parts_of(kept);
        if !self.spend(parts.len() * unsure.len()) {
            return Ty::UNKNOWN;
        }
        let parts = parts.iter().map(|part| match unsure.contains(part) {
            true if *part != Ty::OUTSIDE => Ty::UNKNOWN,
            _ => *part,
        });
        let parts = parts.collect();
        self.union(parts)
    }

    fn is_path(&self, at: At, path: &Path) -> bool {
        self.path_of(at).is_some_and(|own| own == *path)
    }

    /// What a `const` stands for, if that says something about a path that cannot change.
    fn constant(&self, at: At, path: &Path) -> Option<At> {
        let Expr::Name { binding, .. } = self.expr_node(at) else {
            return None;
        };
        let decl = self.decl(at.to(some(binding.local)?));
        let is_constant = decl.kind == DeclKind::Variable
            && decl.has(flags::CONST)
            && decl.ty == NONE
            && decl.value != NONE
            && !self.can_change(path, at);
        is_constant.then(|| at.to(decl.value))
    }

    /// The name of the member if an expression is one of the path.
    fn member_of_path(&self, at: At, path: &Path) -> Option<Name> {
        let at = self.constant(at, path).unwrap_or(at);
        if let Expr::Picked {
            source,
            name,
            default: NONE,
        } = self.expr_node(at)
        {
            return self.is_path(at.to(*source), path).then_some(*name);
        }
        let own = self.path_of(at)?;
        let (name, members) = own.members.split_first()?;
        (own.root == path.root && *members == path.members[..]).then_some(*name)
    }

    /// The type of the path after a condition turned out to be true or false.
    fn test(&mut self, ty: Ty, path: &Path, condition: At, is_true: bool) -> Ty {
        self.deeper(ty, |this| this.test_parts(ty, path, condition, is_true))
    }

    fn test_parts(&mut self, ty: Ty, path: &Path, condition: At, is_true: bool) -> Ty {
        match self.expr_node(condition) {
            Expr::Not(inner) => self.test(ty, path, condition.to(*inner), !is_true),
            Expr::Same(inner) | Expr::NonNull(inner) => {
                self.test(ty, path, condition.to(*inner), is_true)
            }
            Expr::And { left, right } | Expr::Or { left, right } => {
                let (left, right) = (condition.to(*left), condition.to(*right));
                let is_and = matches!(self.expr_node(condition), Expr::And { .. });
                if is_and == is_true {
                    let ty = self.test(ty, path, left, is_true);
                    return self.test(ty, path, right, is_true);
                }
                // One of them has the value, and if it is the right one, the left one has not.
                let first = self.test(ty, path, left, is_true);
                let other = self.test(ty, path, left, !is_true);
                let second = self.test(other, path, right, is_true);
                if first == second {
                    return first;
                }
                self.merged(vec![first, second])
            }
            Expr::Equals {
                left,
                right,
                is_not,
            } => {
                let is_same = is_true != *is_not;
                let (left, right) = (condition.to(*left), condition.to(*right));
                let ty = self.test_equal(ty, path, left, right, is_same);
                self.test_equal(ty, path, right, left, is_same)
            }
            Expr::InstanceOf { left, right } if self.is_path(condition.to(*left), path) => {
                let class = self.type_of(condition.to(*right));
                let wanted = self.instance_of(class, &[]);
                self.test_instance(ty, wanted, is_true)
            }
            Expr::In { left, right } if self.is_path(condition.to(*right), path) => {
                let Expr::Text(name) = *self.expr_node(condition.to(*left)) else {
                    return ty;
                };
                self.filter(ty, |this, part| {
                    let has = !matches!(this.property(part, name), Lookup::No);
                    let is_sure = matches!(
                        this.property(part, name),
                        Lookup::Found(member) if !member.is_optional
                    );
                    if is_true { has } else { !is_sure }
                })
            }
            Expr::Call { .. } => self.test_call(ty, path, condition, is_true, false),
            Expr::Name { .. } => {
                let value = self.constant(condition, path);
                match value.map(|value| (value, self.expr_node(value))) {
                    Some((
                        value,
                        Expr::Not(_)
                        | Expr::And { .. }
                        | Expr::Or { .. }
                        | Expr::Equals { .. }
                        | Expr::InstanceOf { .. }
                        | Expr::In { .. }
                        | Expr::Call { .. },
                    )) => self.test(ty, path, value, is_true),
                    _ => self.test_truth(ty, path, condition, is_true),
                }
            }
            _ => self.test_truth(ty, path, condition, is_true),
        }
    }

    /// `if (isA(x))`, or the statement `assertIsA(x);`.
    fn test_call(
        &mut self,
        ty: Ty,
        path: &Path,
        call: At,
        is_true: bool,
        is_statement: bool,
    ) -> Ty {
        let Expr::Call {
            callee, arguments, ..
        } = self.expr_node(call)
        else {
            return ty;
        };
        let callee = call.to(*callee);
        let is_about = |this: &Self, at: At| this.is_path(at, path);
        let argument = arguments
            .iter()
            .position(|argument| is_about(self, call.to(*argument)));
        let object = match self.expr_node(callee) {
            Expr::Member { object, .. } => Some(callee.to(*object)),
            _ => None,
        };
        let is_object = object.is_some_and(|object| is_about(self, object));
        let can_assert = |at: At| {
            matches!(
                self.expr_node(at),
                Expr::Not(_)
                    | Expr::Equals { .. }
                    | Expr::InstanceOf { .. }
                    | Expr::In { .. }
                    | Expr::And { .. }
                    | Expr::Or { .. }
                    | Expr::Call { .. }
            )
        };
        let first = arguments.first().map(|first| call.to(*first));
        if argument.is_none() && !is_object && !first.is_some_and(can_assert) {
            return match is_statement {
                true => ty,
                false => self.test_truth(ty, path, call, is_true),
            };
        }
        let Some(signature) = self.called_signature(call) else {
            let function = self.type_of(callee);
            if function == Ty::UNKNOWN && self.is_member_from_outside(callee) {
                return ty;
            }
            // Assertions are only possible with a written type.
            let tested = argument.filter(|_| !is_object);
            if !self.could_test(function, tested) || is_statement && !self.has_written_type(callee)
            {
                return ty;
            }
            // It could be `(x: any) => x is T`.
            if argument.is_some() || is_object {
                return self.test_type(ty, Ty::UNKNOWN, is_true);
            }
            // Or `(x: any) => asserts x`.
            return match first.filter(|_| is_statement) {
                Some(first) if self.test(ty, path, first, true) != ty => Ty::UNKNOWN,
                _ => ty,
            };
        };
        let Some((index, wanted)) = self.predicate_of(&signature) else {
            return ty;
        };
        if is_statement && !self.is_assertion(&signature) {
            return ty;
        }
        match (index, wanted) {
            (Some(index), Some(wanted)) if Some(index) == argument => {
                self.test_type(ty, wanted, is_true)
            }
            (None, Some(wanted)) if is_object => self.test_type(ty, wanted, is_true),
            // `asserts x`.
            (Some(index), None) => match arguments.get(index) {
                Some(argument) => self.test(ty, path, call.to(*argument), true),
                None => ty,
            },
            _ => ty,
        }
    }

    /// Whether a function of which nobody knows how it is called could be `(x: any) => x is T` for
    /// this argument, or `() => this is T`.
    fn could_test(&mut self, function: Ty, argument: Option<usize>) -> bool {
        let function = self.expand(function);
        match self.types.data(function).clone() {
            Data::Unknown => true,
            Data::Choice(parts) => {
                let mut parts = parts.iter();
                parts.any(|part| self.deeper(true, |this| this.could_test(*part, argument)))
            }
            _ => {
                let all = self.signatures(function, false);
                all.iter().any(|one| {
                    let predicate = self.predicate_of(one);
                    predicate.is_some_and(|(index, _)| index == argument)
                })
            }
        }
    }

    /// Whether an expression is a member that a package declares. Such functions test for types of
    /// packages.
    fn is_member_from_outside(&mut self, at: At) -> bool {
        let Expr::Member { object, name, .. } = self.expr_node(at) else {
            return false;
        };
        let (object, name) = (at.to(*object), *name);
        let ty = self.type_of(object);
        let ty = self.non_null(ty);
        matches!(self.property(ty, name), Lookup::Outside)
    }

    /// Whether the variable or parameter that a name begins with has a type in the code.
    fn has_written_type(&self, at: At) -> bool {
        let mut at = at;
        while let Expr::Member { object, .. } = self.expr_node(at)
            && self.spend(1)
        {
            at = at.to(*object);
        }
        let Expr::Name { binding, .. } = self.expr_node(at) else {
            return true;
        };
        binding.local == NONE || {
            let decl = self.decl(at.to(binding.local));
            decl.ty != NONE || !matches!(decl.kind, DeclKind::Variable | DeclKind::Parameter)
        }
    }

    /// `if (x)` and `if (x.y)`.
    fn test_truth(&mut self, ty: Ty, path: &Path, condition: At, is_true: bool) -> Ty {
        if self.is_path(condition, path) {
            return self.filter(ty, |this, part| this.can_be(part, is_true));
        }
        if let Some(name) = self.member_of_path(condition, path) {
            if !self.tells_apart(ty, name) {
                return ty;
            }
            return self.filter_by(ty, name, |this, found| match found {
                Lookup::Found(member) => {
                    let ty = this.type_of_member(&member);
                    this.can_be(ty, is_true) || (member.is_optional && !is_true)
                }
                Lookup::No => !is_true,
                _ => true,
            });
        }
        // `if (x?.y.z)` says that `x` is something.
        let inner = self.path_of(condition).filter(|_| is_true);
        match inner {
            Some(own) if own.root == path.root && own.members.ends_with(&path.members) => {
                self.non_null(ty)
            }
            _ => ty,
        }
    }

    /// Whether a member can say which part of a union something is. One of them has to have a
    /// member that can only be certain values.
    pub(crate) fn tells_apart(&mut self, ty: Ty, name: Name) -> bool {
        let parts = self.parts_of(ty);
        self.spend(parts.len())
            && parts.iter().any(|part| match self.property(*part, name) {
                Lookup::Found(member) => {
                    let ty = self.type_of_member(&member);
                    self.is_telling(ty)
                }
                _ => true,
            })
    }

    /// Whether a type only has certain values, or could be such a type.
    pub(crate) fn is_telling(&mut self, ty: Ty) -> bool {
        let parts = self.parts_of(ty);
        parts.iter().all(|part| {
            matches!(
                self.types.data(*part),
                Data::Text(_)
                    | Data::Digits(_)
                    | Data::Unique(_)
                    | Data::True
                    | Data::False
                    | Data::Boolean
                    | Data::EnumMember(_)
                    | Data::Enum(_)
                    | Data::Undefined
                    | Data::Null
                    | Data::Void
                    | Data::Unknown
                    | Data::Never
            )
        })
    }

    /// Whether the member of another part can be anything of the kind of a value. Then that it is
    /// not this value says nothing.
    fn is_absorbed(&mut self, ty: Ty, name: Name, value: Ty) -> bool {
        let wide = match self.types.data(value) {
            Data::Text(_) => Ty::STRING,
            Data::Digits(_) => Ty::NUMBER,
            _ => return false,
        };
        let parts = self.parts_of(ty);
        self.spend(parts.len())
            && parts.iter().any(|part| match self.property(*part, name) {
                Lookup::Found(member) => {
                    let ty = self.type_of_member(&member);
                    self.parts_of(ty).contains(&wide)
                }
                _ => false,
            })
    }

    /// Whether a value of a type can be true or false in a condition.
    fn can_be(&mut self, ty: Ty, is_true: bool) -> bool {
        let ty = self.expand(ty);
        match self.types.data(ty).clone() {
            Data::Undefined | Data::Null | Data::Void | Data::False => !is_true,
            Data::True
            | Data::Members(..)
            | Data::Function(..)
            | Data::Tuple(_)
            | Data::Value(_)
            | Data::Module(_) => is_true,
            Data::Named(sym, _) => is_true || self.is_outside(sym),
            Data::Text(name) => is_true != (name == WORDS.empty),
            Data::Union(parts) => {
                let mut parts = parts.iter();
                parts.any(|part| self.deeper(true, |this| this.can_be(*part, is_true)))
            }
            _ => true,
        }
    }

    /// Conditions such as `x === y`, `x.kind === "a"` and `typeof x === "string"`.
    fn test_equal(&mut self, ty: Ty, path: &Path, left: At, right: At, is_same: bool) -> Ty {
        if let Expr::TypeOf(inner) = self.expr_node(left) {
            let inner = left.to(*inner);
            let Expr::Text(name) = *self.expr_node(right) else {
                return ty;
            };
            if self.is_path(inner, path) {
                return self.test_typeof(ty, name, is_same);
            }
            if let Some(member) = self.member_of_path(inner, path) {
                if !self.tells_apart(ty, member) {
                    return ty;
                }
                return self.filter_by(ty, member, |this, found| match found {
                    Lookup::Found(found) => {
                        let ty = this.type_of_member(&found);
                        this.has_kind(ty, name) != Some(!is_same)
                            || found.is_optional && (name == WORDS.undefined) == is_same
                    }
                    _ => true,
                });
            }
            return ty;
        }
        if self.is_path(left, path) {
            let value = self.type_of(right);
            return self.filter(ty, |this, part| this.can_equal(part, value, is_same));
        }
        if let Some(name) = self.member_of_path(left, path) {
            if !self.tells_apart(ty, name) {
                return ty;
            }
            let value = self.type_of(right);
            if self.expand(value) == Ty::UNKNOWN {
                let some = self.non_null(ty);
                let is_one = !matches!(self.types.data(some), Data::Union(_));
                return if is_one { ty } else { Ty::UNKNOWN };
            }
            if !is_same && self.is_absorbed(ty, name, value) {
                return ty;
            }
            return self.filter_by(ty, name, |this, found| match found {
                Lookup::Found(member) => {
                    let ty = this.type_of_member(&member);
                    this.can_equal(ty, value, is_same)
                        || member.is_optional && this.can_equal(Ty::UNDEFINED, value, is_same)
                }
                Lookup::No => value == Ty::UNDEFINED || !is_same,
                _ => true,
            });
        }
        ty
    }

    /// Whether a value of a type can be equal to another, or can be something else.
    fn can_equal(&mut self, ty: Ty, value: Ty, is_same: bool) -> bool {
        let ty = self.expand(ty);
        let value = self.expand(value);
        if let Data::Union(parts) = self.types.data(ty).clone() {
            let mut parts = parts.iter();
            return parts
                .any(|part| self.deeper(true, |this| this.can_equal(*part, value, is_same)));
        }
        // `== null` also means `undefined`, which is close enough for `===`.
        let is_nothing = |ty: Ty| matches!(ty, Ty::UNDEFINED | Ty::NULL | Ty::VOID);
        let is_single = |data: &Data| {
            matches!(
                data,
                Data::Text(_)
                    | Data::Digits(_)
                    | Data::Unique(_)
                    | Data::True
                    | Data::False
                    | Data::EnumMember(_)
                    | Data::Undefined
                    | Data::Null
            )
        };
        let is_known = is_single(self.types.data(value));
        if is_nothing(ty) || is_nothing(value) {
            let are_same = is_nothing(ty) && is_nothing(value);
            return match (is_nothing(value), is_known) {
                (true, _) => are_same == is_same || (!is_nothing(ty) && self.can_be(ty, !is_same)),
                (false, true) => !is_same,
                (false, false) => true,
            };
        }
        if !is_known {
            let is_apart = is_same
                && self.is_assignable(ty, value) == Some(false)
                && self.is_assignable(value, ty) == Some(false);
            return !is_apart;
        }
        if is_single(self.types.data(ty)) {
            return (ty == value) == is_same;
        }
        // A string can be equal to one text, and can be another one.
        !is_same || self.is_assignable(value, ty) != Some(false)
    }

    fn test_cases(&mut self, ty: Ty, path: &Path, subject: At, values: &[u32], is_one: bool) -> Ty {
        if !self.spend(values.len()) {
            return ty;
        }
        // `switch (true) { case isA(x): ... }`.
        let is_condition = matches!(self.expr_node(subject), Expr::Keyword(Keyword::True));
        if values.is_empty() {
            // There were too many of them.
            if is_condition
                || self
                    .path_of(subject)
                    .is_none_or(|own| own.root == path.root)
            {
                self.cut();
            }
            return ty;
        }
        let mut test = |ty: Ty, value: u32| match is_condition {
            true => self.test(ty, path, subject.to(value), is_one),
            false => self.test_equal(ty, path, subject, subject.to(value), is_one),
        };
        if !is_one {
            return values.iter().fold(ty, |ty, value| test(ty, *value));
        }
        let parts = values.iter().map(|value| test(ty, *value)).collect();
        self.union(parts)
    }

    fn test_typeof(&mut self, ty: Ty, name: Name, is_same: bool) -> Ty {
        let found = self.filter(ty, |this, part| this.has_kind(part, name) != Some(!is_same));
        let expanded = self.expand(found);
        if is_same && matches!(expanded, Ty::TOP | Ty::ANY | Ty::UNKNOWN) {
            // Nothing but the test says what it is.
            for (own, ty) in [
                (WORDS.string_word, Ty::STRING),
                (WORDS.number_word, Ty::NUMBER),
                (WORDS.boolean_word, Ty::BOOLEAN),
            ] {
                if own == name {
                    return ty;
                }
            }
        }
        found
    }

    /// Whether `typeof` gives a word for values of a type.
    fn has_kind(&mut self, ty: Ty, name: Name) -> Option<bool> {
        let ty = self.expand(ty);
        let word = match self.types.data(ty).clone() {
            Data::String | Data::Text(_) => WORDS.string_word,
            Data::Number | Data::Digits(_) => WORDS.number_word,
            Data::Boolean | Data::True | Data::False => WORDS.boolean_word,
            Data::Undefined | Data::Void => WORDS.undefined,
            Data::Symbol | Data::Unique(_) => WORDS.symbol_word,
            Data::BigInt => WORDS.bigint_word,
            Data::Null | Data::Tuple(_) => WORDS.object_word,
            Data::Function(..) => WORDS.function_word,
            Data::Value(sym) => match self.decl_with(sym, Meaning::VALUE) {
                Some(at) if matches!(self.decl(at).kind, DeclKind::Class | DeclKind::Function) => {
                    WORDS.function_word
                }
                _ => WORDS.object_word,
            },
            Data::Members(..) | Data::Named(..) => {
                let can_be_called = !self.signatures(ty, false).is_empty()
                    || !self.signatures(ty, true).is_empty()
                    || self.is_library_named(ty, WORDS.function);
                match can_be_called {
                    true => WORDS.function_word,
                    false => WORDS.object_word,
                }
            }
            _ => return None,
        };
        Some(word == name)
    }

    fn is_library_named(&mut self, ty: Ty, name: Name) -> bool {
        let Data::Named(sym, _) = *self.types.data(ty) else {
            return false;
        };
        let first = self.decls(sym)[0];
        self.is_library(first) && self.decl(first).name == name
    }

    /// The type after `x instanceof C`. Another class with the same members is not `C`.
    fn test_instance(&mut self, ty: Ty, wanted: Ty, is_true: bool) -> Ty {
        let Data::Named(sym, _) = *self.types.data(wanted) else {
            return self.test_type(ty, wanted, is_true);
        };
        let has_no_instances = [WORDS.object, WORDS.function, WORDS.array];
        if has_no_instances
            .iter()
            .any(|name| self.is_library_named(wanted, *name))
        {
            return self.test_type(ty, wanted, is_true);
        }
        if !is_true {
            return self.filter(ty, |this, part| this.as_instance(part, sym).is_none());
        }
        let parts = self.parts_of(ty);
        if !self.spend(parts.len()) {
            return Ty::UNKNOWN;
        }
        let mut own = Vec::new();
        for part in parts.iter().copied() {
            if self.as_instance(part, sym).is_some() {
                own.push(part);
            } else if let Data::Named(other, _) = *self.types.data(part)
                && self.as_instance(wanted, other).is_some()
            {
                own.push(wanted);
            }
        }
        if !own.is_empty() {
            return self.union(own);
        }
        // Something that is described by its members can be an instance too.
        let mut parts = parts.iter();
        let can_be = parts.any(|part| self.is_subtype(wanted, *part) == Some(true));
        match can_be {
            true => wanted,
            false => self.test_type(ty, wanted, true),
        }
    }

    /// The type after a test for another type, such as `isA(x)`.
    fn test_type(&mut self, ty: Ty, wanted: Ty, is_true: bool) -> Ty {
        if wanted == Ty::UNKNOWN {
            // Something of the union is meant, but nobody knows what.
            let parts = self.non_null(ty);
            let is_one = !matches!(self.types.data(parts), Data::Union(_));
            return if !is_true && is_one { ty } else { Ty::UNKNOWN };
        }
        let parts = self.parts_of(ty);
        if !self.spend(parts.len()) {
            return Ty::UNKNOWN;
        }
        let found = self.tested_parts(ty, &parts, wanted);
        if is_true {
            return self.union(found);
        }
        if !self.spend(parts.len() * found.len() / 8) {
            return Ty::UNKNOWN;
        }
        self.filter(ty, |_, part| !found.contains(&part))
    }

    /// What a value of a type can be after a test for another type said yes.
    fn tested_parts(&mut self, ty: Ty, parts: &[Ty], wanted: Ty) -> Vec<Ty> {
        let mut own = Vec::new();
        let mut is_unsure = false;
        for part in parts.iter().copied() {
            match self.is_subtype(part, wanted) {
                Some(true) => own.push(part),
                Some(false) => match self.is_subtype(wanted, part) {
                    Some(true) => own.push(wanted),
                    Some(false) => {}
                    None => is_unsure = true,
                },
                None => is_unsure = true,
            }
        }
        // Parts that certainly have the type count more than those that could have it.
        if !own.is_empty() {
            return own;
        }
        let mut all = Vec::new();
        if !is_unsure {
            // Types that only fit loosely.
            if self.is_assignable(ty, wanted) == Some(true) {
                return parts.to_vec();
            }
            if self.is_assignable(wanted, ty) == Some(true) {
                return vec![wanted];
            }
        }
        for part in parts.iter().copied() {
            match self.types.data(part).clone() {
                Data::Unknown | Data::Any | Data::Top | Data::Outside => all.push(wanted),
                _ if self.is_assignable(part, wanted) != Some(false) => {
                    // If the part has the type, it stays what it is.
                    all.extend([part, self.intersection(vec![part, wanted])]);
                }
                _ => match self.is_assignable(wanted, part) {
                    Some(true) => all.push(wanted),
                    Some(false) => {}
                    None => all.extend([wanted, self.intersection(vec![part, wanted])]),
                },
            }
        }
        if !all.is_empty() {
            return vec![self.choice(all)];
        }
        // Something that is both.
        let parts = parts
            .iter()
            .filter(|part| !matches!(**part, Ty::UNDEFINED | Ty::NULL | Ty::VOID));
        let both = parts.map(|part| self.intersection(vec![*part, wanted]));
        both.collect()
    }
}
