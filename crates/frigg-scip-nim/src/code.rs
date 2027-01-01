//! Binds Nim declarations in source order and tracks statement scopes.
//! [`crate::expressions`] handles expression types and references.

use std::rc::Rc;
use std::sync::Arc;

use frigg_scip::{Name, SymbolKind};
use frigg_syntax::Node;

use crate::engine::{Again, Binding, DeclRef, Defined, Engine, Frame, Guard, Mention};
use crate::facts::{Body, Branch, Facts, Generic, Item, RoutineKind, What, name_of};
use crate::lower::{Lower, PRAGMAS, count_of_all, has_pragma, list, plain_path, routine_kind};
use crate::project::{Answer, Question, address};
use crate::syntax::{Kind, NodeExt, normalized};
use crate::types::{Basic, Decl, Id, Meaning, Nominal, ParameterDecl, Signature, Ty};

pub(crate) const UNKNOWN: &Ty = &Ty::Unknown;

/// Reserve the high bit for routine-local `when` IDs.
const INNER_WHENS: u32 = 1 << 31;

impl<'a, 'p> Engine<'a, 'p> {
    pub(crate) fn read(&mut self, root: Node<'_>, facts: &'a Facts) {
        let Some(file) = self.file else {
            return;
        };
        if !self.budget().spend(file.keys.len()) {
            return;
        }
        let mut keys = file.keys.iter();
        for (item, decl) in facts.items.iter().zip(file.decls) {
            item.names(&mut |_, name| {
                if let Some(key) = keys.next() {
                    self.ids.insert(address(name), Id::Key(*key));
                }
            });
            self.items.insert(item.name.at.start, (item, decl));
        }
        for (item, decl) in facts.items.iter().zip(file.decls) {
            self.define_item(item, decl);
        }
        self.expr(root, UNKNOWN);
    }

    /// Infer a type from an isolated declaration rather than a complete file.
    pub(crate) fn type_in(
        &mut self,
        root: Node<'_>,
        generics: &[Generic],
        parameters: &[ParameterDecl],
    ) -> Ty {
        for generic in generics {
            let unknown = Id::Local(u32::MAX);
            let decl = self.local_decl(unknown, generic.name.name(), Meaning::Generic);
            self.bind_decl(decl);
        }
        for parameter in parameters {
            self.bind_parameter(parameter, parameter.ty.clone());
        }
        let Some(node) = root.parts().next() else {
            return Ty::Unknown;
        };
        let code = match node.part(Kind::Variable) {
            Some(variable) => variable.field("value"),
            None => node.field("body"),
        };
        // In a one-statement `auto` factory the assignment itself is void,
        // but `result = iterator(): T = ...` supplies an explicit signature.
        if matches!(node.k(), Kind::Proc | Kind::Func)
            && let Some(body) = code
            && let Some(assignment) = body.part(Kind::Assignment)
            && body.parts().nth(1).is_none()
            && !root.has_error()
            && node.part(Kind::Pragmas).is_none()
            && node
                .field("return_type")
                .is_some_and(|ty| ty.text(self.text) == "auto")
            && let Some(left) = assignment.field("left")
            && left.k() == Kind::Identifier
            && self.name_in(left) == Name::of("result")
            && !parameters.iter().any(|p| p.name == Name::of("result"))
            && let Some(value) = assignment.field("right")
            && value.k() == Kind::IteratorValue
            && value.field("body").is_some()
            && value.part(Kind::Pragmas).is_none()
            && let Ty::Routine(signature) = self.item_type(value)
            && signature.parameters.is_empty()
        {
            // Only share a concrete element type, not an unresolved constraint.
            let concrete = match &signature.result {
                Ty::Basic { kind, arguments } => {
                    arguments.is_empty()
                        && !kind.is_class()
                        && !matches!(kind, Basic::Typed | Basic::Untyped)
                }
                _ => false,
            };
            if concrete {
                return Ty::Routine(signature);
            }
        }
        code.map_or(Ty::Unknown, |code| self.expr(code, UNKNOWN))
    }

    fn bind_decl(&mut self, decl: DeclRef<'p>) {
        self.bind(decl.name, Binding::Decl(decl));
    }

    fn bind_parameter(&mut self, parameter: &ParameterDecl, ty: Ty) {
        // Inside the routine, `varargs[T]` behaves like `openArray[T]`.
        let ty = match ty {
            Ty::Basic {
                kind: Basic::Varargs,
                arguments,
            } => Ty::Basic {
                kind: Basic::OpenArray,
                arguments,
            },
            ty => ty,
        };
        let is_var = parameter.is_sink;
        let decl = self.local_decl(parameter.id, parameter.name, Meaning::Value { ty, is_var });
        self.bind_decl(decl);
    }

    pub(crate) fn local_decl(&self, id: Id, name: Name, meaning: Meaning) -> DeclRef<'p> {
        DeclRef::Local(Rc::new(Decl {
            id,
            name,
            home: self.home(),
            is_exported: false,
            is_library: false,
            is_maybe: false,
            is_generic: false,
            meaning,
        }))
    }

    pub(crate) fn declare_local(
        &mut self,
        node: Node<'_>,
        kind: SymbolKind,
        ty: Ty,
        is_var: bool,
    ) -> Option<Id> {
        let node = match node.k() {
            Kind::Exported => node.parts().next()?,
            _ => node,
        };
        if !node.is_name() || self.placeholder(node) {
            return None;
        }
        let name = self.name_in(node);
        let twin = self.twin(name).map(|twin| (twin.id, twin.meaning.clone()));
        let (id, twin) = match twin {
            Some((id, meaning)) => (id, Some(meaning)),
            None => (self.new_local(), None),
        };
        self.define(node, id, kind, &ty);
        let mut meaning = Meaning::Value { ty, is_var };
        twin.into_iter()
            .for_each(|twin| meaning.join(&twin, self.budget()));
        let decl = self.local_decl(id, name, meaning);
        self.bind_decl(decl);
        Some(id)
    }

    pub(crate) fn define(&mut self, node: Node<'_>, id: Id, kind: SymbolKind, ty: &Ty) {
        let range = node.name_range();
        self.define_at((range.start as u32, range.end as u32), id, kind, ty);
    }

    pub(crate) fn define_at(&mut self, at: (u32, u32), id: Id, kind: SymbolKind, ty: &Ty) {
        if !self.is_silent {
            self.defined.push(Defined {
                at,
                id,
                kind,
                of_type: self.key_of(ty),
                implements: Vec::new(),
            });
        }
    }

    /// Template substitution also applies to names in declaration position.
    pub(crate) fn placeholder(&mut self, node: Node<'_>) -> bool {
        if self.placeholders.is_empty() {
            return false;
        }
        let parts = match node.k() {
            Kind::Quoted => node.parts().collect(),
            _ => vec![node],
        };
        let is_composed = parts.len() > 1;
        let mut is_any = false;
        for part in parts {
            if let Some(id) = self.placeholder_id(self.name_in(part)) {
                is_any = true;
                match is_composed {
                    true => self.mention(part, Mention::Refer(id)),
                    false => self.mention(node, Mention::Refer(id)),
                }
            }
        }
        is_any
    }

    fn placeholder_id(&self, name: Name) -> Option<Id> {
        if !self.budget().spend(self.placeholders.len() / 8) {
            return None;
        }
        let mut names = self.placeholders.iter().rev();
        names.find(|(known, _)| *known == name).map(|(_, id)| *id)
    }

    // ---- statements ----

    /// Only the final statement can supply the block's value.
    pub(crate) fn statements(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let mut last = Ty::Void;
        let mut parts = node.parts().peekable();
        while let Some(part) = parts.next() {
            let is_last = parts.peek().is_none();
            last = self.expr(part, if is_last { expected } else { UNKNOWN });
        }
        last
    }

    pub(crate) fn inside(&mut self, node: Node<'_>) {
        for part in node.parts() {
            self.expr(part, UNKNOWN);
        }
    }

    pub(crate) fn scoped<T>(&mut self, inner: impl FnOnce(&mut Self) -> T) -> T {
        self.open_scope();
        let result = inner(self);
        self.close_scope();
        result
    }

    pub(crate) fn section(&mut self, node: Node<'_>, kind: Kind) {
        for variable in node.parts().filter(|part| part.k() == Kind::Variable) {
            let value = variable.field("value");
            // In a parenthesized condition the grammar can attach the final
            // expression to the initializer as a command argument. Only split
            // a single bare test aligned with the declaration on a later line.
            if let Some(call) = value.filter(|value| value.k() == Kind::Call)
                && let Some(group) = node.parent()
                && group.k() == Kind::Parenthesized
                && group.field_name() == Some("condition")
                && !group.has_error()
                && group.parts().nth(1).is_none()
                && let Some(head) = call.field("function")
                && let Some(args) = call.part(Kind::Arguments)
                && let Some(test) = args.parts().next()
                && test.byte_range() == args.byte_range()
                && (test.is_name()
                    || test.k() == Kind::Infix && test.field("left").is_some_and(NodeExt::is_name))
                && test.start_position().row > head.end_position().row
                && test.start_position().column == node.start_position().column
            {
                self.variable(variable, kind, Some(head));
                self.value(test, UNKNOWN);
            } else {
                self.variable(variable, kind, value);
            }
        }
    }

    fn variable(&mut self, node: Node<'_>, section: Kind, initializer: Option<Node<'_>>) {
        let names = node.part(Kind::Symbols);
        let symbols = names.into_iter().flat_map(NodeExt::parts);
        let first = symbols.filter_map(|symbol| symbol.field("name")).next();
        let is_item = first.is_some_and(|name| self.item(name).is_some());
        let written = node.field("type").map(|ty| match is_item {
            true => self.item_type(ty),
            false => self.type_of(ty),
        });
        let expected = written.as_ref().unwrap_or(UNKNOWN);
        let value = initializer.map(|value| self.value(value, expected));
        let (Some(names), budget) = (names, self.budget()) else {
            return;
        };
        for symbol in names.parts() {
            symbol
                .part(Kind::Pragmas)
                .into_iter()
                .for_each(|list| self.pragmas(list));
        }
        let ty = match written {
            Some(ty) if ty != Ty::Unknown => ty,
            // Numeric constants retain literal overload matching.
            _ => match value {
                Some(Ty::Number(number)) if section == Kind::Const => Ty::Number(number),
                value => value.map_or(Ty::Unknown, |value| value.of_variable()),
            },
        };
        let mut found = Vec::new();
        Lower::new(self.text, budget).variable_names(
            names,
            &mut Vec::new(),
            &mut |_, name, path| {
                found.push((name, path.to_vec()));
            },
        );
        // Read `let arg = arg` before the new local shadows the macro parameter.
        let mut alias = if !self.splice_objects.is_empty()
            && section == Kind::Let
            && self.macros == 0
            && self.branches.is_empty()
            && self.placeholders.is_empty()
            && !node.has_error()
            && node.field("type").is_none()
            && let [(name, path)] = found.as_slice()
            && name.k() == Kind::Identifier
            && path.is_empty()
            && !names
                .parts()
                .any(|symbol| symbol.part(Kind::Pragmas).is_some())
            && let Some(source) = initializer
            && source.k() == Kind::Identifier
        {
            let candidates = self.candidates(self.name_in(source), false);
            self.splice_object(&candidates)
        } else {
            None
        };
        for (name, path) in found {
            let ty = path
                .iter()
                .fold(ty.clone(), |ty, position| self.part(&ty, *position));
            if let Some((_, decl)) = self.item(name) {
                // Full source can refine initializers omitted from project facts.
                if matches!(&decl.meaning, Meaning::Value { ty: known, .. } if known.is_unknown())
                    || matches!(ty, Ty::Tuple(_))
                {
                    self.infer(decl.id, ty);
                }
                if !self.branches.is_empty() {
                    self.read_items.insert(decl.id);
                } else if section == Kind::Const && self.macros == 0 {
                    self.constants.insert(decl.id);
                }
                self.found_items.push(decl);
                self.bind_decl(DeclRef::Project(decl));
                continue;
            }
            let kind = match section {
                Kind::Const => SymbolKind::Constant,
                _ => SymbolKind::Variable,
            };
            let id = self.declare_local(name, kind, ty, section == Kind::Var);
            if let (Some(id), Some(object)) = (id, alias.take()) {
                self.splice_objects.insert(id, object);
            }
        }
    }

    pub(crate) fn item(&self, name: Node<'_>) -> Option<(&'a Item, &'p Decl)> {
        let name = match name.k() {
            Kind::Exported => name.parts().next()?,
            _ => name,
        };
        self.items.get(&(name.name_range().start as u32)).copied()
    }

    fn local_items(&mut self, node: Node<'_>) -> Vec<Item> {
        let mut items = Vec::new();
        Lower::new(self.text, self.budget()).items(node, &mut items);
        items
    }

    fn give_ids(&mut self, item: &Item) {
        item.names(&mut |_, name| {
            let id = self.new_local();
            self.ids.insert(address(name), id);
        });
    }

    fn forget_ids(&mut self, item: &Item) {
        item.names(&mut |_, name| _ = self.ids.remove(&address(name)));
    }

    fn local_item(&mut self, item: &Item) -> DeclRef<'p> {
        let mut members = Vec::new();
        let mut decl = self.declaration(item, &mut members);
        self.declare_through(item, &mut decl);
        let decl = self.add_local(decl, members);
        self.define_item(item, &decl);
        DeclRef::Local(decl)
    }

    fn local_values(&mut self, item: &Item, of: Id) {
        let What::Type(Body::Enum { values, is_pure }) = &item.what else {
            return;
        };
        for value in values {
            let Some(id) = self.ids.get(&address(value)).copied() else {
                continue;
            };
            let ty = Ty::Named {
                id: of,
                arguments: Arc::default(),
            };
            let is_pure = *is_pure;
            let decl = self.local_decl(id, value.name(), Meaning::EnumValue { ty, is_pure });
            self.bind_decl(decl);
        }
    }

    /// Type names are visible throughout their section, including forward references.
    pub(crate) fn type_section(&mut self, section: Node<'_>) {
        let nodes = section
            .parts()
            .filter(|part| part.k() == Kind::TypeDeclaration);
        let nodes = nodes.collect::<Vec<_>>();
        let mut is_local = false;
        for name in nodes
            .iter()
            .filter_map(|node| node.part(Kind::TypeSymbol)?.field("name"))
        {
            match self.item(name) {
                Some((_, decl)) => {
                    self.read_items.insert(decl.id);
                    self.found_items.push(decl);
                    self.bind_decl(DeclRef::Project(decl));
                }
                None => is_local = true,
            }
        }
        let items = match is_local {
            true => self.local_items(section),
            false => Vec::new(),
        };
        for item in &items {
            self.give_ids(item);
            let name = item.name.name();
            let id = self.ids.get(&address(&item.name)).copied();
            if let Some(id) = id.filter(|_| self.placeholder_id(name).is_none()) {
                let decl = self.local_decl(id, name, Meaning::Type(Nominal::Unknown));
                self.bind_decl(decl);
                self.local_values(item, id);
            }
        }
        for item in &items {
            self.local_item(item);
        }
        for node in nodes {
            let name = node
                .part(Kind::TypeSymbol)
                .and_then(|head| head.field("name"));
            let item = name.and_then(|name| self.item(name)).map(|(item, _)| item);
            let start = node.byte_range().start as u32;
            let own = items.partition_point(|item| item.name.at.start < start);
            self.open_scope();
            self.type_declaration(node, item.or(items.get(own)));
            self.close_scope();
        }
        for item in &items {
            self.forget_ids(item);
        }
    }

    fn type_declaration(&mut self, node: Node<'_>, item: Option<&Item>) {
        if let Some(head) = node.part(Kind::TypeSymbol) {
            head.field("name")
                .into_iter()
                .for_each(|name| _ = self.placeholder(name));
            item.into_iter().for_each(|item| self.bind_generics(item));
            self.generic_types(head.part(Kind::Generics));
            head.part(Kind::Pragmas)
                .into_iter()
                .for_each(|list| self.pragmas(list));
        }
        for part in node.parts().filter(|part| part.k() != Kind::TypeSymbol) {
            self.type_names(part);
        }
    }

    fn bind_generics(&mut self, item: &Item) {
        for generic in &item.generics {
            if let Some(id) = self.ids.get(&address(&generic.name)).copied() {
                let decl = self.local_decl(id, generic.name.name(), Meaning::Generic);
                self.bind_decl(decl);
            }
        }
    }

    /// Resolve generic constraints such as `T: int`.
    fn generic_types(&mut self, list: Option<Node<'_>>) {
        for part in list.into_iter().flat_map(NodeExt::parts) {
            part.field("type")
                .into_iter()
                .for_each(|ty| self.type_names(ty));
            part.field("value")
                .into_iter()
                .for_each(|ty| self.type_names(ty));
        }
    }

    // ---- routines ----

    pub(crate) fn routine(&mut self, node: Node<'_>, kind: RoutineKind) -> Ty {
        let Some(name) = node.field("name") else {
            return Ty::Unknown;
        };
        if let Some((item, decl)) = self.item(name) {
            self.found_items.push(decl);
            self.bind_decl(DeclRef::Project(decl));
            self.routine_code(node, kind, item, decl);
            return Ty::Void;
        }
        for item in self.local_items(node) {
            self.give_ids(&item);
            let decl = self.local_item(&item);
            if !self.placeholder(name) {
                self.bind_decl(decl.clone());
            }
            self.routine_code(node, kind, &item, &decl);
            self.forget_ids(&item);
        }
        Ty::Void
    }

    fn routine_code(&mut self, node: Node<'_>, kind: RoutineKind, item: &Item, decl: &Decl) {
        let Meaning::Routine(routine) = &decl.meaning else {
            return;
        };
        let around = self.placeholders.len();
        let was = (self.again, self.is_dirty);
        self.again = self.again.max(self.again_in(routine));
        if kind == RoutineKind::Template {
            let mut lists = node.children().filter(|part| part.k() == Kind::Pragmas);
            self.is_dirty |= lists.any(|list| has_pragma(list, "dirty", self.text));
        }
        self.open_scope();
        self.bind_generics(item);
        self.generic_types(node.field("generic_parameters"));
        for list in node.children().filter(|part| part.k() == Kind::Pragmas) {
            self.pragmas(list);
        }
        let node_type = match kind {
            RoutineKind::Macro => self.named_type("NimNode"),
            _ => Ty::Unknown,
        };
        let parameters = node
            .field("parameters")
            .into_iter()
            .flat_map(NodeExt::parts);
        let mut unions = Vec::new();
        let mut bound = 0;
        for part in parameters.filter(|part| part.k() == Kind::Parameter) {
            let written = part.field("type").map(|ty| self.item_type(ty));
            if let Some(value) = part.field("value") {
                let known = routine.parameters.get(bound);
                let ty = known.map_or(Ty::Unknown, |known| known.ty.with(&[], self.budget()));
                self.value(value, &ty);
            }
            // Later parameters can reference earlier values and use `typedesc` names as types.
            let count = part
                .part(Kind::Symbols)
                .map_or(0, |names| names.parts().count());
            for parameter in routine.parameters.iter().skip(bound).take(count) {
                // Macro code sees NimNode. Only a splice can use the original
                // explicit annotation, never a type inferred from a default.
                if kind == RoutineKind::Macro
                    && !part.has_error()
                    && let Some(object @ Ty::Named { id, arguments }) = &written
                    && arguments.is_empty()
                    && object == &parameter.ty
                    && let Some(decl) = self.type_decl(*id)
                    && !decl.is_library
                    && !decl.is_maybe
                    && !decl.is_generic
                    && matches!(decl.meaning, Meaning::Type(Nominal::Object { .. }))
                {
                    self.splice_objects
                        .insert(parameter.id, (parameter.id, object.clone()));
                }
                let ty = match (&parameter.ty, kind) {
                    (Ty::Typedesc(_), _) => Ty::Typedesc(Ty::Unknown.into()),
                    (_, RoutineKind::Macro) => node_type.clone(),
                    (ty, _) => ty.with(&[], self.budget()),
                };
                let ty = match ty {
                    Ty::Basic {
                        kind: Basic::Untyped | Basic::Typed | Basic::Auto,
                        ..
                    } => Ty::Unknown,
                    ty => ty,
                };
                if matches!(ty, Ty::Or(_))
                    && !routine.is_meta()
                    && !part.has_error()
                    && written.as_ref() == Some(&ty)
                {
                    unions.push(parameter.id);
                    self.union_parameters.insert(parameter.id, ty.clone());
                }
                self.bind_parameter(parameter, ty);
            }
            bound += count;
        }
        node.field("return_type")
            .into_iter()
            .for_each(|ty| _ = self.item_type(ty));
        if kind == RoutineKind::Template {
            let parameters = routine.parameters.iter();
            self.placeholders
                .extend(parameters.map(|parameter| (parameter.name, parameter.id)));
        }
        if let Some(body) = node.field("body") {
            if kind == RoutineKind::Template && self.is_dirty && !decl.is_exported {
                let captures = match self.frames.len() {
                    0 if !routine.declares_any() => self.main_captures(node, decl),
                    1 if was.0 == Again::Never && routine.parameters.is_empty() => {
                        self.parameter_captures(node, decl)
                    }
                    _ => None,
                };
                for (name, (id, ty)) in captures.into_iter().flatten() {
                    self.bind(name, Binding::Implicit(ty, Mention::Refer(id)));
                }
            }
            let result = match kind {
                RoutineKind::Macro => node_type,
                _ => self.awaited(node, routine.result.with(&[], self.budget())),
            };
            self.body(body, kind, result);
        }
        for id in unions {
            self.union_parameters.remove(&id);
        }
        self.close_scope();
        self.placeholders.truncate(around);
        (self.again, self.is_dirty) = was;
    }

    fn body(&mut self, body: Node<'_>, kind: RoutineKind, result: Ty) -> Ty {
        let has_result = !matches!(kind, RoutineKind::Template | RoutineKind::Iterator);
        if has_result && result != Ty::Void {
            // `result` is local and typed, but has no written declaration to link to.
            let binding = Binding::Implicit(result.clone().var(), Mention::Open);
            self.bind(name_of("result"), binding);
        }
        let splice = if kind == RoutineKind::Template && self.is_dirty && self.frames.is_empty() {
            self.unique_splice(body)
        } else {
            None
        };
        self.frames.push(Frame {
            result: result.clone(),
            splice,
        });
        let ty = self.scoped(|engine| engine.value(body, &result));
        self.frames.pop();
        ty
    }

    /// Recover the body result type before `async` wraps it in a future.
    fn awaited(&self, node: Node<'_>, result: Ty) -> Ty {
        let lists = node.children().filter(|part| part.k() == Kind::Pragmas);
        let is_async = lists
            .clone()
            .any(|list| has_pragma(list, "async", self.text));
        // Raw async bodies return the future directly.
        let is_raw = is_async
            && lists
                .clone()
                .any(|list| list.text(self.text).contains("raw"));
        match result.plain() {
            _ if is_raw => Ty::Unknown,
            Ty::Named { arguments, .. } if is_async => {
                arguments.first().map_or(Ty::Void, Ty::clone)
            }
            _ => result,
        }
    }

    fn named_type(&mut self, name: &str) -> Ty {
        self.ty(&crate::facts::TypeCode::Name(name_of(name)))
    }

    /// Infer untyped lambda parameters from the expected signature.
    pub(crate) fn lambda(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let signature = match self.expanded(expected.plain()) {
            Ty::Routine(signature) => Some(signature),
            _ => None,
        };
        let wanted = |position: usize| {
            let signature = signature.as_ref()?;
            signature
                .parameters
                .get(position)
                .map(|ty| ty.plain().clone())
        };
        self.open_scope();
        let mut parameters = Vec::new();
        let list = node
            .field("parameters")
            .into_iter()
            .flat_map(NodeExt::parts);
        for part in list.filter(|part| part.k() == Kind::Parameter) {
            let code = part.field("type");
            let code = code.map(|ty| Lower::new(self.text, self.budget()).type_code(ty));
            let is_sink = code.is_some_and(|code| self.is_sink(&code));
            let written = part.field("type").map(|ty| self.type_of(ty));
            let value = part.field("value").map(|value| self.value(value, UNKNOWN));
            let written = written.or(value.map(|value| value.of_variable()));
            let names = part
                .part(Kind::Symbols)
                .into_iter()
                .flat_map(NodeExt::parts);
            for name in names.filter_map(|symbol| symbol.field("name")) {
                let ty = written.clone().or_else(|| wanted(parameters.len()));
                let ty = ty.unwrap_or(Ty::Unknown);
                parameters.push(ty.clone());
                self.declare_local(name, SymbolKind::Parameter, ty, is_sink);
            }
        }
        let written = node.field("return_type").map(|ty| self.type_of(ty));
        for list in node.children().filter(|part| part.k() == Kind::Pragmas) {
            self.pragmas(list);
        }
        let expected = signature.as_ref().map(|signature| signature.result.clone());
        let is_block = node.k() == Kind::Do;
        let result = match (&written, expected) {
            (Some(ty), _) => ty.clone(),
            (None, Some(ty)) if is_block => ty,
            _ => Ty::Void,
        };
        let kind = match node.k() {
            Kind::IteratorValue => RoutineKind::Iterator,
            _ => RoutineKind::Proc,
        };
        let code = Lower::new(self.text, self.budget()).macros(node);
        let result = self.changed(result, &code);
        let inner = self.awaited(node, result.clone());
        let found = node.field("body").map(|body| self.body(body, kind, inner));
        self.close_scope();
        Ty::Routine(
            Signature {
                parameters,
                result: match result {
                    Ty::Unknown => found.map_or(Ty::Unknown, |found| found.of_variable()),
                    result => result,
                },
                is_iterator: kind == RoutineKind::Iterator,
            }
            .into(),
        )
    }

    // ---- control flow ----

    /// Use the first known branch type for `if`, `case` and `try` expressions.
    pub(crate) fn choice(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let selector = node.field("value").filter(|_| node.k() == Kind::Case);
        let selector = selector.map_or(Ty::Unknown, |value| self.value(value, UNKNOWN));
        let mut found = Ty::Unknown;
        let mut add = |ty: Ty| {
            if found == Ty::Unknown && !matches!(ty, Ty::Void | Ty::Nil) {
                found = ty;
            }
        };
        // The grammar stores the initial `if` and `try` bodies directly on the parent.
        self.open_scope();
        for part in node.parts() {
            match (part.field_name(), part.k()) {
                (Some("condition"), _) => _ = self.value(part, UNKNOWN),
                (Some("consequence" | "body"), _) => add(self.value(part, expected)),
                _ => {}
            }
        }
        self.close_scope();
        for branch in node.parts() {
            let is_branch = matches!(
                branch.k(),
                Kind::ElifBranch
                    | Kind::ElseBranch
                    | Kind::OfBranch
                    | Kind::ExceptBranch
                    | Kind::FinallyBranch
            );
            if !is_branch {
                continue;
            }
            self.open_scope();
            for part in branch.parts() {
                match part.field_name() {
                    Some("condition") => _ = self.value(part, UNKNOWN),
                    Some("values") => match branch.k() {
                        Kind::ExceptBranch => self.exceptions(part),
                        _ => {
                            for value in list(part) {
                                self.value(value, &selector);
                            }
                        }
                    },
                    Some("consequence") => add(self.value(part, expected)),
                    Some("body") => _ = self.value(part, UNKNOWN),
                    _ => {}
                }
            }
            self.close_scope();
        }
        found
    }

    fn exceptions(&mut self, node: Node<'_>) {
        for part in list(node) {
            let name = part.field("right").filter(|_| part.k() == Kind::Infix);
            let (Some(left), Some(name)) = (part.field("left"), name) else {
                self.type_of(part);
                continue;
            };
            let ty = self.type_of(left);
            let (_, is_reference) = self.object(&ty);
            let ty = match is_reference {
                true => ty,
                false => Ty::Ref(ty.into()),
            };
            self.declare_local(name, SymbolKind::Variable, ty, false);
        }
    }

    /// Correlate `when` guards only for the same module constant or `defined` flag.
    /// Identical syntax can hide shadowing or a template call.
    fn guard(&mut self, when: Node<'_>) -> Option<Guard> {
        if !self.branches.is_empty() || self.again != Again::Never || self.macros != 0 {
            return None;
        }
        let condition = when.field("condition")?;
        if condition.k() == Kind::Identifier {
            let found = self.candidates(self.name_in(condition), false);
            return match found.all.as_slice() {
                [(1, decl)] if found.maybe.is_empty() && self.constants.contains(&decl.id) => {
                    Some(Guard::Constant(decl.id))
                }
                _ => None,
            };
        }
        if condition.k() != Kind::Call {
            return None;
        }
        let function = condition.field("function")?;
        if function.k() != Kind::Identifier || function.text(self.text) != "defined" {
            return None;
        }
        let mut arguments = condition.part(Kind::Arguments)?.parts();
        let symbol = arguments.next()?;
        if symbol.k() != Kind::Identifier || arguments.next().is_some() {
            return None;
        }
        let found = self.candidates(Name::of("defined"), true);
        match found.all.as_slice() {
            [(_, decl)] if decl.is_library && !found.is_open && !found.is_behind => {
                Some(Guard::Defined(self.name_in(symbol)))
            }
            _ => None,
        }
    }

    /// `when` branches share their enclosing scope.
    pub(crate) fn when(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let when = match self.frames.is_empty() {
            true => self.whens,
            false => self.whens | INNER_WHENS,
        };
        self.whens += 1;
        let around = self.branches.clone();
        if let Some(guard) = self.guard(node) {
            self.guards.insert(when, guard);
        }
        let mut found = Ty::Unknown;
        let (mut alternative, count) = (0, count_of_all(node));
        let mut read = |engine: &mut Self, node: Node<'_>| {
            for part in node.parts() {
                match part.field_name() {
                    Some("condition") => _ = engine.value(part, UNKNOWN),
                    Some("consequence") => {
                        // Each alternative copies its enclosing branch path.
                        if !engine.budget().spend(around.len()) {
                            return;
                        }
                        let own = Branch {
                            when,
                            alternative,
                            count,
                        };
                        engine.branches = around.iter().copied().chain([own]).collect();
                        alternative += 1;
                        let saved = node
                            .field("condition")
                            .and_then(|test| engine.narrow_parameter(test));
                        let ty = engine.value(part, expected);
                        if let Some((id, union)) = saved {
                            engine.union_parameters.insert(id, union);
                        }
                        engine.branches = around.clone();
                        if found == Ty::Unknown && ty != Ty::Void {
                            found = ty;
                        }
                    }
                    _ => {}
                }
            }
        };
        read(self, node);
        for branch in node.parts() {
            if matches!(branch.k(), Kind::ElifBranch | Kind::ElseBranch) {
                read(self, branch);
            }
        }
        // The active branch depends on compile-time conditions.
        match alternative {
            1 => found,
            _ => Ty::Unknown,
        }
    }

    pub(crate) fn repeat(&mut self, node: Node<'_>) {
        self.scoped(|engine| {
            for part in node.parts() {
                engine.value(part, UNKNOWN);
            }
        });
    }

    pub(crate) fn go_through(&mut self, node: Node<'_>) {
        self.open_scope();
        let names = node.field("left");
        let count = names.map_or(0, |names| names.parts().count());
        let ty = node.field("right").map(|right| self.element(right, count));
        let ty = ty.unwrap_or(Ty::Unknown);
        let mut found = Vec::new();
        if let Some(names) = names {
            let budget = self.budget();
            for (position, part) in (0..).zip(names.parts()) {
                let ty = match count {
                    1 => ty.clone(),
                    _ => self.part(&ty, position),
                };
                match part.k() {
                    Kind::TuplePattern => {
                        let mut lower = Lower::new(self.text, budget);
                        lower.variable_names(part, &mut Vec::new(), &mut |_, name, path| {
                            found.push((name, path.to_vec(), ty.clone()));
                        });
                    }
                    _ => found.extend(part.field("name").map(|name| (name, Vec::new(), ty))),
                }
            }
        }
        for (name, path, ty) in found {
            let ty = path
                .iter()
                .fold(ty, |ty, position| self.part(&ty, *position));
            let is_var = matches!(ty, Ty::Var(_));
            self.declare_local(name, SymbolKind::Variable, ty.plain().clone(), is_var);
        }
        node.field("body")
            .into_iter()
            .for_each(|body| _ = self.value(body, UNKNOWN));
        self.close_scope();
    }

    pub(crate) fn block(&mut self, node: Node<'_>, expected: &Ty) -> Ty {
        let around = self.labels.len();
        if let Some(label) = node.field("label").filter(|label| label.is_name())
            && !self.placeholder(label)
        {
            let id = self.new_local();
            self.define(label, id, SymbolKind::Variable, UNKNOWN);
            self.labels.push((self.name_in(label), id));
        }
        let ty = self.scoped(|engine| {
            let body = node.field("body");
            body.map_or(Ty::Unknown, |body| engine.value(body, expected))
        });
        self.labels.truncate(around);
        ty
    }

    /// Only `break name` can refer to a block label.
    pub(crate) fn end_of_block(&mut self, node: Node<'_>) {
        for name in node.parts().filter(|part| part.is_name()) {
            if self.placeholder(name) {
                continue;
            }
            let written = self.name_in(name);
            let mut labels = self.labels.iter().rev();
            let label = labels.find(|(label, _)| *label == written);
            let mention = label.map_or(Mention::Nowhere, |(_, id)| Mention::Refer(*id));
            self.mention(name, mention);
        }
    }

    // ---- modules ----

    fn module_name(&mut self, node: Node<'_>, path: &str) {
        let answer = self.ask(Question::Import {
            file: self.path,
            path: Name::of(path),
        });
        // Only bundled imports are assumed to preserve compiler symbols.
        if !matches!(answer, Some(Answer::Module(Some(module))) if module.is_library) {
            self.guards = Default::default();
        }
        let mention = match answer {
            Some(Answer::Module(Some(module))) if !module.is_library => {
                Mention::Refer(Id::Key(module.key))
            }
            _ => Mention::Outside,
        };
        self.mention(node, mention);
    }

    fn module_path(&mut self, node: Node<'_>, before: &str) {
        let inside = self.budget().deeper(|| self.read_module_path(node, before));
        self.is_cut |= inside.is_none();
    }

    fn read_module_path(&mut self, node: Node<'_>, before: &str) {
        let text = self.text;
        match node.k() {
            Kind::PragmaExpression => {
                let Some(inner) = node.parts().next() else {
                    return;
                };
                self.module_path(inner, before);
                node.part(Kind::Pragmas)
                    .into_iter()
                    .for_each(|list| self.pragmas(list));
            }
            Kind::Infix => {
                let (Some(left), Some(right)) = (node.field("left"), node.field("right")) else {
                    return;
                };
                let sign = node.field("operator").map_or("/", |sign| sign.text(text));
                if sign == "as" {
                    self.module_path(left, before);
                    let mut paths = Vec::new();
                    let lower = Lower::new(text, self.budget());
                    lower.paths(left, before, &mut |path, _, _| paths.push(path.to_owned()));
                    if let [path] = paths.as_slice()
                        && (node.has_error()
                            || right.k() != Kind::Identifier
                            || !self.bind_package_alias(right, path))
                    {
                        self.module_name(right, path);
                    }
                    return;
                }
                self.directories(left);
                if let Some(sign) = node.field("operator") {
                    self.mention(sign, Mention::Outside);
                }
                let directory = format!("{before}{}{sign}", plain_path(left.text(text)));
                if !self.budget().spend(directory.len() / 16) {
                    return;
                }
                self.module_path(right, &directory);
            }
            Kind::Array => node.parts().for_each(|part| self.module_path(part, before)),
            // `../module`
            Kind::Prefix => {
                let (sign, inner) = (node.field("operator"), node.parts().last());
                if let (Some(sign), Some(inner)) = (sign, inner) {
                    self.mention(sign, Mention::Outside);
                    self.module_path(inner, &format!("{before}{}", sign.text(text)));
                }
            }
            Kind::Identifier | Kind::Quoted => {
                if !self.budget().spend(before.len() / 16) {
                    return;
                }
                let path = format!("{before}{}", plain_path(node.text(text)));
                self.module_name(node, &path);
            }
            _ => self.guards = Default::default(),
        }
    }

    /// Directory components of import paths are not symbol references.
    fn directories(&mut self, node: Node<'_>) {
        for part in node
            .descendants()
            .filter(|part| matches!(part.k(), Kind::Identifier | Kind::Operator))
        {
            self.mention(part, Mention::Outside);
        }
    }

    pub(crate) fn import(&mut self, node: Node<'_>) {
        if node.k() == Kind::Include {
            self.guards = Default::default();
        }
        if let Some(module) = node.field("module") {
            self.module_path(module, "");
            let mut found = None;
            let mut lower = |path: &str, _, _| found = Some(Name::of(path));
            Lower::new(self.text, self.budget()).paths(module, "", &mut lower);
            let answer = found.and_then(|path| {
                self.ask(Question::Import {
                    file: self.path,
                    path,
                })
            });
            let module = match answer {
                Some(Answer::Module(module)) => module,
                _ => None,
            };
            let names = node.parts().filter(|part| part.k() == Kind::List);
            for name in names.flat_map(NodeExt::parts).filter(|name| name.is_name()) {
                match module {
                    Some(module) => {
                        let found = self.exported(&module, self.name_in(name));
                        self.mention_any(name, &found);
                    }
                    None => self.mention(name, Mention::Nowhere),
                }
            }
            return;
        }
        let paths = node.parts().filter(|part| part.k() != Kind::ExceptClause);
        for path in paths.flat_map(list) {
            self.module_path(path, "");
        }
    }

    pub(crate) fn export(&mut self, node: Node<'_>) {
        let parts = node.parts().filter(|part| part.k() != Kind::ExceptClause);
        for part in parts.flat_map(list) {
            if part.k() == Kind::Dot {
                self.expr(part, UNKNOWN);
                continue;
            }
            let name = self.name_in(part);
            match self.module(name) {
                Some(Some(module)) if !module.is_library => {
                    self.mention(part, Mention::Refer(Id::Key(module.key)));
                }
                Some(Some(_)) => self.mention(part, Mention::Outside),
                Some(None) => self.mention_external_module(part),
                None => {
                    let found = self.candidates(name, false);
                    self.mention_any(part, &found);
                }
            }
        }
    }

    /// `bind` and `mixin` refer to entire overload sets.
    pub(crate) fn mentions_only(&mut self, node: Node<'_>) {
        for name in node.parts().flat_map(list).filter(|name| name.is_name()) {
            let found = self.candidates(self.name_in(name), false);
            self.mention_any(name, &found);
        }
    }

    // ---- pragmas ----

    pub(crate) fn pragmas(&mut self, list: Node<'_>) {
        for pragma in list.parts() {
            match pragma.k() {
                Kind::Colon => {
                    let left = pragma.field("left");
                    let is_new = left.is_some_and(|left| left.text(self.text) == "pragma");
                    left.into_iter().for_each(|left| self.pragma(left, 1));
                    let right = pragma.field("right").filter(|_| !is_new);
                    right
                        .into_iter()
                        .for_each(|right| _ = self.value(right, UNKNOWN));
                }
                _ => self.pragma(pragma, 0),
            }
        }
    }

    fn pragma(&mut self, node: Node<'_>, count: usize) {
        let done = self.budget().deeper(|| self.read_pragma(node, count));
        self.is_cut |= done.is_none();
    }

    fn read_pragma(&mut self, node: Node<'_>, count: usize) {
        match node.k() {
            Kind::Call => {
                let arguments = node.part(Kind::Arguments);
                let count = arguments.map_or(0, |arguments| arguments.parts().count());
                node.field("function")
                    .into_iter()
                    .for_each(|name| self.pragma(name, count));
                // `push` takes nested pragmas rather than value arguments.
                let function = node.field("function").map(|name| name.text(self.text));
                for part in arguments.into_iter().flat_map(NodeExt::parts) {
                    match function {
                        Some("push") => self.pragma(part, 0),
                        _ => _ = self.value(part, UNKNOWN),
                    }
                }
            }
            _ if node.is_name() => {
                let written = node.text(self.text);
                let name = self.name_in(node);
                if name == Name::of("define") || name == Name::of("undef") {
                    self.guards = Default::default();
                }
                let mut found = self.candidates(name, true);
                found.all.retain(|(_, decl)| match &decl.meaning {
                    Meaning::Routine(routine) => {
                        matches!(routine.kind, RoutineKind::Template | RoutineKind::Macro)
                    }
                    Meaning::Type(_) => true,
                    _ => false,
                });
                let is_known = PRAGMAS.contains(&&*normalized(written));
                if found.all.is_empty() && (is_known || !found.exists) {
                    return self.mention(node, Mention::Outside);
                }
                if found.all.len() > 1 {
                    // Pragma macros also receive the annotated declaration.
                    found.all.retain(|(_, decl)| {
                        decl.routine()
                            .is_none_or(|routine| routine.parameters.len() == count + 1)
                    });
                }
                self.mention_any(node, &found);
            }
            Kind::Dot => _ = self.expr(node, UNKNOWN),
            _ => {}
        }
    }
}

pub(crate) fn as_routine(node: Node<'_>) -> Option<RoutineKind> {
    routine_kind(node.k()).filter(|_| node.field("name").is_some())
}
