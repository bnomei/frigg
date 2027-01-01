//! Per-file Go name resolution and lazy type evaluation across package boundaries.
//! A referenced declaration supplies its own imports and lexical scope, but project
//! package lookups still use the requesting file's build constraints.
//! Exhausted work or recursion budgets leave dependent names open and types unknown.

use std::cell::Cell;
use std::rc::Rc;

use frigg_scip::{Budget, Key, SymbolKind};
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use crate::Go;
use crate::ast::{
    After, DeclData, Expr, File, First, Ident, Interface, Params, Signature, Struct, Unary, count,
    each,
};
use crate::members::{Implements, Needed, OwnMethods};
use crate::names::{Name, Word};
use crate::project::{
    Answer, Build, Declared, FileInfo, Found, Import, Imported, Kind, Members, Package, Picked,
    Question, Text, TypeName,
};
use crate::scope::{Entity, Scope};
use crate::types::{Form, Owner, Ty, Types, Tys};

const MAX_TYPE_PARAMS: usize = 100;

/// Per-parameter lookup cost for generic declarations.
const NAME_WORK: usize = 5;

/// Per-type cost bounds memory used by interned types.
const TYPE_WORK: usize = 20;

/// Charge retained query-answer pairs against the file's memory budget.
const KEPT: usize = 30;

/// Track precise method dependencies up to this count. Beyond it, prefilter by type's
/// method list to bound the number of distinct negative lookups.
const SINGLE_METHODS: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    Key(Key),
    Local(u32),
    Outside,
    /// Known standard library symbol.
    Std(Key),
    /// External package identified by its import path.
    Foreign(Text),
    /// Member of an external package, using the identifier at the reference site.
    InForeign(Text),
    Open,
    /// Open only if the project has a field or method of this name.
    Member,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Link {
    pub at: u32,
    pub name: Name,
    pub target: Target,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Definition {
    pub at: u32,
    pub target: Target,
    pub kind: SymbolKind,
    pub ty: Option<Ty>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ValueKind {
    Value,
    Type,
    /// An unavailable package member may be either a value or a type.
    Foreign,
    Package(Imported),
    Builtin(Word),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Value {
    pub kind: ValueKind,
    pub ty: Ty,
    /// Generic declaration awaiting instantiation.
    pub generic: Option<Owner>,
    /// Explicit type arguments bound to the leading parameters.
    pub given: Tys,
}

impl Value {
    pub(crate) const UNKNOWN: Self = Self::of(Ty::UNKNOWN);

    pub(crate) const fn of(ty: Ty) -> Self {
        Self {
            kind: ValueKind::Value,
            ty,
            generic: None,
            given: Tys::NONE,
        }
    }

    pub(crate) const fn of_kind(kind: ValueKind, ty: Ty) -> Self {
        Self {
            kind,
            ..Self::of(ty)
        }
    }

    pub(crate) const fn of_type(ty: Ty) -> Self {
        Self::of_kind(ValueKind::Type, ty)
    }
}

#[derive(Debug)]
pub(crate) struct OwnerInfo<'a> {
    pub params: Tys,
    /// Constraints resolved on demand.
    constraints: Vec<Option<Ty>>,
    /// Source declaration and expressions for deferred constraint evaluation.
    source: Option<(Declared<'a>, Vec<&'a Expr>)>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FieldInfo<'a> {
    pub name: Name,
    pub is_embedded: bool,
    pub has_tag: bool,
    pub target: Target,
    ty: Option<Ty>,
    expr: &'a Expr,
}

/// Struct literals inherit the enclosing declaration's type parameters.
#[derive(Debug)]
pub(crate) struct StructInfo<'a> {
    pub fields: Vec<FieldInfo<'a>>,
    /// Field indices sorted by name.
    by_name: Vec<u32>,
    pub embedded: Rc<[usize]>,
    /// False when parsing may have missed fields.
    pub is_whole: bool,
    pub params: Tys,
    /// Only this package can access unexported fields.
    pub package: Package,
    source: Option<Declared<'a>>,
}

impl StructInfo<'_> {
    /// Two matching indices suffice to detect ambiguity in invalid structs.
    pub(crate) fn with_name(&self, name: Name) -> SmallVec<[usize; 2]> {
        let name_of = |number: &u32| self.fields[*number as usize].name;
        let start = self
            .by_name
            .partition_point(|number| name_of(number) < name);
        let numbers = self.by_name[start..].iter();
        let numbers = numbers.take_while(|number| name_of(number) == name);
        numbers.take(2).map(|number| *number as usize).collect()
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct MethodInfo<'a> {
    pub name: Name,
    pub target: Target,
    ty: Option<Ty>,
    signature: &'a Signature,
}

/// One union of `(is_tilde, type)` terms. A constraint intersects its unions.
pub(crate) type Element = SmallVec<[(bool, Ty); 1]>;

#[derive(Debug)]
pub(crate) struct InterfaceInfo<'a> {
    pub methods: Vec<MethodInfo<'a>>,
    pub params: Tys,
    elements: Option<Rc<[Element]>>,
    element_exprs: &'a [Expr],
    /// False when parsing may have missed methods or constraint terms.
    pub is_whole: bool,
    pub package: Package,
    source: Option<Declared<'a>>,
}

#[derive(Debug)]
pub(crate) struct LocalType {
    pub ty: Ty,
    pub params: Tys,
}

/// Lexical environment of the declaration being evaluated, possibly in another file.
pub(crate) struct Env<'a> {
    pub file: Text,
    pub package: Package,
    pub decl: Option<Key>,
    pub literals: &'a [Members],
    pub params: Tys,
    pub scope: Scope,
    /// Suppress links while evaluating declarations from other files.
    pub is_recording: bool,
}

#[derive(Debug, Clone, Copy)]
enum Known {
    /// In progress on the current resolution stack.
    Asked,
    Done(Ty),
}

pub(crate) type View<'p> = frigg_scip::View<'p, Go>;

pub(crate) struct Resolver<'a, 'p> {
    view: &'a View<'p>,
    pub budget: &'a Budget,
    pub own: &'a FileInfo,
    /// File-exclusive declarations; `None` marks duplicates.
    own_names: FxHashMap<Name, Option<Found>>,
    pub types: Types,
    known: FxHashMap<Key, Known>,
    const_types: FxHashMap<*const Expr, Ty>,
    right_sides: FxHashMap<Key, Known>,
    owners: Vec<OwnerInfo<'a>>,
    owner_of: FxHashMap<Key, Option<Owner>>,
    structs: Vec<StructInfo<'a>>,
    interfaces: Vec<InterfaceInfo<'a>>,
    /// Literal IDs keyed by enclosing declaration and source ordinal.
    literals: FxHashMap<(Key, u32), u32>,
    pub local_types: Vec<LocalType>,
    pub own_methods: FxHashMap<Key, Option<Rc<OwnMethods>>>,
    pub needed: FxHashMap<TypeName, Rc<Needed>>,
    pub implemented: FxHashMap<Key, Rc<Implements>>,
    /// Resolver work excluding the project's own query evaluation.
    pub spent: Cell<usize>,
    /// Local ceiling for the name resolution phase.
    pub limit: usize,
    /// Budget set aside for later phases.
    pub reserve: u64,
    /// Separate allowance for reverse embedding searches so widely embedded types cannot
    /// consume the entire file budget.
    pub embedder_steps: usize,
    /// Truncation prevents reuse as a complete document.
    pub is_cut: bool,
    methods: Cell<usize>,
    /// Implementation searches also see test-only declarations.
    pub sees_tests: bool,
    pub env: Env<'a>,
    pub links: Vec<Link>,
    pub definitions: Vec<Definition>,
    next_local: u32,
    /// Function-local members absent from the project index.
    pub local_members: rustc_hash::FxHashSet<Name>,
    pub labels: FxHashMap<Name, Target>,
    pub jumps: Vec<Ident>,
}

/// Hash of the empty header and filename constraints used by bundled packages.
pub(crate) fn usual_constraint() -> Text {
    Text::of("\n ")
}

impl<'a, 'p> Resolver<'a, 'p> {
    pub(crate) fn new(view: &'a View<'p>, path: &str, file: &'a File, own: &'a FileInfo) -> Self {
        let mut own_names = FxHashMap::default();
        for (decl, info) in own.decls(file) {
            let kind = Kind::of(decl);
            if kind == Kind::Method {
                continue;
            }
            for (name, key) in decl.names.iter().zip(info.keys) {
                let Some(key) = *key else { continue };
                let found = Some(Found {
                    key,
                    kind,
                    is_generic: !decl.data.type_params().is_empty(),
                    is_std: false,
                });
                let entry = own_names.entry(name.ident.name);
                entry.and_modify(|found| *found = None).or_insert(found);
            }
        }
        // Go forbids references to `init` functions.
        own_names.remove(&Name::of("init"));
        for name in &own.shared {
            own_names.remove(name);
        }
        Self {
            view,
            budget: view.budget(),
            own,
            own_names,
            types: Types::new(),
            known: FxHashMap::default(),
            const_types: FxHashMap::default(),
            right_sides: FxHashMap::default(),
            owners: Vec::new(),
            owner_of: FxHashMap::default(),
            structs: Vec::new(),
            interfaces: Vec::new(),
            literals: FxHashMap::default(),
            local_types: Vec::new(),
            own_methods: FxHashMap::default(),
            needed: FxHashMap::default(),
            implemented: FxHashMap::default(),
            spent: Cell::new(0),
            limit: usize::MAX,
            reserve: 0,
            embedder_steps: 0,
            is_cut: false,
            methods: Cell::new(0),
            sees_tests: false,
            env: Env {
                file: Text::of(path),
                package: own.package,
                decl: None,
                literals: &[],
                params: Tys::NONE,
                scope: Scope::default(),
                is_recording: true,
            },
            links: Vec::new(),
            definitions: Vec::with_capacity(file.names as usize),
            next_local: 0,
            local_members: Default::default(),
            labels: FxHashMap::default(),
            jumps: Vec::new(),
        }
    }

    // Limits

    /// Results are unreliable once the phase reaches its reserve or exhausts the budget.
    pub(crate) fn is_over(&self) -> bool {
        self.budget.is_spent() || self.budget.left() < self.reserve
    }

    pub(crate) fn spend(&self, steps: usize) -> bool {
        let spent = self.spent.get().saturating_add(steps);
        self.spent.set(spent);
        let steps = if spent > self.limit {
            usize::MAX
        } else {
            steps
        };
        self.budget.spend(steps) && !self.is_over()
    }

    /// Falls back at the recursion limit. `document` marks skipped identifiers open.
    pub(crate) fn nested<T>(&mut self, fallback: T, run: impl FnOnce(&mut Self) -> T) -> T {
        let budget = self.budget;
        budget.deeper(|| run(self)).unwrap_or(fallback)
    }

    // Questions

    pub(crate) fn ask(&self, question: Question) -> Option<Answer<'p>> {
        self.view.ask(question)
    }

    fn build(&self, package: Package) -> Build {
        match package.is_std {
            true => Build {
                constraint: usual_constraint(),
                has_tests: false,
            },
            false => Build {
                constraint: self.own.constraint,
                has_tests: self.sees_tests
                    || self.own.is_test
                        && (package.key == self.own.package.key
                            || self.own.tested == Some(package.key)),
            },
        }
    }

    pub(crate) fn in_package(&self, package: Package, name: Name) -> Option<Picked> {
        if package.key == self.own.package.key
            && let Some(found) = self.own_names.get(&name)
        {
            return Some(found.map_or(Picked::Unclear, Picked::One));
        }
        if !self.spend(KEPT) {
            return None;
        }
        let question = Question::Scope {
            package: package.key,
            name,
            build: self.build(package),
        };
        match self.ask(question)? {
            Answer::Picked { picked, steps } => self.spend(steps as usize).then_some(picked),
            _ => None,
        }
    }

    pub(crate) fn method_of(&self, package: Package, ty: Name, name: Name) -> Option<Picked> {
        self.methods.set(self.methods.get() + 1);
        if self.methods.get() > SINGLE_METHODS {
            let Some((names, is_whole)) = self.method_names(package, ty) else {
                return Some(Picked::Unclear);
            };
            if names.binary_search(&name).is_err() {
                return (!is_whole).then_some(Picked::Unread);
            }
        }
        if !self.spend(KEPT) {
            return None;
        }
        let question = Question::Method {
            package: package.key,
            ty,
            name,
            build: self.build(package),
        };
        match self.ask(question)? {
            Answer::Picked { picked, steps } => self.spend(steps as usize).then_some(picked),
            _ => None,
        }
    }

    /// Sorted method names and whether the list is complete.
    pub(crate) fn method_names(&self, package: Package, ty: Name) -> Option<(&'a [Name], bool)> {
        let package = package.key;
        match self.ask(Question::MethodNames { package, ty })? {
            Answer::Names { names, is_whole } => Some((names, is_whole)),
            _ => None,
        }
    }

    pub(crate) fn declared(&self, key: Key) -> Option<Declared<'a>> {
        match self.ask(Question::Declared(key))? {
            Answer::Declared(declared) => Some(declared),
            _ => None,
        }
    }

    fn import(&self, name: Name) -> Option<Import> {
        let file = self.env.file;
        match self.ask(Question::Import { file, name })? {
            Answer::Import(import) => Some(import),
            _ => None,
        }
    }

    // Links

    pub(crate) fn link(&mut self, ident: Ident, target: Target) {
        if self.env.is_recording && !ident.name.is_blank() {
            // A truncated lookup cannot justify a link.
            let is_over = self.spent.get() > self.limit || self.budget.is_spent();
            let target = if is_over { Target::Open } else { target };
            self.links.push(Link {
                at: ident.at,
                name: ident.name,
                target,
            });
        }
    }

    pub(crate) fn define(
        &mut self,
        ident: Ident,
        target: Target,
        kind: SymbolKind,
        ty: Option<Ty>,
    ) {
        if self.env.is_recording && !ident.name.is_blank() {
            self.definitions.push(Definition {
                at: ident.at,
                target,
                kind,
                ty,
            });
        }
    }

    pub(crate) fn define_local(
        &mut self,
        ident: Ident,
        kind: SymbolKind,
        ty: Option<Ty>,
    ) -> Target {
        if !self.env.is_recording || ident.name.is_blank() {
            return Target::Open;
        }
        let target = Target::Local(self.next_local);
        self.next_local += 1;
        self.define(ident, target, kind, ty);
        target
    }

    pub(crate) fn declare_local(&mut self, ident: Ident, kind: SymbolKind, ty: Ty) {
        let target = self.define_local(ident, kind, Some(ty));
        let entity = Entity::Value { target, ty };
        self.env.scope.declare(ident.name, entity);
    }

    // Types

    pub(crate) fn form(&self, ty: Ty) -> Form {
        self.types.form(ty)
    }

    pub(crate) fn make_own(&mut self, form: Form, is_own: bool) -> Ty {
        let count = self.types.len();
        let ty = self.types.add(form, is_own);
        if self.types.len() > count {
            let _ = self.spend(TYPE_WORK);
        }
        ty
    }

    pub(crate) fn make(&mut self, form: Form) -> Ty {
        let is_own = matches!(
            form,
            Form::Local(..) | Form::Param(..) | Form::Struct(..) | Form::Interface(..)
        );
        self.make_own(form, is_own)
    }

    pub(crate) fn list(&mut self, types: &[Ty]) -> Tys {
        let _ = self.spend(1 + types.len() / 4);
        self.types.add_list(types)
    }

    pub(crate) fn replace(&mut self, ty: Ty, from: Tys, to: Tys) -> Ty {
        if from == to || !self.types.has_params(ty) {
            return ty;
        }
        let list = self.list(&[ty]);
        let new = self.replace_all(list, from, to);
        self.types.list(new)[0]
    }

    pub(crate) fn replace_all(&mut self, list: Tys, from: Tys, to: Tys) -> Tys {
        if from == to {
            return list;
        }
        let count = self.types.len();
        let types = self.types.list(list).iter();
        let size = types.map(|ty| self.types.size(*ty)).sum::<usize>();
        // Each substitution scans the parameter list.
        let params = self.types.list(from).len();
        if !self.spend(2 + size * (1 + params / 8) / 4) {
            return list;
        }
        let new = self.types.replace_all(list, from, to);
        let _ = self.spend((self.types.len() - count) * TYPE_WORK);
        new
    }

    /// Switches to a declaration's scope without recording links in the requesting file.
    fn in_decl<T>(
        &mut self,
        declared: Declared<'a>,
        fallback: T,
        run: impl FnOnce(&mut Self) -> T,
    ) -> T {
        self.nested(fallback, |this| {
            let env = Env {
                file: declared.file,
                package: declared.package,
                decl: Some(declared.key),
                literals: declared.literals,
                params: Tys::NONE,
                scope: Scope::default(),
                is_recording: false,
            };
            let around = std::mem::replace(&mut this.env, env);
            this.bind_type_params(&declared.decl.data);
            let value = run(this);
            this.env = around;
            value
        })
    }

    /// Method receivers can rename the enclosing type's parameters.
    pub(crate) fn bind_type_params(&mut self, data: &'a DeclData) {
        let own = match data {
            DeclData::Function {
                receiver: Some(receiver),
                ..
            } => receiver.params.len(),
            _ => 0,
        };
        let number = own + count(data.type_params());
        if number == 0 || !self.spend(NAME_WORK * number) {
            return;
        }
        let mut all = Vec::new();
        let mut names = SmallVec::<[(Ident, Ty); 4]>::new();
        if let DeclData::Function {
            receiver: Some(receiver),
            ..
        } = data
            && !receiver.params.is_empty()
        {
            let owner = match self.in_package(self.env.package, receiver.base.ident.name) {
                Some(Picked::One(found)) => self.owner_of(found),
                _ => None,
            };
            let types = owner.map_or(Tys::NONE, |owner| self.owner(owner).params);
            for (number, name) in receiver.params.iter().enumerate() {
                let ty = self.types.list(types).get(number).copied();
                names.push((*name, ty.unwrap_or(Ty::UNKNOWN)));
            }
        }
        let params = data.type_params();
        if !params.is_empty() {
            let owner = self.env.decl.and_then(|key| self.owner_of_key(key));
            let types = owner.map_or(Tys::NONE, |owner| self.owner(owner).params);
            for (number, (name, _)) in each(params).enumerate() {
                let ty = self.types.list(types).get(number).copied();
                names.push((name, ty.unwrap_or(Ty::UNKNOWN)));
            }
        }

        for (name, ty) in names {
            let target = self.define_local(name, SymbolKind::TypeParameter, None);
            let entity = Entity::Type {
                target,
                ty,
                generic: None,
            };
            self.env.scope.declare(name.name, entity);
            all.push(ty);
        }
        self.env.params = self.list(&all);
    }

    pub(crate) fn owner(&self, owner: Owner) -> &OwnerInfo<'a> {
        &self.owners[owner.0 as usize]
    }

    pub(crate) fn owner_of(&mut self, found: Found) -> Option<Owner> {
        found.is_generic.then(|| self.owner_of_key(found.key))?
    }

    fn owner_of_key(&mut self, key: Key) -> Option<Owner> {
        if let Some(owner) = self.owner_of.get(&key) {
            return *owner;
        }
        let declared = self.declared(key)?;
        let params = declared.decl.data.type_params();
        let owner = match count(params) {
            count @ 1..=MAX_TYPE_PARAMS => {
                let exprs = each(params).map(|(_, ty)| ty).collect();
                Some(self.add_owner(count, Some((declared, exprs))))
            }
            _ => None,
        };
        self.owner_of.insert(key, owner);
        owner
    }

    pub(crate) fn params_of(&mut self, key: Key) -> Tys {
        let owner = self.owner_of_key(key);
        owner.map_or(Tys::NONE, |owner| self.owner(owner).params)
    }

    fn add_owner(&mut self, count: usize, source: Option<(Declared<'a>, Vec<&'a Expr>)>) -> Owner {
        let owner = Owner(self.owners.len() as u32);
        let params = (0..count as u32).map(|number| self.make(Form::Param(owner, number)));
        let params = params.collect::<Vec<_>>();
        let params = self.list(&params);
        self.owners.push(OwnerInfo {
            params,
            constraints: vec![None; count],
            source,
        });
        owner
    }

    /// Local type parameters enter scope before their constraints resolve.
    pub(crate) fn add_local_owner(&mut self, count: usize) -> Owner {
        self.add_owner(count, None)
    }

    pub(crate) fn constraints(&mut self, owner: Owner, params: &'a [Params]) {
        let mut number = 0;
        for group in params {
            let ty = self.constraint_type(&group.ty);
            for _ in &group.names {
                self.owners[owner.0 as usize].constraints[number] = Some(ty);
                number += 1;
            }
        }
    }

    pub(crate) fn constraint(&mut self, owner: Owner, number: u32) -> Ty {
        let info = &self.owners[owner.0 as usize];
        let at = number as usize;
        if let Some(Some(ty)) = info.constraints.get(at) {
            return *ty;
        }
        let source = info.source.as_ref();
        let source = source.and_then(|(declared, exprs)| Some((*declared, *exprs.get(at)?)));
        let Some((declared, expr)) = source else {
            return Ty::UNKNOWN;
        };
        let ty = self.in_decl(declared, Ty::UNKNOWN, |this| this.constraint_type(expr));
        self.owners[owner.0 as usize].constraints[at] = Some(ty);
        ty
    }

    /// A bare type term or union denotes an implicit single-element interface.
    pub(crate) fn constraint_type(&mut self, expr: &'a Expr) -> Ty {
        let inner = expr.inner();
        let is_union = matches!(inner.first, First::Unary { .. })
            || matches!(inner.after.last(), Some(After::Binary { .. }));
        if !is_union {
            let ty = self.ty(expr);
            let is_foreign = matches!(self.form(ty), Form::Foreign(..));
            if is_foreign || ty.is_vague() || self.is_interface(ty) {
                return ty;
            }
            return self.add_interface(Vec::new(), vec![Element::from_slice(&[(false, ty)])]);
        }
        let element = self.union(inner);
        self.add_interface(Vec::new(), vec![element])
    }

    fn union(&mut self, expr: &'a Expr) -> Element {
        let is_part = |after: &&After| !matches!(after, After::Binary { .. });
        let count = expr.after.iter().take_while(is_part).count();
        let mut element = Element::new();
        // The first type is the expression prefix before the first union operator.
        let first = match &expr.first {
            First::Unary {
                operator: Unary::Tilde,
                inner,
            } if count == 0 => (true, self.ty(inner)),
            _ => {
                let value = self.part(expr, count);
                (false, self.as_type(value))
            }
        };
        element.push(first);
        for after in &expr.after[count..] {
            let After::Binary { right, .. } = after else {
                continue;
            };
            element.push(match (&right.first, &right.after[..]) {
                (
                    First::Unary {
                        operator: Unary::Tilde,
                        inner,
                    },
                    [],
                ) => (true, self.ty(inner)),
                _ => (false, self.ty(right)),
            });
        }
        let _ = self.spend(element.len());
        element
    }

    // Struct and interface types

    pub(crate) fn struct_info(&self, number: u32) -> &StructInfo<'a> {
        &self.structs[number as usize]
    }

    pub(crate) fn interface_info(&self, number: u32) -> &InterfaceInfo<'a> {
        &self.interfaces[number as usize]
    }

    /// Locates previously indexed literal members by declaration and ordinal.
    fn known_literal(&self, literal: Option<u32>) -> (Option<(Key, u32)>, Option<&'a Members>) {
        let members = literal.and_then(|number| self.env.literals.get(number as usize));
        let place = self.env.decl.zip(literal);
        (place.filter(|_| !self.env.is_recording), members)
    }

    pub(crate) fn struct_type(&mut self, ty: &'a Struct) -> Ty {
        let params = self.env.params;
        let (place, members) = self.known_literal(ty.literal);
        if let Some(number) = place.and_then(|place| self.literals.get(&place)) {
            return self.make(Form::Struct(*number, params));
        }
        let count = ty.fields.iter().map(|fields| fields.names.len()).sum();
        if !self.spend(count) {
            return Ty::UNKNOWN;
        }
        let mut keys = members.map(|members| members.keys.iter());
        let mut infos = Vec::with_capacity(count);
        for fields in &ty.fields {
            // Defer field types from other files until lookup.
            let own = self.env.is_recording.then(|| self.ty(&fields.ty));
            for name in &fields.names {
                let key = keys
                    .as_mut()
                    .and_then(|keys| keys.next().copied().flatten());
                let kind = SymbolKind::Field;
                let target = match key {
                    Some(key) => {
                        self.define(name.ident, Target::Key(key), kind, own);
                        Target::Key(key)
                    }
                    None if members.is_some() || ty.literal.is_some() => Target::Open,
                    None => {
                        self.local_members.insert(name.ident.name);
                        self.define_local(name.ident, kind, own)
                    }
                };
                infos.push(FieldInfo {
                    name: name.ident.name,
                    is_embedded: fields.is_embedded,
                    has_tag: fields.has_tag,
                    target,
                    ty: own,
                    expr: &fields.ty,
                });
            }
        }
        let number = self.structs.len() as u32;
        let mut by_name = (0..infos.len() as u32).collect::<Vec<_>>();
        by_name.sort_unstable_by_key(|number| (infos[*number as usize].name, *number));
        let embedded = infos
            .iter()
            .enumerate()
            .filter(|(_, field)| field.is_embedded);
        self.structs.push(StructInfo {
            by_name,
            is_whole: ty.is_whole,
            embedded: embedded.map(|(number, _)| number).collect(),
            fields: infos,
            params,
            package: self.env.package,
            source: self.source(),
        });
        if let Some(place) = place {
            self.literals.insert(place, number);
        }
        self.make(Form::Struct(number, params))
    }

    fn source(&self) -> Option<Declared<'a>> {
        match self.env.is_recording {
            true => None,
            false => self.declared(self.env.decl?),
        }
    }

    pub(crate) fn field_type(&mut self, number: u32, at: usize, args: Tys) -> Ty {
        let info = &self.structs[number as usize];
        let (field, params) = (info.fields[at], info.params);
        let ty = match (field.ty, info.source) {
            (Some(ty), _) => ty,
            (None, Some(declared)) => {
                let ty = self.in_decl(declared, Ty::UNKNOWN, |this| this.ty(field.expr));
                self.structs[number as usize].fields[at].ty = Some(ty);
                ty
            }
            (None, None) => Ty::UNKNOWN,
        };
        self.replace(ty, params, args)
    }

    pub(crate) fn interface_type(&mut self, ty: &'a Interface) -> Ty {
        let params = self.env.params;
        if ty.methods.is_empty() && ty.elements.is_empty() && ty.is_whole {
            return Ty::ANY;
        }
        let (place, members) = self.known_literal(ty.literal);
        if let Some(number) = place.and_then(|place| self.literals.get(&place)) {
            return self.make(Form::Interface(*number, params));
        }
        if !self.spend(ty.methods.len() + ty.elements.len()) {
            return Ty::UNKNOWN;
        }
        let is_recording = self.env.is_recording;
        let mut keys = members.map(|members| members.keys.iter());
        let methods = ty.methods.iter().map(|method| {
            let own = is_recording.then(|| self.signature(&method.signature, false));
            let key = keys
                .as_mut()
                .and_then(|keys| keys.next().copied().flatten());
            let (name, kind) = (method.name.ident, SymbolKind::Method);
            let target = match key {
                Some(key) => {
                    self.define(name, Target::Key(key), kind, None);
                    Target::Key(key)
                }
                None if members.is_some() || ty.literal.is_some() => Target::Open,
                None => {
                    self.local_members.insert(name.name);
                    self.define_local(name, kind, None)
                }
            };
            MethodInfo {
                name: name.name,
                target,
                ty: own,
                signature: &method.signature,
            }
        });
        let methods = methods.collect();
        let elements = is_recording.then(|| {
            let elements = ty.elements.iter().map(|element| self.union(element));
            elements.collect::<Rc<[_]>>()
        });
        let number = self.interfaces.len() as u32;
        self.interfaces.push(InterfaceInfo {
            methods,
            params,
            elements,
            is_whole: ty.is_whole,
            element_exprs: &ty.elements,
            package: self.env.package,
            source: self.source(),
        });
        if let Some(place) = place {
            self.literals.insert(place, number);
        }
        self.make(Form::Interface(number, params))
    }

    fn add_interface(&mut self, methods: Vec<MethodInfo<'a>>, elements: Vec<Element>) -> Ty {
        let params = self.env.params;
        self.interfaces.push(InterfaceInfo {
            methods,
            params,
            elements: Some(elements.into()),
            is_whole: true,
            element_exprs: &[],
            package: self.env.package,
            source: None,
        });
        let number = self.interfaces.len() as u32 - 1;
        self.make(Form::Interface(number, params))
    }

    pub(crate) fn interface_method_type(&mut self, number: u32, at: usize, args: Tys) -> Ty {
        let info = &self.interfaces[number as usize];
        let (method, params) = (info.methods[at], info.params);
        let ty = match (method.ty, info.source) {
            (Some(ty), _) => ty,
            (None, Some(declared)) => {
                let ty = self.in_decl(declared, Ty::UNKNOWN, |this| {
                    this.signature(method.signature, false)
                });
                self.interfaces[number as usize].methods[at].ty = Some(ty);
                ty
            }
            (None, None) => Ty::UNKNOWN,
        };
        self.replace(ty, params, args)
    }

    /// Embedded interfaces and type terms before parameter substitution.
    pub(crate) fn unions(&mut self, number: u32) -> Rc<[Element]> {
        let info = &mut self.interfaces[number as usize];
        if let Some(elements) = &info.elements {
            return elements.clone();
        }
        // Invalid interfaces may embed themselves.
        info.elements = Some([Element::from_slice(&[(false, Ty::UNKNOWN)])].into());
        let (exprs, source) = (info.element_exprs, info.source);
        let unknown = Rc::from([Element::from_slice(&[(false, Ty::UNKNOWN)])]);
        let elements = match source {
            Some(_) if exprs.is_empty() => Rc::from([]),
            Some(declared) => self.in_decl(declared, unknown, |this| {
                exprs.iter().map(|expr| this.union(expr)).collect()
            }),
            None => unknown,
        };
        self.interfaces[number as usize].elements = Some(elements.clone());
        elements
    }

    /// `declares` makes parameter and result names visible to the function body.
    pub(crate) fn signature(&mut self, signature: &'a Signature, declares: bool) -> Ty {
        let mut names = SmallVec::<[(Ident, Ty); 4]>::new();
        let mut list = |this: &mut Self, params: &'a [Params], is_variadic: bool| {
            let mut types = SmallVec::<[Ty; 6]>::new();
            for (number, group) in params.iter().enumerate() {
                let mut ty = this.ty(&group.ty);
                if is_variadic && number + 1 == params.len() {
                    ty = this.make(Form::Slice(ty));
                }
                if !this.spend(group.names.len()) {
                    break;
                }
                for name in &group.names {
                    types.push(ty);
                    if this.env.is_recording && !name.name.is_blank() {
                        names.push((*name, ty));
                    }
                }
            }
            this.list(&types)
        };
        let params = list(self, &signature.params, signature.is_variadic);
        let results = list(self, &signature.results, false);
        for (name, ty) in names {
            match declares {
                true => self.declare_local(name, SymbolKind::Parameter, ty),
                false => _ = self.define_local(name, SymbolKind::Parameter, Some(ty)),
            }
        }
        self.make(Form::Function {
            params,
            results,
            is_variadic: signature.is_variadic,
        })
    }

    // Declarations

    pub(crate) fn found_value(&mut self, found: Found) -> Value {
        let generic = self.owner_of(found);
        Value {
            kind: match found.kind.is_type() {
                true => ValueKind::Type,
                false => ValueKind::Value,
            },
            ty: self.type_of(found),
            generic,
            given: Tys::NONE,
        }
    }

    pub(crate) fn type_of(&mut self, found: Found) -> Ty {
        let Found { key, kind, .. } = found;
        match self.known.get(&key) {
            Some(Known::Done(ty)) => return *ty,
            // Recursive dependency on a type still being resolved.
            Some(Known::Asked) => return Ty::UNKNOWN,
            None => {}
        }
        self.known.insert(key, Known::Asked);
        let ty = match kind {
            Kind::Struct | Kind::Interface | Kind::Type => {
                let owner = self.owner_of(found);
                let params = owner.map_or(Tys::NONE, |owner| self.owner(owner).params);
                self.make_own(Form::Named(key, params), !found.is_std)
            }
            _ => self.declared_type(key),
        };
        self.known.insert(key, Known::Done(ty));
        ty
    }

    fn declared_type(&mut self, key: Key) -> Ty {
        let Some(declared) = self.declared(key) else {
            return Ty::UNKNOWN;
        };
        let at = declared.at as usize;
        let count = declared.decl.names.len();
        self.in_decl(declared, Ty::UNKNOWN, |this| match &declared.decl.data {
            DeclData::Type { ty, .. } => this.ty(ty),
            DeclData::Function { signature, .. } => this.signature(signature, false),
            DeclData::Var { ty: Some(ty), .. } | DeclData::Const { ty: Some(ty), .. } => {
                this.ty(ty)
            }
            DeclData::Var { ty: None, values } => this.value_type(values, at, count).of_variable(),
            DeclData::Const { values, .. } => match values.get(at) {
                Some(value) => this.const_type(value),
                None => Ty::UNKNOWN,
            },
        })
    }

    /// Repeated constant declarations share an initializer and its cached type.
    pub(crate) fn const_type(&mut self, value: &'a Expr) -> Ty {
        if let Some(ty) = self.const_types.get(&std::ptr::from_ref(value)) {
            return *ty;
        }
        let ty = self.value(value);
        self.const_types.insert(value, ty);
        ty
    }

    fn value_type(&mut self, values: &'a [Expr], at: usize, count: usize) -> Ty {
        if let ([value], 2..) = (values, count) {
            let types = self.several(value, count);
            return types.get(at).copied().unwrap_or(Ty::UNKNOWN);
        }
        match values.get(at) {
            Some(value) => self.value(value),
            None => Ty::UNKNOWN,
        }
    }

    pub(crate) fn right_side(&mut self, key: Key) -> Ty {
        match self.right_sides.get(&key) {
            Some(Known::Done(ty)) => return *ty,
            Some(Known::Asked) => return Ty::UNKNOWN,
            None => {}
        }
        self.right_sides.insert(key, Known::Asked);
        let ty = self.declared_type(key);
        self.right_sides.insert(key, Known::Done(ty));
        ty
    }

    /// Evaluates integer constants for array lengths, including `iota`.
    pub(crate) fn number(&mut self, expr: &'a Expr, iota: Option<u32>) -> Option<u64> {
        use crate::ast::Binary;
        self.nested(None, |this| {
            let mut after = &expr.after[..];
            let mut value = match &expr.first {
                First::Int(u64::MAX) => return None,
                First::Int(value) => *value,
                First::Paren(inner) => this.number(inner, iota)?,
                First::Ident(ident) => {
                    if this.env.scope.get(ident.name).is_some() {
                        return None;
                    }
                    if let Some(After::Selector(name)) = after.first() {
                        after = &after[1..];
                        match this.import(ident.name)? {
                            Import::Known(Imported::Package(package)) => {
                                this.const_number(package, name.name)?
                            }
                            _ => return None,
                        }
                    } else {
                        match this.const_number(this.env.package, ident.name) {
                            None if ident.name.word() == Word::Iota => u64::from(iota?),
                            value => value?,
                        }
                    }
                }
                _ => return None,
            };
            for step in after {
                let After::Binary { operator, right } = step else {
                    return None;
                };
                let right = this.number(right, iota)?;
                value = match operator {
                    Binary::Add => value.checked_add(right)?,
                    Binary::Subtract => value.checked_sub(right)?,
                    Binary::Multiply => value.checked_mul(right)?,
                    Binary::Shift | Binary::Compare | Binary::Logic => return None,
                    Binary::Union | Binary::Other => return None,
                };
            }
            Some(value)
        })
    }

    fn const_number(&mut self, package: Package, name: Name) -> Option<u64> {
        let Some(Picked::One(found)) = self.in_package(package, name) else {
            return None;
        };
        let declared = self.declared(found.key)?;
        let DeclData::Const { values, .. } = &declared.decl.data else {
            return None;
        };
        let value = values.get(declared.at as usize)?;
        self.in_decl(declared, None, |this| {
            this.number(value, Some(declared.iota))
        })
    }

    // Names

    /// Only a selector base can resolve to an imported package.
    pub(crate) fn name(&mut self, ident: Ident, is_base: bool) -> Value {
        let name = ident.name;
        if name.is_blank() || !self.spend(1) {
            return Value::UNKNOWN;
        }
        match self.env.scope.get(name) {
            Some(Entity::Value { target, ty }) => {
                self.link(ident, target);
                return Value::of(ty);
            }
            Some(Entity::Type {
                target,
                ty,
                generic,
            }) => {
                self.link(ident, target);
                return Value {
                    generic,
                    ..Value::of_type(ty)
                };
            }
            Some(Entity::Unclear) => {
                self.link(ident, Target::Open);
                return Value::UNKNOWN;
            }
            None => {}
        }
        let import = is_base.then(|| self.import(name)).flatten();
        if let Some(Import::Known(imported)) = import {
            return self.package(ident, imported);
        }
        let in_package = self.in_package(self.env.package, name);
        if let Some(picked @ (Picked::One(_) | Picked::Unclear)) = in_package {
            return self.picked(ident, picked);
        }
        let mut is_elsewhere = in_package.is_some();
        let mut other = Ty::UNKNOWN;
        let mut in_dots = None;
        let file = self.env.file;
        if name.is_exported()
            && self.spend(KEPT)
            && let Some(Answer::Dots(dots)) = self.ask(Question::Dots { file, name })
        {
            for package in [dots.packages.0, dots.packages.1].into_iter().flatten() {
                match self.in_package(package, name) {
                    Some(picked @ (Picked::One(_) | Picked::Unclear)) => {
                        let is_first = in_dots.is_none_or(|other| other == picked);
                        in_dots = Some(if is_first { picked } else { Picked::Unclear });
                    }
                    found => is_elsewhere |= found.is_some(),
                }
            }
            if dots.has_more {
                in_dots = Some(Picked::Unclear);
            }
            if dots.has_unknown {
                // A missing dot import may still refer to project code.
                is_elsewhere |= dots.has_missing;
                other = Ty::OUTSIDE;
            }
        }
        if let Some(mut picked) = in_dots {
            // Unread package declarations can shadow dot imports.
            if in_package == Some(Picked::Unread) {
                picked = Picked::Unclear;
            }
            return self.picked(ident, picked);
        }
        if let Some(ty) = Ty::predeclared(name) {
            self.link(ident, Target::Outside);
            return Value::of_type(ty);
        }
        if name.is_predeclared() {
            self.link(ident, Target::Outside);
            return match name.word() {
                Word::True | Word::False => Value::of(Ty::UNTYPED_BOOL),
                Word::Iota => Value::of(Ty::UNTYPED_INT),
                Word::Nil => Value::of(Ty::NIL),
                word => Value::of_kind(ValueKind::Builtin(word), Ty::UNKNOWN),
            };
        }
        if let Some(Import::Likely(imported)) = import
            && (!is_elsewhere || imported == Imported::Unclear)
        {
            return self.package(ident, imported);
        }
        if is_elsewhere {
            self.link(ident, Target::Open);
            return Value::UNKNOWN;
        }
        self.link(ident, Target::Outside);
        Value::of(other)
    }

    fn package(&mut self, ident: Ident, imported: Imported) -> Value {
        self.link(ident, imported.target());
        Value::of_kind(ValueKind::Package(imported), Ty::UNKNOWN)
    }

    fn picked(&mut self, ident: Ident, picked: Picked) -> Value {
        let Picked::One(found) = picked else {
            self.link(ident, Target::Open);
            return Value::UNKNOWN;
        };
        let target = match found.is_std {
            true => Target::Std(found.key),
            false => Target::Key(found.key),
        };
        self.link(ident, target);
        self.found_value(found)
    }

    pub(crate) fn name_in(&mut self, imported: Imported, ident: Ident) -> Value {
        let name = ident.name;
        let (path, is_own) = match imported {
            Imported::Outside(path) => (path, false),
            Imported::Missing(path) => (path, true),
            Imported::Unnamed { is_own } => {
                self.link(ident, Target::Outside);
                return Value::of(if is_own { Ty::UNKNOWN } else { Ty::OUTSIDE });
            }
            Imported::Unclear => {
                self.link(ident, Target::Open);
                return Value::UNKNOWN;
            }
            Imported::Package(package) => {
                let found = name.is_exported().then(|| self.in_package(package, name));
                return match found.flatten() {
                    Some(picked @ (Picked::One(_) | Picked::Unclear)) => self.picked(ident, picked),
                    None if package.is_std => {
                        self.link(ident, Target::Outside);
                        Value::of(Ty::OUTSIDE)
                    }
                    // A missing package member may be generated or misspelled.
                    None => {
                        self.link(ident, Target::Outside);
                        Value::UNKNOWN
                    }
                    Some(Picked::Elsewhere | Picked::Unread) => {
                        self.link(ident, Target::Open);
                        Value::UNKNOWN
                    }
                };
            }
        };
        self.link(ident, Target::InForeign(path));
        let ty = self.make_own(Form::Foreign(path, name, Tys::NONE), is_own);
        Value::of_kind(ValueKind::Foreign, ty)
    }
}
