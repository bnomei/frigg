//! Resolves local names and collects type constraints from Roc expressions and patterns.
//! Expressions without an expected type start with a fresh inference variable.

use std::rc::Rc;

use frigg_scip::{Name, SymbolKind};
use frigg_syntax::Node;
use rustc_hash::FxHashMap;

use crate::facts::{Item, TypeCode, TypeKind};
use crate::lower::{Lower, is_general, is_lambda, record_in_braces, single_name};
use crate::project::{Answer, Question, ValueAnswer};
use crate::read::{At, Local, LocalType, Mention, Named, Reader, at, builder_dot, local_mention};
use crate::solve::{Codec, Use};
use crate::syntax::{Kind, NodeExt};
use crate::types::{Definition, Id, PART, Scheme, Scope, Ty};

impl<'p, 't> Reader<'_, 'p, 't> {
    /// Checks an expression against `ty`, marking excessively deep subtrees unresolved.
    pub(crate) fn expression(&mut self, node: Node<'t>, ty: &Ty) {
        let budget = self.budget;
        if budget.deeper(|| self.read_expression(node, ty)).is_none() {
            self.cut.push(at(node));
        }
    }

    fn any(&mut self, node: Node<'t>) -> Ty {
        let ty = self.fresh();
        self.expression(node, &ty);
        ty
    }

    fn inner(&mut self, node: Node<'t>, ty: &Ty) {
        if let Some(inner) = node.parts().last() {
            self.expression(inner, ty);
        }
    }

    fn bool(&self) -> Ty {
        self.builtin("Bool", Vec::new())
    }

    fn read_expression(&mut self, node: Node<'t>, ty: &Ty) {
        if matches!(node.k(), Kind::Then | Kind::Body)
            && let Some(values) = self.legacy_calls.remove(&node.id())
        {
            // Resolve in the current arm, but don't give the result type of
            // the application to the one word the parser kept as its body.
            for at in values {
                if self.legacy_locals.contains(&at) {
                    continue;
                }
                let name = Name::of(self.text.get(crate::range(at)).unwrap_or(""));
                let before = self.said.len();
                self.single_value(name, at);
                if self.said.len() == before {
                    self.say(at, Mention::Open);
                }
            }
            return;
        }
        match node.k() {
            Kind::Body | Kind::Parenthesized | Kind::Then | Kind::Else | Kind::Guard => {
                self.inner(node, ty);
            }
            Kind::Const => self.literal(node, ty),
            Kind::Variable if self.legacy_locals.contains(&at(node)) => {}
            // `(Tag x)` can become `Tag.x` with a missing dot.
            Kind::Variable
                if node.has_error()
                    && node
                        .part(Kind::Identifier)
                        .is_some_and(|name| self.legacy_locals.contains(&at(name))) => {}
            Kind::Variable => self.value(node, ty),
            Kind::TagValue => {
                let values = self.piped.remove(&node.id()).into_iter().collect();
                if let Some(tag) = node.part(Kind::Tag) {
                    self.tag_name(tag, values, ty);
                }
            }
            Kind::Call => self.call(node, ty),
            Kind::FieldAccess => {
                let (found, is_optional) = self.field_access(node);
                let found = match is_optional {
                    true => {
                        let error = self.fresh();
                        self.builtin("Try", vec![found, error])
                    }
                    false => found,
                };
                self.unify(ty, &found);
            }
            Kind::TupleAccess => {
                let Some(target) = node.field("target") else {
                    return;
                };
                let of = self.any(target);
                let index = node.field("index");
                let index = index.and_then(|index| index.text(self.text).parse().ok());
                if let Some(index) = index {
                    self.apply(
                        &of,
                        Use::Part {
                            index,
                            ty: ty.clone(),
                        },
                    );
                }
            }
            Kind::Suffixed => {
                if let Some(inner) = node.parts().next() {
                    let error = self.fresh();
                    let tried = self.builtin("Try", vec![ty.clone(), error.clone()]);
                    self.expression(inner, &tried);
                    self.returns_error(&error);
                }
            }
            Kind::Prefixed => {
                let is_not = node.text(self.text).starts_with('!');
                let expected = match is_not {
                    true => self.bool(),
                    false => ty.clone(),
                };
                self.unify(ty, &expected);
                self.inner(node, &expected);
            }
            Kind::BinaryOperators => {
                let parts: Vec<_> = node.parts().collect();
                if self.budget.spend(parts.len()) {
                    self.operators(&parts, ty);
                }
            }
            Kind::Lambda => self.lambda(node, ty),
            Kind::Block => self.block(node, ty),
            Kind::If => self.condition(node, ty),
            Kind::Match => self.match_value(node, ty),
            Kind::For => self.for_loop(node),
            Kind::While => {
                if let (Some(guard), Some(body)) = (node.field("guard"), node.field("body")) {
                    let bool = self.bool();
                    self.expression(guard, &bool);
                    self.any(body);
                }
            }
            Kind::Return => {
                let returned = self.place.returns.last().cloned();
                let returned = returned.unwrap_or(Ty::Unknown);
                self.inner(node, &returned);
            }
            Kind::Crash => {
                let message = self.builtin("Str", Vec::new());
                self.inner(node, &message);
            }
            Kind::Dbg | Kind::Expect => drop(node.parts().last().map(|inner| self.any(inner))),
            Kind::List => self.list(node, ty),
            Kind::Tuple => self.tuple(node, ty),
            Kind::Record => self.record(node, ty),
            Kind::NominalRecord => {
                let of = self.constructed(node);
                self.unify(ty, &of);
                self.record(node, &of);
            }
            Kind::NominalValue => {
                let of = self.constructed(node);
                self.unify(ty, &of);
                let values: Vec<_> = node.fields("value").collect();
                let types = self.contents(&of, values.len());
                for (value, ty) in values.into_iter().zip(types) {
                    self.expression(value, &ty);
                }
            }
            Kind::Error => self.cut.push(at(node)),
            _ => {}
        }
    }

    /// The type in front of `.{` or `.(`.
    fn constructed(&mut self, node: Node<'t>) -> Ty {
        let path = node.part(Kind::Tag).map(|tag| self.path(tag));
        let named = self.type_path(&path.unwrap_or_default(), true);
        self.any_of(named)
    }

    /// The types of the values in `Type.(a, b)`.
    fn contents(&mut self, of: &Ty, count: usize) -> Vec<Ty> {
        let backing = match self.inside(of) {
            Some(Ty::Outside) | None => Ty::Unknown,
            Some(backing) => backing,
        };
        match (backing, count) {
            (Ty::Tuple(parts), 2..) => {
                let mut types = parts.to_vec();
                types.resize(count, Ty::Unknown);
                types
            }
            (backing, _) => vec![backing; count],
        }
    }

    fn literal(&mut self, node: Node<'t>, ty: &Ty) {
        let Some(inner) = node.parts().next() else {
            return;
        };
        match inner.k() {
            Kind::String | Kind::MultilineString | Kind::TypedString => {
                let mut first = None;
                let mut values = Vec::new();
                let mut suffix = None;
                for part in inner.descendants() {
                    if !self.budget.spend(1) {
                        return;
                    }
                    let is_own = |around: Node<'t>| {
                        let kind = around.k();
                        matches!(kind, Kind::String | Kind::MultilineString)
                            && (around == inner || around.parent() == Some(inner))
                    };
                    match part.k() {
                        Kind::Interpolation if part.parent().is_some_and(is_own) => {
                            first.get_or_insert(part);
                            values.extend(part.parts().map(|value| self.any(value)));
                        }
                        Kind::LiteralSuffix if part.parent() == Some(inner) => {
                            let path = self.path(part);
                            let named = self.type_path(&path, true);
                            suffix = Some(self.type_of(named, Vec::new()));
                        }
                        _ => {}
                    }
                }
                let owner = suffix.as_ref().unwrap_or(ty);
                // The first `${` represents one call for the entire literal, not one per value.
                let quote = match first {
                    // Legacy templates contain expressions, but don't dispatch modern string hooks.
                    _ if inner.text(self.text).starts_with("\"\"\"") => None,
                    Some(part) if !inner.has_error() && part.text(self.text).starts_with("${") => {
                        let start = at(part).0;
                        let at = (start, start + 2);
                        self.apply(owner, Use::Interpolation { at, values });
                        None
                    }
                    None if node.k() == Kind::Const
                        && !node.has_error()
                        && inner.text(self.text).starts_with('"') =>
                    {
                        let start = at(inner).0;
                        Some((start, start + 1))
                    }
                    _ => None,
                };
                self.apply(owner, Use::String(quote));
                if let Some(of) = suffix {
                    self.unify(ty, &of);
                }
            }
            _ => match self.suffix(node) {
                Some(of) => self.unify(ty, &of),
                None => self.apply(ty, Use::Number),
            },
        }
    }

    /// The type in `1.U8` or `1.Money.Cents`.
    fn suffix(&mut self, node: Node<'t>) -> Option<Ty> {
        let text = node.text(self.text);
        let mut at = node.start_byte();
        let mut path = Vec::new();
        for word in text.split('.') {
            if !self.budget.spend(1) {
                return None;
            }
            // A leading digit distinguishes `0x1F` from a type suffix.
            if word.starts_with(char::is_uppercase) {
                path.push((Name::of(word), (at as u32, (at + word.len()) as u32)));
            }
            at += word.len() + 1;
        }
        if path.is_empty() {
            return None;
        }
        let named = self.type_path(&path, true);
        Some(self.type_of(named, Vec::new()))
    }

    /// Propagate the error from `value?` into the enclosing function's return type.
    fn returns_error(&mut self, error: &Ty) {
        let Some(result) = self.place.returns.last().cloned() else {
            return;
        };
        let (any, all) = (self.fresh(), self.fresh());
        let returned = self.builtin("Try", vec![any, all.clone()]);
        self.unify(&result, &returned);
        match (self.known(error), self.known(&all)) {
            // Other return paths can introduce more error tags.
            (Ty::Tags(union), all @ Ty::Open(_)) => {
                for tag in &union.tags {
                    if let Some(Id::Site(site)) = tag.id {
                        let (name, values) = (tag.name, tag.values.clone());
                        self.apply(&all, Use::Tag { name, values, site });
                    }
                }
            }
            (error, all) => self.unify(&error, &all),
        }
    }

    // ---- names ----

    /// `name` or `Type.name`
    fn value(&mut self, node: Node<'t>, ty: &Ty) {
        let piped = self.piped.remove(&node.id());
        let found = self.path_value(node).unwrap_or(Ty::Unknown);
        match piped {
            // `value |> name`
            Some(piped) => self.unify(&found, &Ty::function(vec![piped], ty.clone())),
            None => self.unify(ty, &found),
        }
    }

    pub(crate) fn path_value(&mut self, node: Node<'t>) -> Option<Ty> {
        let mut path = self.path(node);
        let (name, at) = path.pop()?;
        if path.is_empty() {
            return self.single_value(name, at);
        }
        let before = self.said.len();
        let (named, answer) = self.type_before(&path, name);
        // Legacy modules export values directly. A same-named type (including
        // a local alias for the imported type) need not have those methods.
        let module = match named {
            Named::Unknown => self.said.len() == before,
            Named::Key { .. } if path.len() == 1 => {
                matches!(answer, None | Some(Answer::Value(ValueAnswer::Unknown)))
            }
            _ => false,
        };
        if module && self.budget.spend(path.len()) {
            let question = Question::DottedValue {
                file: self.file,
                path: path.iter().map(|(part, _)| *part).chain([name]).collect(),
            };
            if let Some(answer) = self.view.ask(question) {
                self.said.truncate(before);
                return self.answered_at(Some(answer), at);
            }
        }
        match named {
            Named::Key { is_builtin, .. } => {
                if is_builtin
                    && node.field_name() == Some("caller")
                    && let Some(call) = node.parent()
                    && !call.has_error()
                    && let Some(Answer::Value(ValueAnswer::Declared {
                        is_builtin: true,
                        scheme: Some(scheme),
                        ..
                    })) = &answer
                {
                    self.say(at, Mention::Outside);
                    let arity = call.fields("args").count();
                    let ty = self.instance(scheme);
                    if node.text(self.text).starts_with("List.sort") {
                        self.list_sort(at, &ty, arity);
                    }
                    if !scheme.required.is_empty()
                        && let Some(close) = self.call_close(call)
                    {
                        self.key_hash(close, scheme, &ty, arity);
                    }
                    return Some(ty);
                }
                self.answered_at(answer, at)
            }
            Named::Local(number) => {
                let local = self.local_types.get(&number)?;
                let (id, scheme) = local.members.get(&name)?.clone();
                self.say(at, local_mention(id));
                Some(self.instance(&scheme))
            }
            Named::Rigid { number, .. } => {
                let ty = self.fresh();
                let site = self.site(at);
                self.apply(
                    &Ty::Rigid(number),
                    Use::Method {
                        name,
                        ty: ty.clone(),
                        site: Some(site),
                    },
                );
                Some(ty)
            }
            Named::Outside => {
                self.say(at, Mention::Outside);
                None
            }
            Named::Unknown => None,
        }
    }

    /// Resolves a qualified value and its type prefix together.
    fn type_before(&mut self, path: &[(Name, At)], name: Name) -> (Named, Option<Answer<'p>>) {
        let before = self.said.len();
        let named = self.type_path(path, true);
        let Named::Key { key, .. } = named else {
            return (named, None);
        };
        let question = Question::Behind {
            file: self.file,
            of: key,
            name,
        };
        match self.view.ask(question) {
            Some(Answer::Type(_)) => {
                // An ambiguous qualifier invalidates the tentative path links.
                self.said.truncate(before);
                (Named::Unknown, None)
            }
            answer => (named, answer),
        }
    }

    fn single_value(&mut self, name: Name, at: At) -> Option<Ty> {
        let local = self.place.names.get(&name).and_then(|all| all.last());
        let before = self.broken_before(at);
        let Some(local) = local.cloned() else {
            if before > 0 {
                self.say(at, Mention::Open);
                return None;
            }
            return self.find_value(name, at);
        };
        let Some(id) = local.id.filter(|_| local.at >= before) else {
            self.say(at, Mention::Open);
            return None;
        };
        // `$` variables cannot cross function boundaries.
        if self.text.as_bytes().get(at.0 as usize) == Some(&b'$')
            && local.functions != self.place.returns.len() as u32
        {
            self.say(at, Mention::Open);
            return None;
        }
        self.say(at, Mention::Refer(Id::Local(id)));
        Some(self.instance(&local.scheme))
    }

    /// `Name(a, b)` or `Type.Name(a, b)`, as a value or a pattern.
    fn tag_name(&mut self, tag: Node<'t>, values: Vec<Ty>, ty: &Ty) {
        let mut path = self.path(tag);
        let Some((name, at)) = path.pop() else {
            return;
        };
        // The grammar recovers the legacy `@` separately from the tag. Only an
        // adjacent marker denotes a wrapper; a bare tag can have the same name.
        let before = self.text.get(..tag.start_byte());
        if before.is_some_and(|before| before.ends_with('@')) {
            if !path.is_empty() || tag.has_error() {
                return self.say(at, Mention::Open);
            }
            let named = self.find_type(name);
            let id = match named {
                Named::Key { key, .. } => Id::Key(key),
                Named::Local(number) => Id::Local(number),
                _ => return self.say(at, Mention::Open),
            };
            // Older Roc spells opaque declarations `:=`, parsed as nominal.
            if !self.definition(id).is_some_and(|definition| {
                definition.file == self.file && definition.kind != TypeKind::Alias
            }) {
                return self.say(at, Mention::Open);
            }
            self.say(at, Mention::Refer(id));
            let wrapper = self.any_of(named);
            let backing = self.inside(&wrapper).unwrap_or(Ty::Unknown);
            if let [value] = values.as_slice() {
                self.unify(ty, &wrapper);
                self.unify(value, &backing);
            } else if values.is_empty()
                && tag.parent().is_some_and(|parent| {
                    parent.k() == Kind::TagValue && parent.field_name() != Some("caller")
                })
            {
                self.unify(ty, &Ty::function(vec![backing], wrapper));
            }
            return;
        }
        if !path.is_empty() {
            let named = self.type_path(&path, true);
            let of = self.any_of(named);
            // An unapplied tag constructor can be passed as a function.
            let (ty, values) = match self.known(ty) {
                Ty::Function(signature) if values.is_empty() => {
                    (signature.result.clone(), signature.parameters.clone())
                }
                ty => (ty, values),
            };
            self.unify(&ty, &of);
            let site = self.site(at);
            return self.apply(&of, Use::Tag { name, values, site });
        }
        let site = self.site(at);
        self.apply(ty, Use::Tag { name, values, site });
    }

    /// Optionality propagates through a chain: `a.?b.c` is missing if `b` is.
    fn field_access(&mut self, node: Node<'t>) -> (Ty, bool) {
        let (Some(target), Some(name)) = (node.field("target"), node.parts().last()) else {
            return (self.fresh(), false);
        };
        let budget = self.budget;
        let (of, was_optional) = match target.k() {
            Kind::FieldAccess => match budget.deeper(|| self.field_access(target)) {
                Some(found) => found,
                None => {
                    self.cut.push(at(target));
                    (Ty::Unknown, false)
                }
            },
            _ => (self.any(target), false),
        };
        // Parser recovery may attach an unrelated name, e.g. `value., name`.
        if node.children().any(|part| part.is_error()) {
            return (Ty::Unknown, false);
        }
        (
            self.project_field(name, &of),
            was_optional || node.part(Kind::OptionalAccess).is_some(),
        )
    }

    // ---- calls ----

    /// A closing parenthesis marks a dependency, not a direct hook call. A shorthand
    /// record parsed as a block could incorrectly give its field's type to the argument.
    fn call_close(&self, call: Node<'t>) -> Option<At> {
        let end = call.end_byte();
        let start = end.checked_sub(1)?;
        (self.text.as_bytes().get(start) == Some(&b')')
            && !call.has_error()
            && !call
                .fields("args")
                .any(|arg| record_in_braces(arg).is_some()))
        .then_some((start as u32, end as u32))
    }

    fn call(&mut self, node: Node<'t>, ty: &Ty) {
        let Some(caller) = node.field("caller") else {
            return;
        };
        let values: Vec<_> = node.fields("args").collect();
        if !self.budget.spend(values.len()) {
            return;
        }
        let sent = self.sent.remove(&node.id());
        let piped = self.piped.remove(&node.id());
        let types: Vec<_> = values.iter().map(|_| self.fresh()).collect();
        let mut parameters: Vec<_> = sent.iter().chain(&piped).cloned().collect();
        parameters.extend(types.iter().cloned());
        // One explicit argument, no implicit leading arguments.
        if let ([_], [argument]) = (values.as_slice(), parameters.as_slice())
            && caller.k() == Kind::Variable
            && let Some((owner, method)) = caller.text(self.text).split_once('.')
            && matches!(
                (owner, method),
                ("Str", "inspect") | ("Json", "to_str" | "parse")
            )
            && let Some((_, end)) = self.call_close(node)
            && let Named::Key {
                key,
                is_builtin: true,
                ..
            } = self.find_type(Name::of(owner))
            && let Some(Answer::Value(ValueAnswer::Declared {
                is_builtin: true, ..
            })) = self.view.ask(Question::Behind {
                file: self.file,
                of: key,
                name: Name::of(method),
            })
        {
            let start = at(caller).1;
            if method == "inspect" {
                self.apply(argument, Use::Inspect((start, end)));
            } else if self.budget.spend(PART) {
                let (codec, of) = match method {
                    "parse" => (Codec::Parser, ty),
                    _ => (Codec::Encoder, argument),
                };
                self.table.codecs.push(((start, end), codec, of.clone()));
            }
        }
        match (caller.k(), sent) {
            // `$value->name(a)`
            (Kind::Variable, Some(receiver)) => {
                let site = self.call_site(at(caller), self.call_close(node));
                let name = self.name(caller);
                self.apply(
                    &receiver,
                    Use::Method {
                        name,
                        ty: Ty::function(parameters, ty.clone()),
                        site: Some(site),
                    },
                );
            }
            (Kind::FieldAccess, _) => self.method_call(caller, parameters, ty),
            (Kind::TagValue, _) => {
                if let Some(tag) = caller.part(Kind::Tag) {
                    self.tag_name(tag, parameters, ty);
                }
            }
            _ => self.expression(caller, &Ty::function(parameters, ty.clone())),
        }
        // Infer callback parameter types from the other arguments first.
        let is_function = |node: &Node<'t>| node.k() == Kind::Lambda;
        for is_turn in [false, true] {
            for (value, ty) in values.iter().zip(&types) {
                if is_function(value) == is_turn {
                    self.expression(*value, ty);
                }
            }
        }
    }

    /// In `value.name(a)`, infer the receiver before deciding whether `name`
    /// is a method or a function stored in a record field.
    fn method_call(&mut self, caller: Node<'t>, mut parameters: Vec<Ty>, ty: &Ty) {
        let (Some(target), Some(name)) = (caller.field("target"), caller.parts().last()) else {
            return;
        };
        if caller.part(Kind::OptionalAccess).is_some() {
            let (found, _) = self.field_access(caller);
            return self.unify(&found, &Ty::function(parameters, ty.clone()));
        }
        let receiver = self.any(target);
        if caller.children().any(|part| part.is_error()) {
            return;
        }
        parameters.insert(0, receiver.clone());
        let word = self.name(name);
        let close = caller.parent().and_then(|call| self.call_close(call));
        let site = self.call_site(at(name), close);
        self.apply(
            &receiver,
            Use::Method {
                name: word,
                ty: Ty::function(parameters, ty.clone()),
                site: Some(site),
            },
        );
    }

    fn lambda(&mut self, node: Node<'t>, ty: &Ty) {
        let patterns = node.field("args");
        let patterns: Vec<_> = patterns.into_iter().flat_map(|all| all.parts()).collect();
        if !self.budget.spend(patterns.len()) {
            return;
        }
        let known = self.known(ty);
        let (mut parameters, result) = match &known {
            Ty::Function(signature) => (signature.parameters.clone(), signature.result.clone()),
            _ => (Vec::new(), self.fresh()),
        };
        while parameters.len() < patterns.len() {
            parameters.push(self.table.fresh());
        }
        if !matches!(known, Ty::Function(_)) {
            let own = Ty::function(parameters.clone(), result.clone());
            self.unify(&known, &own);
        }
        self.scoped(|reader| {
            reader.place.returns.push(result.clone());
            for (pattern, ty) in patterns.into_iter().zip(&parameters) {
                reader.pattern(pattern, ty, SymbolKind::Parameter);
            }
            if let Some(unpack) = reader.unpacks.remove(&node.id()) {
                let value = reader.any(unpack.value);
                let record = reader.fresh();
                reader.tag_name(unpack.tag, vec![record.clone()], &value);
                let field = reader.project_field(unpack.name, &record);
                reader.patterns += 1;
                reader.declare(unpack.name, &field, SymbolKind::Variable, false);
                reader.statements(unpack.rest.into_iter(), &result);
            } else if let Some(body) = node.field("body") {
                reader.expression(body, &result);
            }
            reader.place.returns.pop();
        });
    }

    // ---- operators ----

    /// Split at the lowest-precedence operator first.
    fn operators(&mut self, parts: &[Node<'t>], ty: &Ty) {
        const LEVELS: [&[&str]; 7] = [
            &["..<", "..="],
            &["or", "||"],
            &["and", "&&"],
            &["==", "!=", "<", "<=", ">", ">="],
            &["?"],
            &["??"],
            &["+", "-"],
        ];
        if let [one] = parts {
            return self.expression(*one, ty);
        }
        let text = self.text;
        let is_operator = |part: &Node<'t>, all: &[&str]| {
            part.k() == Kind::Operator && all.contains(&part.text(text))
        };
        let found = LEVELS.iter().position(|level| {
            self.budget.spend(parts.len()) && parts.iter().any(|part| is_operator(part, level))
        });
        let Some(level) = found else {
            return self.arithmetic(parts, ty);
        };
        let split = parts.split(|part| is_operator(part, LEVELS[level]));
        let operands: Vec<_> = split.filter(|part| !part.is_empty()).collect();
        let Some((last, others)) = operands.split_last() else {
            return;
        };
        match level {
            0 => {
                let bound = self.fresh();
                let range = self.builtin("Range", vec![bound.clone()]);
                self.unify(ty, &range);
                for operand in operands {
                    self.operators(operand, &bound);
                }
            }
            1 | 2 => {
                let bool = self.bool();
                self.unify(ty, &bool);
                for operand in operands {
                    self.operators(operand, &bool);
                }
            }
            3 | 6 => {
                let comparison = level == 3;
                if comparison {
                    self.unify(ty, &self.bool());
                }
                let mut common = self.fresh();
                // Addition and subtraction chain left to right; comparisons don't chain.
                if let [first, rest @ ..] = operands.as_slice()
                    && (!comparison || rest.len() == 1)
                    && parts[0].parent().is_some_and(|expr| !expr.has_error())
                {
                    self.operators(first, &common);
                    let operators = parts.iter().filter(|part| is_operator(part, LEVELS[level]));
                    for (operator, operand) in operators.zip(rest) {
                        let other = self.fresh();
                        self.operators(operand, &other);
                        common = self.binary_operator(at(*operator), common, other);
                    }
                } else {
                    for operand in operands {
                        self.operators(operand, &common);
                    }
                }
                if !comparison {
                    self.unify(ty, &common);
                }
            }
            // `value ? |error| Other(error)`
            4 => {
                let error = self.fresh();
                let mut tried = self.builtin("Try", vec![ty.clone(), error.clone()]);
                for (position, operand) in operands.into_iter().enumerate() {
                    self.operators(operand, &tried);
                    if position == 0 {
                        let changed = self.fresh();
                        self.returns_error(&changed);
                        tried = Ty::function(vec![error.clone()], changed);
                    } else {
                        tried = Ty::Unknown;
                    }
                }
            }
            // `value ?? other`
            _ => {
                for (position, operand) in others.iter().enumerate() {
                    let value = match position + 1 == others.len() {
                        true => ty.clone(),
                        false => self.fresh(),
                    };
                    let error = self.fresh();
                    let tried = self.builtin("Try", vec![value, error]);
                    self.operators(operand, &tried);
                }
                self.operators(last, ty);
            }
        }
    }

    /// The operands and the result have the same type.
    fn arithmetic(&mut self, parts: &[Node<'t>], ty: &Ty) {
        let is_chained = |part: &Node<'t>| {
            matches!(part.text(self.text), "|>" | "->") || part.k() != Kind::Operator
        };
        let split = parts.split(|part| !is_chained(part));
        for operand in split.collect::<Vec<_>>() {
            self.chain(operand, ty);
        }
    }

    /// `a |> f(b) |> g` and `$a->f(b)`
    fn chain(&mut self, parts: &[Node<'t>], ty: &Ty) {
        let Some((first, others)) = parts.split_first() else {
            return;
        };
        if others.is_empty() {
            return self.expression(*first, ty);
        }
        let mut value = self.any(*first);
        let mut calls = others.as_chunks::<2>().0.iter().copied().peekable();
        while let Some([operator, call]) = calls.next() {
            let is_last = calls.peek().is_none();
            let is_pipe = operator.text(self.text) == "|>";
            if call.k() == Kind::FieldProjection {
                // `row |> .name` reads a field, even if a function named `name` exists.
                let Some(name) = call.part(Kind::Identifier) else {
                    return;
                };
                value = self.project_field(name, &value);
                if is_last {
                    self.unify(ty, &value);
                }
                continue;
            }
            let target = innermost(call);
            let result = match is_last && is_pipe {
                true => ty.clone(),
                false => self.fresh(),
            };
            match is_pipe {
                true => self.piped.insert(target.id(), value),
                false => self.sent.insert(target.id(), value),
            };
            self.expression(call, &result);
            value = result;
            // For tuple results of mutating methods, the updated receiver comes first.
            if !is_pipe && let Ty::Tuple(parts) = self.known(&value) {
                value = parts.first().cloned().unwrap_or(Ty::Unknown);
                if is_last {
                    self.unify(ty, &value);
                }
            }
        }
    }

    // ---- collections ----

    fn list(&mut self, node: Node<'t>, ty: &Ty) {
        let item = self.fresh();
        let list = self.builtin("List", vec![item.clone()]);
        self.unify(ty, &list);
        for value in node.parts() {
            match value.k() {
                Kind::Spread => self.inner(value, &list),
                _ => self.expression(value, &item),
            }
        }
    }

    fn tuple(&mut self, node: Node<'t>, ty: &Ty) {
        let values: Vec<_> = node.parts().collect();
        if let [one] = values[..] {
            return self.expression(one, ty);
        }
        if !self.budget.spend(values.len()) {
            return;
        }
        let types: Vec<_> = values.iter().map(|_| self.fresh()).collect();
        self.unify(ty, &Ty::Tuple(types.clone().into()));
        for (value, ty) in values.into_iter().zip(types) {
            self.expression(value, &ty);
        }
    }

    fn record(&mut self, node: Node<'t>, ty: &Ty) {
        let builder = node.field("builder");
        let (built, made) = (ty, self.fresh());
        let ty = match builder {
            Some(_) => &made,
            None => ty,
        };
        let mut is_whole = true;
        if let Some(base) = node.field("base") {
            is_whole = false;
            self.expression(base, ty);
        }
        let mut fields = Vec::new();
        for part in node.parts() {
            if !self.budget.spend(1) {
                return;
            }
            match part.k() {
                Kind::Spread => {
                    is_whole = false;
                    self.inner(part, ty);
                }
                // A split arm's record pattern isn't a shorthand value.
                Kind::RecordField if self.legacy_locals.contains(&at(part)) => {}
                Kind::RecordField => fields.push((part, self.fresh())),
                _ => {}
            }
        }
        let mut uses = Vec::with_capacity(fields.len());
        for (field, ty) in &fields {
            if let Some(name) = field.part(Kind::FieldName) {
                uses.push((self.name(name), ty.clone(), self.site(at(name))));
            }
        }
        let what = Use::Record {
            fields: uses,
            is_whole,
        };
        self.apply(ty, what);
        if let Some(builder) = builder {
            // `{ combine <- ... }` names a value, not a type with a `map2` method.
            if builder.k() == Kind::Variable {
                self.path_value(builder);
            } else {
                self.build(builder, &mut fields, &made, built);
            }
        }
        for (field, ty) in fields {
            match (field.part(Kind::Body), field.part(Kind::FieldName)) {
                (Some(body), _) => match record_in_braces(body) {
                    Some(name) => self.record_of_one(name, &ty),
                    None => self.expression(body, &ty),
                },
                // `{ name }` takes the value with this name.
                (None, Some(name)) if field.parts().count() == 1 => {
                    let found = self.single_value(self.name(name), at(name));
                    self.unify(&ty, &found.unwrap_or(Ty::Unknown));
                }
                _ => {}
            }
        }
    }

    /// Record builders combine fields through `map2`: `{ a: one, b: two }.Type`
    /// expands to `Type.map2(one, two, |a, b| { a, b })`.
    fn build(&mut self, suffix: Node<'t>, fields: &mut [(Node<'t>, Ty)], made: &Ty, built: &Ty) {
        let name = Name::of("map2");
        let path = self.path(suffix);
        let (named, _) = self.type_before(&path, name);
        let owner = self.any_of(named);
        let count = fields.len();
        if !self.budget.spend(PART * count) {
            return;
        }
        // One source site for all field constraints. Never guess an unknown owner.
        let mut site = match owner {
            Ty::Named { .. } | Ty::Rigid(_) | Ty::Outside => {
                builder_dot(suffix).map(|at| self.site(at))
            }
            _ => None,
        };
        for (position, (_, ty)) in fields.iter_mut().enumerate() {
            let value = self.fresh();
            let inner = std::mem::replace(ty, value.clone());
            let mut parameters = vec![value, self.fresh()];
            let mut combined = vec![inner, self.fresh()];
            let mut results = (self.fresh(), self.fresh());
            if position + 1 == count {
                parameters.swap(0, 1);
                combined.swap(0, 1);
                results = (made.clone(), built.clone());
            }
            parameters.push(Ty::function(combined, results.0));
            let what = Use::Method {
                name,
                ty: Ty::function(parameters, results.1),
                site: site.take(),
            };
            self.apply(&owner, what);
        }
    }

    /// In `{ name }`, one token denotes both a value and a record field.
    fn record_of_one(&mut self, name: Node<'t>, ty: &Ty) {
        let (word, place) = (self.name(name), at(name));
        let found = self.single_value(word, place);
        let what = Use::Record {
            fields: vec![(word, found.unwrap_or(Ty::Unknown), self.site(place))],
            is_whole: true,
        };
        self.apply(ty, what);
    }

    // ---- statements ----

    fn block(&mut self, node: Node<'t>, ty: &Ty) {
        if node.field_name() == Some("args")
            && let Some(name) = record_in_braces(node)
        {
            // `{ name }` can also be a block. For an inferred tag payload keep
            // the field constraint until the caller supplies the union type.
            let shorthand = match self.inside(&self.known(ty)) {
                Some(Ty::Record(record)) => record
                    .fields
                    .binary_search_by_key(&self.name(name), |field| field.name)
                    .is_ok(),
                Some(Ty::Open(_)) => node
                    .parent()
                    .and_then(|call| call.field("caller"))
                    .is_some_and(|caller| caller.k() == Kind::TagValue),
                _ => false,
            };
            if shorthand {
                return self.record_of_one(name, ty);
            }
        }
        if self.is_legacy && node.has_error() {
            // A broken record update can enclose several file declarations.
            // Don't bind them again as locals or leak locals across functions.
            let mut parts: Vec<_> = node
                .parts()
                .take_while(|_| self.budget.spend(1))
                .map(|part| {
                    let lifted = part.k() == Kind::Value
                        && matches!(self.idents.get(&at(part).0), Some(Id::Key(_)));
                    (part, lifted)
                })
                .collect();
            // `{ base & field: x, ... }` can become an annotation extending
            // into the next function. Only the initializer after it survives.
            if let [(base, _), (amp, _), (value, lifted), ..] = &mut parts[..]
                && base.k() == Kind::Variable
                && amp.is_error()
                && amp.text(self.text) == "&"
                && value.k() == Kind::Value
                && value.part(Kind::Annotation).is_some_and(|a| a.has_error())
                && single_name(*value).is_some_and(|name| name.byte_range().is_empty())
            {
                *lifted = true;
            }
            for group in parts.chunk_by(|_, (_, lifted)| !lifted) {
                self.scoped(|reader| {
                    let mut nodes = group.iter().map(|(node, _)| *node);
                    if group[0].1 {
                        if let Some(body) = nodes.next().and_then(|value| value.field("body")) {
                            reader.any(body);
                        }
                        reader.statements(nodes, &Ty::Unknown);
                    } else {
                        reader.statements(nodes, ty);
                    }
                });
            }
            return;
        }
        self.scoped(|reader| reader.statements(node.parts(), ty));
    }

    fn statements(&mut self, parts: impl Iterator<Item = Node<'t>>, ty: &Ty) {
        let mut statements = parts.peekable();
        while let Some(statement) = statements.next() {
            if !self.budget.spend(1) {
                return;
            }
            match statements.peek() {
                None if !is_declaration(statement) => self.expression(statement, ty),
                // `cuts` proved this damaged `when` binding is a flat call.
                // Resolve it normally before attaching its tuple result.
                Some(&result)
                    if result.k() == Kind::If
                        && result.has_error()
                        && statement.k() == Kind::Value
                        && statement
                            .field("body")
                            .is_some_and(|body| self.legacy_calls.contains_key(&body.id())) =>
                {
                    self.assignment(statement);
                    if let Some(name) = single_name(statement)
                        && let Some(&id @ Id::Local(_)) = self.idents.get(&at(name).0)
                    {
                        self.tuple_result(at(name), statement.end_byte(), result, Some(id));
                    }
                }
                _ => self.statement(statement),
            }
        }
    }

    pub(crate) fn statement(&mut self, node: Node<'t>) {
        match node.k() {
            Kind::Value | Kind::Var => self.assignment(node),
            Kind::Alias | Kind::Nominal | Kind::Opaque => self.local_type(node),
            Kind::Error => self.unread(node),
            _ => drop(self.any(node)),
        }
    }

    fn assignment(&mut self, node: Node<'t>) {
        let annotation = node.part(Kind::Annotation);
        let name = match node.k() {
            Kind::Var => node.field("name"),
            _ => single_name(node),
        };
        let body = node.field("body");
        let Some(name) = name else {
            let ty = self.fresh();
            if let Some(body) = body {
                self.expression(body, &ty);
            }
            if let Some(pattern) = node.part(Kind::DeclaredPattern) {
                pattern
                    .parts()
                    .for_each(|pattern| self.pattern(pattern, &ty, SymbolKind::Variable));
            }
            return;
        };
        let word = self.name(name);
        // `$name = value` reassigns an existing variable.
        if node.k() == Kind::Value && name.text(self.text).starts_with('$') {
            let ty = self.single_value(word, at(name));
            let ty = ty.unwrap_or(Ty::Unknown);
            if let Some(body) = body {
                self.expression(body, &ty);
            }
            return;
        }
        let is_function = node.k() == Kind::Value && is_lambda(node);
        let symbol = self.symbol();
        let functions = self.place.returns.len() as u32;
        let local = |scheme: Scheme| Local {
            id: Some(symbol),
            at: at(name).0,
            scheme: Rc::new(scheme),
            functions,
            pattern: 0,
        };
        let is_general = node.k() == Kind::Value && is_general(node);
        let mark = is_general.then(|| self.start());
        let (ty, scheme) = self.scoped(|reader| {
            let (ty, scheme) = match annotation {
                Some(node) => reader.annotation(node),
                None => (reader.fresh(), None),
            };
            if is_function {
                let scheme = scheme.clone();
                let scheme = scheme.unwrap_or_else(|| Scheme::of(ty.clone()));
                reader.add_name(word, local(scheme));
            }
            if let Some(body) = body {
                reader.expression(body, &ty);
            }
            (ty, scheme)
        });
        let scheme = match (mark, scheme) {
            (Some(mark), scheme) => self.finish_value(&ty, mark, scheme).0,
            (None, Some(scheme)) => scheme,
            (None, None) => Scheme::of(ty.clone()),
        };
        if let Some(name) = annotation
            .and_then(|node| node.part(Kind::AnnotatedName))
            .and_then(|name| name.part(Kind::Identifier))
            .filter(|before| self.name(*before) == word)
        {
            self.say(at(name), Mention::Refer(Id::Local(symbol)));
        }
        self.add_name(word, local(scheme));
        let kind = match is_function {
            true => SymbolKind::Function,
            false => SymbolKind::Variable,
        };
        self.define_at(at(name), Id::Local(symbol), kind, Some(ty));
    }

    fn local_type(&mut self, node: Node<'t>) {
        let item = Lower::new(self.text, self.budget).type_item(node);
        let Some(Item::Type(item)) = item else {
            return;
        };
        let number = self.symbol();
        let place = (item.name.mark.start, item.name.mark.end);
        let kind = match (item.kind, &item.backing) {
            (TypeKind::Alias, _) => SymbolKind::TypeAlias,
            (_, TypeCode::Tags { .. }) => SymbolKind::Enum,
            _ => SymbolKind::Struct,
        };
        self.define_at(place, Id::Local(number), kind, None);
        // `Thing : thing` lets a type variable carry named methods.
        if let (TypeKind::Alias, TypeCode::Variable(variable)) = (item.kind, &item.backing) {
            self.scoped(|reader| reader.type_head(node));
            if let Some(variable) = self.variable(*variable) {
                let named = Named::Rigid {
                    number: variable,
                    symbol: number,
                };
                self.add_type(item.name.name(), named);
            }
            return;
        }
        if item.kind != TypeKind::Alias {
            self.add_type(item.name.name(), Named::Local(number));
        }
        self.define_parts(&item.backing);
        self.scoped(|reader| reader.type_head(node));
        let local = LocalType {
            definition: Definition {
                parameters: item.parameters.as_slice().into(),
                kind: item.kind,
                backing: Ty::Unknown,
                file: self.file,
                is_builtin: false,
            },
            members: FxHashMap::default(),
        };
        // Members can refer to their enclosing type.
        self.local_types.insert(number, local);
        let backing = self.outer(&self.ty(&item.backing), &item.parameters);
        if let Some(local) = self.local_types.get_mut(&number) {
            local.definition.backing = backing;
        }
        if item.kind == TypeKind::Alias {
            self.add_type(item.name.name(), Named::Local(number));
        }
        if let Some(members) = node.part(Kind::Members) {
            self.local_members(number, members);
        }
    }

    /// Local type members can refer to later members by name, but forward references
    /// have unknown types.
    fn local_members(&mut self, number: u32, members: Node<'t>) {
        self.scoped(|reader| {
            let mut ids: FxHashMap<Name, Option<u32>> = FxHashMap::default();
            for part in members.parts().filter(|part| part.k() == Kind::Value) {
                if !reader.budget.spend(1) {
                    return;
                }
                if let Some(name) = single_name(part) {
                    let id = reader.symbol();
                    let known = ids.entry(reader.name(name));
                    known.and_modify(|id| *id = None).or_insert(Some(id));
                }
            }
            let start = at(members).0;
            for (name, id) in &ids {
                reader.member(number, *name, (*id, start), &Scheme::unknown());
            }
            let mut annotation = None;
            for part in members.parts() {
                if !reader.budget.spend(1) {
                    return;
                }
                if matches!(part.k(), Kind::Annotation | Kind::DerivedMethod) {
                    annotation = Some(part);
                    continue;
                }
                let before = annotation.take();
                let Some(name) = single_name(part).filter(|_| part.k() == Kind::Value) else {
                    reader.statement(part);
                    continue;
                };
                let word = reader.name(name);
                let id = ids.get(&word).copied().flatten();
                let mark = reader.start();
                let is_general = is_general(part);
                let (ty, scheme) = reader.scoped(|reader| {
                    let (ty, scheme) = match before {
                        Some(node) => reader.annotation(node),
                        None => (reader.fresh(), None),
                    };
                    if let Some(body) = part.field("body") {
                        reader.expression(body, &ty);
                    }
                    (ty, scheme)
                });
                let (scheme, _) = match (scheme, is_general) {
                    (None, false) => reader.finish(&ty, mark, false),
                    (scheme, _) => reader.finish_value(&ty, mark, scheme),
                };
                if let Some(name) = before.and_then(|node| node.part(Kind::AnnotatedName)) {
                    reader.say(at(name), local_mention(id));
                }
                let own = id.unwrap_or_else(|| reader.symbol());
                reader.define_at(at(name), Id::Local(own), SymbolKind::Method, Some(ty));
                reader.member(number, word, (id, start), &scheme);
            }
        });
    }

    /// Registers both unqualified and type-qualified access to a local member.
    fn member(&mut self, of: u32, name: Name, (id, at): (Option<u32>, u32), scheme: &Scheme) {
        self.add_name(
            name,
            Local {
                id,
                at,
                scheme: Rc::new(scheme.clone()),
                functions: self.place.returns.len() as u32,
                pattern: 0,
            },
        );
        if let Some(local) = self.local_types.get_mut(&of) {
            local.members.insert(name, (id, scheme.clone()));
        }
    }

    // ---- control flow ----

    fn condition(&mut self, node: Node<'t>, ty: &Ty) {
        if node.has_error()
            && let Some(at) = crate::legacy_nested_callee(self.text, node, |n| self.budget.spend(n))
                .map(|(_, span)| (span.start as u32, span.end as u32))
            && !self.legacy_locals.contains(&at)
        {
            let id = self.nested_target(node, at);
            self.say(at, id.map_or(Mention::Open, Mention::Refer));
        }
        let bool = self.bool();
        let has_else = node.part(Kind::Else).is_some();
        let result = match has_else {
            true => ty.clone(),
            // Without `else`, the branch type does not constrain the result.
            false => self.fresh(),
        };
        for part in node.parts() {
            match part.k() {
                Kind::Then | Kind::Else => self.expression(part, &result),
                Kind::ElseIf => {
                    if let Some(guard) = part.field("guard") {
                        self.expression(guard, &bool);
                    }
                    if let Some(then) = part.part(Kind::Then) {
                        self.expression(then, &result);
                    }
                }
                _ => self.expression(part, &bool),
            }
        }
    }

    fn match_value(&mut self, node: Node<'t>, ty: &Ty) {
        let mut parts = node.parts().filter(|part| part.k() != Kind::MatchWord);
        let Some(value) = parts.next() else {
            return;
        };
        let of = self.any(value);
        for branch in parts.filter(|part| part.k() == Kind::MatchBranch) {
            if !self.budget.spend(1) {
                return;
            }
            self.scoped(|reader| {
                if let Some(pattern) = branch.field("pattern") {
                    reader.pattern(pattern, &of, SymbolKind::Variable);
                }
                if let Some(guard) = branch.part(Kind::Guard) {
                    let bool = reader.bool();
                    reader.expression(guard, &bool);
                }
                if let Some(value) = branch.field("expr") {
                    reader.expression(value, ty);
                }
            });
        }
    }

    fn for_loop(&mut self, node: Node<'t>) {
        let Some(iterable) = node.field("iterable") else {
            return;
        };
        let of = self.any(iterable);
        let item = self.fresh();
        let (ty, method) = match node.text(self.text).starts_with("for!") {
            true => ("Stream", "stream"),
            false => ("Iter", "iter"),
        };
        let iterator = self.builtin(ty, vec![item.clone()]);
        self.apply(
            &of,
            Use::Method {
                name: Name::of(method),
                ty: Ty::function(vec![of.clone()], iterator),
                site: None,
            },
        );
        self.scoped(|reader| {
            if let Some(pattern) = node.field("pattern") {
                reader.pattern(pattern, &item, SymbolKind::Variable);
            }
            if let Some(body) = node.field("body") {
                reader.any(body);
            }
        });
    }

    // ---- patterns ----

    fn pattern(&mut self, node: Node<'t>, ty: &Ty, kind: SymbolKind) {
        self.patterns += 1;
        self.pattern_part(node, ty, kind);
    }

    fn pattern_part(&mut self, node: Node<'t>, ty: &Ty, kind: SymbolKind) {
        let budget = self.budget;
        let read = budget.deeper(|| self.read_pattern(node, ty, kind));
        if read.is_none() {
            self.unread(node);
        }
    }

    /// Treat words in unreadable patterns as possible bindings that shadow earlier names.
    fn unread(&mut self, node: Node<'t>) {
        self.cut.push(at(node));
        // Scan text directly because error nodes can omit identifiers.
        for (name, at) in self.words(node) {
            if !self.budget.spend(1) {
                return;
            }
            let local = Local {
                id: None,
                at: at.0,
                scheme: Rc::new(Scheme::unknown()),
                functions: self.place.returns.len() as u32,
                pattern: self.patterns,
            };
            self.add_name(name, local);
        }
    }

    fn read_pattern(&mut self, node: Node<'t>, ty: &Ty, kind: SymbolKind) {
        match node.k() {
            Kind::NamePattern => {
                if let Some(name) = node.part(Kind::Identifier) {
                    self.declare(name, ty, kind, false);
                }
            }
            Kind::VariablePattern => {
                let name = node.part(Kind::NamePattern);
                if let Some(name) = name.and_then(|name| name.part(Kind::Identifier)) {
                    self.declare(name, ty, kind, true);
                }
            }
            Kind::Const => self.literal(node, ty),
            Kind::ConstPattern => {
                if node.part(Kind::StringCapture).is_none() {
                    return self.literal(node, ty);
                }
                let text = self.builtin("Str", Vec::new());
                self.unify(ty, &text);
                for capture in node.parts().filter(|part| part.k() == Kind::StringCapture) {
                    if let Some(name) = capture.parts().next() {
                        self.pattern_part(name, &text, kind);
                    }
                }
            }
            Kind::ParenthesizedPattern | Kind::EitherPattern | Kind::BothPattern => {
                for part in node.parts() {
                    self.pattern_part(part, ty, kind);
                }
            }
            Kind::ListPattern => {
                let item = self.fresh();
                let list = self.builtin("List", vec![item.clone()]);
                self.unify(ty, &list);
                for part in node.parts() {
                    match part.k() {
                        Kind::SpreadPattern => self.rest(part, &list, kind),
                        _ => self.pattern_part(part, &item, kind),
                    }
                }
            }
            Kind::TuplePattern => {
                let parts: Vec<_> = node.parts().collect();
                if let [one] = parts[..] {
                    return self.pattern_part(one, ty, kind);
                }
                if !self.budget.spend(parts.len()) {
                    return;
                }
                let types: Vec<_> = parts.iter().map(|_| self.fresh()).collect();
                self.unify(ty, &Ty::Tuple(types.clone().into()));
                for (part, ty) in parts.into_iter().zip(types) {
                    self.pattern_part(part, &ty, kind);
                }
            }
            Kind::TagPattern => {
                let values: Vec<_> = node.fields("args").collect();
                if !self.budget.spend(values.len()) {
                    return;
                }
                let types: Vec<_> = values.iter().map(|_| self.fresh()).collect();
                if let Some(tag) = node.part(Kind::Tag) {
                    self.tag_name(tag, types.clone(), ty);
                }
                for (value, ty) in values.into_iter().zip(types) {
                    self.pattern_part(value, &ty, kind);
                }
            }
            Kind::NominalPattern => {
                let of = self.constructed(node);
                self.unify(ty, &of);
                let values: Vec<_> = node.fields("value").collect();
                let types = self.contents(&of, values.len());
                for (value, ty) in values.into_iter().zip(types) {
                    self.pattern_part(value, &ty, kind);
                }
            }
            Kind::NominalRecordPattern => {
                let of = self.constructed(node);
                self.unify(ty, &of);
                self.record_pattern(node, &of, kind);
            }
            Kind::RecordPattern => self.record_pattern(node, ty, kind),
            Kind::SpreadPattern => self.rest(node, &Ty::Unknown, kind),
            Kind::AsPattern => {
                if let Some(pattern) = node.field("pattern") {
                    self.pattern_part(pattern, ty, kind);
                }
                if let Some(name) = node.part(Kind::Identifier) {
                    self.declare(name, ty, kind, false);
                }
            }
            Kind::Error => self.unread(node),
            _ => {}
        }
    }

    /// `.. as rest`
    fn rest(&mut self, node: Node<'t>, ty: &Ty, kind: SymbolKind) {
        if let Some(name) = node.part(Kind::Identifier) {
            self.declare(name, ty, kind, false);
        }
    }

    fn project_field(&mut self, name: Node<'t>, ty: &Ty) -> Ty {
        let of = self.fresh();
        let site = self.site(at(name));
        self.apply(
            ty,
            Use::Field {
                name: self.name(name),
                ty: of.clone(),
                site,
                is_optional: false,
            },
        );
        of
    }

    fn record_pattern(&mut self, node: Node<'t>, ty: &Ty, kind: SymbolKind) {
        for part in node.parts() {
            if !self.budget.spend(1) {
                return;
            }
            match part.k() {
                Kind::SpreadPattern => self.rest(part, &Ty::Unknown, kind),
                Kind::RecordFieldPattern => {
                    let Some(name) = part.part(Kind::FieldName) else {
                        continue;
                    };
                    let of = self.project_field(name, ty);
                    match part.parts().nth(1) {
                        Some(pattern) if pattern.k() != Kind::DefaultValue => {
                            self.pattern_part(pattern, &of, kind);
                        }
                        // `{ name ?? fallback }` binds `name`, not the fallback expression.
                        _ => {
                            if let Some(value) = part.part(Kind::Body) {
                                self.expression(value, &of);
                            }
                            self.declare(name, &of, kind, false);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn declare(&mut self, node: Node<'t>, ty: &Ty, kind: SymbolKind, is_new: bool) {
        let place = at(node);
        // A lifted pattern already has its local symbols, including field puns.
        if self.legacy_locals.contains(&place) {
            return;
        }
        if let Some(Id::Key(key)) = self.idents.get(&place.0) {
            return self.set_own_type(*key, ty.clone());
        }
        let name = self.name(node);
        let known = self.place.names.get(&name).and_then(|all| all.last());
        let is_variable = !is_new && node.text(self.text).starts_with('$');
        // Both sides of `|` declare the same names.
        let is_same = |known: &&Local| is_variable || known.pattern == self.patterns;
        if let Some(known) = known.filter(is_same).cloned() {
            self.say(place, local_mention(known.id));
            return self.unify(ty, &known.scheme.ty);
        }
        let id = self.symbol();
        self.define_at(place, Id::Local(id), kind, Some(ty.clone()));
        self.add_name(
            name,
            Local {
                id: Some(id),
                at: place.0,
                scheme: Rc::new(Scheme::of(ty.clone())),
                functions: self.place.returns.len() as u32,
                pattern: self.patterns,
            },
        );
    }
}

fn is_declaration(node: Node<'_>) -> bool {
    matches!(
        node.k(),
        Kind::Value | Kind::Var | Kind::Alias | Kind::Nominal | Kind::Opaque
    )
}

/// `|>` and `->` supply their argument to the innermost call, e.g. `f` in `f(a).b(c)?`.
fn innermost(mut node: Node<'_>) -> Node<'_> {
    loop {
        let next = match node.k() {
            Kind::FieldAccess | Kind::TupleAccess => node.field("target"),
            Kind::Suffixed => node.parts().next(),
            Kind::Call => {
                let caller = node.field("caller");
                caller.filter(|caller| !matches!(caller.k(), Kind::Variable | Kind::TagValue))
            }
            _ => None,
        };
        match next {
            Some(next) => node = next,
            None => return node,
        }
    }
}
