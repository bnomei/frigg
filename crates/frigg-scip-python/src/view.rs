//! What code can ask about the project.
//!
//! In the rounds of [`crate::project`] a [`View`] notes the values that code reads. When a file is
//! resolved, it asks a [`Question`] for everything that the file learns from others.
//!
//! What an answer refers to is a number, such as a [`ScopeId`]. Whoever has one can look up in the
//! project what it stands for: its name, whether it is a class, what it is in, and whether it is
//! from the standard library. All of that is part of its hash, and so of the answer that it came
//! with. Everything else about it needs another question.

use std::cell::{Cell, RefCell};

use frigg_scip::{Budget, Out, Written, stored};
use rustc_hash::FxHashMap;

use crate::Python;
use crate::code::{Flags, Parameter, ParameterKind, ScopeKind, VariableKind};
use crate::modules::Resolved;
use crate::names::Name;
use crate::project::{Binding, ClassInfo, Exported, Project, Values};
use crate::types::{Atom, Form, List, ModuleId, ScopeId, Ty, VariableId};

/// How many steps a unit can take in a round, and how many each step of its code adds.
const MIN_STEPS: u64 = 50_000;
const STEPS_PER_OP: u64 = 50;

/// How many steps a file can take when it is resolved, and how many each byte of its text adds.
/// Files of real projects need a sixth of that at most, and a budget has much more.
const MIN_FILE_STEPS: u64 = 300_000;
const FILE_STEPS_PER_BYTE: u64 = 5;

/// How deep functions can call each other in a round.
const MAX_DEPTH: u32 = 400;

stored! {
    /// Modules, classes and functions are given by their hashes.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Question {
        /// The file itself and what its imports lead to.
        File(Name),
        /// What others say about a variable of the file that asks. Its number only changes with the
        /// file.
        Variable { scope: u64, number: u32 },
        /// The same for a place in the variables that a scope of the file needs early.
        Early { scope: u64, number: u32 },
        /// What a name in a module is.
        Export { module: u64, name: Name },
        /// What a name is that a module only has from imports with a star.
        Starred { module: u64, name: Name },
        /// What an import of a module with a star brings under a name.
        PassedOn { module: u64, name: Name },
        /// What an attribute of a class is, with or without looking in the class itself.
        Member { class: u64, name: Name, skips_own: bool },
        /// What classes below another one have under a name.
        Below { class: u64, name: Name },
        Class(u64),
        Function(u64),
        /// What decorators make of a function.
        Decorated(u64),
        /// Whether a call of a function or class can assign to an attribute with this name.
        Changes { scope: u64, name: Name },
        /// Whether anything in the project has a name.
        Declared { name: Name, is_keyword: bool },
        /// Whether a project has a package or module with this name.
        Package(Name),
    }
}

/// An attribute that a class or one of its bases has.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Member {
    pub binding: Binding,
    /// What methods assign in the place of what the class has.
    pub in_object: Ty,
    pub variable: VariableId,
    /// The type arguments of the class that has it.
    pub arguments: List,
    /// Only methods bind it, not the class.
    pub is_own: bool,
    pub is_assigned: bool,
    pub is_declared: bool,
    /// The class can also be without it.
    pub can_be_absent: bool,
}

/// A parameter as callers see it.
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

/// What the project says to a [`Question`].
#[derive(Clone, Copy)]
pub struct Answer<'p> {
    pub(crate) project: &'p Project,
    pub(crate) content: Content<'p>,
}

/// Types and definitions are numbers, which change from run to run. Their hashes say all that there
/// is to know about them.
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
                (*is_magic, *is_enum).write(out);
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

/// Something that answers questions and counts work. This is the view of a file, without the
/// lifetime of the run.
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

/// A round counts its own steps, because many threads take part in it.
struct Round {
    reads: RefCell<Vec<u32>>,
    depth: Cell<u32>,
}

enum Mode<'p> {
    Round(Round),
    File(&'p dyn Ask<'p>),
    /// Only to write an answer down.
    Answer,
}

pub(crate) struct View<'p> {
    pub project: &'p Project,
    values: &'p Values,
    mode: Mode<'p>,
    steps: Cell<u64>,
    limit: u64,
    /// What callers of the lambdas in a file say about their parameters.
    lambdas: RefCell<FxHashMap<ScopeId, List>>,
}

impl<'p> View<'p> {
    /// For code with this many steps.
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

    /// For a text with this many bytes.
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

    // Work.

    /// Counts work. Nothing is known any more when there was too much of it.
    pub(crate) fn spend(&self, steps: usize) -> bool {
        let all = self.steps.get().saturating_add(steps as u64);
        self.steps.set(all);
        match &self.mode {
            // Everything in a file is open when its budget is spent.
            Mode::File(file) if all > self.limit => file.budget().spend(usize::MAX),
            Mode::File(file) => file.budget().spend(steps),
            _ => all <= self.limit,
        }
    }

    /// Does something one level deeper. `None` says that it is too deep, so nothing is known.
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

    /// What the code read in a round, how many steps it took, and whether that was too many.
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

    /// Notes with which types a lambda is called: the result, and then the arguments.
    pub(crate) fn tell_lambda(&self, lambda: ScopeId, callable: List) {
        self.lambdas.borrow_mut().insert(lambda, callable);
    }

    // Questions.

    /// Asks a question if this is for a file. Returns false if there is no answer to it.
    fn ask(&self, question: impl FnOnce() -> Question) -> bool {
        match &self.mode {
            Mode::File(file) => file.ask(question()).is_some(),
            _ => true,
        }
    }

    /// Asks about a scope, whose hash is in the question. What comes with this crate is always the
    /// same.
    fn ask_about(&self, scope: ScopeId, question: impl FnOnce(u64) -> Question) -> bool {
        self.project.is_standard(scope)
            || self.ask(|| question(self.project.types.scope_hash(scope)))
    }

    /// Counts what an answer took. For a file, asking the question has done that.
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

    /// A variable of the file itself.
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

    /// What a variable around a scope held where the scope is defined.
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

    /// What an import of a module with a star brings under a name.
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

    /// A name that a module does not bind itself.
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

    /// Looks for an attribute in a class and its bases.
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

    /// What classes below another one have under a name, as their code says it.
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

    /// What a function returns, before `async` wraps it.
    pub(crate) fn result(&self, function: ScopeId) -> Ty {
        match self.ask_about(function, Question::Function) {
            true => self.value(self.project.result_slot(function)).ty,
            false => Ty::UNKNOWN,
        }
    }

    /// The parameter that an argument with this name is for.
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

    /// Only for functions whose parameters were asked for.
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
            // The default is only one of the values that callers can give.
            false => types.join(ty, given),
        }
    }

    /// The type of a function after its decorators.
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

    /// Whether anything in the project can have a name.
    pub(crate) fn declares(&self, name: Name, is_keyword: bool) -> bool {
        self.ask(|| Question::Declared { name, is_keyword })
            && self.project.declares(name, is_keyword)
    }

    /// Whether a name starts with that of a package of the project, as `pytest_collect_file` does.
    pub(crate) fn is_about_project(&self, name: &str) -> bool {
        name.split_once('_').is_some_and(|(package, _)| {
            let package = Name::of(package);
            self.ask(|| Question::Package(package)) && self.project.modules.has_package(package)
        })
    }

    /// Whether a call of a function or class can assign to an attribute with this name.
    pub(crate) fn can_change(&self, scope: ScopeId, name: Name) -> bool {
        !self.project.is_standard(scope)
            && self.ask_about(scope, |scope| Question::Changes { scope, name })
            && self.project.changes.contains(scope, name)
    }

    /// The type of `self` in the methods of a class.
    pub(crate) fn own_type(&self, class: ScopeId, form: Form) -> Ty {
        self.project.types.one(Atom::Own(class, form))
    }
}

impl Project {
    /// Looks for an attribute in a class and its bases. Also returns how many it looked at.
    ///
    /// A method that assigns to `self.name` says nothing new if a class declares that name with a
    /// type or as a property. It binds the attribute of the class then. If the class only has a value
    /// for it, an instance can have either, and so can a class that binds the name only sometimes.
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
        // The class always has it. Only what methods assign for an instance can still replace that.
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
            // A base that nobody knows can have the attribute too, unless an instance has its own.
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
                // Methods can only replace a plain value.
                let is_plain = member.is_own || member.is_assigned && !is_property();
                if !can_be_absent && (member.is_declared || !is_plain) {
                    return (Some(member), steps);
                }
                first = Some(member);
                continue;
            };
            if known.is_own && (member.is_declared || !member.is_own && is_property()) {
                // What the project puts there says more than a type from outside.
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
            // An instance has only one attribute, whichever of its classes binds it.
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

    /// Joins what the classes below another one have under a name. Also returns how many steps that
    /// took.
    fn below(
        &self,
        values: &Values,
        class: ScopeId,
        name: Name,
        read: impl Fn(u32),
    ) -> (Ty, usize) {
        let all = self.classes_with(name);
        let mut steps = 1;
        let mut out = Ty::NEVER;
        for (_, other) in all {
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
