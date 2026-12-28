//! What expressions stand for, and the types of values.

use smallvec::SmallVec;

use crate::ast::{After, Binary, Direction, Element, Expr, First, Ident, Literal, Unary};
use crate::members::Found;
use crate::names::Word;
use crate::resolver::{Resolver, Target, Value, ValueKind};
use crate::types::{Form, Owner, Ty, Tys};

pub(crate) type Types = SmallVec<[Ty; 6]>;

impl<'a> Resolver<'a, '_> {
    /// The type that an expression stands for.
    pub(crate) fn ty(&mut self, expr: &'a Expr) -> Ty {
        let value = self.expr(expr);
        self.as_type(value)
    }

    /// The type of the value that an expression has.
    pub(crate) fn value(&mut self, expr: &'a Expr) -> Ty {
        let value = self.expr(expr);
        self.as_value(value)
    }

    pub(crate) fn as_type(&self, value: Value) -> Ty {
        match value.kind {
            ValueKind::Type if value.generic.is_none() => value.ty,
            ValueKind::Foreign => value.ty,
            // From a package of which nobody knows what its names are.
            ValueKind::Value if value.ty == Ty::OUTSIDE => Ty::OUTSIDE,
            _ => Ty::UNKNOWN,
        }
    }

    pub(crate) fn as_value(&self, value: Value) -> Ty {
        match value.kind {
            ValueKind::Value if value.generic.is_none() => value.ty,
            ValueKind::Foreign => self.outside(value.ty),
            _ => Ty::UNKNOWN,
        }
    }

    /// Something from outside that has to do with this type.
    pub(crate) fn outside(&self, ty: Ty) -> Ty {
        match self.types.has_own(ty) {
            true => Ty::UNKNOWN,
            false => Ty::OUTSIDE,
        }
    }

    pub(crate) fn expr(&mut self, expr: &'a Expr) -> Value {
        self.part(expr, expr.after.len())
    }

    /// Looks at an expression without what comes after so many of its parts.
    pub(crate) fn part(&mut self, expr: &'a Expr, count: usize) -> Value {
        self.nested(Value::UNKNOWN, |this| {
            let after = &expr.after[..count];
            let is_base = matches!(
                after.first(),
                Some(After::Selector(_) | After::Unsettled(_))
            );
            let mut value = this.first(&expr.first, is_base);
            for after in after {
                if !this.spend(1) {
                    return Value::UNKNOWN;
                }
                value = this.after(value, after);
            }
            value
        })
    }

    fn first(&mut self, first: &'a First, is_base: bool) -> Value {
        match first {
            First::Unknown => Value::UNKNOWN,
            First::Ident(ident) => self.name(*ident, is_base),
            First::Int(_) => Value::of(Ty::UNTYPED_INT),
            First::Literal(literal) => Value::of(match literal {
                Literal::Float => Ty::UNTYPED_FLOAT,
                Literal::Imaginary => Ty::UNTYPED_COMPLEX,
                Literal::Char => Ty::UNTYPED_RUNE,
                Literal::Text => Ty::UNTYPED_STRING,
            }),
            First::Star(inner) => {
                let value = self.expr(inner);
                if value.kind == ValueKind::Value && value.generic.is_none() {
                    let core = self.core(value.ty);
                    return Value::of(match self.form(core) {
                        Form::Pointer(inner) => inner,
                        _ if core.is_vague() => core,
                        _ => Ty::UNKNOWN,
                    });
                }
                let ty = self.as_type(value);
                Value {
                    ty: self.make(Form::Pointer(ty)),
                    generic: None,
                    ..value
                }
            }
            First::Unary { operator, inner } => {
                let ty = self.value(inner);
                Value::of(match operator {
                    Unary::Number | Unary::Tilde => ty,
                    Unary::Not => match ty {
                        Ty::UNKNOWN | Ty::OUTSIDE => Ty::UNTYPED_BOOL,
                        ty => ty,
                    },
                    Unary::Address => self.make(Form::Pointer(ty)),
                    Unary::Receive => {
                        let core = self.core(ty);
                        match self.form(core) {
                            Form::Chan(_, element) => element,
                            _ if core.is_vague() => core,
                            _ => Ty::UNKNOWN,
                        }
                    }
                })
            }
            First::Paren(inner) => self.expr(inner),
            First::Function(function) => {
                self.env.scope.enter();
                let ty = self.signature(&function.signature, true);
                if let Some(body) = &function.body {
                    self.function_body(body);
                }
                self.env.scope.leave();
                Value::of(ty)
            }
            First::Elements(elements) => {
                self.elements(elements, Ty::UNKNOWN);
                Value::UNKNOWN
            }
            First::Array { length, element } => {
                let mut number = None;
                if let Some(length) = length {
                    if self.env.is_recording {
                        self.expr(length);
                    }
                    number = self.number(length, None);
                }
                let element = self.ty(element);
                let form = Form::Array(element, number.unwrap_or(u64::MAX));
                Value::of_type(self.make(form))
            }
            First::SliceOf(element) => {
                let element = self.ty(element);
                Value::of_type(self.make(Form::Slice(element)))
            }
            First::Map { key, value } => {
                let (key, value) = (self.ty(key), self.ty(value));
                Value::of_type(self.make(Form::Map(key, value)))
            }
            First::Chan { direction, element } => {
                let element = self.ty(element);
                Value::of_type(self.make(Form::Chan(*direction, element)))
            }
            First::FunctionType(signature) => Value::of_type(self.signature(signature, false)),
            First::Struct(ty) => Value::of_type(self.struct_type(ty)),
            First::Interface(ty) => Value::of_type(self.interface_type(ty)),
        }
    }

    fn after(&mut self, value: Value, after: &'a After) -> Value {
        match after {
            After::Selector(name) => self.select(value, *name),
            After::Unsettled(name) => match value.kind {
                ValueKind::Package(_) => self.select(value, *name),
                _ => {
                    self.link(*name, Target::Member);
                    Value::UNKNOWN
                }
            },
            After::Index(list) => self.index(value, list),
            After::Slice(list) => {
                list.iter().for_each(|expr| _ = self.expr(expr));
                let ty = self.as_value(value);
                let core = self.core(ty);
                Value::of(match self.form(core) {
                    Form::Array(element, _) => self.make(Form::Slice(element)),
                    Form::Pointer(inner) => {
                        let array = self.core(inner);
                        match self.form(array) {
                            Form::Array(element, _) => self.make(Form::Slice(element)),
                            _ if array.is_vague() => array,
                            _ => Ty::UNKNOWN,
                        }
                    }
                    _ => ty,
                })
            }
            After::Call {
                arguments,
                is_spread,
            } => self.call(value, arguments, *is_spread),
            After::Assert(ty) => match ty {
                Some(ty) => Value::of(self.ty(ty)),
                None => value,
            },
            After::Elements(elements) => {
                let ty = self.as_type(value);
                self.elements(elements, ty);
                Value::of(ty)
            }
            After::Binary { operator, right } => {
                let (left, right) = (self.as_value(value), self.value(right));
                Value::of(binary(*operator, left, right))
            }
        }
    }

    /// What `value.name` is.
    fn select(&mut self, value: Value, ident: Ident) -> Value {
        if ident.name.is_blank() {
            return Value::UNKNOWN;
        }
        let ty = match value.kind {
            ValueKind::Package(imported) => return self.name_in(imported, ident),
            ValueKind::Builtin(_) => Ty::UNKNOWN,
            ValueKind::Foreign => self.outside(value.ty),
            ValueKind::Type | ValueKind::Value => value.ty,
        };
        match self.member(ty, ident.name) {
            Found::Member {
                target,
                mut ty,
                generic,
                is_method,
            } => {
                self.link(ident, target);
                // `T.method` takes the receiver as its first argument.
                if value.kind == ValueKind::Type
                    && is_method
                    && let Form::Function {
                        params,
                        results,
                        is_variadic,
                    } = self.form(ty)
                {
                    let mut all = vec![value.ty];
                    all.extend(self.types.list(params));
                    ty = Ty::UNKNOWN;
                    if value.generic.is_none() {
                        let params = self.list(&all);
                        ty = self.make(Form::Function {
                            params,
                            results,
                            is_variadic,
                        });
                    }
                }
                Value {
                    generic,
                    ..Value::of(ty)
                }
            }
            Found::Outside => {
                self.link(ident, Target::Outside);
                Value::of(Ty::OUTSIDE)
            }
            Found::Unclear | Found::Missing => {
                self.link(ident, Target::Member);
                Value::UNKNOWN
            }
        }
    }

    fn index(&mut self, value: Value, list: &'a [Expr]) -> Value {
        if let Some(owner) = value.generic {
            let given = list.iter().map(|expr| self.ty(expr));
            let given = given.collect::<Types>();
            return self.with_arguments(value, owner, &given);
        }
        if let (ValueKind::Foreign, Form::Foreign(path, name, Tys::NONE)) =
            (value.kind, self.form(value.ty))
        {
            let mut types = Types::new();
            for expr in list {
                let argument = self.expr(expr);
                if !matches!(argument.kind, ValueKind::Type | ValueKind::Foreign) {
                    return Value::of(self.outside(value.ty));
                }
                types.push(self.as_type(argument));
            }
            let args = self.list(&types);
            let is_own = self.types.has_own(value.ty);
            let ty = self.make_own(Form::Foreign(path, name, args), is_own);
            return Value::of_kind(ValueKind::Foreign, ty);
        }
        list.iter().for_each(|expr| _ = self.expr(expr));
        if let Some(First::Unknown) = list.last().map(|last| &last.first) {
            return Value::UNKNOWN;
        }
        let ty = self.as_value(value);
        let parts = self.parts(ty);
        Value::of(parts.map_or(Ty::UNKNOWN, |(_, element)| element))
    }

    /// Puts types in for the first type parameters.
    fn with_arguments(&mut self, value: Value, owner: Owner, given: &[Ty]) -> Value {
        let params = self.owner(owner).params;
        let count = self.types.list(params).len();
        if given.len() < count {
            return Value {
                given: self.list(given),
                ..value
            };
        }
        let given = self.list(&given[..count]);
        Value {
            ty: self.replace(value.ty, params, given),
            generic: None,
            ..value
        }
    }

    /// The types of arguments. Those of a single call can be its results.
    fn arguments(&mut self, arguments: &'a [Expr]) -> Types {
        let mut types = Types::new();
        for argument in arguments {
            types.push(self.value(argument));
        }
        if let [only] = types[..]
            && let Form::Tuple(list) = self.form(only)
        {
            types = self.types.list(list).into();
            let _ = self.spend(types.len());
        }
        types
    }

    fn call(&mut self, value: Value, arguments: &'a [Expr], is_spread: bool) -> Value {
        match value.kind {
            ValueKind::Builtin(word) => self.builtin(word, arguments),
            ValueKind::Type => {
                self.arguments(arguments);
                Value::of(self.as_type(value))
            }
            ValueKind::Package(_) => {
                self.arguments(arguments);
                Value::UNKNOWN
            }
            ValueKind::Foreign => {
                // It can be generic, and then its result has something to do with the arguments.
                let types = self.arguments(arguments);
                let is_own = types.iter().any(|ty| self.types.has_own(*ty));
                Value::of(match is_own {
                    true => Ty::UNKNOWN,
                    false => self.outside(value.ty),
                })
            }
            ValueKind::Value => {
                let core = self.core(value.ty);
                let types = self.arguments(arguments);
                let Form::Function {
                    params,
                    mut results,
                    is_variadic,
                } = self.form(core)
                else {
                    return Value::of(if core.is_vague() { core } else { Ty::UNKNOWN });
                };
                if let Some(owner) = value.generic {
                    let inferred = self.infer(
                        owner,
                        value.given,
                        params,
                        is_variadic && !is_spread,
                        &types,
                    );
                    let own = self.owner(owner).params;
                    results = self.replace_all(results, own, inferred);
                }
                let list = self.types.list(results);
                Value::of(match list {
                    [ty] => *ty,
                    _ => self.make(Form::Tuple(results)),
                })
            }
        }
    }

    fn builtin(&mut self, word: Word, arguments: &'a [Expr]) -> Value {
        if matches!(word, Word::Make | Word::New)
            && let [first, rest @ ..] = arguments
        {
            let value = self.expr(first);
            rest.iter().for_each(|expr| _ = self.expr(expr));
            if word == Word::Make {
                return Value::of(self.as_type(value));
            }
            // Since Go 1.26 it also takes a value.
            let ty = match value.kind {
                ValueKind::Value if value.ty != Ty::OUTSIDE => self.as_value(value).of_variable(),
                _ => self.as_type(value),
            };
            return Value::of(self.make(Form::Pointer(ty)));
        }
        let types = self.arguments(arguments);
        Value::of(match word {
            Word::Append => match types.first() {
                Some(ty) if *ty != Ty::NIL => *ty,
                _ => Ty::UNKNOWN,
            },
            Word::Cap | Word::Copy | Word::Len => Ty::INT,
            Word::Complex | Word::Imag | Word::Real => Ty::OUTSIDE,
            Word::Max | Word::Min => {
                let typed = types.iter().find(|ty| !ty.is_untyped());
                let untyped = types.iter().max();
                typed.or(untyped).copied().unwrap_or(Ty::UNKNOWN)
            }
            Word::Recover => Ty::ANY,
            _ => self.make(Form::Tuple(Tys::NONE)),
        })
    }

    /// Looks at the elements of a literal with this type.
    fn elements(&mut self, elements: &'a [Element], ty: Ty) {
        let core = self.core(ty);
        for Element { key, value } in elements {
            if !self.spend(1) {
                return;
            }
            let mut types = (Ty::UNKNOWN, Ty::UNKNOWN);
            match self.form(core) {
                Form::Struct(number, _) => {
                    if let Some(name) = key.as_ref().and_then(Expr::as_ident) {
                        let info = self.struct_info(number);
                        let target = match info.with_name(name.name)[..] {
                            [at] => info.package.target(info.fields[at].target),
                            // Since Go 1.27 it can be a field of an embedded struct.
                            _ => match self.member(core, name.name) {
                                Found::Member {
                                    target,
                                    is_method: false,
                                    ..
                                } => target,
                                Found::Outside => Target::Outside,
                                _ => Target::Member,
                            },
                        };
                        self.link(name, target);
                        self.element(value, Ty::UNKNOWN);
                        continue;
                    }
                }
                Form::Slice(element) | Form::Array(element, _) => types.1 = element,
                Form::Map(key, value) => types = (key, value),
                _ => {
                    // Go has no literals of any other known type. So a file that cannot be read can
                    // declare another one with this name.
                    let ty = if core.is_vague() { core } else { Ty::UNKNOWN };
                    types = (ty, ty);
                    if let Some(name) = key.as_ref().and_then(Expr::as_ident)
                        && self.is_unclear_key(name, ty)
                    {
                        self.element(value, ty);
                        continue;
                    }
                }
            }
            if let Some(key) = key {
                self.element(key, types.0);
            }
            self.element(value, types.1);
        }
    }

    /// Links a name in front of `:` when nobody knows whether it is a field or the key of a map.
    /// Returns `false` if it can only be a key.
    fn is_unclear_key(&mut self, ident: Ident, ty: Ty) -> bool {
        if ty == Ty::OUTSIDE && !ident.name.is_exported() {
            return false;
        }
        let is_declared = self.env.scope.get(ident.name).is_some()
            || self.in_package(self.env.package, ident.name).is_some();
        let target = match (is_declared, ty) {
            (true, _) => Target::Open,
            (_, Ty::OUTSIDE) => Target::Outside,
            _ => Target::Member,
        };
        self.link(ident, target);
        true
    }

    fn element(&mut self, expr: &'a Expr, ty: Ty) {
        let (First::Elements(elements), []) = (&expr.first, &expr.after[..]) else {
            self.expr(expr);
            return;
        };
        let core = self.core(ty);
        let ty = match self.form(core) {
            Form::Pointer(inner) => inner,
            _ => ty,
        };
        self.nested((), |this| this.elements(elements, ty));
    }

    /// The types of several values that a single expression has.
    pub(crate) fn several(&mut self, expr: &'a Expr, count: usize) -> Vec<Ty> {
        let ty = self.value(expr);
        if !self.spend(count) {
            return Vec::new();
        }
        if let Form::Tuple(list) = self.form(ty) {
            return self.types.list(list).to_vec();
        }
        let expr = expr.inner();
        let has_two = match (&expr.first, expr.after.last()) {
            (_, Some(After::Index(_) | After::Assert(_))) => true,
            (First::Unary { operator, .. }, None) => *operator == Unary::Receive,
            _ => false,
        };
        match has_two && count == 2 {
            true => vec![ty, Ty::UNTYPED_BOOL],
            false if ty.is_vague() => vec![ty; count],
            false => Vec::new(),
        }
    }

    /// The types of the variables in front of `:= range`.
    pub(crate) fn range_types(&mut self, over: Ty) -> (Ty, Ty) {
        let core = self.core(over);
        if core.is_integer() {
            return (over.of_variable(), Ty::UNKNOWN);
        }
        match self.form(core) {
            _ if matches!(core, Ty::STRING | Ty::UNTYPED_STRING) => (Ty::INT, Ty::INT32),
            Form::Chan(direction, element) if direction != Direction::Send => {
                (element, Ty::UNKNOWN)
            }
            Form::Function { params, .. } => {
                let mut types = (Ty::UNKNOWN, Ty::UNKNOWN);
                if let [yielding] = self.types.list(params)[..] {
                    let yielding = self.core(yielding);
                    if let Form::Function { params, .. } = self.form(yielding) {
                        let list = self.types.list(params);
                        types.0 = list.first().copied().unwrap_or(Ty::UNKNOWN);
                        types.1 = list.get(1).copied().unwrap_or(Ty::UNKNOWN);
                    }
                }
                types
            }
            _ => self.parts(over).unwrap_or((Ty::UNKNOWN, Ty::UNKNOWN)),
        }
    }
}

/// The type of what an operator makes of two values.
fn binary(operator: Binary, left: Ty, right: Ty) -> Ty {
    match operator {
        Binary::Compare => Ty::UNTYPED_BOOL,
        Binary::Shift => left,
        _ => match (left.is_untyped(), right.is_untyped()) {
            // `UNTYPED_INT < UNTYPED_RUNE < UNTYPED_FLOAT < UNTYPED_COMPLEX`
            (true, true) => left.max(right),
            (true, false) => right,
            (false, true) => left,
            // Both are the same, but maybe only one is known.
            (false, false) if left.is_vague() => right,
            _ => left,
        },
    }
}
