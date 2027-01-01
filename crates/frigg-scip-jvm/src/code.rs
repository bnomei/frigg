//! Resolves expressions and local names with flow-sensitive types and implicit receivers.
//!
//! Project construction runs the expression resolver on retained bodies without emitting
//! links. File resolution also sees local bodies and can infer types that depend on
//! captured variables without publishing them to the project index.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::LazyLock;

use frigg_scip::{Key, Name};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ast::{
    Annotation, Body, ClassIndex, ClassKind, Code, Condition, Exit, Expr, ExprId, Facts, Flags,
    For, ForEach, Ident, If, Lambda, Literal, Member, MemberIndex, MemberKind, New, Operator,
    Owner, Pattern, Primitive, Span, Try, TypeId, TypeRef, Variable, When,
};
use crate::calls::Calling;
use crate::names::Tiers;
use crate::project::{Proto, deeper};
use crate::types::{Args, Likely, Null, Path, PathId, Ty};
use crate::view::{Builtin, Link, Meaning, Place, Reach, View, path_of};

/// Receives links and local declarations during expression analysis.
pub(crate) trait Sink {
    fn link(&mut self, at: Span, link: Link);
    fn candidate(&mut self, at: Span, target: Key);
    fn variable(&mut self, at: Span, number: u32, ty: Option<Key>, is_parameter: bool);
}

struct Nowhere;

impl Sink for Nowhere {
    fn link(&mut self, _: Span, _: Link) {}
    fn candidate(&mut self, _: Span, _: Key) {}
    fn variable(&mut self, _: Span, _: u32, _: Option<Key>, _: bool) {}
}

/// Property path rooted at a local or `this`, stable until an assignment invalidates it.
pub(super) type Stable = Rc<[Step]>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Local(u32),
    This(u32),
    Member(Key),
}

/// Flow refinement implied by a condition.
#[derive(Debug, Clone)]
pub(super) enum Hint {
    Cast(Stable, Ty, Null),
    /// Path proven non-null.
    Present(Stable),
    /// A binding introduced by a successful match.
    Known(Name, u32),
}

#[derive(Debug, Clone, Default)]
pub(super) struct Implied {
    when_true: Vec<Hint>,
    when_false: Vec<Hint>,
    /// Facts implied by a non-null result.
    when_present: Vec<Hint>,
}

impl Implied {
    fn when_present(hints: Vec<Hint>) -> Option<Box<Self>> {
        let implied = Self {
            when_present: hints,
            ..Self::default()
        };
        (!implied.when_present.is_empty()).then(|| Box::new(implied))
    }

    pub(super) fn when_false(hint: Hint) -> Box<Self> {
        Box::new(Self {
            when_false: vec![hint],
            ..Self::default()
        })
    }

    pub(super) fn always(hints: Vec<Hint>) -> Box<Self> {
        Box::new(Self {
            when_true: hints.clone(),
            when_false: hints.clone(),
            when_present: hints,
        })
    }

    fn all(&mut self) -> [&mut Vec<Hint>; 3] {
        let Self {
            when_true,
            when_false,
            when_present,
        } = self;
        [when_true, when_false, when_present]
    }
}

/// Flow facts preserved by an immutable binding.
struct Remembered {
    number: u32,
    /// Stable path aliased by this variable.
    same: Option<Stable>,
    implied: Implied,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Value {
    pub ty: Ty,
    pub null: Null,
    pub stable: Option<Stable>,
    implied: Option<Box<Implied>>,
    /// Numeric literal subject to contextual typing.
    pub is_literal: bool,
    /// A computed literal may overflow `Byte` even if its operands fit.
    pub is_computed: bool,
    is_super: bool,
}

impl Value {
    pub(super) fn reach(&self) -> Reach {
        match self.is_super {
            true => Reach::Super,
            false => Reach::Object,
        }
    }

    /// Consume the hints implied by a non-null value.
    fn present(&mut self) -> Vec<Hint> {
        let implied = self.implied.as_mut();
        let mut hints = implied.map_or_else(Vec::new, |all| std::mem::take(&mut all.when_present));
        hints.extend(self.stable.clone().map(Hint::Present));
        hints
    }
}

impl From<Ty> for Value {
    fn from(ty: Ty) -> Self {
        Self {
            ty,
            ..Self::default()
        }
    }
}

/// Qualifier of a member access.
#[derive(Debug, Clone)]
pub(super) enum On {
    Value(Value),
    Class(Key),
    Builtin(Builtin),
    /// The start of a path that has not led to a class yet.
    Package(Vec<Name>),
    /// External qualifier.
    Outside(Path),
    /// An untyped value. Only an immediately following call may use the property as a hint.
    OpenProperty(Key),
    Open,
}

impl From<Ty> for On {
    fn from(ty: Ty) -> Self {
        Self::Value(ty.into())
    }
}

#[derive(Debug, Clone)]
pub(super) enum Local {
    Variable {
        name: Name,
        ty: Ty,
        null: Null,
        link: Link,
        /// Receiver depth at declaration.
        level: usize,
        /// Immutable Kotlin binding.
        is_fixed: bool,
        /// A captured write can recur on later lambda invocations.
        is_shared: bool,
    },
    Function {
        key: Key,
        /// The innermost scope that it is known in.
        scope: usize,
    },
}

/// Implicit receiver for unqualified member lookup.
#[derive(Debug, Clone)]
pub(super) struct Level {
    pub ty: Ty,
    pub proto: Option<Proto>,
    /// Enclosing class whose static members are also in scope.
    pub class: Option<Key>,
    pub label: Option<Name>,
    /// Outer instances are unavailable beyond this level.
    pub hides_outer: bool,
    /// Nested classes retain access to an enclosing Kotlin `object`.
    pub is_object: bool,
    /// An unresolved lambda target may introduce an implicit receiver.
    pub is_possible: bool,
    /// Receiver known to be external to the project.
    pub is_foreign: bool,
    /// Explicit receiver type, as on an extension declaration.
    pub is_written: bool,
    /// The enclosing instance is not yet constructed.
    pub is_unmade: bool,
    pub null: Null,
}

impl Level {
    /// Nested scopes retain access to Kotlin objects, but not to unconstructed instances.
    pub(super) fn is_static_here(&self, is_static_only: bool) -> bool {
        is_static_only && !self.is_object || self.is_unmade
    }
}

#[derive(Debug, Default)]
struct Frame {
    label: Option<Name>,
    is_lambda: bool,
    expected: Ty,
    returns: Vec<Ty>,
}

/// Expected lambda signature at a call site.
#[derive(Debug, Clone, Default)]
pub(super) struct Shape {
    /// Context values precede explicit arguments.
    pub contexts: Vec<Ty>,
    pub values: Vec<Ty>,
    pub result: Ty,
    pub has_receiver: bool,
    /// Possible DSL receiver of a generated Kotlin `copy` block.
    pub proto_dsl: Option<PathId>,
    pub is_known: bool,
    /// No expected result type.
    pub is_free: bool,
    /// Unknown parts cannot refer to project types.
    pub is_foreign: bool,
    /// Whether its receiver or its first value can be `null`.
    pub null: Null,
}

pub(crate) struct Coder<'c, 'a, 'p> {
    pub(super) view: &'c View<'a, 'p>,
    pub(super) sink: &'c mut dyn Sink,
    facts: &'c Facts,
    /// Bodies excluded from shared declaration facts.
    bodies: &'c Code,
    code: &'c Code,
    /// Root expression of the current body.
    root: ExprId,
    pub(super) place: Place,
    pub(super) levels: Vec<Level>,
    pub(super) locals: Vec<Local>,
    /// Written schema types indexed by local number, not by a possibly shadowed name.
    proto_locals: FxHashMap<u32, Proto>,
    /// Context parameters of enclosing functions.
    pub(super) contexts: Vec<Ty>,
    names: FxHashMap<Name, Vec<u32>>,
    /// Binding stack for restoring shadowed names on scope exit.
    added: Vec<Name>,
    /// Length of `added` on entry to the innermost scope.
    scope: usize,
    casts: Vec<Cast>,
    /// Indexed by local variable number.
    remembered: Vec<Remembered>,
    frames: Vec<Frame>,
    /// Types that depend on local variables cannot be inferred in the shared project index.
    inferred: FxHashMap<Key, Ty>,
    count: u32,
    /// Last emitted link.
    pub(super) last: Link,
    /// Whether the result of the last call can be `null`.
    pub(super) null: Null,
    /// Flow facts implied by the last call about its arguments.
    pub(super) implied: Option<Box<Implied>>,
    /// Whether this is about an operator, which has no name that could be open.
    pub(super) is_operator: bool,
    pub(super) doubt: Doubt,
    /// The classes that the last annotation is in.
    around: Vec<ClassIndex>,
    /// Top-level candidates by name in lookup order.
    pub(super) tiers: RefCell<FxHashMap<Name, Tiers<'p>>>,
}

/// Risk that an implicit receiver shadows an outer lookup result.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Doubt {
    #[default]
    None,
    /// The receiver itself is uncertain, as in a lambda for an unknown function.
    Little,
    /// Only library members may be missing.
    Library,
    /// The receiver has an incomplete member list.
    Full,
}

impl Doubt {
    /// Explicit imports reduce shadowing uncertainty but may serve a different use site.
    pub(super) fn after_import(self) -> Self {
        match self {
            Self::Library | Self::None => Self::None,
            Self::Little | Self::Full => Self::Little,
        }
    }
}

/// Type and nullability refinements for a stable path.
struct Cast {
    of: Stable,
    ty: Option<Ty>,
    null: Null,
}

/// State restored on scope exit.
struct Mark {
    added: usize,
    scope: usize,
    casts: usize,
    remembered: usize,
    contexts: usize,
    previous: Option<ClassIndex>,
}

/// Infer a member type from its body without emitting links.
pub(crate) fn infer(view: &View<'_, '_>, index: MemberIndex) -> Ty {
    let empty = Code::default();
    let mut nowhere = Nowhere;
    let mut coder = Coder::new(view, view.facts, &empty, &mut nowhere);
    let mut around = Vec::new();
    let mut owner = view.facts.members[index.at()].owner;
    while let Owner::Class(class) = owner {
        around.push(class);
        owner = view.facts.classes[class.at()].owner;
    }
    for class in around.into_iter().rev() {
        coder.push_class(class);
    }
    coder.member(index)
}

/// The part of an expression that comes first in the text and is evaluated first.
fn first_part(expr: &Expr) -> Option<ExprId> {
    match expr {
        Expr::Field { on, .. }
        | Expr::Index { on, .. }
        | Expr::Unary { on, .. }
        | Expr::Cast { on, .. }
        | Expr::Is { on, .. }
        | Expr::ClassOf(on)
        | Expr::Binary { left: on, .. }
        | Expr::Infix { left: on, .. } => Some(*on),
        Expr::Reference { on, .. } => *on,
        Expr::Call(call) => call.on,
        Expr::Invoke(invoke) => Some(invoke.on),
        _ => None,
    }
}

impl<'c, 'a, 'p> Coder<'c, 'a, 'p> {
    pub(crate) fn new(
        view: &'c View<'a, 'p>,
        facts: &'c Facts,
        bodies: &'c Code,
        sink: &'c mut dyn Sink,
    ) -> Self {
        Self {
            view,
            sink,
            facts,
            bodies,
            code: bodies,
            root: ExprId::default(),
            place: Place::of(Owner::File),
            levels: Vec::new(),
            locals: Vec::new(),
            proto_locals: FxHashMap::default(),
            contexts: Vec::new(),
            names: FxHashMap::default(),
            added: Vec::new(),
            scope: 0,
            casts: Vec::new(),
            remembered: Vec::new(),
            frames: Vec::new(),
            inferred: FxHashMap::default(),
            count: 0,
            last: Link::Outside,
            null: Null::Unknown,
            implied: None,
            is_operator: false,
            doubt: Doubt::None,
            around: Vec::new(),
            tiers: RefCell::default(),
        }
    }

    pub(super) fn say(&mut self, at: Span, link: Link) {
        self.last = match link {
            Link::Nothing => Link::Outside,
            link => link,
        };
        if !at.is_none() && !(self.is_operator && matches!(link, Link::Open | Link::Outside)) {
            self.sink.link(at, link);
        }
    }

    /// An incomplete lookup stays open only if the name could refer to a project or local symbol.
    pub(super) fn not_found(&mut self, at: Ident, is_open: bool) {
        self.not_found_with_arity(at, is_open, None);
    }

    pub(super) fn not_found_with_arity(&mut self, at: Ident, is_open: bool, arity: Option<usize>) {
        let could_be = self.view.declares_with_arity(at.name, arity)
            || self.locals_named(at.name).next().is_some();
        let link = match is_open && could_be {
            true => Link::Open,
            false => Link::Outside,
        };
        self.say(at.span, link);
    }

    // Declarations.

    pub(crate) fn file(&mut self) {
        for (index, class) in self.facts.classes.iter().enumerate() {
            if class.owner == Owner::File {
                self.class(ClassIndex(index as u32));
            }
        }
    }

    fn class(&mut self, index: ClassIndex) {
        let budget = self.view.budget();
        let class = &self.facts.classes[index.at()];
        let is_done = deeper(budget, || {
            let levels = self.levels.len();
            let place = self.go_to(Place::of(Owner::Class(index)));
            self.push_class(index);
            for member in &class.members {
                self.member(*member);
                // A depth failure inside a local class can still affect the enclosing body.
                if self.frames.is_empty() {
                    self.view.cache.mend();
                }
            }
            for class in &class.classes {
                self.class(*class);
            }
            self.go_to(place);
            self.levels.truncate(levels);
        });
        if is_done.is_none() {
            self.view.cut();
        }
    }

    fn go_to(&mut self, place: Place) -> Place {
        self.view.here.set(place.owner);
        std::mem::replace(&mut self.place, place)
    }

    fn push_class(&mut self, index: ClassIndex) {
        let class = &self.facts.classes[index.at()];
        if class.kind == ClassKind::File && self.view.is_kotlin() {
            return;
        }
        let key = self.view.keys.classes[index.at()];
        let ty = self.view.keys.types[index.at()];
        let level = Level {
            ty: Ty::Class(ty, self.view.own_args(key)),
            proto: None,
            class: Some(key),
            label: Some(class.name.name),
            hides_outer: self.view.is_kotlin() && !class.flags.has(Flags::INNER),
            is_object: class.kind == ClassKind::Object,
            is_possible: false,
            is_foreign: false,
            is_written: true,
            is_unmade: false,
            null: Null::Never,
        };
        if self.view.is_kotlin() {
            // Unqualified lookup includes the class's companion and those of its superclasses.
            let companions = self.companions(key).into_iter().rev();
            self.levels.extend(companions.map(|ty| Level {
                ty,
                class: None,
                label: None,
                hides_outer: false,
                is_object: true,
                ..level.clone()
            }));
        }
        self.levels.push(level);
    }

    fn member(&mut self, index: MemberIndex) -> Ty {
        let member = &self.facts.members[index.at()];
        let more = member.more();
        let key = self.view.keys.members[index.at()];
        let around = Place {
            previous: more.previous,
            ..Place::of(Owner::Member(index))
        };
        let place = self.go_to(around);
        let mark = self.enter();
        let levels = self.levels.len();
        let types = self.view.member(key).and_then(|(_, types)| types);
        if let Some(receiver) = types.and_then(|types| types.receiver.as_deref()) {
            self.levels.push(Level {
                ty: receiver.clone(),
                proto: self.view.proto_receiver(
                    self.place,
                    &self.facts.code,
                    more.receiver,
                    receiver,
                ),
                class: None,
                label: Some(member.name.name),
                hides_outer: false,
                is_object: false,
                is_possible: false,
                is_foreign: false,
                is_written: true,
                is_unmade: false,
                null: more.receiver.map_or(Null::Unknown, |id| {
                    let code = &self.facts.code;
                    self.view.null_of(self.place, code, id, receiver)
                }),
            });
        }
        // Kotlin property initializers and `init` blocks see primary constructor parameters.
        let is_made_with = self.view.is_kotlin()
            && (member.flags.has(Flags::PRIMARY) && member.kind == MemberKind::Initializer
                || member.kind == MemberKind::Property);
        if is_made_with && let Some(primary) = self.primary(member) {
            self.add_values(primary);
        }
        self.add_values(index);
        let written = types.and_then(|types| types.ty.clone());
        let expected = match member.kind {
            MemberKind::Constructor | MemberKind::Initializer => Ty::Void,
            _ => written.clone().unwrap_or(Ty::Void),
        };
        let is_made = member.kind != MemberKind::Constructor;
        for (index, value) in member.values.iter().enumerate() {
            if let Some(default) = value.default {
                let expected = types.and_then(|types| types.values.get(index));
                let expected = expected.cloned().unwrap_or_default();
                self.unmade(!is_made, |coder| coder.body(default, &expected));
            }
        }
        let mut found = Ty::Unknown;
        if let Some(body) = member.body {
            found = self.function(member, body, &expected);
            if member.flags.has(Flags::DELEGATED) {
                found = self.delegated(&found);
            }
        }
        self.leave(&mark);
        if more.getter.is_some() || more.setter.is_some() {
            // Accessors see the backing `field`, not the constructor's parameter scope.
            let mark = self.enter();
            self.add_values(index);
            let ty = written.unwrap_or_else(|| found.clone());
            let null = types.map_or(Null::Unknown, |types| types.null);
            self.add(
                Name::of("field"),
                Local::Variable {
                    name: Name::of("field"),
                    ty: ty.clone(),
                    null,
                    link: Link::Nothing,
                    level: self.levels.len(),
                    is_fixed: false,
                    is_shared: false,
                },
            );
            if let Some(getter) = more.getter {
                let value = self.function(member, getter, &expected);
                if member.body.is_none() {
                    found = value;
                }
            }
            if let Some(setter) = &more.setter {
                self.variable(setter.value, &ty, null, true);
                self.function(member, setter.body, &Ty::Void);
            }
            self.leave(&mark);
        }
        if let Some(class) = more.constant_class {
            self.class(class);
        }
        self.levels.truncate(levels);
        self.go_to(place);
        if !self.frames.is_empty() && member.flags.has(Flags::INFERRED) {
            self.inferred.insert(key, found.clone());
        }
        found
    }

    pub(super) fn type_of(&self, member: Key) -> Ty {
        let inferred = self.inferred.get(&member).cloned();
        inferred.unwrap_or_else(|| self.view.type_of(member))
    }

    /// Resolve code that runs before the enclosing instance exists.
    pub(super) fn unmade<T>(&mut self, is_unmade: bool, inner: impl FnOnce(&mut Self) -> T) -> T {
        let is_unmade = is_unmade && self.view.is_kotlin();
        let class = self.levels.iter().rposition(|level| level.class.is_some());
        let class = class.filter(|_| is_unmade);
        if let Some(class) = class {
            self.levels[class].is_unmade = true;
        }
        let result = inner(self);
        if let Some(class) = class {
            self.levels[class].is_unmade = false;
        }
        result
    }

    fn primary(&self, member: &Member) -> Option<MemberIndex> {
        match member.owner {
            Owner::Class(class) => self.view.primary(class),
            _ => None,
        }
    }

    fn add_values(&mut self, index: MemberIndex) {
        let key = self.view.keys.members[index.at()];
        let Some((info, Some(types))) = self.view.member(key) else {
            return;
        };
        let values = info.values.iter().zip(&types.values);
        let written = &self.facts.members[index.at()].values;
        for (((value, ty), null), parameter) in values.zip(&types.values_null).zip(written) {
            // In Java the type is the array already.
            let is_list = value.is_vararg && self.view.is_kotlin();
            let ty = match is_list {
                true => Ty::array_like(ty.clone(), false),
                false => ty.clone(),
            };
            if value.is_context {
                self.contexts.push(ty.clone());
            }
            let local = Local::Variable {
                name: value.name,
                ty,
                null: if is_list { Null::Never } else { *null },
                link: Link::Key(value.property.unwrap_or(value.key)),
                level: self.levels.len(),
                is_fixed: true,
                is_shared: false,
            };
            let number = self.add(value.name, local);
            self.note_proto(number, &self.facts.code, parameter.ty);
        }
    }

    fn note_proto(&mut self, number: u32, code: &Code, written: Option<TypeId>) {
        if let Local::Variable { ty, .. } = &self.locals[number as usize]
            && let Some(proto) = self.view.proto_receiver(self.place, code, written, ty)
            && self.view.spend(32)
        {
            self.proto_locals.insert(number, proto);
        }
    }

    pub(super) fn proto_on(&self, ty: &Ty, path: Option<&Stable>) -> Option<Proto> {
        if !ty.is_unknown() {
            return None;
        }
        match &**path? {
            [Step::Local(number)] => self.proto_locals.get(number).copied(),
            [Step::This(level)] => self.levels.get(*level as usize)?.proto,
            _ => None,
        }
    }

    fn function(&mut self, member: &Member, body: Body, expected: &Ty) -> Ty {
        self.frames.push(Frame {
            label: Some(member.name.name),
            expected: expected.clone(),
            ..Frame::default()
        });
        let ty = self.body(body, expected);
        self.frames.pop();
        ty
    }

    fn body(&mut self, body: Body, expected: &Ty) -> Ty {
        let code = match body.is_fact {
            true => &self.facts.code,
            false => self.bodies,
        };
        let before = std::mem::replace(&mut self.code, code);
        let root = std::mem::replace(&mut self.root, body.root);
        let ty = self.expr(body.root, expected).ty;
        self.root = root;
        self.code = before;
        ty
    }

    // Scopes.

    fn enter(&mut self) -> Mark {
        Mark {
            added: self.added.len(),
            scope: std::mem::replace(&mut self.scope, self.added.len()),
            casts: self.casts.len(),
            remembered: self.remembered.len(),
            contexts: self.contexts.len(),
            previous: self.place.previous,
        }
    }

    fn leave(&mut self, mark: &Mark) {
        for name in self.added.drain(mark.added.min(self.added.len())..) {
            if let Some(known) = self.names.get_mut(&name) {
                known.pop();
            }
        }
        self.scope = mark.scope;
        self.casts.truncate(mark.casts);
        self.remembered.truncate(mark.remembered);
        self.contexts.truncate(mark.contexts);
        self.place.previous = mark.previous;
    }

    fn add(&mut self, name: Name, local: Local) -> u32 {
        let number = self.locals.len() as u32;
        self.locals.push(local);
        self.know(name, number);
        number
    }

    fn know(&mut self, name: Name, number: u32) {
        self.names.entry(name).or_default().push(number);
        self.added.push(name);
    }

    pub(super) fn local(&self, name: Name) -> Option<(u32, &Local)> {
        self.locals_named(name).next()
    }

    /// The variables and functions of the code around, from the nearest one on.
    pub(super) fn locals_named(&self, name: Name) -> impl Iterator<Item = (u32, &Local)> {
        let numbers = self.names.get(&name).into_iter().flatten().rev();
        let numbers = numbers.take_while(|_| self.view.spend(1));
        numbers.map(|number| (*number, &self.locals[*number as usize]))
    }

    /// Allocate a local before introducing it into scope.
    fn declare(&mut self, name: Ident, ty: &Ty, null: Null, is_parameter: bool) -> u32 {
        let number = self.count;
        self.count += 1;
        if !name.span.is_none() {
            let class = self.view.declared_class(ty);
            self.sink.variable(name.span, number, class, is_parameter);
        }
        self.locals.push(Local::Variable {
            name: name.name,
            ty: ty.clone(),
            null,
            link: Link::Local(number),
            level: self.levels.len(),
            is_fixed: true,
            is_shared: false,
        });
        self.locals.len() as u32 - 1
    }

    fn variable(&mut self, name: Ident, ty: &Ty, null: Null, is_parameter: bool) -> u32 {
        let number = self.declare(name, ty, null, is_parameter);
        self.know(name.name, number);
        number
    }

    pub(super) fn apply_hints(&mut self, hints: &[Hint]) {
        if !self.view.spend(hints.len() * 16) {
            return;
        }
        for hint in hints {
            match hint {
                Hint::Cast(stable, ty, null) => self.cast(stable, Some(ty.clone()), *null),
                Hint::Present(stable) => self.cast(stable, None, Null::Never),
                Hint::Known(name, number) => self.know(*name, *number),
            }
        }
    }

    /// Keep flow facts that hold in both alternatives.
    fn one_of(&self, first: &[Hint], second: &[Hint]) -> Vec<Hint> {
        if !self.view.is_kotlin() || !self.view.spend(first.len() * second.len()) {
            return Vec::new();
        }
        let either = first.iter().filter_map(|one| {
            second.iter().find_map(|other| match (one, other) {
                (Hint::Cast(of, one, null), Hint::Cast(same, other, or)) if of == same => {
                    let ty = self.nearest(self.shared(one, other));
                    Some(Hint::Cast(of.clone(), ty, (*null).max(*or)))
                }
                (Hint::Present(of), Hint::Present(same) | Hint::Cast(same, _, Null::Never))
                | (Hint::Cast(of, _, Null::Never), Hint::Present(same))
                    if of == same =>
                {
                    Some(Hint::Present(of.clone()))
                }
                _ => None,
            })
        });
        either.collect()
    }

    fn cast(&mut self, of: &Stable, ty: Option<Ty>, null: Null) {
        self.casts.push(Cast {
            of: of.clone(),
            ty,
            null,
        });
    }

    /// Apply assertion contracts such as the smart cast after `require(a is B)`.
    pub(super) fn require(&mut self, calling: &Calling) {
        static NAMES: LazyLock<[Name; 8]> = LazyLock::new(|| {
            let of_conditions = ["require", "check", "assertTrue", "assertFalse"];
            let of_values = [
                "requireNotNull",
                "checkNotNull",
                "assertNotNull",
                "assertIs",
            ];
            let names = [of_conditions, of_values].concat();
            std::array::from_fn(|at| Name::of(names[at]))
        });
        let name = calling.name.name;
        let (Some(at), Link::Outside | Link::Open, Some(value)) = (
            NAMES.iter().position(|own| *own == name),
            &self.last,
            calling.first(),
        ) else {
            return;
        };
        let is_open = self.last == Link::Open;
        // JUnit assertions have no Kotlin smart-cast contract.
        let tiers = self.tiers(name);
        let mut found = tiers.iter().flat_map(|tier| &tier.found);
        if !found.any(|found| found.info.is_std) {
            return;
        }
        let implied = value.implied.as_deref();
        let hints = match at {
            3 => implied.map(|implied| implied.when_false.clone()),
            0..3 => implied.map(|implied| implied.when_true.clone()),
            _ => value.stable.clone().map(|of| match calling.types.first() {
                Some(ty) => vec![Hint::Cast(of, ty.clone(), Null::Never)],
                None => vec![Hint::Present(of)],
            }),
        };
        let mut hints = hints.unwrap_or_default();
        if is_open {
            // An ambiguous assertion target may lack the contract.
            for hint in &mut hints {
                if let Hint::Cast(_, ty, null) = hint {
                    (*ty, *null) = (Ty::Unknown, Null::Unknown);
                }
            }
        }
        self.apply_hints(&hints);
    }

    /// Apply current smart casts and nullability facts to a stable path.
    pub(super) fn narrowed(&self, ty: Ty, null: Null, stable: Option<Stable>) -> Value {
        let (mut ty, mut null) = (ty, null);
        let is_shared = match stable.as_deref() {
            Some([Step::Local(number), ..]) => matches!(
                self.locals.get(*number as usize),
                Some(Local::Variable {
                    is_shared: true,
                    ..
                })
            ),
            _ => false,
        };
        if let Some(stable) = &stable
            && !self.casts.is_empty()
            && self.view.spend(self.casts.len() * 6)
        {
            let casts = self.casts.iter().filter(|cast| cast.of == *stable);
            let casts = casts.inspect(|cast| {
                null = match cast.null {
                    Null::Can => null,
                    _ if is_shared => null.min(Null::Unknown),
                    other => null.min(other),
                };
            });
            let mut casts = casts.filter_map(|cast| cast.ty.clone()).peekable();
            if casts.peek().is_some() {
                let known = Some(ty).filter(|ty| !ty.is_unknown());
                let all = Ty::all(casts.chain(known));
                // A class that is not known can override what the others have.
                ty = match is_shared || all.each().iter().any(Ty::is_unknown) {
                    true => Ty::Unknown,
                    false => self.nearest(all),
                };
            }
        }
        Value {
            ty,
            null,
            stable,
            ..Value::default()
        }
    }

    /// Drop redundant supertypes from an intersection.
    fn nearest(&self, ty: Ty) -> Ty {
        let parts = ty.each();
        if parts.len() < 2 {
            return ty;
        }
        let is_below = |one: &Ty, other: &Ty| self.view.is_subtype(one, other) == Likely::Yes;
        let mut kept = Vec::<&Ty>::new();
        for part in parts {
            if !kept.iter().any(|kept| is_below(kept, part)) {
                kept.retain(|kept| !is_below(part, kept));
                kept.push(part);
            }
        }
        Ty::all(kept.into_iter().cloned())
    }

    pub(super) fn ty(&mut self, id: TypeId) -> Ty {
        let sink = &mut *self.sink;
        let mut emit = |at: Span, link: Link| sink.link(at, link);
        self.view.resolve_type(self.place, self.code, id, &mut emit)
    }

    /// Resolve both the written type and its nullability.
    fn ty_and_null(&mut self, id: TypeId) -> (Ty, Null) {
        let ty = self.ty(id);
        let null = self.view.null_of(self.place, self.code, id, &ty);
        (ty, null)
    }

    // Expressions.

    pub(super) fn result(&mut self, ty: Ty) -> Value {
        Value {
            ty,
            null: self.null,
            implied: self.implied.take(),
            ..Value::default()
        }
    }

    pub(super) fn expr(&mut self, id: ExprId, expected: &Ty) -> Value {
        match self.on(id, expected, false) {
            On::Value(value) => value,
            On::Class(class) => self.object(class),
            _ => Value::default(),
        }
    }

    /// The object that the name of a class stands for in Kotlin.
    pub(super) fn object(&mut self, class: Key) -> Value {
        let Some(info) = self.view.info(class) else {
            return Value::default();
        };
        let object = match info.kind {
            ClassKind::Object => Some(class),
            _ => self.view.companion(class),
        };
        let ty = object.map_or(Ty::Unknown, |object| Ty::Class(object, Args::NONE));
        Value {
            ty,
            null: Null::Never,
            ..Value::default()
        }
    }

    pub(super) fn qualifier(&mut self, id: ExprId) -> On {
        self.on(id, &Ty::Unknown, true)
    }

    fn unknown_parts(&mut self, parts: &[ExprId]) {
        for part in parts {
            self.expr(*part, &Ty::Unknown);
        }
    }

    /// Walk left-associated chains iteratively. `is_type_allowed` permits a class or package
    /// as the qualifier of a later expression.
    fn on(&mut self, id: ExprId, expected: &Ty, is_type_allowed: bool) -> On {
        let view = self.view;
        let found = deeper(view.budget(), || {
            let code = self.code;
            let mut links = Vec::new();
            let mut at = id;
            // Iteration avoids the depth limit, so charge each edge even on a cycle in stored facts.
            while let Some(first) = code.exprs.get(at.at()).and_then(first_part) {
                if !view.spend(0) {
                    return On::Open;
                }
                links.push(at);
                at = first;
            }
            let allows_type = |links: &[ExprId]| match links.last() {
                Some(link) => matches!(
                    code.exprs[link.at()],
                    Expr::Field { .. } | Expr::Call(_) | Expr::Reference { .. } | Expr::ClassOf(_)
                ),
                None => is_type_allowed,
            };
            let hope = |links: &[ExprId]| match links.is_empty() {
                true => expected.clone(),
                false => Ty::Unknown,
            };
            let first = match links.last().map(|link| &code.exprs[link.at()]) {
                Some(Expr::Cast { ty, .. }) => self.cast_type(at, *ty),
                _ => None,
            };
            let first = first.unwrap_or_else(|| hope(&links));
            let mut found = self.base(at, &first, allows_type(&links));
            while let Some(link) = links.pop() {
                found = self.follow(link, found, &hope(&links), allows_type(&links));
            }
            found
        });
        found.unwrap_or_else(|| {
            view.cut();
            On::Open
        })
    }

    /// The type that a cast gives to a function without a type of its own.
    fn cast_type(&self, on: ExprId, ty: TypeId) -> Option<Ty> {
        match self.code.exprs.get(on.at())? {
            Expr::Lambda(_) | Expr::Labeled { .. } | Expr::Reference { .. } => Some(
                self.view
                    .resolve_type(self.place, self.code, ty, &mut |_, _| ()),
            ),
            _ => None,
        }
    }

    fn base(&mut self, id: ExprId, expected: &Ty, is_type_allowed: bool) -> On {
        let code = self.code;
        let Some(expr) = code.exprs.get(id.at()) else {
            return On::Open;
        };
        let ty = match expr {
            Expr::Missing => Ty::Unknown,
            Expr::Unknown(parts) => {
                self.unknown_parts(parts);
                Ty::Unknown
            }
            Expr::Literal(literal) => match literal {
                Literal::Null => {
                    return On::Value(Value {
                        ty: Ty::Null,
                        null: Null::Can,
                        ..Value::default()
                    });
                }
                Literal::Text => Ty::Class(self.view.known.text, Args::NONE),
                Literal::Boolean(_) => Ty::Primitive(Primitive::Boolean),
                Literal::Primitive(primitive) => {
                    return On::Value(Value {
                        ty: Ty::Primitive(*primitive),
                        null: Null::Never,
                        is_literal: *primitive == Primitive::Int,
                        ..Value::default()
                    });
                }
                Literal::Unsigned | Literal::UnsignedLong => {
                    let is_literal = *literal == Literal::Unsigned;
                    let name = if is_literal { "UInt" } else { "ULong" };
                    let class = self.view.class_in(&path_of("kotlin"), Name::of(name));
                    let class = class.unwrap_or(Meaning::Open);
                    return On::Value(Value {
                        ty: self.view.type_with(&class, Args::NONE),
                        null: Null::Never,
                        is_literal,
                        ..Value::default()
                    });
                }
            },
            Expr::Template(parts) => {
                self.unknown_parts(parts);
                Ty::Class(self.view.known.text, Args::NONE)
            }
            Expr::Name(name) => return self.name(*name, is_type_allowed),
            Expr::This(label) => return On::Value(self.this(*label)),
            Expr::Super { ty, label } => {
                let written = ty.map(|ty| self.ty(ty));
                return On::Value(Value {
                    ty: self.super_type(written, *label),
                    is_super: true,
                    ..Value::default()
                });
            }
            Expr::Call(call) => {
                return self.call_by_name(call, *expected == Ty::Void, is_type_allowed);
            }
            Expr::New(new) => self.new_object(new),
            Expr::Construct(construct) => {
                self.construct(construct);
                Ty::Void
            }
            Expr::NewArray { ty, parts } => {
                let ty = self.ty(*ty);
                for part in parts {
                    self.expr(*part, &ty);
                }
                ty
            }
            Expr::List(parts) => {
                let element = match expected {
                    Ty::Array(element) => element.get(0).cloned().unwrap_or_default(),
                    other => other.clone(),
                };
                for part in parts {
                    self.expr(*part, &element);
                }
                expected.clone()
            }
            Expr::Object(class) => {
                self.class(*class);
                Ty::Class(self.view.keys.classes[class.at()], Args::NONE)
            }
            Expr::Lambda(_) => {
                let shape = self.shape_of(expected);
                self.lambda(id, &shape, None)
            }
            Expr::Reference { .. } => {
                let shape = self.shape_of(expected);
                self.reference(id, None, &shape)
            }
            Expr::Type(ty) => {
                let written = code.types.get(ty.at());
                let is_class = matches!(written, Some(TypeRef::Named(_)));
                return match self.ty_and_null(*ty) {
                    (Ty::Class(class, _), _) if is_class => On::Class(class),
                    // `Type?::name`.
                    (_, Null::Can) => On::Open,
                    (Ty::Outside(path, _), _) => On::Outside(path),
                    (Ty::Primitive(primitive), _) => On::Builtin(Builtin::Primitive(primitive)),
                    (ty, _) => ty.into(),
                };
            }
            Expr::Assign {
                operator,
                left,
                right,
                span,
            } => self.assign(*operator, *left, *right, *span),
            Expr::If(branches) => return On::Value(self.if_else(branches, expected)),
            Expr::When(when) => return On::Value(self.when(when, expected)),
            Expr::Try(parts) => return On::Value(self.try_catch(parts, expected)),
            Expr::Block(parts) => {
                let mark = self.enter();
                let ty = self.statements(parts, expected);
                self.leave(&mark);
                ty
            }
            Expr::Sequence(parts) => self.statements(parts, expected),
            Expr::Variable(variable) => {
                self.variable_statement(variable);
                Ty::Void
            }
            Expr::Class(class) => {
                self.class(*class);
                self.place.previous = Some(*class);
                Ty::Void
            }
            Expr::Function(member) => {
                self.local_function(*member);
                Ty::Void
            }
            Expr::For(parts) => self.for_loop(parts),
            Expr::ForEach(parts) => {
                self.for_each(parts);
                Ty::Void
            }
            Expr::While {
                condition,
                body,
                is_after,
                exit,
            } => {
                let mark = self.enter();
                let condition = if *is_after {
                    match code.exprs.get(body.at()) {
                        // Kotlin knows the variables of the body in the condition.
                        Some(Expr::Block(parts)) if self.view.is_kotlin() => {
                            self.statements(parts, &Ty::Unknown);
                        }
                        _ => {
                            self.expr(*body, &Ty::Unknown);
                        }
                    }
                    let condition = self.expr(*condition, &Ty::Unknown);
                    self.leave(&mark);
                    condition
                } else {
                    let condition = self.expr(*condition, &Ty::Unknown);
                    if let Some(implied) = &condition.implied {
                        self.apply_hints(&implied.when_true);
                    }
                    self.expr(*body, &Ty::Unknown);
                    self.leave(&mark);
                    condition
                };
                self.behind_loop(*exit, condition.implied)
            }
            Expr::Reached(part) => {
                self.expr(*part, expected);
                Ty::Void
            }
            Expr::Repeats(first) => {
                self.forget_assigned(*first, id);
                Ty::Void
            }
            Expr::Return { value, label } => {
                self.return_value(*value, *label);
                Ty::Nothing
            }
            Expr::Throw(value) => {
                self.expr(*value, &Ty::Unknown);
                Ty::Nothing
            }
            Expr::Yield(value) => return On::Value(self.expr(*value, expected)),
            Expr::Jump => Ty::Nothing,
            Expr::Labeled { label, body } => {
                self.say(label.span, Link::Nothing);
                match code.exprs.get(body.at()) {
                    Some(Expr::Lambda(_)) => {
                        let shape = self.shape_of(expected);
                        self.lambda(*body, &shape, Some(label.name))
                    }
                    _ => self.expr(*body, expected).ty,
                }
            }
            // These start with another expression, unless it is missing.
            Expr::Field { .. }
            | Expr::Invoke(_)
            | Expr::Index { .. }
            | Expr::Unary { .. }
            | Expr::Binary { .. }
            | Expr::Infix { .. }
            | Expr::Cast { .. }
            | Expr::Is { .. }
            | Expr::ClassOf(_) => Ty::Unknown,
        };
        let is_present = matches!(
            expr,
            Expr::Literal(_) | Expr::Template(_) | Expr::Object(_) | Expr::New(_)
        );
        On::Value(Value {
            null: match is_present {
                true => Null::Never,
                false => Null::Unknown,
            },
            ..ty.into()
        })
    }

    pub(super) fn value_of(&mut self, on: On) -> Value {
        match on {
            On::Value(value) => value,
            On::Class(class) => self.object(class),
            _ => Value::default(),
        }
    }

    fn follow(&mut self, id: ExprId, on: On, expected: &Ty, is_type_allowed: bool) -> On {
        let code = self.code;
        let boolean = Ty::Primitive(Primitive::Boolean);
        match &code.exprs[id.at()] {
            Expr::Field {
                on: parent,
                name,
                is_safe: false,
            } => {
                // Android generates R.<type> fields from XML. An unresolved R in an
                // app package can still have a local resource, unlike android.R.
                let app_r = |path: &[Name]| {
                    path.last() == Some(&Name::of("R"))
                        && !path.starts_with(&[Name::of("android"), Name::of("R")])
                };
                let from_app =
                    |path: &[Name]| path.split_last().is_some_and(|(_, class)| app_r(class));
                // An open qualifier has lost its path. Recover it from the import,
                // not from the spelling of a Kotlin alias like `settingsR`.
                let resource_class = |root: Name| match self.view.imports_of(root) {
                    [] => root == Name::of("R"),
                    [i] => {
                        let index = *i as usize;
                        let path = &self.view.facts.imports[index].path;
                        app_r(path)
                            && self.view.imports_own(index)
                            && self.view.class_at_path(path).is_none()
                    }
                    _ => false,
                };
                let resource = match &on {
                    On::Outside(path) => from_app(path),
                    On::Open
                    | On::OpenProperty(_)
                    | On::Value(Value {
                        ty: Ty::Unknown, ..
                    }) => match &code.exprs[parent.at()] {
                        Expr::Field { on: class, .. } => match &code.exprs[class.at()] {
                            Expr::Name(root) => {
                                resource_class(root.name) && self.local(root.name).is_none()
                            }
                            Expr::Field {
                                on,
                                name,
                                is_safe: false,
                            } => {
                                name.name == Name::of("R")
                                    && !matches!(&code.exprs[on.at()], Expr::Name(root) if root.name == Name::of("android"))
                            }
                            _ => false,
                        },
                        Expr::Name(root) => self
                            .view
                            .imports_of(root.name)
                            .iter()
                            .any(|i| from_app(&self.view.facts.imports[*i as usize].path)),
                        _ => false,
                    },
                    _ => false,
                };
                let proto_value = matches!(on, On::Open)
                    && matches!(&code.exprs[parent.at()], Expr::Name(owner)
                        if self.view.proto_value(owner.name, name.name));
                if resource || proto_value {
                    self.say(name.span, Link::Open);
                    return On::Open;
                }
                self.field(on, *name, is_type_allowed)
            }
            Expr::Call(call) if !call.is_safe => self.call_on(on, call, is_type_allowed),
            Expr::Field { .. } | Expr::Call(_) => {
                // A safe call can short-circuit, so its flow facts are conditional.
                let mark = self.enter();
                let mut present = Vec::new();
                let on = match on {
                    On::Value(mut value) => {
                        if self.view.is_kotlin() {
                            present = value.present();
                            self.apply_hints(&present);
                        }
                        On::Value(Value {
                            null: Null::Never,
                            ..value
                        })
                    }
                    on => on,
                };
                let found = match &code.exprs[id.at()] {
                    Expr::Call(call) => self.call_on(on, call, is_type_allowed),
                    Expr::Field { name, .. } => self.field(on, *name, is_type_allowed),
                    _ => On::Open,
                };
                self.leave(&mark);
                match found {
                    On::Value(value) if value.ty == Ty::Nothing => Ty::Null.into(),
                    On::Value(value) => On::Value(Value {
                        null: Null::Can,
                        implied: Implied::when_present(present),
                        ..value
                    }),
                    found => found,
                }
            }
            Expr::Invoke(invoke) => {
                let value = self.value_of(on);
                let mut calling = self.calling(
                    Ident::default(),
                    &[],
                    &invoke.arguments,
                    invoke.has_trailing,
                );
                calling.opening = invoke.span;
                let ty = self.invoke(&value.ty, &calling);
                On::Value(self.result(ty))
            }
            Expr::Reference { .. } => {
                let shape = self.shape_of(expected);
                self.reference(id, Some(on), &shape).into()
            }
            Expr::ClassOf(_) => {
                let ty = match on {
                    On::Class(class) => Ty::Class(class, Args::NONE),
                    On::Outside(path) => Ty::Outside(path, Args::NONE),
                    On::Value(value) => value.ty,
                    On::Builtin(builtin) => {
                        let meaning = Meaning::Builtin(builtin);
                        self.view.type_with(&meaning, Args::NONE)
                    }
                    _ => Ty::Unknown,
                };
                let class = match self.view.is_kotlin() {
                    true => self.view.known.kotlin_class,
                    false => self.view.known.class,
                };
                Ty::class(class, [self.view.boxed(ty)]).into()
            }
            Expr::Index {
                arguments, span, ..
            } => {
                let value = self.value_of(on);
                if let Ty::Array(element) = &value.ty {
                    for argument in arguments {
                        self.expr(*argument, &Ty::Unknown);
                    }
                    return element.get(0).cloned().unwrap_or_default().into();
                }
                self.operator("get", *span, &value.ty, arguments, &[])
                    .into()
            }
            Expr::Unary { operator, span, .. } => {
                let mut value = self.value_of(on);
                match operator {
                    Operator::Not => {
                        let result = self.operator("not", *span, &value.ty, &[], &[]);
                        let implied = value.implied.map(|implied| {
                            Box::new(Implied {
                                when_true: implied.when_false,
                                when_false: implied.when_true,
                                ..Implied::default()
                            })
                        });
                        On::Value(Value {
                            // Without `operator fun not()`, it is the one of `Boolean`.
                            ty: if result.is_unknown() { boolean } else { result },
                            implied,
                            ..Value::default()
                        })
                    }
                    Operator::NotNull if value.ty == Ty::Null => Ty::Nothing.into(),
                    Operator::NotNull => {
                        let present = value.present();
                        self.apply_hints(&present);
                        On::Value(Value {
                            null: Null::Never,
                            ..value
                        })
                    }
                    operator => {
                        if let Ty::Primitive(primitive) = value.ty {
                            use Primitive::{Byte, Char, Int, Short};
                            let is_sign = matches!(operator, Operator::Minus | Operator::Plus);
                            let primitive = match primitive {
                                Byte | Short | Char if is_sign => Int,
                                primitive => primitive,
                            };
                            return On::Value(Value {
                                ty: Ty::Primitive(primitive),
                                null: Null::Never,
                                is_literal: value.is_literal,
                                is_computed: value.is_computed,
                                ..Value::default()
                            });
                        }
                        let name = match operator {
                            Operator::Minus => "unaryMinus",
                            Operator::Plus => "unaryPlus",
                            Operator::Increment => "inc",
                            _ => "dec",
                        };
                        match self.view.is_kotlin() {
                            true => self.operator(name, *span, &value.ty, &[], &[]).into(),
                            false => {
                                let primitive = self.view.unboxed(&value.ty);
                                primitive.map_or(Ty::Unknown, Ty::Primitive).into()
                            }
                        }
                    }
                }
            }
            Expr::Binary {
                operator,
                right,
                span,
                ..
            } => {
                let left = self.value_of(on);
                On::Value(self.binary(*operator, left, *right, *span, expected))
            }
            Expr::Infix { name, right, .. } => {
                let left = self.value_of(on);
                self.infix(&left, *name, *right).into()
            }
            Expr::Cast { ty, is_safe, .. } => {
                let mut left = self.value_of(on);
                let (ty, mut null) = self.ty_and_null(*ty);
                let ty = self.with_args_of(ty, &left.ty);
                let mut implied = None;
                if self.view.is_kotlin() {
                    let stable = left.stable.clone();
                    let mut hints = match *is_safe || null == Null::Never {
                        true => left.present(),
                        false => Vec::new(),
                    };
                    if *is_safe {
                        null = Null::Can;
                        hints.extend(stable.map(|of| Hint::Cast(of, ty.clone(), Null::Never)));
                        implied = Implied::when_present(hints);
                    } else {
                        hints.extend(stable.map(|of| Hint::Cast(of, ty.clone(), null)));
                        self.apply_hints(&hints);
                    }
                }
                On::Value(Value {
                    ty,
                    null,
                    implied,
                    ..Value::default()
                })
            }
            Expr::Is {
                pattern,
                is_negated,
                ..
            } => {
                let mut left = self.value_of(on);
                let mut hints = self.matched(&left, pattern);
                if let Some(Hint::Cast(_, _, Null::Never)) = hints.last() {
                    hints.extend(left.present());
                }
                let mut implied = Implied {
                    when_true: hints,
                    ..Implied::default()
                };
                if *is_negated {
                    std::mem::swap(&mut implied.when_true, &mut implied.when_false);
                }
                On::Value(Value {
                    ty: boolean,
                    implied: Some(Box::new(implied)),
                    ..Value::default()
                })
            }
            _ => On::Open,
        }
    }

    fn binary(
        &mut self,
        operator: Operator,
        left: Value,
        right: ExprId,
        span: Span,
        expected: &Ty,
    ) -> Value {
        let boolean = Value::from(Ty::Primitive(Primitive::Boolean));
        match operator {
            Operator::And | Operator::Or => {
                let is_and = operator == Operator::And;
                let first = left.implied.map(|implied| *implied).unwrap_or_default();
                let mark = self.enter();
                self.apply_hints(match is_and {
                    true => &first.when_true,
                    false => &first.when_false,
                });
                let right = self.expr(right, &Ty::Unknown);
                self.leave(&mark);
                let second = right.implied.map(|implied| *implied).unwrap_or_default();
                // Move hints to avoid copying growing lists along a chain.
                let both = |mut one: Vec<Hint>, other: Vec<Hint>| {
                    one.extend(other);
                    one
                };
                let implied = match is_and {
                    true => Implied {
                        when_true: both(first.when_true, second.when_true),
                        when_false: self.one_of(&first.when_false, &second.when_false),
                        ..Implied::default()
                    },
                    false => Implied {
                        when_true: self.one_of(&first.when_true, &second.when_true),
                        when_false: both(first.when_false, second.when_false),
                        ..Implied::default()
                    },
                };
                Value {
                    implied: Some(Box::new(implied)),
                    ..boolean
                }
            }
            Operator::Elvis => {
                let mut left = left;
                let mark = self.enter();
                let right = self.expr(right, expected);
                self.leave(&mark);
                let mut null = left.null.min(right.null);
                if left.null != Null::Never {
                    null = right.null;
                }
                if right.ty == Ty::Nothing {
                    null = Null::Never;
                    let present = left.present();
                    self.apply_hints(&present);
                }
                Value {
                    ty: self.join([left.ty, right.ty]),
                    null,
                    ..Value::default()
                }
            }
            Operator::Equal | Operator::Identical | Operator::Unequal => {
                let constant = match self.code.exprs.get(right.at()) {
                    Some(Expr::Literal(Literal::Boolean(constant))) => Some(*constant),
                    _ => None,
                };
                let mut left = left;
                let mut right = self.expr(right, &Ty::Unknown);
                let mut implied = Implied::default();
                if self.view.is_kotlin() {
                    match (&left.ty, &right.ty) {
                        (_, Ty::Null) => implied.when_false = left.present(),
                        (Ty::Null, _) => implied.when_false = right.present(),
                        _ => {
                            // Equality with a non-null value excludes null on both sides.
                            let (one, other) = (left.null, right.null);
                            for (value, null) in [(&mut left, other), (&mut right, one)] {
                                if null == Null::Never {
                                    implied.when_true.extend(value.present());
                                }
                            }
                        }
                    }
                    if let (Some(constant), Some(known)) = (constant, left.implied.take()) {
                        let (mut same, mut other) = (known.when_true, known.when_false);
                        if !constant {
                            std::mem::swap(&mut same, &mut other);
                        }
                        implied.when_true.extend(same);
                        implied.when_false.extend(other);
                    }
                    if operator == Operator::Unequal {
                        std::mem::swap(&mut implied.when_true, &mut implied.when_false);
                    }
                }
                Value {
                    implied: Some(Box::new(implied)),
                    ..boolean
                }
            }
            Operator::Less => {
                self.operator("compareTo", span, &left.ty, &[right], &[]);
                boolean
            }
            Operator::In => {
                let mut values = self.expr(right, &Ty::Unknown);
                values.implied = None;
                self.operator("contains", span, &values.ty, &[], &[left]);
                boolean
            }
            Operator::Bits | Operator::Shift if !self.view.is_kotlin() => {
                let right = self.expr(right, &Ty::Unknown);
                let one = self.view.unboxed(&left.ty);
                match (operator, one, self.view.unboxed(&right.ty)) {
                    (Operator::Shift, one, _) => number(one, one).into(),
                    (_, one, other) => number(one, other).into(),
                }
            }
            _ => {
                let text = self.view.known.text;
                let is_text = |ty: &Ty| matches!(ty, Ty::Class(key, _) if *key == text);
                let one = self.view.unboxed(&left.ty);
                let is_calculated = !self.view.is_kotlin() || one.is_some() || is_text(&left.ty);
                let name = match operator {
                    Operator::Add => "plus",
                    Operator::Subtract => "minus",
                    Operator::Multiply => "times",
                    Operator::Divide => "div",
                    Operator::Remainder => "rem",
                    Operator::Range => "rangeTo",
                    Operator::RangeUntil => "rangeUntil",
                    _ => "",
                };
                if !is_calculated {
                    return self.operator(name, span, &left.ty, &[right], &[]).into();
                }
                let right = self.expr(right, &Ty::Unknown);
                if operator == Operator::Add && (is_text(&left.ty) || is_text(&right.ty)) {
                    return Ty::Class(text, Args::NONE).into();
                }
                let other = self.view.unboxed(&right.ty);
                if self.view.is_kotlin() && other.is_none() {
                    return self.operator(name, span, &left.ty, &[], &[right]).into();
                }
                if matches!(operator, Operator::Range | Operator::RangeUntil) {
                    let known = self.view.known;
                    let range = match (one, other) {
                        (Some(Primitive::Char), _) => Some(known.char_range),
                        (Some(Primitive::Long), _) | (_, Some(Primitive::Long)) => {
                            Some(known.long_range)
                        }
                        (Some(Primitive::Int | Primitive::Short | Primitive::Byte), _) => {
                            Some(known.int_range)
                        }
                        _ => None,
                    };
                    return range
                        .map_or(Ty::Unknown, |range| Ty::Class(range, Args::NONE))
                        .into();
                }
                match self.view.is_kotlin() && one == Some(Primitive::Char) {
                    true if operator == Operator::Add => Ty::Primitive(Primitive::Char).into(),
                    // `5 * 1000` can be a `Long`, too.
                    _ => Value {
                        is_literal: self.view.is_kotlin() && left.is_literal && right.is_literal,
                        is_computed: true,
                        ..number(one, other).into()
                    },
                }
            }
        }
    }

    /// Return the unique best common type or `Unknown`.
    pub(super) fn join(&self, types: impl IntoIterator<Item = Ty>) -> Ty {
        let mut joined = Ty::Nothing;
        for ty in types {
            joined = match (joined, ty) {
                (Ty::Null, Ty::Nothing) => Ty::Null,
                (Ty::Nothing, ty) | (ty, Ty::Nothing) => ty,
                (Ty::Null, ty) | (ty, Ty::Null) => self.view.boxed(ty),
                (one, other) if one == other => one,
                (Ty::Unknown, _) | (_, Ty::Unknown) => return Ty::Unknown,
                (one, other) => self.common(&one, &other),
            };
        }
        joined
    }

    fn common(&self, one: &Ty, other: &Ty) -> Ty {
        let (Ty::Class(..), Ty::Class(..)) = (one, other) else {
            let is_number = |ty: &Ty| self.view.unboxed(ty).is_some();
            return match !self.view.is_kotlin() && is_number(one) && is_number(other) {
                true => number(self.view.unboxed(one), self.view.unboxed(other)),
                false => Ty::Unknown,
            };
        };
        match self.nearest(self.shared(one, other)) {
            Ty::Class(class, _) if class == self.view.known.object => Ty::Unknown,
            shared => shared,
        }
    }

    /// Common supertypes of two classes.
    fn shared(&self, one: &Ty, other: &Ty) -> Ty {
        if one == other {
            return one.clone();
        }
        let (Ty::Class(class, args), Ty::Class(key, _)) = (one, other) else {
            return Ty::Unknown;
        };
        if class == key {
            return Ty::Class(*class, Args::NONE);
        }
        let above = self.view.above(*class);
        let others = self.view.above(*key);
        if above.is_open || others.is_open || !self.view.spend(above.classes.len() * 4) {
            return Ty::Unknown;
        }
        let shared = above.classes.iter().filter(|(class, _)| {
            let mut others = others.classes.iter();
            others.any(|(key, _)| class == key)
        });
        let shared = shared.map(|(class, own)| {
            let args = own.with(&above.parameters, args);
            Ty::Class(*class, args)
        });
        let object = Ty::Class(self.view.known.object, Args::NONE);
        Ty::all(shared.chain([object]))
    }

    // Statements.

    /// Only the last statement gets the expected type. A jump anywhere in the sequence
    /// makes the block non-returning even though later statements still need links.
    fn statements(&mut self, parts: &[ExprId], expected: &Ty) -> Ty {
        let mut last = Ty::Void;
        let mut has_jump = false;
        for (index, part) in parts.iter().enumerate() {
            let is_last = index + 1 == parts.len();
            let hope = if is_last { expected } else { &Ty::Void };
            last = self.expr(*part, hope).ty;
            has_jump |= last == Ty::Nothing;
        }
        if has_jump { Ty::Nothing } else { last }
    }

    fn if_else(&mut self, branches: &If, expected: &Ty) -> Value {
        let outer = self.enter();
        let mut values = Vec::new();
        // Negative conditions survive only when all matching branches exit.
        let mut after = Vec::new();
        let mut all_leave = true;
        for (condition, then) in &branches.branches {
            let condition = self.expr(*condition, &Ty::Unknown);
            let implied = condition
                .implied
                .map(|implied| *implied)
                .unwrap_or_default();
            let mark = self.enter();
            self.apply_hints(&implied.when_true);
            let value = self.expr(*then, expected);
            self.leave(&mark);
            all_leave &= value.ty == Ty::Nothing;
            values.push(value);
            self.apply_hints(&implied.when_false);
            if all_leave {
                after.extend(implied.when_false);
            } else if branches.branches.len() == 1
                && let Some(otherwise) = branches.otherwise
            {
                let value = self.expr(otherwise, expected);
                self.leave(&outer);
                if value.ty == Ty::Nothing {
                    self.apply_hints(&implied.when_true);
                }
                values.push(value);
                return self.either(values);
            }
        }
        if let Some(otherwise) = branches.otherwise {
            values.push(self.expr(otherwise, expected));
        }
        self.leave(&outer);
        self.apply_hints(&after);
        match branches.otherwise {
            Some(_) => self.either(values),
            None => Ty::Void.into(),
        }
    }

    fn either(&self, values: Vec<Value>) -> Value {
        use Primitive::{Byte, Char, Int, Short};
        if let ([one, other], false) = (&*values, self.view.is_kotlin())
            && let (Some(left), Some(right)) =
                (self.view.unboxed(&one.ty), self.view.unboxed(&other.ty))
        {
            let is_small = |ty: Primitive| matches!(ty, Byte | Short | Char);
            let ty = match (left, right) {
                _ if left == right => left,
                (Byte, Short) | (Short, Byte) => Short,
                // The `1` of `is ? 1 : 'c'` is a `char`.
                (Int, small) if one.is_literal && is_small(small) => small,
                (small, Int) if other.is_literal && is_small(small) => small,
                _ => return number(Some(left), Some(right)).into(),
            };
            return match one.ty == other.ty {
                true => one.ty.clone().into(),
                false => Ty::Primitive(ty).into(),
            };
        }
        self.either_of(values)
    }

    fn either_of(&self, values: Vec<Value>) -> Value {
        let nulls = values.iter().filter(|value| value.ty != Ty::Nothing);
        Value {
            is_literal: self.view.is_kotlin() && values.iter().all(|value| value.is_literal),
            is_computed: values.iter().any(|value| value.is_computed),
            null: nulls.map(|value| value.null).max().unwrap_or_default(),
            ..self.join(values.into_iter().map(|value| value.ty)).into()
        }
    }

    fn when(&mut self, when: &When, expected: &Ty) -> Value {
        let outer = self.enter();
        let mut subject = when.subject.map(|subject| self.expr(subject, &Ty::Unknown));
        if let (Some(pattern), Some(value)) = (&when.variable, &mut subject) {
            self.pattern(pattern, &value.ty.clone(), value.null, false);
            if let Pattern::Name { name, .. } = pattern
                && let Some((number, _)) = self.local(name.name)
            {
                value.stable = Some(Rc::new([Step::Local(number)]));
            }
        }
        let subject = subject.unwrap_or_default();
        let has_subject = when.subject.is_some();
        let is_kotlin = self.view.is_kotlin();
        let mut values = Vec::new();
        // Negative conditions survive only when all matching entries exit.
        let mut after = Vec::new();
        let mut all_leave = true;
        let mut group = self.enter();
        for entry in &when.entries {
            if !entry.falls_through {
                group = self.enter();
            }
            let mut hints = Vec::new();
            let mut known = Vec::new();
            let mut missed = Vec::new();
            for (index, condition) in entry.conditions.iter().enumerate() {
                let mut found = Vec::new();
                match condition {
                    Condition::Value(value) if has_subject => {
                        let null = self.case(&subject, *value);
                        if is_kotlin && null != Null::Unknown && subject.null != Null::Never {
                            let hints = match null {
                                Null::Can => &mut missed,
                                _ => &mut found,
                            };
                            hints.extend(subject.clone().present());
                        }
                    }
                    Condition::Value(value) => {
                        let value = self.expr(*value, &Ty::Unknown);
                        if let Some(implied) = value.implied {
                            found = implied.when_true;
                            missed.extend(implied.when_false);
                        }
                    }
                    Condition::Matches {
                        pattern,
                        is_negated,
                    } => {
                        found = self.matched(&subject, pattern);
                        if *is_negated {
                            missed.append(&mut found);
                        }
                    }
                    Condition::In { values, span } => {
                        let values = self.expr(*values, &Ty::Unknown);
                        let value = Value::from(subject.ty.clone());
                        self.operator("contains", *span, &values.ty, &[], &[value]);
                    }
                }
                let is_name = |hint: &Hint| matches!(hint, Hint::Known(..));
                known.extend(found.extract_if(.., |hint| is_name(hint)));
                // Only hints shared by all alternatives hold in the branch.
                hints = match index {
                    0 => found,
                    _ => self.one_of(&hints, &found),
                };
            }
            self.apply_hints(&known);
            self.apply_hints(&hints);
            if let Some(guard) = entry.guard {
                let guard = self.expr(guard, &Ty::Unknown);
                if let Some(implied) = guard.implied {
                    self.apply_hints(&implied.when_true);
                }
            }
            let value = self.expr(entry.body, expected);
            if !entry.falls_through {
                self.leave(&group);
            }
            if is_kotlin && entry.guard.is_none() {
                self.apply_hints(&missed);
                all_leave &= value.ty == Ty::Nothing;
                if all_leave {
                    after.append(&mut missed);
                }
            } else {
                all_leave = false;
            }
            values.push(value);
        }
        self.leave(&outer);
        self.apply_hints(&after);
        let is_group = when.entries.iter().any(|entry| entry.falls_through);
        // A fallthrough into `default: return;` also exits. A `yield` can supply a value instead.
        let is_left = values.last().is_some_and(|last| last.ty == Ty::Nothing) && {
            let mut values = values.iter();
            values.all(|value| matches!(value.ty, Ty::Nothing | Ty::Void))
        };
        let joined = self.either_of(values);
        match joined.ty {
            _ if is_group && is_left && is_complete(when, is_kotlin) => Ty::Nothing.into(),
            _ if is_group => Ty::Void.into(),
            // There can be a value for which there is no entry.
            Ty::Nothing if !is_complete(when, is_kotlin) => Ty::Void.into(),
            _ => joined,
        }
    }

    /// Java enum case labels can omit the enum qualifier. Return the case value's nullability.
    fn case(&mut self, subject: &Value, value: ExprId) -> Null {
        let code = self.code;
        if let (false, Some(Expr::Name(name))) = (self.view.is_kotlin(), code.exprs.get(value.at()))
        {
            let found = self.view.members(&subject.ty, name.name);
            let mut constants = found.found.iter();
            let constant = constants.find(|found| found.info.kind == MemberKind::EnumConstant);
            if let Some(constant) = constant {
                let link = self.view.link_to_member(constant.key);
                self.say(name.span, link);
                return Null::Never;
            }
            if found.is_open && self.local(name.name).is_none() {
                self.not_found(*name, true);
                return Null::Unknown;
            }
        }
        let value = self.expr(value, &subject.ty.clone());
        match value.null {
            Null::Can if value.ty != Ty::Null => Null::Unknown,
            null => null,
        }
    }

    fn try_catch(&mut self, parts: &Try, expected: &Ty) -> Value {
        let mark = self.enter();
        for resource in &parts.resources {
            self.expr(*resource, &Ty::Unknown);
        }
        let mut values = vec![self.expr(parts.body, expected)];
        self.leave(&mark);
        for catch in &parts.catches {
            let mark = self.enter();
            let caught = catch.types.iter().map(|ty| self.ty(*ty));
            let caught = caught.collect::<Vec<_>>();
            let ty = match caught.len() {
                0 => Ty::Unknown,
                1 => caught[0].clone(),
                _ => match self.join(caught) {
                    Ty::Unknown => Ty::Class(self.view.known.throwable, Args::NONE),
                    joined => joined,
                },
            };
            self.variable(catch.name, &ty, Null::Never, true);
            values.push(self.expr(catch.body, expected));
            self.leave(&mark);
        }
        if let Some(finally) = parts.finally
            && self.expr(finally, &Ty::Unknown).ty == Ty::Nothing
        {
            return Ty::Nothing.into();
        }
        self.either_of(values)
    }

    fn for_loop(&mut self, parts: &For) -> Ty {
        let mark = self.enter();
        self.unknown_parts(&parts.start);
        let mut implied = None;
        if let Some(condition) = parts.condition {
            implied = self.expr(condition, &Ty::Unknown).implied;
            if let Some(implied) = &implied {
                self.apply_hints(&implied.when_true);
            }
        }
        self.unknown_parts(&parts.update);
        self.expr(parts.body, &Ty::Unknown);
        self.leave(&mark);
        self.behind_loop(parts.exit, implied)
    }

    /// Notes what is known when the condition of a loop is false, and returns its type.
    fn behind_loop(&mut self, exit: Exit, implied: Option<Box<Implied>>) -> Ty {
        match (exit, implied) {
            (Exit::Never, _) => return Ty::Nothing,
            (Exit::Condition, Some(implied)) => self.apply_hints(&implied.when_false),
            _ => {}
        }
        Ty::Void
    }

    fn for_each(&mut self, parts: &ForEach) {
        let values = self.expr(parts.values, &Ty::Unknown);
        let mark = self.enter();
        let element = self.element(&values.ty);
        self.pattern(&parts.pattern, &element, Null::Unknown, false);
        self.expr(parts.body, &Ty::Unknown);
        self.leave(&mark);
    }

    /// Element type supplied to a loop variable.
    pub(super) fn element(&mut self, values: &Ty) -> Ty {
        if let Ty::Array(element) = values {
            return element.get(0).cloned().unwrap_or_default();
        }
        let known = self.view.known;
        if let Some(args) = self.view.as_class(values, known.iterable) {
            return args.get(0).cloned().unwrap_or_default();
        }
        if !self.view.is_kotlin() {
            return Ty::Unknown;
        }
        if let Some(args) = self.view.as_class(values, known.map) {
            return Ty::Class(known.entry, args);
        }
        if matches!(values, Ty::Class(key, _) if *key == known.text) {
            return Ty::Primitive(Primitive::Char);
        }
        let iterator = self.operator("iterator", Span::NONE, values, &[], &[]);
        self.operator("next", Span::NONE, &iterator, &[], &[])
    }

    fn variable_statement(&mut self, variable: &Variable) {
        let written = match &variable.pattern {
            Pattern::Name { ty: Some(ty), .. } => Some(self.ty_and_null(*ty)),
            _ => None,
        };
        let value = variable.value.map(|value| {
            let expected = match variable.is_delegated {
                true => Ty::Unknown,
                false => written.as_ref().map_or(Ty::Void, |(ty, _)| ty.clone()),
            };
            self.expr(value, &expected)
        });
        let value = match (value, variable.is_delegated) {
            (Some(delegate), true) => self.delegated(&delegate.ty).into(),
            (value, _) => value.unwrap_or_default(),
        };
        let first = self.locals.len();
        match &variable.pattern {
            Pattern::Name { name, ty: id } => {
                let has_type = written.is_some();
                let (ty, null) = written.unwrap_or_else(|| (value.ty.clone(), value.null));
                let number = self.variable(*name, &ty, null, false);
                self.note_proto(number, self.code, *id);
                if variable.is_fixed {
                    self.remember(number, value, has_type);
                }
            }
            pattern => self.pattern(pattern, &value.ty, value.null, false),
        }
        for local in &mut self.locals[first..] {
            if let Local::Variable { is_fixed, .. } = local {
                *is_fixed = variable.is_fixed;
            }
        }
    }

    /// Preserve implications and aliases of immutable bindings.
    fn remember(&mut self, number: u32, value: Value, has_type: bool) {
        let mut implied = value.implied.map(|implied| *implied).unwrap_or_default();
        let is_fixed = |stable: &Stable| match stable.first() {
            Some(Step::Local(number)) => matches!(
                self.locals.get(*number as usize),
                Some(Local::Variable { is_fixed: true, .. })
            ),
            _ => true,
        };
        let mut same = value.stable.filter(is_fixed);
        if has_type {
            implied.when_present.extend(same.take().map(Hint::Present));
        }
        if same.is_some() || implied.all().iter().any(|hints| !hints.is_empty()) {
            self.remembered.push(Remembered {
                number,
                same,
                implied,
            });
        }
    }

    /// Recover the flow facts recorded for a local variable.
    pub(super) fn recall(&self, number: u32, ty: Ty, null: Null) -> Value {
        let own = Rc::new([Step::Local(number)]) as Stable;
        let index = self
            .remembered
            .binary_search_by_key(&number, |known| known.number);
        let Ok(index) = index else {
            return self.narrowed(ty, null, Some(own));
        };
        let known = &self.remembered[index];
        let mut value = self.narrowed(ty, null, Some(known.same.clone().unwrap_or(own)));
        let implied = &known.implied;
        let count = implied.when_true.len() + implied.when_false.len() + implied.when_present.len();
        // Repeated `val c = b && b` can double the number of hints at each step.
        if count > 0 && self.view.spend(count * size_of::<Hint>()) {
            value.implied = Some(Box::new(implied.clone()));
        }
        value
    }

    /// Type of a delegated Kotlin property.
    fn delegated(&mut self, delegate: &Ty) -> Ty {
        let values = [Value::default(), Value::default()];
        let provided = self.own_operator("provideDelegate", Span::NONE, delegate, &values);
        let delegate = provided.as_ref().unwrap_or(delegate);
        self.operator("getValue", Span::NONE, delegate, &[], &values)
    }

    fn pattern(&mut self, pattern: &Pattern, ty: &Ty, null: Null, is_parameter: bool) {
        let is_done = deeper(self.view.budget(), || match pattern {
            Pattern::Any => {}
            Pattern::Name { name, ty: id } => {
                let written = id.map(|written| self.ty_and_null(written));
                let (ty, null) = written.unwrap_or_else(|| (ty.clone(), null));
                let number = self.variable(*name, &ty, null, is_parameter);
                self.note_proto(number, self.code, *id);
            }
            Pattern::Type(ty) => {
                self.ty(*ty);
            }
            Pattern::Record { ty, parts } => {
                let ty = self.ty(*ty);
                self.parts(parts, &ty, is_parameter);
            }
            Pattern::Parts(parts) => self.parts(parts, ty, is_parameter),
            Pattern::Property {
                name,
                ty: written,
                property,
            } => {
                let written = written.map(|written| self.ty_and_null(written));
                let place = match name == property {
                    // The name is already that of the variable.
                    true => Ident {
                        span: Span::NONE,
                        ..*property
                    },
                    false => *property,
                };
                let On::Value(value) = self.field(On::Value(ty.clone().into()), place, false)
                else {
                    return;
                };
                let (ty, null) = written.unwrap_or((value.ty, value.null));
                self.variable(*name, &ty, null, is_parameter);
            }
        });
        if is_done.is_none() {
            self.view.cut();
        }
    }

    fn parts(&mut self, parts: &[Pattern], ty: &Ty, is_parameter: bool) {
        for (index, part) in parts.iter().enumerate() {
            let ty = match part {
                Pattern::Any => Ty::Unknown,
                Pattern::Property { .. } => ty.clone(),
                _ => self.component(ty, index),
            };
            self.pattern(part, &ty, Null::Unknown, is_parameter);
        }
    }

    /// Infer a destructured component's type.
    fn component(&mut self, ty: &Ty, index: usize) -> Ty {
        if let Ty::Class(class, args) = ty
            && let Some(info) = self.view.info(*class)
            && (info.flags.has(Flags::DATA) || info.kind == ClassKind::Record)
        {
            let name = Name::of(crate::project::CONSTRUCTOR);
            let constructors = self.view.own_members(*class, args, name);
            let primary = constructors
                .found
                .iter()
                .find(|found| found.info.flags.has(Flags::PRIMARY));
            let types = primary.and_then(|found| Some((found, found.types?)));
            return types
                .and_then(|(found, types)| {
                    let ty = types.values.get(index)?;
                    Some(ty.with(found.parameters, &found.args))
                })
                .unwrap_or_default();
        }
        if !self.view.is_kotlin() {
            return Ty::Unknown;
        }
        self.operator(&format!("component{}", index + 1), Span::NONE, ty, &[], &[])
    }

    /// Kotlin `is Some` and `is Some<*>` preserve the value's existing type arguments.
    fn with_args_of(&self, ty: Ty, value: &Ty) -> Ty {
        let (Ty::Class(class, args), true) = (&ty, self.view.is_kotlin()) else {
            return ty;
        };
        let own = self.view.own_args(*class);
        let mut written = args.as_slice().iter();
        let is_written = args.get(0).is_some() && written.all(|arg| !self.view.is_some(arg));
        if own.get(0).is_none() || is_written {
            return ty;
        }
        let general = Ty::Class(*class, own.clone());
        let known = own.as_slice().iter().enumerate().map(|(index, own)| {
            let written = args.get(index);
            if let Some(written) = written.filter(|written| !self.view.is_some(written)) {
                return written.clone();
            }
            let known = self.view.flat(value).into_iter().find_map(|value| {
                let Ty::Class(above, args) = value else {
                    return None;
                };
                let written = self.view.as_class(&general, above)?;
                let index = written
                    .as_slice()
                    .iter()
                    .position(|written| written == own)?;
                args.get(index).cloned()
            });
            known.or_else(|| written.cloned()).unwrap_or_default()
        });
        Ty::class(*class, known)
    }

    /// Flow facts established by a successful pattern match.
    fn matched(&mut self, value: &Value, pattern: &Pattern) -> Vec<Hint> {
        let budget = self.view.budget();
        let hints = deeper(budget, || match pattern {
            Pattern::Any => Vec::new(),
            Pattern::Name { name, ty } => {
                let ty = ty.map_or_else(|| value.ty.clone(), |ty| self.ty(ty));
                let number = self.declare(*name, &ty, Null::Unknown, false);
                vec![Hint::Known(name.name, number)]
            }
            Pattern::Type(ty) => {
                let (ty, null) = self.ty_and_null(*ty);
                let ty = self.with_args_of(ty, &value.ty);
                match &value.stable {
                    Some(stable) if self.view.is_kotlin() => {
                        vec![Hint::Cast(stable.clone(), ty, null)]
                    }
                    _ => Vec::new(),
                }
            }
            Pattern::Record { ty, parts } => {
                let ty = self.ty(*ty);
                let mut hints = Vec::new();
                for (index, part) in parts.iter().enumerate() {
                    let part_type = self.component(&ty, index);
                    hints.extend(self.matched(&part_type.into(), part));
                }
                hints
            }
            Pattern::Parts(_) | Pattern::Property { .. } => Vec::new(),
        });
        hints.unwrap_or_else(|| {
            self.view.cut();
            Vec::new()
        })
    }

    fn local_function(&mut self, index: MemberIndex) {
        let key = self.view.keys.members[index.at()];
        let name = self.facts.members[index.at()].name.name;
        // Make the local function visible in its own body for recursive calls.
        let scope = self.scope;
        self.add(name, Local::Function { key, scope });
        self.member(index);
    }

    fn return_value(&mut self, value: Option<ExprId>, label: Option<Ident>) {
        let frame = match label {
            Some(label) => {
                self.say(label.span, Link::Nothing);
                let mut frames = self.frames.iter();
                frames.rposition(|frame| frame.label == Some(label.name))
            }
            None if self.view.is_kotlin() => {
                let mut frames = self.frames.iter();
                frames.rposition(|frame| !frame.is_lambda)
            }
            None => self.frames.len().checked_sub(1),
        };
        let expected = frame.map(|frame| self.frames[frame].expected.clone());
        let ty = match value {
            Some(value) => self.expr(value, &expected.unwrap_or_default()).ty,
            None => Ty::Void,
        };
        if let Some(frame) = frame {
            self.frames[frame].returns.push(ty);
        }
    }

    pub(super) fn written_types(&self, lambda: &Lambda) -> Vec<Option<Ty>> {
        let written = lambda.parameters.iter().map(|parameter| match parameter {
            Pattern::Name { ty: Some(ty), .. } => {
                let nowhere = &mut |_, _| {};
                Some(self.view.resolve_type(self.place, self.code, *ty, nowhere))
            }
            _ => None,
        });
        written.collect()
    }

    pub(super) fn lambda(&mut self, id: ExprId, shape: &Shape, label: Option<Name>) -> Ty {
        let code = self.code;
        let (lambda, label) = match code.exprs.get(id.at()) {
            Some(Expr::Labeled { label, body }) => match code.exprs.get(body.at()) {
                Some(Expr::Lambda(lambda)) => {
                    self.say(label.span, Link::Nothing);
                    (lambda, Some(label.name))
                }
                _ => return self.expr(id, &Ty::Unknown).ty,
            },
            Some(Expr::Lambda(lambda)) => (lambda, label),
            _ => return self.expr(id, &Ty::Unknown).ty,
        };
        // Links inside the lambda must not replace the enclosing call's target.
        let said = self.last;
        let mark = self.enter();
        if self.view.is_kotlin() && !self.casts.is_empty() {
            self.doubt_assigned(id);
        }
        self.contexts.extend(shape.contexts.iter().cloned());
        let levels = self.levels.len();
        let doubt = std::mem::take(&mut self.doubt);
        let mut values = shape.values.as_slice();
        let mut parts = Vec::new();
        let function = lambda.function.as_deref().copied().unwrap_or_default();
        let written = function.receiver.map(|receiver| self.ty_and_null(receiver));
        let count = lambda.parameters.len();
        let (mut receiver, null) = match written {
            Some((ty, null)) => (Some(ty), null),
            None => (None, shape.null),
        };
        if shape.has_receiver
            && let Some((first, rest)) = values.split_first()
            // `{ self, value -> .. }` can take the receiver as a parameter too.
            && !(lambda.has_parameters && count == values.len())
        {
            receiver = receiver.or_else(|| Some(first.clone()));
            values = rest;
        }
        if let Some(receiver) = receiver.clone() {
            parts.push(receiver.clone());
        }
        let is_possible = self.view.is_kotlin() && !shape.is_known && lambda.function.is_none();
        if receiver.is_some() || is_possible {
            self.levels.push(Level {
                ty: receiver.clone().unwrap_or_default(),
                proto: shape.proto_dsl.map(Proto::Dsl),
                class: None,
                label,
                hides_outer: false,
                is_object: false,
                is_possible: receiver.is_none(),
                is_foreign: receiver.is_none() && shape.is_foreign,
                is_written: false,
                is_unmade: false,
                null,
            });
        }
        if lambda.has_parameters {
            for (index, parameter) in lambda.parameters.iter().enumerate() {
                let ty = values.get(index).cloned().unwrap_or_default();
                let null = match index == 0 && !shape.has_receiver {
                    true => shape.null,
                    false => Null::Unknown,
                };
                self.pattern(parameter, &ty, null, true);
                let known = match parameter {
                    Pattern::Name { name, .. } => match self.local(name.name) {
                        Some((_, Local::Variable { ty, .. })) => ty.clone(),
                        _ => ty,
                    },
                    _ => ty,
                };
                parts.push(known);
            }
        } else if self.view.is_kotlin() && (values.len() == 1 || !shape.is_known) {
            let ty = values.first().cloned().unwrap_or_default();
            let local = Local::Variable {
                name: Name::of("it"),
                ty,
                null: if shape.has_receiver {
                    Null::Unknown
                } else {
                    null
                },
                link: Link::Nothing,
                level: self.levels.len(),
                is_fixed: true,
                is_shared: false,
            };
            self.add(Name::of("it"), local);
            parts.extend(values.first().cloned());
        }
        let result = function.result.map(|result| self.ty(result));
        let expected = result.clone().unwrap_or_else(|| shape.result.clone());
        self.frames.push(Frame {
            label,
            // `return` in an anonymous function ends that one.
            is_lambda: lambda.function.is_none(),
            expected: expected.clone(),
            returns: Vec::new(),
        });
        let last = self.lambda_body(lambda, &expected);
        let returns = self.frames.pop().unwrap_or_default().returns;
        self.doubt = doubt;
        self.leave(&mark);
        self.levels.truncate(levels);
        if self.view.is_kotlin() {
            self.share_assigned(lambda.body);
        }
        let is_block = !self.view.is_kotlin()
            && matches!(code.exprs.get(lambda.body.at()), Some(Expr::Block(_)))
            || lambda.function.is_some() && !function.is_value;
        let found = match (result, is_block) {
            (Some(result), _) => result,
            (None, true) if returns.is_empty() => Ty::Void,
            (None, true) => self.join(returns),
            (None, false) => self.join(returns.into_iter().chain([last])),
        };
        parts.push(found);
        self.last = said;
        self.null = Null::Unknown;
        Ty::function(receiver.is_some(), parts)
    }

    fn lambda_body(&mut self, lambda: &Lambda, expected: &Ty) -> Ty {
        self.expr(lambda.body, expected).ty
    }

    /// Assignments produce a value only in Java.
    fn assign(
        &mut self,
        operator: Option<Operator>,
        left: ExprId,
        right: ExprId,
        span: Span,
    ) -> Ty {
        let code = self.code;
        let is_kotlin = self.view.is_kotlin();
        match code.exprs.get(left.at()) {
            // `a[b] = c` and `a[b] += c`.
            Some(Expr::Index {
                on,
                arguments,
                span: bracket,
            }) if is_kotlin => {
                let on = self.expr(*on, &Ty::Unknown);
                if let Ty::Array(element) = &on.ty {
                    self.unknown_parts(arguments);
                    let element = element.get(0).cloned().unwrap_or_default();
                    self.expr(right, &element);
                    return Ty::Void;
                }
                if operator.is_some() {
                    self.operator("get", *bracket, &on.ty, arguments, &[]);
                    self.expr(right, &Ty::Unknown);
                    return Ty::Void;
                }
                let mut all = arguments.to_vec();
                all.push(right);
                self.operator("set", *bracket, &on.ty, &all, &[]);
            }
            // `a.b = c` can be `a.setB(c)`.
            Some(Expr::Field { on, name, is_safe }) if is_kotlin && operator.is_none() => {
                let on = self.on(*on, &Ty::Unknown, true);
                let found = self.assigned_field(on, *name);
                let stable = found.stable.clone();
                let mark = self.enter();
                self.expr(right, &found.ty);
                if *is_safe {
                    self.leave(&mark);
                }
                self.forget(stable.as_ref());
            }
            _ => {
                let left = self.expr(left, &Ty::Unknown);
                match operator {
                    Some(operator) if is_kotlin && !matches!(left.ty, Ty::Primitive(_)) => {
                        let (assigning, plain) = match operator {
                            Operator::Add => ("plusAssign", "plus"),
                            Operator::Subtract => ("minusAssign", "minus"),
                            Operator::Multiply => ("timesAssign", "times"),
                            Operator::Divide => ("divAssign", "div"),
                            _ => ("remAssign", "rem"),
                        };
                        let right = self.expr(right, &Ty::Unknown);
                        let values = [right];
                        if self
                            .own_operator(assigning, span, &left.ty, &values)
                            .is_none()
                        {
                            self.operator(plain, span, &left.ty, &[], &values);
                        }
                    }
                    _ => {
                        let right = self.expr(right, &left.ty);
                        self.forget(left.stable.as_ref());
                        // Kotlin narrows a variable to its assigned non-null value.
                        if let (Some(stable), Null::Never) = (&left.stable, right.null)
                            && is_kotlin
                            && operator.is_none()
                            && let [Step::Local(_)] = **stable
                        {
                            self.cast(stable, None, right.null);
                        }
                        if let (Some(stable), Ty::Class(class, args)) = (&left.stable, &right.ty)
                            && is_kotlin
                            && operator.is_none()
                            && let [Step::Local(number)] = **stable
                            && let Local::Variable { ty, .. } = &self.locals[number as usize]
                            && args.get(0).is_none()
                            && !matches!(ty, Ty::Class(declared, _) if declared == class)
                        {
                            self.cast(stable, Some(right.ty), right.null);
                        }
                        return match is_kotlin {
                            true => Ty::Void,
                            false => left.ty,
                        };
                    }
                }
                self.forget(left.stable.as_ref());
            }
        }
        Ty::Void
    }

    fn forget(&mut self, stable: Option<&Stable>) {
        if let Some(stable) = stable
            && self.view.spend(self.casts.len())
        {
            // Invalidate in place: scope marks store indices into this list.
            for cast in &mut self.casts {
                if cast.of.starts_with(stable) {
                    cast.of = Rc::new([]);
                }
            }
            for known in &mut self.remembered {
                for hints in known.implied.all() {
                    if !self.view.spend(1 + hints.len()) {
                        return;
                    }
                    hints.retain(|hint| match hint {
                        Hint::Cast(of, ..) | Hint::Present(of) => !of.starts_with(stable),
                        Hint::Known(..) => true,
                    });
                }
            }
        }
    }

    /// Invalidate smart casts for locals assigned in this expression range.
    fn forget_assigned(&mut self, first: ExprId, last: ExprId) {
        let code = self.code;
        let Some(exprs) = code.exprs.get(first.at()..last.at()) else {
            return;
        };
        if self.casts.is_empty() || !self.view.spend(exprs.len()) {
            return;
        }
        for expr in exprs {
            if let Some(name) = assigned(code, expr)
                && let Some((number, _)) = self.local(name)
            {
                self.forget(Some(&(Rc::new([Step::Local(number)]) as Stable)));
            }
        }
    }

    /// A captured write can recur whenever the lambda runs, invalidating later smart casts.
    fn share_assigned(&mut self, body: ExprId) {
        let code = self.code;
        let Some(Expr::Block(parts)) = code.exprs.get(body.at()) else {
            return;
        };
        let Some(Expr::Repeats(first)) = parts.first().and_then(|part| code.exprs.get(part.at()))
        else {
            return;
        };
        let exprs = code.exprs.get(first.at()..body.at()).unwrap_or_default();
        if !self.view.spend(exprs.len()) {
            return;
        }
        for name in exprs.iter().filter_map(|expr| assigned(code, expr)) {
            let Some((number, _)) = self.local(name) else {
                continue;
            };
            self.forget(Some(&(Rc::new([Step::Local(number)]) as Stable)));
            if let Some(Local::Variable { is_shared, .. }) = self.locals.get_mut(number as usize) {
                *is_shared = true;
            }
        }
    }

    /// A lambda may run after later assignments invalidate captured smart casts.
    fn doubt_assigned(&mut self, lambda: ExprId) {
        let code = self.code;
        let is_changing = |cast: &&Cast| match cast.of.first() {
            Some(Step::Local(number)) => matches!(
                self.locals.get(*number as usize),
                Some(Local::Variable {
                    is_fixed: false,
                    ..
                })
            ),
            _ => false,
        };
        if !self.view.spend(self.casts.len()) {
            return;
        }
        let mut casts = self.casts.iter().filter(is_changing).peekable();
        if casts.peek().is_none() {
            return;
        }
        let later = lambda.at() + 1..(self.root.at() + 1).max(lambda.at() + 1);
        let later = code.exprs.get(later).unwrap_or_default();
        if !self.view.spend(later.len()) {
            return;
        }
        let names = later.iter().filter_map(|expr| assigned(code, expr));
        let names = names.collect::<FxHashSet<_>>();
        let doubtful = casts.filter(|cast| match cast.of.first() {
            Some(Step::Local(number)) => match &self.locals[*number as usize] {
                Local::Variable { name, .. } => names.contains(name),
                Local::Function { .. } => false,
            },
            _ => false,
        });
        let doubtful = doubtful.map(|cast| {
            let ty = cast.ty.as_ref().map(|_| Ty::Unknown);
            (cast.of.clone(), ty)
        });
        for (of, ty) in doubtful.collect::<Vec<_>>() {
            self.casts.push(Cast {
                of,
                ty,
                null: Null::Unknown,
            });
        }
    }

    fn this(&mut self, label: Option<Ident>) -> Value {
        let Some(label) = label else {
            return match self.levels.last() {
                Some(level) if !level.is_possible || level.proto.is_some() => {
                    self.this_at(self.levels.len() - 1)
                }
                _ => Value::default(),
            };
        };
        let labels = self.levels.iter();
        let mut labels = labels.map(|level| level.label == Some(label.name));
        let Some(level) = labels.rposition(|is_same| is_same) else {
            self.not_found(label, true);
            return Value::default();
        };
        let link = match self.levels[level].class {
            Some(class) => self.view.link_to(class),
            None => Link::Nothing,
        };
        self.say(label.span, link);
        self.this_at(level)
    }

    pub(super) fn this_at(&self, level: usize) -> Value {
        let stable = Some(Rc::new([Step::This(level as u32)]) as Stable);
        let level = &self.levels[level];
        self.narrowed(level.ty.clone(), level.null, stable)
    }

    pub(super) fn class_level(&self) -> Option<Key> {
        self.levels.iter().rev().find_map(|level| level.class)
    }

    fn super_type(&mut self, written: Option<Ty>, label: Option<Ident>) -> Ty {
        if let Some(written) = written {
            return written;
        }
        let mut class = self.class_level();
        if let Some(label) = label {
            let mut levels = self.levels.iter().rev();
            let named =
                levels.find(|level| level.class.is_some() && level.label == Some(label.name));
            class = named.and_then(|level| level.class);
            let mut span = Link::Open;
            if let Some(class) = class {
                span = self.view.link_to(class);
            } else if !self.view.is_kotlin()
                && let Meaning::Class(found) = self.view.find_type(self.place, label.name)
            {
                // `Interface.super.method()`.
                span = self.view.link_to(found);
                self.say(label.span, span);
                return Ty::Class(found, Args::NONE);
            }
            self.say(label.span, span);
        }
        let types = class.and_then(|class| self.view.header(class)?.1);
        match types {
            Some(types) => {
                // Unqualified Java `super` excludes interfaces.
                let is_super = |ty: &&Ty| match ty {
                    Ty::Class(class, _) if !self.view.is_kotlin() => {
                        let info = self.view.info(*class);
                        !info.is_some_and(|info| info.kind == ClassKind::Interface)
                    }
                    _ => true,
                };
                let supers = types.supers.iter().filter(is_super);
                let supers = supers.cloned().collect::<Vec<_>>();
                match supers.is_empty() {
                    true => Ty::Class(self.view.known.object, Args::NONE),
                    false => Ty::all(supers),
                }
            }
            None => Ty::Unknown,
        }
    }

    fn new_object(&mut self, new: &New) -> Ty {
        let written = self.new_type(new);
        match new.class {
            Some(class) => {
                self.class(class);
                Ty::Class(self.view.keys.classes[class.at()], Args::NONE)
            }
            None => written,
        }
    }

    /// Resolve an annotation in its owner's scope and its arguments against the annotation type.
    pub(crate) fn annotation(&mut self, annotation: &Annotation) {
        let mut classes = Vec::new();
        let mut owner = annotation.owner;
        loop {
            match owner {
                Owner::File => break,
                Owner::Class(class) => {
                    classes.push(class);
                    owner = self.facts.classes[class.at()].owner;
                }
                Owner::Member(member) => owner = self.facts.members[member.at()].owner,
            }
        }
        // Reuse the enclosing class scopes for adjacent annotations.
        if classes != self.around {
            self.levels.clear();
            for class in classes.iter().rev() {
                self.push_class(*class);
            }
            self.around = classes;
        }
        self.go_to(Place::of(annotation.owner));
        let ty = self.ty(annotation.ty);
        let calling = self.calling(Ident::default(), &[], &annotation.arguments, false);
        self.annotate(&ty, &calling);
        self.view.cache.mend();
    }

    pub(super) fn code(&self) -> &'c Code {
        self.code
    }
}

fn assigned(code: &Code, expr: &Expr) -> Option<Name> {
    match expr {
        Expr::Assign { left, .. } => match code.exprs.get(left.at())? {
            Expr::Name(name) => Some(name.name),
            _ => None,
        },
        _ => None,
    }
}

/// Whether one of the entries is always taken.
fn is_complete(when: &When, is_kotlin: bool) -> bool {
    when.entries.iter().any(|entry| {
        let mut conditions = entry.conditions.iter();
        entry.conditions.is_empty()
            // Java wants an entry for every value if there are patterns.
            || !is_kotlin && conditions.any(|one| matches!(one, Condition::Matches { .. }))
    })
}

fn number(one: Option<Primitive>, other: Option<Primitive>) -> Ty {
    let rank = |primitive: Primitive| match primitive {
        Primitive::Double => 3,
        Primitive::Float => 2,
        Primitive::Long => 1,
        _ => 0,
    };
    match (one, other) {
        (Some(Primitive::Boolean), Some(Primitive::Boolean)) => Ty::Primitive(Primitive::Boolean),
        (Some(one), Some(other)) => match rank(one).max(rank(other)) {
            3 => Ty::Primitive(Primitive::Double),
            2 => Ty::Primitive(Primitive::Float),
            1 => Ty::Primitive(Primitive::Long),
            _ => Ty::Primitive(Primitive::Int),
        },
        _ => Ty::Unknown,
    }
}
