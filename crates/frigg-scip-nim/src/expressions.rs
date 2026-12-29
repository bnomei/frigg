//! Finds out what the names in expressions mean, and which types the expressions have.

use std::sync::Arc;

use frigg_scip::{Name, SymbolKind};
use frigg_syntax::Node;

use crate::code::{UNKNOWN, as_routine};
use crate::engine::{
    Binding, Candidates, DeclRef, Engine, FieldRef, Mention, basic_type, only_type,
};
use crate::facts::{Pointer, RoutineKind, name_of};
use crate::lower::{list, literal, number};
use crate::overloads::{Argument, Chosen, Selection, cost, places, wanted};
use crate::project::{Answer, Question, Reach};
use crate::syntax::{Kind, NodeExt, normalized};
use crate::types::{
    Basic, Decl, Id, MAX_PARTS, Meaning, Nominal, Part, RoutineDecl, Signature, Ty,
};

/// Macros of the standard library that leave the names in their code what they are.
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

/// What the module `unittest` and packages that take its place call the parts of a test.
const TEST_WORDS: &[&str] = &["suite", "test", "setup", "teardown"];

/// More routines with the same name are not compared with what a parameter wants.
const MAX_ROUTINES: usize = 16;

/// An argument of a call.
struct Given<'t> {
    node: Node<'t>,
    /// `name = value`, or `name: value` for a field.
    name: Option<Node<'t>>,
    is_field: bool,
    is_block: bool,
    ty: Ty,
    is_read: bool,
    /// Whether it is only a value, as in `getAst(template(value))`, so that nothing can make a name
    /// of its code.
    is_value: bool,
    /// Whether a template makes a name of it for others.
    is_declared: bool,
    /// Whether it does not see all of these names.
    is_blind: bool,
}

/// What a call names.
struct Callee<'t, 'p> {
    /// Where the name is. Some operators are words, which are no names.
    node: Option<Node<'t>>,
    candidates: Candidates<'p>,
    /// The types in `name[types](...)`.
    explicit: Vec<Ty>,
    /// Whether the first argument is written before the name.
    has_receiver: bool,
}

/// What a name means where it is not called.
enum Pick<'p> {
    One(DeclRef<'p>),
    /// A value of one of these types.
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

    /// An argument that was looked at already.
    fn read(node: Node<'t>, ty: Ty) -> Self {
        Self {
            ty,
            is_read: true,
            ..Self::new(node)
        }
    }

    /// Whether a template can declare it.
    fn is_name(&self) -> bool {
        self.node.is_name() && !self.is_value
    }
}

fn is_name_like(node: Node<'_>) -> bool {
    node.is_name() || node.k() == Kind::Operator
}

/// Whether an argument follows the name of a call without parentheses.
fn is_bare(node: Node<'_>) -> bool {
    let list = node.parent().filter(|parent| parent.k() == Kind::Arguments);
    list.and_then(|list| list.children().next())
        .is_some_and(|first| first.is_named())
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
    /// Goes through an expression or a statement and returns the type of its value. A value that
    /// several enumerations have is not linked yet; [`value`](Self::value) does that.
    pub(crate) fn expr(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let is_loop = std::mem::take(&mut self.is_loop);
        self.was_iterator = false;
        let budget = self.budget();
        let ty = budget.deeper(|| self.read_expr(node, expected, is_loop));
        self.is_cut |= ty.is_none();
        ty.filter(Ty::is_small).unwrap_or(Ty::Unknown)
    }

    /// Like [`expr`](Self::expr), where nothing else can say what is meant.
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
            Kind::Bracket => return self.index(node),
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
                // They are looked up again where the template or generic routine is used.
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
            Kind::Concept => {}
            // What is in there is not what it looks like.
            Kind::Error => return Ty::Unknown,
            _ => {
                if let Some(ty) = self.literal(node) {
                    return ty;
                }
                if let Some(kind) = as_routine(node) {
                    return self.routine(node, kind);
                }
                // It can have a type, such as `12'big`, which a routine of the project reads.
                self.inside(node);
                return Ty::Unknown;
            }
        }
        Ty::Void
    }

    /// What the name in a node is, which takes as long as the name is.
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

    /// Says about a name that it could be one of the candidates.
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

    /// Links a name that stands for everything that it can mean, if that is only one thing.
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
            return match self.candidates(name, false).all.first() {
                Some((_, decl)) => self.value_type(decl),
                None => Ty::Unknown,
            };
        }
        let candidates = self.candidates(name, false);
        self.meaning(node, name, &candidates, expected)
    }

    /// Links a name that is not called, and returns its type.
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
                    true => Ty::Outside,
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
        // Something further outside that needs no arguments can be meant too.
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
            // Those of pure enumerations are used only if nothing else has the name.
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
        // Without arguments a template is called, and everything else is a value.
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
        // The parameter that this is for can still tell.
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

    /// The type of a routine as a value.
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

    /// Links the name of a value that several enumerations have, now that the type is known.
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
        // In `call a, b do:` the block belongs to the first call, but the tree says the second.
        let is_command = list.children().next().is_some_and(|first| first.is_named());
        if is_command
            && let Some(last) = parts.last().copied().filter(|last| last.k() == Kind::Call)
            && let Some(inner) = last.part(Kind::Arguments)
            && let Some(function) = last.field("function")
            && let [block] = inner.parts().collect::<Vec<_>>().as_slice()
            && block.k() == Kind::Do
            && inner
                .children()
                .next()
                .is_some_and(|first| first.k() == Kind::Do)
        {
            parts.pop();
            parts.extend([function, *block]);
        }
        let given = parts.into_iter().map(|part| match part.k() {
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
        });
        given.collect()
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

    /// Reads a call of anything that can stand before the arguments.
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

    /// Reads the call in `getAst(template(value))`. It only makes code, so the template declares
    /// nothing here, and its arguments are values of the macro.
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

    /// Reads `last-1`, which the grammar takes for `last(-1)`, and `last-1 == b` for `last(-1 == b)`.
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

    /// Whether a name stands for a value, and not for a routine or type.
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

    /// Finds the types in an expression without saying anything about its names.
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
            // Several modules have one, and all do the same.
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

    /// Calls something of which only the type is known.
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

    /// Reads an argument of which nothing special is known.
    fn read_plain(&mut self, given: &Given<'_>, expected: &Ty) -> Ty {
        let expected = expected.plain().clone();
        match given.is_block {
            true => self.block_code(given.node, &expected, Vec::new(), true),
            false => self.value(given.node, &expected),
        }
    }

    /// Goes through a block of code after a call. What it declares for the module stays.
    ///
    /// A template can put it where the call is. If that is not known, `can_be_open` says so: then
    /// the names in it can hide others in the code after it.
    fn block_code(
        &mut self,
        node: Node<'_>,
        expected: &Ty,
        names: Vec<(Name, Ty, Mention)>,
        can_be_open: bool,
    ) -> Ty {
        let around = std::mem::take(&mut self.found_items);
        self.open_scope();
        for (name, ty, mention) in names {
            self.bind(name, Binding::Implicit(ty, mention));
        }
        // What the code declares itself is in a scope of its own, because only that can be open.
        self.open_scope();
        let ty = self.value(node, expected);
        let declared = self.close_scope();
        self.close_scope();
        if can_be_open {
            self.hide(&declared);
        }
        let found = std::mem::replace(&mut self.found_items, around);
        // Every block around binds them again.
        if !self.budget().spend(16 * found.len()) {
            return ty;
        }
        for decl in found {
            self.bind(decl.name, Binding::Decl(DeclRef::Project(decl)));
            self.found_items.push(decl);
        }
        ty
    }

    /// From here on these names can mean something that is not known.
    fn hide(&mut self, names: &[Name]) {
        for name in names {
            // They lie apart in memory.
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

    /// Finds out what a call means, and goes through its arguments.
    fn invoke(
        &mut self,
        callee: Callee<'_, 'p>,
        given: Vec<Given<'_>>,
        expected: &Ty,
        is_loop: bool,
    ) -> Ty {
        let around = std::mem::take(&mut self.lent);
        let ty = self.choose(callee, given, expected, is_loop);
        let lent = std::mem::replace(&mut self.lent, around);
        self.hide(&lent);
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
                // A macro can use the name for something else, and if it is no routine after all
                // then the call means one that is further outside.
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
        let word = node.map_or("", |node| node.text(self.text));
        let is_test =
            TEST_WORDS.contains(&word) && candidates.all.iter().all(|(_, decl)| decl.is_library);
        if is_test
            && word == "setup"
            && let [code] = given.as_slice()
            && code.is_block
        {
            // The tests after it see what it declares.
            self.mention_callee(node, Mention::Outside);
            return self.value(code.node, UNKNOWN);
        }
        let (selection, arguments) =
            self.arrange(&candidates, &mut given, &explicit, is_loop, has_receiver);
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

    /// Reads the arguments whose types are needed to choose a routine, and chooses it. Also returns
    /// what it compared.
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
        // How many can take so many arguments, how many of them take each one as it is written, and
        // the last one with its places. The arguments can be calls too, down to any depth, so it
        // does not keep the places for all.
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
            // With one candidate the parameter says what is expected.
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
                let has_rival =
                    self.has_rival(&chosen, candidates, &arguments, explicit, has_receiver);
                Selection::One(chosen, !has_rival)
            }
            selection => selection,
        };
        (selection, arguments)
    }

    /// Remembers the arguments that a macro could make names of, which code after it can use.
    fn find_words(
        &mut self,
        candidates: &Candidates<'p>,
        selection: &Selection<'p>,
        given: &[Given<'_>],
    ) {
        let kind = |decl: &DeclRef<'p>| decl.routine().map(|routine| routine.kind);
        let could_declare = match selection {
            // What a template declares is known.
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

    /// The type of an argument that is read only when more is known about its parameters.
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

    /// Reads arguments when it is not known what is called, but maybe that it is one of several.
    fn read_unclear(&mut self, all: &[Chosen<'p>], given: Vec<Given<'_>>, is_test: bool) -> Ty {
        // An unknown macro could be meant if there is code after the call.
        let is_macro = !is_test && all.is_empty() && given.iter().any(|given| given.is_block);
        self.macros += u32::from(is_macro);
        let hidden = self.hidden(&given);
        for argument in given.iter().filter(|given| !given.is_read) {
            if argument.is_block || argument.is_blind {
                let names = self.hidden_from(argument, &hidden);
                let can_be_open = argument.is_block && !is_test;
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

    /// Reads the arguments of a routine, and returns the type of the result.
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
        if is_certain {
            if is_meta && self.has_template(given) {
                // It can use the template that it gets for all other arguments.
                let names = given.iter_mut().filter(|given| given.is_name());
                names.for_each(|given| self.hide_given(given));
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
                // The name of something that the command line defines.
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
                self.read_untyped(node, word, routine, &decl, given, names)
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

    /// Some templates declare what an argument says, for the code around their call.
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
                Some(is_inner) if !given.is_read => self.declare_given(given, is_inner),
                None if !routine.hides.contains(&place) => {}
                _ => self.hide_given(given),
            }
        }
    }

    /// Whether one of the arguments is a template that declares something.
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

    /// The names that a template makes of arguments, if there is an argument that does not see all.
    fn hidden(&self, given: &[Given<'_>]) -> Vec<Name> {
        let is_needed = given.iter().any(|given| given.is_blind);
        let declared = given.iter().filter(|given| is_needed && given.is_declared);
        declared.map(|given| self.name_in(given.node)).collect()
    }

    /// Those that this one may not see. They can mean something else in it.
    fn hidden_from(&self, given: &Given<'_>, hidden: &[Name]) -> Vec<(Name, Ty, Mention)> {
        match given.is_blind && self.budget().spend(8 * hidden.len()) {
            true => hidden
                .iter()
                .map(|name| (*name, Ty::Unknown, Mention::Open))
                .collect(),
            false => Vec::new(),
        }
    }

    fn declare_given(&mut self, given: &mut Given<'_>, is_inner: bool) {
        (given.is_read, given.is_declared) = (true, true);
        self.declare_local(given.node, SymbolKind::Variable, Ty::Unknown, false);
        if is_inner {
            self.lent.push(self.name_in(given.node));
        }
    }

    fn hide_given(&mut self, given: &mut Given<'_>) {
        let candidates = self.candidates(self.name_in(given.node), true);
        let is_known = !candidates.all.is_empty() || candidates.implicit.is_some();
        if !given.is_read && !is_known && !candidates.is_open {
            // Whatever uses the name after this means it.
            self.declare_given(given, false);
            return;
        }
        given.is_read = true;
        self.mention(given.node, Mention::Open);
        self.hide(&[self.name_in(given.node)]);
    }

    /// Hides what the code of a template declares around its call.
    fn hide_injected(&mut self, decl: &Decl) {
        if let Some(routine) = decl.routine().filter(|_| !decl.is_library) {
            self.is_cut |= routine.is_vast;
            self.hide(&routine.injects);
        }
    }

    /// Hides whatever could be declared around a call if it is not clear what is called.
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

    /// Declares what every routine declares that an unclear call could mean, and hides what only
    /// some of them do.
    fn declare_all(
        &mut self,
        candidates: &Candidates<'p>,
        arguments: &[Argument],
        given: &mut [Given<'_>],
    ) {
        self.hide_all(candidates, &mut []);
        // Whether each argument is declared by all, whether only for the code that they get, and
        // whether one of them does something with it.
        let found = given.iter().map(|given| (!given.is_read, false, false));
        let mut found = found.collect::<Vec<_>>();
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
            can_be_any = false;
            for ((given, place), found) in given.iter_mut().zip(&places).zip(&mut found) {
                let place = *place as u32;
                given.is_blind |= routine.blind.binary_search(&place).is_ok();
                if given.is_name() && self.budget().spend(1 + routine.hides.len() / 8) {
                    let declares = routine.declares(place);
                    found.0 &= declares.is_some();
                    found.1 |= declares == Some(true);
                    found.2 |= declares.is_some() || routine.hides.contains(&place);
                }
            }
        }
        for (given, (is_declared, is_inner, can_be)) in given.iter_mut().zip(found) {
            match can_be || can_be_any && given.is_name() {
                true if is_declared && can_be => self.declare_given(given, is_inner),
                true => self.hide_given(given),
                false => {}
            }
        }
    }

    /// Reads code that a template or macro gets as it is, for which `names` are declared too.
    fn read_untyped(
        &mut self,
        node: Node<'_>,
        word: &str,
        routine: &RoutineDecl,
        decl: &DeclRef<'p>,
        given: &[Given<'_>],
        mut names: Vec<(Name, Ty, Mention)>,
    ) -> Ty {
        if routine.kind == RoutineKind::Macro {
            if word == "quote" {
                // Everything is meant for another place, except for what has backticks.
                for name in node.descendants().filter(|part| part.k() == Kind::Quoted) {
                    if name.parts().count() == 1 {
                        self.value(name, UNKNOWN);
                    }
                }
                return Ty::Unknown;
            }
            if matches!(word, "with" | "dup") {
                // The calls in it can be more of them.
                let ty = self.budget().deeper(|| self.with_receiver(node, given));
                self.is_cut |= ty.is_none();
                return ty.unwrap_or(Ty::Unknown);
            }
        }
        let mention = match decl.is_library {
            true => Mention::Outside,
            false => Mention::Open,
        };
        if !self.budget().spend(routine.injects.len()) {
            return Ty::Unknown;
        }
        let first = given.first().map_or(Ty::Unknown, |given| given.ty.clone());
        let injected = routine.injects.iter().map(|name| {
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
            // The template can call it, and then a value with the same name is not meant.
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
        let ty = self.block_code(node, UNKNOWN, names, !decl.is_library);
        self.macros -= u32::from(!is_plain);
        ty
    }

    /// Reads the calls in `with value: call(argument)`, which get the value as their first argument.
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
            // In `dup` the sign `_` can say where the value goes.
            let has_place = own.iter().any(|given| given.node.k() == Kind::Blank);
            let mut all = Vec::new();
            all.extend((!has_place).then(|| Given::read(value, ty.clone())));
            all.extend(own);
            self.call_named(function, Vec::new(), all, UNKNOWN, false);
        }
        ty
    }

    /// The results of routines whose declaration does not say it.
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

    /// Whether a variable is still one after it was converted to a type. It is if that changes
    /// nothing in memory.
    fn is_still_variable(&self, value: &Ty, ty: &Ty) -> bool {
        let Ty::Var(value) = value else {
            return false;
        };
        let (value, ty) = (self.in_memory(value), self.in_memory(ty));
        let is_object = |ty: &Ty| matches!(self.object(ty).0, Ty::Named { .. });
        value == ty || is_object(&value) && is_object(&ty)
    }

    /// Links the name of a field that belongs to a value of this type, and returns its type.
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

    /// Says about a name that it belongs to something that is not known.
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
                self.mention(left, Mention::Outside);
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
            // A routine is meant if the field is none or not there, but nobody knows whether it is.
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
            // Nothing from outside has a member that the project declares.
            let is_outside = self.expanded(ty.plain()) == Ty::Outside;
            let is_member =
                !is_outside && matches!(self.ask(Question::IsMember(name)), Some(Answer::Yes));
            if is_member || (given.is_none() && candidates.is_open) {
                match candidates.all.iter().any(|(_, decl)| !decl.is_library) || is_member {
                    true => self.mention(right, Mention::Open),
                    false => self.mention(right, Mention::Outside),
                }
                self.call_value(UNKNOWN, given.unwrap_or_default());
                return if is_outside { Ty::Outside } else { Ty::Unknown };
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

    /// The module that is meant before a dot.
    fn module_of(&mut self, node: Node<'_>) -> Option<Option<crate::project::ModuleAnswer>> {
        if !node.is_name() {
            return None;
        }
        let name = self.name_in(node);
        let module = self.module(name)?;
        let candidates = self.candidates(name, false);
        // The own name of a module comes after everything that it declares.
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
                // The routine is meant if the field is not there.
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
        let expected = self.value(left, UNKNOWN);
        self.value(right, expected.plain());
    }

    /// Whether it is `a .. b`, or one of the signs that start like it.
    fn is_slice(&self, node: Node<'_>) -> bool {
        let sign = node.field("operator").filter(|_| node.k() == Kind::Infix);
        sign.is_some_and(|sign| sign.text(self.text).starts_with(".."))
    }

    /// `value[index]`, or `name[types]`.
    fn index(&mut self, node: Node<'_>) -> Ty {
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
        // The first type of `array` and `Table` is that of the index.
        let expected = match &plain {
            Ty::Basic {
                kind: Basic::Array,
                arguments,
            }
            | Ty::Named { arguments, .. } => arguments.first().cloned().unwrap_or(Ty::Unknown),
            _ => Ty::Unknown,
        };
        let mut given = vec![Given::read(node, ty.clone())];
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
            // An object that has no name, only the reference to it.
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
                let candidates = self.candidates(Name::of("[]"), true);
                let callee = Callee {
                    node: None,
                    candidates,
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

    /// `value{index}`, which is what a routine of the name `{}` makes of it.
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
            "=>" => return self.arrow(left, sign, right, expected),
            "->" => {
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
                // Values of enumerations get their type from the other side.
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
            // Only this makes a `seq` of an array.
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

    /// The type of the first part that shows one.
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
            // `{'a'..'z'}` has the values between them.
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
        // `[A: 1, B: 2]` has an index that is no number.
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

    /// What a loop with `count` variables gets from an expression.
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

    /// What the iterators `items` and `pairs` give for a value. Nobody can change that, also if
    /// the value is a variable.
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

/// The type of the numbers from 0 to the length of an array.
pub(crate) fn numbers() -> Ty {
    Ty::of(Basic::Range, vec![Ty::basic(Basic::Int)])
}

/// The type that a declaration stands for.
fn type_from(decl: &Decl, arguments: Vec<Ty>) -> Ty {
    match &decl.meaning {
        Meaning::Type(Nominal::Basic(basic)) => basic_type(*basic, arguments),
        _ => Ty::Named {
            id: decl.id,
            arguments: arguments.into(),
        },
    }
}
