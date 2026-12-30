//! Resolve PHP expressions and propagate types through assignments, branches and calls.

use std::borrow::Cow;

use frigg_scip::Name;
use frigg_syntax::Node;
use smallvec::SmallVec;

use crate::body::{Body, Rebindings};
use crate::call::{Argument, Callee, add_own};
use crate::facts::{Declares, Space};
use crate::flow::{ANY_PROPERTY, Flow};
use crate::infer::{Others, Passed, Solution, Targets, Wanted, has_object};
use crate::inherit::Way;
use crate::lower::{literal, literal_place, variable};
use crate::names::{last_part, name_text};
use crate::project::Origin;
use crate::syntax::{Kind, NodeExt, Span};
use crate::types::{Scope, Ty, class_name};
use crate::view::{Choice, Instance};

/// Bound both the byte length and depth of tracked access paths.
const MAX_PATH: usize = 400;
const MAX_STEPS: usize = 64;
/// Widen larger shapes to arrays rather than tracking individual keys.
const MAX_KEYS: usize = 24;

const NODE: usize = 16;

#[derive(Clone, Copy)]
enum NoPath {
    /// Re-evaluation can select a different value.
    Changes,
    /// Exceeded the tracking budget; earlier refinements may be missing.
    TooLong,
}

/// Flow key for a variable, property or array element, e.g. `this->name`.
#[derive(Default)]
struct Path {
    text: String,
    steps: usize,
}

impl Path {
    fn add(&mut self, step: &str) -> Result<(), NoPath> {
        self.steps += 1;
        if self.steps > MAX_STEPS || self.text.len() + step.len() > MAX_PATH {
            return Err(NoPath::TooLong);
        }
        self.text.push_str(step);
        Ok(())
    }
}

/// Built-ins whose by-reference array arguments retain element types, not necessarily keys.
const KEEPS_ELEMENTS: [&str; 25] = [
    "array_multisort",
    "array_pop",
    "array_push",
    "array_shift",
    "array_splice",
    "array_unshift",
    "arsort",
    "asort",
    "current",
    "each",
    "end",
    "key",
    "krsort",
    "ksort",
    "natcasesort",
    "natsort",
    "next",
    "prev",
    "reset",
    "rsort",
    "shuffle",
    "sort",
    "uasort",
    "uksort",
    "usort",
];

/// First-class callable syntax and partial application create closures without invoking them.
fn is_placeholder(arguments: Option<Node<'_>>) -> bool {
    let is_left_out = |part: Node<'_>| match part.k() {
        Kind::VariadicPlaceholder => true,
        Kind::Argument => part.part(Kind::ArgumentPlaceholder).is_some(),
        _ => false,
    };
    arguments.is_some_and(|all| all.parts().into_iter().any(is_left_out))
}

fn is_name(kind: Kind) -> bool {
    matches!(kind, Kind::Name | Kind::QualifiedName | Kind::RelativeName)
}

fn is_static(property: Node<'_>) -> bool {
    property.k() == Kind::ScopedProperty
}

fn is_property(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::MemberAccess | Kind::NullsafeMemberAccess | Kind::ScopedProperty
    )
}

fn object_of_link(node: Node<'_>) -> Option<Node<'_>> {
    let is_link = matches!(
        node.k(),
        Kind::MemberAccess
            | Kind::NullsafeMemberAccess
            | Kind::MemberCall
            | Kind::NullsafeMemberCall
    );
    node.field("object").filter(|_| is_link)
}

impl<'v> Body<'v, '_, '_> {
    /// Build a flow key only for expressions stable between assignments.
    fn path(&self, node: Node<'_>) -> Result<Path, NoPath> {
        let mut steps = Vec::new();
        let mut length = 0;
        let mut next = Some(node);
        while let Some(node) = next {
            if steps.len() == MAX_STEPS || length > MAX_PATH {
                return Err(NoPath::TooLong);
            }
            let (object, step) = self.path_step(node).ok_or(NoPath::Changes)?;
            length += step.len();
            steps.push(step);
            next = object;
        }
        let mut path = Path::default();
        while let Some(step) = steps.pop() {
            path.add(&step)?;
        }
        Ok(path)
    }

    fn path_step<'t>(&self, node: Node<'t>) -> Option<(Option<Node<'t>>, Cow<'_, str>)> {
        let name = || {
            let name = node.field("name").filter(|name| name.k() == Kind::Name)?;
            Some(name.text(self.source))
        };
        Some(match node.k() {
            Kind::VariableName => (None, variable(node, self.source)?.into()),
            Kind::Parenthesized => {
                let inner = node.parts().into_iter().next()?;
                match inner.k() {
                    // `($name = value())`
                    Kind::Assignment => (Some(inner.field("left")?), "".into()),
                    _ => (Some(inner), "".into()),
                }
            }
            Kind::MemberAccess | Kind::NullsafeMemberAccess => {
                (Some(node.field("object")?), format!("->{}", name()?).into())
            }
            Kind::MemberCall | Kind::NullsafeMemberCall => {
                if !node.field("arguments")?.parts().is_empty() {
                    return None;
                }
                (
                    Some(node.field("object")?),
                    format!("->{}()", name()?).into(),
                )
            }
            Kind::ScopedProperty => {
                let scope = node.field("scope")?;
                if !is_name(scope.k()) && scope.k() != Kind::RelativeScope {
                    return None;
                }
                (None, node.text(self.source).into())
            }
            Kind::Subscript => {
                let parts = node.parts();
                let [base, key] = parts[..] else { return None };
                (Some(base), format!("[{}]", self.key_text(key)?).into())
            }
            _ => return None,
        })
    }

    /// A path beyond the tracking limit may have missed writes, so its declaration is not enough.
    fn known_or(&self, path: &Result<Path, NoPath>, declared: Ty) -> Ty {
        match path {
            Err(NoPath::TooLong) => Ty::Unknown,
            Err(NoPath::Changes) => declared,
            Ok(path) => match self.flow.get(&path.text) {
                Some(known) if has_object(known) || declared.is_unknown() => known.clone(),
                _ => declared,
            },
        }
    }

    fn key(&self, node: Node<'_>) -> Option<Name> {
        self.key_text(node).map(|key| Name::of(&key))
    }

    fn key_text(&self, node: Node<'_>) -> Option<String> {
        let text = match node.k() {
            Kind::Integer => {
                let text = node.text(self.source);
                let is_plain = text == "0"
                    || !text.starts_with('0') && text.bytes().all(|byte| byte.is_ascii_digit());
                is_plain.then(|| text.to_owned())
            }
            _ if self.is_bare_key(node) => Some(node.text(self.source).to_owned()),
            _ => literal(node, self.source),
        };
        text.filter(|text| self.view.budget.spend(text.len() / 16))
    }

    /// In `"$array[key]"`, `key` is a string; in `"{$array[key]}"`, it is a constant.
    fn is_bare_key(&self, name: Node<'_>) -> bool {
        let subscript = name.parent().filter(|_| name.k() == Kind::Name);
        let Some(subscript) = subscript.filter(|node| node.k() == Kind::Subscript) else {
            return false;
        };
        let is_text = |node: Node<'_>| {
            node.k() == Kind::Encapsed
                || matches!(node.kind(), "heredoc_body" | "shell_command_expression")
        };
        let before = self.source.get(..subscript.start_byte()).unwrap_or("");
        subscript.parent().is_some_and(is_text) && !before.ends_with('{')
    }

    fn each(&mut self, node: Node<'_>) {
        for part in node.parts() {
            self.expr(part);
        }
    }

    pub(crate) fn expr(&mut self, node: Node<'_>) -> Ty {
        if self.is_useless() {
            return Ty::Unknown;
        }
        // Charge repeated inference passes, including nested passes over the same expression.
        let budget = self.view.budget;
        let ty = budget
            .spend(NODE)
            .then(|| budget.deeper(|| self.chain(node)));
        match ty.flatten() {
            Some(ty) => ty,
            None => {
                self.skip(node);
                Ty::Unknown
            }
        }
    }

    /// Resolve chained calls iteratively to bound stack use on fluent APIs.
    fn chain(&mut self, node: Node<'_>) -> Ty {
        let Some(mut first) = object_of_link(node) else {
            return self.value(node);
        };
        let mut links = vec![node];
        while let Some(next) = object_of_link(first) {
            links.push(first);
            first = next;
        }
        let last = links.last().copied().unwrap_or(node);
        let mut path = self.path(first);
        let mut ty = match self.bound_closure(last) {
            Some(ty) => {
                links.pop();
                ty
            }
            None => self.expr(first),
        };
        // A nullsafe receiver can skip the rest of the chain.
        let mut left_out = None;
        for node in links.into_iter().rev() {
            if matches!(
                node.k(),
                Kind::NullsafeMemberAccess | Kind::NullsafeMemberCall
            ) && left_out.is_none()
            {
                left_out = Some(self.flow.clone());
            }
            path = match self.path_step(node) {
                Some((_, step)) => path.and_then(|mut path| path.add(&step).map(|()| path)),
                None => Err(NoPath::Changes),
            };
            if !self.view.budget.spend(1) {
                let parts = [node.field("name"), node.field("arguments")];
                parts.into_iter().flatten().for_each(|part| self.skip(part));
                ty = Ty::Unknown;
                continue;
            }
            let declared = match node.k() {
                Kind::MemberAccess | Kind::NullsafeMemberAccess => self.member_access(node, ty),
                _ => self.member_call(node, ty),
            };
            ty = self.known_or(&path, declared);
        }
        if let Some(flow) = left_out {
            self.join(flow);
        }
        ty
    }

    fn value(&mut self, node: Node<'_>) -> Ty {
        match node.k() {
            Kind::VariableName => self.variable(node),
            Kind::Parenthesized | Kind::Suppression => {
                let inner = node.parts().into_iter().last();
                inner.map_or(Ty::Unknown, |inner| self.expr(inner))
            }
            Kind::Sequence => {
                let types = node.parts().into_iter().map(|part| self.expr(part));
                types.last().unwrap_or(Ty::Unknown)
            }
            Kind::ScopedCall => self.scoped_call(node),
            Kind::ScopedProperty => self.scoped_property(node),
            Kind::ClassConstant => self.class_constant(node),
            Kind::FunctionCall => self.function_call(node),
            Kind::New => {
                let parts = node.parts();
                let arguments = parts
                    .iter()
                    .copied()
                    .find(|part| part.k() == Kind::Arguments);
                let class = parts
                    .first()
                    .copied()
                    .filter(|part| Some(*part) != arguments);
                self.new_object(class, arguments)
            }
            Kind::Name | Kind::QualifiedName | Kind::RelativeName => self.constant_use(node),
            Kind::Assignment => {
                let hints = std::mem::take(&mut self.frame.hints);
                let right = node.field("right");
                let ty = right.map_or(Ty::Unknown, |right| self.expr(right));
                self.frame.hints = hints;
                if let Some(left) = node.field("left") {
                    if let Some(right) = right
                        && matches!(left.k(), Kind::ListLiteral | Kind::ArrayCreation)
                    {
                        self.refer_parts(left, right);
                    }
                    self.assign(left, ty.clone());
                }
                self.frame.hints.clear();
                ty
            }
            Kind::ReferenceAssignment => {
                let right = node.field("right");
                let ty = right.map_or(Ty::Unknown, |right| self.expr(right));
                if let (Some(left), Some(right)) = (node.field("left"), right) {
                    self.refer([(left, false), (right, false)]);
                    self.assign_place(left, ty.clone(), true, None);
                }
                ty
            }
            Kind::AugmentedAssignment => self.augmented_assignment(node),
            Kind::Binary => self.binary(node),
            Kind::Unary => {
                let is_not = node.has_token("!");
                if is_not {
                    let (yes, no) = self.condition(node);
                    self.flow = yes.join(no, self.view.budget);
                } else {
                    self.each(node);
                }
                Ty::Scalar
            }
            Kind::Conditional => self.conditional(node),
            Kind::Match => self.match_expression(node),
            Kind::ArrayCreation | Kind::ListLiteral => self.array(node),
            Kind::Subscript => self.subscript(node),
            Kind::AnonymousFunction | Kind::ArrowFunction => self.closure(node, &[], None),
            Kind::Cast => {
                self.each(node);
                let to = node
                    .part(Kind::CastType)
                    .map_or("", |ty| ty.text(self.source));
                match to.to_ascii_lowercase().trim() {
                    "array" => Ty::any_array(),
                    "object" => Ty::Unknown,
                    "string" | "binary" => Ty::AnyText,
                    _ => Ty::Scalar,
                }
            }
            Kind::Clone => {
                let inner = node.parts().into_iter().next();
                match inner.filter(|inner| inner.k() == Kind::Arguments) {
                    // `clone($object, ['property' => 1])`
                    Some(_) => self.clone_call(inner),
                    None => inner.map_or(Ty::Unknown, |inner| self.expr(inner)),
                }
            }
            Kind::Arguments => {
                self.arguments(Some(node), &[]);
                Ty::Unknown
            }
            Kind::Throw => {
                self.each(node);
                self.flow.is_dead = true;
                Ty::Never
            }
            Kind::Yield => {
                self.each(node);
                self.frame.is_generator = true;
                self.run_elsewhere();
                Ty::Unknown
            }
            Kind::String | Kind::Nowdoc => match literal(node, self.source) {
                Some(text) => Ty::text(&text),
                None => Ty::AnyText,
            },
            Kind::Encapsed | Kind::Heredoc => {
                self.each(node);
                Ty::AnyText
            }
            Kind::Update => {
                self.each(node);
                Ty::Scalar
            }
            Kind::Include | Kind::IncludeOnce | Kind::Require | Kind::RequireOnce => {
                self.each(node);
                // Included files execute in the caller's variable scope.
                self.forget_variables();
                Ty::Unknown
            }
            Kind::Integer | Kind::Float | Kind::Boolean | Kind::Null => Ty::Scalar,
            Kind::DynamicVariable => {
                // Interpolated `${name}` refers to `$name`.
                if let [name] = node.parts()[..] {
                    if name.k() == Kind::Name {
                        let text = name.text(self.source);
                        self.link_variable(name.place(), text, false);
                        return self.flow.get(text).cloned().unwrap_or(Ty::Unknown);
                    }
                    self.expr(name);
                }
                Ty::Unknown
            }
            Kind::ArrayElement | Kind::Argument | Kind::VariadicUnpacking => {
                self.each(node);
                Ty::Unknown
            }
            Kind::Error => Ty::Unknown,
            _ => {
                self.each(node);
                Ty::Unknown
            }
        }
    }

    fn variable(&mut self, node: Node<'_>) -> Ty {
        let Some(name) = variable(node, self.source) else {
            self.each(node);
            return Ty::Unknown;
        };
        self.link_variable(node.place(), name, false);
        if self.is_unclear(name) {
            return Ty::Unknown;
        }
        if let Some(known) = self.flow.get(name) {
            return known.clone();
        }
        if name == "this" {
            return self.frame.this.clone().unwrap_or(Ty::Unknown);
        }
        // Blade supplies the implicit loop object.
        match name == "loop" && self.out.is_template() {
            true => Ty::of_php("stdclass"),
            false => Ty::Unknown,
        }
    }

    pub(crate) fn assign(&mut self, node: Node<'_>, ty: Ty) {
        self.assign_place(node, ty, false, None);
    }

    /// Rebinding a reference must not propagate the new value to its former aliases.
    pub(crate) fn assign_place(
        &mut self,
        node: Node<'_>,
        ty: Ty,
        is_reference: bool,
        previous: Option<&mut Rebindings>,
    ) {
        match node.k() {
            Kind::VariableName => {
                if let Some(name) = variable(node, self.source) {
                    if let Some(previous) = previous {
                        self.rebind(name, previous);
                    }
                    let ty = self.write(node, name, ty);
                    if !is_reference {
                        self.change_others(name, &ty);
                    }
                }
            }
            Kind::ByRef | Kind::Parenthesized => {
                if let Some(inner) = node.parts().into_iter().next() {
                    let is_reference = is_reference || node.k() == Kind::ByRef;
                    let budget = self.view.budget;
                    let assigned =
                        budget.deeper(|| self.assign_place(inner, ty, is_reference, previous));
                    if assigned.is_none() {
                        self.skip(inner);
                    }
                }
            }
            Kind::ListLiteral | Kind::ArrayCreation => {
                self.frame.hints.clear();
                self.assign_list(node, &ty, previous);
            }
            Kind::Subscript => {
                self.frame.hints.clear();
                self.assign_element(node, ty, is_reference);
            }
            Kind::MemberAccess | Kind::NullsafeMemberAccess | Kind::ScopedProperty => {
                self.frame.hints.clear();
                let path = self.path(node);
                if let Ok(path) = &path {
                    // Read the declaration without a previous write's refinement.
                    self.flow.forget(&path.text, self.view.budget);
                }
                let declared = self.expr(node);
                let ty = match self.infer.says_more(&declared, &ty) {
                    true => declared,
                    false => ty,
                };
                self.put(&self.property(node, path), ty);
            }
            Kind::DynamicVariable => {
                self.expr(node);
                self.forget_variables();
            }
            _ => {
                self.expr(node);
            }
        }
    }

    /// A statement-level `@var` hint can refine the assigned type.
    pub(crate) fn write(&mut self, node: Node<'_>, name: &str, mut ty: Ty) -> Ty {
        if name == "this" {
            return Ty::Unknown;
        }
        let mut hints = self.frame.hints.iter();
        if let Some((_, hint)) = hints.find(|(known, _)| known.is_empty() || **known == *name) {
            ty = hint.clone();
        }
        self.define_variable(node.place(), name, &ty);
        self.put(name, ty.clone());
        ty
    }

    /// An unstable property path permits invalidation but not type refinement.
    fn property(&self, node: Node<'_>, path: Result<Path, NoPath>) -> String {
        let name = node.field("name").filter(|name| {
            name.k() == Kind::Name || variable(*name, self.source).is_some() && is_static(node)
        });
        match (path, name) {
            (Ok(path), _) => path.text,
            (Err(_), Some(name)) if is_static(node) => format!("?::{}", name.text(self.source)),
            (Err(_), Some(name)) => format!("?->{}", name.text(self.source)),
            (Err(_), None) => ANY_PROPERTY.to_owned(),
        }
    }

    fn assign_list(&mut self, node: Node<'_>, ty: &Ty, mut previous: Option<&mut Rebindings>) {
        let is_list = node.k() == Kind::ListLiteral;
        let mut position = 0;
        let mut key = None::<Node<'_>>;
        let mut children = node.children().filter(|child| !child.is_extra()).peekable();
        while let Some(child) = children.next() {
            if !child.is_named() {
                position += usize::from(child.kind() == ",");
                continue;
            }
            let is_key = children
                .peek()
                .is_some_and(|next| !next.is_named() && next.kind() == "=>");
            let (key_node, value) = match child.k() {
                Kind::ArrayElement => match child.parts()[..] {
                    [value] => (None, value),
                    [key, value] => (Some(key), value),
                    _ => continue,
                },
                _ if is_list && is_key => {
                    key = Some(child);
                    continue;
                }
                _ => (key.take(), child),
            };
            let name = match key_node {
                Some(key) => {
                    self.expr(key);
                    self.key(key)
                }
                None => Some(Name::of(&position.to_string())),
            };
            let element = self.infer.element(ty, name);
            let element = self.settled(&element);
            if self
                .view
                .budget
                .deeper(|| self.assign_place(value, element, false, previous.as_deref_mut()))
                .is_none()
            {
                self.skip(value);
            }
        }
    }

    fn assign_element(&mut self, node: Node<'_>, ty: Ty, is_reference: bool) {
        let parts = node.parts();
        let Some((base, key)) = parts.split_first() else {
            return;
        };
        let old = self.expr(*base);
        self.put_element(*base, key, old, ty, is_reference);
    }

    fn put_element(
        &mut self,
        base: Node<'_>,
        key: &[Node<'_>],
        old: Ty,
        ty: Ty,
        is_reference: bool,
    ) {
        for key in key {
            self.expr(*key);
        }
        let is_new = !self.is_known(base);
        if let Some(name) = variable(base, self.source)
            && !self.has_definition(name)
        {
            self.link_variable(base.place(), name, true);
        }
        let key = key.first().and_then(|key| self.key(*key));
        let changed = |old: Ty| -> Ty {
            match old {
                Ty::Shape(mut known) => match &key {
                    Some(key) => {
                        match known.iter().position(|(name, _)| name == key) {
                            Some(at) => known[at].1 = ty.clone(),
                            None if known.len() < MAX_KEYS => {
                                known.push((*key, ty.clone()));
                            }
                            None => return Ty::any_array(),
                        }
                        Ty::Shape(known).limited()
                    }
                    None => {
                        let (_, value) = Ty::Shape(known).items();
                        Ty::array(Ty::AnyText, value.or(ty.clone()))
                    }
                },
                Ty::Array(parts) => match (&parts.1, &key) {
                    (Ty::Never, Some(key)) => Ty::Shape(vec![(*key, ty.clone())]).limited(),
                    _ => Ty::array(parts.0, parts.1.or(ty.clone())),
                },
                other => other,
            }
        };
        let new = match old {
            Ty::Unknown if is_new => changed(Ty::array(Ty::Never, Ty::Never)),
            Ty::Union(parts) => Ty::union(parts.into_iter().map(changed)),
            old => changed(old),
        };
        if matches!(base.k(), Kind::Subscript) {
            self.dry += 1;
            let budget = self.view.budget;
            let assigned = budget.deeper(|| self.assign_element(base, new, is_reference));
            self.dry -= 1;
            if assigned.is_none() {
                self.forget_variables();
            }
            return;
        }
        match variable(base, self.source) {
            Some("this") => {}
            Some("GLOBALS") if self.is_outside() => self.forget_variables(),
            Some("GLOBALS") => self.run_elsewhere(),
            Some(name) => {
                self.put(name, new.clone());
                if !is_reference {
                    self.change_others(name, &new);
                }
            }
            None if is_property(base.k()) => {
                let path = self.path(base);
                self.put(&self.property(base, path), new);
            }
            None => {}
        }
    }

    fn is_known(&self, node: Node<'_>) -> bool {
        match variable(node, self.source) {
            Some(name) => self.flow.get(name).is_some() || self.is_dry() || self.is_written(name),
            None => true,
        }
    }

    fn has_definition(&self, name: &str) -> bool {
        self.is_dry() || self.is_written(name)
    }

    fn augmented_assignment(&mut self, node: Node<'_>) -> Ty {
        let is_default = node.has_token("??=");
        let left = node.field("left");
        let old = left.map_or(Ty::Unknown, |left| self.expr(left));
        let before = self.flow.clone();
        let right = node
            .field("right")
            .map_or(Ty::Unknown, |right| self.expr(right));
        let ty = match () {
            () if is_default => {
                self.join(before);
                old.without_null().or(right)
            }
            () if node.has_token("+=") && matches!(old, Ty::Array(_) | Ty::Shape(_)) => {
                old.or(right)
            }
            () if node.has_token(".=") => Ty::AnyText,
            () => Ty::Scalar,
        };
        if let Some(left) = left {
            // Update flow without emitting duplicate links for the left operand.
            self.dry += 1;
            self.assign(left, ty.clone());
            self.dry -= 1;
            if let Some(name) = variable(left, self.source) {
                self.link_variable(left.place(), name, true);
            }
        }
        ty
    }

    fn binary(&mut self, node: Node<'_>) -> Ty {
        if is_logical(node) {
            let (yes, no) = self.condition(node);
            self.flow = yes.join(no, self.view.budget);
            return Ty::Scalar;
        }
        // Avoid recursive descent along the left spine of sums and concatenations.
        let mut spine = vec![node];
        let mut first = node.field("left");
        while let Some(left) = first.filter(|left| left.k() == Kind::Binary && !is_logical(*left)) {
            spine.push(left);
            first = left.field("left");
        }
        let mut ty = first.map_or(Ty::Unknown, |first| self.expr(first));
        for node in spine.into_iter().rev() {
            let Some(right) = node.field("right") else {
                continue;
            };
            let operator = node
                .field("operator")
                .map_or("", |operator| operator.kind());
            let before = self.flow.clone();
            let other = self.expr(right);
            ty = match (operator, ty, other) {
                ("??", ty, other) => {
                    self.join(before);
                    ty.without_null().or(other)
                }
                ("|>", _, Ty::Callable((_, result))) => *result,
                ("|>", ..) => Ty::Unknown,
                ("+", ty @ (Ty::Array(_) | Ty::Shape(_)), other) => ty.or(other),
                (".", ..) => Ty::AnyText,
                _ => Ty::Scalar,
            };
        }
        ty
    }

    /// Split type refinements into true and false branches.
    pub(crate) fn condition(&mut self, node: Node<'_>) -> (Flow, Flow) {
        let split = match self.is_useless() {
            true => None,
            false => self.view.budget.deeper(|| self.condition_inside(node)),
        };
        split.unwrap_or_else(|| {
            self.skip(node);
            (self.flow.clone(), self.flow.clone())
        })
    }

    fn condition_inside(&mut self, node: Node<'_>) -> (Flow, Flow) {
        match node.k() {
            Kind::Parenthesized => {
                if let Some(inner) = node.parts().into_iter().last() {
                    return self.condition(inner);
                }
            }
            Kind::Unary if node.has_token("!") => {
                if let Some(inner) = node.field("argument") {
                    let (yes, no) = self.condition(inner);
                    return (no, yes);
                }
            }
            Kind::Binary => {
                let operator = node
                    .field("operator")
                    .map_or("", |operator| operator.kind());
                let (left, right) = (node.field("left"), node.field("right"));
                if let (Some(left), Some(right)) = (left, right) {
                    match operator {
                        "&&" | "and" => {
                            let (yes, no) = self.condition(left);
                            self.flow = yes;
                            let (both, not_right) = self.condition(right);
                            return (both, no.join(not_right, self.view.budget));
                        }
                        "||" | "or" => {
                            let (yes, no) = self.condition(left);
                            self.flow = no;
                            let (right_yes, neither) = self.condition(right);
                            return (yes.join(right_yes, self.view.budget), neither);
                        }
                        "instanceof" => {
                            let ty = self.expr(left);
                            let class = self.class_operand(right);
                            return self.split(left, &ty, &class);
                        }
                        "===" | "==" | "!==" | "!=" => {
                            let (one, other) = (self.expr(left), self.expr(right));
                            let split = match (self.class_of(left), self.class_of(right)) {
                                (Some(object), _) => self.split_by_name(object, &other),
                                (_, Some(object)) => self.split_by_name(object, &one),
                                _ => None,
                            };
                            if let Some((yes, no)) = split {
                                return match operator.starts_with('!') {
                                    true => (no, yes),
                                    false => (yes, no),
                                };
                            }
                            return (self.flow.clone(), self.flow.clone());
                        }
                        _ => {}
                    }
                }
            }
            Kind::FunctionCall => {
                let name = node
                    .field("function")
                    .map_or("", |name| name.text(self.source));
                let name = name.trim_start_matches('\\');
                if ["is_a", "is_subclass_of"]
                    .iter()
                    .any(|own| own.eq_ignore_ascii_case(name))
                {
                    self.expr(node);
                    let values = node.field("arguments").into_iter().flat_map(NodeExt::parts);
                    let values = values.filter_map(|argument| argument.parts().into_iter().last());
                    let values = values.collect::<Vec<_>>();
                    if let [object, class, ..] = values[..] {
                        self.dry += 1;
                        let ty = self.expr(object);
                        let class = self.expr(class);
                        self.dry -= 1;
                        if values.len() == 2 || has_object(&ty) {
                            let class = self.object_of(&class);
                            return self.split(object, &ty, &class);
                        }
                    }
                    return (self.flow.clone(), self.flow.clone());
                }
            }
            _ => {}
        }
        self.expr(node);
        (self.flow.clone(), self.flow.clone())
    }

    fn class_of<'t>(&self, node: Node<'t>) -> Option<Node<'t>> {
        match node.k() {
            Kind::ClassConstant => match node.parts()[..] {
                [object, name] if name.text(self.source) == "class" => {
                    matches!(object.k(), Kind::VariableName | Kind::MemberAccess).then_some(object)
                }
                _ => None,
            },
            Kind::FunctionCall => {
                let name = node.field("function")?.text(self.source);
                if !name
                    .trim_start_matches('\\')
                    .eq_ignore_ascii_case("get_class")
                {
                    return None;
                }
                node.field("arguments")?
                    .parts()
                    .first()?
                    .parts()
                    .first()
                    .copied()
            }
            _ => None,
        }
    }

    fn split_by_name(&mut self, object: Node<'_>, name: &Ty) -> Option<(Flow, Flow)> {
        let Ty::ClassName(class) = name else {
            return None;
        };
        let path = self.path(object).ok()?;
        let mut yes = self.flow.clone();
        yes.narrow(&path.text, (**class).clone(), self.view.budget);
        Some((yes, self.flow.clone()))
    }

    fn split(&mut self, node: Node<'_>, ty: &Ty, class: &Ty) -> (Flow, Flow) {
        let (mut yes, mut no) = (self.flow.clone(), self.flow.clone());
        if let Ok(path) = self.path(node) {
            yes.narrow(&path.text, self.infer.narrowed(ty, class), self.view.budget);
            no.narrow(&path.text, self.infer.without(ty, class), self.view.budget);
        }
        (yes, no)
    }

    fn class_operand(&mut self, node: Node<'_>) -> Ty {
        if let Some(ty) = self.class_reference(node) {
            return ty;
        }
        let ty = self.expr(node);
        self.object_of(&ty)
    }

    pub(crate) fn object_of(&self, ty: &Ty) -> Ty {
        let parts = ty.alternatives().iter().filter_map(|part| match part {
            Ty::ClassName(class) => Some((**class).clone()),
            Ty::Text(text) => Some(Ty::class(text.class)),
            Ty::Class(..) | Ty::Intersection(_) | Ty::Parameter(_) => Some(part.clone()),
            Ty::Scalar if matches!(ty, Ty::Union(_)) => None,
            _ => Some(Ty::Unknown),
        });
        Ty::union(parts)
    }

    fn conditional(&mut self, node: Node<'_>) -> Ty {
        let Some(condition) = node.field("condition") else {
            return Ty::Unknown;
        };
        let body = node.field("body");
        let mut first = Ty::Unknown;
        let (yes, no) = match body {
            Some(_) => self.condition(condition),
            None => {
                first = self.expr(condition);
                (self.flow.clone(), self.flow.clone())
            }
        };
        self.flow = yes;
        if let Some(body) = body {
            first = self.expr(body);
        }
        let done = std::mem::replace(&mut self.flow, no);
        let other = node.field("alternative");
        let other = other.map_or(Ty::Unknown, |other| self.expr(other));
        self.join(done);
        match body {
            Some(_) => first.or(other),
            None => first.without_null().or(other),
        }
    }

    fn match_expression(&mut self, node: Node<'_>) -> Ty {
        let subject = node.field("condition");
        let mut is_true = false;
        if let Some(subject) = subject {
            self.expr(subject);
            is_true = subject.text(self.source).trim_matches(['(', ')', ' ']) == "true";
        }
        let mut done = Flow::dead();
        let mut types = Vec::new();
        for arm in node.field("body").into_iter().flat_map(NodeExt::parts) {
            let mut next = self.flow.clone();
            if let Some(conditions) = arm.field("conditional_expressions") {
                let mut holds = Flow::dead();
                for condition in conditions.parts() {
                    match is_true {
                        true => {
                            let (yes, no) = self.condition(condition);
                            holds = holds.join(yes, self.view.budget);
                            self.flow = no;
                        }
                        false => {
                            self.expr(condition);
                            holds = holds.join(self.flow.clone(), self.view.budget);
                        }
                    }
                }
                next = std::mem::replace(&mut self.flow, holds);
            }
            if let Some(result) = arm.field("return_expression") {
                types.push(self.expr(result));
            }
            done = done.join(std::mem::replace(&mut self.flow, next), self.view.budget);
        }
        self.flow = done;
        Ty::union(types)
    }

    fn array(&mut self, node: Node<'_>) -> Ty {
        let elements = node.parts();
        let mut shape = Some(Vec::<(Name, Ty)>::new());
        let mut keys = Vec::new();
        let mut values = Vec::new();
        let mut position = 0_u64;
        for element in &elements {
            let parts = element.parts();
            if element.k() == Kind::VariadicUnpacking
                || parts
                    .first()
                    .is_some_and(|part| part.k() == Kind::VariadicUnpacking)
            {
                let inner = match element.k() {
                    Kind::VariadicUnpacking => parts.first().copied(),
                    _ => parts.first().and_then(|part| part.parts().first().copied()),
                };
                let ty = inner.map_or(Ty::Unknown, |inner| self.expr(inner));
                let (key, value) = self.infer.iterated(&ty);
                keys.push(key);
                values.push(self.settled(&value));
                shape = None;
                continue;
            }
            let (key, value) = match parts[..] {
                _ if element.k() != Kind::ArrayElement => (None, *element),
                [value] => (None, value),
                [key, value] => (Some(key), value),
                _ => continue,
            };
            let name = match key {
                Some(key) => {
                    self.expr(key);
                    keys.push(Ty::AnyText);
                    let text = self.key_text(key);
                    if let Some(Ok(number)) = text.as_ref().map(|text| text.parse::<u64>()) {
                        position = position.max(number.saturating_add(1));
                    }
                    text.map(|text| Name::of(&text))
                }
                None => {
                    let text = position.to_string();
                    position = position.saturating_add(1);
                    Some(Name::of(&text))
                }
            };
            let ty = match value.k() {
                Kind::ByRef => self.lost_reference(value),
                _ => self.expr(value),
            };
            match (&mut shape, name) {
                (Some(shape), Some(name)) if shape.len() < MAX_KEYS => {
                    // Duplicate keys retain the last value.
                    shape.retain(|(known, _)| *known != name);
                    shape.push((name, ty.clone()));
                }
                (shape, _) => *shape = None,
            }
            values.push(ty);
        }
        if let [class, name] = &elements[..] {
            self.link_callable(*class, *name, &values);
        }
        match shape {
            Some(shape) if !shape.is_empty() => Ty::Shape(shape).limited(),
            Some(_) => Ty::array(Ty::Never, Ty::Never),
            None => Ty::array(Ty::union(keys), Ty::union(values)),
        }
    }

    /// A reference stored in an array can escape local tracking.
    fn lost_reference(&mut self, node: Node<'_>) -> Ty {
        let Some(place) = node.parts().into_iter().next() else {
            return Ty::Unknown;
        };
        if variable(place, self.source) == Some("this") {
            return self.expr(place);
        }
        self.lose(place);
        self.assign_place(place, Ty::Unknown, true, None);
        Ty::Unknown
    }

    /// `[Some::class, 'method']` and `[$object, 'method']` name a method.
    fn link_callable(&mut self, class: Node<'_>, name: Node<'_>, values: &[Ty]) {
        let (class, name) = match (class.parts()[..].first(), name.parts()[..].first()) {
            (Some(class), Some(name)) => (*class, *name),
            _ => return,
        };
        let is_object = class.text(self.source) == "$this"
            || matches!(class.k(), Kind::ClassConstant | Kind::VariableName);
        if self.is_dry() || !is_object || name.k() != Kind::String {
            return;
        }
        let Some(text) = literal(name, self.source) else {
            return;
        };
        let object = self.object_of(&values[0]);
        if text.is_empty() || object.is_unknown() {
            return;
        }
        let targets = self.members(&object, Space::Method, &text);
        if !targets.is_complete() {
            return;
        }
        for (found, _) in &targets.found {
            self.link_member(literal_place(name), found);
        }
    }

    fn subscript(&mut self, node: Node<'_>) -> Ty {
        let parts = node.parts();
        let Some((base, keys)) = parts.split_first() else {
            return Ty::Unknown;
        };
        let ty = self.expr(*base);
        let mut key = None;
        for node in keys {
            key = self.key(*node);
            if !self.is_bare_key(*node) {
                self.expr(*node);
            }
        }
        match self.path(node) {
            Err(NoPath::TooLong) => return Ty::Unknown,
            Ok(path) => {
                if let Some(known) = self.flow.get(&path.text) {
                    return known.clone();
                }
            }
            Err(NoPath::Changes) => {}
        }
        let ty = self.infer.element(&ty, key);
        self.settled(&ty)
    }

    pub(crate) fn class_reference(&mut self, node: Node<'_>) -> Option<Ty> {
        if !is_name(node.k()) && node.k() != Kind::RelativeScope {
            return None;
        }
        let text = node.text(self.source);
        let own = |this: &Self| this.own_type().unwrap_or(Ty::Unknown);
        if text.eq_ignore_ascii_case("self") {
            return Some(own(self));
        }
        if text.eq_ignore_ascii_case("static") {
            return Some(self.frame.this.clone().unwrap_or_else(|| own(self)));
        }
        if text.eq_ignore_ascii_case("parent") {
            let inside = self.inside.as_ref();
            let parent = inside.and_then(|inside| match inside.info.around.is_trait {
                true => None,
                false => inside.class.header.parents.first().cloned(),
            });
            return Some(parent.unwrap_or(Ty::Unknown));
        }
        let place = last_part(node).place();
        let Some(class) = self.imports.class(&name_text(node, self.source)) else {
            self.link_open(place);
            return Some(Ty::Unknown);
        };
        self.link_class(place, class);
        Some(Ty::class(class))
    }

    fn scope(&mut self, node: Option<Node<'_>>) -> Ty {
        let Some(node) = node else {
            return Ty::Unknown;
        };
        if let Some(ty) = self.class_reference(node) {
            return ty;
        }
        let ty = self.expr(node);
        self.object_of(&ty)
    }

    pub(crate) fn members(&self, ty: &Ty, space: Space, name: &str) -> Targets<'v> {
        let wanted = Wanted::new(space, name, self.from());
        self.infer.members(ty, wanted, &self.frame.bounds)
    }

    /// In a trait, `self` is the consuming class. It can replace methods and properties
    /// but must keep compatible constants.
    fn scoped_members(
        &self,
        node: Option<Node<'_>>,
        scope: &Ty,
        space: Space,
        name: &str,
    ) -> Targets<'v> {
        let mut targets = self.members(scope, space, name);
        let is_named = |node: Node<'_>| is_name(node.k()) || node.k() == Kind::RelativeScope;
        let is_static = |node: Node<'_>| node.text(self.source).eq_ignore_ascii_case("static");
        targets.is_exact = node.is_some_and(|node| is_named(node) && !is_static(node));
        let is_self = node.is_some_and(|node| node.text(self.source).eq_ignore_ascii_case("self"));
        let can_change = is_self && space != Space::Constant;
        let around = self.inside.as_ref().filter(|_| can_change);
        let Some(inside) = around.filter(|inside| inside.info.around.is_trait) else {
            return targets;
        };
        let own = inside.class.key;
        let mut found = targets.found.iter();
        match found.any(|(found, _)| self.view.is_replaced(own, found.member)) {
            true => Targets::open(),
            false => targets,
        }
    }

    fn link_members(&mut self, place: Span, targets: &Targets<'v>, space: Space, name: &str) {
        if self.is_dry() {
            return;
        }
        for (found, _) in &targets.found {
            self.link_member(place, found);
        }
        let is_open = match targets.others {
            Others::None | Others::Model => targets.is_empty(),
            Others::Laravel | Others::Outside => false,
            Others::Partly | Others::Unknown => true,
        };
        // Accessors and magic getters can expose undeclared properties.
        let is_made = || {
            space == Space::Property
                && (self.view.has_accessor(name)
                    || targets.others == Others::Unknown && self.view.has_method(name))
        };
        // A project macro can extend a class outside the repository.
        let is_macro = || space == Space::Method && targets.is_empty() && self.view.is_macro(name);
        if is_open && (self.view.is_declared(space, space.name(name)) || is_made()) || is_macro() {
            self.link_open(place);
        } else if targets.found.is_empty() {
            self.link_outside(place);
        }
    }

    fn member_types(&self, targets: &Targets<'v>) -> Ty {
        if !targets.is_complete() || targets.is_empty() {
            return Ty::Unknown;
        }
        let types = targets.found.iter().map(|(found, receiver)| {
            let ty = self.infer.type_through(found, receiver, targets.is_exact);
            let ty = ty.unwrap_or(Ty::Unknown);
            let no_bounds = Vec::new();
            let solution = self.own_solution();
            self.infer
                .settle(&ty, receiver, &solution, &no_bounds, &|_| Passed::Unknown)
        });
        Ty::union(types.chain(targets.known.iter().cloned()))
    }

    fn own_solution(&self) -> Solution {
        let bounds = self.frame.bounds.iter();
        bounds.map(|(key, _)| (*key, Ty::Parameter(*key))).collect()
    }

    fn member_access(&mut self, node: Node<'_>, object: Ty) -> Ty {
        let Some(name) = node.field("name") else {
            return Ty::Unknown;
        };
        if name.k() != Kind::Name {
            self.expr(name);
            return Ty::Unknown;
        }
        let text = name.text(self.source);
        let targets = self.members(&object, Space::Property, text);
        self.link_members(name.place(), &targets, Space::Property, text);
        self.member_types(&targets)
    }

    fn scoped_property(&mut self, node: Node<'_>) -> Ty {
        let scope_node = node.field("scope");
        let scope = self.scope(scope_node);
        let Some(name) = node.field("name") else {
            return Ty::Unknown;
        };
        let Some(text) = variable(name, self.source) else {
            self.expr(name);
            return Ty::Unknown;
        };
        let targets = self.scoped_members(scope_node, &scope, Space::Property, text);
        self.link_members(name.place(), &targets, Space::Property, text);
        self.known_or(&self.path(node), self.member_types(&targets))
    }

    fn class_constant(&mut self, node: Node<'_>) -> Ty {
        let parts = node.parts();
        let Some((scope_node, rest)) = parts.split_first() else {
            return Ty::Unknown;
        };
        let scope = self.scope(Some(*scope_node));
        let Some(name) = rest.first() else {
            return Ty::Unknown;
        };
        if name.k() != Kind::Name {
            self.expr(*name);
            return Ty::Unknown;
        }
        if name.named_children().next().is_some() {
            self.each(*name);
            return Ty::Unknown;
        }
        let text = name.text(self.source);
        if text.eq_ignore_ascii_case("class") {
            return Ty::ClassName(Box::new(scope)).limited();
        }
        let targets = self.scoped_members(Some(*scope_node), &scope, Space::Constant, text);
        self.link_members(name.place(), &targets, Space::Constant, text);
        self.member_types(&targets)
    }

    fn constant_use(&mut self, node: Node<'_>) -> Ty {
        let Some(name) = self.imports.constant(&name_text(node, self.source)) else {
            self.link_open(last_part(node).place());
            return Ty::Unknown;
        };
        let mut full = name.name;
        if let Some(fallback) = name.fallback {
            match self.view.constant(full) {
                Choice::Nothing => full = fallback,
                Choice::One(constant)
                    if constant.facts.declares != Declares::Always
                        && !matches!(self.view.constant(fallback), Choice::Nothing) =>
                {
                    self.link_open(last_part(node).place());
                    return Ty::Unknown;
                }
                _ => {}
            }
        }
        self.link_constant(last_part(node).place(), full);
        match self.view.constant(full) {
            Choice::One(constant) if !constant.is_repeated => {
                constant.facts.ty.clone().unwrap_or(Ty::Unknown)
            }
            _ => Ty::Unknown,
        }
    }

    fn call_members(&mut self, targets: &Targets<'v>, arguments: Option<Node<'_>>) -> Ty {
        let callees = targets.found.iter();
        let callees = callees
            .map(|(found, receiver)| self.infer.method_callee(found, receiver, targets.is_exact));
        let callees = callees.collect::<Vec<_>>();
        let is_placeholder = is_placeholder(arguments);
        let arguments = self.arguments(arguments, &callees);
        if !targets.is_complete() || targets.is_empty() {
            return Ty::Unknown;
        }
        if callees.is_empty() {
            return Ty::union(targets.known.iter().cloned());
        }
        self.called(&callees, &arguments, is_placeholder)
    }

    fn called(
        &mut self,
        callees: &[Callee<'v>],
        arguments: &[Argument],
        is_placeholder: bool,
    ) -> Ty {
        let own = self.own_solution();
        let types = callees.iter();
        let types = types.map(|callee| self.infer.result(callee, arguments, &own));
        let ty = Ty::union(types);
        if is_placeholder {
            return Ty::Callable((Vec::new(), Box::new(ty))).limited();
        }
        if callees.iter().all(|callee| callee.is_never) {
            self.flow.is_dead = true;
            return Ty::Never;
        }
        // An empty element type does not imply that the call never returns.
        match ty {
            Ty::Never => Ty::Unknown,
            ty => ty,
        }
    }

    fn member_call(&mut self, node: Node<'_>, object: Ty) -> Ty {
        let arguments = node.field("arguments");
        let Some(name) = node.field("name") else {
            return Ty::Unknown;
        };
        if name.k() != Kind::Name {
            self.expr(name);
            self.arguments(arguments, &[]);
            return Ty::Unknown;
        }
        let text = name.text(self.source);
        if let Ty::Callable((_, result)) = &object {
            let result = match &*text.to_ascii_lowercase() {
                "call" | "__invoke" => Some((**result).clone()),
                "bindto" => Some(object.clone()),
                _ => None,
            };
            if let Some(result) = result {
                self.link_outside(name.place());
                self.arguments(arguments, &[]);
                return result;
            }
        }
        let targets = self.members(&object, Space::Method, text);
        self.link_members(name.place(), &targets, Space::Method, text);
        let mut found = targets.found.iter();
        self.view_method(
            node,
            text,
            found.any(|(found, _)| found.origin == Origin::Project),
        );
        let ty = self.call_members(&targets, arguments);
        self.assert_class(text, arguments);
        ty
    }

    /// `Closure::call` binds `$this` and visibility to the supplied object.
    fn bound_closure(&mut self, node: Node<'_>) -> Option<Ty> {
        let (object, name) = (node.field("object")?, node.field("name")?);
        let method = name.text(self.source).to_ascii_lowercase();
        if !matches!(&*method, "call" | "bindto") {
            return None;
        }
        let mut closure = object;
        while closure.k() == Kind::Parenthesized && self.view.budget.spend(1) {
            closure = closure.parts().into_iter().next()?;
        }
        if !matches!(closure.k(), Kind::AnonymousFunction | Kind::ArrowFunction) {
            return None;
        }
        self.link_outside(name.place());
        let arguments = self.arguments(node.field("arguments"), &[]);
        let this = arguments
            .first()
            .map_or(Ty::Unknown, |argument| argument.ty.clone());
        Some(match self.closure(closure, &[], Some(this)) {
            Ty::Callable((_, result)) if method == "call" => *result,
            ty => ty,
        })
    }

    fn scoped_call(&mut self, node: Node<'_>) -> Ty {
        let scope_node = node.field("scope");
        let scope = self.scope(scope_node);
        let arguments = node.field("arguments");
        let Some(name) = node.field("name") else {
            return Ty::Unknown;
        };
        if name.k() != Kind::Name {
            self.expr(name);
            self.arguments(arguments, &[]);
            return Ty::Unknown;
        }
        let text = name.text(self.source);
        self.view_facade(&scope, text, arguments);
        let mut targets = self.scoped_members(scope_node, &scope, Space::Method, text);
        self.link_members(name.place(), &targets, Space::Method, text);
        // `parent::create()` and `self::create()` preserve the late-bound class.
        if scope_node.is_some_and(|scope| scope.k() == Kind::RelativeScope)
            && let Some(this) = &self.frame.this
        {
            for (_, receiver) in &mut targets.found {
                receiver.clone_from(this);
            }
        }
        let ty = self.call_members(&targets, arguments);
        self.assert_class(text, arguments);
        ty
    }

    /// A successful PHPUnit `assertInstanceOf` narrows the value for subsequent statements.
    fn assert_class(&mut self, name: &str, arguments: Option<Node<'_>>) {
        let is_first = name.eq_ignore_ascii_case("assertInstanceOf");
        if !is_first && !name.eq_ignore_ascii_case("isInstanceOf") {
            return;
        }
        let values = arguments.into_iter().flat_map(NodeExt::parts);
        let values = values.filter_map(|argument| argument.parts().into_iter().last());
        let values = values.take(2).collect::<Vec<_>>();
        let [one, other] = values[..] else { return };
        let (class, value) = if is_first { (one, other) } else { (other, one) };
        let Ok(path) = self.path(value) else { return };
        self.dry += 1;
        let (class, ty) = (self.expr(class), self.expr(value));
        self.dry -= 1;
        let class = self.object_of(&class);
        if !class.is_unknown() {
            let ty = self.infer.narrowed(&ty, &class);
            self.flow.narrow(&path.text, ty, self.view.budget);
        }
    }

    pub(crate) fn new_object(
        &mut self,
        class: Option<Node<'_>>,
        arguments: Option<Node<'_>>,
    ) -> Ty {
        let Some(node) = class else {
            self.arguments(arguments, &[]);
            return Ty::Unknown;
        };
        if node.k() == Kind::AnonymousClass {
            let number = self.lowered.classes.get(&node.id()).copied();
            let info = number.and_then(|number| self.lowered.infos.get(number as usize));
            let ty = info.map_or(Ty::Unknown, |info| Ty::class(info.around.name));
            self.construct(None, &ty, node.part(Kind::Arguments));
            if !self.is_dry() {
                let flow = self.flow.clone();
                let frame = std::mem::take(&mut self.frame);
                self.class(node);
                self.frame = frame;
                self.flow = flow;
            }
            return ty;
        }
        let ty = match self.class_reference(node) {
            Some(ty) => ty,
            None => {
                let ty = self.expr(node);
                self.object_of(&ty)
            }
        };
        self.view_content(&ty, arguments);
        self.construct(is_name(node.k()).then_some(node), &ty, arguments)
    }

    /// Infer class type arguments from the constructor call.
    fn construct(&mut self, class: Option<Node<'_>>, ty: &Ty, arguments: Option<Node<'_>>) -> Ty {
        let mut open = ty.clone();
        if let Ty::Class((name, parts)) = ty
            && parts.is_empty()
            && let Choice::One(class) = self.view.class(*name)
            && !class.header.templates.is_empty()
        {
            let templates = class.header.templates.iter();
            let parts = templates.map(|template| Ty::Parameter((Scope::Class, template.name)));
            open = Ty::Class((*name, parts.collect()));
        }
        let targets = self.members(&open, Space::Method, "__construct");
        let callee = match &targets.found[..] {
            [(found, receiver)] => {
                let mut callee = self.infer.method_callee(found, receiver, true);
                if let Some(class) = class
                    && found.origin == Origin::Project
                {
                    self.link_member(last_part(class).place(), found);
                    // `new self` fixes the constructor even if inherited; `new static` does not.
                    if targets.is_complete()
                        && !class.text(self.source).eq_ignore_ascii_case("static")
                        && found.way == Way::Itself
                        && receiver == &open
                        && !found.is_unsure
                        && !found.member.facts.is_abstract
                    {
                        callee.constructor = Some(found.class);
                    }
                }
                Some(callee)
            }
            _ => None,
        };
        let arguments = self.arguments(arguments, callee.as_slice());
        if open == *ty {
            return ty.clone();
        }
        let solution = match &callee {
            Some(callee) => self.infer.solution(callee, &arguments),
            None => Vec::new(),
        };
        self.infer
            .settle(&open, &Ty::Unknown, &solution, &Vec::new(), &|_| {
                Passed::Unknown
            })
    }

    fn function_call(&mut self, node: Node<'_>) -> Ty {
        let arguments = node.field("arguments");
        let Some(function_node) = node.field("function") else {
            return Ty::Unknown;
        };
        if !is_name(function_node.k()) {
            let ty = self.expr(function_node);
            return self.call_value(&ty, arguments);
        }
        let text = name_text(function_node, self.source);
        if self.directive(&text, arguments) {
            return Ty::Unknown;
        }
        let Some(name) = self.imports.function(&text) else {
            self.link_open(last_part(function_node).place());
            self.arguments(arguments, &[]);
            return Ty::Unknown;
        };
        let mut full = name.name;
        if let Some(fallback) = name.fallback {
            match self.view.function(full) {
                Choice::Nothing => full = fallback,
                // A conditional declaration can leave the global fallback callable.
                Choice::One(function)
                    if function.facts.declares != Declares::Always
                        && !matches!(self.view.function(fallback), Choice::Nothing) =>
                {
                    self.link_open(last_part(function_node).place());
                    self.arguments(arguments, &[]);
                    return Ty::Unknown;
                }
                _ => {}
            }
        }
        self.link_function(last_part(function_node).place(), full);
        let short = text.trim_start_matches('\\').to_ascii_lowercase();
        self.view_function(&short, arguments);
        match &*short {
            "compact" => self.compact(arguments),
            "eval" => self.forget_variables(),
            "assert" => {
                let mut arguments = arguments.into_iter().flat_map(NodeExt::parts);
                let first = arguments.next();
                if let Some(condition) = first.and_then(|first| first.parts().into_iter().last()) {
                    let (holds, otherwise) = self.condition(condition);
                    self.flow = otherwise;
                    arguments.for_each(|other| self.each(other));
                    self.flow = holds;
                }
                return Ty::Scalar;
            }
            "get_class" | "get_debug_type" => {
                let arguments = self.arguments(arguments, &[]);
                let ty = arguments.into_iter().next().map(|argument| argument.ty);
                return match ty {
                    Some(ty) if has_object(&ty) => Ty::ClassName(Box::new(ty)).limited(),
                    _ => Ty::Scalar,
                };
            }
            "die" | "exit" => {
                self.arguments(arguments, &[]);
                self.flow.is_dead = true;
                return Ty::Never;
            }
            _ => {}
        }
        let Choice::One(function) = self.view.function(full) else {
            self.arguments(arguments, &[]);
            return Ty::Unknown;
        };
        let is_php = function.origin == Origin::Php;
        let signature = &function.facts.signature;
        let templates = signature.templates.iter();
        let declared = self
            .infer
            .declared(signature.native.as_ref(), signature.doc.as_ref());
        let declared = declared.or_else(|| signature.inferred.clone());
        let callee = Callee {
            parameters: &signature.parameters,
            constructor: None,
            types: self.infer.parameters(&signature.parameters),
            result: declared
                .filter(|_| !function.is_repeated)
                .unwrap_or(Ty::Unknown),
            receiver: Ty::Unknown,
            bounds: templates
                .map(|template| ((Scope::Function, template.name), template.bound.clone()))
                .collect(),
            origin: function.origin,
            is_never: !function.is_repeated
                && [&signature.native, &signature.doc]
                    .iter()
                    .any(|ty| **ty == Some(Ty::Never)),
            keeps_elements: is_php && KEEPS_ELEMENTS.contains(&&*short),
        };
        let callees = std::slice::from_ref(&callee);
        let values = self.arguments(arguments, callees);
        match &*short {
            "extract" => self.forget_variables(),
            "array_push" | "array_unshift" if is_php => {
                let added = values.iter().skip(1).map(|value| value.ty.clone());
                self.add_elements(arguments, Ty::union(added));
            }
            "array_splice" if is_php => {
                let is_plain = |value: &Argument| value.name.is_none() && !value.is_unpacked;
                let added = match &values[..] {
                    values if !values.iter().all(is_plain) => Ty::Unknown,
                    // Treat a non-array as a singleton.
                    [_, _, _, added, ..] => {
                        Ty::union(added.ty.alternatives().iter().map(|part| match part {
                            Ty::Array(_) | Ty::Shape(_) => part.clone().items().1,
                            part => part.clone(),
                        }))
                    }
                    _ => Ty::Never,
                };
                self.add_elements(arguments, added);
            }
            _ => {}
        }
        self.called(callees, &values, is_placeholder(arguments))
    }

    fn add_elements(&mut self, arguments: Option<Node<'_>>, ty: Ty) {
        let first = arguments.and_then(|all| all.parts().into_iter().next());
        let array = first.and_then(|first| first.parts().into_iter().last());
        let Some(array) = array else { return };
        self.dry += 1;
        let old = self.expr(array);
        self.put_element(array, &[], old, ty, false);
        self.dry -= 1;
    }

    /// `compact('one', ['two'])` reads `$one` and `$two`.
    fn compact(&mut self, arguments: Option<Node<'_>>) {
        let values = arguments.into_iter().flat_map(NodeExt::parts);
        for value in values.filter_map(|argument| argument.parts().into_iter().last()) {
            if !matches!(
                value.k(),
                Kind::String | Kind::Encapsed | Kind::ArrayCreation
            ) {
                continue;
            }
            for part in value
                .descendants()
                .take_while(|_| self.view.budget.spend(4))
            {
                let name = part.text(self.source);
                if part.k() == Kind::StringContent && self.has_variable(name) {
                    self.link_variable(part.place(), name, false);
                }
            }
        }
    }

    fn call_value(&mut self, ty: &Ty, arguments: Option<Node<'_>>) -> Ty {
        if let Ty::Callable((_, result)) = ty {
            let result = (**result).clone();
            self.arguments(arguments, &[]);
            return result;
        }
        if !matches!(ty, Ty::Class(..)) {
            self.arguments(arguments, &[]);
            return Ty::Unknown;
        }
        let targets = self.members(ty, Space::Method, "__invoke");
        self.call_members(&targets, arguments)
    }

    fn clone_call(&mut self, arguments: Option<Node<'_>>) -> Ty {
        let all = self.arguments(arguments, &[]);
        let object = Some(Name::of("object"));
        let object = match all.first() {
            Some(first) if first.name.is_none() && !first.is_unpacked => Some(first),
            _ => all.iter().find(|argument| argument.name == object),
        };
        let ty = object.map_or(Ty::Unknown, |object| object.ty.clone());
        match is_placeholder(arguments) {
            true => Ty::Callable((Vec::new(), Box::new(Ty::Unknown))),
            false => ty,
        }
    }

    pub(crate) fn arguments(
        &mut self,
        node: Option<Node<'_>>,
        callees: &[Callee<'v>],
    ) -> Vec<Argument> {
        let mut all = Vec::new();
        let mut closures = Vec::new();
        let nodes = node.into_iter().flat_map(NodeExt::parts);
        for (position, node) in nodes.enumerate() {
            if node.k() != Kind::Argument {
                continue;
            }
            let label = node.field("name");
            let value = node.parts().into_iter().find(|part| Some(*part) != label);
            let Some(value) = value else { continue };
            let name = label.map(|name| Name::of(name.text(self.source)));
            let parameters = callees.iter().filter_map(|callee| {
                let at = callee.parameter(position, name, self.view.budget)?;
                Some((callee, &callee.parameters[at], callee.types.get(at)))
            });
            let parameters = parameters.collect::<SmallVec<[_; 1]>>();
            // The label names the parameter, even if the property it declares is private.
            if let (Some(label), [(callee, parameter, _)]) = (label, &parameters[..])
                && parameter.is_promoted
                && !self.is_dry()
                && let Some(class) = callee.constructor.and_then(|key| self.view.class_at(key))
                && class.others.is_empty()
                && let Some(property) =
                    self.view
                        .own_member(&Instance::itself(class), Space::Property, parameter.name)
                && !property.is_unsure
            {
                self.link_member(label.place(), &property);
            }
            let ty = match value.k() {
                Kind::AnonymousFunction | Kind::ArrowFunction => {
                    closures.push((all.len(), value, position));
                    Ty::Callable((Vec::new(), Box::new(Ty::Unknown)))
                }
                Kind::VariadicUnpacking => {
                    let all = value.parts().into_iter().next();
                    let all = all.map_or(Ty::Unknown, |all| self.expr(all));
                    self.settled(&self.infer.iterated(&all).1)
                }
                _ => {
                    let ty = match parameters
                        .iter()
                        .any(|(_, parameter, _)| parameter.is_reference)
                    {
                        true => {
                            let declared = match (callees, &parameters[..]) {
                                ([_], [(_, _, Some(ty))]) => (*ty).clone(),
                                _ => Ty::Unknown,
                            };
                            let mut callees = parameters.iter().map(|(callee, ..)| callee);
                            let keeps_elements = callees.all(|callee| callee.keeps_elements);
                            self.reference_argument(value, declared, keeps_elements)
                        }
                        false => self.expr(value),
                    };
                    if let ([_], [(_, _, declared)]) = (callees, &parameters[..]) {
                        self.link_function_text(value, *declared);
                    }
                    ty
                }
            };
            all.push(Argument {
                name,
                ty,
                is_unpacked: value.k() == Kind::VariadicUnpacking,
            });
        }
        if !closures.is_empty() {
            self.closure_arguments(closures, &mut all, callees);
        }
        // Assume built-ins without callable parameters cannot invoke user code.
        let runs_code = |ty: &Ty| {
            let mut parts = ty.alternatives().iter();
            parts.any(|part| matches!(part, Ty::Callable(..)))
        };
        let mut callees = callees.iter();
        let is_plain = callees.len() > 0
            && callees
                .all(|callee| callee.origin == Origin::Php && !callee.types.iter().any(runs_code));
        if !is_plain && !is_placeholder(node) {
            self.run_elsewhere();
        }
        all
    }

    /// Defer callbacks until other arguments have constrained the generic types.
    fn closure_arguments(
        &mut self,
        closures: Vec<(usize, Node<'_>, usize)>,
        all: &mut [Argument],
        callees: &[Callee<'v>],
    ) {
        let own = self.own_solution();
        let solutions = callees.iter().map(|callee| {
            let mut solution = self.infer.solution(callee, all);
            add_own(&mut solution, &own);
            solution
        });
        let solutions = solutions.collect::<Vec<_>>();
        for (number, node, position) in closures {
            let name = all[number].name;
            let calls = callees.iter().zip(&solutions).map(|(callee, solution)| {
                let at = callee.parameter(position, name, self.view.budget)?;
                Some(self.expected(callee, at, solution))
            });
            let mut calls = calls.collect::<Vec<_>>().into_iter();
            let first = calls.next().flatten().unwrap_or_default();
            let (expected, this) = calls.fold(first, |(types, this), other| {
                let (others, other_this) = other.unwrap_or_default();
                let types = types
                    .into_iter()
                    .zip(others)
                    .map(|(one, other)| one.or(other));
                let this = match (this, other_this) {
                    (None, None) => None,
                    (one, other) => {
                        Some(one.unwrap_or(Ty::Unknown).or(other.unwrap_or(Ty::Unknown)))
                    }
                };
                (types.collect(), this)
            });
            all[number].ty = self.closure(node, &expected, this);
        }
    }

    /// Instantiate callback parameters and the bound `$this` for this call.
    fn expected(
        &self,
        callee: &Callee<'v>,
        at: usize,
        solution: &Solution,
    ) -> (Vec<Ty>, Option<Ty>) {
        let settle = |ty: &Ty| {
            self.infer
                .settle(ty, &callee.receiver, solution, &callee.bounds, &|_| {
                    Passed::Unknown
                })
        };
        let mut callables = callee.types.get(at).into_iter().flat_map(Ty::alternatives);
        let mut callables = callables.by_ref().filter_map(|part| match part {
            Ty::Callable((parameters, _)) => Some(parameters),
            _ => None,
        });
        // Infer parameters only from a unique callback signature.
        let types = match (callables.next(), callables.next()) {
            (Some(only), None) => only.iter().map(settle).collect(),
            _ => Vec::new(),
        };
        (
            types,
            callee.parameters[at].closure_this.as_ref().map(settle),
        )
    }

    /// Return the pre-call type and apply possible writes through a by-reference argument.
    fn reference_argument(&mut self, value: Node<'_>, declared: Ty, keeps_elements: bool) -> Ty {
        let is_place = matches!(
            value.k(),
            Kind::VariableName | Kind::MemberAccess | Kind::Subscript | Kind::ScopedProperty
        );
        if !is_place {
            return self.expr(value);
        }
        self.dry += 1;
        let old = self.expr(value);
        self.dry -= 1;
        let new = match (&old, declared) {
            (Ty::Array(_) | Ty::Shape(_), _) if keeps_elements => {
                // Reordering preserves element types but not their association with keys.
                let (key, value) = old.clone().items();
                Ty::array(key, value)
            }
            (_, declared @ (Ty::Class(..) | Ty::Array(_))) => self.settled(&declared),
            _ => Ty::Unknown,
        };
        let hints = std::mem::take(&mut self.frame.hints);
        self.assign(value, new);
        self.frame.hints = hints;
        old
    }

    /// For `callable|string`, exclude non-project functions. With a typed callback and
    /// a string alternative, treat literals as data, e.g. the column in `where('name', ...)`.
    fn link_function_text(&mut self, node: Node<'_>, parameter: Option<&Ty>) {
        let parts = parameter.map_or(&[][..], Ty::alternatives);
        let is_any_text = parts.contains(&Ty::AnyText);
        let is_callable = parts.iter().any(|part| match part {
            Ty::Callable((of, result)) => !is_any_text || of.is_empty() && result.is_unknown(),
            _ => false,
        });
        if !is_callable || self.is_dry() || node.k() != Kind::String {
            return;
        }
        let Some(name) = literal(node, self.source) else {
            return;
        };
        let full = class_name(name.trim_start_matches('\\'));
        let end = literal_place(node).end;
        let length = name.rsplit('\\').next().map_or(0, str::len) as u32;
        let start = end.saturating_sub(length);
        match self.view.function(full) {
            Choice::Nothing => {}
            Choice::One(function) if is_any_text && function.origin != Origin::Project => {}
            _ => self.link_function(Span { start, end }, full),
        }
    }
}

fn is_logical(node: Node<'_>) -> bool {
    let operator = node
        .field("operator")
        .map_or("", |operator| operator.kind());
    matches!(operator, "&&" | "||" | "and" | "or" | "instanceof")
}
