//! All files of a run together: their names, their modules, and what every variable, class and
//! function hands out.
//!
//! Names of Python mean what the code gives them, so the type of one thing depends on others, often
//! in circles. All of them are found out together, see [`rounds`].

mod changes;
mod graph;
mod rounds;

use frigg_scip::{Budget, Key, Source, Suffix, Symbols};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use self::changes::Changes;
use crate::code::{Const, FileCode, NONE, Scope, ScopeKind, VariableKind};
use crate::modules::{Modules, Resolved};
use crate::names::{Mixer, Name, hash_key};
use crate::types::{
    Atom, Form, List, ModuleId, ScopeId, Sources, Special, Target, Ty, Types, VariableId,
};

/// How many classes one class can have as direct and indirect bases.
const MAX_BASES: usize = 200;

/// How many modules a name is looked for in through imports with a star.
const MAX_STARS: usize = 64;

/// How many such imports are looked at for one name. A name behind more of them is open.
const MAX_STAR_STEPS: usize = 500;

/// What a name or attribute has: a type, and the definitions that it can come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Binding {
    pub ty: Ty,
    pub sources: Sources,
}

impl Binding {
    pub(crate) const NOTHING: Self = Self {
        ty: Ty::NEVER,
        sources: Sources::EMPTY,
    };
    pub(crate) const UNKNOWN: Self = Self {
        ty: Ty::UNKNOWN,
        sources: Sources::OPEN,
    };
    pub(crate) const OUTSIDE: Self = Self {
        ty: Ty::OUTSIDE,
        sources: Sources::EMPTY,
    };
}

/// A file with its code. Those of the standard library come first.
pub(crate) struct File {
    pub code: FileCode,
    /// The names of the code.
    pub names: Vec<Name>,
    /// Its first scope, which is the module.
    pub first: u32,
    /// What the parts of the imports lead to.
    pub imports: Vec<Vec<Resolved>>,
    /// Names of all scopes with their variables, sorted within each scope.
    named: Vec<(Name, u32)>,
    /// The names in `__all__`, sorted.
    exports: Option<Vec<Name>>,
    pub is_standard: bool,
    /// False if nobody knows what the file declares.
    pub is_known: bool,
}

struct ScopeInfo {
    file: u32,
    /// The first of its values. After those of the variables come the one of the definition and the
    /// one of the result. Classes keep their metaclass and their bases there. The last ones are
    /// for [`Scope::early`].
    slots: u32,
    /// The part of the names of the file that is about this scope.
    named: (u32, u32),
    key: Option<Key>,
}

/// What is known about a class.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ClassInfo {
    /// The class and all its bases, in the order in which Python looks for attributes, with their
    /// type arguments.
    pub order: Vec<(ScopeId, List)>,
    pub parameters: Vec<VariableId>,
    pub metaclass: Option<ScopeId>,
    pub gap: Option<Gap>,
    /// Its metaclass can change what the class says about its attributes.
    pub is_magic: bool,
    pub is_enum: bool,
}

impl ClassInfo {
    /// Whether there can be attributes that nobody sees here.
    pub(crate) fn is_open(&self) -> bool {
        self.gap.is_some()
    }
}

/// The first base in an order that is not known. It can have any attribute of those after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Gap {
    /// How many classes come before it.
    pub place: u32,
    /// The class whose code names it.
    pub class: ScopeId,
}

impl Gap {
    /// Stands for the base in a list of classes. No project has so many scopes.
    fn stand_in(self) -> ScopeId {
        ScopeId(!self.class.0)
    }
}

/// What the rounds find out.
#[derive(Default)]
pub(crate) struct Values {
    pub slots: Vec<Binding>,
    pub classes: Vec<ClassInfo>,
    /// Files with code that takes too long. What they hand out is not known.
    pub cut: FxHashSet<ModuleId>,
}

macro_rules! known {
    (classes { $($class:ident = $class_name:literal in $module:literal,)+ }
     names { $($name:ident = $text:literal,)+ }) => {
        /// Classes and names that the language itself uses.
        #[derive(Debug, Clone, Copy)]
        pub(crate) struct Known {
            $(pub $class: ScopeId,)+
            $(pub $name: Name,)+
        }

        impl Known {
            fn new(find: impl Fn(&str, &str) -> ScopeId) -> Self {
                Self {
                    $($class: find(concat!("/", $module, ".pyi"), $class_name),)+
                    $($name: Name::of($text),)+
                }
            }

            /// The names of all classes, to test that they are there.
            #[cfg(test)]
            pub(crate) const CLASSES: &[(&str, &str)] = &[$((concat!("/", $module, ".pyi"), $class_name),)+];
        }
    };
}

known! {
    classes {
        object = "object" in "builtins",
        type_ = "type" in "builtins",
        int = "int" in "builtins",
        float = "float" in "builtins",
        complex = "complex" in "builtins",
        bool_ = "bool" in "builtins",
        str_ = "str" in "builtins",
        bytes = "bytes" in "builtins",
        list = "list" in "builtins",
        set = "set" in "builtins",
        dict = "dict" in "builtins",
        tuple = "tuple" in "builtins",
        slice = "slice" in "builtins",
        super_ = "super" in "builtins",
        property = "property" in "builtins",
        generator = "Generator" in "typing",
        async_generator = "AsyncGenerator" in "typing",
        coroutine = "Coroutine" in "typing",
        iterable = "Iterable" in "typing",
        iterator = "Iterator" in "typing",
        type_variable = "TypeVar" in "typing",
        generic = "Generic" in "typing",
        protocol = "Protocol" in "typing",
        special = "_Special" in "typing",
        cast = "cast" in "typing",
        new_type = "NewType" in "typing",
        named_tuple = "NamedTuple" in "typing",
        mutable_mapping = "MutableMapping" in "typing",
        partial = "partial" in "functools",
        replace = "replace" in "dataclasses",
        enumeration = "Enum" in "enum",
        enum_meta = "EnumMeta" in "enum",
        abstract_meta = "ABCMeta" in "abc",
    }
    names {
        init = "__init__",
        new = "__new__",
        call = "__call__",
        get = "__get__",
        get_other = "__getattr__",
        set_value = "__set__",
        class = "__class__",
        cls = "cls",
        obj = "obj",
        iter = "__iter__",
        next = "__next__",
        aiter = "__aiter__",
        anext = "__anext__",
        getitem = "__getitem__",
        enter = "__enter__",
        aenter = "__aenter__",
        await_ = "__await__",
        length = "__len__",
        truth = "__bool__",
        metaclass = "metaclass",
        init_subclass = "__init_subclass__",
        bound = "bound",
    }
}

pub struct Project {
    pub(crate) files: Vec<File>,
    scopes: Vec<ScopeInfo>,
    pub(crate) modules: Modules,
    pub(crate) types: Types,
    pub(crate) known: Known,
    constants: [Ty; 10],
    builtins: ModuleId,
    pub(crate) values: Values,
    /// Names of modules and of what they and their classes have.
    declared: FxHashSet<Name>,
    parameters: FxHashSet<Name>,
    /// Names of attributes that code gives to other objects than its own.
    given: FxHashSet<Name>,
    /// The modules that an import of some file names.
    imported: FxHashSet<ModuleId>,
    /// The slots of variables that code of another place assigns to, as in `object.name = value`.
    /// True says that this can also replace a class or function.
    patched: FxHashMap<u32, bool>,
    pub(crate) changes: Changes,
    /// There is a file of which nobody knows what it declares, so it could be anything.
    has_unknown_file: bool,
    /// The place of every class in [`Values::classes`].
    classes: Vec<u32>,
    class_scopes: Vec<ScopeId>,
    /// The classes of the project that bind a name, sorted by the name.
    classes_by_name: Vec<(Name, ScopeId)>,
    /// The symbols of variables that other files can see.
    variable_keys: Vec<Option<Key>>,
    first_variables: Vec<u32>,
    /// Where the hashes in questions lead.
    by_path: FxHashMap<Name, ModuleId>,
    scopes_by_hash: FxHashMap<u64, ScopeId>,
    modules_by_hash: FxHashMap<u64, ModuleId>,
}

/// Collects what the scopes and variables of all files are called.
struct Naming<'s> {
    symbols: &'s mut Symbols,
    scopes: Vec<ScopeInfo>,
    hashes: Vec<u64>,
    first_variables: Vec<u32>,
    variable_keys: Vec<Option<Key>>,
    variables: Vec<u64>,
    slots: u32,
    declared: FxHashSet<Name>,
    parameters: FxHashSet<Name>,
    given: FxHashSet<Name>,
    classes_by_name: Vec<(Name, ScopeId)>,
}

impl Naming<'_> {
    /// Names everything in a file. `key` is the one of the file, if it is not from the standard
    /// library.
    fn file(&mut self, number: u32, file: &mut File, path: &str, key: Option<Key>) {
        let file_hash = key.map_or_else(|| Name::of(path).hash(), hash_key);
        // How often there is something without a symbol of its own.
        let mut seen = FxHashMap::<(u32, ScopeKind, Name), u64>::default();
        // How many scopes belong together so far.
        let mut parts = FxHashMap::<u32, u64>::default();
        for (local, scope) in file.code.scopes.iter().enumerate() {
            let around = (scope.parent != NONE).then(|| (file.first + scope.parent) as usize);
            let around_key = around.map_or(key, |around| self.scopes[around].key.or(key));
            let own = file.names.get(scope.name as usize).copied();
            let is_head = scope.head as usize == local;
            let own_key = match scope.kind {
                ScopeKind::Module => key,
                ScopeKind::Lambda => None,
                _ if !is_head => self.scopes[(file.first + scope.head) as usize].key,
                kind => around_key.map(|around| {
                    let suffix = match kind {
                        ScopeKind::Class => Suffix::Type,
                        _ => Suffix::Method,
                    };
                    let name = file.code.names.get(scope.name as usize);
                    let name = name.map_or("", |name| name);
                    self.symbols.add(around, suffix, name)
                }),
            };
            let part = parts.entry(scope.head).or_default();
            let mut mixer = match own_key {
                Some(key) => {
                    let mut mixer = Mixer::new(hash_key(key));
                    mixer.number(*part);
                    mixer
                }
                None => {
                    let name = own.unwrap_or(Name::none());
                    let count = seen.entry((scope.parent, scope.kind, name)).or_default();
                    let mut mixer = Mixer::new(around.map_or(file_hash, |at| self.hashes[at]));
                    mixer.number(name.hash());
                    mixer.number(*count);
                    *count += 1;
                    mixer
                }
            };
            *part += 1;
            mixer.number(scope.kind as u64);
            let hash = mixer.finish();
            self.hashes.push(hash);

            let start = file.named.len();
            self.first_variables.push(self.variables.len() as u32);
            let is_visible = matches!(scope.kind, ScopeKind::Module | ScopeKind::Class);
            for (place, variable) in scope.variables.iter().enumerate() {
                let name = file.names.get(variable.name as usize).copied();
                let is_public = is_visible
                    && match variable.kind {
                        VariableKind::Plain => true,
                        // `self.count += 1` alone defines nothing.
                        VariableKind::Member => variable.is_assigned,
                        _ => false,
                    };
                let suffix = match variable.kind {
                    VariableKind::Parameter => Some(Suffix::Parameter),
                    VariableKind::TypeParameter => Some(Suffix::TypeParameter),
                    _ if is_public && variable.is_assigned => Some(Suffix::Term),
                    _ => None,
                };
                let key = match (suffix, own_key, file.code.names.get(variable.name as usize)) {
                    (Some(suffix), Some(around), Some(name)) => {
                        Some(self.symbols.add(around, suffix, name))
                    }
                    _ => None,
                };
                self.variable_keys.push(key);
                self.variables.push(match (key, name) {
                    (Some(key), _) => hash_key(key),
                    // Nobody else sees the others, so their number is as good as a name.
                    (None, name) => {
                        let mut mixer = Mixer::new(hash);
                        mixer.number(name.map_or(place as u64, Name::hash));
                        mixer.flag(name.is_some());
                        mixer.finish()
                    }
                });
                let Some(name) = name else {
                    continue;
                };
                if is_public {
                    file.named.push((name, place as u32));
                }
                if !file.is_standard {
                    if is_public {
                        self.declared.insert(name);
                    }
                    if is_public && scope.kind == ScopeKind::Class {
                        let class = ScopeId(self.scopes.len() as u32);
                        self.classes_by_name.push((name, class));
                    }
                    if variable.kind == VariableKind::Parameter {
                        self.parameters.insert(name);
                    }
                }
            }
            file.named[start..].sort_unstable();
            self.scopes.push(ScopeInfo {
                file: number,
                slots: self.slots,
                named: (start as u32, file.named.len() as u32),
                key: own_key,
            });
            self.slots += (scope.variables.len() + 2 + scope.early.len()) as u32;
        }
    }
}

impl Project {
    /// `standard` is how many of the sources are the standard library.
    pub(crate) fn new(
        sources: Vec<Source<FileCode>>,
        standard: usize,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Self {
        let paths = sources.iter().map(|source| &*source.path);
        let mut modules = Modules::new(paths, standard, budget);
        let mut naming = Naming {
            symbols,
            scopes: Vec::new(),
            hashes: Vec::new(),
            first_variables: Vec::new(),
            variable_keys: Vec::new(),
            variables: Vec::new(),
            slots: 0,
            declared: FxHashSet::default(),
            given: FxHashSet::default(),
            parameters: FxHashSet::default(),
            classes_by_name: Vec::new(),
        };
        let package = naming.symbols.package("");
        let mut files = Vec::with_capacity(sources.len());
        let mut module_hashes = Vec::with_capacity(sources.len());
        let mut by_path = FxHashMap::default();
        let mut first = 0;
        let mut has_unknown_file = false;
        for (number, source) in sources.into_iter().enumerate() {
            let is_standard = number < standard;
            let facts = source.facts.filter(FileCode::is_sound);
            let is_known = facts.is_some();
            let code = facts.unwrap_or_else(FileCode::empty);
            let scopes = code.scopes.iter();
            let slots = scopes.map(|scope| scope.variables.len() + scope.early.len() + 1);
            let count = slots.sum::<usize>() + code.names.len() + code.imports.len();
            // Files after the end of the budget are there, but nothing in them.
            let (code, is_known) = match budget.spend(count) {
                true => (code, is_known),
                false => (FileCode::empty(), false),
            };
            has_unknown_file |= !is_known;
            let names = code.names.iter().map(|name| Name::of(name));
            let names = names.collect::<Vec<_>>();
            let exports = code.exports.as_ref().map(|exports| {
                let exports = exports.iter();
                let exports = exports.filter_map(|name| names.get(*name as usize).copied());
                let mut exports = exports.collect::<Vec<_>>();
                exports.sort_unstable();
                exports
            });
            let mut file = File {
                names,
                exports,
                first,
                imports: Vec::with_capacity(code.imports.len()),
                named: Vec::new(),
                is_standard,
                is_known,
                code,
            };
            for import in &file.code.imports {
                let parts = import.parts.iter();
                let parts = parts.map(|(name, _)| file.names.get(*name as usize).copied());
                let parts = parts.map(|name| name.unwrap_or(Name::none()));
                let parts = parts.collect::<Vec<_>>();
                let module = ModuleId(number as u32);
                let mut found = match budget.spend(parts.len()) {
                    true => modules.resolve(module, import.level, &parts, budget),
                    false => vec![Resolved::Missing],
                };
                // `pytest_celery` hands out what belongs to Celery.
                let first = import.parts.first();
                let first = first.and_then(|(name, _)| file.code.names.get(*name as usize));
                if found.first() == Some(&Resolved::Outside)
                    && first.is_some_and(|name| {
                        let mut parts = name.split('_').map(Name::of);
                        name.contains('_') && parts.any(|part| modules.has_package(part))
                    })
                {
                    found.fill(Resolved::Missing);
                }
                file.imports.push(found);
            }
            let key = (!is_standard)
                .then(|| naming.symbols.add(package, Suffix::Namespace, &source.path));
            naming.file(number as u32, &mut file, &source.path, key);
            module_hashes.push(naming.hashes[first as usize]);
            by_path.insert(Name::of(&source.path), ModuleId(number as u32));
            if !is_standard {
                // The names of the modules themselves.
                let parts = source.path.split('/');
                let parts = parts.map(|part| part.split_once('.').map_or(part, |(stem, _)| stem));
                naming.declared.extend(parts.map(Name::of));
                let given = file.code.set_names.iter();
                naming
                    .given
                    .extend(given.filter_map(|name| file.names.get(*name as usize)));
            }
            first += file.code.scopes.len() as u32;
            files.push(file);
        }
        naming.first_variables.push(naming.variables.len() as u32);
        naming.classes_by_name.par_sort_unstable();
        for number in files.len() as u32..modules.len() {
            module_hashes.push(modules.directory_hash(ModuleId(number)));
        }

        let mut classes = vec![NONE; naming.scopes.len()];
        let mut class_scopes = Vec::new();
        for (number, info) in naming.scopes.iter().enumerate() {
            let file = &files[info.file as usize];
            if file.code.scopes[number - file.first as usize].kind == ScopeKind::Class {
                classes[number] = class_scopes.len() as u32;
                class_scopes.push(ScopeId(number as u32));
            }
        }
        let numbers = |hashes: &[u64]| {
            let hashes = hashes.iter().enumerate();
            let hashes = hashes.map(|(number, hash)| (*hash, number as u32));
            // Of several with the same hash the first one counts.
            hashes.rev().collect::<FxHashMap<_, _>>()
        };
        let scopes_by_hash = numbers(&naming.hashes).into_iter();
        let scopes_by_hash = scopes_by_hash.map(|(hash, number)| (hash, ScopeId(number)));
        let modules_by_hash = numbers(&module_hashes).into_iter();
        let modules_by_hash = modules_by_hash.map(|(hash, number)| (hash, ModuleId(number)));

        let standard_module = |path: &str| {
            let module = by_path.get(&Name::of(path)).copied();
            module.unwrap_or(ModuleId(0))
        };
        let find = |path: &str, name: &str| {
            let file = &files[standard_module(path).0 as usize];
            let name = Name::of(name);
            let is_wanted = |scope: &Scope| {
                scope.parent == 0 && file.names.get(scope.name as usize) == Some(&name)
            };
            let found = file.code.scopes.iter().position(is_wanted);
            ScopeId(file.first + found.unwrap_or(0) as u32)
        };
        let known = Known::new(find);
        let types = Types::new(
            naming.hashes,
            module_hashes,
            naming.first_variables.clone(),
            naming.variables,
        );
        let instance = |class| types.one(Atom::Instance(class, List::EMPTY));
        let constants = [
            Ty::UNKNOWN,
            Ty::NONE,
            instance(known.bool_),
            instance(known.int),
            instance(known.float),
            instance(known.complex),
            instance(known.str_),
            instance(known.bytes),
            types.one(Atom::Special(Special::Never)),
            instance(known.slice),
        ];
        let imported = files.iter().flat_map(|file| file.imports.iter().flatten());
        let imported = imported.filter_map(|part| match part {
            Resolved::Module(module) => Some(*module),
            _ => None,
        });
        let changes = Changes::new(&files, &naming.scopes, budget);
        let mut project = Self {
            changes,
            imported: imported.collect(),
            patched: FxHashMap::default(),
            builtins: standard_module("/builtins.pyi"),
            files,
            scopes: naming.scopes,
            modules,
            types,
            known,
            constants,
            values: Values::default(),
            declared: naming.declared,
            given: naming.given,
            parameters: naming.parameters,
            has_unknown_file,
            classes,
            class_scopes,
            classes_by_name: naming.classes_by_name,
            variable_keys: naming.variable_keys,
            first_variables: naming.first_variables,
            by_path,
            scopes_by_hash: scopes_by_hash.collect(),
            modules_by_hash: modules_by_hash.collect(),
        };
        project.patched = project.find_patched(budget);
        project.values = rounds::run(&project, naming.slots, budget);
        project
    }

    /// Finds the variables behind all `object.name = value`. If it is not known what the object
    /// is, all attributes with this name count.
    fn find_patched(&self, budget: &Budget) -> FxHashMap<u32, bool> {
        let mut out = FxHashMap::default();
        let count = self.variable_keys.len();
        if !budget.spend(self.given.len() + count) {
            return out;
        }
        for (class, scope) in self
            .class_scopes
            .iter()
            .map(|class| (class, self.scope(*class)))
        {
            let file = self.file(*class);
            for (variable, number) in scope.variables.iter().zip(0..) {
                let name = file.names.get(variable.name as usize);
                if variable.is_assigned
                    && !variable.is_declared
                    && !file.is_standard
                    && name.is_some_and(|name| self.given.contains(name))
                    && let Some(slot) = self.slot(*class, number)
                {
                    out.insert(slot, false);
                }
            }
        }
        for file in self.files.iter().filter(|file| !file.is_standard) {
            for patch in &file.code.patches {
                let parts = file.imports.get(patch.import as usize);
                let from = parts.and_then(|parts| match patch.is_first {
                    true => parts.get(1),
                    false => parts.last(),
                });
                let Some(Resolved::Module(mut module)) = from.copied() else {
                    continue;
                };
                let name = |name: u32| file.names.get(name as usize).copied();
                let is_module = budget.spend(1 + patch.path.len())
                    && patch.path.iter().all(|part| {
                        let inner =
                            name(*part).and_then(|part| self.modules.submodule(module, part));
                        match inner {
                            Some(Resolved::Module(inner)) => module = inner,
                            _ => return false,
                        }
                        true
                    });
                if is_module
                    && let Some(scope) = self.module_scope(module)
                    && !self.is_standard(scope)
                    && let Some(number) = name(patch.name).and_then(|name| self.find(scope, name))
                    && let Some(slot) = self.slot(scope, number)
                {
                    let variable = self.scope(scope).variables[number as usize];
                    out.insert(slot, !variable.is_assigned);
                }
            }
        }
        out
    }

    pub(crate) fn constant(&self, value: Const) -> Ty {
        self.constants[value as usize]
    }

    pub(crate) fn file(&self, scope: ScopeId) -> &File {
        &self.files[self.scopes[scope.0 as usize].file as usize]
    }

    /// The code that others can notice of a scope.
    pub(crate) fn scope(&self, id: ScopeId) -> &Scope {
        let file = self.file(id);
        &file.code.scopes[(id.0 - file.first) as usize]
    }

    pub(crate) fn parent(&self, id: ScopeId) -> Option<ScopeId> {
        let parent = self.scope(id).parent;
        (parent != NONE).then(|| ScopeId(self.file(id).first + parent))
    }

    /// The first scope of those that define the same thing.
    pub(crate) fn head(&self, id: ScopeId) -> ScopeId {
        ScopeId(self.file(id).first + self.scope(id).head)
    }

    pub(crate) fn is_standard(&self, id: ScopeId) -> bool {
        self.file(id).is_standard
    }

    pub(crate) fn is_class(&self, id: ScopeId) -> bool {
        self.classes[id.0 as usize] != NONE
    }

    pub(crate) fn module_of_scope(&self, id: ScopeId) -> ModuleId {
        ModuleId(self.scopes[id.0 as usize].file)
    }

    pub(crate) fn module_at(&self, path: Name) -> Option<ModuleId> {
        self.by_path.get(&path).copied()
    }

    pub(crate) fn module_scope(&self, module: ModuleId) -> Option<ScopeId> {
        let file = self.files.get(module.0 as usize)?;
        Some(ScopeId(file.first))
    }

    pub(crate) fn scope_of_hash(&self, hash: u64) -> Option<ScopeId> {
        self.scopes_by_hash.get(&hash).copied()
    }

    pub(crate) fn module_of_hash(&self, hash: u64) -> Option<ModuleId> {
        self.modules_by_hash.get(&hash).copied()
    }

    /// The symbol of a definition, if it is not from the standard library.
    pub(crate) fn key(&self, target: Target) -> Option<Key> {
        match target {
            Target::Scope(scope) => self.scopes.get(scope.0 as usize)?.key,
            Target::Variable(id) => {
                let first = self.first_variables.get(id.scope.0 as usize..)?;
                let [first, end, ..] = first else {
                    return None;
                };
                let keys = self.variable_keys.get(*first as usize..*end as usize)?;
                *keys.get(id.number as usize)?
            }
            Target::Module(module) => {
                let scope = self.module_scope(module)?;
                self.scopes.get(scope.0 as usize)?.key
            }
            Target::Open | Target::Absent => None,
        }
    }

    /// Whether something is in the project. That does not mean that it has a symbol.
    pub(crate) fn is_ours(&self, target: Target) -> bool {
        match target {
            Target::Scope(scope) => !self.is_standard(scope),
            Target::Variable(id) => !self.is_standard(id.scope),
            Target::Module(module) => !self.modules.is_standard(module),
            Target::Open => true,
            Target::Absent => false,
        }
    }

    /// The name of a class or function.
    pub(crate) fn name_of(&self, id: ScopeId) -> Name {
        let names = &self.file(id).names;
        let name = names.get(self.scope(id).name as usize).copied();
        name.unwrap_or(Name::none())
    }

    /// The variable of a module or class with a name.
    pub(crate) fn find(&self, scope: ScopeId, name: Name) -> Option<u32> {
        let info = &self.scopes[scope.0 as usize];
        let named = &self.files[info.file as usize].named;
        let named = &named[info.named.0 as usize..info.named.1 as usize];
        let place = named.partition_point(|(other, _)| *other < name);
        let (found, variable) = named.get(place)?;
        (*found == name).then_some(*variable)
    }

    pub(crate) fn slot(&self, scope: ScopeId, variable: u32) -> Option<u32> {
        let count = self.scope(scope).variables.len() as u32;
        (variable < count).then(|| self.scopes[scope.0 as usize].slots + variable)
    }

    /// The value of a definition with all its decorators, or the metaclass of a class.
    pub(crate) fn value_slot(&self, scope: ScopeId) -> u32 {
        self.scopes[scope.0 as usize].slots + self.scope(scope).variables.len() as u32
    }

    /// The result of a function, or the bases of a class.
    pub(crate) fn result_slot(&self, scope: ScopeId) -> u32 {
        self.value_slot(scope) + 1
    }

    /// What a variable around a scope held where the scope is defined. `number` is its place in
    /// [`Scope::early`].
    pub(crate) fn early_slot(&self, scope: ScopeId, number: u32) -> Option<u32> {
        let count = self.scope(scope).early.len() as u32;
        (number < count).then(|| self.result_slot(scope) + 1 + number)
    }

    /// Whether anything in the project can have a name. The name of an argument can mean a parameter,
    /// but also something else, such as a field in `create(title=text)`.
    pub(crate) fn declares(&self, name: Name, is_keyword: bool) -> bool {
        self.has_unknown_file
            || self.declared.contains(&name)
            || self.given.contains(&name)
            || is_keyword && self.parameters.contains(&name)
    }

    pub(crate) fn class_number(&self, id: ScopeId) -> Option<usize> {
        let number = self.classes.get(id.0 as usize)?;
        (*number != NONE).then_some(*number as usize)
    }

    /// The classes of the project that bind a name.
    pub(crate) fn classes_with(&self, name: Name) -> &[(Name, ScopeId)] {
        let all = &self.classes_by_name;
        let first = all.partition_point(|(other, _)| *other < name);
        let end = all.partition_point(|(other, _)| *other <= name);
        &all[first..end]
    }

    /// The number that stands for a class among what code reads.
    pub(crate) fn class_reading(&self, number: usize) -> u32 {
        u32::MAX - number as u32
    }

    /// All slots of a file.
    fn slots_of(&self, module: ModuleId) -> std::ops::Range<u32> {
        let file = &self.files[module.0 as usize];
        let last = ScopeId(file.first + file.code.scopes.len() as u32 - 1);
        let end = self.result_slot(last) + 1 + self.scope(last).early.len() as u32;
        self.scopes[file.first as usize].slots..end
    }

    fn scope_of_slot(&self, slot: u32) -> ScopeId {
        // Every scope has its slots in one row.
        let scopes = self.scopes.partition_point(|scope| scope.slots <= slot);
        ScopeId(scopes.saturating_sub(1) as u32)
    }

    // Classes.

    /// Classes whose own code now says something else about their bases.
    fn changed_classes(&self, changed: &[u32]) -> Vec<usize> {
        let numbers = changed.iter().filter_map(|slot| {
            let class = self.scope_of_slot(*slot);
            let is_wanted = [self.value_slot(class), self.result_slot(class)].contains(slot);
            self.class_number(class).filter(|_| is_wanted)
        });
        let mut numbers = numbers.collect::<Vec<_>>();
        numbers.dedup();
        numbers
    }

    /// Every class with each of its direct bases, sorted by the base.
    fn classes_below(&self, values: &Values) -> Vec<(usize, usize)> {
        let numbers = (0..self.class_scopes.len()).into_par_iter();
        let below = numbers.with_min_len(256).flat_map_iter(|number| {
            let slot = self.result_slot(self.class_scopes[number]);
            let atoms = self.types.atoms(values.slots[slot as usize].ty).iter();
            let bases = atoms.filter_map(|atom| match atom {
                Atom::Tuple(bases) => Some(self.types.parts(*bases)),
                _ => None,
            });
            let atoms = bases.flatten().flat_map(|ty| self.types.atoms(*ty));
            let bases = atoms.filter_map(|atom| match atom {
                Atom::Class(class, _) => self.class_number(*class),
                _ => None,
            });
            // `class Name(Name)` can have the name from before as well.
            let bases = bases.filter(move |base| *base != number);
            bases.map(move |base| (base, number))
        });
        let mut below = below.collect::<Vec<_>>();
        below.par_sort_unstable();
        below.dedup();
        below
    }

    /// Finds out about these classes and all below them, each after its bases. Returns those for
    /// which something is different now.
    fn settle_classes(
        &self,
        values: &mut Values,
        mut waiting: Vec<usize>,
        budget: &Budget,
    ) -> Vec<usize> {
        if waiting.is_empty() {
            return waiting;
        }
        let below = self.classes_below(values);
        if !budget.spend(self.class_scopes.len() + below.len()) {
            return Vec::new();
        }
        let classes_below = |base: usize| {
            let first = below.partition_point(|(other, _)| *other < base);
            let all = below[first..].iter();
            all.take_while(move |(other, _)| *other == base)
                .map(|(_, class)| *class)
        };
        // How many of its bases have to come before a class.
        let mut open_bases = waiting
            .iter()
            .map(|class| (*class, 0))
            .collect::<FxHashMap<_, _>>();
        while let Some(base) = waiting.pop() {
            for class in classes_below(base) {
                let count = open_bases.entry(class).or_insert_with(|| {
                    waiting.push(class);
                    0
                });
                *count += 1;
            }
        }
        let ready = open_bases.iter().filter(|(_, count)| **count == 0);
        let mut ready = ready.map(|(class, _)| *class).collect::<Vec<_>>();
        let mut changed = Vec::new();
        while !open_bases.is_empty() {
            let is_circle = ready.is_empty();
            if is_circle {
                // Nobody knows the bases of classes that are above themselves.
                ready.extend(open_bases.keys());
            }
            let infos = ready
                .par_iter()
                .with_min_len(16)
                .map(|number| match is_circle {
                    true => (self.open_class(self.class_scopes[*number]), 1),
                    false => self.class_info(values, self.class_scopes[*number]),
                });
            let infos = infos.collect::<Vec<_>>();
            let steps = infos.iter().map(|(_, steps)| *steps).sum::<usize>();
            if !budget.spend(steps) {
                break;
            }
            let mut next = Vec::new();
            for (number, (info, _)) in ready.iter().zip(infos) {
                open_bases.remove(number);
                if values.classes[*number] != info {
                    values.classes[*number] = info;
                    changed.push(*number);
                }
                for class in classes_below(*number) {
                    if let Some(count) = open_bases.get_mut(&class) {
                        *count -= 1;
                        if *count == 0 {
                            next.push(class);
                        }
                    }
                }
            }
            ready = next;
        }
        changed.sort_unstable();
        changed
    }

    /// A class with bases that nobody knows.
    fn open_class(&self, class: ScopeId) -> ClassInfo {
        ClassInfo {
            order: vec![(class, List::EMPTY), (self.known.object, List::EMPTY)],
            gap: Some(Gap { place: 1, class }),
            is_magic: true,
            ..ClassInfo::default()
        }
    }

    /// The bases that the code names, and how many of them come before the first that is not known.
    fn direct_bases(
        &self,
        values: &Values,
        class: ScopeId,
    ) -> (Vec<(ScopeId, List)>, Option<usize>) {
        let mut out = Vec::new();
        let mut gap = None;
        let add = |out: &mut Vec<(ScopeId, List)>, base, arguments| {
            if out.iter().all(|(other, _)| *other != base) {
                out.push((base, arguments));
            }
        };
        let bases = values.slots[self.result_slot(class) as usize].ty;
        for atom in self.types.atoms(bases) {
            let Atom::Tuple(bases) = atom else {
                gap = Some(0);
                continue;
            };
            for base in self.types.parts(*bases) {
                let atoms = self.types.atoms(*base);
                let before = out.len();
                let mut is_open = atoms.is_empty();
                for atom in atoms {
                    match *atom {
                        Atom::Class(base, arguments) if self.is_class(base) => {
                            add(&mut out, base, arguments);
                        }
                        Atom::Form(ty) => {
                            // `tuple[int, str]`
                            for atom in self.types.atoms(ty) {
                                match atom {
                                    Atom::Tuple(_) => {
                                        add(&mut out, self.known.tuple, List::EMPTY);
                                    }
                                    _ => is_open = true,
                                }
                            }
                        }
                        _ => is_open = true,
                    }
                }
                if out.len() > before + 1 || atoms.len() > 1 && atoms.contains(&Atom::Unknown) {
                    // Nobody knows which of them it is.
                    gap = gap.or(Some(before));
                }
                if is_open {
                    gap = gap.or(Some(out.len()));
                }
            }
        }
        (out, gap)
    }

    /// The type parameters of a class: those in the brackets after its name or after `Generic`, or
    /// all in the order in which its bases use them.
    fn class_parameters(&self, class: ScopeId, bases: &[(ScopeId, List)]) -> Vec<VariableId> {
        let scope = self.scope(class);
        let own = scope.variables.iter().enumerate();
        let own = own.filter(|(_, variable)| variable.kind == VariableKind::TypeParameter);
        let own = own.map(|(number, _)| VariableId {
            scope: class,
            number: number as u32,
        });
        let mut out = own.take(16).collect::<Vec<_>>();
        if !out.is_empty() {
            return out;
        }
        let is_list = |base: &&(ScopeId, List)| {
            (base.0 == self.known.generic || base.0 == self.known.protocol) && base.1 != List::EMPTY
        };
        let mut waiting = Vec::new();
        match bases.iter().find(is_list) {
            Some((_, arguments)) => waiting.extend(self.types.parts(*arguments)),
            None => {
                let arguments = bases
                    .iter()
                    .map(|(_, arguments)| self.types.parts(*arguments));
                waiting.extend(arguments.flatten());
            }
        }
        waiting.reverse();
        // Types are at most a few levels deep, but they can be wide.
        for _ in 0..1_000 {
            let Some(ty) = waiting.pop() else {
                break;
            };
            if !self.types.is_generic(ty) {
                continue;
            }
            for atom in self.types.atoms(ty) {
                match *atom {
                    Atom::Variable(variable, ..) => {
                        if !out.contains(&variable) && out.len() < 16 {
                            out.push(variable);
                        }
                    }
                    Atom::Instance(_, list)
                    | Atom::Class(_, list)
                    | Atom::Tuple(list)
                    | Atom::Callable(list) => {
                        waiting.extend(self.types.parts(list).iter().rev());
                    }
                    Atom::Form(ty) => waiting.push(ty),
                    _ => {}
                }
            }
        }
        out
    }

    /// Puts together what is known about a class from its own code and from what its bases were
    /// known to be. Also returns how many steps it took.
    fn class_info(&self, values: &Values, class: ScopeId) -> (ClassInfo, usize) {
        let (bases, own_gap) = self.direct_bases(values, class);
        let parameters = self.class_parameters(class, &bases);
        let own = parameters.iter().map(|variable| {
            self.types
                .one(Atom::Variable(*variable, Form::Instance, Ty::NEVER))
        });
        let own = self.types.list(&own.collect::<Vec<_>>());

        let named = values.slots[self.value_slot(class) as usize].ty;
        let (mut metaclass, mut is_magic) = match self.types.atoms(named) {
            [] => (None, false),
            [Atom::Class(class, _)] => (Some(*class), false),
            _ => (None, true),
        };
        let mut is_unclear = false;
        let plain = [
            self.known.type_,
            self.known.abstract_meta,
            self.known.enum_meta,
        ];
        // Type arguments of all bases, seen from the class itself.
        let mut arguments = FxHashMap::from_iter([(class, own)]);
        let mut lists = Vec::with_capacity(bases.len() + 1);
        let mut gaps = Vec::new();
        let mut steps = 64;
        for (base, given) in &bases {
            let info = self.class_number(*base);
            let Some(info) = info.and_then(|number| values.classes.get(number)) else {
                continue;
            };
            is_magic |= info.is_magic;
            // One of its own is below those of the bases, as Python wants it.
            if named == Ty::NEVER {
                metaclass = match (metaclass, info.metaclass) {
                    (Some(one), Some(other)) if one != other && !plain.contains(&other) => {
                        is_unclear |= !plain.contains(&one);
                        Some(other)
                    }
                    (one, other) => one.or(other),
                };
            }
            let given = self.types.parts(*given);
            let map = info.parameters.iter().enumerate().map(|(place, variable)| {
                let ty = given.get(place).copied().unwrap_or(Ty::UNKNOWN);
                (*variable, ty)
            });
            let map = map.collect::<Vec<_>>();
            for (above, list) in &info.order {
                arguments.entry(*above).or_insert_with(|| {
                    let parts = self.types.parts(*list).iter();
                    let parts = parts.map(|ty| self.replace_variables(*ty, &map));
                    let parts = parts.collect::<Vec<_>>();
                    steps += 1 + parts.len() * 16;
                    self.types.list(&parts)
                });
            }
            let mut list = info
                .order
                .iter()
                .map(|(class, _)| *class)
                .collect::<Vec<_>>();
            if let Some(gap) = info.gap {
                list.insert(gap.place as usize, gap.stand_in());
                gaps.push(gap);
            }
            lists.push(list);
        }
        let mut list = bases.iter().map(|(base, _)| *base).collect::<Vec<_>>();
        if let Some(place) = own_gap {
            let gap = Gap {
                place: place as u32,
                class,
            };
            list.insert(place, gap.stand_in());
            gaps.push(gap);
        }
        lists.push(list);
        let object = self.known.object;
        for list in &mut lists {
            list.retain(|class| *class != object);
        }
        let mut order = vec![class];
        let is_impossible = merge(&lists, &mut order);
        steps += lists.iter().map(Vec::len).sum::<usize>() + order.len() * lists.len();
        if order.len() > MAX_BASES {
            return (self.open_class(class), steps);
        }
        // Only the first base that is not known makes a difference.
        let mut gap = is_impossible.then_some(Gap { place: 1, class });
        let mut place = 0;
        order.retain(|class| {
            let found = gaps.iter().find(|gap| gap.stand_in() == *class);
            if let Some(found) = found {
                gap = gap.or(Some(Gap { place, ..*found }));
            }
            place += u32::from(found.is_none());
            found.is_none()
        });
        if class != object {
            order.push(object);
        }
        let order = order.into_iter().map(|class| {
            let list = arguments.get(&class).copied();
            (class, list.unwrap_or(List::EMPTY))
        });
        let order = order.collect::<Vec<_>>();
        let metaclass = metaclass.filter(|_| !is_unclear);
        let info = ClassInfo {
            is_enum: order
                .iter()
                .any(|(base, _)| *base == self.known.enumeration),
            is_magic: is_magic
                || is_unclear
                || gap.is_some()
                || metaclass.is_some_and(|class| !plain.contains(&class)),
            order,
            parameters,
            metaclass,
            gap,
        };
        (info, steps)
    }

    /// Puts types in the place of type variables.
    pub(crate) fn replace_variables(&self, ty: Ty, map: &[(VariableId, Ty)]) -> Ty {
        let types = &self.types;
        if !types.is_generic(ty) {
            return ty;
        }
        let list = |list: List| {
            let parts = types.parts(list).iter();
            let parts = parts.map(|ty| self.replace_variables(*ty, map));
            types.list(&parts.collect::<Vec<_>>())
        };
        let mut out = Ty::NEVER;
        for atom in types.atoms(ty) {
            let new = match *atom {
                Atom::Variable(variable, form, _) => {
                    let found = map.iter().find(|(other, _)| *other == variable);
                    match (found, form) {
                        (Some((_, ty)), Form::Instance) => *ty,
                        (Some((_, ty)), Form::Class) => crate::infer::class_form(types, *ty),
                        _ => types.one(*atom),
                    }
                }
                Atom::Instance(class, arguments) => {
                    types.one(Atom::Instance(class, list(arguments)))
                }
                Atom::Class(class, arguments) => types.one(Atom::Class(class, list(arguments))),
                Atom::Tuple(parts) => types.one(Atom::Tuple(list(parts))),
                Atom::Callable(parts) => types.one(Atom::Callable(list(parts))),
                Atom::Form(ty) => types.one(Atom::Form(self.replace_variables(ty, map))),
                _ => types.one(*atom),
            };
            out = types.join(out, new);
        }
        out
    }

    // Modules.

    /// What a name leads to in a module, also through imports with a star. `read` gets the slots
    /// that this depends on. Also returns how many modules were looked at.
    pub(crate) fn exported(
        &self,
        values: &Values,
        module: ModuleId,
        name: Name,
        read: &mut dyn FnMut(u32),
    ) -> (Exported, usize) {
        let found = |binding| Exported::Found(binding);
        let submodule = self.modules.submodule(module, name);
        let inner = submodule.map(|module| match module {
            Resolved::Module(module) => self.module_binding(module),
            _ => Binding::UNKNOWN,
        });
        let mut sometimes = None;
        let (mut starred, mut steps) = match self.files.get(module.0 as usize) {
            Some(file) if !file.is_known => (Exported::Open, 1),
            Some(file) => {
                let scope = ScopeId(file.first);
                if let Some(variable) = self.find(scope, name)
                    && let Some(slot) = self.slot(scope, variable)
                {
                    read(slot);
                    let (binding, can_be_absent) = self.present(values.slots[slot as usize]);
                    if let Some(Resolved::Module(inner)) = submodule
                        && self.is_replaced_by(file, binding, inner)
                    {
                        return (Exported::Open, 1 + file.imports.len());
                    }
                    if !can_be_absent {
                        return (found(binding), 1);
                    }
                    sometimes = (binding != Binding::NOTHING).then_some(binding);
                }
                self.starred(values, module, name, read)
            }
            None => (Exported::Nothing, 1),
        };
        if !matches!(starred, Exported::Found(_))
            && let Some(stub) = self.modules.stub(module)
        {
            let (found, more) = self.exported(values, stub, name, read);
            steps += more;
            if matches!(found, Exported::Found(_)) {
                starred = found;
            }
        }
        let other = match (starred, inner) {
            (Exported::Maybe(_), Some(_)) => Exported::Open,
            (Exported::Found(binding) | Exported::Maybe(binding), _) => found(binding),
            (_, None) => starred,
            (_, Some(inner)) => found(inner),
        };
        let out = match (sometimes, other) {
            (None, other) => other,
            (Some(own), Exported::Found(other)) => found(self.join_bindings(own, other)),
            (Some(_), Exported::Open) => Exported::Open,
            (Some(own), _) => found(own),
        };
        (out, steps)
    }

    /// Whether an import of a module that is in a package replaced what the package has under the
    /// same name. The package itself knows that if it imports the module.
    fn is_replaced_by(&self, file: &File, own: Binding, inner: ModuleId) -> bool {
        let is_inner = |part: Option<&Resolved>| part == Some(&Resolved::Module(inner));
        own != Binding::NOTHING
            && self.imported.contains(&inner)
            && !self
                .types
                .targets(own.sources)
                .contains(&Target::Module(inner))
            && !file.imports.iter().any(|parts| is_inner(parts.last()))
    }

    /// A value without the possibility that there is none, and whether there was one.
    fn present(&self, binding: Binding) -> (Binding, bool) {
        let (sources, can_be_absent) = self.types.present(binding.sources);
        (Binding { sources, ..binding }, can_be_absent)
    }

    fn join_bindings(&self, one: Binding, other: Binding) -> Binding {
        Binding {
            ty: self.types.join(one.ty, other.ty),
            sources: self.types.join_sources(one.sources, other.sources),
        }
    }

    pub(crate) fn module_binding(&self, module: ModuleId) -> Binding {
        Binding {
            ty: self.types.one(Atom::Module(module)),
            sources: self.types.sources(&[Target::Module(module)]),
        }
    }

    /// What a name leads to that a module only has from imports with a star.
    pub(crate) fn starred(
        &self,
        values: &Values,
        module: ModuleId,
        name: Name,
        read: &mut dyn FnMut(u32),
    ) -> (Exported, usize) {
        match self.files.get(module.0 as usize) {
            Some(file) if !file.is_known || file.code.stars.len() > MAX_STAR_STEPS => {
                (Exported::Open, 1)
            }
            Some(file) => self.search_stars(values, stars_of(file, 0, 0).collect(), name, read),
            None => (Exported::Nothing, 1),
        }
    }

    /// What an import of a module with a star brings under a name.
    pub(crate) fn passed_on(
        &self,
        values: &Values,
        module: ModuleId,
        name: Name,
        read: &mut dyn FnMut(u32),
    ) -> (Exported, usize) {
        let from = Resolved::Module(module);
        self.search_stars(values, vec![Star { from, floor: 0 }], name, read)
    }

    /// Looks for a name in imports with a star. The last one that has it counts, and those before
    /// it only count as well if it does not always happen.
    fn search_stars(
        &self,
        values: &Values,
        mut waiting: Vec<Star>,
        name: Name,
        read: &mut dyn FnMut(u32),
    ) -> (Exported, usize) {
        let mut seen = Vec::new();
        let mut found = None;
        // How many modules have the name, and whether one of them does not always have it.
        let mut count = 0;
        let mut is_unclear = false;
        let mut is_outside = false;
        let mut steps = waiting.len();
        while let Some(Star { from, floor }) = waiting.pop() {
            let module = match from {
                Resolved::Module(module) => module,
                Resolved::Outside => {
                    is_outside = true;
                    continue;
                }
                // It could have the name.
                Resolved::Missing if name.is_hidden => continue,
                Resolved::Missing => return (Exported::Open, steps),
            };
            if seen.contains(&module) {
                continue;
            }
            steps += 1 + seen.len() / 16;
            if seen.len() >= MAX_STARS {
                return (Exported::Open, steps);
            }
            seen.push(module);
            let Some(file) = self.files.get(module.0 as usize) else {
                continue;
            };
            if !file.is_known {
                return (Exported::Open, steps);
            }
            let Some(is_certain) = self.is_exported(file, name) else {
                continue;
            };
            let scope = ScopeId(file.first);
            if let Some(variable) = self.find(scope, name)
                && let Some(slot) = self.slot(scope, variable)
            {
                read(slot);
                let (binding, can_be_absent) = self.present(values.slots[slot as usize]);
                if binding != Binding::NOTHING || !can_be_absent {
                    found = Some(self.join_bindings(found.unwrap_or(Binding::NOTHING), binding));
                    count += 1;
                    if is_certain && !can_be_absent {
                        waiting.truncate(floor);
                        continue;
                    }
                }
                is_unclear = true;
            }
            is_unclear |= !is_certain;
            steps += file.code.stars.len();
            if steps > MAX_STAR_STEPS {
                return (Exported::Open, steps);
            }
            waiting.extend(stars_of(file, waiting.len(), floor));
        }
        let out = match (found, is_outside) {
            (Some(_), _) if is_unclear && count > 1 => Exported::Open,
            (Some(binding), _) if is_unclear => Exported::Maybe(binding),
            (Some(binding), _) => Exported::Found(binding),
            (None, true) => Exported::Outside,
            (None, false) => Exported::Nothing,
        };
        (out, steps)
    }

    /// Whether an import with a star takes a name if the module has it. `Some(false)` says that it
    /// can.
    fn is_exported(&self, file: &File, name: Name) -> Option<bool> {
        let is_there = match &file.exports {
            _ if file.code.has_open_exports => return Some(false),
            Some(names) => names.binary_search(&name).is_ok(),
            None => !name.is_hidden,
        };
        is_there.then_some(true)
    }

    /// The slot of a name that every module has.
    pub(crate) fn builtin(&self, name: Name) -> Option<u32> {
        let scope = self.module_scope(self.builtins)?;
        // The names with an underscore are only there to describe the others.
        let is_real = !name.is_hidden || name.is_special;
        let variable = self.find(scope, name).filter(|_| is_real)?;
        self.slot(scope, variable)
    }
}

/// An import with a star in a list of those that can have a name.
struct Star {
    from: Resolved,
    /// How many of those before it still count if it has the name.
    floor: usize,
}

/// The imports with a star in a file, for a list with `count` others. `floor` is what hides the
/// others if one of them always happens.
fn stars_of(file: &File, count: usize, floor: usize) -> impl Iterator<Item = Star> {
    let stars = file.code.stars.iter().zip(count..);
    stars.map(move |((import, is_certain), place)| {
        let import = file.imports.get(*import as usize);
        let from = import.and_then(|parts| parts.last()).copied();
        Star {
            from: from.unwrap_or(Resolved::Missing),
            floor: if *is_certain { floor } else { place },
        }
    })
}

/// What a module has under a name.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Exported {
    Found(Binding),
    /// An import with a star can bring it, but that is not certain.
    Maybe(Binding),
    /// It can come from an import with a star that leads out of the repository.
    Outside,
    /// It can come from something in the project that is not known.
    Open,
    Nothing,
}

/// Merges orders so that every class comes before its own bases, as Python does. Returns true if
/// that is impossible. Then the first list wins, because the order does not matter for code that
/// Python refuses.
fn merge(lists: &[Vec<ScopeId>], out: &mut Vec<ScopeId>) -> bool {
    // Where each list goes on, and how often a class is still behind the front of a list.
    let mut places = vec![0; lists.len()];
    let mut behind = FxHashMap::<ScopeId, u32>::default();
    for class in lists.iter().flat_map(|list| list.iter().skip(1)) {
        *behind.entry(*class).or_default() += 1;
    }
    let mut done = FxHashSet::default();
    done.extend(out.iter().copied());
    while out.len() <= MAX_BASES {
        let front = |list: usize, places: &[usize]| lists[list].get(places[list]).copied();
        // A class that has itself as a base is already there.
        for list in 0..lists.len() {
            while front(list, &places).is_some_and(|class| done.contains(&class)) {
                places[list] += 1;
                if let Some(class) = front(list, &places)
                    && let Some(count) = behind.get_mut(&class)
                {
                    *count = count.saturating_sub(1);
                }
            }
        }
        let mut fronts = (0..lists.len()).filter_map(|list| front(list, &places));
        let good = fronts.find(|class| behind.get(class).copied().unwrap_or(0) == 0);
        let next = good.or_else(|| (0..lists.len()).find_map(|list| front(list, &places)));
        let Some(next) = next else {
            return false;
        };
        done.insert(next);
        out.push(next);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_library_has_the_classes_that_the_code_knows() {
        for (path, name) in Known::CLASSES {
            let file = crate::LIBRARY.iter().find(|(other, _)| other == path);
            let (_, text) = file.expect("a file of the library");
            let is_there = ["class", "def"].iter().any(|kind| {
                let start = format!("{kind} {name}");
                text.lines()
                    .filter_map(|line| line.strip_prefix(&start))
                    .any(|rest| rest.starts_with(['(', ':', '[']))
            });
            assert!(is_there, "{name} is not in {path}");
        }
    }
}
