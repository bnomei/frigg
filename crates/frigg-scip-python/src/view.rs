//! Dependency tracking for Python inference and resolution. Inference rounds record
//! slot reads; file resolution records cross-file queries. Scope hashes cover the name,
//! enclosing scope, kind and standard library origin. Other facts need separate queries.

use std::cell::{Cell, RefCell};

use frigg_scip::{Budget, Out, Written, stored};
use rayon::iter::Either;
use rustc_hash::FxHashMap;

use crate::Python;
use crate::code::{Flags, Parameter, ParameterKind, ScopeKind, VariableKind};
use crate::modules::Resolved;
use crate::names::Name;
use crate::project::{Binding, ClassInfo, Exported, Project, Values};
use crate::types::{Atom, Form, List, ModuleId, ScopeId, Ty, VariableId};

/// Per-round unit budget scales with instruction count.
const MIN_STEPS: u64 = 50_000;
const STEPS_PER_OP: u64 = 50;

/// File resolution charges both this source-size allowance and the shared SCIP budget.
const MIN_FILE_STEPS: u64 = 300_000;
const FILE_STEPS_PER_BYTE: u64 = 5;

const MAX_DEPTH: u32 = 400;

stored! {
    /// Cross-file dependency keyed by stable module and scope hashes.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Question {
        /// File identity and resolved import targets.
        File(Name),
        /// Inferred binding by file-local variable number within a scope.
        Variable { scope: u64, number: u32 },
        /// Definition-time capture indexed within the requesting scope.
        Early { scope: u64, number: u32 },
        /// Module attribute, including re-exports.
        Export { module: u64, name: Name },
        /// Binding introduced into the module by star imports alone.
        Starred { module: u64, name: Name },
        /// Binding exported by `from module import *`.
        PassedOn { module: u64, name: Name },
        /// Attribute lookup, optionally restricted to bases.
        Member { class: u64, name: Name, skips_own: bool },
        /// Subclass bindings of the named attribute.
        Below { class: u64, name: Name },
        Class(u64),
        Function(u64),
        /// Function type after decoration.
        Decorated(u64),
        /// Possible attribute write during a function or constructor call.
        Changes { scope: u64, name: Name },
        /// Candidate project declaration, including parameters for keyword arguments.
        Declared { name: Name, is_keyword: bool },
        Package(Name),
    }
}

/// Attribute resolved through a class hierarchy.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Member {
    pub binding: Binding,
    /// Instance writes that can shadow a class value.
    pub in_object: Ty,
    pub variable: VariableId,
    /// Type arguments of the defining class.
    pub arguments: List,
    /// Bound by methods only, not by the class body.
    pub is_own: bool,
    pub is_assigned: bool,
    pub is_declared: bool,
    pub can_be_absent: bool,
}

/// Call-site parameter metadata and inferred type.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParameterInfo {
    pub parameter: Parameter,
    pub name: Name,
    pub ty: Ty,
}

#[derive(Clone, Copy)]
pub(crate) enum Content<'p> {
    File(ModuleId),
    Binding(Binding),
    Export(Exported),
    Member(Member),
    Class(&'p ClassInfo),
    Function(ScopeId),
    Type(Ty),
    Declared,
}

/// Project data used to validate a recorded [`Question`].
#[derive(Clone, Copy)]
pub struct Answer<'p> {
    pub(crate) project: &'p Project,
    pub(crate) content: Content<'p>,
}

/// Persist stable type and definition hashes instead of run-local IDs.
impl Written for Answer<'_> {
    fn write(&self, out: &mut Out) {
        let Self { project, content } = *self;
        let types = &project.types;
        let binding = |binding: Binding, out: &mut Out| {
            let Binding { ty, sources } = binding;
            types.hash(ty).write(out);
            types.sources_hash(sources).write(out);
        };
        match content {
            Content::File(module) => {
                let file = &project.files[module.0 as usize];
                types.module_hash(module).write(out);
                file.is_known.write(out);
                project.values.cut.contains(&module).write(out);
                for resolved in file.imports.iter().flatten() {
                    let found = match resolved {
                        Resolved::Module(module) => Some(types.module_hash(*module)),
                        Resolved::Outside => Some(0),
                        Resolved::Missing => None,
                    };
                    found.write(out);
                }
            }
            Content::Binding(found) => binding(found, out),
            Content::Export(found) => match found {
                Exported::Found(found) => {
                    0u8.write(out);
                    binding(found, out);
                }
                Exported::Outside => 1u8.write(out),
                Exported::Open => 2u8.write(out),
                Exported::Nothing => 3u8.write(out),
                Exported::Maybe(found) => {
                    4u8.write(out);
                    binding(found, out);
                }
            },
            Content::Member(member) => {
                let Member {
                    binding: found,
                    in_object,
                    variable,
                    arguments,
                    is_own,
                    is_assigned,
                    is_declared,
                    can_be_absent,
                } = member;
                binding(found, out);
                types.hash(in_object).write(out);
                types.scope_hash(variable.scope).write(out);
                types.variable_hash(variable).write(out);
                types.list_hash(arguments).write(out);
                (is_own, is_assigned, is_declared).write(out);
                can_be_absent.write(out);
            }
            Content::Class(info) => {
                let ClassInfo {
                    order,
                    parameters,
                    metaclass,
                    gap,
                    is_magic,
                    is_enum,
                    is_protocol,
                } = info;
                order.len().write(out);
                for (class, arguments) in order {
                    types.scope_hash(*class).write(out);
                    types.list_hash(*arguments).write(out);
                }
                for variable in parameters {
                    types.variable_hash(*variable).write(out);
                }
                metaclass.map(|class| types.scope_hash(class)).write(out);
                let gap = gap.map(|gap| (gap.place, types.scope_hash(gap.class)));
                gap.write(out);
                (*is_magic, *is_enum, *is_protocol).write(out);
            }
            Content::Function(function) => {
                let view = View::for_answer(project);
                let Flags { bits } = view.flags(function);
                bits.write(out);
                types.hash(view.result(function)).write(out);
                for info in view.parameters(function) {
                    let ParameterInfo {
                        parameter,
                        name,
                        ty,
                    } = info;
                    parameter.write(out);
                    name.write(out);
                    types.hash(ty).write(out);
                }
            }
            Content::Type(ty) => types.hash(ty).write(out),
            Content::Declared => {}
        }
    }
}

/// File queries and shared budget independent of the run lifetime.
pub(crate) trait Ask<'p> {
    fn ask(&self, question: Question) -> Option<Answer<'p>>;
    fn budget(&self) -> &Budget;
}

impl<'p, 'q: 'p> Ask<'p> for frigg_scip::View<'q, Python> {
    fn ask(&self, question: Question) -> Option<Answer<'p>> {
        Self::ask(self, question)
    }

    fn budget(&self) -> &Budget {
        Self::budget(self)
    }
}

/// Per-unit accounting keeps parallel evaluations independent.
struct Round {
    reads: RefCell<Vec<u32>>,
    depth: Cell<u32>,
}

enum Mode<'p> {
    Round(Round),
    File(&'p dyn Ask<'p>),
    /// Serialize an answer without recording further dependencies.
    Answer,
}

pub(crate) struct View<'p> {
    pub project: &'p Project,
    values: &'p Values,
    mode: Mode<'p>,
    steps: Cell<u64>,
    limit: u64,
    /// Lambda signatures inferred from call sites.
    lambdas: RefCell<FxHashMap<ScopeId, List>>,
}

impl<'p> View<'p> {
    /// `length` counts instructions in the unit.
    pub(crate) fn for_round(project: &'p Project, values: &'p Values, length: u64) -> Self {
        Self {
            project,
            values,
            mode: Mode::Round(Round {
                reads: RefCell::default(),
                depth: Cell::new(0),
            }),
            steps: Cell::new(0),
            limit: MIN_STEPS + STEPS_PER_OP * length,
            lambdas: RefCell::default(),
        }
    }

    /// `length` is the source size in bytes.
    pub(crate) fn for_file(project: &'p Project, ask: &'p dyn Ask<'p>, length: usize) -> Self {
        Self {
            project,
            values: &project.values,
            mode: Mode::File(ask),
            steps: Cell::new(0),
            limit: MIN_FILE_STEPS + FILE_STEPS_PER_BYTE * length as u64,
            lambdas: RefCell::default(),
        }
    }

    fn for_answer(project: &'p Project) -> Self {
        Self {
            project,
            values: &project.values,
            mode: Mode::Answer,
            steps: Cell::new(0),
            limit: u64::MAX,
            lambdas: RefCell::default(),
        }
    }

    pub(crate) fn spend(&self, steps: usize) -> bool {
        let all = self.steps.get().saturating_add(steps as u64);
        self.steps.set(all);
        match &self.mode {
            // Exceeding the local limit invalidates resolution for the whole file.
            Mode::File(file) if all > self.limit => file.budget().spend(usize::MAX),
            Mode::File(file) => file.budget().spend(steps),
            _ => all <= self.limit,
        }
    }

    /// Return `None` on depth or work exhaustion.
    pub(crate) fn deeper<T>(&self, inner: impl FnOnce() -> T) -> Option<T> {
        match &self.mode {
            Mode::Round(round) => {
                let depth = round.depth.get();
                if depth == MAX_DEPTH || !self.spend(1) {
                    return None;
                }
                round.depth.set(depth + 1);
                let result = inner();
                round.depth.set(depth);
                Some(result)
            }
            Mode::File(file) => match self.spend(1) {
                true => file.budget().deeper(inner),
                false => None,
            },
            Mode::Answer => Some(inner()),
        }
    }

    /// Drain distinct slot reads and report step count and budget exhaustion.
    pub(crate) fn take_reads(&self) -> (Vec<u32>, u64, bool) {
        let Mode::Round(round) = &self.mode else {
            return (Vec::new(), 0, false);
        };
        let mut reads = round.reads.take();
        reads.sort_unstable();
        reads.dedup();
        reads.shrink_to_fit();
        let steps = self.steps.get();
        (reads, steps, steps > self.limit)
    }

    pub(crate) fn is_resolving(&self) -> bool {
        matches!(self.mode, Mode::File(_))
    }

    /// Lambda signature with result first, then argument types.
    pub(crate) fn tell_lambda(&self, lambda: ScopeId, callable: List) {
        self.lambdas.borrow_mut().insert(lambda, callable);
    }

    /// File resolution records misses too: adding a definition can change a fallback
    /// even when the file that used it has not changed.
    fn ask(&self, question: impl FnOnce() -> Question) -> bool {
        match &self.mode {
            Mode::File(file) => file.ask(question()).is_some(),
            _ => true,
        }
    }

    /// Bundled stubs are fixed, so only project scopes need dependency records.
    fn ask_about(&self, scope: ScopeId, question: impl FnOnce(u64) -> Question) -> bool {
        self.project.is_standard(scope)
            || self.ask(|| question(self.project.types.scope_hash(scope)))
    }

    /// Charge lookups only in inference rounds. File queries already pay through `ask`.
    fn count(&self, steps: usize) {
        if matches!(self.mode, Mode::Round(_)) {
            _ = self.spend(steps);
        }
    }

    fn read(&self, slot: u32) {
        if let Mode::Round(round) = &self.mode {
            let mut reads = round.reads.borrow_mut();
            if reads.last() != Some(&slot) {
                reads.push(slot);
            }
        }
    }

    fn value(&self, slot: u32) -> Binding {
        self.read(slot);
        self.values.slots[slot as usize]
    }

    pub(crate) fn variable(&self, id: VariableId) -> Binding {
        let question = |scope| Question::Variable {
            scope,
            number: id.number,
        };
        let slot = self.project.slot(id.scope, id.number);
        match slot.filter(|_| self.ask_about(id.scope, question)) {
            Some(slot) => self.value(slot),
            None => Binding::UNKNOWN,
        }
    }

    pub(crate) fn early(&self, scope: ScopeId, number: u32) -> Binding {
        let slot = self.project.early_slot(scope, number);
        match slot.filter(|_| self.ask_about(scope, |scope| Question::Early { scope, number })) {
            Some(slot) => self.value(slot),
            None => Binding::UNKNOWN,
        }
    }

    pub(crate) fn export(&self, module: ModuleId, name: Name) -> Exported {
        if !self.project.modules.is_standard(module) {
            let is_known = self.ask(|| Question::Export {
                module: self.project.types.module_hash(module),
                name,
            });
            if !is_known {
                return Exported::Open;
            }
        }
        let read = &mut |slot| self.read(slot);
        let (found, steps) = self.project.exported(self.values, module, name, read);
        self.count(steps);
        found
    }

    pub(crate) fn passed_on(&self, module: ModuleId, name: Name) -> Exported {
        if !self.project.modules.is_standard(module) {
            let is_known = self.ask(|| Question::PassedOn {
                module: self.project.types.module_hash(module),
                name,
            });
            if !is_known {
                return Exported::Open;
            }
        }
        let read = &mut |slot| self.read(slot);
        let (found, steps) = self.project.passed_on(self.values, module, name, read);
        self.count(steps);
        found
    }

    /// Fall back to star imports and builtins for unbound globals.
    pub(crate) fn global(&self, module: ModuleId, name: Name) -> Exported {
        let file = self.project.files.get(module.0 as usize);
        let has_stars = file.is_some_and(|file| !file.code.stars.is_empty());
        let mut found = Exported::Nothing;
        if has_stars {
            if !self.project.modules.is_standard(module) {
                let is_known = self.ask(|| Question::Starred {
                    module: self.project.types.module_hash(module),
                    name,
                });
                if !is_known {
                    return Exported::Open;
                }
            }
            let read = &mut |slot| self.read(slot);
            let (starred, steps) = self.project.starred(self.values, module, name, read);
            self.count(steps);
            found = starred;
        }
        match (found, self.project.builtin(name)) {
            (Exported::Found(_) | Exported::Open, _) => found,
            // A conditional star export may shadow the builtin, but only on some paths.
            (Exported::Maybe(_), Some(_)) => Exported::Open,
            (Exported::Maybe(binding), None) => Exported::Found(binding),
            (_, Some(slot)) => Exported::Found(self.value(slot)),
            (_, None) => found,
        }
    }

    pub(crate) fn class(&self, class: ScopeId) -> Option<&'p ClassInfo> {
        let number = self.project.class_number(class)?;
        self.read(self.project.class_reading(number));
        let has_answer = self.ask_about(class, Question::Class);
        self.values.classes.get(number).filter(|_| has_answer)
    }

    pub(crate) fn member(&self, class: ScopeId, name: Name, skips_own: bool) -> Option<Member> {
        let question = |class| Question::Member {
            class,
            name,
            skips_own,
        };
        let number = self.project.class_number(class)?;
        self.read(self.project.class_reading(number));
        if !self.ask_about(class, question) {
            return None;
        }
        let read = |slot| self.read(slot);
        let (found, steps) = self
            .project
            .member(self.values, class, name, skips_own, read);
        self.count(steps);
        found
    }

    pub(crate) fn below(&self, class: ScopeId, name: Name) -> Ty {
        if !self.ask_about(class, |class| Question::Below { class, name }) {
            return Ty::NEVER;
        }
        let read = |slot| self.read(slot);
        let (ty, steps) = self.project.below(self.values, class, name, read);
        self.count(steps);
        ty
    }

    pub(crate) fn flags(&self, function: ScopeId) -> Flags {
        self.ask_about(function, Question::Function);
        self.project.scope(function).flags
    }

    /// Return type before coroutine wrapping.
    pub(crate) fn result(&self, function: ScopeId) -> Ty {
        match self.ask_about(function, Question::Function) {
            true => self.value(self.project.result_slot(function)).ty,
            false => Ty::UNKNOWN,
        }
    }

    /// Positional-only and variadic parameters cannot bind a keyword by name.
    pub(crate) fn parameter_named(&self, function: ScopeId, name: Name) -> Option<u32> {
        self.ask_about(function, Question::Function);
        let scope = self.project.scope(function);
        let names = &self.project.file(function).names;
        let mut all = scope.parameters.iter().zip(&scope.variables).zip(0..);
        let found = all.find(|((parameter, variable), _)| {
            names.get(variable.name as usize) == Some(&name)
                && matches!(
                    parameter.kind,
                    ParameterKind::Plain | ParameterKind::KeywordOnly
                )
        });
        found.map(|(_, number)| number)
    }

    pub(crate) fn parameters(&self, function: ScopeId) -> impl Iterator<Item = ParameterInfo> {
        self.ask_about(function, Question::Function);
        let scope = self.project.scope(function);
        let names = &self.project.file(function).names;
        let parameters = scope.parameters.iter().zip(&scope.variables).zip(0..);
        parameters.map(move |((parameter, variable), number)| ParameterInfo {
            parameter: *parameter,
            name: names
                .get(variable.name as usize)
                .copied()
                .unwrap_or(Name::none()),
            ty: self.parameter_type(function, *parameter, number),
        })
    }

    /// Requires a prior query for the function's parameters.
    pub(crate) fn parameter_type(
        &self,
        function: ScopeId,
        parameter: Parameter,
        number: u32,
    ) -> Ty {
        let types = &self.project.types;
        if !parameter.has_type && !parameter.has_default {
            let lambda = self.lambdas.borrow().get(&function).copied();
            let told = lambda.and_then(|all| types.parts(all).get(number as usize + 1).copied());
            let told = told.filter(|ty| *ty != Ty::NEVER);
            return told.unwrap_or_else(|| types.one(Atom::Argument(function, number)));
        }
        let given = types.one(Atom::Argument(function, number));
        let ty = match self.project.slot(function, number) {
            Some(slot) => self.value(slot).ty,
            None => Ty::UNKNOWN,
        };
        match parameter.has_type {
            true => ty,
            // A default does not constrain explicit arguments.
            false => types.join(ty, given),
        }
    }

    pub(crate) fn function_value(&self, function: ScopeId) -> Ty {
        let types = &self.project.types;
        let flags = self.flags(function);
        if flags.has(Flags::PROPERTY) || flags.has(Flags::ACCESSOR) {
            return types.one(Atom::Property(self.project.head(function)));
        }
        if flags.has(Flags::DECORATED) {
            return match self.ask_about(function, Question::Decorated) {
                true => self.value(self.project.value_slot(function)).ty,
                false => Ty::UNKNOWN,
            };
        }
        types.one(Atom::Function(function, Ty::NEVER))
    }

    pub(crate) fn definition_value(&self, scope: ScopeId) -> Ty {
        match self.project.scope(scope).kind {
            ScopeKind::Class => self.project.types.one(Atom::Class(scope, List::EMPTY)),
            _ => self.function_value(scope),
        }
    }

    pub(crate) fn declares(&self, name: Name, is_keyword: bool) -> bool {
        self.ask(|| Question::Declared { name, is_keyword })
            && self.project.declares(name, is_keyword)
    }

    /// Recognize package-prefixed extension names such as `pytest_collect_file`.
    pub(crate) fn is_about_project(&self, name: &str) -> bool {
        name.split_once('_').is_some_and(|(package, _)| {
            let package = Name::of(package);
            self.ask(|| Question::Package(package)) && self.project.modules.has_package(package)
        })
    }

    pub(crate) fn can_change(&self, scope: ScopeId, name: Name) -> bool {
        !self.project.is_standard(scope)
            && self.ask_about(scope, |scope| Question::Changes { scope, name })
            && self.project.changes.contains(scope, name)
    }

    pub(crate) fn own_type(&self, class: ScopeId, form: Form) -> Ty {
        self.project.types.one(Atom::Own(class, form))
    }
}

impl Project {
    /// Resolve an attribute in method resolution order and return the lookup cost.
    /// Instance writes bind declared attributes and properties, but can shadow plain
    /// class values. Conditional bindings leave later bases eligible.
    fn member(
        &self,
        values: &Values,
        class: ScopeId,
        name: Name,
        skips_own: bool,
        read: impl Fn(u32),
    ) -> (Option<Member>, usize) {
        let info = self.class_number(class);
        let info = info.and_then(|number| values.classes.get(number));
        let order = info.map_or(&[][..], |info| &info.order);
        let gap = info.and_then(|info| info.gap);
        let gap = gap.map_or(order.len(), |gap| gap.place as usize);
        let mut steps = 1;
        let mut first = None::<Member>;
        // Once a class binding is definite, only instance writes can override it.
        let mut is_settled = false;
        let order = order.iter().zip(0..);
        for ((owner, arguments), place) in order.skip(usize::from(skips_own)) {
            steps += 1;
            let Some(number) = self.find(*owner, name) else {
                continue;
            };
            let Some(slot) = self.slot(*owner, number) else {
                break;
            };
            read(slot);
            let variable = self.scope(*owner).variables[number as usize];
            let binding = values.slots[slot as usize];
            let (sources, can_be_absent) = self.types.present(binding.sources);
            let binding = Binding { sources, ..binding };
            if can_be_absent && binding == Binding::NOTHING {
                continue;
            }
            let member = Member {
                binding,
                in_object: Ty::NEVER,
                variable: VariableId {
                    scope: *owner,
                    number,
                },
                arguments: *arguments,
                is_own: variable.kind == VariableKind::Member,
                is_assigned: variable.is_assigned,
                is_declared: variable.is_declared,
                can_be_absent: false,
            };
            // An unknown base can shadow later class attributes but not an instance binding.
            if place >= gap && *owner != self.known.object {
                match first {
                    Some(own) if own.is_own || is_settled => break,
                    Some(_) => return (None, steps),
                    None if !member.is_own => return (None, steps),
                    None => {}
                }
            }
            let is_property = |atom: &Atom| match atom {
                Atom::Property(_) => true,
                Atom::Instance(class, _) => *class == self.known.property,
                _ => false,
            };
            let is_property = || self.types.atoms(binding.ty).iter().any(is_property);
            let Some(known) = &mut first else {
                is_settled = !can_be_absent && !member.is_own;
                let is_plain = member.is_own || member.is_assigned && !is_property();
                if !can_be_absent && (member.is_declared || !is_plain) {
                    return (Some(member), steps);
                }
                first = Some(member);
                continue;
            };
            if known.is_own && (member.is_declared || !member.is_own && is_property()) {
                // Retain the project assignment when the declaration only gives an external type.
                let in_object = match self.types.is_from_outside(binding.ty) {
                    true => known.binding.ty,
                    false => Ty::NEVER,
                };
                return (
                    Some(Member {
                        in_object,
                        ..member
                    }),
                    steps,
                );
            }
            let join = |one: &mut Ty| *one = self.types.join(*one, binding.ty);
            if is_settled {
                if member.is_own || variable.is_rebound {
                    join(&mut known.in_object);
                }
                continue;
            }
            is_settled = !can_be_absent && !member.is_own;
            // Instance writes in different classes refer to the same attribute.
            if !(known.is_own && member.is_own) {
                known.binding.sources = self.types.join_sources(known.binding.sources, sources);
            }
            match (known.is_own, member.is_own) {
                (false, true) => join(&mut known.in_object),
                (true, false) => {
                    known.in_object = std::mem::replace(&mut known.binding.ty, binding.ty);
                    known.is_own = false;
                }
                _ => join(&mut known.binding.ty),
            }
        }
        if let Some(known) = &mut first {
            known.can_be_absent = !is_settled;
        }
        (first, steps)
    }

    /// Union of subclass bindings and the lookup cost.
    fn below(
        &self,
        values: &Values,
        class: ScopeId,
        name: Name,
        read: impl Fn(u32),
    ) -> (Ty, usize) {
        let all = self.classes_with(name);
        // Scan the smaller side of the intersection. Common names can otherwise
        // charge a leaf method for thousands of unrelated classes on every pass.
        let candidates = if let Some(number) = self.class_number(class)
            && values.subclasses[number].len() < all.len()
        {
            read(self.class_reading(number));
            Either::Left(values.subclasses[number].iter())
        } else {
            Either::Right(all.iter().map(|(_, other)| other))
        };
        let mut steps = 1;
        let mut out = Ty::NEVER;
        for other in candidates {
            let Some(number) = self.class_number(*other).filter(|_| *other != class) else {
                continue;
            };
            read(self.class_reading(number));
            let order = values
                .classes
                .get(number)
                .map_or(&[][..], |info| &info.order);
            steps += 1 + order.len() / 8;
            if order.iter().any(|(base, _)| *base == class)
                && let Some(slot) = self
                    .find(*other, name)
                    .and_then(|own| self.slot(*other, own))
            {
                read(slot);
                out = self.types.join(out, values.slots[slot as usize].ty);
            }
        }
        (out, steps)
    }

    pub(crate) fn answer(&self, question: Question, budget: &Budget) -> Option<Answer<'_>> {
        let values = &self.values;
        let content = match question {
            Question::File(path) => Content::File(self.module_at(path)?),
            Question::Variable { scope, number } => {
                let slot = self.slot(self.scope_of_hash(scope)?, number)?;
                Content::Binding(values.slots[slot as usize])
            }
            Question::Early { scope, number } => {
                let slot = self.early_slot(self.scope_of_hash(scope)?, number)?;
                Content::Binding(values.slots[slot as usize])
            }
            Question::Export { module, name } => {
                let module = self.module_of_hash(module)?;
                let (found, steps) = self.exported(values, module, name, &mut |_| {});
                _ = budget.spend(steps);
                Content::Export(found)
            }
            Question::Starred { module, name } => {
                let module = self.module_of_hash(module)?;
                let (found, steps) = self.starred(values, module, name, &mut |_| {});
                _ = budget.spend(steps);
                Content::Export(found)
            }
            Question::PassedOn { module, name } => {
                let module = self.module_of_hash(module)?;
                let (found, steps) = self.passed_on(values, module, name, &mut |_| {});
                _ = budget.spend(steps);
                Content::Export(found)
            }
            Question::Member {
                class,
                name,
                skips_own,
            } => {
                let class = self.scope_of_hash(class)?;
                let (found, steps) = self.member(values, class, name, skips_own, |_| {});
                _ = budget.spend(steps);
                Content::Member(found?)
            }
            Question::Below { class, name } => {
                let class = self.scope_of_hash(class)?;
                let (ty, steps) = self.below(values, class, name, |_| {});
                _ = budget.spend(steps);
                (ty != Ty::NEVER).then_some(Content::Type(ty))?
            }
            Question::Class(class) => {
                let number = self.class_number(self.scope_of_hash(class)?)?;
                Content::Class(values.classes.get(number)?)
            }
            Question::Function(function) => {
                let function = self.scope_of_hash(function)?;
                _ = budget.spend(self.scope(function).parameters.len());
                Content::Function(function)
            }
            Question::Decorated(function) => {
                let function = self.scope_of_hash(function)?;
                Content::Type(values.slots[self.value_slot(function) as usize].ty)
            }
            Question::Changes { scope, name } => self
                .changes
                .contains(self.scope_of_hash(scope)?, name)
                .then_some(Content::Declared)?,
            Question::Declared { name, is_keyword } => self
                .declares(name, is_keyword)
                .then_some(Content::Declared)?,
            Question::Package(name) => self
                .modules
                .has_package(name)
                .then_some(Content::Declared)?,
        };
        Some(Answer {
            project: self,
            content,
        })
    }
}
