//! Name resolution in Rust bodies, including pattern bindings and macro expansions.
//! Calls can use a trait signature for inference before the argument types identify
//! the impl to link. `Body::finish` retries those links under each call's `cfg`.

mod contracts;

use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ast::{
    Ast, Import, Intern, ItemData, List, LocalNames, Name, Path, PathId, Segment, Shape, Span,
};
use crate::cfg::Removal;
use crate::infer::{Associated, Infer, Lookup, Step};
use crate::lower::{Lower, array_length, condition, is_declaration, item_call};
use crate::project::{DefId, Meaning, ModuleId, Primitive, Res, Space};
use crate::syntax::{Field, Kind, MAX_DEPTH, NodeExt, parse};
use crate::tokens::{
    Expansion, MAX_NESTING, Origin, PARSE_COST, Snippet, Token, TokenKind, captured_names, inside,
    nesting, position, split_tokens, tokenize, write_tokens,
};
use crate::types::{Args, Made, NO_VARIANT, Reader, Signature, Start, Target, Ty, View};

/// Parsed text with a mapping back to source spans.
#[derive(Clone, Copy)]
pub(crate) struct Text<'t> {
    pub text: &'t str,
    pub origin: &'t Origin,
}

/// Per-file references and local definitions in source coordinates.
#[derive(Debug, Default)]
pub(crate) struct Links {
    pub links: Vec<(Span, Target)>,
    /// Rattle argument reads, which never participate in Rust path resolution.
    pub contract_reads: Vec<(Span, Target)>,
    /// Locals that an open contract read might refer to, for SCIP candidate markers.
    pub incomplete_locals: FxHashSet<u32>,
    /// Declaration spans indexed by local ID.
    pub locals: Vec<Span>,
    /// Repeated macro substitutions of one span share a local ID.
    local_at: FxHashMap<Span, u32>,
}

impl Links {
    pub(crate) fn add(&mut self, span: Span, target: Target) {
        if !span.is_none() {
            self.links.push((span, target));
        }
    }

    /// Link each import segment and give the alias all distinct final targets.
    pub(crate) fn add_import(
        &mut self,
        ast: &Ast,
        import: &Import,
        resolve: impl FnOnce(&mut dyn FnMut(usize, Meaning)) -> (Meaning, usize),
    ) -> Meaning {
        let segments = ast.segments(import.path);
        let mut last = Vec::new();
        let count = segments.len();
        let (meaning, understood) = resolve(&mut |index, meaning| {
            let span = segments[index].span;
            if index + 1 < count || import.is_glob {
                let found = meaning.get(Space::Types);
                return self.add(span, found.map_or(Target::Open, Target::from));
            }
            for found in meaning.each.into_iter().flatten() {
                let target = Target::from(found);
                if !last.contains(&target) {
                    last.push(target);
                }
            }
            if last.is_empty() {
                last.push(Target::Open);
            }
            for target in &last {
                self.add(span, *target);
            }
        });
        for target in last {
            self.add(import.alias, target);
        }
        if understood < count || meaning.is_empty() {
            return Meaning::everywhere(Res::Unknown);
        }
        meaning
    }

    fn add_local(&mut self, span: Span) -> u32 {
        let number = self.locals.len() as u32;
        if !span.is_none() {
            if let Some(known) = self.local_at.get(&span) {
                return *known;
            }
            self.local_at.insert(span, number);
        }
        self.locals.push(span);
        self.add(span, Target::Local(number));
        number
    }
}

struct Variable {
    name: Name,
    /// Distinguishes source bindings (including `self`) from macro-generated bindings.
    is_placed: bool,
    number: u32,
    ty: Ty,
    /// Underlying `T` if the binding may be by value or reference. `ty` is then unknown.
    behind: Option<Ty>,
    scope: ModuleId,
}

/// Hygiene boundary for one nested macro expansion.
struct Call {
    /// Local stack length before expansion.
    variables: usize,
    /// Forwarded names that can refer to locals in the enclosing expansion.
    passed: FxHashSet<Name>,
}

enum Found<'v> {
    None,
    One(&'v Variable),
    Open,
}

/// Trait member awaiting impl selection.
struct Waiting {
    span: Span,
    associated: Associated,
    /// Restore the use site's `cfg` context during deferred lookup.
    removal: Removal,
}

/// Binding mode inherited by subpatterns.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Move,
    Ref(bool),
    /// Match ergonomics depend on an unresolved reference type.
    Unknown,
}

struct Loop {
    result: Ty,
    has_break: bool,
}

pub(crate) struct Body<'b, 'p> {
    view: &'b View<'p>,
    infer: Infer<'b, 'p>,
    names: &'b mut LocalNames<'p>,
    out: &'b mut Links,
    owner: Option<DefId>,
    scope: ModuleId,
    /// Item and block IDs by start offset. Unavailable in macro snippets.
    items: Option<&'b FxHashMap<u32, DefId>>,
    variables: Vec<Variable>,
    /// Excluded bindings remain candidates under matching `cfg` flags.
    removed_variables: Vec<(Removal, Variable)>,
    calls: Vec<Call>,
    /// First local in the current pattern, shared across or-pattern alternatives.
    pattern_start: usize,
    /// Possible underlying type of the last local used as a receiver.
    behind: Option<Ty>,
    result: Ty,
    loops: Vec<Loop>,
    waiting: Vec<Waiting>,
    /// Outermost macro call's definition and source offset.
    macro_place: (DefId, u32),
    expansions: u8,
    /// Inside a `cfg`-excluded branch of an expansion.
    is_left_out: bool,
    /// Statement macros can introduce bindings into the surrounding scope.
    is_statement: bool,
    /// Expression and pattern depth across macro boundaries.
    depth: usize,
}

const MAX_EXPANSIONS: u8 = 16;

impl<'b, 'p> Body<'b, 'p> {
    pub(crate) fn new(
        view: &'b View<'p>,
        names: &'b mut LocalNames<'p>,
        out: &'b mut Links,
        owner: DefId,
        scope: ModuleId,
        items: &'b FxHashMap<u32, DefId>,
    ) -> Self {
        Self {
            view,
            infer: Infer::new(view, Some(owner)),
            names,
            out,
            owner: Some(owner),
            scope,
            items: Some(items),
            variables: Vec::new(),
            removed_variables: Vec::new(),
            calls: Vec::new(),
            pattern_start: 0,
            behind: None,
            result: Ty::Unknown,
            loops: Vec::new(),
            waiting: Vec::new(),
            macro_place: (owner, view.item(owner).place.start),
            expansions: 0,
            is_left_out: false,
            is_statement: false,
            depth: 0,
        }
    }

    pub(crate) fn function(&mut self, s: Text<'_>, node: Node<'_>, id: DefId) {
        let types = self.view.types(id);
        let Signature::Function {
            parameters,
            has_receiver,
            result,
        } = &types.signature
        else {
            return;
        };
        let mut parameters = parameters.iter().cloned();
        // Rattle contracts can refer to the written receiver just like any argument.
        let receiver = |name: Option<Node<'_>>| {
            name.filter(|_| contracts::has_clauses(node))
                .map_or(Span::NONE, |name| s.origin.span(name.place()))
        };
        if let Some(list) = node.field(Field::Parameters) {
            let mut removal = Removal::KEPT;
            for part in list.parts() {
                if part.k() == Kind::AttributeItem {
                    removal = removal.and(self.removal(s, part));
                    continue;
                }
                let removal = std::mem::take(&mut removal);
                if !removal.is_kept() {
                    self.removed(removal, |body| {
                        let ty = part.field(Field::Type).map(|ty| body.read_type(s, ty));
                        if let Some(pattern) = part.field(Field::Pattern) {
                            body.bind(s, pattern, &ty.unwrap_or(Ty::Unknown));
                        }
                    });
                    continue;
                }
                match part.k() {
                    Kind::SelfParameter => {
                        let ty = parameters.next().unwrap_or(Ty::Unknown);
                        let span = receiver(part.part(Kind::SelfValue));
                        self.add_variable(Name::SELF, span, ty);
                    }
                    Kind::Parameter => {
                        let ty = parameters.next().unwrap_or(Ty::Unknown);
                        let ty = self.infer.normalize(&ty, 0);
                        if let Some(ty) = part.field(Field::Type) {
                            self.lengths(s, ty);
                        }
                        if let Some(pattern) = part.field(Field::Pattern) {
                            if *has_receiver && pattern.k() == Kind::SelfValue {
                                self.add_variable(Name::SELF, receiver(Some(pattern)), ty);
                            } else {
                                self.bind(s, pattern, &ty);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        self.contracts(s, node, 0);
        let mut result = result.clone();
        if let ItemData::Function { is_async: true, .. } = self.view.item(id).data
            && let Ty::Impl(bounds) = &result
            && let Some((_, output)) = bounds.first().and_then(|bound| bound.bindings.first())
        {
            result = output.clone();
        }
        self.result = self.infer.normalize(&result, 0);
        if let Some(result) = node.field(Field::ReturnType) {
            self.lengths(s, result);
        }
        if let Some(body) = node.field(Field::Body) {
            let expected = self.result.clone();
            let found = self.expr(s, body, &expected);
            self.infer.coerce(&found, &expected);
        }
        self.finish();
    }

    /// Resolve a constant, static initializer or enum discriminant against its expected type.
    pub(crate) fn value(&mut self, s: Text<'_>, node: Node<'_>, ty: &Ty) {
        let expected = self.infer.normalize(ty, 0);
        let found = self.expr(s, node, &expected);
        self.infer.coerce(&found, &expected);
        self.finish();
    }

    /// Resolve expressions embedded in types, including array lengths and const blocks.
    pub(crate) fn lengths(&mut self, s: Text<'_>, node: Node<'_>) {
        let length = match node.k() {
            Kind::ArrayType => node.field(Field::Length),
            _ => None,
        };
        for part in node.parts() {
            if Some(part) == length {
                self.expr(s, part, &Ty::Primitive(Primitive::USIZE));
            } else if part.k() == Kind::Block {
                self.expr(s, part, &Ty::Unknown);
            } else {
                self.lengths(s, part);
            }
        }
    }

    /// Retry deferred trait links after settling the body's type constraints.
    pub(crate) fn finish(&mut self) {
        self.infer.settle();
        self.view.forget_made(0);
        for Waiting {
            span,
            associated,
            removal,
        } in std::mem::take(&mut self.waiting)
        {
            let outer = self.view.set_removal(removal);
            let found = self.infer.implementing(&associated);
            self.view.set_removal(outer);
            self.out.add(span, found.map_or(Target::Open, Target::Def));
        }
    }

    // Local bindings and macro hygiene

    fn add_variable(&mut self, name: Name, span: Span, ty: Ty) {
        self.add_bound(name, span, ty, Mode::Move);
    }

    fn add_bound(&mut self, name: Name, span: Span, ty: Ty, mode: Mode) {
        let (ty, behind) = match mode {
            Mode::Move => (ty, None),
            Mode::Ref(is_mutable) => (Ty::Ref(is_mutable, ty.into()), None),
            Mode::Unknown if matches!(ty, Ty::Unknown | Ty::Var(_)) => (ty, None),
            Mode::Unknown => (Ty::Unknown, Some(ty)),
        };
        let number = self.out.add_local(span);
        self.variables.push(Variable {
            name,
            is_placed: name == Name::SELF || !span.is_none(),
            number,
            ty,
            behind,
            scope: self.scope,
        });
    }

    fn lower<'t>(&'t mut self, s: Text<'t>, ast: &'t mut Ast) -> Lower<'t, LocalNames<'p>> {
        Lower {
            text: s.text,
            origin: s.origin,
            ast,
            names: self.names,
        }
    }

    fn name(&mut self, s: Text<'_>, node: Node<'_>) -> (Name, Span) {
        let text = node.text(s.text);
        let name = self.names.intern(text.strip_prefix("r#").unwrap_or(text));
        (name, s.origin.span(node.place()))
    }

    fn with_reader<R>(&mut self, ast: &Ast, read: impl FnOnce(&mut Reader<'_, 'p>) -> R) -> R {
        let (out, infer) = (&mut *self.out, &mut self.infer);
        let mut reader = Reader {
            view: self.view,
            ast,
            scope: self.scope,
            owner: self.owner,
            link: &mut |span, target| out.add(span, target),
            elide: &mut || infer.fresh(),
            depth: 0,
            infers: true,
        };
        read(&mut reader)
    }

    fn read_type(&mut self, s: Text<'_>, node: Node<'_>) -> Ty {
        self.lengths(s, node);
        let mut ast = Ast::default();
        let id = self.lower(s, &mut ast).ty(node);
        let ty = self.with_reader(&ast, |reader| reader.ty(id));
        self.infer.normalize(&ty, 0)
    }

    fn known(&mut self, ty: &Ty) -> Ty {
        let known = self.infer.shallow(ty);
        if let Ty::Var(_) = known {
            self.infer.settle();
            return self.infer.shallow(&known);
        }
        known
    }

    /// Nearest hygienically visible local, before checking item shadowing.
    fn variable(&self, name: Name, span: Span) -> Option<usize> {
        let is_placed = name == Name::SELF || !span.is_none();
        let mut variables = self.variables.iter().rev();
        let found =
            variables.position(|variable| variable.name == name && variable.is_placed == is_placed);
        self.view.spend(found.unwrap_or(self.variables.len()) / 16);
        let passed = found?;
        let found = self.variables.len() - 1 - passed;
        let is_hidden =
            |call: &Call| !is_placed && (found < call.variables) != call.passed.contains(&name);
        (!self.calls.iter().any(is_hidden)).then_some(found)
    }

    /// A shared `cfg` exclusion flag makes removed locals candidates, not guaranteed matches.
    fn with_removed<'v>(&'v self, name: Name, found: Found<'v>) -> Found<'v> {
        let code = self.view.removal();
        self.view.spend(self.removed_variables.len() / 4);
        let mut found = found;
        for (removal, variable) in &self.removed_variables {
            if variable.name == name && removal.shares_flag(code) {
                found = match found {
                    Found::None => Found::One(variable),
                    _ => Found::Open,
                };
            }
        }
        found
    }

    // Value paths and associated items

    fn path_value(&mut self, s: Text<'_>, node: Node<'_>) -> Ty {
        if matches!(node.k(), Kind::Identifier | Kind::SelfValue) {
            return self.named_value(node.text(s.text), s.origin.span(node.place()));
        }
        let mut ast = Ast::default();
        let Some(path) = self.lower(s, &mut ast).path(node) else {
            return Ty::Unknown;
        };
        if let Some(only) = ast.single_name(path)
            && let Some(ty) = self.local_value(only.name, only.span)
        {
            return ty;
        }
        self.resolve_path_value(&ast, path)
    }

    fn local_value(&mut self, name: Name, span: Span) -> Option<Ty> {
        let found = match self.variable(name, span) {
            Some(position) => {
                let variable = &self.variables[position];
                let hidden_by = self.view.declared_between(
                    self.scope,
                    Some(variable.scope),
                    name,
                    Space::Values,
                    Some(position),
                );
                match hidden_by {
                    None => Found::One(variable),
                    // An unresolved item shadows the local only in the value namespace.
                    Some(Res::External | Res::Unknown) => Found::Open,
                    Some(_) => Found::None,
                }
            }
            // A locally defined macro may capture a variable at its definition site.
            None if span.is_none() && self.variables.iter().any(|other| other.name == name) => {
                Found::Open
            }
            None => Found::None,
        };
        match self.with_removed(name, found) {
            Found::One(variable) => {
                let (number, ty) = (variable.number, variable.ty.clone());
                self.behind = variable.behind.clone();
                if name != Name::SELF || !self.out.locals[number as usize].is_none() {
                    self.out.add(span, Target::Local(number));
                }
                Some(ty)
            }
            Found::Open => {
                self.out.add(span, Target::Open);
                Some(Ty::Unknown)
            }
            Found::None => None,
        }
    }

    fn resolve_path_value(&mut self, ast: &Ast, path: PathId) -> Ty {
        let segments = ast.segments(path);
        let (start, used) = self.with_reader(ast, |reader| reader.start(path, Space::Values));
        let own = match start {
            Start::Nothing => {
                self.skip_arguments(ast, segments);
                return Ty::Unknown;
            }
            Start::Res(Res::Def(def)) if self.view.is_trait(def) => {
                let Some(name) = segments.get(used) else {
                    return Ty::Unknown;
                };
                let found = self.infer.find_in_trait(def, name.name);
                return self.trait_value(ast, name, found);
            }
            Start::Through(own, bound) => {
                let Some(name) = segments.get(used) else {
                    return Ty::Unknown;
                };
                let own = self.infer.normalize(&own, 0);
                let found = bound.implemented;
                let found = found.and_then(|through| self.infer.find_in_trait(through, name.name));
                let found = found.map(|mut found| {
                    found.arguments[0] = own;
                    let given = bound.arguments.iter().cloned();
                    if self.view.def(found.item).container == bound.implemented {
                        for (slot, given) in found.arguments[1..].iter_mut().zip(given) {
                            *slot = given;
                        }
                    }
                    found
                });
                if bound.implemented.is_none() {
                    self.out.add(name.span, self.view.undeclared(name.name));
                    self.skip_arguments(ast, &segments[used..]);
                    return Ty::Unknown;
                }
                return self.trait_value(ast, name, found);
            }
            Start::Res(res) => {
                if used < segments.len() {
                    self.skip_arguments(ast, segments);
                    for segment in &segments[used..] {
                        let target = match res {
                            Res::External => Target::Outside,
                            _ => Target::Open,
                        };
                        self.out.add(segment.span, target);
                    }
                    return Ty::Unknown;
                }
                return self.res_value(ast, res, segments);
            }
            Start::Ty(ty) => self.infer.normalize(&ty, 0),
        };
        let Some((last, between)) = segments[used..].split_last() else {
            return self.constructor_of(&own);
        };
        let mut own = own;
        for segment in between {
            let found = self.with_reader(ast, |reader| {
                reader.skip_arguments(segment);
                reader.associated_type(own.clone(), segment)
            });
            own = self.infer.normalize(&found, 0);
        }
        self.associated_value(ast, &own, last)
    }

    fn skip_arguments(&mut self, ast: &Ast, segments: &[Segment]) {
        for segment in segments.iter().filter(|segment| segment.has_arguments) {
            self.with_reader(ast, |reader| reader.skip_arguments(segment));
        }
    }

    fn associated_value(&mut self, ast: &Ast, own: &Ty, segment: &Segment) -> Ty {
        let own = self.known(own);
        if let Ty::Adt(def, arguments) = &own
            && let Some(variant) = self.view.variant_number(*def, segment.name)
        {
            self.out.add(segment.span, Target::Variant(*def, variant));
            return self.variant_value(*def, variant, arguments.clone());
        }
        match self.infer.find_associated(&own, segment.name, self.scope) {
            Lookup::Found(found) => {
                let given = self.function_arguments(ast, found.item, segment);
                self.add_associated(segment.span, &found);
                self.infer.call(found.item, found.arguments, &given)
            }
            Lookup::Open | Lookup::Absent => {
                self.skip_arguments(ast, &[*segment]);
                self.out.add(segment.span, Target::Open);
                Ty::Unknown
            }
        }
    }

    /// Defer unresolved impl links until argument inference finishes.
    fn add_associated(&mut self, span: Span, found: &Associated) {
        match found.target {
            Some(target) => self.out.add(span, Target::Def(target)),
            None => self.waiting.push(Waiting {
                span,
                associated: found.clone(),
                removal: self.view.removal(),
            }),
        }
    }

    fn trait_value(&mut self, ast: &Ast, segment: &Segment, found: Option<Associated>) -> Ty {
        let Some(found) = found else {
            self.skip_arguments(ast, &[*segment]);
            self.out.add(segment.span, Target::Open);
            return Ty::Unknown;
        };
        let given = self.function_arguments(ast, found.item, segment);
        self.add_associated(segment.span, &found);
        self.infer.call(found.item, found.arguments, &given)
    }

    /// Explicit function arguments from `::<...>`, excluding enclosing type arguments.
    fn function_arguments(&mut self, ast: &Ast, function: DefId, segment: &Segment) -> Vec<Ty> {
        if !segment.has_arguments {
            return Vec::new();
        }
        let first = self.view.first_parameter(function) as usize;
        let all = self.with_reader(ast, |reader| reader.arguments(function, segment));
        all[first.min(all.len())..].to_vec()
    }

    fn res_value(&mut self, ast: &Ast, res: Res, segments: &[Segment]) -> Ty {
        let Some(last) = segments.last() else {
            return Ty::Unknown;
        };
        match res {
            Res::Def(def) => match &self.view.item(def).data {
                ItemData::Function { .. } => {
                    let given = self.function_arguments(ast, def, last);
                    self.infer.call(def, Vec::new(), &given)
                }
                ItemData::Const(_) | ItemData::Static(_) => self.infer.call(def, Vec::new(), &[]),
                ItemData::Struct { .. } => {
                    let arguments = self.with_reader(ast, |reader| reader.arguments(def, last));
                    self.constructor_of(&Ty::Adt(def, arguments))
                }
                _ => Ty::Unknown,
            },
            Res::Variant(def, variant) => {
                let before = segments.len().checked_sub(2).map(|index| &segments[index]);
                let given = before.filter(|before| before.has_arguments && !last.has_arguments);
                let given = given.unwrap_or(last);
                let arguments = self.with_reader(ast, |reader| reader.arguments(def, given));
                self.variant_value(def, variant, arguments)
            }
            _ => {
                self.skip_arguments(ast, segments);
                Ty::Unknown
            }
        }
    }

    fn constructor_of(&mut self, ty: &Ty) -> Ty {
        let Ty::Adt(def, arguments) = ty else {
            return Ty::Unknown;
        };
        let ItemData::Struct { shape, .. } = self.view.item(*def).data else {
            return Ty::Unknown;
        };
        let Signature::Struct(fields) = &self.view.types(*def).signature else {
            return Ty::Unknown;
        };
        self.constructor(shape, fields, arguments, ty)
    }

    fn variant_value(&mut self, def: DefId, variant: u16, arguments: Args) -> Ty {
        let ItemData::Enum { variants, .. } = &self.view.item(def).data else {
            return Ty::Unknown;
        };
        let shape = variants[variant as usize].shape;
        let Signature::Enum(fields) = &self.view.types(def).signature else {
            return Ty::Unknown;
        };
        let fields = &fields[variant as usize];
        let result = Ty::Adt(def, arguments.clone());
        self.constructor(shape, fields, &arguments, &result)
    }

    fn constructor(&mut self, shape: Shape, fields: &Args, arguments: &Args, result: &Ty) -> Ty {
        if shape != Shape::Tuple {
            return result.clone();
        }
        let mut parts = Vec::with_capacity(fields.len() + 1);
        for field in fields.iter() {
            parts.push(self.infer.instantiate(field, arguments, 0));
        }
        parts.push(result.clone());
        Ty::Function(parts.into())
    }

    fn struct_path(&mut self, s: Text<'_>, node: Node<'_>) -> Option<(DefId, u16, Args)> {
        let mut ast = Ast::default();
        let path = self.lower(s, &mut ast).path(node)?;
        let segments = ast.segments(path);
        let (start, used) = self.with_reader(&ast, |reader| reader.start(path, Space::Types));
        let mut ty = match start {
            Start::Res(Res::Variant(def, variant)) => {
                let before = segments.len().checked_sub(2).map(|index| &segments[index]);
                let last = segments.last()?;
                let given = before.filter(|before| before.has_arguments).unwrap_or(last);
                let arguments = self.with_reader(&ast, |reader| reader.arguments(def, given));
                return Some((def, variant, arguments));
            }
            Start::Res(Res::Def(def)) if used == segments.len() => {
                let last = segments.last()?;
                self.with_reader(&ast, |reader| reader.def_type(def, last))
            }
            Start::Ty(ty) => ty,
            Start::Through(own, _) => {
                self.out.add(segments.last()?.span, Target::Open);
                drop(own);
                return None;
            }
            _ => {
                self.skip_arguments(&ast, segments);
                return None;
            }
        };
        for segment in &segments[used..] {
            ty = self.infer.normalize(&ty, 0);
            if let Ty::Adt(def, arguments) = &ty
                && let Some(variant) = self.view.variant_number(*def, segment.name)
            {
                self.out.add(segment.span, Target::Variant(*def, variant));
                return Some((*def, variant, arguments.clone()));
            }
            ty = self.with_reader(&ast, |reader| reader.associated_type(ty.clone(), segment));
        }
        match self.infer.normalize(&ty, 0) {
            Ty::Adt(def, arguments) => Some((def, NO_VARIANT, arguments)),
            _ => None,
        }
    }

    fn field_types(&self, def: DefId, variant: u16) -> Option<&'p Args> {
        match &self.view.types(def).signature {
            Signature::Struct(fields) if variant == NO_VARIANT => Some(fields),
            Signature::Enum(variants) => variants.get(variant as usize),
            _ => None,
        }
    }

    fn field_of(
        &mut self,
        def: DefId,
        variant: u16,
        arguments: &[Ty],
        name: Name,
        span: Span,
    ) -> Ty {
        let Some(number) = self.view.field_number(def, variant, name) else {
            self.out.add(span, Target::Open);
            return Ty::Unknown;
        };
        self.out.add(span, Target::Field(def, variant, number));
        match self.field_types(def, variant) {
            Some(types) => self
                .infer
                .instantiate(&types[number as usize], arguments, 0),
            None => Ty::Unknown,
        }
    }

    // Expressions and expected types

    pub(crate) fn expr(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        if self.depth == MAX_DEPTH || self.view.is_spent() {
            return Ty::Unknown;
        }
        self.depth += 1;
        let ty = self.any_expr(s, node, expected);
        self.depth -= 1;
        ty
    }

    fn any_expr(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        match node.k() {
            Kind::Identifier | Kind::ScopedIdentifier | Kind::SelfValue | Kind::GenericFunction => {
                self.path_value(s, node)
            }
            Kind::IntegerLiteral => self.number(node.text(s.text), false),
            Kind::FloatLiteral => self.number(node.text(s.text), true),
            Kind::BooleanLiteral => Ty::bool(),
            Kind::CharLiteral => {
                let is_byte = node.text(s.text).starts_with('b');
                Ty::Primitive(if is_byte {
                    Primitive::U8
                } else {
                    Primitive::CHAR
                })
            }
            Kind::StringLiteral | Kind::RawStringLiteral => string_type(node.text(s.text)),
            Kind::UnitExpression | Kind::EmptyStatement => Ty::unit(),
            Kind::ParenthesizedExpression => match node.parts().first() {
                Some(inner) => self.expr(s, *inner, expected),
                None => Ty::Unknown,
            },
            Kind::CallExpression => self.call(s, node, expected),
            Kind::FieldExpression => self.field(s, node),
            Kind::ReferenceExpression => self.reference(s, node, expected),
            Kind::UnaryExpression => self.unary(s, node, expected),
            Kind::BinaryExpression => self.binary(s, node),
            Kind::AssignmentExpression => {
                let left = self.part(s, node, Field::Left, &Ty::Unknown);
                let right = self.part(s, node, Field::Right, &left);
                self.infer.coerce(&right, &left);
                Ty::unit()
            }
            Kind::CompoundAssignment => {
                let left = self.part(s, node, Field::Left, &Ty::Unknown);
                let right = self.part(s, node, Field::Right, &Ty::Unknown);
                if self.infer.is_number(&left) && self.infer.is_number(&right) {
                    self.infer.try_unify(&left, &right);
                }
                Ty::unit()
            }
            Kind::TypeCast => {
                self.part(s, node, Field::Value, &Ty::Unknown);
                match node.field(Field::Type) {
                    Some(ty) => self.read_type(s, ty),
                    None => Ty::Unknown,
                }
            }
            Kind::RangeExpression => self.range(s, node),
            Kind::IndexExpression => self.index(s, node),
            Kind::ArrayExpression => self.array(s, node, expected),
            Kind::TupleExpression => {
                let expected = match self.infer.shallow(expected) {
                    Ty::Tuple(parts) => parts,
                    _ => Args::default(),
                };
                let parts = node.parts();
                let parts = parts.iter().filter(|part| part.k() != Kind::AttributeItem);
                let parts = parts.enumerate().map(|(index, part)| {
                    let wanted = expected.get(index).cloned().unwrap_or(Ty::Unknown);
                    let found = self.expr(s, *part, &wanted);
                    self.better(found, &wanted)
                });
                let parts = parts.collect::<Vec<_>>();
                Ty::Tuple(parts.into())
            }
            Kind::StructExpression => self.struct_expression(s, node),
            Kind::Block => self.block(s, node, expected),
            Kind::DoExpression => {
                let result = self.part(s, node, Field::Body, expected);
                self.part(s, node, Field::Alternative, &Ty::unit());
                result
            }
            Kind::UnsafeBlock | Kind::ConstBlock => {
                let block = node.part(Kind::Block);
                block.map_or(Ty::Unknown, |block| self.block(s, block, expected))
            }
            Kind::AsyncBlock => {
                self.contracts(s, node, self.variables.len());
                let result = self.infer.fresh();
                let outer = std::mem::replace(&mut self.result, result.clone());
                if let Some(block) = node.part(Kind::Block) {
                    let found = self.block(s, block, &Ty::Unknown);
                    self.infer.coerce(&found, &result);
                }
                self.result = outer;
                self.infer.future_of(result)
            }
            Kind::TryBlock | Kind::GenBlock => {
                let outer = std::mem::replace(&mut self.result, Ty::Unknown);
                if let Some(block) = node.part(Kind::Block) {
                    self.block(s, block, &Ty::Unknown);
                }
                self.result = outer;
                Ty::Unknown
            }
            Kind::IfExpression => self.if_expression(s, node, expected),
            Kind::MatchExpression => self.match_expression(s, node, expected),
            Kind::LetCondition | Kind::LetChain => {
                self.condition(s, node);
                Ty::bool()
            }
            Kind::WhileExpression => {
                let start = self.variables.len();
                if let Some(condition) = node.field(Field::Condition) {
                    self.condition(s, condition);
                }
                self.loop_body(s, node, Ty::unit());
                self.variables.truncate(start);
                Ty::unit()
            }
            Kind::LoopExpression => {
                let result = self.infer.fresh();
                let found = self.loop_body(s, node, result);
                if found.has_break {
                    found.result
                } else {
                    Ty::Never
                }
            }
            Kind::ForExpression => self.for_expression(s, node),
            Kind::ReturnExpression => {
                if let Some(value) = node.parts().first() {
                    let expected = self.result.clone();
                    let found = self.expr(s, *value, &expected);
                    self.infer.coerce(&found, &expected);
                }
                Ty::Never
            }
            Kind::BreakExpression => {
                let has_label = node.part(Kind::Label).is_some();
                let value = node
                    .parts()
                    .into_iter()
                    .find(|part| part.k() != Kind::Label);
                let expected = match self.loops.last_mut() {
                    Some(around) if !has_label => {
                        around.has_break = true;
                        around.result.clone()
                    }
                    _ => {
                        // Unresolved labels may exit any enclosing loop.
                        self.loops
                            .iter_mut()
                            .for_each(|around| around.has_break = true);
                        Ty::Unknown
                    }
                };
                let found = match value {
                    Some(value) => self.expr(s, value, &expected),
                    None => Ty::unit(),
                };
                self.infer.coerce(&found, &expected);
                Ty::Never
            }
            Kind::ContinueExpression => Ty::Never,
            Kind::AwaitExpression => {
                let future = match node.parts().first() {
                    Some(future) => self.expr(s, *future, &Ty::Unknown),
                    None => Ty::Unknown,
                };
                let future = self.known(&future);
                let lang = &self.view.lang;
                self.infer
                    .output_of(&future, lang.into_future, Args::default(), Name::OUTPUT)
            }
            Kind::TryExpression => {
                let value = match node.parts().first() {
                    Some(value) => self.expr(s, *value, &Ty::Unknown),
                    None => Ty::Unknown,
                };
                self.success_of(&value)
            }
            Kind::ClosureExpression => self.closure(s, node, expected),
            Kind::MacroInvocation => self.macro_call(s, node, expected),
            Kind::YieldExpression | Kind::Error => {
                for part in node.parts() {
                    if part.k() != Kind::Error {
                        self.expr(s, part, &Ty::Unknown);
                    }
                }
                Ty::Unknown
            }
            Kind::ExpressionStatement => match node.parts().first() {
                Some(inner) => self.expr(s, *inner, expected),
                None => Ty::unit(),
            },
            _ => Ty::Unknown,
        }
    }

    fn part(&mut self, s: Text<'_>, node: Node<'_>, field: Field, expected: &Ty) -> Ty {
        match node.field(field) {
            Some(part) => self.expr(s, part, expected),
            None => Ty::Unknown,
        }
    }

    fn better(&mut self, found: Ty, expected: &Ty) -> Ty {
        let wanted = self.infer.shallow(expected);
        if matches!(
            wanted,
            Ty::Unknown | Ty::External | Ty::Var(_) | Ty::Impl(_)
        ) {
            return found;
        }
        self.infer.coerce(&found, &wanted);
        wanted
    }

    fn number(&mut self, text: &str, is_float: bool) -> Ty {
        let is_hex = text.starts_with("0x");
        let suffix = ["i8", "u8", "16", "32", "64", "128", "size"];
        if suffix.iter().any(|suffix| text.ends_with(suffix)) {
            let start = text
                .rfind(['i', 'u'])
                .or_else(|| text.rfind('f').filter(|_| !is_hex));
            if let Some(found) = start.and_then(|start| Primitive::from_name(&text[start..])) {
                return Ty::Primitive(found);
            }
        }
        if is_float {
            self.infer.fresh_float()
        } else {
            self.infer.fresh_integer()
        }
    }

    fn success_of(&mut self, value: &Ty) -> Ty {
        let value = self.known(value);
        let lang = &self.view.lang;
        match &value {
            Ty::Adt(def, arguments) if Some(*def) == lang.option || Some(*def) == lang.result => {
                arguments.first().cloned().unwrap_or(Ty::Unknown)
            }
            _ => Ty::Unknown,
        }
    }

    fn block(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        let start = self.variables.len();
        let removed = self.removed_variables.len();
        let outer = self.scope;
        let made = self.view.add_made(Vec::new());
        let result = self.statements(s, node, expected);
        self.variables.truncate(start);
        self.removed_variables.truncate(removed);
        self.scope = outer;
        self.view.forget_made(made);
        result
    }

    /// Unlike `block`, leaves declarations in scope for statement macros.
    fn statements(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        let start_byte = node.start_byte() as u32;
        let declared = self.items.and_then(|items| items.get(&start_byte).copied());
        if let Some(def) = declared
            && let Some(module) = self.view.module_of(def)
        {
            self.scope = module;
        }
        let parts = node.parts();
        let made = match self.items {
            Some(_) => Vec::new(),
            None => self.declare(s, &parts),
        };
        self.view.add_made(made);
        let mut result = Ty::unit();
        let mut is_diverging = false;
        let mut removal = Removal::KEPT;
        let count = parts.len();
        for (index, part) in parts.into_iter().enumerate() {
            let kind = part.k();
            if kind == Kind::AttributeItem {
                removal = removal.and(self.removal(s, part));
                continue;
            }
            let removal = std::mem::take(&mut removal);
            let is_item_call =
                self.items.is_some() && item_call(part, index + 1 == count).is_some();
            if is_declaration(kind)
                || is_item_call
                || matches!(
                    kind,
                    Kind::Label | Kind::InnerAttribute | Kind::EmptyStatement
                )
            {
                continue;
            }
            if !removal.is_kept() {
                self.removed(removal, |body| match kind {
                    Kind::LetDeclaration => drop(body.let_declaration(s, part)),
                    _ => drop(body.expr(s, part, &Ty::Unknown)),
                });
                continue;
            }
            if kind == Kind::LetDeclaration {
                is_diverging |= self.let_declaration(s, part);
                result = Ty::unit();
                continue;
            }
            // A `cfg` alternative can supply the tail value before the syntactic end of the block.
            let is_statement = kind == Kind::ExpressionStatement && part.has_token(";");
            let is_last = index + 1 == count || !is_statement;
            let is_value = is_last && !is_statement;
            let wanted = if is_value { expected } else { &Ty::Unknown };
            let inner = match kind {
                Kind::ExpressionStatement => part.parts().first().copied(),
                _ => Some(part),
            };
            self.is_statement = inner.is_some_and(|inner| inner.k() == Kind::MacroInvocation);
            let found = self.expr(s, part, wanted);
            self.is_statement = false;
            is_diverging |= matches!(found, Ty::Never);
            result = if is_value { found } else { Ty::unit() };
        }
        if is_diverging && result.is_unit() {
            return Ty::Never;
        }
        result
    }

    /// Resolve imports in expanded blocks; other generated items shadow names with open targets.
    fn declare(&mut self, s: Text<'_>, parts: &[Node<'_>]) -> Vec<Made> {
        let variables = self.variables.len();
        let (mut globs, mut names) = (Vec::new(), Vec::new());
        let mut removal = Removal::KEPT;
        for part in parts {
            if part.k() == Kind::AttributeItem {
                removal = removal.and(self.removal(s, *part));
                continue;
            }
            let removal = std::mem::take(&mut removal);
            if !is_declaration(part.k())
                || !removal.is_kept() && !removal.shares_flag(self.view.removal())
            {
                continue;
            }
            if part.k() == Kind::UseDeclaration {
                let mut ast = Ast::default();
                let tree = part.field(Field::Argument);
                let imports = tree.map(|tree| self.lower(s, &mut ast).imports(tree));
                for import in imports.unwrap_or_default() {
                    let (view, scope, place) = (self.view, self.scope, self.macro_place);
                    let meaning = self.out.add_import(&ast, &import, |visit| {
                        view.resolve_import(scope, &ast, &import, place, visit)
                    });
                    let list = if import.is_glob {
                        &mut globs
                    } else {
                        &mut names
                    };
                    list.push(Made {
                        name: (!import.is_glob).then_some(import.name),
                        meaning,
                        variables,
                    });
                }
                continue;
            }
            let Some(name) = part.field(Field::Name) else {
                continue;
            };
            let unknown = Some(Res::Unknown);
            let meaning = match part.k() {
                Kind::FunctionItem | Kind::ConstItem | Kind::StaticItem => [None, unknown, None],
                Kind::MacroDefinition => [None, None, unknown],
                Kind::StructItem => [unknown, unknown, None],
                _ => [unknown, None, None],
            };
            names.push(Made {
                name: Some(self.name(s, name).0),
                meaning: Meaning::from(meaning),
                variables,
            });
        }
        // Reverse lookup must see explicit names before glob imports.
        globs.extend(names);
        globs
    }

    fn removal(&self, s: Text<'_>, node: Node<'_>) -> Removal {
        condition(node, s.text).map_or(Removal::KEPT, |condition| {
            self.view.removal_by(self.scope, Some(&condition))
        })
    }

    fn removal_of(&self, s: Text<'_>, node: Node<'_>) -> Removal {
        let parts = node.parts().into_iter();
        let attributes = parts.filter(|part| part.k() == Kind::AttributeItem);
        let removals = attributes.map(|part| self.removal(s, part));
        removals.fold(Removal::KEPT, Removal::and)
    }

    /// Keep excluded bindings separate from active locals for later `cfg`-sensitive lookup.
    fn removed(&mut self, removal: Removal, read: impl FnOnce(&mut Self)) {
        let start = self.variables.len();
        let outer = (self.view.removal(), self.is_left_out);
        self.view.set_removal(outer.0.and(removal));
        self.is_left_out |= self.expansions > 0;
        read(self);
        self.view.set_removal(outer.0);
        self.is_left_out = outer.1;
        let removed = self.variables.drain(start..);
        self.removed_variables
            .extend(removed.map(|variable| (removal, variable)));
    }

    /// Reports divergence only for an unannotated `let` with a never-typed initializer.
    fn let_declaration(&mut self, s: Text<'_>, node: Node<'_>) -> bool {
        let written = node.field(Field::Type).map(|ty| self.read_type(s, ty));
        let expected = written.clone().unwrap_or(Ty::Unknown);
        let value = node.field(Field::Value);
        let found = value.map(|value| self.expr(s, value, &expected));
        if let (Some(found), Some(written)) = (&found, &written) {
            self.infer.coerce(found, written);
        }
        let is_diverging = matches!(found, Some(Ty::Never)) && written.is_none();
        if let Some(alternative) = node.field(Field::Alternative) {
            self.expr(s, alternative, &Ty::Unknown);
        }
        let ty = match written.or(found) {
            Some(ty) => ty,
            None => self.infer.fresh(),
        };
        if let Some(pattern) = node.field(Field::Pattern) {
            self.bind(s, pattern, &ty);
        }
        is_diverging
    }

    fn call(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        let arguments = node
            .field(Field::Arguments)
            .map(|list| list.parts())
            .unwrap_or_default();
        let arguments = arguments
            .into_iter()
            .filter(|part| part.k() != Kind::AttributeItem);
        let arguments = arguments.collect::<Vec<_>>();
        let Some(function) = node.field(Field::Function) else {
            return Ty::Unknown;
        };
        let (method, given) = match function.k() {
            Kind::GenericFunction => match function.field(Field::Function) {
                Some(inner) if inner.k() == Kind::FieldExpression => {
                    (Some(inner), function.field(Field::TypeArguments))
                }
                _ => (None, None),
            },
            Kind::FieldExpression => (Some(function), None),
            _ => (None, None),
        };
        if let Some(method) = method {
            return self.method_call(s, method, given, &arguments, expected);
        }
        let callee = self.expr(s, function, &Ty::Unknown);
        self.call_value(s, &callee, &arguments, 0, expected)
    }

    /// `skipped` excludes receiver parameters from positional arguments.
    fn call_value(
        &mut self,
        s: Text<'_>,
        callee: &Ty,
        arguments: &[Node<'_>],
        skipped: usize,
        expected: &Ty,
    ) -> Ty {
        let callee = self.known(callee);
        let (parameters, result) = match self.infer.callable(&callee) {
            Some(found) => found,
            None => (Args::default(), Ty::Unknown),
        };
        let parameters = parameters.get(skipped..).unwrap_or(&[]);
        // The expected result can constrain generic arguments before the call is checked.
        if !matches!(expected, Ty::Unknown) {
            let wanted = self.infer.shallow(expected);
            if let (Ty::Adt(..), Ty::Adt(..)) = (&self.infer.shallow(&result), &wanted) {
                self.expect_result(&result, &wanted);
            }
        }
        // Other arguments can constrain a closure's parameter types.
        let is_closure = |node: &Node<'_>| node.k() == Kind::ClosureExpression;
        for wants_closures in [false, true] {
            for (index, argument) in arguments.iter().enumerate() {
                if is_closure(argument) != wants_closures {
                    continue;
                }
                let wanted = parameters.get(index).cloned().unwrap_or(Ty::Unknown);
                let found = self.expr(s, *argument, &wanted);
                self.infer.coerce(&found, &wanted);
            }
            if !wants_closures && arguments.iter().any(is_closure) {
                self.infer.settle();
            }
        }
        self.infer.shallow(&result)
    }

    /// Defer reference and `Box` arguments to allow deref and unsizing coercions.
    fn expect_result(&mut self, result: &Ty, wanted: &Ty) {
        if let (Ty::Adt(one, own), Ty::Adt(other, others)) = (self.infer.shallow(result), wanted)
            && one == *other
        {
            for (own, other) in own.iter().zip(others.iter()) {
                let other = self.infer.shallow(other);
                let is_certain = matches!(other, Ty::Adt(..) | Ty::Primitive(_) | Ty::Tuple(_));
                let is_boxed =
                    matches!(&other, Ty::Adt(def, _) if Some(*def) == self.view.lang.boxed);
                if is_certain && !is_boxed && matches!(self.infer.shallow(own), Ty::Var(_)) {
                    self.infer.try_unify(own, &other);
                }
            }
        }
    }

    fn method_call(
        &mut self,
        s: Text<'_>,
        method: Node<'_>,
        given: Option<Node<'_>>,
        arguments: &[Node<'_>],
        expected: &Ty,
    ) -> Ty {
        let (receiver, is_certain) = self.receiver(s, method);
        let Some(name_node) = method.field(Field::Field) else {
            return Ty::Unknown;
        };
        let (name, span) = self.name(s, name_node);
        let number = self.infer.method_of_a_number(&receiver, name, self.scope);
        if let Some(result) = number.filter(|_| given.is_none()) {
            self.out.add(span, Target::Outside);
            self.call_value(s, &Ty::Unknown, arguments, 0, expected);
            return result;
        }
        let found = match is_certain {
            true => self.infer.find_method(&receiver, name, self.scope),
            false => self.infer.find_method_behind(&receiver, name, self.scope),
        };
        match found {
            Lookup::Found(found) => {
                self.add_associated(span, &found);
                let own = match given {
                    Some(given) => {
                        let mut ast = Ast::default();
                        let list = self.lower(s, &mut ast).arguments(given);
                        let segment = Segment {
                            name,
                            span,
                            arguments: list,
                            has_arguments: true,
                        };
                        self.function_arguments(&ast, found.item, &segment)
                    }
                    None => Vec::new(),
                };
                let callee = self.infer.call(found.item, found.arguments, &own);
                self.call_value(s, &callee, arguments, 1, expected)
            }
            Lookup::Open | Lookup::Absent => {
                self.out.add(span, Target::Open);
                if let Some(given) = given {
                    let mut ast = Ast::default();
                    let list = self.lower(s, &mut ast).arguments(given);
                    let segment = Segment {
                        name,
                        span,
                        arguments: list,
                        has_arguments: true,
                    };
                    self.skip_arguments(&ast, &[segment]);
                }
                self.call_value(s, &Ty::Unknown, arguments, 0, expected)
            }
        }
    }

    /// `false` means the binding may be `T`, `&T` or `&mut T`; the returned type is `T`.
    fn receiver(&mut self, s: Text<'_>, node: Node<'_>) -> (Ty, bool) {
        self.behind = None;
        let ty = self.part(s, node, Field::Value, &Ty::Unknown);
        let is_name = |value: Node<'_>| value.k() == Kind::Identifier;
        match self.behind.take() {
            Some(behind) if node.field(Field::Value).is_some_and(is_name) => {
                (self.known(&behind), false)
            }
            _ => (self.known(&ty), true),
        }
    }

    fn field(&mut self, s: Text<'_>, node: Node<'_>) -> Ty {
        // Borrowing does not change the field target.
        let (value, _) = self.receiver(s, node);
        let Some(name_node) = node.field(Field::Field) else {
            return Ty::Unknown;
        };
        let (name, span) = self.name(s, name_node);
        self.field_in_steps(&value, name, span)
    }

    fn field_in_steps(&mut self, value: &Ty, name: Name, span: Span) -> Ty {
        let (view, scope) = (self.view, self.scope);
        let search = |infer: &mut Infer<'_, 'p>| {
            let mut step = value.clone();
            for _ in 0..10 {
                match &step {
                    Ty::Adt(def, _) if view.has_field(scope, *def, name) => return Some(step),
                    Ty::Tuple(_) => return Some(step),
                    _ => {}
                }
                match infer.deref(&step) {
                    Step::Next(next) => step = infer.shallow(&next),
                    Step::End | Step::Unknown => break,
                }
            }
            None
        };
        match self.infer.or_removed(search, Option::is_none) {
            Some(Ty::Adt(def, arguments)) => self.field_of(def, NO_VARIANT, &arguments, name, span),
            Some(Ty::Tuple(parts)) => {
                let number = self.names.text(name).parse::<usize>();
                let part = number.ok().and_then(|number| parts.get(number));
                self.out.add(span, Target::Outside);
                part.cloned().unwrap_or(Ty::Unknown)
            }
            _ => {
                self.out.add(span, Target::Open);
                Ty::Unknown
            }
        }
    }

    fn reference(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        let is_mutable = node.part(Kind::MutableSpecifier).is_some();
        let wanted = match self.infer.shallow(expected) {
            Ty::Ref(_, inner) => match self.infer.shallow(&inner) {
                // Allow later deref coercion, e.g. `&vec![..]` to `&[T]`.
                Ty::Slice(_) | Ty::Dyn(_) => Ty::Unknown,
                inner => inner,
            },
            _ => Ty::Unknown,
        };
        let inner = self.part(s, node, Field::Value, &wanted);
        if node.has_token("raw") {
            return Ty::Pointer(is_mutable, inner.into());
        }
        Ty::Ref(is_mutable, inner.into())
    }

    fn unary(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        let Some(inner) = node.parts().first().copied() else {
            return Ty::Unknown;
        };
        let operator = node.children().next().map_or("", |first| first.kind());
        let wanted = if operator == "*" {
            &Ty::Unknown
        } else {
            expected
        };
        let value = self.expr(s, inner, wanted);
        let value = self.known(&value);
        match operator {
            "*" => match &value {
                Ty::Pointer(_, inner) => inner.ty(),
                _ => match self.infer.deref(&value) {
                    Step::Next(next) => self.infer.shallow(&next),
                    _ => Ty::Unknown,
                },
            },
            _ => {
                let plain = self.without_refs(&value);
                if self.infer.is_number(&plain) || plain == Ty::bool() {
                    return plain;
                }
                let through = self.view.std_item(if operator == "-" {
                    "ops::Neg"
                } else {
                    "ops::Not"
                });
                self.infer
                    .output_of(&value, through, Args::default(), Name::OUTPUT)
            }
        }
    }

    fn without_refs(&mut self, ty: &Ty) -> Ty {
        let mut ty = self.infer.shallow(ty);
        while let Ty::Ref(_, inner) = &ty {
            ty = self.infer.shallow(inner);
        }
        ty
    }

    fn binary(&mut self, s: Text<'_>, node: Node<'_>) -> Ty {
        let operator = node
            .field(Field::Operator)
            .map_or("", |operator| operator.kind());
        let left = self.part(s, node, Field::Left, &Ty::Unknown);
        let is_comparison = matches!(operator, "==" | "!=" | "<" | ">" | "<=" | ">=");
        let hint = if is_comparison {
            self.infer.shallow(&left)
        } else {
            Ty::Unknown
        };
        let right = self.part(s, node, Field::Right, &hint);
        let (one, other) = (self.without_refs(&left), self.without_refs(&right));
        let are_numbers = self.infer.is_number(&one) && self.infer.is_number(&other);
        if is_comparison {
            if are_numbers {
                self.infer.try_unify(&one, &other);
            }
            return Ty::bool();
        }
        let name = match operator {
            "&&" | "||" => return Ty::bool(),
            "+" => "ops::Add",
            "-" => "ops::Sub",
            "*" => "ops::Mul",
            "/" => "ops::Div",
            "%" => "ops::Rem",
            "&" => "ops::BitAnd",
            "|" => "ops::BitOr",
            "^" => "ops::BitXor",
            "<<" => "ops::Shl",
            ">>" => "ops::Shr",
            _ => return Ty::Unknown,
        };
        if are_numbers {
            if !matches!(operator, "<<" | ">>") {
                self.infer.try_unify(&one, &other);
            }
            return one;
        }
        if one == Ty::bool() && other == Ty::bool() {
            return one;
        }
        let left = self.known(&left);
        let through = self.view.std_item(name);
        self.infer
            .output_of(&left, through, [right].into(), Name::OUTPUT)
    }

    fn range(&mut self, s: Text<'_>, node: Node<'_>) -> Ty {
        let mut start = None;
        let mut end = None;
        let mut is_after = false;
        let mut is_inclusive = false;
        for child in node.children() {
            match child.kind() {
                ".." => is_after = true,
                "..=" | "..." => (is_after, is_inclusive) = (true, true),
                _ if !child.is_named() || child.is_extra() => {}
                _ => {
                    let ty = self.expr(s, child, &Ty::Unknown);
                    *(if is_after { &mut end } else { &mut start }) = Some(ty);
                }
            }
        }
        if let (Some(start), Some(end)) = (&start, &end) {
            self.infer.try_unify(start, end);
        }
        let name = match (&start, &end, is_inclusive) {
            (Some(_), Some(_), false) => "ops::Range",
            (Some(_), Some(_), true) => "ops::RangeInclusive",
            (Some(_), None, _) => "ops::RangeFrom",
            (None, Some(_), false) => "ops::RangeTo",
            (None, Some(_), true) => "ops::RangeToInclusive",
            (None, None, _) => "ops::RangeFull",
        };
        match self.view.std_item(name) {
            Some(def) => Ty::Adt(def, start.or(end).into_iter().collect()),
            None => Ty::Unknown,
        }
    }

    fn index(&mut self, s: Text<'_>, node: Node<'_>) -> Ty {
        let parts = node.parts();
        let [value, index] = parts[..] else {
            return Ty::Unknown;
        };
        let value = self.expr(s, value, &Ty::Unknown);
        let index = self.expr(s, index, &Ty::Unknown);
        let value = self.known(&value);
        let index = self.known(&index);
        let is_range = matches!(&index, Ty::Adt(def, _)
            if self.view.is_std(*def)
                && self.view.names.text(self.view.item(*def).name).contains("Range"));
        let mut step = value;
        for _ in 0..8 {
            match &step {
                Ty::Array(element, _) | Ty::Slice(element) => {
                    if self.infer.is_integer(&index) {
                        return self.infer.shallow(element);
                    }
                    if is_range {
                        return Ty::Slice(element.clone());
                    }
                    if let Ty::Var(_) = index {
                        self.infer
                            .try_unify(&index, &Ty::Primitive(Primitive::USIZE));
                        return self.infer.shallow(element);
                    }
                    return Ty::Unknown;
                }
                Ty::Primitive(Primitive::STR) => return step,
                Ty::Adt(def, _) if Some(*def) != self.view.lang.vec => {
                    let through = self.view.lang.index;
                    let output =
                        self.infer
                            .output_of(&step, through, [index.clone()].into(), Name::OUTPUT);
                    if !matches!(output, Ty::Unknown) {
                        return self.infer.shallow(&output);
                    }
                }
                _ => {}
            }
            match self.infer.deref(&step) {
                Step::Next(next) => step = self.infer.shallow(&next),
                _ => return Ty::Unknown,
            }
        }
        Ty::Unknown
    }

    fn array(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        let wanted = match self.infer.shallow(expected) {
            Ty::Array(element, _) | Ty::Slice(element) => element.ty(),
            _ => Ty::Unknown,
        };
        let length = node.field(Field::Length);
        let mut element = match self.infer.shallow(&wanted) {
            Ty::Unknown => self.infer.fresh(),
            wanted => wanted,
        };
        let parts = node.parts();
        let count = match length {
            Some(length) => array_length(s.text, length),
            // `cfg` can change the element count.
            None if parts.iter().any(|part| part.k() == Kind::AttributeItem) => None,
            None => u32::try_from(parts.len()).ok(),
        };
        for part in parts {
            if part.k() == Kind::AttributeItem {
                continue;
            }
            if Some(part) == length {
                self.expr(s, part, &Ty::Primitive(Primitive::USIZE));
                continue;
            }
            let found = self.expr(s, part, &element);
            if let (Ty::Var(_), Ty::Function(_)) = (self.infer.shallow(&element), &found) {
                // Distinct function items may coerce to a common function pointer.
                element = Ty::Unknown;
            }
            self.infer.coerce(&found, &element);
        }
        Ty::Array(element.into(), count)
    }

    fn struct_expression(&mut self, s: Text<'_>, node: Node<'_>) -> Ty {
        let found = node
            .field(Field::Name)
            .and_then(|name| self.struct_path(s, name));
        let body = node
            .field(Field::Body)
            .map(|body| body.parts())
            .unwrap_or_default();
        for part in body {
            let removal = self.removal_of(s, part);
            if removal.is_kept() {
                self.initializer(s, part, found.as_ref());
            } else {
                self.removed(removal, |body| body.initializer(s, part, found.as_ref()));
            }
        }
        match found {
            Some((def, _, arguments)) => Ty::Adt(def, arguments),
            None => Ty::Unknown,
        }
    }

    fn initializer(&mut self, s: Text<'_>, part: Node<'_>, found: Option<&(DefId, u16, Args)>) {
        match part.k() {
            Kind::FieldInitializer => {
                let name = part.field(Field::Field);
                let wanted = match (found, name) {
                    (Some((def, variant, arguments)), Some(name)) => {
                        let (name, span) = self.name(s, name);
                        self.field_of(*def, *variant, arguments, name, span)
                    }
                    (None, Some(name)) => {
                        let (_, span) = self.name(s, name);
                        self.out.add(span, Target::Open);
                        Ty::Unknown
                    }
                    _ => Ty::Unknown,
                };
                let value = self.part(s, part, Field::Value, &wanted);
                self.infer.coerce(&value, &wanted);
            }
            Kind::ShorthandFieldInitializer => {
                let Some(name) = part.part(Kind::Identifier) else {
                    return;
                };
                let value = self.path_value(s, name);
                let (name, span) = self.name(s, name);
                let wanted = match found {
                    Some((def, variant, arguments)) => {
                        self.field_of(*def, *variant, arguments, name, span)
                    }
                    None => Ty::Unknown,
                };
                self.infer.coerce(&value, &wanted);
            }
            Kind::BaseFieldInitializer => {
                let wanted = match found {
                    Some((def, _, arguments)) => Ty::Adt(*def, arguments.clone()),
                    None => Ty::Unknown,
                };
                if let Some(value) = part.parts().first() {
                    let value = self.expr(s, *value, &wanted);
                    self.infer.coerce(&value, &wanted);
                }
            }
            _ => {}
        }
    }

    /// Keep `let` bindings visible to later conditions and the success branch.
    fn condition(&mut self, s: Text<'_>, node: Node<'_>) {
        match node.k() {
            Kind::LetCondition => {
                let value = self.part(s, node, Field::Value, &Ty::Unknown);
                if let Some(pattern) = node.field(Field::Pattern) {
                    self.bind(s, pattern, &value);
                }
            }
            Kind::LetChain => {
                for part in node.parts() {
                    self.condition(s, part);
                }
            }
            _ => drop(self.expr(s, node, &Ty::bool())),
        }
    }

    /// Coerce later branches toward the first known, non-diverging result.
    fn join(&mut self, joined: Option<Ty>, found: Ty) -> Option<Ty> {
        match joined {
            None | Some(Ty::Never) => Some(found),
            Some(joined) => {
                if !matches!(found, Ty::Never) {
                    if matches!(self.infer.shallow(&joined), Ty::Unknown) {
                        return Some(found);
                    }
                    self.infer.coerce(&found, &joined);
                }
                Some(joined)
            }
        }
    }

    fn if_expression(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        let start = self.variables.len();
        if let Some(condition) = node.field(Field::Condition) {
            self.condition(s, condition);
        }
        let then = self.part(s, node, Field::Consequence, expected);
        self.variables.truncate(start);
        let Some(alternative) = node.field(Field::Alternative) else {
            return Ty::unit();
        };
        let other = match alternative.parts().first() {
            Some(branch) => self.expr(s, *branch, expected),
            None => Ty::Unknown,
        };
        let joined = self.join(None, then);
        let joined = self.join(joined, other).unwrap_or(Ty::Unknown);
        self.better(joined, expected)
    }

    fn match_expression(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        let value = self.part(s, node, Field::Value, &Ty::Unknown);
        let value = self.known(&value);
        let mut joined = None;
        let arms = node
            .field(Field::Body)
            .map(|body| body.parts())
            .unwrap_or_default();
        for arm in arms.into_iter().filter(|arm| arm.k() == Kind::MatchArm) {
            let start = self.variables.len();
            let removal = self.removal_of(s, arm);
            let outer = self.view.removal();
            self.view.set_removal(outer.and(removal));
            if let Some(pattern) = arm.field(Field::Pattern) {
                let guard = pattern.field(Field::Condition);
                let written = pattern_parts(pattern)
                    .into_iter()
                    .find(|part| Some(*part) != guard);
                if let Some(written) = written {
                    self.bind(s, written, &value);
                }
                if let Some(guard) = guard {
                    self.condition(s, guard);
                }
            }
            let found = self.part(s, arm, Field::Value, expected);
            self.view.set_removal(outer);
            self.variables.truncate(start);
            if removal.is_kept() {
                joined = self.join(joined, found);
            }
        }
        self.better(joined.unwrap_or(Ty::Never), expected)
    }

    fn loop_body(&mut self, s: Text<'_>, node: Node<'_>, result: Ty) -> Loop {
        self.loops.push(Loop {
            result: result.clone(),
            has_break: false,
        });
        self.part(s, node, Field::Body, &Ty::Unknown);
        self.loops.pop().unwrap_or(Loop {
            result,
            has_break: true,
        })
    }

    fn for_expression(&mut self, s: Text<'_>, node: Node<'_>) -> Ty {
        let value = self.part(s, node, Field::Value, &Ty::Unknown);
        let value = self.known(&value);
        let into_iterator = self.view.lang.into_iterator;
        let item = self
            .infer
            .output_of(&value, into_iterator, Args::default(), Name::ITEM);
        let start = self.variables.len();
        if let Some(pattern) = node.field(Field::Pattern) {
            self.bind(s, pattern, &item);
        }
        self.loop_body(s, node, Ty::unit());
        self.variables.truncate(start);
        Ty::unit()
    }

    fn closure(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        let signature = self.infer.callable(expected);
        let start = self.variables.len();
        let mut parameters = Vec::new();
        let written = node.field(Field::Parameters).map(pattern_parts);
        let mut patterns = Vec::new();
        for (index, part) in written.unwrap_or_default().into_iter().enumerate() {
            let known = signature
                .as_ref()
                .and_then(|(known, _)| known.get(index).cloned());
            let (pattern, ty) = match part.k() {
                Kind::Parameter => (part.field(Field::Pattern), part.field(Field::Type)),
                _ => (Some(part), None),
            };
            let ty = match ty {
                Some(ty) => {
                    let ty = self.read_type(s, ty);
                    if let Some(known) = &known {
                        self.infer.try_unify(&ty, known);
                    }
                    ty
                }
                None => known.unwrap_or_else(|| self.infer.fresh()),
            };
            parameters.push(ty.clone());
            patterns.extend(pattern.map(|pattern| (pattern, ty)));
        }
        for (pattern, ty) in patterns {
            self.bind(s, pattern, &ty);
        }
        self.contracts(s, node, start);
        let is_async = node.has_token("async");
        let result = match node.field(Field::ReturnType) {
            Some(result) => self.read_type(s, result),
            None => match &signature {
                Some((_, result)) if !is_async && !matches!(result, Ty::Unknown) => result.clone(),
                _ => self.infer.fresh(),
            },
        };
        let outer = std::mem::replace(&mut self.result, result.clone());
        let loops = std::mem::take(&mut self.loops);
        if let Some(body) = node.field(Field::Body) {
            let found = self.expr(s, body, &result);
            self.infer.coerce(&found, &result);
        }
        self.loops = loops;
        self.result = outer;
        self.variables.truncate(start);
        let result = if is_async {
            self.infer.future_of(result)
        } else {
            result
        };
        self.infer.add_closure(parameters, result)
    }

    // Pattern binding and match ergonomics

    fn bind(&mut self, s: Text<'_>, pattern: Node<'_>, ty: &Ty) {
        let outer = std::mem::replace(&mut self.pattern_start, self.variables.len());
        self.pattern(s, pattern, ty, Mode::Move);
        self.pattern_start = outer;
    }

    fn pattern(&mut self, s: Text<'_>, node: Node<'_>, ty: &Ty, mode: Mode) {
        if self.depth == MAX_DEPTH || self.view.is_spent() {
            return;
        }
        self.depth += 1;
        self.any_pattern(s, node, ty, mode);
        self.depth -= 1;
    }

    fn any_pattern(&mut self, s: Text<'_>, node: Node<'_>, ty: &Ty, mode: Mode) {
        let kind = node.k();
        if kind == Kind::TuplePattern
            && let [only] = pattern_parts(node)[..]
            && !node.has_token(",")
            && only.k() != Kind::RemainingFieldPattern
        {
            // `(x)` groups a pattern; `(x,)` destructures a tuple.
            return self.pattern(s, only, ty, mode);
        }
        let mut ty = self.known(ty);
        let mut mode = mode;
        let looks_inside = matches!(
            kind,
            Kind::TuplePattern
                | Kind::TupleStructPattern
                | Kind::StructPattern
                | Kind::SlicePattern
                | Kind::ScopedIdentifier
                | Kind::RangePattern
        );
        if looks_inside {
            while let Ty::Ref(is_mutable, inner) = &ty {
                mode = match mode {
                    _ if !is_mutable => Mode::Ref(false),
                    Mode::Move => Mode::Ref(true),
                    mode => mode,
                };
                ty = self.known(&inner.clone());
            }
        }
        match kind {
            Kind::Identifier => self.name_pattern(s, node, ty, mode),
            Kind::MutPattern | Kind::RefPattern => {
                let (node, mode) = match (kind, node.part(Kind::MutPattern)) {
                    (Kind::MutPattern, _) => (node, Mode::Move),
                    (_, Some(inner)) => (inner, Mode::Ref(true)),
                    (_, None) => (node, Mode::Ref(false)),
                };
                let mut parts = node.parts().into_iter();
                let name = parts.find(|part| part.k() != Kind::MutableSpecifier);
                if let Some(name) = name {
                    self.pattern(s, name, &ty, mode);
                }
            }
            Kind::CapturedPattern => {
                let parts = pattern_parts(node);
                if let [name, inner] = parts[..] {
                    let (name, span) = self.name(s, name);
                    self.bind_name(name, span, ty.clone(), mode);
                    self.pattern(s, inner, &ty, mode);
                }
            }
            Kind::ReferencePattern => {
                let inner = match &ty {
                    Ty::Ref(_, inner) => inner.ty(),
                    Ty::Var(_) => {
                        let inner = self.infer.fresh();
                        let is_mutable = node.part(Kind::MutableSpecifier).is_some();
                        self.infer
                            .try_unify(&ty, &Ty::Ref(is_mutable, inner.clone().into()));
                        inner
                    }
                    _ => Ty::Unknown,
                };
                let mut parts = pattern_parts(node).into_iter();
                let part = parts.rfind(|part| part.k() != Kind::MutableSpecifier);
                if let Some(part) = part {
                    self.pattern(s, part, &inner, Mode::Move);
                }
            }
            Kind::TuplePattern => {
                let parts = pattern_parts(node);
                let has_rest = parts
                    .iter()
                    .any(|part| part.k() == Kind::RemainingFieldPattern);
                if let Ty::Var(_) = ty
                    && !has_rest
                {
                    let fresh = parts.iter().map(|_| self.infer.fresh()).collect::<Args>();
                    let tuple = Ty::Tuple(fresh);
                    self.infer.try_unify(&ty, &tuple);
                    ty = tuple;
                }
                let types = match &ty {
                    Ty::Tuple(types) => types.clone(),
                    _ => Args::default(),
                };
                self.sequence(s, &parts, &types, mode);
            }
            Kind::TupleStructPattern => {
                let Some(path) = node.field(Field::Type) else {
                    return;
                };
                let found = self.struct_path(s, path);
                let mut types = Args::default();
                let mode = self.match_struct(found.as_ref(), &ty, mode);
                if let Some((def, variant, arguments)) = found
                    && let Some(fields) = self.field_types(def, variant)
                {
                    let fields = fields.iter();
                    let fields = fields.map(|field| self.infer.instantiate(field, &arguments, 0));
                    types = fields.collect();
                }
                let parts = pattern_parts(node);
                let parts = parts.into_iter().filter(|part| *part != path);
                self.sequence(s, &parts.collect::<Vec<_>>(), &types, mode);
            }
            Kind::StructPattern => {
                let found = node
                    .field(Field::Type)
                    .and_then(|path| self.struct_path(s, path));
                let mode = self.match_struct(found.as_ref(), &ty, mode);
                for part in node.parts() {
                    if part.k() == Kind::FieldPattern {
                        self.field_pattern(s, part, found.as_ref(), mode);
                    }
                }
            }
            Kind::SlicePattern => {
                let element = match &ty {
                    Ty::Array(element, _) | Ty::Slice(element) => element.ty(),
                    _ => Ty::Unknown,
                };
                for part in pattern_parts(node) {
                    let is_rest = part.k() == Kind::CapturedPattern
                        && part.part(Kind::RemainingFieldPattern).is_some();
                    if is_rest {
                        let rest = match &element {
                            Ty::Unknown => Ty::Unknown,
                            element => Ty::Slice(element.clone().into()),
                        };
                        if let Some(name) = part.part(Kind::Identifier) {
                            let (name, span) = self.name(s, name);
                            self.bind_name(name, span, rest, mode);
                        }
                    } else {
                        self.pattern(s, part, &element, mode);
                    }
                }
            }
            Kind::OrPattern => {
                for part in pattern_parts(node) {
                    self.pattern(s, part, &ty, mode);
                }
            }
            Kind::RangePattern | Kind::NegativeLiteral => {
                for part in node.parts() {
                    if matches!(part.k(), Kind::Identifier | Kind::ScopedIdentifier) {
                        self.path_value(s, part);
                    }
                }
            }
            Kind::ScopedIdentifier | Kind::GenericPattern => {
                let found = self.path_value(s, node);
                self.infer.try_unify(&found, &ty);
            }
            Kind::ConstBlock => drop(self.expr(s, node, &ty)),
            Kind::IntegerLiteral | Kind::FloatLiteral => {
                let found = self.expr(s, node, &ty);
                let plain = self.without_refs(&ty);
                self.infer.try_unify(&found, &plain);
            }
            Kind::MacroInvocation => self.macro_pattern(s, node, &ty, mode),
            _ => {}
        }
    }

    fn match_struct(&mut self, found: Option<&(DefId, u16, Args)>, ty: &Ty, mode: Mode) -> Mode {
        match (found, ty) {
            (Some((def, _, arguments)), Ty::Adt(own, _)) if own == def => {
                self.infer.try_unify(&Ty::Adt(*def, arguments.clone()), ty);
                mode
            }
            _ => Mode::Unknown,
        }
    }

    fn sequence(&mut self, s: Text<'_>, parts: &[Node<'_>], types: &Args, mode: Mode) {
        let mut offset = 0;
        for (index, part) in parts.iter().enumerate() {
            if part.k() == Kind::RemainingFieldPattern {
                offset = types.len().saturating_sub(parts.len());
                // `usize::MAX` encodes -1 when `..` consumes no elements.
                if types.len() + 1 == parts.len() {
                    offset = usize::MAX;
                }
                continue;
            }
            let at = match offset {
                usize::MAX => index - 1,
                offset => index + offset,
            };
            let ty = types.get(at).cloned().unwrap_or(Ty::Unknown);
            self.pattern(s, *part, &ty, mode);
        }
    }

    fn field_pattern(
        &mut self,
        s: Text<'_>,
        node: Node<'_>,
        found: Option<&(DefId, u16, Args)>,
        mode: Mode,
    ) {
        let Some(name_node) = node.field(Field::Name) else {
            return;
        };
        let (name, span) = self.name(s, name_node);
        let ty = match found {
            Some((def, variant, arguments)) => self.field_of(*def, *variant, arguments, name, span),
            None => {
                self.out.add(span, Target::Open);
                Ty::Unknown
            }
        };
        match node.field(Field::Pattern) {
            Some(pattern) => self.pattern(s, pattern, &ty, mode),
            None => {
                let is_mutable = node.part(Kind::MutableSpecifier).is_some();
                let mode = match node.has_token("ref") {
                    true => Mode::Ref(is_mutable),
                    false if is_mutable => Mode::Move,
                    false => mode,
                };
                let ty = self.known(&ty);
                self.bind_name(name, span, ty, mode);
            }
        }
    }

    /// Treat ambiguous uppercase names as paths rather than new bindings.
    fn name_pattern(&mut self, s: Text<'_>, node: Node<'_>, ty: Ty, mode: Mode) {
        let (name, span) = self.name(s, node);
        let meaning = self.view.lookup(self.scope, name).get(Space::Values);
        let looks_constant = || {
            let text = self.names.text(name);
            text.starts_with(|c: char| c.is_uppercase())
        };
        let is_constant = match meaning {
            Some(Res::Def(def)) => matches!(
                self.view.item(def).data,
                ItemData::Const(_)
                    | ItemData::Static(_)
                    | ItemData::Struct {
                        shape: Shape::Unit,
                        ..
                    }
            ),
            Some(Res::Variant(..)) => true,
            Some(Res::External | Res::Unknown) => looks_constant(),
            _ => false,
        };
        if is_constant {
            let found = self.path_value(s, node);
            let plain = self.without_refs(&ty);
            self.infer.try_unify(&found, &plain);
            return;
        }
        self.bind_name(name, span, ty, mode);
    }

    fn bind_name(&mut self, name: Name, span: Span, ty: Ty, mode: Mode) {
        // `A(x) | B(x)` binds one variable.
        let is_placed = !span.is_none();
        let known = self.variables[self.pattern_start.min(self.variables.len())..].iter();
        let mut known = known.filter(|known| known.name == name && known.is_placed == is_placed);
        if let Some(known) = known.next() {
            let (number, known) = (known.number, known.ty.clone());
            self.out.add(span, Target::Local(number));
            let ty = match mode {
                Mode::Move => ty,
                Mode::Ref(is_mutable) => Ty::Ref(is_mutable, ty.into()),
                Mode::Unknown => Ty::Unknown,
            };
            self.infer.try_unify(&known, &ty);
            return;
        }
        self.add_bound(name, span, ty, mode);
    }

    // Macro expansion and argument heuristics

    fn macro_snippet(&mut self, s: Text<'_>, node: Node<'_>) -> Option<(Snippet, Ast, PathId)> {
        if self.expansions == 0 {
            self.macro_place.1 = node.place().start;
        }
        let mut ast = Ast::default();
        let mut lower = self.lower(s, &mut ast);
        let path = lower.path(node.field(Field::Macro)?)?;
        let arguments = lower.snippet(node.part(Kind::TokenTree)?);
        Some((arguments, ast, path))
    }

    pub(crate) fn find_macro(&mut self, ast: &Ast, path: PathId) -> Option<Res> {
        let found = self
            .view
            .find_macro(self.scope, ast, path, self.macro_place);
        if ast.segments(path).len() > 1 {
            self.with_reader(ast, |reader| reader.start(path, Space::Macros));
        } else if let Some(only) = ast.segments(path).first() {
            let target = match found {
                Some(found) => Target::from(found),
                None if self.view.declares(only.name)
                    && !is_std_macro(self.names.text(only.name)) =>
                {
                    Target::Open
                }
                None => Target::Outside,
            };
            self.out.add(only.span, target);
        }
        found
    }

    fn macro_call(&mut self, s: Text<'_>, node: Node<'_>, expected: &Ty) -> Ty {
        let is_statement = std::mem::take(&mut self.is_statement);
        let Some((arguments, ast, path)) = self.macro_snippet(s, node) else {
            return Ty::Unknown;
        };
        let found = self.find_macro(&ast, path);
        let name = ast
            .segments(path)
            .last()
            .map_or(Name::NONE, |last| last.name);
        let name = self.names.text(name).to_owned();
        let tokens = tokenize(&arguments.text, &arguments.origin);
        let tokens = inside(&tokens);
        // Nested tokens are reparsed at each enclosing expansion.
        if self.expansions >= MAX_EXPANSIONS
            || nesting(tokens) > MAX_NESTING
            || !self.view.spend(tokens.len() + 1)
        {
            return Ty::Unknown;
        }
        // Expanding both `cfg` branches of recursive `select!` can double work per level.
        if let Some(Res::Def(def)) = found.filter(|_| !self.is_left_out) {
            let mut snippet = None;
            self.view
                .expand_macro(def, tokens, |expansion| match expansion {
                    Expansion::Tokens(tokens) => {
                        snippet = Some(write_tokens(&tokens, "fn f() { ", "}"));
                    }
                    Expansion::Format(parts) => {
                        self.format_captures(&parts, 0);
                        for value in parts.iter().skip(1) {
                            self.macro_argument(value);
                        }
                    }
                });
            let Some(snippet) = snippet else {
                return Ty::Unknown;
            };
            let passed = tokens.iter().filter(|token| token.span.is_none());
            let mut names = FxHashSet::default();
            for token in passed {
                match token.kind {
                    TokenKind::Ident => {
                        names.insert(self.names.intern(token.text));
                    }
                    TokenKind::Literal => {
                        for (start, end) in captured_names(token.text) {
                            names.insert(self.names.intern(&token.text[start..end]));
                        }
                    }
                    _ => {}
                }
            }
            let start = self.variables.len();
            self.calls.push(Call {
                variables: start,
                passed: names,
            });
            let read = match is_statement {
                true => Self::statements,
                false => Self::block,
            };
            let ty = self.snippet(&snippet, expected, false, read);
            let call = self.calls.pop();
            for mut variable in self.variables.split_off(start) {
                let is_passed = |call: &Call| call.passed.contains(&variable.name);
                if !variable.is_placed {
                    if !call.as_ref().is_some_and(is_passed) {
                        continue;
                    }
                    // A macro-local binding may share the forwarded name.
                    variable.ty = Ty::Unknown;
                }
                self.variables.push(variable);
            }
            return ty.unwrap_or(Ty::Unknown);
        }
        // `write!` and `writeln!` call `dst.write_fmt(...)`. Keep the macro name
        // and destination navigable by placing the implicit call on the source `!`.
        if matches!(name.as_str(), "write" | "writeln")
            && self.view.is_std_macro_path(self.scope, &ast, path, found)
            && let Some(bang) = node.children().find(|child| child.kind() == "!")
        {
            self.captures(&name, tokens);
            let arguments = self.macro_arguments(tokens);
            let span = s.origin.span(bang.place());
            if !span.is_none()
                && (name == "writeln" || arguments.len() > 1)
                && let Some(receiver) = arguments.first()
                && let Ty::Adt(def, _) = self.without_refs(receiver)
                && !self.view.is_std(def)
            {
                let method = self.names.intern("write_fmt");
                if let Lookup::Found(found) = self.infer.find_method(receiver, method, self.scope)
                    && let Some(target) = found.target
                    && !self.view.is_std(target)
                {
                    self.out.add(span, Target::Def(target));
                }
            }
            return self.macro_type(&name);
        }
        self.known_macro(&name, tokens, expected)
    }

    /// Analyze a synthetic function body. Only strict probes reject recovered syntax errors.
    fn snippet(
        &mut self,
        snippet: &Snippet,
        expected: &Ty,
        is_strict: bool,
        read: fn(&mut Self, Text<'_>, Node<'_>, &Ty) -> Ty,
    ) -> Option<Ty> {
        let tree = parse(self.view.unrecorded().dialect.grammar, &snippet.text)?;
        let root = tree.root_node();
        if is_strict && root.has_error() {
            return None;
        }
        let body = root.parts().first()?.field(Field::Body)?;
        let s = Text {
            text: &snippet.text,
            origin: &snippet.origin,
        };
        let items = self.items.take();
        self.expansions += 1;
        let ty = read(self, s, body, expected);
        self.expansions -= 1;
        self.items = items;
        Some(ty)
    }

    fn token_expression(&mut self, tokens: &[Token<'_>], expected: &Ty) -> Option<Ty> {
        if tokens.is_empty() {
            return Some(Ty::unit());
        }
        if !self.view.spend(tokens.len() * PARSE_COST) {
            return None;
        }
        let snippet = write_tokens(tokens, "fn f() { ", "}");
        self.snippet(&snippet, expected, true, Self::block)
    }

    /// Infer expression-like arguments without a macro definition.
    fn macro_arguments(&mut self, tokens: &[Token<'_>]) -> Vec<Ty> {
        let parts = split_tokens(tokens, ",").into_iter();
        parts.map(|part| self.macro_argument(part)).collect()
    }

    fn macro_argument(&mut self, part: &[Token<'_>]) -> Ty {
        let mut part = part;
        // `name = value`, `target: value`, `%value` and `?value`.
        if let [first, second, rest @ ..] = part
            && first.kind == TokenKind::Ident
            && matches!(second.text, "=" | ":")
        {
            self.out.add(first.span, Target::Outside);
            part = rest;
        }
        if let [first, rest @ ..] = part
            && matches!(first.text, "%" | "?")
        {
            part = rest;
        }
        // `Some(name) = value` in `let_assert!`.
        if let Some(equals) = position(part, "=")
            && let [first, .., last] = &part[..equals]
            // Exclude operators such as `>=`.
            && last.kind == TokenKind::Close
            && first.text.starts_with(char::is_uppercase)
        {
            self.open_pattern(&part[..equals]);
            return self.macro_argument(&part[equals + 1..]);
        }
        if let Some(found) = self.token_expression(part, &Ty::Unknown) {
            return found;
        }
        match part {
            // `{ "key": value }`.
            [key, colon, value @ ..] if key.kind == TokenKind::Literal && colon.text == ":" => {
                self.macro_argument(value);
            }
            [open, ..]
                if open.kind == TokenKind::Open && open.length as usize + 1 == part.len() =>
            {
                self.macro_arguments(inside(part));
            }
            _ => {}
        }
        Ty::Unknown
    }

    /// `json!` object keys can contain Rust expressions too.
    fn json(&mut self, tokens: &[Token<'_>]) {
        let group = tokens.first().filter(|open| {
            open.kind == TokenKind::Open && open.length as usize + 1 == tokens.len()
        });
        match group.map(|open| open.text) {
            Some("{") => {
                for entry in split_tokens(inside(tokens), ",") {
                    let colon = position(entry, ":").unwrap_or(entry.len());
                    self.token_expression(&entry[..colon], &Ty::Unknown);
                    self.json(entry.get(colon + 1..).unwrap_or_default());
                }
            }
            // Plain arrays already parse as Rust expressions.
            _ if self.token_expression(tokens, &Ty::Unknown).is_some() => {}
            Some("[") => {
                let values = split_tokens(inside(tokens), ",").into_iter();
                values.for_each(|value| self.json(value));
            }
            _ => {}
        }
    }

    /// An external macro may introduce pattern bindings that shadow later uses.
    fn open_pattern(&mut self, tokens: &[Token<'_>]) {
        let variables = self.variables.len();
        let mut made = Vec::new();
        for (at, token) in tokens.iter().enumerate() {
            let is_part = |at: Option<usize>, others: &[&str]| {
                let token = at.and_then(|at| tokens.get(at));
                token.is_some_and(|token| others.contains(&token.text))
            };
            if token.kind != TokenKind::Ident
                || token.text.starts_with(char::is_uppercase)
                || is_part(at.checked_sub(1), &["::", "."])
                || is_part(Some(at + 1), &["::", "(", "{", "!", ":", "."])
            {
                continue;
            }
            self.out.add(token.span, Target::Open);
            made.push(Made {
                name: Some(self.names.intern(token.text)),
                meaning: Meaning::from([None, Some(Res::Unknown), None]),
                variables,
            });
        }
        self.view.add_made(made);
    }

    /// Link implicit format captures, including width and precision arguments.
    fn captures(&mut self, name: &str, tokens: &[Token<'_>]) {
        let parts = split_tokens(tokens, ",");
        let index = match name {
            "format" | "format_args" | "print" | "println" | "eprint" | "eprintln" | "todo"
            | "unimplemented" | "unreachable" | "anyhow" | "bail" | "eyre" => 0,
            // Before edition 2021, single-argument `panic!` passes its payload unformatted.
            "panic" if parts.len() == 1 && self.view.crate_at(self.scope).edition < 2021 => return,
            "panic" => 0,
            "write" | "writeln" | "assert" | "debug_assert" | "ensure" => 1,
            "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => 2,
            "trace" | "debug" | "info" | "warn" | "error" | "log" | "event" => usize::MAX,
            _ => return,
        };
        self.format_captures(&parts, index);
    }

    fn format_captures(&mut self, parts: &[&[Token<'_>]], mut index: usize) {
        let is_text = |part: &[Token<'_>]| matches!(part, [only] if only.kind == TokenKind::Literal && only.text.ends_with(['"', '#']));
        if index == usize::MAX {
            // Structured fields can precede the message.
            index = parts.iter().position(|part| is_text(part)).unwrap_or(index);
        }
        let Some(part) = parts.get(index).filter(|part| is_text(part)) else {
            return;
        };
        let given = parts.iter().filter_map(|part| match part {
            [name, equals, ..] if equals.text == "=" => Some(name.text),
            _ => None,
        });
        let given = given.collect::<FxHashSet<_>>();
        let text = part[0];
        for (start, end) in captured_names(text.text) {
            let name = &text.text[start..end];
            if text.span.is_none() || given.contains(name) {
                continue;
            }
            let span = Span {
                start: text.span.start + start as u32,
                end: text.span.start + end as u32,
            };
            self.named_value(name, span);
        }
    }

    fn named_value(&mut self, name: &str, span: Span) -> Ty {
        let name = self.names.intern(name.strip_prefix("r#").unwrap_or(name));
        if let Some(ty) = self.local_value(name, span) {
            return ty;
        }
        let mut ast = Ast::default();
        let segment = Segment {
            name,
            span,
            arguments: List::default(),
            has_arguments: false,
        };
        let segments = List::of(&mut ast.segments, [segment]);
        let path = ast.add_path(Path {
            segments,
            ..Path::default()
        });
        self.resolve_path_value(&ast, path)
    }

    /// Tokio `select!`: `pattern = future, if condition => handler`.
    fn select(&mut self, tokens: &[Token<'_>]) {
        let mut rest = tokens;
        while !rest.is_empty() {
            let Some(arrow) = position(rest, "=>") else {
                return;
            };
            let (head, tail) = (&rest[..arrow], &rest[arrow + 1..]);
            // Braced handlers allow an omitted trailing comma.
            let length = match tail.first() {
                Some(first) if first.text == "{" => first.length as usize + 1,
                _ => position(tail, ",").unwrap_or(tail.len()),
            };
            let handler = &tail[..length.min(tail.len())];
            rest = &tail[handler.len()..];
            if let [comma, after @ ..] = rest
                && comma.text == ","
            {
                rest = after;
            }
            let start = self.variables.len();
            // Crossbeam `select!`: `recv(channel) -> pattern => handler`.
            if let Some(result) = position(head, "->") {
                self.token_expression(inside(head.get(1..result).unwrap_or(&[])), &Ty::Unknown);
                let mut arm = vec![Token::made("let", TokenKind::Ident)];
                arm.extend(&head[result + 1..]);
                arm.push(Token::made(";", TokenKind::Punctuation));
                arm.extend(handler);
                self.token_expression(&arm, &Ty::Unknown);
            } else if let Some(equals) = position(head, "=") {
                let (pattern, future) = (&head[..equals], &head[equals + 1..]);
                let guard = position(future, ",").unwrap_or(future.len());
                let mut arm = vec![Token::made("let", TokenKind::Ident)];
                arm.extend(pattern);
                arm.push(Token::made("=", TokenKind::Punctuation));
                arm.push(Token::made("(", TokenKind::Open));
                arm.extend(&future[..guard]);
                arm.push(Token::made(")", TokenKind::Close));
                arm.push(Token::made(".", TokenKind::Punctuation));
                arm.push(Token::made("await", TokenKind::Ident));
                arm.push(Token::made("else", TokenKind::Ident));
                arm.push(Token::made("{", TokenKind::Open));
                arm.push(Token::made("}", TokenKind::Close));
                arm.push(Token::made(";", TokenKind::Punctuation));
                if let Some([_, condition @ ..]) =
                    future[guard..].split_first().map(|(_, rest)| rest)
                {
                    self.token_expression(condition, &Ty::bool());
                }
                arm.extend(handler);
                self.token_expression(&arm, &Ty::Unknown);
            } else {
                self.token_expression(handler, &Ty::Unknown);
            }
            self.variables.truncate(start);
        }
    }

    fn known_macro(&mut self, name: &str, tokens: &[Token<'_>], expected: &Ty) -> Ty {
        match name {
            "vec" => {
                self.view.spend(tokens.len() * PARSE_COST);
                let snippet = write_tokens(tokens, "fn f() { [", "] }");
                let lang = &self.view.lang;
                let wanted = match self.infer.shallow(expected) {
                    Ty::Adt(def, arguments) if Some(def) == lang.vec => {
                        let element = arguments.first().cloned().unwrap_or(Ty::Unknown);
                        Ty::Slice(element.into())
                    }
                    _ => Ty::Unknown,
                };
                let element = match self.snippet(&snippet, &wanted, true, Self::block) {
                    Some(Ty::Array(element, _)) => element.ty(),
                    _ => Ty::Unknown,
                };
                match lang.vec {
                    Some(vec) => Ty::Adt(vec, [element].into()),
                    None => Ty::Unknown,
                }
            }
            "matches" | "assert_matches" | "debug_assert_matches" => {
                let parts = split_tokens(tokens, ",");
                let value = parts.first().copied().unwrap_or(&[]);
                let pattern = parts.get(1).copied().unwrap_or(&[]);
                // Message arguments are outside the pattern's scope.
                for part in parts.iter().skip(2) {
                    self.macro_argument(part);
                }
                let mut all = Vec::with_capacity(tokens.len() + 8);
                all.push(Token::made("match", TokenKind::Ident));
                all.push(Token::made("(", TokenKind::Open));
                all.extend(value);
                all.push(Token::made(")", TokenKind::Close));
                all.push(Token::made("{", TokenKind::Open));
                all.extend(pattern);
                // `assert_matches` also accepts an explicit `pattern => code` arm.
                if position(pattern, "=>").is_none() {
                    all.push(Token::made("=>", TokenKind::Punctuation));
                    all.push(Token::made("true", TokenKind::Ident));
                }
                all.push(Token::made("}", TokenKind::Close));
                self.token_expression(&all, &Ty::Unknown);
                match name {
                    "matches" => Ty::bool(),
                    _ => Ty::Unknown,
                }
            }
            "dbg" => {
                let mut types = self.macro_arguments(tokens);
                match types.len() {
                    1 => types.remove(0),
                    _ => Ty::Tuple(types.into()),
                }
            }
            "ready" => {
                let types = self.macro_arguments(tokens);
                let first = types.first().map(|first| self.known(first));
                match first {
                    Some(Ty::Adt(def, arguments))
                        if Some(def) == self.view.std_item("task::Poll") =>
                    {
                        arguments.first().cloned().unwrap_or(Ty::Unknown)
                    }
                    _ => Ty::Unknown,
                }
            }
            "json" => {
                self.json(tokens);
                Ty::Unknown
            }
            "select" => {
                self.select(tokens);
                Ty::Unknown
            }
            // Only interpolations such as `#name` refer to values in the caller.
            "quote" | "quote_spanned" | "parse_quote" | "parse_quote_spanned" => {
                if name.ends_with("_spanned")
                    && let Some(arrow) = position(tokens, "=>")
                {
                    self.token_expression(&tokens[..arrow], &Ty::Unknown);
                }
                for pair in tokens.windows(2) {
                    if pair[0].text == "#" && pair[1].kind == TokenKind::Ident {
                        self.named_value(pair[1].text, pair[1].span);
                    }
                }
                Ty::Unknown
            }
            "stringify" | "paste" => Ty::Unknown,
            _ => {
                self.captures(name, tokens);
                self.macro_arguments(tokens);
                self.macro_type(name)
            }
        }
    }

    fn macro_type(&self, name: &str) -> Ty {
        let lang = &self.view.lang;
        match name {
            "format" => lang
                .string
                .map_or(Ty::Unknown, |string| Ty::Adt(string, Args::default())),
            "println" | "print" | "eprintln" | "eprint" | "assert" | "assert_eq" | "assert_ne"
            | "debug_assert" | "debug_assert_eq" | "debug_assert_ne" => Ty::unit(),
            "panic" | "todo" | "unimplemented" | "unreachable" | "compile_error" | "bail" => {
                Ty::Never
            }
            "write" | "writeln" => lang.result.map_or(Ty::Unknown, |result| {
                Ty::Adt(result, [Ty::unit(), Ty::Unknown].into())
            }),
            "concat" | "stringify" | "env" | "include_str" | "file" | "module_path" => {
                Ty::Primitive(Primitive::STR).reference()
            }
            "line" | "column" => Primitive::from_name("u32").map_or(Ty::Unknown, Ty::Primitive),
            "cfg" => Ty::bool(),
            "include_bytes" => Ty::Array(Ty::Primitive(Primitive::U8).into(), None).reference(),
            _ => Ty::Unknown,
        }
    }

    fn macro_pattern(&mut self, s: Text<'_>, node: Node<'_>, ty: &Ty, mode: Mode) {
        let Some((arguments, ast, path)) = self.macro_snippet(s, node) else {
            return;
        };
        let Some(Res::Def(def)) = self.find_macro(&ast, path) else {
            return;
        };
        if self.expansions >= MAX_EXPANSIONS {
            return;
        }
        let tokens = tokenize(&arguments.text, &arguments.origin);
        self.view.spend(tokens.len());
        let mut snippet = None;
        self.view.expand_macro(def, inside(&tokens), |expansion| {
            if let Expansion::Tokens(tokens) = expansion {
                snippet = Some(write_tokens(&tokens, "fn f() { let ", " = x; }"));
            }
        });
        let Some(snippet) = snippet else {
            return;
        };
        let Some(tree) = parse(self.view.unrecorded().dialect.grammar, &snippet.text) else {
            return;
        };
        let body = tree
            .root_node()
            .parts()
            .first()
            .and_then(|item| item.field(Field::Body));
        let pattern = body
            .and_then(|body| body.part(Kind::LetDeclaration))
            .and_then(|declaration| declaration.field(Field::Pattern));
        if let Some(pattern) = pattern
            && !tree.root_node().has_error()
        {
            let s = Text {
                text: &snippet.text,
                origin: &snippet.origin,
            };
            self.expansions += 1;
            self.pattern(s, pattern, ty, mode);
            self.expansions -= 1;
        }
    }
}

/// Include `_` despite its unnamed grammar token.
fn pattern_parts(node: Node<'_>) -> Vec<Node<'_>> {
    let children = node.children();
    let children = children.filter(|child| child.is_named() || child.kind() == "_");
    let children = children.filter(|child| !child.is_extra() && child.k() != Kind::AttributeItem);
    children.collect()
}

fn string_type(text: &str) -> Ty {
    if text.starts_with('b') {
        Ty::Array(Ty::Primitive(Primitive::U8).into(), None).reference()
    } else if text.starts_with('c') {
        Ty::Unknown
    } else {
        Ty::Primitive(Primitive::STR).reference()
    }
}

fn is_std_macro(name: &str) -> bool {
    matches!(
        name,
        "vec"
            | "format"
            | "println"
            | "print"
            | "eprintln"
            | "eprint"
            | "assert"
            | "assert_eq"
            | "assert_ne"
            | "debug_assert"
            | "debug_assert_eq"
            | "debug_assert_ne"
            | "panic"
            | "todo"
            | "unimplemented"
            | "unreachable"
            | "write"
            | "writeln"
            | "matches"
            | "dbg"
            | "concat"
            | "stringify"
            | "env"
            | "option_env"
            | "include_str"
            | "include_bytes"
            | "include"
            | "file"
            | "line"
            | "column"
            | "module_path"
            | "cfg"
            | "compile_error"
            | "format_args"
            | "thread_local"
    )
}
