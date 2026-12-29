//! What attributes, calls and operators give for the types that they are used on.

use smallvec::SmallVec;

use crate::code::{ArgumentKind, Const, Flags, OPERATORS, OR_OPERATOR, ParameterKind, ScopeKind};
use crate::names::Name;
use crate::project::{Binding, ClassInfo, Exported, Known, Project};
use crate::types::{
    Atom, Form, List, MAX_ATOMS, ModuleId, ScopeId, Sources, Special, Target, Ty, Types, VariableId,
};
use crate::view::{Member, View};

/// How many arguments of a call are compared with parameters. Of one with more, nobody knows which
/// overload it means and what its result depends on.
const MAX_ARGUMENTS: usize = 64;

/// An argument with its type.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Given {
    pub kind: ArgumentKind,
    pub name: Name,
    pub ty: Ty,
}

/// Whether an overload can be what a call means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    No,
    Maybe,
    Yes,
}

impl Given {
    pub(crate) fn plain(ty: Ty) -> Self {
        Self {
            kind: ArgumentKind::Plain,
            name: Name::none(),
            ty,
        }
    }
}

/// What a name leads to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Found {
    pub ty: Ty,
    pub sources: Sources,
    /// There can be something else in the project that it means.
    pub is_open: bool,
}

impl Found {
    pub(crate) const NOTHING: Self = Self {
        ty: Ty::NEVER,
        sources: Sources::EMPTY,
        is_open: false,
    };
    pub(crate) const OPEN: Self = Self {
        ty: Ty::UNKNOWN,
        sources: Sources::EMPTY,
        is_open: true,
    };
    pub(crate) const OUTSIDE: Self = Self {
        ty: Ty::OUTSIDE,
        sources: Sources::EMPTY,
        is_open: false,
    };

    /// What is known of the possibilities, if that is all of them.
    pub(crate) fn all_sources(self) -> Sources {
        match self.is_open {
            true => Sources::OPEN,
            false => self.sources,
        }
    }
}

/// What stands for the generic parts of a type.
#[derive(Default)]
struct Replacements {
    variables: SmallVec<[(VariableId, Ty); 4]>,
    arguments: SmallVec<[(ScopeId, u32, Ty); 4]>,
    /// The object that a method was taken from.
    own: Option<Ty>,
}

pub(crate) struct Infer<'v, 'p> {
    pub view: &'v View<'p>,
}

/// The class of the instances in a type.
pub(crate) fn class_form(types: &Types, ty: Ty) -> Ty {
    let atoms = types.atoms(ty).iter().filter_map(|atom| {
        Some(match *atom {
            Atom::Instance(class, arguments) => Atom::Class(class, arguments),
            Atom::Own(class, _) => Atom::Own(class, Form::Class),
            Atom::Variable(variable, Form::Instance, bound) => {
                Atom::Variable(variable, Form::Class, bound)
            }
            Atom::Outside => Atom::Outside,
            Atom::None => return None,
            _ => Atom::Unknown,
        })
    });
    types.of(&atoms.collect::<SmallVec<[Atom; 8]>>())
}

impl<'v, 'p> Infer<'v, 'p> {
    /// Counts work. Nothing is known any more when there was too much of it.
    pub(crate) fn spend(&self, steps: usize) -> bool {
        self.view.spend(steps)
    }

    fn project(&self) -> &'p Project {
        self.view.project
    }

    pub(crate) fn types(&self) -> &'p Types {
        &self.view.project.types
    }

    pub(crate) fn known(&self) -> &'p Known {
        &self.view.project.known
    }

    /// Joins what `each` says about the possibilities of a type.
    fn over(&self, ty: Ty, each: impl Fn(Atom) -> Ty) -> Ty {
        let atoms = self.types().atoms(ty);
        if !self.spend(atoms.len()) {
            return Ty::UNKNOWN;
        }
        let results = atoms.iter().map(|atom| each(*atom));
        results.fold(Ty::NEVER, |out, ty| self.join(out, ty))
    }

    /// Joins two types. Large ones take longer.
    pub(crate) fn join(&self, one: Ty, other: Ty) -> Ty {
        let count = |ty| self.types().atoms(ty).len();
        _ = one == other || self.spend(count(one) + count(other));
        self.types().join(one, other)
    }

    pub(crate) fn instance(&self, class: ScopeId, arguments: &[Ty]) -> Ty {
        let arguments = self.types().list(arguments);
        self.types().one(Atom::Instance(class, arguments))
    }

    /// The type arguments of a class for its own code.
    fn own_arguments(&self, class: ScopeId) -> List {
        let info = self.view.class(class);
        let first = info.and_then(|info| info.order.first());
        first.map_or(List::EMPTY, |(_, arguments)| *arguments)
    }

    // Attributes.

    pub(crate) fn attribute(&self, object: Ty, name: Name) -> Found {
        let atoms = self.types().atoms(object);
        if !self.spend(atoms.len()) {
            return Found::OPEN;
        }
        let mut out = Found::NOTHING;
        let mut is_missing = false;
        for atom in atoms {
            // Descriptors and calls lead back here.
            let Some(found) = self.view.deeper(|| self.attribute_of(*atom, name)) else {
                return Found::OPEN;
            };
            // The code means one of the others if a class is known not to have it.
            if found.is_open && self.is_closed(*atom) {
                is_missing = true;
                if self.makes_attributes(*atom) {
                    out.ty = self.join(out.ty, Ty::UNKNOWN);
                }
                continue;
            }
            out.ty = self.join(out.ty, found.ty);
            out.sources = self.types().join_sources(out.sources, found.sources);
            out.is_open |= found.is_open;
        }
        match is_missing && out.sources == Sources::EMPTY {
            true => Found::OPEN,
            false => out,
        }
    }

    /// Whether a method can answer for attributes that the class does not have.
    fn makes_attributes(&self, atom: Atom) -> bool {
        let class = match atom {
            Atom::Instance(class, _) | Atom::Own(class, Form::Instance) => class,
            _ => return false,
        };
        let method = self.view.member(class, self.known().get_other, false);
        method.is_some()
    }

    /// Whether this is an object or a class of which all bases are known.
    fn is_closed(&self, atom: Atom) -> bool {
        match atom {
            Atom::Instance(class, _) | Atom::Class(class, _) | Atom::Own(class, _) => {
                self.view.class(class).is_some_and(|info| !info.is_open())
            }
            // The bound of a bound is not worth looking at.
            Atom::Variable(_, _, bound) => self
                .types()
                .atoms(bound)
                .iter()
                .all(|atom| !matches!(atom, Atom::Variable(..)) && self.is_closed(*atom)),
            _ => false,
        }
    }

    fn attribute_of(&self, atom: Atom, name: Name) -> Found {
        let known = self.known();
        let own = self.types().one(atom);
        match atom {
            Atom::Unknown | Atom::Argument(..) | Atom::Callable(_) => Found::OPEN,
            Atom::Outside | Atom::Special(_) | Atom::Property(_) | Atom::Form(_) => Found::OUTSIDE,
            Atom::Variable(_, Form::Value, _) => Found::OUTSIDE,
            // Code only gets here when it is something else.
            Atom::None => Found::NOTHING,
            Atom::Instance(class, arguments) => self.of_instance(class, arguments, own, name),
            Atom::Own(class, Form::Instance) => {
                let found = self.of_instance(class, self.own_arguments(class), own, name);
                self.or_below(class, name, own, found)
            }
            Atom::Tuple(parts) => {
                let element = self.join_all(self.types().parts(parts));
                let arguments = self.types().list(&[element]);
                self.of_instance(known.tuple, arguments, own, name)
            }
            Atom::Class(class, arguments) => self.of_class(class, arguments, own, name),
            Atom::Own(class, _) => {
                let found = self.of_class(class, self.own_arguments(class), own, name);
                self.or_below(class, name, own, found)
            }
            Atom::Variable(_, form, bound) => {
                if bound == Ty::NEVER || bound.is_unknown() {
                    return Found::OPEN;
                }
                let bound = match form {
                    Form::Class => class_form(self.types(), bound),
                    _ => bound,
                };
                // A bound can only have other type variables a few levels deep.
                self.attribute(bound, name)
            }
            Atom::Super(class, object) => {
                match self.view.member(class, name, true) {
                    Some(member) => {
                        let is_class = self.types().atoms(object).iter().any(|atom| {
                            matches!(atom, Atom::Class(..) | Atom::Own(_, Form::Class))
                        });
                        let arguments = self.own_arguments(class);
                        let found = self.bind(class, arguments, member, object, !is_class);
                        // The classes below have no say in this.
                        let ty = self.over(found.ty, |atom| match atom {
                            Atom::Function(function, other) if other == object => {
                                self.types().one(Atom::Function(function, own))
                            }
                            _ => self.types().one(atom),
                        });
                        Found { ty, ..found }
                    }
                    // Another class can stand in between when this one is a base.
                    None => Found::OPEN,
                }
            }
            Atom::Module(module) => self.of_module(module, name),
            Atom::Function(..) => match name.is_special {
                true => Found::OUTSIDE,
                false => Found::OPEN,
            },
        }
    }

    /// Adds what `self.name` holds in the classes below that of the code. Methods are left to
    /// [`Self::overridden`], because the code means the one that it sees.
    fn or_below(&self, class: ScopeId, name: Name, own: Ty, found: Found) -> Found {
        let is_method = |atom: &Atom| matches!(atom, Atom::Function(..));
        if self.types().atoms(found.ty).iter().any(is_method) {
            return found;
        }
        let ty = self.over(self.view.below(class, name), |atom| match atom {
            Atom::Function(function, Ty::NEVER) => self.types().one(Atom::Function(function, own)),
            Atom::Property(function) => self.result(function, own, &[]),
            Atom::Instance(inner, _)
                if self.view.member(inner, self.known().get, false).is_some() =>
            {
                Ty::UNKNOWN
            }
            _ => self.types().one(atom),
        });
        Found {
            ty: self.join(found.ty, ty),
            ..found
        }
    }

    /// What `self.name(...)` gives if a class below that of the code has a method of its own.
    fn overridden(&self, function: ScopeId, object: Ty, given: &[Given]) -> Ty {
        let [Atom::Own(class, _)] = self.types().atoms(object) else {
            return Ty::NEVER;
        };
        let is_method = self
            .project()
            .parent(function)
            .is_some_and(|parent| self.project().is_class(parent));
        if !is_method {
            return Ty::NEVER;
        }
        let below = self.view.below(*class, self.project().name_of(function));
        self.over(below, |atom| match atom {
            Atom::Function(function, Ty::NEVER) => self.result(function, object, given),
            _ => self.call_one(atom, given),
        })
    }

    pub(crate) fn of_module(&self, module: ModuleId, name: Name) -> Found {
        match self.view.export(module, name) {
            Exported::Found(Binding { ty, sources }) | Exported::Maybe(Binding { ty, sources }) => {
                Found {
                    ty,
                    sources,
                    is_open: false,
                }
            }
            Exported::Open => Found::OPEN,
            Exported::Outside => Found::OUTSIDE,
            Exported::Nothing => {
                let modules = &self.project().modules;
                let is_outside = modules.is_standard(module)
                    || modules.is_package_without_file(module)
                    || name.is_special;
                match is_outside {
                    true => Found::OUTSIDE,
                    false => Found::OPEN,
                }
            }
        }
    }

    fn of_instance(&self, class: ScopeId, arguments: List, own: Ty, name: Name) -> Found {
        if let Some(member) = self.view.member(class, name, false) {
            return self.bind(class, arguments, member, own, true);
        }
        match name == self.known().class {
            true => Found {
                ty: class_form(self.types(), own),
                sources: self.types().sources(&[Target::Scope(self.known().type_)]),
                is_open: false,
            },
            false => Found::OPEN,
        }
    }

    fn of_class(&self, class: ScopeId, arguments: List, own: Ty, name: Name) -> Found {
        let mut own_found = None;
        if let Some(member) = self.view.member(class, name, false) {
            let info = self.view.class(class);
            // The members of an enum are its instances.
            if member.is_assigned
                && !member.is_declared
                && !member.is_own
                && info.is_some_and(|info| info.is_enum)
                && !name.is_hidden
            {
                return Found {
                    ty: self.instance(class, &[]),
                    sources: member.binding.sources,
                    is_open: false,
                };
            }
            let found = self.bind(class, arguments, member, own, false);
            if !member.can_be_absent {
                return found;
            }
            own_found = Some(found);
        }
        let metaclass = self.view.class(class).and_then(|info| info.metaclass);
        let metaclass = metaclass.unwrap_or(self.known().type_);
        if let Some(member) = self.view.member(metaclass, name, false) {
            let found = self.bind(metaclass, List::EMPTY, member, own, true);
            return match own_found {
                Some(own) => Found {
                    ty: self.join(own.ty, found.ty),
                    sources: self.types().join_sources(own.sources, found.sources),
                    is_open: own.is_open || found.is_open,
                },
                None => found,
            };
        }
        own_found.unwrap_or(Found::OPEN)
    }

    /// Takes an attribute of a class from an object with this class, or from the class itself.
    fn bind(
        &self,
        class: ScopeId,
        arguments: List,
        member: Member,
        object: Ty,
        is_instance: bool,
    ) -> Found {
        let map = self.class_replacements(class, arguments, member.variable.scope, object);
        let is_magic = || is_instance && self.view.class(class).is_some_and(|info| info.is_magic);
        let ty = self.over(member.binding.ty, |atom| match atom {
            Atom::Function(function, Ty::NEVER) if !member.is_own => {
                let flags = self.view.flags(function);
                let is_own = matches!(self.types().atoms(object), [Atom::Own(..)]);
                let object = if flags.has(Flags::STATIC) {
                    // The method does not get it, but a class below can have another one.
                    if is_own { object } else { Ty::NEVER }
                } else if flags.has(Flags::CLASS_METHOD) {
                    match is_instance {
                        true => class_form(self.types(), object),
                        false => object,
                    }
                } else if is_instance {
                    object
                } else {
                    Ty::NEVER
                };
                self.types().one(Atom::Function(function, object))
            }
            Atom::Property(function) => match is_instance {
                true => self.result(function, object, &[]),
                false => Ty::OUTSIDE,
            },
            // Descriptors, unless they are only in the object.
            Atom::Instance(inner, _) if !member.is_own => {
                let own = self.types().one(atom);
                match self.view.member(inner, self.known().get, false) {
                    Some(_) => {
                        let nobody = [Given::plain(Ty::UNKNOWN), Given::plain(Ty::UNKNOWN)];
                        self.call_method(own, self.known().get, &nobody)
                            .unwrap_or(Ty::UNKNOWN)
                    }
                    // Models and forms replace the descriptions of their fields.
                    None if !member.is_declared
                        && !self.project().is_standard(inner)
                        && is_magic() =>
                    {
                        Ty::UNKNOWN
                    }
                    None => self.replace(own, &map),
                }
            }
            _ => self.replace(self.types().one(atom), &map),
        });
        let in_object = match is_instance {
            true => self.replace(member.in_object, &map),
            false => Ty::NEVER,
        };
        Found {
            ty: self.join(ty, in_object),
            sources: member.binding.sources,
            is_open: false,
        }
    }

    /// Type arguments for the parameters of a class above another one.
    fn class_replacements(
        &self,
        class: ScopeId,
        arguments: List,
        owner: ScopeId,
        object: Ty,
    ) -> Replacements {
        let mut out = Replacements {
            own: Some(object),
            ..Replacements::default()
        };
        let Some(info) = self.view.class(class) else {
            return out;
        };
        let parts = self.types().parts(arguments);
        let given = info.parameters.iter().enumerate().map(|(place, variable)| {
            let ty = parts.get(place).copied().unwrap_or(Ty::UNKNOWN);
            (*variable, ty)
        });
        out.variables.extend(given);
        if owner == class {
            return out;
        }
        let Some(info) = self.view.class(owner) else {
            return out;
        };
        let order = self.view.class(class).map_or(&[][..], |info| &info.order);
        _ = self.spend(order.len() / 16);
        let above = order.iter().find(|(other, _)| *other == owner);
        let parts = above.map_or(&[][..], |(_, list)| self.types().parts(*list));
        let above = info.parameters.iter().enumerate().map(|(place, variable)| {
            let ty = parts.get(place).copied().unwrap_or(Ty::UNKNOWN);
            (*variable, self.replace(ty, &out))
        });
        let above = above.collect::<SmallVec<[(VariableId, Ty); 4]>>();
        Replacements {
            variables: above,
            ..out
        }
    }

    /// Puts what is known in the place of the generic parts of a type. The others are unknown.
    fn replace(&self, ty: Ty, map: &Replacements) -> Ty {
        let types = self.types();
        if !types.is_generic(ty) {
            return ty;
        }
        if !self.spend(types.atoms(ty).len()) {
            return Ty::UNKNOWN;
        }
        let list = |list: List| {
            let parts = types.parts(list).iter().map(|ty| self.replace(*ty, map));
            types.list(&parts.collect::<SmallVec<[Ty; 4]>>())
        };
        let mut out = Ty::NEVER;
        for atom in types.atoms(ty) {
            let new = match *atom {
                Atom::Variable(variable, form, _) => {
                    let found = map.variables.iter().find(|(other, _)| *other == variable);
                    match (found, form) {
                        (_, Form::Value) => types.one(*atom),
                        (Some((_, ty)), Form::Class) => class_form(types, *ty),
                        (Some((_, ty)), Form::Instance) => *ty,
                        (None, _) => Ty::UNKNOWN,
                    }
                }
                Atom::Argument(function, number) => {
                    let mut all = map.arguments.iter();
                    let found =
                        all.find(|(other, place, _)| (*other, *place) == (function, number));
                    found.map_or(Ty::UNKNOWN, |(_, _, ty)| *ty)
                }
                Atom::Own(class, form) => match map.own.filter(|own| *own != Ty::NEVER) {
                    Some(own) => self.own_form(own, form),
                    None => match form {
                        Form::Instance => self.instance(class, &[]),
                        _ => types.one(Atom::Class(class, List::EMPTY)),
                    },
                },
                Atom::Instance(class, arguments) => {
                    types.one(Atom::Instance(class, list(arguments)))
                }
                Atom::Class(class, arguments) => types.one(Atom::Class(class, list(arguments))),
                Atom::Tuple(parts) => types.one(Atom::Tuple(list(parts))),
                Atom::Callable(parts) => types.one(Atom::Callable(list(parts))),
                Atom::Form(ty) => types.one(Atom::Form(self.replace(ty, map))),
                Atom::Function(function, object) => {
                    types.one(Atom::Function(function, self.replace(object, map)))
                }
                Atom::Super(class, object) => {
                    types.one(Atom::Super(class, self.replace(object, map)))
                }
                _ => types.one(*atom),
            };
            out = types.join(out, new);
        }
        out
    }

    /// The object of a method as an instance or as a class.
    fn own_form(&self, own: Ty, form: Form) -> Ty {
        let types = self.types();
        self.over(own, |atom| {
            types.one(match (atom, form) {
                (Atom::Class(class, arguments), Form::Instance) => Atom::Instance(class, arguments),
                (Atom::Own(class, Form::Class), Form::Instance) => Atom::Own(class, Form::Instance),
                (Atom::Variable(variable, Form::Class, bound), Form::Instance) => {
                    Atom::Variable(variable, Form::Instance, bound)
                }
                (Atom::Super(_, object), _) => return self.own_form(object, form),
                (_, Form::Instance) => atom,
                (Atom::Class(..) | Atom::Own(_, Form::Class), _) => atom,
                _ => return class_form(types, types.one(atom)),
            })
        })
    }

    /// Whether assigning an attribute does not simply replace what it holds.
    pub(crate) fn is_computed(&self, object: Ty, name: Name) -> bool {
        let is_computed = |atom: &Atom| match *atom {
            Atom::Property(_) => true,
            Atom::Instance(class, _) => {
                let method = self.view.member(class, self.known().set_value, false);
                method.is_some()
            }
            _ => false,
        };
        self.types().atoms(object).iter().any(|atom| match *atom {
            Atom::Instance(class, _) | Atom::Own(class, Form::Instance) => {
                let member = self.view.member(class, name, false);
                let member = member.filter(|member| !member.is_own);
                member.is_some_and(|member| {
                    let mut atoms = self.types().atoms(member.binding.ty).iter();
                    atoms.any(is_computed)
                })
            }
            _ => false,
        })
    }

    // Calls.

    pub(crate) fn call_method(&self, object: Ty, name: Name, given: &[Given]) -> Option<Ty> {
        let found = self.attribute(object, name);
        if found.sources == Sources::EMPTY && found.ty != Ty::NEVER {
            return None;
        }
        (found.ty != Ty::NEVER).then(|| self.call(found.ty, given))
    }

    /// Whether a call can assign to an attribute with this name in code that is known.
    pub(crate) fn can_change(&self, callee: Ty, name: Name) -> bool {
        let atoms = self.types().atoms(callee);
        self.spend(atoms.len())
            && atoms.iter().any(|atom| match *atom {
                Atom::Function(function, object) => {
                    let own = match self.types().atoms(object) {
                        [Atom::Own(class, _)] => Some(*class),
                        _ => None,
                    };
                    self.view.can_change(function, name)
                        || own.is_some_and(|class| {
                            let below = self.view.below(class, self.project().name_of(function));
                            self.types().atoms(below).iter().any(|atom| match *atom {
                                Atom::Function(function, _) => self.view.can_change(function, name),
                                _ => false,
                            })
                        })
                }
                Atom::Class(class, _) | Atom::Own(class, Form::Class) => {
                    self.view.can_change(class, name)
                }
                Atom::Instance(class, _) | Atom::Own(class, Form::Instance) => {
                    let method = self.view.member(class, self.known().call, false);
                    let atoms =
                        method.map_or(&[][..], |method| self.types().atoms(method.binding.ty));
                    atoms.iter().any(|atom| match *atom {
                        Atom::Function(function, _) => self.view.can_change(function, name),
                        _ => false,
                    })
                }
                _ => false,
            })
    }

    /// Whether a call can run code of the project that nobody knows.
    pub(crate) fn is_unclear_call(&self, callee: Ty) -> bool {
        self.types().atoms(callee).iter().any(|atom| {
            matches!(
                atom,
                Atom::Unknown | Atom::Argument(..) | Atom::Callable(_) | Atom::Variable(..)
            )
        })
    }

    pub(crate) fn call(&self, callee: Ty, given: &[Given]) -> Ty {
        self.over(self.fitting(callee, given), |atom| {
            let result = self.view.deeper(|| self.call_one(atom, given));
            result.unwrap_or(Ty::UNKNOWN)
        })
    }

    /// Leaves out the overloads that a call cannot mean.
    pub(crate) fn fitting(&self, callee: Ty, given: &[Given]) -> Ty {
        let atoms = self.types().atoms(callee).iter();
        let overloads = atoms.filter_map(|atom| match *atom {
            Atom::Function(function, object) if self.view.flags(function).has(Flags::OVERLOAD) => {
                Some((function, object))
            }
            _ => None,
        });
        let overloads = overloads.collect::<SmallVec<[_; 4]>>();
        if overloads.len() < 2 || !self.spend(overloads.len() * overloads.len()) {
            return callee;
        }
        // The type of an argument can still come.
        if !self.view.is_resolving() && given.iter().any(|given| given.ty == Ty::NEVER) {
            return Ty::NEVER;
        }
        let fits = overloads.iter().map(|(function, object)| {
            let head = self.project().head(*function);
            (*function, head, self.fit_of_call(*function, *object, given))
        });
        let fits = fits.collect::<SmallVec<[_; 4]>>();
        self.over(callee, |atom| {
            let own = match atom {
                Atom::Function(function, _) => fits.iter().find(|(other, ..)| *other == function),
                _ => None,
            };
            let is_out = own.is_some_and(|(function, head, fit)| {
                // Scopes have the order of the code, and the first overload that fits counts.
                let mut same = fits.iter().filter(|(_, other, _)| other == head);
                match fit {
                    Fit::No => same.any(|(.., fit)| *fit != Fit::No),
                    _ => same.any(|(other, _, fit)| other < function && *fit == Fit::Yes),
                }
            });
            match is_out {
                true => Ty::NEVER,
                false => self.types().one(atom),
            }
        })
    }

    fn fit_of_call(&self, function: ScopeId, object: Ty, given: &[Given]) -> Fit {
        let is_method = object != Ty::NEVER && !self.view.flags(function).has(Flags::STATIC);
        let mut map = Replacements::default();
        let above = Replacements::default();
        let all_have_place = self.match_arguments(function, is_method, given, &mut map, &above);
        let is_star =
            |given: &Given| matches!(given.kind, ArgumentKind::Star | ArgumentKind::DoubleStar);
        if given.iter().any(is_star) || self.is_long_call(function, given) {
            return Fit::Maybe;
        }
        if !all_have_place {
            return Fit::No;
        }
        let mut out = Fit::Yes;
        let parameters = self.view.parameters(function).enumerate();
        for (place, info) in parameters.skip(usize::from(is_method)) {
            let mut is_given = false;
            for (_, number, ty) in &map.arguments {
                if *number as usize != place {
                    continue;
                }
                is_given = true;
                out = out.min(match info.parameter.has_type && *ty != Ty::NEVER {
                    true => self.fit(*ty, info.ty),
                    false => Fit::Maybe,
                });
            }
            let is_rest = matches!(
                info.parameter.kind,
                ParameterKind::Star | ParameterKind::DoubleStar
            );
            if !is_given && !is_rest {
                return Fit::No;
            }
        }
        out
    }

    /// Whether a value can be given where something is wanted.
    fn fit(&self, given: Ty, wanted: Ty) -> Fit {
        let types = self.types();
        let (given, wanted) = (types.atoms(given), types.atoms(wanted));
        if !self.spend(given.len() * wanted.len()) {
            return Fit::Maybe;
        }
        let all = given.iter().map(|given| {
            let all = wanted
                .iter()
                .map(|wanted| self.fit_of_atom(*given, *wanted));
            all.max().unwrap_or(Fit::Maybe)
        });
        let (worst, best) = (all.clone().min(), all.max());
        match (worst, best) {
            (Some(worst), Some(best)) if worst == best => worst,
            _ => Fit::Maybe,
        }
    }

    fn fit_of_atom(&self, given: Atom, wanted: Atom) -> Fit {
        let known = self.known();
        let class_of = |atom| match atom {
            Atom::Instance(class, _) | Atom::Own(class, Form::Instance) => Some(class),
            Atom::Tuple(_) => Some(known.tuple),
            _ => None,
        };
        // Others also take what only looks like them.
        let is_strict = |class: ScopeId| match self.project().is_standard(class) {
            true => [
                known.int,
                known.bool_,
                known.str_,
                known.bytes,
                known.list,
                known.set,
                known.dict,
                known.tuple,
            ]
            .contains(&class),
            false => {
                !self.is_subclass(class, known.protocol) && !self.is_subclass(class, known.type_)
            }
        };
        match (class_of(given), class_of(wanted)) {
            (_, Some(class)) if class == known.object => Fit::Yes,
            (Some(own), Some(class)) if self.is_subclass(own, class) => {
                // Types do not tell which value a `Literal` wants.
                let is_enum = self.view.class(own).is_none_or(|info| info.is_enum);
                let is_plain = matches!(wanted, Atom::Instance(_, List::EMPTY));
                match self.project().is_standard(own) || is_enum || !is_plain {
                    true => Fit::Maybe,
                    false => Fit::Yes,
                }
            }
            (Some(own), Some(class)) if is_strict(class) => {
                match self.view.class(own).is_none_or(ClassInfo::is_open) {
                    true => Fit::Maybe,
                    false => Fit::No,
                }
            }
            (None, Some(class)) if is_strict(class) => match given {
                Atom::None | Atom::Class(..) | Atom::Function(..) | Atom::Module(_) => Fit::No,
                _ => Fit::Maybe,
            },
            _ => match (given, wanted) {
                (Atom::None, Atom::None) => Fit::Yes,
                (Atom::None, Atom::Class(..) | Atom::Callable(_)) => Fit::No,
                (Atom::Instance(..) | Atom::Tuple(_) | Atom::Class(..), Atom::None) => Fit::No,
                _ => Fit::Maybe,
            },
        }
    }

    fn call_one(&self, atom: Atom, given: &[Given]) -> Ty {
        let types = self.types();
        let known = self.known();
        let first = given.first().map_or(Ty::UNKNOWN, |given| given.ty);
        match atom {
            Atom::Function(function, object) => {
                if function == known.cast {
                    return self.instantiate(first, None);
                }
                if function == known.new_type {
                    return given.get(1).map_or(Ty::UNKNOWN, |given| given.ty);
                }
                let result = self.result(function, object, given);
                self.join(result, self.overridden(function, object, given))
            }
            Atom::Class(class, arguments) => {
                if class == known.type_ && given.len() == 1 {
                    return class_form(types, first);
                }
                // `type(name, bases, names)` and `Enum(name, members)` make a class.
                let is_enum = || {
                    let info = self.view.class(class).filter(|info| info.is_enum);
                    info.is_some() && self.project().is_standard(class)
                };
                if class == known.type_ || class == known.named_tuple || is_enum() {
                    return match given.len() {
                        1 => self.construct(class, arguments, given),
                        _ => Ty::UNKNOWN,
                    };
                }
                if class == known.super_ {
                    let object = given.get(1).map_or(Ty::UNKNOWN, |given| given.ty);
                    return self.over(first, |atom| match atom {
                        Atom::Class(class, _) | Atom::Own(class, Form::Class) => {
                            types.one(Atom::Super(class, object))
                        }
                        _ => Ty::UNKNOWN,
                    });
                }
                self.construct(class, arguments, given)
            }
            Atom::Own(class, Form::Class) if self.is_replaced_call(class) => Ty::UNKNOWN,
            Atom::Own(class, Form::Class) => types.one(Atom::Own(class, Form::Instance)),
            Atom::Variable(variable, Form::Class, bound) => {
                types.one(Atom::Variable(variable, Form::Instance, bound))
            }
            Atom::Instance(..)
            | Atom::Own(_, Form::Instance)
            | Atom::Variable(_, Form::Instance, _) => {
                let own = types.one(atom);
                let found = self.attribute(own, known.call);
                self.over(found.ty, |atom| match atom {
                    Atom::Function(function, object) => self.result(function, object, given),
                    Atom::Callable(list) => types.returned(list),
                    _ => Ty::UNKNOWN,
                })
            }
            Atom::Callable(list) => types.returned(list),
            Atom::None => Ty::NEVER,
            _ => Ty::UNKNOWN,
        }
    }

    /// Whether a metaclass of the project decides what a call of a class returns.
    fn is_replaced_call(&self, class: ScopeId) -> bool {
        let metaclass = self.view.class(class).and_then(|info| info.metaclass);
        let call = metaclass.and_then(|class| self.view.member(class, self.known().call, false));
        call.is_some_and(|call| !self.project().is_standard(call.variable.scope))
    }

    fn construct(&self, class: ScopeId, arguments: List, given: &[Given]) -> Ty {
        if self.is_replaced_call(class) {
            return Ty::UNKNOWN;
        }
        let own = self.instance_for(class, arguments, given);
        let known = self.known();
        let new = self.view.member(class, known.new, false);
        let new = new.filter(|new| !self.project().is_standard(new.variable.scope));
        let (Some(new), Some(info)) = (new, self.view.class(class)) else {
            return own;
        };
        // `__new__` can return something else.
        let types = self.types();
        let mut all = SmallVec::<[Given; 4]>::new();
        all.push(Given::plain(types.one(Atom::Class(class, arguments))));
        all.extend(given.iter().copied());
        let made = self.over(new.binding.ty, |atom| match atom {
            Atom::Function(function, _) => self.result(function, Ty::NEVER, &all),
            _ => own,
        });
        self.over(made, |atom| match atom {
            Atom::Instance(other, _) | Atom::Own(other, Form::Instance)
                if info.order.iter().all(|(base, _)| *base != other) =>
            {
                types.one(atom)
            }
            _ => own,
        })
    }

    fn instance_for(&self, class: ScopeId, arguments: List, given: &[Given]) -> Ty {
        let types = self.types();
        let known = self.known();
        let instance = |arguments| types.one(Atom::Instance(class, arguments));
        let Some(info) = self.view.class(class) else {
            return Ty::UNKNOWN;
        };
        if info.parameters.is_empty() || arguments != List::EMPTY {
            return instance(arguments);
        }
        // The arguments of `__init__` tell the type arguments.
        let Some(member) = self.view.member(class, known.init, false) else {
            return instance(arguments);
        };
        if member.variable.scope == known.object {
            return instance(arguments);
        }
        let own = info
            .parameters
            .iter()
            .map(|variable| types.one(Atom::Variable(*variable, Form::Instance, Ty::NEVER)));
        let own = types.list(&own.collect::<SmallVec<[Ty; 4]>>());
        let above = self.class_replacements(class, own, member.variable.scope, Ty::NEVER);
        let mut map = Replacements::default();
        for atom in types.atoms(member.binding.ty) {
            if let Atom::Function(function, _) = atom {
                self.match_arguments(*function, true, given, &mut map, &above);
            }
        }
        let found = info.parameters.iter().map(|variable| {
            let mut all = map.variables.iter();
            let found = all.find(|(other, _)| other == variable);
            found.map_or(Ty::UNKNOWN, |(_, ty)| *ty)
        });
        let found = found.collect::<SmallVec<[Ty; 4]>>();
        if found.iter().all(|ty| ty.is_unknown()) {
            return instance(List::EMPTY);
        }
        instance(types.list(&found))
    }

    /// What a function returns to a caller that gives these arguments.
    pub(crate) fn result(&self, function: ScopeId, object: Ty, given: &[Given]) -> Ty {
        // An argument can be a function whose own result is needed.
        let result = self.view.deeper(|| self.result_of(function, object, given));
        result.unwrap_or(Ty::UNKNOWN)
    }

    fn result_of(&self, function: ScopeId, object: Ty, given: &[Given]) -> Ty {
        let types = self.types();
        let known = self.known();
        let mut ty = self.view.result(function);
        let flags = self.view.flags(function);
        if types.is_generic(ty) {
            ty = self.replace(ty, &self.replacements(function, object, given));
        }
        if flags.has(Flags::ASYNC) && !flags.has(Flags::GENERATOR) {
            return self.instance(known.coroutine, &[Ty::UNKNOWN, Ty::UNKNOWN, ty]);
        }
        ty
    }

    /// What stands for the generic parts of the types of a function in a call.
    fn replacements(&self, function: ScopeId, object: Ty, given: &[Given]) -> Replacements {
        let types = self.types();
        let known = self.known();
        let flags = self.view.flags(function);
        let mut map = Replacements {
            own: Some(object),
            ..Replacements::default()
        };
        let owner = self.project().parent(function);
        let owner = owner.filter(|owner| self.project().is_class(*owner));
        if let (Some(owner), false) = (owner, object == Ty::NEVER) {
            let object = match types.atoms(object) {
                [Atom::Super(class, object)] => {
                    map.own = Some(*object);
                    Some((*class, self.own_arguments(*class)))
                }
                [Atom::Instance(class, list) | Atom::Class(class, list)] => Some((*class, *list)),
                [Atom::Own(class, _)] => Some((*class, self.own_arguments(*class))),
                [Atom::Tuple(parts)] => {
                    let element = self.join_all(types.parts(*parts));
                    Some((known.tuple, types.list(&[element])))
                }
                _ => None,
            };
            if let Some((class, list)) = object {
                let own = map.own.unwrap_or(Ty::NEVER);
                map = self.class_replacements(class, list, owner, own);
            }
        }
        if self.project().name_of(function) == known.new
            && let Some(class) = given.first()
        {
            map.own = Some(class.ty);
        }
        let is_method = owner.is_some() && !flags.has(Flags::STATIC) && object != Ty::NEVER;
        let above = Replacements::default();
        // `self` can have a type of its own, as in `def __enter__(self: T) -> T`.
        if is_method
            && let Some(info) = self.view.parameters(function).next()
            && info.parameter.has_type
            && let Some(own) = map.own
        {
            self.unify(info.ty, own, &mut map, 0);
        }
        self.match_arguments(function, is_method, given, &mut map, &above);
        map
    }

    /// The types that a call gives to the parameters of a function among its arguments.
    pub(crate) fn expected(&self, callee: Ty, given: &[Given], argument: Ty) -> Ty {
        let types = self.types();
        self.over(callee, |atom| {
            let (function, object) = match atom {
                Atom::Function(function, object) => (function, object),
                Atom::Class(class, _) => {
                    let own = self.instance(class, &[]);
                    let found = self.attribute(own, self.known().init);
                    match types.atoms(found.ty) {
                        [Atom::Function(function, object)] => (*function, *object),
                        _ => return Ty::NEVER,
                    }
                }
                _ => return Ty::NEVER,
            };
            let map = self.replacements(function, object, given);
            let mut all = map.arguments.iter();
            let found = all.find(|(owner, _, ty)| (*owner, *ty) == (function, argument));
            let info = found
                .and_then(|(_, number, _)| self.view.parameters(function).nth(*number as usize));
            info.filter(|info| info.parameter.has_type)
                .map_or(Ty::NEVER, |info| self.replace(info.ty, &map))
        })
    }

    fn is_long_call(&self, function: ScopeId, given: &[Given]) -> bool {
        let count = self.project().scope(function).parameters.len();
        given.len().max(count) > MAX_ARGUMENTS
    }

    /// Finds out what the type variables of the parameters of a function stand for. `above` is
    /// applied to the types of the parameters first. Returns false if an argument has no parameter.
    fn match_arguments(
        &self,
        function: ScopeId,
        is_method: bool,
        given: &[Given],
        map: &mut Replacements,
        above: &Replacements,
    ) -> bool {
        if self.is_long_call(function, given) {
            return true;
        }
        let parameters = self.view.parameters(function);
        let parameters = parameters.collect::<SmallVec<[_; 8]>>();
        if !self.spend(parameters.len() + given.len()) {
            return true;
        }
        let takes_any = parameters
            .iter()
            .any(|info| info.parameter.kind == ParameterKind::DoubleStar);
        let mut all_have_place = true;
        let mut place = usize::from(is_method);
        for argument in given {
            let number = match argument.kind {
                ArgumentKind::Plain => {
                    let Some(info) = parameters.get(place) else {
                        all_have_place = false;
                        continue;
                    };
                    let number = place;
                    match info.parameter.kind {
                        ParameterKind::Positional | ParameterKind::Plain => place += 1,
                        ParameterKind::Star => {}
                        _ => {
                            all_have_place = false;
                            continue;
                        }
                    }
                    number
                }
                ArgumentKind::Keyword => {
                    let found = parameters.iter().position(|info| {
                        info.name == argument.name
                            && matches!(
                                info.parameter.kind,
                                ParameterKind::Plain | ParameterKind::KeywordOnly
                            )
                    });
                    match found {
                        Some(number) => number,
                        None => {
                            all_have_place &= takes_any;
                            continue;
                        }
                    }
                }
                // Nobody knows how many there are.
                ArgumentKind::Star | ArgumentKind::DoubleStar => break,
            };
            let info = &parameters[number];
            if info.parameter.kind == ParameterKind::Star && !info.parameter.has_type {
                continue;
            }
            map.arguments.push((function, number as u32, argument.ty));
            let mut ty = info.ty;
            if !self.types().is_generic(ty) {
                continue;
            }
            if !above.variables.is_empty() {
                ty = self.replace_known(ty, above);
            }
            self.unify(ty, argument.ty, map, 0);
        }
        // What nobody gave has its default, which is already among the possibilities.
        let is_star =
            |given: &Given| matches!(given.kind, ArgumentKind::Star | ArgumentKind::DoubleStar);
        if given.iter().any(is_star) {
            return all_have_place;
        }
        for (info, number) in parameters.iter().zip(0..) {
            let is_given = map
                .arguments
                .iter()
                .any(|(owner, other, _)| (*owner, *other) == (function, number));
            if info.parameter.has_default && !is_given {
                map.arguments.push((function, number, Ty::NEVER));
            }
        }
        all_have_place
    }

    /// Like `replace`, but type variables without a type stay what they are.
    fn replace_known(&self, ty: Ty, map: &Replacements) -> Ty {
        self.project().replace_variables(ty, &map.variables)
    }

    /// Notes what type variables have to be so that an argument fits to a parameter.
    fn unify(&self, parameter: Ty, argument: Ty, map: &mut Replacements, depth: u32) {
        let types = self.types();
        let arguments = types.atoms(argument);
        let parameters = types.atoms(parameter);
        if !types.is_generic(parameter)
            || depth > 6
            || !self.spend(parameters.len() * arguments.len())
        {
            return;
        }
        for wanted in parameters {
            match *wanted {
                Atom::Variable(variable, form, _) if form != Form::Value => {
                    // `Optional[T]` takes `None` by itself.
                    let has_none = parameters.contains(&Atom::None);
                    let mut ty = self.over(argument, |atom| match atom {
                        Atom::None if has_none => Ty::NEVER,
                        _ => types.one(atom),
                    });
                    if form == Form::Class {
                        ty = self.instantiate(ty, None);
                    }
                    let known = map
                        .variables
                        .iter_mut()
                        .find(|(other, _)| *other == variable);
                    match known {
                        Some((_, known)) => *known = types.join(*known, ty),
                        None => map.variables.push((variable, ty)),
                    }
                }
                Atom::Instance(class, wanted) => {
                    let wanted = types.parts(wanted);
                    for atom in arguments {
                        if let Some(found) = self.arguments_as(*atom, class) {
                            for (wanted, found) in wanted.iter().zip(found) {
                                self.unify(*wanted, found, map, depth + 1);
                            }
                        }
                    }
                }
                Atom::Tuple(wanted) => {
                    for atom in arguments {
                        if let Atom::Tuple(found) = atom {
                            let pairs = types.parts(wanted).iter().zip(types.parts(*found));
                            for (wanted, found) in pairs {
                                self.unify(*wanted, *found, map, depth + 1);
                            }
                        }
                    }
                }
                Atom::Callable(wanted) => {
                    for atom in arguments {
                        let found = match *atom {
                            Atom::Callable(list) => types.returned(list),
                            Atom::Function(function, object) => self.result(function, object, &[]),
                            Atom::Class(class, list) => types.one(Atom::Instance(class, list)),
                            _ => continue,
                        };
                        self.unify(types.returned(wanted), found, map, depth + 1);
                    }
                }
                _ => {}
            }
        }
    }

    /// The type arguments that an object has when it is seen as an instance of a class.
    fn arguments_as(&self, atom: Atom, class: ScopeId) -> Option<SmallVec<[Ty; 4]>> {
        let types = self.types();
        let known = self.known();
        let (own, list) = match atom {
            Atom::Instance(own, list) => (own, list),
            Atom::Own(own, Form::Instance) => (own, self.own_arguments(own)),
            Atom::Tuple(parts) => {
                let element = self.join_all(types.parts(parts));
                (known.tuple, types.list(&[element]))
            }
            Atom::Class(..) if class == known.iterable => {
                return Some(SmallVec::from_iter([self.iterate(types.one(atom), false)]));
            }
            _ => return None,
        };
        if own == class {
            return Some(types.parts(list).iter().copied().collect());
        }
        let info = self.view.class(own)?;
        if info.order.iter().all(|(other, _)| *other != class) {
            // Anything with `__iter__` can be iterated.
            return (class == known.iterable || class == known.iterator)
                .then(|| SmallVec::from_iter([self.iterate(types.one(atom), false)]));
        }
        let map = self.class_replacements(own, list, class, Ty::NEVER);
        let info = self.view.class(class)?;
        let parts = info.parameters.iter().map(|variable| {
            let found = map.variables.iter().find(|(other, _)| other == variable);
            found.map_or(Ty::UNKNOWN, |(_, ty)| *ty)
        });
        Some(parts.collect())
    }

    /// What the names of keyword arguments in a call can be about. Each one counts if those before it
    /// say nothing.
    pub(crate) fn keyword_owners(&self, callee: Ty, given: &[Given]) -> SmallVec<[Ty; 3]> {
        let types = self.types();
        let known = self.known();
        let mut out = SmallVec::from_iter([callee]);
        // These pass on what they get.
        let first = given.first().map_or(Ty::UNKNOWN, |given| given.ty);
        match *types.atoms(callee) {
            [Atom::Class(class, _)] if class == known.partial => out.push(first),
            [Atom::Function(function, _)] if function == known.replace => {
                out.push(class_form(types, first));
            }
            // `_replace`
            [Atom::Function(function, object)]
                if self.project().parent(function) == Some(known.named_tuple) =>
            {
                out.push(class_form(types, object));
            }
            _ => {}
        }
        // A function of the project without the parameter is not what the code means, but another one
        // that replaces it. Something from outside can also call what it gets. And who keeps names,
        // as in `dict(size=1)`, can pass them on.
        let is_ours = |own: ScopeId| !self.project().is_standard(own);
        let is_vague = |atom: &Atom| match *atom {
            Atom::Class(class, _) => {
                self.is_subclass(class, known.dict)
                    || self.view.member(class, known.get_other, false).is_some()
            }
            Atom::Instance(class, _) => {
                class == known.partial || class == known.type_ || is_ours(class)
            }
            Atom::Function(function, _) => {
                let class = self.project().parent(function);
                is_ours(function)
                    || class.is_some_and(|class| {
                        [known.object, known.dict, known.mutable_mapping].contains(&class)
                    })
            }
            Atom::Own(_, Form::Instance) => true,
            _ => false,
        };
        // `option(cls=Color, shade=1)` makes a `Color`, whatever that is.
        let can_be_called = |given: &Given, atom: &Atom| match *atom {
            Atom::Function(own, _) | Atom::Class(own, _) => is_ours(own),
            Atom::Unknown | Atom::Argument(..) => given.name == known.cls,
            _ => false,
        };
        let last = out.last().map_or(&[][..], |ty| types.atoms(*ty));
        let mut atoms = given.iter().flat_map(|given| {
            let atoms = types.atoms(given.ty).iter();
            atoms.map(move |atom| (given, atom))
        });
        if last.iter().any(is_vague) || atoms.any(|(given, atom)| can_be_called(given, atom)) {
            out.push(Ty::UNKNOWN);
        }
        out
    }

    /// Where the name of a keyword argument leads.
    pub(crate) fn keyword(&self, owners: &[Ty], name: Name) -> Found {
        let found = owners.iter().map(|ty| self.named_parameter(*ty, name));
        let mut found = found.filter(|found| found.is_open || found.sources != Sources::EMPTY);
        found.next().unwrap_or(Found::NOTHING)
    }

    /// The parameter with a name in each of the possibilities.
    fn named_parameter(&self, callee: Ty, name: Name) -> Found {
        let mut out = Found::NOTHING;
        for atom in self.types().atoms(callee) {
            // `__init__` can be anything, also something with an `__init__`.
            let found = self.view.deeper(|| self.keyword_of(*atom, name));
            let found = found.unwrap_or(Found::OPEN);
            out.sources = self.types().join_sources(out.sources, found.sources);
            out.is_open |= found.is_open;
        }
        out
    }

    /// The functions among these possibilities as methods of an object.
    fn of_object(&self, ty: Ty, object: Ty) -> Ty {
        self.over(ty, |atom| match atom {
            Atom::Function(function, _) => self.types().one(Atom::Function(function, object)),
            _ => self.types().one(atom),
        })
    }

    /// The method that `super()` leads to in another one, if that is known.
    fn next_method(&self, function: ScopeId, object: Ty) -> Option<Ty> {
        let own = self.project().parent(function)?;
        let class = match *self.types().atoms(object) {
            [Atom::Instance(class, _) | Atom::Class(class, _) | Atom::Own(class, _)] => class,
            _ => own,
        };
        let info = self.view.class(class)?;
        let name = self.project().name_of(function);
        let place = info.order.iter().position(|(base, _)| *base == own)?;
        for ((base, _), place) in info.order.iter().zip(0..).skip(place + 1) {
            if !self.spend(1) || info.gap.is_some_and(|gap| gap.place <= place) {
                return None;
            }
            let member = self.view.member(*base, name, false);
            if let Some(member) = member.filter(|member| member.variable.scope == *base) {
                return Some(self.of_object(member.binding.ty, object));
            }
        }
        None
    }

    fn keyword_of(&self, atom: Atom, name: Name) -> Found {
        let known = self.known();
        match atom {
            Atom::Function(function, object) => {
                if !self.spend(self.project().scope(function).parameters.len()) {
                    return Found::OPEN;
                }
                let found = self.view.parameter_named(function, name);
                let Some(number) = found else {
                    if self.view.flags(function).has(Flags::FORWARDS)
                        && let Some(next) = self.next_method(function, object)
                    {
                        let found = self.named_parameter(next, name);
                        if found.sources != Sources::EMPTY {
                            return found;
                        }
                    }
                    // `**others` can lead to another function, or the code looks for the name in it.
                    let is_ours = !self.project().is_standard(function);
                    let mut all = self.project().scope(function).parameters.iter();
                    return Found {
                        is_open: is_ours && all.any(|one| one.kind == ParameterKind::DoubleStar),
                        ..Found::NOTHING
                    };
                };
                let target = Target::Variable(VariableId {
                    scope: function,
                    number,
                });
                Found {
                    ty: Ty::NEVER,
                    sources: self.types().sources(&[target]),
                    is_open: false,
                }
            }
            Atom::Class(class, _) | Atom::Own(class, Form::Class) => {
                let is_standard = self.project().is_standard(class);
                for constructor in [known.init, known.new] {
                    let Some(member) = self.view.member(class, constructor, false) else {
                        continue;
                    };
                    if is_standard || !self.project().is_standard(member.variable.scope) {
                        let object = self.instance(class, &[]);
                        let method = self.of_object(member.binding.ty, object);
                        return self.named_parameter(method, name);
                    }
                }
                if is_standard {
                    return Found::NOTHING;
                }
                // Without its own `__init__` a class with annotations often gets one.
                match self.view.member(class, name, false) {
                    Some(member) if member.is_declared && !member.is_own => Found {
                        ty: Ty::NEVER,
                        sources: member.binding.sources,
                        is_open: false,
                    },
                    _ => Found {
                        is_open: self.view.class(class).is_none_or(ClassInfo::is_open),
                        ..Found::NOTHING
                    },
                }
            }
            Atom::Instance(..) | Atom::Own(_, Form::Instance) => {
                let own = self.types().one(atom);
                let found = self.attribute(own, known.call);
                match self.types().atoms(found.ty) {
                    [Atom::Function(..)] => self.named_parameter(found.ty, name),
                    _ => Found {
                        is_open: found.is_open || found.ty.is_unknown(),
                        ..Found::NOTHING
                    },
                }
            }
            Atom::Unknown | Atom::Argument(..) | Atom::Callable(_) | Atom::Variable(..) => Found {
                is_open: true,
                ..Found::NOTHING
            },
            _ => Found::NOTHING,
        }
    }

    // The protocols of the language.

    pub(crate) fn join_all(&self, types: &[Ty]) -> Ty {
        if !self.spend(types.len()) {
            return Ty::UNKNOWN;
        }
        // Most long lists have only few types in them.
        let mut different = SmallVec::<[Ty; 8]>::from_slice(types);
        different.sort_unstable_by_key(|ty| self.types().hash(*ty));
        different.dedup();
        let mut atoms = SmallVec::<[Atom; 8]>::new();
        for ty in different {
            let all = self.types().atoms(ty);
            if !self.spend(all.len()) {
                return Ty::UNKNOWN;
            }
            for atom in all {
                if !atoms.contains(atom) {
                    atoms.push(*atom);
                }
            }
            if ty == Ty::MANY || atoms.len() > MAX_ATOMS {
                return Ty::MANY;
            }
        }
        self.types().of(&atoms)
    }

    /// A list or dictionary that other code puts something into.
    pub(crate) fn grown(&self, ty: Ty) -> Ty {
        let known = self.known();
        self.over(ty, |atom| match atom {
            Atom::Instance(class, list) if self.is_subclass(class, known.iterable) => {
                let parts = self.types().parts(list).iter();
                let parts = parts.map(|part| self.join(*part, Ty::UNKNOWN));
                self.instance(class, &parts.collect::<SmallVec<[Ty; 4]>>())
            }
            _ => self.types().one(atom),
        })
    }

    /// The elements of something in a loop.
    pub(crate) fn iterate(&self, ty: Ty, is_async: bool) -> Ty {
        let known = self.known();
        self.over(ty, |atom| {
            let own = self.types().one(atom);
            match atom {
                Atom::Tuple(parts) => self.join_all(self.types().parts(parts)),
                Atom::Class(class, _)
                    if self.view.class(class).is_some_and(|info| info.is_enum) =>
                {
                    self.instance(class, &[])
                }
                Atom::None => Ty::NEVER,
                Atom::Unknown | Atom::Outside | Atom::Argument(..) => Ty::UNKNOWN,
                _ if is_async => {
                    let iterator = self.call_method(own, known.aiter, &[]);
                    let next = iterator.and_then(|ty| self.call_method(ty, known.anext, &[]));
                    next.map_or(Ty::UNKNOWN, |ty| self.await_(ty))
                }
                _ => match self.call_method(own, known.iter, &[]) {
                    Some(iterator) => self
                        .call_method(iterator, known.next, &[])
                        .unwrap_or(Ty::UNKNOWN),
                    None => {
                        let int = Given::plain(self.instance(known.int, &[]));
                        self.call_method(own, known.getitem, &[int])
                            .unwrap_or(Ty::UNKNOWN)
                    }
                },
            }
        })
    }

    pub(crate) fn await_(&self, ty: Ty) -> Ty {
        let known = self.known();
        self.over(ty, |atom| {
            let third = |list: List| {
                let parts = self.types().parts(list);
                parts.get(2).copied().unwrap_or(Ty::UNKNOWN)
            };
            match atom {
                Atom::Instance(class, list) if class == known.coroutine => third(list),
                Atom::None => Ty::NEVER,
                _ => {
                    let own = self.types().one(atom);
                    let inner = self.call_method(own, known.await_, &[]);
                    inner.map_or(Ty::UNKNOWN, |inner| {
                        self.over(inner, |atom| match atom {
                            Atom::Instance(class, list) if class == known.generator => third(list),
                            _ => Ty::UNKNOWN,
                        })
                    })
                }
            }
        })
    }

    /// What `yield from` gives to the function around it: the elements and the result.
    pub(crate) fn delegate(&self, ty: Ty) -> (Ty, Ty) {
        let result = self.over(ty, |atom| match atom {
            Atom::Instance(class, list) if class == self.known().generator => {
                let parts = self.types().parts(list);
                parts.get(2).copied().unwrap_or(Ty::UNKNOWN)
            }
            _ => Ty::UNKNOWN,
        });
        (self.iterate(ty, false), result)
    }

    pub(crate) fn enter(&self, ty: Ty, is_async: bool) -> Ty {
        let known = self.known();
        self.over(ty, |atom| {
            let own = self.types().one(atom);
            let name = if is_async { known.aenter } else { known.enter };
            match (atom, self.call_method(own, name, &[])) {
                (Atom::None, _) => Ty::NEVER,
                (_, Some(ty)) if is_async => self.await_(ty),
                (_, Some(ty)) => ty,
                (Atom::Outside, None) => Ty::UNKNOWN,
                _ => Ty::UNKNOWN,
            }
        })
    }

    pub(crate) fn index(&self, base: Ty, arguments: &[Ty], class: Option<ScopeId>) -> Ty {
        let types = self.types();
        let known = self.known();
        let instances = || {
            let instances = arguments.iter().map(|ty| self.instantiate(*ty, class));
            instances.collect::<SmallVec<[Ty; 4]>>()
        };
        if !self.spend(arguments.len()) {
            return Ty::UNKNOWN;
        }
        let first = arguments.first().copied().unwrap_or(Ty::UNKNOWN);
        let is_slice = first == self.project().constant(Const::Slice);
        self.over(base, |atom| match atom {
            Atom::Class(own, _) if own == known.type_ => {
                let ty = class_form(types, self.instantiate(first, class));
                types.one(Atom::Form(ty))
            }
            Atom::Class(own, _) if own == known.tuple => {
                let instances = instances();
                let is_ellipsis = |ty: &Ty| self.is_ellipsis(*ty);
                match arguments {
                    [_, second] if is_ellipsis(second) => {
                        types.one(Atom::Class(own, types.list(&instances[..1])))
                    }
                    _ => {
                        let ty = types.one(Atom::Tuple(types.list(&instances)));
                        types.one(Atom::Form(ty))
                    }
                }
            }
            Atom::Class(own, _) => {
                let info = self.view.class(own);
                if info.is_some_and(|info| info.is_enum) {
                    return self.instance(own, &[]);
                }
                types.one(Atom::Class(own, types.list(&instances())))
            }
            Atom::Special(special) => match special {
                Special::Optional => types.join(first, Ty::NONE),
                Special::Union => self.join_all(arguments),
                Special::Annotated | Special::Transparent => first,
                Special::Callable => {
                    // The result comes last, after the parameters.
                    let mut parts = instances();
                    parts.rotate_right(1);
                    let callable = types.one(Atom::Callable(types.list(&parts)));
                    types.one(Atom::Form(callable))
                }
                Special::Literal => types.one(Atom::Form(self.join_all(arguments))),
                Special::Guard => {
                    let ty = self.instance(known.bool_, &[]);
                    types.one(Atom::Form(ty))
                }
                _ => Ty::UNKNOWN,
            },
            // `Mapped[Project]` has something of the project in it.
            Atom::Outside => match arguments.iter().any(|ty| self.has_ours(*ty)) {
                true => Ty::UNKNOWN,
                false => Ty::OUTSIDE,
            },
            Atom::None => Ty::NEVER,
            Atom::Unknown | Atom::Argument(..) => Ty::UNKNOWN,
            // An alias with type variables.
            Atom::Form(_) | Atom::Variable(_, Form::Value, _) => types.one(atom),
            // A part of a list is a list.
            Atom::Instance(own, _) if is_slice && self.project().is_standard(own) => {
                types.one(atom)
            }
            Atom::Tuple(parts) if is_slice => {
                let element = self.join_all(types.parts(parts));
                self.instance(known.tuple, &[element])
            }
            _ => {
                let given = arguments.iter().map(|ty| Given::plain(*ty));
                let given = given.collect::<SmallVec<[Given; 2]>>();
                let given = match given[..] {
                    [_] => given,
                    _ => SmallVec::from_iter([Given::plain(Ty::UNKNOWN)]),
                };
                self.call_method(types.one(atom), known.getitem, &given)
                    .unwrap_or(Ty::UNKNOWN)
            }
        })
    }

    fn is_ellipsis(&self, ty: Ty) -> bool {
        matches!(self.types().atoms(ty), [Atom::Special(Special::Never)])
    }

    /// `value[1]`
    pub(crate) fn element(&self, base: Ty, number: i32, class: Option<ScopeId>) -> Ty {
        let int = self.instance(self.known().int, &[]);
        self.over(base, |atom| match atom {
            Atom::Tuple(parts) => {
                let parts = self.types().parts(parts);
                let place = match number {
                    0.. => number as usize,
                    _ => parts.len().wrapping_add_signed(number as isize),
                };
                parts.get(place).copied().unwrap_or(Ty::UNKNOWN)
            }
            _ => self.index(self.types().one(atom), &[int], class),
        })
    }

    /// The type that an annotation stands for. `class` is the one around it.
    pub(crate) fn instantiate(&self, ty: Ty, class: Option<ScopeId>) -> Ty {
        let types = self.types();
        self.over(ty, |atom| {
            types.one(match atom {
                Atom::Class(class, _)
                    if class == self.known().generic || class == self.known().protocol =>
                {
                    Atom::Unknown
                }
                Atom::Class(class, arguments) => Atom::Instance(class, arguments),
                Atom::Own(class, Form::Class) => Atom::Own(class, Form::Instance),
                Atom::Variable(variable, _, bound) => {
                    Atom::Variable(variable, Form::Instance, bound)
                }
                Atom::Form(ty) => return ty,
                Atom::None => Atom::None,
                Atom::Special(Special::Never) => return Ty::NEVER,
                Atom::Special(Special::Own) => match class {
                    Some(class) => Atom::Own(class, Form::Instance),
                    None => Atom::Unknown,
                },
                Atom::Special(Special::Callable) => Atom::Callable(List::EMPTY),
                Atom::Outside => Atom::Outside,
                _ => Atom::Unknown,
            })
        })
    }

    /// `left + right`, or what `left += right` leaves in `left`.
    pub(crate) fn binary(&self, operator: u32, left: Ty, right: Ty, is_update: bool) -> Ty {
        let Some((_, names)) = OPERATORS.get(operator as usize) else {
            return Ty::UNKNOWN;
        };
        if operator == OR_OPERATOR {
            let is_type = |ty: Ty| {
                let mut atoms = self.types().atoms(ty).iter();
                atoms.all(|atom| {
                    matches!(
                        atom,
                        Atom::Class(..)
                            | Atom::None
                            | Atom::Form(_)
                            | Atom::Special(_)
                            | Atom::Outside
                            | Atom::Variable(_, Form::Value, _)
                    )
                })
            };
            if is_type(left) && is_type(right) {
                return self.types().join(left, right);
            }
        }
        let [name, reverse, update] = names.map(Name::of);
        self.over(left, |atom| {
            let own = self.types().one(atom);
            if is_update
                && !matches!(atom, Atom::Unknown | Atom::Argument(..) | Atom::Outside)
                && let Some(ty) = self.call_method(own, update, &[Given::plain(right)])
            {
                return ty;
            }
            if self.answers_first(right, own, reverse) {
                return Ty::UNKNOWN;
            }
            if matches!(atom, Atom::Unknown | Atom::Argument(..)) {
                return Ty::UNKNOWN;
            }
            if atom == Atom::Outside {
                // `path / "name"`
                return match self.is_foreign(right) {
                    true => Ty::OUTSIDE,
                    false => Ty::UNKNOWN,
                };
            }
            let left_first = || self.call_method(own, name, &[Given::plain(right)]);
            let right_first = || self.call_method(right, reverse, &[Given::plain(own)]);
            // Python itself does not know what to do with a class of the project.
            let found = match self.is_foreign(own) && !self.is_foreign(right) {
                true => right_first().or_else(left_first),
                false => left_first().or_else(right_first),
            };
            found.unwrap_or(Ty::UNKNOWN)
        })
    }

    /// Whether the right side is asked before the left one, because its class is below that of the
    /// left side and has a method of its own for this.
    fn answers_first(&self, right: Ty, left: Ty, reverse: Name) -> bool {
        let class_of = |atom: &Atom| match *atom {
            Atom::Instance(class, _) | Atom::Own(class, Form::Instance) => Some(class),
            _ => None,
        };
        let left = self.types().atoms(left).iter().find_map(class_of);
        let mut right = self.types().atoms(right).iter().filter_map(class_of);
        left.is_some_and(|left| {
            right.any(|right| {
                let method = || self.view.member(right, reverse, false);
                right != left
                    && self.is_subclass(right, left)
                    && method().is_some_and(|method| !self.is_subclass(left, method.variable.scope))
            })
        })
    }

    /// Whether something has nothing to do with the project.
    fn is_foreign(&self, ty: Ty) -> bool {
        self.types().atoms(ty).iter().all(|atom| match atom {
            Atom::Instance(class, List::EMPTY) => self.project().is_standard(*class),
            Atom::None | Atom::Outside => true,
            _ => false,
        })
    }

    /// Whether there is something of the project in a type.
    fn has_ours(&self, ty: Ty) -> bool {
        if !self.spend(self.types().atoms(ty).len()) {
            return true;
        }
        let list = |list| self.types().parts(list).iter().any(|ty| self.has_ours(*ty));
        self.types().atoms(ty).iter().any(|atom| match *atom {
            Atom::Instance(class, parts) | Atom::Class(class, parts) => {
                !self.project().is_standard(class) || list(parts)
            }
            Atom::Tuple(parts) | Atom::Callable(parts) => list(parts),
            Atom::Form(ty) => self.has_ours(ty),
            Atom::Function(function, _) => !self.project().is_standard(function),
            Atom::Module(module) => !self.project().modules.is_standard(module),
            Atom::Own(..) | Atom::Super(..) | Atom::Property(_) => true,
            Atom::Variable(id, ..) => !self.project().is_standard(id.scope),
            _ => false,
        })
    }

    /// What is left of a value when it counts as true or as false.
    pub(crate) fn with_truth(&self, ty: Ty, truth: bool) -> Ty {
        let known = self.known();
        self.over(ty, |atom| {
            let is_possible = match atom {
                Atom::None => !truth,
                Atom::Function(..) | Atom::Class(..) | Atom::Module(_) => truth,
                Atom::Instance(class, _) | Atom::Own(class, Form::Instance) => {
                    truth
                        || self.view.member(class, known.truth, false).is_some()
                        || self.view.member(class, known.length, false).is_some()
                        || self.view.class(class).is_none_or(ClassInfo::is_open)
                }
                _ => true,
            };
            match is_possible {
                true => self.types().one(atom),
                false => Ty::NEVER,
            }
        })
    }

    pub(crate) fn is_subclass(&self, class: ScopeId, base: ScopeId) -> bool {
        let is_above = |info: &ClassInfo| {
            _ = self.spend(info.order.len() / 16);
            info.order.iter().any(|(other, _)| *other == base)
        };
        class == base || self.view.class(class).is_some_and(is_above)
    }

    /// The classes that `isinstance` compares with.
    fn tested_classes(&self, tested: Ty, out: &mut SmallVec<[Atom; 4]>, depth: u32) {
        for atom in self.types().atoms(tested) {
            match *atom {
                Atom::Tuple(parts) if depth < 4 => {
                    for part in self.types().parts(parts) {
                        self.tested_classes(*part, out, depth + 1);
                    }
                }
                Atom::Instance(class, parts) if class == self.known().tuple && depth < 4 => {
                    for part in self.types().parts(parts) {
                        self.tested_classes(*part, out, depth + 1);
                    }
                }
                Atom::Own(class, Form::Class) => out.push(Atom::Class(class, List::EMPTY)),
                atom => out.push(atom),
            }
        }
    }

    /// What a value can be after a test for its class.
    pub(crate) fn narrow(&self, ty: Ty, tested: Ty, holds: bool) -> Ty {
        let types = self.types();
        // Without a type, the test tells it. But in the rounds the type can still come.
        if !self.view.is_resolving() && (ty == Ty::NEVER || tested == Ty::NEVER) {
            return Ty::NEVER;
        }
        let mut classes = SmallVec::new();
        self.tested_classes(tested, &mut classes, 0);
        if !self.spend(classes.len() * types.atoms(ty).len()) {
            return Ty::UNKNOWN;
        }
        let class_of = |atom: &Atom| match *atom {
            Atom::Instance(class, _) | Atom::Own(class, Form::Instance) => Some(class),
            Atom::Tuple(_) => Some(self.known().tuple),
            _ => None,
        };
        let mut out = SmallVec::<[Atom; 8]>::new();
        for atom in types.atoms(ty) {
            let own = class_of(atom);
            for tested in &classes {
                let Atom::Class(class, arguments) = *tested else {
                    // A class from outside is one of the bases that nobody knows, if any.
                    let is_open = |class| self.view.class(class).is_none_or(ClassInfo::is_open);
                    if holds {
                        out.push(match (tested, own) {
                            (Atom::Outside, Some(own)) if is_open(own) => *atom,
                            (Atom::Outside, _) => Atom::Outside,
                            (_, Some(_)) => *atom,
                            _ => Atom::Unknown,
                        });
                    }
                    continue;
                };
                let instance = Atom::Instance(class, arguments);
                match own {
                    Some(own) if self.is_subclass(own, class) => {
                        if holds {
                            out.push(*atom);
                        }
                    }
                    Some(own) if holds && self.is_subclass(class, own) => out.push(instance),
                    Some(_) => {}
                    None if holds && *atom != Atom::None => out.push(instance),
                    None => {}
                }
            }
            if !holds {
                let is_gone = classes.iter().any(|tested| match (own, tested) {
                    (Some(own), Atom::Class(class, _)) => self.is_subclass(own, *class),
                    _ => false,
                });
                if !is_gone {
                    out.push(*atom);
                }
            }
        }
        let narrowed = types.of(&out);
        match (narrowed, holds) {
            // The type was wrong or has more bases than one, so the test knows better.
            (Ty::NEVER, true) => self.instantiate(types.of(&classes), None),
            (Ty::NEVER, false) => ty,
            _ => narrowed,
        }
    }

    /// The exceptions that a handler can get.
    pub(crate) fn caught(&self, ty: Ty) -> Ty {
        let mut classes = SmallVec::new();
        self.tested_classes(ty, &mut classes, 0);
        self.instantiate(self.types().of(&classes), None)
    }

    /// The parts of a value that is taken apart into `count` targets.
    pub(crate) fn unpack(&self, ty: Ty, count: usize, star: Option<usize>) -> Vec<Ty> {
        let types = self.types();
        let mut out = vec![Ty::NEVER; count];
        if !self.spend(count) {
            return vec![Ty::UNKNOWN; count];
        }
        let list = |element: Ty| self.instance(self.known().list, &[element]);
        let parts_of = |atom: &Atom| match atom {
            Atom::Tuple(list) => types.parts(*list),
            _ => &[],
        };
        let fits = |parts: &[Ty]| match star {
            Some(_) => parts.len() + 1 >= count && !parts.is_empty(),
            None => parts.len() == count && count > 0,
        };
        let atoms = types.atoms(ty);
        let any_fits = atoms.iter().any(|atom| fits(parts_of(atom)));
        for atom in atoms {
            let parts = parts_of(atom);
            if !fits(parts) {
                // The code tells how long the tuple is.
                if any_fits && matches!(atom, Atom::Tuple(_)) {
                    continue;
                }
                let element = self.iterate(types.one(*atom), false);
                for (place, out) in out.iter_mut().enumerate() {
                    let ty = match star == Some(place) {
                        true => list(element),
                        false => element,
                    };
                    *out = types.join(*out, ty);
                }
                continue;
            }
            let extra = parts.len() + 1 - count.min(parts.len() + 1);
            for (place, out) in out.iter_mut().enumerate() {
                let ty = match star {
                    Some(star) if place == star => list(self.join_all(&parts[star..star + extra])),
                    Some(star) if place > star => parts[place + extra - 1],
                    _ => parts[place],
                };
                *out = types.join(*out, ty);
            }
        }
        out
    }

    /// Calls a decorator. The function stays what it is if the result says less about it.
    pub(crate) fn decorate(&self, decorator: Ty, value: Ty) -> Ty {
        let types = self.types();
        let result = self.over(decorator, |atom| match atom {
            Atom::Function(..) | Atom::Callable(_) => self.call_one(atom, &[Given::plain(value)]),
            Atom::Instance(..) => self.call_one(atom, &[Given::plain(value)]),
            _ => Ty::UNKNOWN,
        });
        let is_wrapper = |function: ScopeId| {
            let project = self.project();
            let is_inner = project
                .parent(function)
                .is_some_and(|parent| project.scope(parent).kind == ScopeKind::Function);
            is_inner && !self.view.flags(function).has(Flags::TYPED_RESULT)
        };
        let mut atoms = types.atoms(result).iter();
        let is_useful = result != Ty::NEVER
            && atoms.all(|atom| match atom {
                // A wrapper only counts if it is known what it returns.
                Atom::Function(function, _) => {
                    let own = || types.atoms(self.view.result(*function));
                    !is_wrapper(*function) || !own().is_empty() && !own().contains(&Atom::Unknown)
                }
                Atom::Class(..) => true,
                Atom::Callable(list) => !types.returned(*list).is_unknown(),
                Atom::Instance(class, _) => {
                    let call = self.view.member(*class, self.known().call, false);
                    call.is_none()
                }
                _ => false,
            });
        match is_useful {
            true => result,
            false => value,
        }
    }
}
