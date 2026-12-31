//! Resolves Nim expression references and infers types from arguments and expected results.

use std::sync::Arc;

use frigg_scip::{Name, SymbolKind};
use frigg_syntax::Node;
use rustc_hash::FxHashMap;

use crate::code::{UNKNOWN, as_routine};
use crate::engine::{
    Again, Binding, Candidates, DeclRef, Engine, FieldRef, Mention, basic_type, only_type,
};
use crate::facts::{Injection, Pointer, RoutineKind, name_of};
use crate::lower::{list, literal, number};
use crate::overloads::{Argument, Chosen, Fit, Selection, cost, places, wanted};
use crate::project::{Answer, Question, Reach};
use crate::syntax::{Kind, NodeExt, normalized};
use crate::types::{
    Basic, Decl, Id, MAX_PARTS, Meaning, Nominal, Part, RoutineDecl, Signature, Ty,
};

/// Standard library macros assumed to preserve argument bindings.
const PLAIN_MACROS: &[&str] = &[
    "%*",
    "capture",
    "check",
    "collect",
    "dump",
    "dumptostring",
    "expect",
    "require",
];

/// Test block names shared by `unittest` and compatible packages.
const TEST_WORDS: &[&str] = &["suite", "test", "setup", "teardown"];

/// Cap deferred overload signatures when passing a routine as a value.
const MAX_ROUTINES: usize = 16;

struct Given<'t> {
    node: Node<'t>,
    /// `name = value`, or `name: value` for a field.
    name: Option<Node<'t>>,
    is_field: bool,
    is_block: bool,
    ty: Ty,
    is_read: bool,
    /// Value-only arguments, e.g. in `getAst(template(value))`, cannot introduce names.
    is_value: bool,
    /// A template declares this argument as a name.
    is_declared: bool,
    /// Some injected names are out of scope for this argument.
    is_blind: bool,
}

struct Callee<'t, 'p> {
    /// Absent for keyword operators without an identifier.
    node: Option<Node<'t>>,
    candidates: Candidates<'p>,
    /// The types in `name[types](...)`.
    explicit: Vec<Ty>,
    /// Dot syntax supplies the first argument.
    has_receiver: bool,
}

/// Resolution of a name in value position.
enum Pick<'p> {
    One(DeclRef<'p>),
    /// Candidate types pending an expected type.
    Choice(Vec<Ty>),
    Unclear,
}

impl<'t> Given<'t> {
    fn new(node: Node<'t>) -> Self {
        Self {
            node,
            name: None,
            is_field: false,
            is_block: false,
            ty: Ty::Unknown,
            is_read: false,
            is_value: false,
            is_declared: false,
            is_blind: false,
        }
    }

    fn read(node: Node<'t>, ty: Ty) -> Self {
        Self {
            ty,
            is_read: true,
            ..Self::new(node)
        }
    }

    fn is_name(&self) -> bool {
        self.node.is_name() && !self.is_value
    }
}

fn is_name_like(node: Node<'_>) -> bool {
    node.is_name() || node.k() == Kind::Operator
}

/// Command-style call without parentheses.
fn is_bare(node: Node<'_>) -> bool {
    let list = node.parent().filter(|parent| parent.k() == Kind::Arguments);
    list.and_then(|list| list.children().next())
        .is_some_and(|first| first.is_named())
}

/// `name do: ...`, but not `name() do: ...` or a call with ordinary arguments.
fn do_call(call: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    if call.k() != Kind::Call {
        return None;
    }
    let list = call.part(Kind::Arguments)?;
    if list.children().next()?.k() != Kind::Do {
        return None;
    }
    Some((call.field("function")?, list))
}

fn is_untyped(ty: &Ty) -> bool {
    matches!(
        wanted(ty),
        Ty::Basic {
            kind: Basic::Untyped,
            ..
        }
    )
}

fn boolean() -> Ty {
    Ty::basic(Basic::Bool)
}

impl<'p> Engine<'_, 'p> {
    /// Infer the expression type, deferring ambiguous enum values and overloads
    /// until the expected type is available.
    pub(crate) fn expr(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let is_loop = std::mem::take(&mut self.is_loop);
        self.was_iterator = false;
        let budget = self.budget();
        let ty = budget.deeper(|| self.read_expr(node, expected, is_loop));
        self.is_cut |= ty.is_none();
        ty.filter(Ty::is_small).unwrap_or(Ty::Unknown)
    }

    /// Finalize deferred references with the available type context.
    pub(crate) fn value(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let ty = self.expr(node, expected);
        self.settle(node, ty, expected)
    }

    fn read_expr(&mut self, node: Node<'_>, expected: &Ty, is_loop: bool) -> Ty {
        match node.k() {
            Kind::Source | Kind::Statements | Kind::Parenthesized => {
                return self.statements(node, expected);
            }
            Kind::Identifier | Kind::Quoted => return self.name(node, expected),
            Kind::Nil => return Ty::Nil,
            Kind::Dot | Kind::DotGeneric => return self.dot(node, None, expected, is_loop),
            Kind::Call => return self.call(node, expected, is_loop),
            Kind::CodedString => return self.coded_string(node),
            Kind::Bracket => return self.index(node, &mut None),
            Kind::Curly => return self.curly_index(node),
            Kind::Infix => return self.infix(node, expected, is_loop),
            Kind::Prefix => return self.prefix(node, expected),
            Kind::Tuple => return self.tuple(node, expected),
            Kind::Array => return self.array(node, expected),
            Kind::CurlySet => return self.curly(node, expected),
            Kind::Cast => {
                let ty = node.field("type").map(|ty| self.type_of(ty));
                node.field("value")
                    .into_iter()
                    .for_each(|value| _ = self.value(value, UNKNOWN));
                return ty.unwrap_or(Ty::Unknown);
            }
            Kind::TypeOf => {
                let inner = node.parts().next().map(|inner| self.value(inner, UNKNOWN));
                return Ty::Typedesc(inner.unwrap_or(Ty::Unknown).of_variable().into());
            }
            Kind::ProcValue | Kind::FuncValue | Kind::IteratorValue
                if node.field("body").is_none() =>
            {
                return Ty::Typedesc(self.type_of(node).into());
            }
            Kind::ProcValue | Kind::FuncValue | Kind::IteratorValue | Kind::Do => {
                return self.lambda(node, expected);
            }
            Kind::RefType
            | Kind::PointerType
            | Kind::VarType
            | Kind::ProcType
            | Kind::IteratorType
            | Kind::TupleType
            | Kind::Distinct
            | Kind::ObjectType
            | Kind::EnumType
            | Kind::TypeExpression => return Ty::Typedesc(self.type_of(node).into()),
            Kind::If | Kind::Case | Kind::Try => return self.choice(node, expected).no_var(),
            Kind::When => return self.when(node, expected),
            Kind::Block => return self.block(node, expected).no_var(),
            Kind::Let | Kind::Var | Kind::Const => self.section(node, node.k()),
            Kind::TypeSection => self.type_section(node),
            Kind::Using => {
                for variable in node.descendants().filter(|part| part.k() == Kind::Variable) {
                    let ty = variable.field("type").map(|ty| self.type_of(ty));
                    let names = variable
                        .part(Kind::Symbols)
                        .into_iter()
                        .flat_map(NodeExt::parts);
                    for name in names.filter_map(|symbol| symbol.field("name")) {
                        let ty = ty.clone().unwrap_or(Ty::Unknown);
                        self.scoped(|engine| {
                            engine.declare_local(name, SymbolKind::Parameter, ty, false);
                        });
                    }
                }
            }
            Kind::While => self.repeat(node),
            Kind::For => self.go_through(node),
            Kind::Static | Kind::Defer => self.repeat(node),
            Kind::Return => {
                let result = self
                    .frames
                    .last()
                    .map_or(Ty::Unknown, |frame| frame.result.clone());
                node.parts()
                    .next()
                    .into_iter()
                    .for_each(|part| _ = self.value(part, &result));
            }
            Kind::Import | Kind::ImportFrom | Kind::Include => self.import(node),
            Kind::Export => self.export(node),
            Kind::Break => self.end_of_block(node),
            Kind::Bind => self.mentions_only(node),
            Kind::Mixin => {
                self.mentions_only(node);
                // Instantiation can change the binding.
                let names = node.parts().flat_map(list).filter(|name| name.is_name());
                let names = names.map(|name| self.name_in(name)).collect::<Vec<_>>();
                self.hide(&names);
            }
            Kind::PragmaStatement => {
                node.part(Kind::Pragmas)
                    .into_iter()
                    .for_each(|list| self.pragmas(list));
                node.field("body")
                    .into_iter()
                    .for_each(|body| _ = self.value(body, UNKNOWN));
            }
            Kind::PragmaExpression => {
                let ty = node.parts().next().map(|inner| self.expr(inner, expected));
                node.part(Kind::Pragmas)
                    .into_iter()
                    .for_each(|list| self.pragmas(list));
                return ty.unwrap_or(Ty::Unknown);
            }
            Kind::Assignment => self.assignment(node),
            Kind::Colon | Kind::Equal => {
                let right = node.field("right");
                return right.map_or(Ty::Unknown, |right| self.value(right, UNKNOWN));
            }
            Kind::Concept => self.concept(node),
            // Do not infer bindings from parser recovery nodes.
            Kind::Error => return Ty::Unknown,
            _ => {
                if let Some(ty) = self.literal(node) {
                    return ty;
                }
                if let Some(kind) = as_routine(node) {
                    return self.routine(node, kind);
                }
                // User-defined literals such as `12'big` can reference a routine.
                self.inside(node);
                return Ty::Unknown;
            }
        }
        Ty::Void
    }

    pub(crate) fn name_in(&self, node: Node<'_>) -> Name {
        let _ = self.budget().spend(node.byte_range().len() / 16);
        name_of(node.text(self.text))
    }

    fn literal_name(&self, node: Node<'_>) -> Option<(&'static str, bool)> {
        let is_number = matches!(node.k(), Kind::Integer | Kind::Float);
        let is_counted = !is_number || self.budget().spend(node.byte_range().len() / 4);
        is_counted.then(|| literal(node, self.text)).flatten()
    }

    fn literal(&self, node: Node<'_>) -> Option<Ty> {
        let (name, has_suffix) = self.literal_name(node)?;
        Some(match name {
            "int" if !has_suffix => match number(node.text(self.text)) {
                Some(number) => Ty::Number(number),
                None => Ty::Unknown,
            },
            "float" if !has_suffix => Ty::FloatLiteral,
            name => Ty::basic(Basic::from_name(name)?),
        })
    }

    // ---- names ----

    pub(crate) fn refer(&mut self, node: Node<'_>, decl: &Decl) {
        self.mention(
            node,
            match decl.is_library {
                true => Mention::Outside,
                false => Mention::Refer(decl.id),
            },
        );
    }

    fn mention_open(&mut self, node: Node<'_>, candidates: &Candidates<'p>) {
        let is_ours = |(_, decl): &(u32, DeclRef<'p>)| !decl.is_library;
        self.mention(
            node,
            match candidates.all.is_empty() {
                true if candidates.exists => Mention::Open,
                true => Mention::Nowhere,
                false if candidates.all.iter().any(is_ours) => Mention::Open,
                false => Mention::Outside,
            },
        );
    }

    /// Link an overload set only when it has a unique target.
    pub(crate) fn mention_any(&mut self, node: Node<'_>, candidates: &Candidates<'p>) {
        match (&candidates.implicit, candidates.all.as_slice()) {
            (Some((_, mention)), _) => self.mention(node, *mention),
            (None, [(_, decl)]) if !candidates.is_maybe(decl) => self.refer(node, decl),
            _ => self.mention_open(node, candidates),
        }
    }

    fn name(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let written = node.text(self.text);
        if matches!(written, "true" | "false") {
            self.mention(node, Mention::Outside);
            return boolean();
        }
        let name = self.name_in(node);
        if self.placeholder(node) {
            if self.is_dirty {
                self.capture_locals(node);
            }
            return match self.candidates(name, false).all.first() {
                Some((_, decl)) => self.value_type(decl),
                None => Ty::Unknown,
            };
        }
        let candidates = self.candidates(name, false);
        let ty = self.meaning(node, name, &candidates, expected);
        // The reference is to the compile-time node, but generated code sees
        // the expression it represents. Its type is not necessarily NimNode.
        if let Some(node_type) = self.quote_node
            && node.k() == Kind::Quoted
            && matches!(ty.plain(), Ty::Named { id, .. } if *id == node_type)
            && node.parts().count() == 1
        {
            return self
                .splice_object(&candidates)
                .map_or(Ty::Unknown, |(_, ty)| ty);
        }
        ty
    }

    fn meaning(
        &mut self,
        node: Node<'_>,
        name: Name,
        candidates: &Candidates<'p>,
        expected: &Ty,
    ) -> Ty {
        if let Some((ty, mention)) = &candidates.implicit {
            self.mention(node, *mention);
            return ty.clone();
        }
        match self.pick(name, candidates, expected) {
            Pick::One(decl) => {
                self.refer(node, &decl);
                self.hide_injected(&decl);
                self.type_of_decl(&decl)
            }
            Pick::Choice(types) => {
                self.hide_all(candidates, &mut []);
                Ty::Choice(types.into())
            }
            Pick::Unclear => {
                self.hide_all(candidates, &mut []);
                self.mention_open(node, candidates);
                match candidates.is_outside() && self.macros == 0 {
                    true => Ty::Outside(None),
                    false => Ty::Unknown,
                }
            }
        }
    }

    fn pick(&self, name: Name, candidates: &Candidates<'p>, expected: &Ty) -> Pick<'p> {
        let all = &candidates.all;
        let Some((depth, first)) = all.first() else {
            return Pick::Unclear;
        };
        if self.can_be_replaced(first, candidates) {
            return Pick::Unclear;
        }
        let inner = all.iter().take_while(|(other, _)| other == depth);
        let is_mixed = inner.clone().any(|(_, decl)| !decl.is_overloadable());
        if is_mixed {
            return match inner.count() {
                1 if !candidates.is_maybe(first) => Pick::One(first.clone()),
                _ => Pick::Unclear,
            };
        }
        let is_value = |decl: &DeclRef<'p>| matches!(decl.meaning, Meaning::EnumValue { .. });
        if let Some((id, ..)) = self.enum_value(expected, name)
            && let Some((_, decl)) = all.iter().find(|(_, decl)| decl.id == id)
        {
            return Pick::One(decl.clone());
        }
        // A zero-argument overload in an outer scope may also match.
        if candidates.is_behind || all.iter().any(|(_, decl)| !decl.is_overloadable()) {
            return Pick::Unclear;
        }
        if inner.clone().any(|(_, decl)| is_value(decl)) {
            if !inner.clone().all(|(_, decl)| is_value(decl)) {
                return Pick::Unclear;
            }
            let is_pure = |decl: &DeclRef<'p>| {
                matches!(decl.meaning, Meaning::EnumValue { is_pure: true, .. })
            };
            let values = all
                .iter()
                .map(|(_, decl)| decl)
                .filter(|decl| is_value(decl));
            // Pure enum values are a last resort for unqualified names.
            let has_plain = values.clone().any(|decl| !is_pure(decl));
            let values = values
                .filter(|decl| !has_plain || !is_pure(decl))
                .collect::<Vec<_>>();
            if values.iter().any(|decl| candidates.is_maybe(decl)) {
                return Pick::Unclear;
            }
            if let [only] = values.as_slice() {
                return Pick::One((*only).clone());
            }
            let types = values.iter().filter_map(|decl| match &decl.meaning {
                Meaning::EnumValue { ty, .. } => Some(ty.clone()),
                _ => None,
            });
            return Pick::Choice(types.collect());
        }
        let routines = all
            .iter()
            .map(|(_, decl)| decl)
            .filter(|decl| decl.routine().is_some());
        let routines = routines.collect::<Vec<_>>();
        if let [only] = routines.as_slice() {
            return Pick::One((*only).clone());
        }
        // Bare templates and macros can be implicit calls rather than routine values.
        if let Selection::One(chosen, true) = self.select(candidates, &[], &[], false)
            && let Some(routine) = chosen.decl.routine()
            && matches!(routine.kind, RoutineKind::Template | RoutineKind::Macro)
        {
            return Pick::One(chosen.decl);
        }
        if let Ty::Routine(_) = self.expanded(expected.plain()) {
            let fitting = routines.iter().filter(|decl| {
                decl.routine()
                    .is_some_and(|routine| self.is_type(expected, &self.signature(routine)))
            });
            return match fitting.collect::<Vec<_>>().as_slice() {
                [only] => Pick::One((**only).clone()),
                _ => Pick::Unclear,
            };
        }
        // The receiving parameter may disambiguate the overload later.
        let types = routines
            .iter()
            .take(MAX_ROUTINES)
            .filter_map(|decl| decl.routine());
        Pick::Choice(types.map(|routine| self.signature(routine)).collect())
    }

    fn type_of_decl(&self, decl: &DeclRef<'p>) -> Ty {
        match &decl.meaning {
            Meaning::Value { .. } => self.value_type(decl),
            Meaning::EnumValue { ty, .. } => ty.clone(),
            Meaning::Generic => Ty::Typedesc(Ty::Unknown.into()),
            Meaning::Type(_) => Ty::Typedesc(type_from(decl, Vec::new()).into()),
            Meaning::Routine(routine) => {
                let is_called = matches!(routine.kind, RoutineKind::Template | RoutineKind::Macro)
                    && routine.parameters.is_empty();
                match (is_called, &routine.result) {
                    (true, Ty::Unknown) => self.found_type(decl.id).clone(),
                    (true, result) => result.clone(),
                    _ => self.signature(routine).with(&[], self.budget()),
                }
            }
        }
    }

    fn signature(&self, routine: &RoutineDecl) -> Ty {
        let count = routine.parameters.len();
        if count > MAX_PARTS || !self.budget().spend(4 * count) {
            return Ty::Unknown;
        }
        let parameters = routine
            .parameters
            .iter()
            .map(|parameter| parameter.ty.clone());
        Ty::Routine(Arc::new(Signature {
            parameters: parameters.collect(),
            result: routine.result.clone(),
            is_iterator: routine.kind == RoutineKind::Iterator,
        }))
    }

    /// Use the expected type to disambiguate a deferred reference.
    fn settle(&mut self, node: Node<'_>, given: Ty, expected: &Ty) -> Ty {
        let Ty::Choice(_) = &given else {
            return given;
        };
        let mut node = node;
        while node.k() == Kind::Parenthesized
            && let Some(inner) = node.parts().last()
        {
            node = inner;
        }
        if !node.is_name() || self.is_unclear(expected) {
            return Ty::Unknown;
        }
        let name = self.name_in(node);
        let candidates = self.candidates(name, false);
        match self.pick(name, &candidates, expected) {
            Pick::One(decl) => {
                self.refer(node, &decl);
                self.type_of_decl(&decl)
            }
            _ => Ty::Unknown,
        }
    }

    // ---- calls ----

    fn arguments<'t>(&self, list: Option<Node<'t>>) -> Vec<Given<'t>> {
        let Some(list) = list else {
            return Vec::new();
        };
        let mut parts = list.parts().collect::<Vec<_>>();
        // In `call a, b do:` the grammar attaches the block to `b`, not `call`.
        let is_command = list.children().next().is_some_and(|first| first.is_named());
        if is_command
            && let Some((function, inner)) = parts.last().copied().and_then(do_call)
            && let [block] = inner.parts().collect::<Vec<_>>().as_slice()
        {
            parts.pop();
            parts.extend([function, *block]);
        }
        let argument = |part: Node<'t>| match part.k() {
            Kind::Equal | Kind::Colon => Given {
                name: part.field("left"),
                is_field: part.k() == Kind::Colon,
                ..Given::new(part.field("right").unwrap_or(part))
            },
            Kind::Do => Given {
                is_block: true,
                ..match part
                    .field("body")
                    .filter(|_| part.field("parameters").is_none())
                {
                    Some(body) => Given::new(body),
                    None => Given::new(part),
                }
            },
            Kind::Statements
            | Kind::OfBranch
            | Kind::ElifBranch
            | Kind::ElseBranch
            | Kind::ExceptBranch
            | Kind::FinallyBranch => Given {
                is_block: true,
                ..Given::new(part)
            },
            _ => Given::new(part),
        };
        let mut given = parts.into_iter().map(argument).collect::<Vec<_>>();
        // In `do: before` followed by `do: after`, the grammar can attach the
        // remaining clauses to `before`. Peel only aligned siblings of a single
        // inline name or dot expression, leaving nested calls in their own block.
        while let Some(last) = given.last_mut()
            && last.node.k() == Kind::Statements
            && let Some(block) = last.node.parent().filter(|block| block.k() == Kind::Do)
            && !block.has_error()
            && let Some((function, inner)) = last.node.parts().next().and_then(do_call)
            && last.node.parts().nth(1).is_none()
            && (function.is_name() || function.k() == Kind::Dot)
            && function.end_position().row == block.start_position().row
            && inner.parts().all(|next| {
                next.k() == Kind::Do
                    && next.start_position().column == block.start_position().column
            })
        {
            last.node = function;
            last.is_value = true;
            given.extend(inner.parts().map(argument));
        }
        given
    }

    fn call(&mut self, node: Node<'_>, expected: &Ty, is_loop: bool) -> Ty {
        let Some(function) = node.field("function") else {
            self.inside(node);
            return Ty::Unknown;
        };
        let list = node.part(Kind::Arguments);
        if let Some(list) = list
            && list.start_byte() == function.end_byte()
            && list.text(self.text).starts_with('-')
        {
            return self.difference(function, list);
        }
        let given = self.arguments(list);
        self.call_with(function, given, expected, is_loop)
    }

    fn call_with(
        &mut self,
        function: Node<'_>,
        given: Vec<Given<'_>>,
        expected: &Ty,
        is_loop: bool,
    ) -> Ty {
        match function.k() {
            Kind::Identifier | Kind::Quoted => {
                self.call_named(function, Vec::new(), given, expected, is_loop)
            }
            Kind::Dot => self.dot(function, Some(given), expected, is_loop),
            Kind::Bracket => {
                let types = function.field("right").into_iter().flat_map(NodeExt::parts);
                match function.field("left") {
                    Some(left) if left.is_name() && !self.is_value(left) => {
                        let explicit = types.map(|ty| self.type_of(ty)).collect();
                        self.call_named(left, explicit, given, expected, is_loop)
                    }
                    Some(left) if left.k() == Kind::Dot => {
                        self.dot_with_types(left, function, given, expected, is_loop)
                    }
                    _ => {
                        let ty = self.value(function, UNKNOWN);
                        self.call_value(&ty, given)
                    }
                }
            }
            _ => {
                let ty = self.value(function, UNKNOWN);
                self.call_value(&ty, given)
            }
        }
    }

    /// `getAst(template(value))` builds syntax without injecting declarations into this scope.
    fn written_call(&mut self, node: Node<'_>) -> Ty {
        let Some(function) = node.field("function").filter(|_| node.k() == Kind::Call) else {
            return self.value(node, UNKNOWN);
        };
        let mut given = self.arguments(node.part(Kind::Arguments));
        for argument in given.iter_mut().filter(|argument| !argument.is_block) {
            argument.ty = self.value(argument.node, UNKNOWN);
            (argument.is_read, argument.is_value) = (true, true);
        }
        self.call_with(function, given, UNKNOWN, false)
    }

    /// Recover subtraction when the grammar parses `last-1 == b` as `last(-1 == b)`.
    fn difference(&mut self, value: Node<'_>, list: Node<'_>) -> Ty {
        let mut parts = list.parts();
        let mut left = parts.next();
        let ty = self.value(value, UNKNOWN);
        let number = left.and_then(|node| Some((node, self.literal(node)?)));
        let ty = match (ty.plain(), number) {
            (Ty::Number(number), Some((_, Ty::Number(other)))) => {
                number.checked_add(other).map_or(Ty::Unknown, Ty::Number)
            }
            (_, Some((node, other))) => {
                let other = match other {
                    // The number without the sign can be too large for `int`.
                    Ty::Number(number) if number == i64::from(i32::MIN) => Ty::basic(Basic::Int64),
                    Ty::Number(number) => Ty::Number(-number),
                    ty => ty,
                };
                let callee = Callee {
                    node: None,
                    candidates: self.candidates(name_of("-"), true),
                    explicit: Vec::new(),
                    has_receiver: true,
                };
                let given = vec![Given::read(value, ty), Given::read(node, other)];
                self.invoke(callee, given, UNKNOWN, false)
            }
            _ => Ty::Unknown,
        };
        while let Some(node) = left.filter(|node| node.k() == Kind::Infix) {
            if let Some(sign) = node.field("operator") {
                let candidates = self.candidates(self.name_in(sign), true);
                self.mention_open(sign, &candidates);
            }
            if let Some(right) = node.field("right") {
                self.value(right, UNKNOWN);
            }
            left = node.field("left");
        }
        parts.for_each(|part| _ = self.value(part, UNKNOWN));
        ty
    }

    fn is_value(&mut self, node: Node<'_>) -> bool {
        let candidates = self.candidates(self.name_in(node), false);
        let first = candidates.all.first();
        candidates.implicit.is_some()
            || first.is_some_and(|(_, decl)| matches!(decl.meaning, Meaning::Value { .. }))
    }

    /// `a.b[T](c)`, where `b` can be a routine or a field.
    fn dot_with_types(
        &mut self,
        dot: Node<'_>,
        function: Node<'_>,
        given: Vec<Given<'_>>,
        expected: &Ty,
        is_loop: bool,
    ) -> Ty {
        let types = function.field("right").into_iter().flat_map(NodeExt::parts);
        let ty = self.quietly(|engine| engine.expr(dot, UNKNOWN));
        if !matches!(ty, Ty::Unknown | Ty::Routine(_) | Ty::Typedesc(_)) {
            let ty = self.value(function, UNKNOWN);
            return self.call_value(&ty, given);
        }
        let explicit = types.map(|ty| self.type_of(ty)).collect::<Vec<_>>();
        self.dot_call(dot, explicit, Some(given), expected, is_loop)
    }

    /// Infer types without emitting references.
    fn quietly<T>(&mut self, inner: impl FnOnce(&mut Self) -> T) -> T {
        let around = std::mem::replace(&mut self.is_silent, true);
        let result = self.scoped(inner);
        self.is_silent = around;
        result
    }

    fn call_named(
        &mut self,
        node: Node<'_>,
        explicit: Vec<Ty>,
        given: Vec<Given<'_>>,
        expected: &Ty,
        is_loop: bool,
    ) -> Ty {
        if self.placeholder(node) {
            return self.call_value(UNKNOWN, given);
        }
        let candidates = self.candidates(self.name_in(node), true);
        if let ("await", [argument]) = (node.text(self.text), given.as_slice())
            && candidates.all.iter().all(|(_, decl)| decl.is_library)
        {
            // Standard library `await` variants all unwrap the future's first type argument.
            self.mention(node, Mention::Outside);
            let ty = self.value(argument.node, UNKNOWN);
            return match self.expanded(ty.plain()) {
                Ty::Named { arguments, .. } => arguments.first().cloned().unwrap_or(Ty::Unknown),
                _ => Ty::Unknown,
            };
        }
        let callee = Callee {
            node: Some(node),
            candidates,
            explicit,
            has_receiver: false,
        };
        self.invoke(callee, given, expected, is_loop)
    }

    fn call_value(&mut self, ty: &Ty, given: Vec<Given<'_>>) -> Ty {
        let signature = match self.expanded(ty.plain()) {
            Ty::Routine(signature) => Some(signature),
            _ => None,
        };
        for (position, argument) in given
            .into_iter()
            .enumerate()
            .filter(|(_, given)| !given.is_read)
        {
            let parameters = signature.as_ref().map(|signature| &signature.parameters);
            let expected = parameters.and_then(|parameters| parameters.get(position));
            self.read_plain(&argument, expected.unwrap_or(UNKNOWN));
        }
        self.was_iterator = signature
            .as_ref()
            .is_some_and(|signature| signature.is_iterator);
        signature.map_or(Ty::Unknown, |signature| signature.result.clone())
    }

    fn read_plain(&mut self, given: &Given<'_>, expected: &Ty) -> Ty {
        let expected = expected.plain().clone();
        match given.is_block {
            true => self.block_code(given.node, &expected, Vec::new(), true),
            false => self.value(given.node, &expected),
        }
    }

    /// Preserve module declarations from a trailing block. If a template could
    /// inline it at the call site, local declarations may shadow later references.
    fn block_code(
        &mut self,
        node: Node<'_>,
        expected: &Ty,
        names: Vec<(Name, Ty, Mention)>,
        can_be_open: bool,
    ) -> Ty {
        let around = std::mem::take(&mut self.found_items);
        let lent = std::mem::take(&mut self.lent);
        self.open_scope();
        // Bind temporary names here, not in the caller. Blind arguments can
        // still override them with an open binding below.
        if self.budget().spend(8 * lent.len()) {
            for decl in &lent {
                self.bind(decl.name, Binding::Decl(decl.clone()));
            }
        }
        for (name, ty, mention) in names {
            self.bind(name, Binding::Implicit(ty, mention));
        }
        // Only block declarations, not injected names, can escape this scope.
        self.open_scope();
        let ty = self.value(node, expected);
        let declared = self.close_scope();
        self.close_scope();
        self.lent = lent;
        if can_be_open {
            self.hide(&declared);
        }
        let found = std::mem::replace(&mut self.found_items, around);
        // Rebind module declarations through each enclosing block.
        if !self.budget().spend(16 * found.len()) {
            return ty;
        }
        for decl in found {
            self.bind(decl.name, Binding::Decl(DeclRef::Project(decl)));
            self.found_items.push(decl);
        }
        ty
    }

    /// Leave later references open rather than linking to possibly shadowed names.
    fn hide(&mut self, names: &[Name]) {
        for name in names {
            if !self.budget().spend(8) {
                return;
            }
            if !self.is_hidden(*name) && self.budget().spend(64) {
                self.bind(*name, Binding::Implicit(Ty::Unknown, Mention::Open));
            }
        }
    }

    fn mention_callee(&mut self, node: Option<Node<'_>>, mention: Mention) {
        node.into_iter()
            .for_each(|node| self.mention(node, mention));
    }

    fn invoke(
        &mut self,
        callee: Callee<'_, 'p>,
        given: Vec<Given<'_>>,
        expected: &Ty,
        is_loop: bool,
    ) -> Ty {
        let around = std::mem::take(&mut self.lent);
        let ty = self.choose(callee, given, expected, is_loop);
        self.lent = around;
        ty
    }

    fn choose(
        &mut self,
        callee: Callee<'_, 'p>,
        mut given: Vec<Given<'_>>,
        expected: &Ty,
        is_loop: bool,
    ) -> Ty {
        let Callee {
            node,
            candidates,
            explicit,
            has_receiver,
        } = callee;
        if let Some((ty, mention)) = &candidates.implicit
            && !has_receiver
        {
            self.mention_callee(node, *mention);
            return self.call_value(ty, given);
        }
        let depth = candidates.all.first().map(|(depth, _)| *depth);
        let inner = candidates
            .all
            .iter()
            .take_while(|(other, _)| Some(*other) == depth);
        let fixed = inner
            .map(|(_, decl)| decl)
            .find(|decl| !decl.is_overloadable());
        if let Some(decl) = fixed
            && !has_receiver
            && candidates.is_maybe(decl)
        {
            self.hide_all(&candidates, &mut given);
            self.mention_callee(node, Mention::Open);
            return self.call_value(UNKNOWN, given);
        }
        let is_type = |decl: &Decl| match &decl.meaning {
            Meaning::Value { ty, .. } => matches!(ty, Ty::Typedesc(_)),
            meaning => *meaning == Meaning::Generic,
        };
        if let Some(decl) = fixed
            && is_type(decl)
            && let Some(node) = node
        {
            // A conversion to a type parameter.
            self.refer(node, decl);
            self.call_value(UNKNOWN, given);
            return Ty::Unknown;
        }
        if let Some(decl) = fixed
            && !has_receiver
            && matches!(decl.meaning, Meaning::Value { .. })
        {
            let ty = self.value_type(decl);
            let is_routine = match self.expanded(ty.plain()) {
                Ty::Routine(_) => true,
                Ty::Basic {
                    kind: Basic::Proc | Basic::Iterator,
                    ..
                } => true,
                // Macro expansion may leave an outer routine as the callable binding.
                _ => {
                    let is_other = |(_, decl): &(u32, DeclRef<'p>)| decl.routine().is_some();
                    self.is_unclear(&ty)
                        && self.macros == 0
                        && !node.is_some_and(|node| {
                            let all = self.candidates(self.name_in(node), true).all;
                            all.iter().any(is_other)
                        })
                }
            };
            match (node, is_routine) {
                (Some(node), true) => self.refer(node, decl),
                (Some(node), false) => self.mention(node, Mention::Open),
                (None, _) => {}
            }
            return self.call_value(&ty, given);
        }
        let ty = only_type(&candidates).cloned();
        if let Some(decl) = &ty
            && self.can_be_replaced(decl, &candidates)
        {
            self.mention_callee(node, Mention::Open);
            return self.call_value(UNKNOWN, given);
        }
        if let Some(decl) = &ty
            && (given.iter().any(|given| given.is_field)
                || candidates
                    .all
                    .iter()
                    .all(|(_, decl)| decl.routine().is_none()))
        {
            return self.construct(node, decl, explicit, given);
        }
        // `quote` is declared as a proc, but a single `do` block supplies its
        // first parameter, not the trailing optional interpolation operator.
        if let [block] = given.as_slice()
            && block.is_block
            && explicit.is_empty()
            && let [(_, decl)] = candidates.all.as_slice()
            && decl.is_library
            && decl.name == Name::of("quote")
            && candidates.maybe.is_empty()
            && !candidates.is_behind
            && let Some(parent) = block.node.parent()
            && parent.k() == Kind::Do
            && !parent.has_error()
            && let Some(routine) = decl.routine()
            && let Ty::Named { id, .. } = &routine.result
        {
            self.mention_callee(node, Mention::Outside);
            // Generated declarations stay inside the quote. As in a template,
            // dotted calls can acquire a rival at the instantiation site.
            let was = (self.again, self.quote_node);
            (self.again, self.quote_node) = (Again::Dotted, Some(*id));
            self.macros += 1;
            self.block_code(block.node, UNKNOWN, Vec::new(), false);
            self.macros -= 1;
            (self.again, self.quote_node) = was;
            self.was_iterator = false;
            return routine.result.clone();
        }
        let word = node.map_or("", |node| node.text(self.text));
        let is_test =
            TEST_WORDS.contains(&word) && candidates.all.iter().all(|(_, decl)| decl.is_library);
        if is_test
            && word == "setup"
            && let [code] = given.as_slice()
            && code.is_block
        {
            // `setup` declarations remain visible in subsequent tests.
            self.mention_callee(node, Mention::Outside);
            return self.value(code.node, UNKNOWN);
        }
        let (mut selection, arguments) =
            self.arrange(&candidates, &mut given, &explicit, is_loop, has_receiver);
        if node.is_some_and(|node| node.kind() == "[")
            && let Selection::One(chosen, certain) = &mut selection
            && !chosen.decl.is_library
        {
            *certain &= self.fits_bracket(chosen, &arguments);
        }
        self.find_words(&candidates, &selection, &given);
        if !matches!(selection, Selection::One(_, true)) {
            self.declare_all(&candidates, &arguments, &mut given);
        }
        let (mut chosen, is_certain) = match selection {
            Selection::One(chosen, is_certain) => (chosen, is_certain),
            Selection::Several(all) => {
                node.into_iter()
                    .for_each(|node| self.mention_open(node, &candidates));
                return self.read_unclear(&all, given, is_test);
            }
            Selection::None => {
                if let Some(decl) = ty.as_ref().filter(|_| given.len() == 1) {
                    return self.construct(node, decl, explicit, given);
                }
                node.into_iter()
                    .for_each(|node| self.mention_open(node, &candidates));
                let is_outside = candidates.is_outside()
                    && self.macros == 0
                    && given.iter().all(|given| !given.is_block);
                let mut types = given
                    .iter()
                    .map(|given| given.ty.clone())
                    .collect::<Vec<_>>();
                types.extend(explicit);
                let ty = self.read_unclear(&[], given, is_test);
                return if is_outside { self.outside(&types) } else { ty };
            }
        };
        match (node, is_certain) {
            (Some(node), true) => self.refer(node, &chosen.decl.clone()),
            (Some(node), false) => self.mention_open(node, &candidates),
            (None, _) => {}
        }
        let ty = self.read_arguments(node, &mut chosen, is_certain, &mut given, expected);
        self.hide_injected(&chosen.decl);
        self.was_iterator = chosen
            .decl
            .routine()
            .is_some_and(|routine| routine.kind == RoutineKind::Iterator);
        match is_certain {
            true => ty,
            false => Ty::Unknown,
        }
    }

    /// Defer untyped arguments until overload selection determines their context.
    fn arrange(
        &mut self,
        candidates: &Candidates<'p>,
        given: &mut [Given<'_>],
        explicit: &[Ty],
        is_loop: bool,
        has_receiver: bool,
    ) -> (Selection<'p>, Vec<Argument>) {
        let mut arguments = given.iter().map(|given| Argument {
            name: given.name.map(|name| self.name_in(name)),
            ty: given.ty.clone(),
            is_block: given.is_block,
            is_bare_literal: self.literal_name(given.node).is_some() && is_bare(given.node),
        });
        let mut arguments = arguments.by_ref().collect::<Vec<_>>();
        let routines = candidates.all.iter().filter_map(|(_, decl)| decl.routine());
        // Count untyped matches per argument. Keep just one parameter mapping
        // to bound memory across nested calls.
        let (mut taking, mut untyped, mut last) = (0, vec![0; arguments.len()], None);
        for routine in routines {
            if !self.budget().spend(cost(routine, &arguments)) {
                return (Selection::None, arguments);
            }
            if let Some(places) = places(routine, &arguments) {
                taking += 1;
                for (count, place) in untyped.iter_mut().zip(&places) {
                    *count += usize::from(is_untyped(&routine.parameters[*place].ty));
                }
                last = Some((routine, places));
            }
        }
        let only = last.filter(|_| taking == 1);
        for (number, argument) in given.iter_mut().enumerate() {
            if argument.is_read || argument.is_block {
                continue;
            }
            if let Some(ty) = self.outline_of(argument.node) {
                arguments[number].ty = ty;
                continue;
            }
            if untyped[number] > 0 && untyped[number] == taking {
                continue;
            }
            // A unique candidate supplies the expected parameter type.
            let expected = only.as_ref().map_or(Ty::Unknown, |(routine, places)| {
                let ty = &routine.parameters[places[number]].ty;
                wanted(ty).plain().with(&[], self.budget())
            });
            let node = argument.node;
            argument.ty = match untyped[number] {
                0 => {
                    argument.is_read = true;
                    self.expr(node, &expected)
                }
                _ => self.quietly(|engine| engine.expr(node, UNKNOWN)),
            };
            arguments[number].ty = argument.ty.clone();
        }
        let selection = match self.select(candidates, &arguments, explicit, is_loop) {
            Selection::One(chosen, true) => {
                // A requirement such as `read(x)` can be supplied by the eventual
                // type of `x`. A sole visible routine is not evidence that it fits.
                if self.in_concept
                    && (candidates.is_late
                        || candidates.maybe.contains(&chosen.decl.id)
                        || chosen.fits.contains(&Fit::Unknown)
                        || arguments.iter().any(|arg| arg.ty.is_unknown()))
                {
                    return (Selection::One(chosen, false), arguments);
                }
                // A sole overload may survive a mismatch. A union receiver must
                // actually fit in every instantiation, not just one of them.
                if has_receiver
                    && matches!(arguments.first().map(|arg| &arg.ty), Some(Ty::Or(_)))
                    && (chosen.fits[0] == Fit::Unknown || chosen.fits.contains(&Fit::No))
                {
                    return (Selection::One(chosen, false), arguments);
                }
                // A spliced receiver alone does not establish a dot call.
                // Require type evidence from another argument as well.
                if has_receiver
                    && self.quote_node.is_some()
                    && let Some(receiver) = given.first()
                    && receiver.node.k() == Kind::Quoted
                    && receiver.ty.is_unknown()
                    && !chosen.fits.contains(&Fit::Exact)
                {
                    return (Selection::One(chosen, false), arguments);
                }
                let has_rival =
                    self.has_rival(&chosen, candidates, &arguments, explicit, has_receiver);
                Selection::One(chosen, !has_rival)
            }
            selection => selection,
        };
        (selection, arguments)
    }

    /// Track possible macro-generated names for later references.
    fn find_words(
        &mut self,
        candidates: &Candidates<'p>,
        selection: &Selection<'p>,
        given: &[Given<'_>],
    ) {
        let kind = |decl: &DeclRef<'p>| decl.routine().map(|routine| routine.kind);
        let could_declare = match selection {
            Selection::One(chosen, true) => kind(&chosen.decl) == Some(RoutineKind::Macro),
            _ => {
                given.iter().any(|given| given.is_block)
                    || candidates
                        .all
                        .iter()
                        .any(|(_, decl)| decl.routine().is_some_and(RoutineDecl::is_meta))
            }
        };
        for argument in given
            .iter()
            .filter(|given| could_declare && given.is_name())
        {
            let name = self.name_in(argument.node);
            if self.candidates(name, false).is_outside() {
                self.words.insert(name);
            }
        }
    }

    fn outline_of(&self, node: Node<'_>) -> Option<Ty> {
        let count = match node.k() {
            Kind::Infix => {
                let sign = node.field("operator")?.text(self.text);
                let left = node.field("left").filter(|_| sign == "=>")?;
                match left.k() {
                    Kind::Tuple | Kind::Parenthesized => left.parts().count(),
                    _ => 1,
                }
            }
            _ => return None,
        };
        Some(Ty::Routine(Arc::new(Signature {
            parameters: vec![Ty::Unknown; count],
            result: Ty::Unknown,
            is_iterator: false,
        })))
    }

    fn read_unclear(&mut self, all: &[Chosen<'p>], given: Vec<Given<'_>>, is_test: bool) -> Ty {
        // A trailing block may belong to an unknown macro.
        let is_macro = !is_test && all.is_empty() && given.iter().any(|given| given.is_block);
        self.macros += u32::from(is_macro);
        let hidden = self.hidden(&given);
        for argument in given.iter().filter(|given| !given.is_read) {
            if argument.is_block || argument.is_blind || !self.lent.is_empty() {
                let names = self.hidden_from(argument, &hidden);
                let can_be_open =
                    argument.is_block && !is_test && (self.lent.is_empty() || argument.is_blind);
                self.block_code(argument.node, UNKNOWN, names, can_be_open);
            } else {
                self.read_plain(argument, UNKNOWN);
            }
        }
        self.macros -= u32::from(is_macro);
        self.was_iterator = false;
        let mut results = all.iter().map(|chosen| self.result(chosen));
        let first = results.next().unwrap_or(Ty::Unknown);
        match results.all(|other| other == first) {
            true => first,
            false => Ty::Unknown,
        }
    }

    fn read_arguments(
        &mut self,
        node: Option<Node<'_>>,
        chosen: &mut Chosen<'p>,
        is_certain: bool,
        given: &mut [Given<'_>],
        expected: &Ty,
    ) -> Ty {
        let decl = chosen.decl.clone();
        let Some(routine) = decl.routine() else {
            return Ty::Unknown;
        };
        let text = self.text;
        let word = node
            .map(|node| normalized(node.text(text)))
            .filter(|_| decl.is_library);
        let word = word.as_deref().unwrap_or("");
        let is_meta = matches!(routine.kind, RoutineKind::Template | RoutineKind::Macro);
        let mut fixed = None;
        if is_certain {
            if is_meta
                && let [pattern] = given
                && let Some(callee) = node
                && match (word, pattern.node.k()) {
                    ("fmt", Kind::CodedString) => {
                        pattern.node.byte_range().contains(&callee.start_byte())
                    }
                    ("&", Kind::String | Kind::RawString | Kind::LongString) => callee
                        .parent()
                        .is_some_and(|parent| parent.k() == Kind::Prefix),
                    _ => false,
                }
                && let Some(content) = pattern.node.part(Kind::StringContent)
            {
                self.interpolate(content);
            }
            if is_meta && self.has_template(given) {
                // A supplied template may turn any other argument into a binding.
                let names = given.iter_mut().filter(|given| given.is_name());
                names.for_each(|given| self.hide_given(given));
            } else if routine.kind == RoutineKind::Template && !decl.is_library && !decl.is_maybe {
                // Nested templates may hide the type argument during `declare_names`.
                fixed = self.fixed_for(routine, &chosen.places, given);
            }
            self.declare_names(chosen, routine, given);
        }
        let hidden = self.hidden(given);
        for number in 0..given.len() {
            let parameter = &routine.parameters[chosen.places[number]];
            let ty = wanted(&parameter.ty).with(&chosen.bound, self.budget());
            if let Some(name) = given[number].name {
                let mention = match (is_certain, decl.is_library) {
                    (_, true) => Mention::Outside,
                    (true, false) => Mention::Refer(parameter.id),
                    (false, false) => Mention::Open,
                };
                self.mention(name, mention);
            }
            let (node, is_block) = (given[number].node, given[number].is_block);
            if given[number].is_read {
                let known = given[number].ty.clone();
                given[number].ty = self.settle(node, known, &ty);
                continue;
            }
            let found = if word == "defined" {
                // `defined` tests compiler symbols, not source declarations.
                let names = node
                    .descendants()
                    .filter(|part| part.k() == Kind::Identifier);
                names.for_each(|name| self.mention(name, Mention::Outside));
                Ty::Unknown
            } else if word == "getast" {
                self.scoped(|engine| engine.written_call(node))
            } else if word == "compiles" {
                self.scoped(|engine| engine.value(node, UNKNOWN))
            } else if is_meta && (is_block || is_untyped(&parameter.ty)) {
                let names = self.hidden_from(&given[number], &hidden);
                let fixed = fixed
                    .as_ref()
                    .filter(|_| number + 1 == given.len() && !given[number].is_blind);
                self.read_untyped(node, word, fixed, &decl, given, names)
            } else {
                match is_block {
                    true => self.block_code(node, ty.plain(), Vec::new(), false),
                    false => self.value(node, ty.plain()),
                }
            };
            self.learn(chosen, number, &found);
            given[number].ty = found;
        }
        let result = self.result(chosen);
        match result {
            Ty::Unknown => self.known_result(word, given, expected),
            result => result,
        }
    }

    /// Resolve guards in the caller, before the call can introduce new bindings.
    fn fixed_for(
        &mut self,
        routine: &RoutineDecl,
        places: &[usize],
        given: &[Given<'_>],
    ) -> Option<FxHashMap<Name, Id>> {
        let parameter = &routine.parameters[*places.last()?];
        if !given.last()?.is_block
            || !is_untyped(&parameter.ty)
            || self.is_dirty
            || self.macros != 0
        {
            return None;
        }
        let locals = self.fixed_locals.get(&parameter.id)?;
        if !self
            .budget()
            .spend(8 * (locals.len() + routine.injects.len() + given.len()))
        {
            return None;
        }
        let mut args = FxHashMap::default();
        let mut names = Vec::new();
        for (arg, &place) in given.iter().zip(places) {
            if arg.node.is_name() {
                let name = self.name_in(arg.node);
                names.push(name);
                if arg.node.k() == Kind::Identifier && routine.declares(place as u32).is_none() {
                    args.insert(routine.parameters[place].name, name);
                }
            }
        }
        let mut fixed = FxHashMap::default();
        for &name in &routine.injects {
            let Some(local) = self.fixed_locals.get(&parameter.id)?.get(&name).copied() else {
                continue;
            };
            if local.except.is_none_or(|(kind, excluded)| {
                args.get(&kind)
                    .is_some_and(|actual| self.guarded_local(*actual, excluded, name))
            }) {
                fixed.insert(name, local.id);
            }
        }
        // A supplied identifier can itself be a declaration in the expansion.
        for name in names {
            fixed.remove(&name);
        }
        Some(fixed)
    }

    /// Bind arguments declared by the selected template in the appropriate scope.
    fn declare_names(
        &mut self,
        chosen: &Chosen<'p>,
        routine: &RoutineDecl,
        given: &mut [Given<'_>],
    ) {
        if !routine.declares_arguments() {
            return;
        }
        for (given, place) in given.iter_mut().zip(&chosen.places) {
            let place = *place as u32;
            if !self.budget().spend(1 + routine.hides.len() / 8) {
                return;
            }
            given.is_blind = routine.blind.binary_search(&place).is_ok();
            if !given.is_name() {
                continue;
            }
            match routine.declares(place) {
                Some(injection) if !given.is_read || injection.reads_input => {
                    self.declare_given(given, injection);
                }
                None if !routine.hides.contains(&place) => {}
                _ => self.hide_given(given),
            }
        }
    }

    fn has_template(&mut self, given: &[Given<'_>]) -> bool {
        let count = given.iter().filter(|given| given.is_name()).count();
        given.iter().any(|given| {
            let candidates = match given.node.k() {
                _ if given.is_name() && count > 1 => {
                    self.candidates(self.name_in(given.node), true)
                }
                Kind::Dot if count > 0 => {
                    let sides = (given.node.field("left"), given.node.field("right"));
                    let (Some(left), Some(right)) = sides else {
                        return false;
                    };
                    let Some(Some(module)) = self.module_of(left) else {
                        return false;
                    };
                    self.exported(&module, self.name_in(right))
                }
                _ => return false,
            };
            let mut routines = candidates.all.iter().filter_map(|(_, decl)| decl.routine());
            routines.any(RoutineDecl::declares_any)
        })
    }

    /// Collect injected names only if some argument has restricted visibility.
    fn hidden(&self, given: &[Given<'_>]) -> Vec<Name> {
        let is_needed = given.iter().any(|given| given.is_blind);
        let declared = given.iter().filter(|given| is_needed && given.is_declared);
        declared.map(|given| self.name_in(given.node)).collect()
    }

    fn hidden_from(&self, given: &Given<'_>, hidden: &[Name]) -> Vec<(Name, Ty, Mention)> {
        match given.is_blind && self.budget().spend(8 * hidden.len()) {
            true => hidden
                .iter()
                .map(|name| (*name, Ty::Unknown, Mention::Open))
                .collect(),
            false => Vec::new(),
        }
    }

    fn declare_given(&mut self, given: &mut Given<'_>, injection: Injection) {
        // A dot receiver was read before overload selection. For a bare argument
        // resolve the input now, before the new declaration can shadow it.
        if injection.reads_input && !given.is_read {
            let candidates = self.candidates(self.name_in(given.node), false);
            self.mention_any(given.node, &candidates);
        }
        (given.is_read, given.is_declared) = (true, true);
        if !injection.is_inner {
            self.declare_local(given.node, SymbolKind::Variable, Ty::Unknown, false);
        } else if !self.placeholder(given.node) {
            let id = self.new_local();
            let name = self.name_in(given.node);
            self.define(given.node, id, SymbolKind::Variable, UNKNOWN);
            let meaning = Meaning::Value {
                ty: Ty::Unknown,
                is_var: false,
            };
            self.lent.push(self.local_decl(id, name, meaning));
        }
    }

    fn hide_given(&mut self, given: &mut Given<'_>) {
        let candidates = self.candidates(self.name_in(given.node), true);
        let is_known = !candidates.all.is_empty() || candidates.implicit.is_some();
        if !given.is_read && !is_known && !candidates.is_open {
            self.declare_given(
                given,
                Injection {
                    is_inner: false,
                    reads_input: false,
                },
            );
            return;
        }
        given.is_read = true;
        self.mention(given.node, Mention::Open);
        self.hide(&[self.name_in(given.node)]);
    }

    fn hide_injected(&mut self, decl: &Decl) {
        if let Some(routine) = decl.routine().filter(|_| !decl.is_library) {
            self.is_cut |= routine.is_vast;
            self.hide(&routine.injects);
        }
    }

    fn hide_all(&mut self, candidates: &Candidates<'p>, given: &mut [Given<'_>]) {
        let mut declares_arguments = false;
        for (_, decl) in &candidates.all {
            self.hide_injected(decl);
            let routine = decl.routine();
            declares_arguments |= routine.is_some_and(RoutineDecl::declares_arguments);
        }
        let names = given.iter_mut().filter(|given| given.is_name());
        for given in names.filter(|_| declares_arguments) {
            self.hide_given(given);
        }
    }

    /// Bind only arguments declared by all candidates. Keep other possible injections open.
    fn declare_all(
        &mut self,
        candidates: &Candidates<'p>,
        arguments: &[Argument],
        given: &mut [Given<'_>],
    ) {
        self.hide_all(candidates, &mut []);
        // Per argument: the injection agreed on by all, and whether any could declare it.
        let mut found = vec![(None, false); given.len()];
        let mut routines = candidates.all.iter().filter_map(|(_, decl)| decl.routine());
        if !routines.clone().any(RoutineDecl::declares_arguments) {
            return;
        }
        let mut can_be_any = true;
        while let Some(routine) = routines.next()
            && self.budget().spend(cost(routine, arguments))
        {
            let Some(places) = places(routine, arguments) else {
                continue;
            };
            for ((given, place), found) in given.iter_mut().zip(&places).zip(&mut found) {
                let place = *place as u32;
                given.is_blind |= routine.blind.binary_search(&place).is_ok();
                if given.is_name() && self.budget().spend(1 + routine.hides.len() / 8) {
                    let declares = routine.declares(place);
                    if can_be_any {
                        found.0 = declares;
                    } else if found.0 != declares {
                        found.0 = None;
                    }
                    found.1 |= declares.is_some() || routine.hides.contains(&place);
                }
            }
            can_be_any = false;
        }
        for (given, (agreed, can_be)) in given.iter_mut().zip(found) {
            match agreed {
                Some(injection) if !given.is_read || injection.reads_input => {
                    self.declare_given(given, injection);
                }
                _ if can_be || can_be_any && given.is_name() => self.hide_given(given),
                _ => {}
            }
        }
    }

    /// Resolve untyped code in the presence of macro or template bindings.
    fn read_untyped(
        &mut self,
        node: Node<'_>,
        word: &str,
        fixed: Option<&FxHashMap<Name, Id>>,
        decl: &DeclRef<'p>,
        given: &[Given<'_>],
        mut names: Vec<(Name, Ty, Mention)>,
    ) -> Ty {
        let Some(routine) = decl.routine() else {
            return Ty::Unknown;
        };
        if routine.kind == RoutineKind::Macro && matches!(word, "with" | "dup") {
            // `with` and `dup` calls can nest.
            let ty = self.budget().deeper(|| self.with_receiver(node, given));
            self.is_cut |= ty.is_none();
            return ty.unwrap_or(Ty::Unknown);
        }
        let mention = match decl.is_library {
            true => Mention::Outside,
            false => Mention::Open,
        };
        if !self.budget().spend(routine.injects.len()) {
            return Ty::Unknown;
        }
        // Code that always sees a body-only binding cannot declare names in
        // the caller's scope. A blind argument might also be used outside it.
        let can_be_open = !decl.is_library && (self.lent.is_empty() || !names.is_empty());
        let first = given.first().map_or(Ty::Unknown, |given| given.ty.clone());
        let injected = routine.injects.iter().map(|name| {
            if let Some(id) = fixed.and_then(|locals| locals.get(name)) {
                return (*name, Ty::Unknown, Mention::Refer(*id));
            }
            let is_element =
                decl.is_library && ["it", "a", "b"].iter().any(|word| *name == Name::of(word));
            let ty = match is_element {
                true => self.element_of(&first, 1).var(),
                false => Ty::Unknown,
            };
            (*name, ty, mention)
        });
        names.extend(injected);
        if node.is_name() && !decl.is_library {
            // A template may call this name instead of using the same-named value.
            let all = self.candidates(self.name_in(node), true).all;
            let is_routine = |(_, decl): &(u32, DeclRef<'p>)| decl.routine().is_some();
            if all.iter().any(is_routine) && !all.iter().all(is_routine) {
                self.mention(node, Mention::Open);
                return Ty::Unknown;
            }
        }
        let is_plain = routine.kind == RoutineKind::Template
            || decl.is_library && PLAIN_MACROS.contains(&word);
        self.macros += u32::from(!is_plain);
        let ty = self.block_code(node, UNKNOWN, names, can_be_open);
        self.macros -= u32::from(!is_plain);
        ty
    }

    /// `with value: call(argument)` supplies `value` as the first argument.
    fn with_receiver(&mut self, node: Node<'_>, given: &[Given<'_>]) -> Ty {
        let Some(first) = given.first().filter(|first| first.is_read) else {
            return Ty::Unknown;
        };
        let (value, ty) = (first.node, first.ty.clone());
        let calls = match node.k() {
            Kind::Statements => node.parts().collect(),
            _ => vec![node],
        };
        for call in calls {
            let function = match call.k() {
                Kind::Call => call.field("function"),
                Kind::Assignment => call.field("left"),
                _ => Some(call),
            };
            let Some(function) = function.filter(|function| function.is_name()) else {
                self.value(call, UNKNOWN);
                continue;
            };
            if call.k() == Kind::Assignment {
                let expected = self.field_name(function, &ty);
                call.field("right")
                    .into_iter()
                    .for_each(|right| _ = self.value(right, &expected));
                continue;
            }
            let own = self.arguments(
                call.part(Kind::Arguments)
                    .filter(|_| call.k() == Kind::Call),
            );
            // `dup` can specify the receiver position with `_`.
            let has_place = own.iter().any(|given| given.node.k() == Kind::Blank);
            let mut all = Vec::new();
            all.extend((!has_place).then(|| Given::read(value, ty.clone())));
            all.extend(own);
            self.call_named(function, Vec::new(), all, UNKNOWN, false);
        }
        ty
    }

    fn known_result(&mut self, word: &str, given: &[Given<'_>], expected: &Ty) -> Ty {
        let first = given.first().map_or(UNKNOWN, |given| &given.ty);
        let named = match first {
            Ty::Typedesc(ty) => Some(&**ty),
            _ => None,
        };
        let list = |ty: Ty| Ty::of(Basic::Seq, vec![ty]);
        match word {
            "new" => match named {
                Some(ty) => self.reference(ty),
                None => Ty::Unknown,
            },
            "newexception" => named.map_or(Ty::Unknown, |ty| self.reference(ty)),
            "addr" | "unsafeaddr" => Ty::Ptr(first.plain().clone().into()),
            "default" => named.cloned().unwrap_or(Ty::Unknown),
            "typeof" | "type" => Ty::Typedesc(first.of_variable().into()),
            "toseq" | "filterit" | "sortedbyit" => list(self.element_of(first, 1)),
            "mapit" => list(
                given
                    .get(1)
                    .map_or(Ty::Unknown, |given| given.ty.of_variable()),
            ),
            "newseqwith" => list(
                given
                    .get(1)
                    .map_or(Ty::Unknown, |given| given.ty.of_variable()),
            ),
            "foldl" | "foldr" => self.element_of(first, 1),
            "proccall" => expected.clone(),
            _ => Ty::Unknown,
        }
    }

    /// `ref T`, or `T` if it is a reference itself.
    fn reference(&self, ty: &Ty) -> Ty {
        let expanded = self.expanded(ty);
        let is_reference = match &expanded {
            Ty::Ref(_) => true,
            Ty::Unknown => return Ty::Unknown,
            Ty::Named { id, .. } => match self.type_decl(*id).map(|decl| decl.meaning.clone()) {
                Some(Meaning::Type(Nominal::Object { pointer, .. })) => pointer == Pointer::Ref,
                Some(Meaning::Type(Nominal::Unknown)) | None => return Ty::Unknown,
                _ => false,
            },
            _ => false,
        };
        match is_reference {
            true => ty.clone(),
            false => Ty::Ref(ty.clone().into()),
        }
    }

    /// `Type(value)` or `Type(field: value)`.
    fn construct(
        &mut self,
        node: Option<Node<'_>>,
        decl: &DeclRef<'p>,
        explicit: Vec<Ty>,
        given: Vec<Given<'_>>,
    ) -> Ty {
        node.into_iter().for_each(|node| self.refer(node, decl));
        let ty = type_from(decl, explicit);
        let is_single = given.len() == 1;
        let mut is_var = false;
        for argument in given {
            let found = if argument.is_read {
                self.settle(argument.node, argument.ty, UNKNOWN)
            } else if let Some(name) = argument.name.filter(|_| argument.is_field) {
                let expected = self.field_name(name, &ty);
                self.read_plain(&argument, &expected);
                continue;
            } else {
                self.read_plain(&argument, UNKNOWN)
            };
            is_var = is_single && self.is_still_variable(&found, &ty);
        }
        self.was_iterator = false;
        match is_var {
            true => ty.var(),
            false => ty,
        }
    }

    /// Only representation-preserving conversions retain assignability.
    fn is_still_variable(&self, value: &Ty, ty: &Ty) -> bool {
        let Ty::Var(value) = value else {
            return false;
        };
        let (value, ty) = (self.in_memory(value), self.in_memory(ty));
        let is_object = |ty: &Ty| matches!(self.object(ty).0, Ty::Named { .. });
        value == ty || is_object(&value) && is_object(&ty)
    }

    fn field_name(&mut self, node: Node<'_>, ty: &Ty) -> Ty {
        if !node.is_name() {
            self.value(node, UNKNOWN);
            return Ty::Unknown;
        }
        if self.placeholder(node) {
            return Ty::Unknown;
        }
        let name = self.name_in(node);
        match self.field(ty, name) {
            Some(field) => {
                self.mention(
                    node,
                    match field.id {
                        _ if field.is_library => Mention::Outside,
                        Some(id) => Mention::Refer(id),
                        None => Mention::Open,
                    },
                );
                field.ty.plain().clone()
            }
            None => {
                self.mention_member(node, name);
                Ty::Unknown
            }
        }
    }

    fn mention_member(&mut self, node: Node<'_>, name: Name) {
        let is_member = matches!(self.ask(Question::IsMember(name)), Some(Answer::Yes));
        self.mention(
            node,
            if is_member {
                Mention::Open
            } else {
                Mention::Outside
            },
        );
    }

    // ---- members ----

    fn dot(
        &mut self,
        node: Node<'_>,
        given: Option<Vec<Given<'_>>>,
        expected: &Ty,
        is_loop: bool,
    ) -> Ty {
        self.dot_call(node, Vec::new(), given, expected, is_loop)
    }

    /// `left.right`, or `left.right(...)` if there are arguments.
    fn dot_call(
        &mut self,
        node: Node<'_>,
        mut explicit: Vec<Ty>,
        given: Option<Vec<Given<'_>>>,
        expected: &Ty,
        is_loop: bool,
    ) -> Ty {
        let is_generic = node.k() == Kind::DotGeneric;
        let (left, right) = match is_generic {
            true => (node.field("first_argument"), node.field("function")),
            false => (node.field("left"), node.field("right")),
        };
        let given = match is_generic {
            true => Some(self.arguments(node.part(Kind::Arguments))),
            false => given,
        };
        if is_generic {
            let types = node
                .field("generic_arguments")
                .into_iter()
                .flat_map(NodeExt::parts);
            explicit = types.map(|ty| self.type_of(ty)).collect();
        }
        let (Some(left), Some(right)) = (left, right) else {
            self.inside(node);
            return Ty::Unknown;
        };
        if !right.is_name() {
            self.value(left, UNKNOWN);
            self.value(right, UNKNOWN);
            return self.call_value(UNKNOWN, given.unwrap_or_default());
        }
        let name = self.name_in(right);
        if let Some(module) = self.module_of(left) {
            let Some(module) = module else {
                self.mention_external_module(left);
                self.mention(right, Mention::Outside);
                return self.call_value(UNKNOWN, given.unwrap_or_default());
            };
            self.mention(
                left,
                match module.is_library {
                    true => Mention::Outside,
                    false => Mention::Refer(Id::Key(module.key)),
                },
            );
            let candidates = self.exported(&module, name);
            let Some(given) = given else {
                return self.meaning(right, name, &candidates, expected);
            };
            let callee = Callee {
                node: Some(right),
                candidates,
                explicit,
                has_receiver: false,
            };
            return self.invoke(callee, given, expected, is_loop);
        }
        let ty = self.value(left, UNKNOWN);
        if self.placeholder(right) {
            return self.call_value(UNKNOWN, given.unwrap_or_default());
        }
        if let Ty::Typedesc(inner) = &ty
            && let Some((id, ty, is_library)) = self.enum_value(inner, name)
        {
            self.mention(
                right,
                match is_library {
                    true => Mention::Outside,
                    false => Mention::Refer(id),
                },
            );
            return match given {
                Some(given) => self.call_value(UNKNOWN, given),
                None => ty,
            };
        }
        let object = match &ty {
            Ty::Typedesc(inner) => inner,
            ty => ty,
        };
        if let Some(field) = self.field(object, name)
            && (given.is_none()
                || matches!(
                    self.expanded(field.ty.plain()),
                    Ty::Routine(_) | Ty::Unknown
                ))
        {
            let FieldRef { id, ty, .. } = field;
            // A conditional or possibly non-callable field may yield to a routine.
            let is_known = given.is_none() || self.expanded(ty.plain()) != Ty::Unknown;
            let is_clear = is_known && !field.is_maybe
                || self
                    .candidates(name, true)
                    .all
                    .iter()
                    .all(|(_, decl)| decl.routine().is_none());
            self.mention(
                right,
                match id {
                    _ if !is_clear => Mention::Open,
                    _ if field.is_library => Mention::Outside,
                    Some(id) => Mention::Refer(id),
                    None => Mention::Open,
                },
            );
            let ty = if is_clear { ty } else { Ty::Unknown };
            return match given {
                Some(given) => self.call_value(&ty, given),
                None => ty,
            };
        }
        let candidates = self.candidates(name, true);
        let is_conversion = candidates
            .all
            .iter()
            .all(|(_, decl)| matches!(decl.meaning, Meaning::Type(Nominal::Basic(_))));
        let is_conversion = is_conversion && !candidates.all.is_empty();
        if !matches!(ty, Ty::Typedesc(_)) && !is_conversion && self.is_unclear(&ty) {
            // External types cannot own repository-defined fields.
            let is_outside = matches!(self.expanded(ty.plain()), Ty::Outside(_));
            let is_member =
                !is_outside && matches!(self.ask(Question::IsMember(name)), Some(Answer::Yes));
            let mut could_be_field = is_member || (given.is_none() && candidates.is_open);
            // Even with open imports, `x.f` can call a single visible routine if
            // every arm rules out a field. Macro input and templates can rewrite
            // bare names. `arrange` still checks that every arm fits the call.
            if could_be_field
                && let Ty::Or(types) = &ty
                && let [(_, decl)] = candidates.all.as_slice()
                && let Some(routine) = decl.routine()
                && !candidates.is_late
                && candidates.maybe.is_empty()
                && (given.is_some()
                    || self.macros == 0 && self.again != Again::Dotted && !routine.is_meta())
            {
                could_be_field = types.iter().any(|ty| {
                    self.is_class(ty) || self.is_unclear(ty) || self.field(ty, name).is_some()
                });
            }
            if could_be_field {
                match candidates.all.iter().any(|(_, decl)| !decl.is_library) || is_member {
                    true => self.mention(right, Mention::Open),
                    false => self.mention(right, Mention::Outside),
                }
                self.call_value(UNKNOWN, given.unwrap_or_default());
                return if is_outside {
                    Ty::Outside(None)
                } else {
                    Ty::Unknown
                };
            }
            if is_outside && candidates.all.is_empty() {
                self.mention(right, Mention::Outside);
                self.call_value(UNKNOWN, given.unwrap_or_default());
                return Ty::Unknown;
            }
        }
        let callee = Callee {
            node: Some(right),
            candidates,
            explicit,
            has_receiver: true,
        };
        let mut all = vec![Given::read(left, ty)];
        all.extend(given.unwrap_or_default());
        self.invoke(callee, all, expected, is_loop)
    }

    fn module_of(&mut self, node: Node<'_>) -> Option<Option<crate::project::ModuleAnswer>> {
        if !node.is_name() {
            return None;
        }
        let name = self.name_in(node);
        let module = self.module(name)?;
        let candidates = self.candidates(name, false);
        // A module's declarations shadow its own name.
        let is_own = module.is_some_and(|module| module.reach == Reach::Own);
        let is_hidden = candidates.implicit.is_some()
            || candidates
                .all
                .iter()
                .any(|(depth, decl)| *depth > 0 && (is_own || !decl.is_overloadable()));
        (!is_hidden).then_some(module)
    }

    fn assignment(&mut self, node: Node<'_>) {
        let (Some(left), Some(right)) = (node.field("left"), node.field("right")) else {
            return self.inside(node);
        };
        // Even a `let` can refer to a mutable syntax tree. A write through
        // any alias invalidates its original type, unlike a generated write.
        if !self.splice_objects.is_empty() && self.quote_node.is_none() && !self.is_silent {
            let mut target = left;
            while matches!(target.k(), Kind::Dot | Kind::Bracket)
                && self.budget().spend(1)
                && let Some(base) = target.field("left")
            {
                target = base;
            }
            if target.is_name() {
                let candidates = self.candidates(self.name_in(target), false);
                if let Some((source, _)) = self.splice_object(&candidates) {
                    self.splice_objects.remove(&source);
                }
            }
        }
        // In macro input an infix assignment target can declare syntax such
        // as `param? int = 1`, rather than calling a binary operator.
        if self.macros > 0 && left.k() == Kind::Infix {
            self.inside(left);
            self.value(right, UNKNOWN);
            return;
        }
        if left.k() == Kind::Dot
            && let (Some(object), Some(name)) = (left.field("left"), left.field("right"))
            && name.is_name()
            && self.module_of(object).is_none()
        {
            let ty = self.value(object, UNKNOWN);
            let field = self.field(&ty, self.name_in(name));
            let written = name.text(self.text).trim_matches('`');
            let setter = name_of(&format!("{written}="));
            if field.as_ref().is_some_and(|field| field.is_maybe)
                && !self.candidates(setter, true).all.is_empty()
            {
                // Missing fields permit routine lookup.
                self.mention(name, Mention::Open);
                self.value(right, UNKNOWN);
                return;
            }
            if field.is_none() && !self.is_unclear(&ty) && !self.placeholder(name) {
                let candidates = self.candidates(setter, true);
                let callee = Callee {
                    node: Some(name),
                    candidates,
                    explicit: Vec::new(),
                    has_receiver: true,
                };
                let given = vec![Given::read(object, ty), Given::new(right)];
                self.invoke(callee, given, UNKNOWN, false);
                return;
            }
            let expected = self.field_name(name, &ty);
            self.value(right, &expected);
            return;
        }
        let mut assigned = Some(right);
        let expected = match left.k() {
            Kind::Bracket => self.index(left, &mut assigned),
            _ => self.value(left, UNKNOWN),
        };
        if let Some(right) = assigned {
            self.value(right, expected.plain());
        }
    }

    fn is_slice(&self, node: Node<'_>) -> bool {
        let sign = node.field("operator").filter(|_| node.k() == Kind::Infix);
        sign.is_some_and(|sign| sign.text(self.text).starts_with(".."))
    }

    /// Only `[]=` consumes the assigned value. Built-in lvalues leave it to
    /// `assignment` so their element type still supplies the expected type.
    fn index<'t>(&mut self, node: Node<'t>, assigned: &mut Option<Node<'t>>) -> Ty {
        let Some(left) = node.field("left") else {
            self.inside(node);
            return Ty::Unknown;
        };
        let ty = self.value(left, UNKNOWN);
        let parts = node.field("right").into_iter().flat_map(NodeExt::parts);
        let parts = parts.collect::<Vec<_>>();
        match &ty {
            Ty::Typedesc(inner) => {
                let types = parts
                    .iter()
                    .map(|part| self.type_of(*part))
                    .collect::<Vec<_>>();
                let ty = match &**inner {
                    Ty::Named { id, .. } => Ty::Named {
                        id: *id,
                        arguments: types.into(),
                    },
                    Ty::Basic { kind, .. } => basic_type(*kind, types),
                    _ => Ty::Unknown,
                };
                return Ty::Typedesc(ty.into());
            }
            Ty::Routine(_) if is_name_like(left) || left.k() == Kind::Dot => {
                parts.iter().for_each(|part| _ = self.type_of(*part));
                return Ty::Unknown;
            }
            _ => {}
        }
        let is_var = matches!(ty, Ty::Var(_));
        let plain = self.expanded(ty.plain());
        // `array` and `Table` use the first type argument for the index.
        let expected = match &plain {
            Ty::Basic {
                kind: Basic::Array,
                arguments,
            }
            | Ty::Named { arguments, .. } => arguments.first().cloned().unwrap_or(Ty::Unknown),
            _ => Ty::Unknown,
        };
        let mut given = vec![Given::read(left, ty)];
        for part in &parts {
            let index = match part.k() {
                Kind::Colon | Kind::Equal => self.expr(*part, UNKNOWN),
                _ => self.value(*part, &expected),
            };
            given.push(Given::read(*part, index));
        }
        let is_slice = parts.first().is_some_and(|part| self.is_slice(*part));
        let element = match &plain {
            Ty::Tuple(types) if parts.len() == 1 => match given[1].ty {
                Ty::Number(number) => {
                    let part = usize::try_from(number).ok().and_then(|at| types.get(at));
                    part.map_or(Ty::Unknown, |part| part.ty.clone())
                }
                _ => return Ty::Unknown,
            },
            Ty::Ref(inner) | Ty::Ptr(inner) if parts.is_empty() => {
                return (**inner).clone().var();
            }
            // The reference, not the underlying object, has a name.
            Ty::Named { .. } if parts.is_empty() && self.object(&plain).1 => return Ty::Unknown,
            Ty::Basic { kind, arguments } => match kind {
                Basic::Seq | Basic::Array | Basic::OpenArray | Basic::Unchecked => {
                    let element = arguments.last().cloned().unwrap_or(Ty::Unknown);
                    match is_slice {
                        true => return Ty::of(Basic::Seq, vec![element]),
                        false => element,
                    }
                }
                Basic::String | Basic::Cstring if is_slice => return Ty::basic(Basic::String),
                Basic::String | Basic::Cstring => Ty::basic(Basic::Char),
                _ => return Ty::Unknown,
            },
            _ => {
                // Keep the receiver's own reference. Only a known nominal
                // value with indices can claim the opening bracket as a call.
                let bracket = node
                    .children()
                    .find(|child| child.kind() == "[")
                    .filter(|_| !parts.is_empty() && !node.has_error() && self.is_nominal(&plain));
                let operator = if bracket.is_some()
                    && let Some(value) = assigned.take()
                {
                    given.push(Given::new(value));
                    "[]="
                } else {
                    "[]"
                };
                let callee = Callee {
                    node: bracket,
                    candidates: self.candidates(Name::of(operator), true),
                    explicit: Vec::new(),
                    has_receiver: true,
                };
                return self.invoke(callee, given, UNKNOWN, false);
            }
        };
        match is_var {
            true => element.var(),
            false => element,
        }
    }

    /// `value{index}` dispatches to the `{}` operator.
    fn curly_index(&mut self, node: Node<'_>) -> Ty {
        let mut given = Vec::new();
        for part in node.parts() {
            match part.k() {
                Kind::Arguments => given.extend(self.arguments(Some(part))),
                _ => given.push(Given::new(part)),
            }
        }
        let callee = Callee {
            node: None,
            candidates: self.candidates(Name::of("{}"), true),
            explicit: Vec::new(),
            has_receiver: true,
        };
        self.invoke(callee, given, UNKNOWN, false)
    }

    // ---- operators ----

    fn operator(
        &mut self,
        node: Node<'_>,
        given: Vec<Given<'_>>,
        expected: &Ty,
        is_loop: bool,
    ) -> Ty {
        let is_name = node.k() == Kind::Operator;
        if is_name && self.placeholder(node) {
            return self.call_value(UNKNOWN, given);
        }
        let candidates = self.candidates(self.name_in(node), true);
        let callee = Callee {
            node: is_name.then_some(node),
            candidates,
            explicit: Vec::new(),
            has_receiver: true,
        };
        self.invoke(callee, given, expected, is_loop)
    }

    /// Only a whole `parameter is Object` condition proves an arm. Keep the
    /// original binding and return its union for restoration after the body.
    pub(crate) fn narrow_parameter(&mut self, condition: Node<'_>) -> Option<(Id, Ty)> {
        if self.union_parameters.is_empty()
            || self.macros != 0
            || self.again == Again::Dotted
            || condition.k() != Kind::Infix
            || condition.has_error()
        {
            return None;
        }
        let sign = condition.field("operator")?;
        let left = condition.field("left")?;
        let right = condition.field("right")?;
        if sign.text(self.text) != "is"
            || left.k() != Kind::Identifier
            || right.k() != Kind::Identifier
        {
            return None;
        }
        let mut only = |node: Node<'_>, all| {
            let found = self.candidates(self.name_in(node), all);
            match found.all.as_slice() {
                [(_, decl)] if !found.is_late && !found.is_behind && found.maybe.is_empty() => {
                    Some(decl.clone())
                }
                _ => None,
            }
        };
        let parameter = only(left, false)?;
        let object = only(right, false)?;
        if object.is_generic
            || object.is_maybe
            || !matches!(object.meaning, Meaning::Type(Nominal::Object { .. }))
            || !only(sign, true)?.is_library
        {
            return None;
        }
        let arm = type_from(&object, Vec::new());
        let budget = self.budget();
        let ty = self.union_parameters.get_mut(&parameter.id)?;
        let Ty::Or(types) = ty else { return None };
        if !budget.spend(types.len()) || !types.contains(&arm) {
            return None;
        }
        Some((parameter.id, std::mem::replace(ty, arm)))
    }

    fn infix(&mut self, node: Node<'_>, expected: &Ty, is_loop: bool) -> Ty {
        let parts = (
            node.field("left"),
            node.field("operator"),
            node.field("right"),
        );
        let (Some(left), Some(sign), Some(right)) = parts else {
            self.inside(node);
            return Ty::Unknown;
        };
        match sign.text(self.text) {
            // In macro input `key ?: Type` can declare an optional field.
            // Without a visible operator, do not read the label as a value.
            "?:" if self.macros > 0
                && left.is_name()
                && node
                    .parent()
                    .is_some_and(|parent| parent.k() == Kind::Statements)
                && self.candidates(self.name_in(sign), true).all.is_empty() =>
            {
                self.placeholder(left);
                self.value(right, UNKNOWN);
                return Ty::Unknown;
            }
            "=>" => return self.arrow(left, sign, right, expected),
            "->" => {
                // A trailing block is a third macro argument, not part of a type.
                if let Some(body) = node.part(Kind::Statements) {
                    let block = Given {
                        is_block: true,
                        ..Given::new(body)
                    };
                    let given = vec![Given::new(left), Given::new(right), block];
                    return self.operator(sign, given, expected, is_loop);
                }
                self.mention(sign, Mention::Outside);
                return Ty::Typedesc(self.type_of(node).into());
            }
            "is" | "isnot" | "of" => {
                self.value(left, UNKNOWN);
                self.type_of(right);
                return boolean();
            }
            "as" => {
                self.value(left, UNKNOWN);
                self.value(right, UNKNOWN);
                return Ty::Unknown;
            }
            "in" | "notin" => {
                let ty = self.value(left, UNKNOWN);
                let expected = Ty::of(Basic::Set, vec![ty.of_variable()]);
                self.value(right, &expected);
                return boolean();
            }
            word @ ("and" | "or" | "xor" | "div" | "mod" | "shl" | "shr") => {
                let candidates = self.candidates(name_of(word), true);
                if candidates.all.iter().any(|(_, decl)| !decl.is_library) {
                    let given = vec![Given::new(left), Given::new(right)];
                    return self.operator(sign, given, expected, false);
                }
                let ty = self.value(left, UNKNOWN);
                let other = self.value(right, UNKNOWN);
                return match ty.plain() {
                    Ty::Number(_) => other.plain().clone(),
                    ty => ty.clone(),
                };
            }
            "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                // The opposite operand can disambiguate an enum value.
                let first = self.expr(left, UNKNOWN);
                let expected = match &first {
                    Ty::Choice(_) => UNKNOWN,
                    ty => ty.plain(),
                };
                let second = self.value(right, expected);
                let first = self.settle(left, first, second.plain());
                let given = vec![Given::read(left, first), Given::read(right, second)];
                self.operator(sign, given, UNKNOWN, false);
                return boolean();
            }
            _ => {}
        }
        let given = vec![Given::new(left), Given::new(right)];
        self.operator(sign, given, expected, is_loop)
    }

    /// `x => x + 1`
    fn arrow(&mut self, left: Node<'_>, sign: Node<'_>, right: Node<'_>, expected: &Ty) -> Ty {
        let is_library = {
            let candidates = self.candidates(name_of("=>"), true);
            candidates.all.iter().all(|(_, decl)| decl.is_library)
        };
        self.mention(
            sign,
            if is_library {
                Mention::Outside
            } else {
                Mention::Open
            },
        );
        if !is_library {
            return Ty::Unknown;
        }
        let signature = match self.expanded(expected.plain()) {
            Ty::Routine(signature) => Some(signature),
            _ => None,
        };
        // `(x: int) -> int => x`
        let (left, result) = match left.field("operator").map(|sign| sign.text(self.text)) {
            Some("->") => (left.field("left").unwrap_or(left), left.field("right")),
            _ => (left, None),
        };
        let result = result.map(|ty| self.type_of(ty));
        let names = match left.k() {
            Kind::Tuple | Kind::Parenthesized => left.parts().collect(),
            _ => vec![left],
        };
        self.open_scope();
        let mut parameters = Vec::new();
        for (position, part) in names.into_iter().enumerate() {
            let (name, written) = match part.k() {
                Kind::Colon => (part.field("left"), part.field("right")),
                _ => (Some(part), None),
            };
            let ty = written.map(|ty| self.type_of(ty));
            let wanted = signature
                .as_ref()
                .and_then(|signature| signature.parameters.get(position));
            let ty = ty
                .or_else(|| wanted.map(|ty| ty.plain().clone()))
                .unwrap_or(Ty::Unknown);
            parameters.push(ty.clone());
            if let Some(name) = name {
                self.declare_local(name, SymbolKind::Parameter, ty, false);
            }
        }
        let expected = signature
            .as_ref()
            .map_or(UNKNOWN, |signature| &signature.result);
        let found = self.value(right, expected);
        self.close_scope();
        Ty::Routine(Arc::new(Signature {
            parameters,
            result: result.unwrap_or_else(|| found.of_variable()),
            is_iterator: false,
        }))
    }

    fn prefix(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let operand = node
            .parts()
            .find(|part| part.field_name() != Some("operator"));
        let (Some(sign), Some(operand)) = (node.field("operator"), operand) else {
            self.inside(node);
            return Ty::Unknown;
        };
        match sign.text(self.text) {
            "not" => {
                let ty = self.value(operand, UNKNOWN);
                return ty.plain().clone();
            }
            // `@[...]` is a sequence literal.
            "@" if operand.k() == Kind::Array => {
                self.mention(sign, Mention::Outside);
                let ty = self.value(operand, expected);
                return match ty {
                    Ty::Basic { arguments, .. } => {
                        let element = arguments.last().cloned();
                        Ty::of(Basic::Seq, vec![element.unwrap_or(Ty::Unknown)])
                    }
                    _ => Ty::Unknown,
                };
            }
            "-" if matches!(operand.k(), Kind::Integer | Kind::Float) => {
                self.mention(sign, Mention::Outside);
                let ty = self.value(operand, UNKNOWN);
                return match (ty, number(node.text(self.text))) {
                    (Ty::Number(number), _) => Ty::Number(-number),
                    // `-2147483648` fits `int` although the number without the sign does not.
                    (_, Some(number)) if i32::try_from(number).is_ok() => Ty::Number(number),
                    (ty, _) => ty,
                };
            }
            _ => {}
        }
        self.operator(sign, vec![Given::new(operand)], expected, false)
    }

    fn coded_string(&mut self, node: Node<'_>) -> Ty {
        let Some(function) = node.field("function") else {
            return Ty::Unknown;
        };
        let given = vec![Given::read(node, Ty::basic(Basic::String))];
        match function.k() {
            Kind::Dot => self.dot(function, Some(given), UNKNOWN, false),
            _ if function.is_name() => self.call_named(function, Vec::new(), given, UNKNOWN, false),
            _ => Ty::Unknown,
        }
    }

    /// Resolve bare names and leading receivers in `strformat` literals. In
    /// `{items.len-1}`, `len` would need member or overload resolution.
    fn interpolate(&mut self, content: Node<'_>) {
        let mut rest = content.text(self.text);
        if self.is_silent || self.is_cut || !self.budget().spend(rest.len() / 16) {
            return;
        }
        while let Some((_, field)) = rest.split_once('{') {
            if let Some(after) = field.strip_prefix('{') {
                rest = after;
                continue;
            }
            if !self.budget().spend(8) {
                break;
            }
            // Braces and colons in quoted arguments such as `path.join(".")`
            // are data. Stop on ambiguous boundaries rather than resyncing
            // inside a nested expression or an unterminated quote.
            let mut chars = field.char_indices();
            let mut quote = None;
            let mut specifier = None;
            let value = loop {
                let Some((at, ch)) = chars.next() else { return };
                match (quote, ch) {
                    (Some(_), '\\') => _ = chars.next(),
                    (Some(end), _) if ch == end => quote = None,
                    (Some(_), _) => {}
                    (None, '"' | '\'') => quote = Some(ch),
                    (None, '{' | '\\') => return,
                    (None, ':') if specifier.is_none() => specifier = Some(at),
                    (None, '}') => break &field[..specifier.unwrap_or(at)],
                    _ => {}
                }
            };
            rest = chars.as_str();
            let written = match value.split_once('.') {
                Some((receiver, member)) if member.starts_with(char::is_alphabetic) => receiver,
                _ => value,
            }
            .trim();
            if !written.starts_with(char::is_alphabetic)
                || !written.chars().all(|ch| ch == '_' || ch.is_alphanumeric())
            {
                continue;
            }
            let name = name_of(written);
            let candidates = self.candidates(name, false);
            if candidates.implicit.is_none()
                && let Pick::One(decl) = self.pick(name, &candidates, UNKNOWN)
                && !decl.is_library
            {
                let start = content.end_byte() - field.trim_start().len();
                self.interpolations
                    .push((start as u32, (start + written.len()) as u32, decl.id));
            }
        }
    }

    // ---- values with parts ----

    fn tuple(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let wanted = match self.expanded(expected.plain()) {
            Ty::Tuple(parts) => Some(parts),
            _ => None,
        };
        let mut parts = Vec::new();
        for (position, part) in node.parts().enumerate() {
            let known = wanted.as_ref().and_then(|wanted| wanted.get(position));
            let (name, value) = match part.k() {
                Kind::Colon => (part.field("left"), part.field("right")),
                _ => (None, Some(part)),
            };
            let expected = known.map_or(UNKNOWN, |known| &known.ty);
            let ty = value.map_or(Ty::Unknown, |value| self.value(value, expected));
            let Some(node) = name.filter(|name| name.is_name()) else {
                parts.push(Part {
                    name: known.and_then(|known| known.name),
                    id: known.and_then(|known| known.id),
                    ty: ty.of_variable(),
                });
                continue;
            };
            let name = self.name_in(node);
            let known = wanted.iter().flat_map(|wanted| wanted.iter());
            let known = known
                .filter(|part| part.name == Some(name))
                .find_map(|part| part.id);
            let id = match known {
                Some(id) => {
                    self.mention(node, Mention::Refer(id));
                    id
                }
                None => {
                    let id = self.new_local();
                    self.define(node, id, SymbolKind::Field, &ty);
                    id
                }
            };
            parts.push(Part {
                name: Some(name),
                id: Some(id),
                ty: ty.of_variable(),
            });
        }
        Ty::Tuple(parts.into())
    }

    fn elements(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let mut found = Ty::Unknown;
        for part in node.parts() {
            let value = match part.k() {
                // `[index: value]`
                Kind::Colon if node.k() == Kind::Array => {
                    part.field("left")
                        .into_iter()
                        .for_each(|left| _ = self.value(left, UNKNOWN));
                    part.field("right")
                }
                Kind::Colon => {
                    let wanted = match expected {
                        Ty::Tuple(parts) => parts.first().map(|part| part.ty.clone()),
                        _ => None,
                    };
                    let wanted = wanted.unwrap_or(Ty::Unknown);
                    let left = part.field("left").map(|left| self.value(left, &wanted));
                    let right = part.field("right").map(|right| self.value(right, UNKNOWN));
                    let parts = [left, right].map(|ty| Part {
                        name: None,
                        id: None,
                        ty: ty.unwrap_or(Ty::Unknown).of_variable(),
                    });
                    if found == Ty::Unknown {
                        found = Ty::Tuple(parts.into());
                    }
                    continue;
                }
                _ => Some(part),
            };
            let ty = value.map_or(Ty::Unknown, |value| self.value(value, expected));
            // Set ranges contribute their element type, not the range type.
            let ty = match node.k() == Kind::CurlySet && self.is_slice(part) {
                true => ty.arguments().first().cloned().unwrap_or(Ty::Unknown),
                false => ty,
            };
            if found == Ty::Unknown {
                found = ty.of_variable();
            }
        }
        found
    }

    fn part_expected(&self, expected: &Ty) -> Ty {
        match self.expanded(expected.plain()) {
            Ty::Basic {
                kind:
                    Basic::Seq
                    | Basic::Array
                    | Basic::OpenArray
                    | Basic::Varargs
                    | Basic::Set
                    | Basic::Unchecked,
                arguments,
            } => arguments.last().cloned().unwrap_or(Ty::Unknown),
            _ => Ty::Unknown,
        }
    }

    fn array(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let expected = self.part_expected(expected);
        let ty = self.elements(node, &expected);
        let ty = if ty == Ty::Unknown { expected } else { ty };
        // `[A: 1, B: 2]` may have a nonnumeric index type.
        let has_index = node
            .parts()
            .next()
            .is_some_and(|part| part.k() == Kind::Colon);
        let length = match has_index {
            true => Ty::Value,
            false => Ty::Number(node.parts().count() as i64),
        };
        Ty::of(Basic::Array, vec![length, ty])
    }

    /// `{a, b}` is a set, and `{a: b}` a list of pairs.
    fn curly(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let expected = self.part_expected(expected);
        let is_table = node
            .parts()
            .next()
            .is_some_and(|part| part.k() == Kind::Colon);
        let ty = self.elements(node, &expected);
        let ty = if ty == Ty::Unknown { expected } else { ty };
        match is_table {
            true => Ty::of(Basic::Array, vec![Ty::Value, ty]),
            false => Ty::of(Basic::Set, vec![ty]),
        }
    }

    // ---- loops ----

    pub(crate) fn element(&mut self, node: Node<'_>, count: usize) -> Ty {
        self.is_loop = true;
        let ty = self.expr(node, UNKNOWN);
        let is_iterator = std::mem::take(&mut self.was_iterator);
        let ty = self.settle(node, ty, UNKNOWN);
        match is_iterator {
            true => ty,
            false => self.element_of(&ty, count),
        }
    }

    /// Built-in `items` and `pairs` yield immutable elements even for mutable containers.
    fn element_of(&mut self, ty: &Ty, count: usize) -> Ty {
        let plain = self.expanded(ty.plain());
        let element = match &plain {
            Ty::Unknown => return Ty::Unknown,
            Ty::Basic { kind, arguments } => match kind {
                Basic::Seq
                | Basic::Array
                | Basic::OpenArray
                | Basic::Varargs
                | Basic::Set
                | Basic::Unchecked => arguments.last().cloned().unwrap_or(Ty::Unknown),
                Basic::String | Basic::Cstring => Ty::basic(Basic::Char),
                _ => return Ty::Unknown,
            },
            Ty::Typedesc(inner) => (**inner).clone(),
            _ => {
                let name = if count > 1 { "pairs" } else { "items" };
                let candidates = self.candidates(Name::of(name), true);
                let argument = Argument {
                    name: None,
                    ty: ty.clone(),
                    is_block: false,
                    is_bare_literal: false,
                };
                return match self.select(&candidates, &[argument], &[], true) {
                    Selection::One(chosen, true) => self.result(&chosen),
                    _ => Ty::Unknown,
                };
            }
        };
        let index = match &plain {
            Ty::Basic {
                kind: Basic::Array,
                arguments,
            } => match arguments.first() {
                Some(
                    Ty::Number(_)
                    | Ty::Basic {
                        kind: Basic::Int, ..
                    },
                ) => numbers(),
                Some(ty @ Ty::Named { .. }) => ty.clone(),
                _ => Ty::Unknown,
            },
            _ => Ty::basic(Basic::Int),
        };
        match count {
            0 | 1 => element,
            _ => Ty::Tuple(
                [index, element]
                    .map(|ty| Part {
                        name: None,
                        id: None,
                        ty,
                    })
                    .into(),
            ),
        }
    }
}

pub(crate) fn numbers() -> Ty {
    Ty::of(Basic::Range, vec![Ty::basic(Basic::Int)])
}

fn type_from(decl: &Decl, arguments: Vec<Ty>) -> Ty {
    match &decl.meaning {
        Meaning::Type(Nominal::Basic(basic)) => basic_type(*basic, arguments),
        _ => Ty::Named {
            id: decl.id,
            arguments: arguments.into(),
        },
    }
}
