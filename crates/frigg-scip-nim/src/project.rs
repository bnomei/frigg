//! Indexes Nim modules, symbol visibility and types for cross-file resolution.

use std::sync::Arc;

use frigg_scip::{Budget, Key, Name, Source, Suffix, Symbols, stored, written};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::engine::Engine;
use crate::facts::{
    Body, Choice, Declared, Facts, Ident, Item, RoutineKind, TupleField, TypeCode, What, excludes,
    is_certain, name_of,
};
use crate::library::PLACE;
use crate::modules::{Found, Modules, Place};
use crate::types::{Basic, Decl, Id, Meaning, Member, Nominal, Ty};

/// Shared sentinel for modules outside the project.
const OUTSIDE: u32 = u32::MAX;

stored! {
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        /// The requesting file's own declarations.
        File(Name),
        /// Visible declarations excluding the file's own.
        Names { file: Name, name: Name },
        /// Qualified lookup with caller-specific visibility.
        Exported { module: Name, reach: Reach, name: Name },
        /// Module lookup by local name or alias.
        Module { file: Name, name: Name },
        /// Module lookup by import path.
        Import { file: Name, path: Name },
        /// A single, unconditional package import binds this name in this file.
        PackageAlias { file: Name, name: Name, path: Name },
        Type(Key),
        /// Field or enum value of a specific type.
        Member { of: Key, name: Name },
        /// Member lookup across all types.
        IsMember(Name),
        /// Implicit conversions available to the file.
        Converters(Name),
        /// Repository overloads, excluding the standard library.
        Routines(Name),
        /// With an argument count, check only potential local overloads.
        HasOther { of: Key, name: Name, arguments: Option<u32> },
    }

    /// Visibility for `module.name`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Reach {
        /// Public declarations, including re-exports.
        Exported,
        /// `import module {.all.}` includes private declarations.
        All,
        /// The module's own declarations, regardless of visibility.
        Own,
    }
}

written! {
    #[derive(Debug, Clone)]
    pub enum Answer<'p> {
        File(FileAnswer<'p>),
        Names(NamesAnswer<'p>),
        /// `None` denotes a module outside the project.
        Module(Option<ModuleAnswer>),
        Type(&'p Decl),
        Member(&'p Member),
        Yes,
    }

    #[derive(Debug, Clone, Copy)]
    pub(crate) struct FileAnswer<'p> {
        pub module: Key,
        /// Enclosing module path, which may differ from an included file's path.
        pub home: Name,
        /// Modules sharing files grant access to private fields.
        pub friends: &'p [Name],
        /// One for each declared name, in the order of [`Item::names`].
        pub keys: &'p [Key],
        /// Item declarations followed by enum values.
        pub decls: &'p [Decl],
        /// Unreadable files may introduce arbitrary names.
        pub is_incomplete: bool,
    }

    #[derive(Debug, Clone)]
    pub(crate) struct NamesAnswer<'p> {
        pub decls: Arc<[&'p Decl]>,
        /// External modules or the candidate limit prevent exhaustive lookup.
        pub is_open: bool,
        /// The project declares this name or contains unreadable files.
        pub exists: bool,
        /// Declarations visible only under a `when` condition.
        pub maybe: Arc<[Id]>,
    }

    #[derive(Debug, Clone, Copy)]
    pub(crate) struct ModuleAnswer {
        pub key: Key,
        pub path: Name,
        pub is_library: bool,
        pub reach: Reach,
    }
}

/// Leave a name open rather than repeatedly scanning oversized candidate sets.
const MAX_SAME: usize = 2_000;

/// Name filter for an import or re-export.
#[derive(Debug, Clone, PartialEq)]
enum Access {
    All,
    Only(Arc<FxHashSet<Name>>),
    Except(Arc<FxHashSet<Name>>),
}

impl Access {
    fn of(choice: &Choice) -> Self {
        match choice {
            Choice::All => Self::All,
            Choice::Only(names) => Self::Only(Arc::new(names.iter().copied().collect())),
            Choice::Except(names) => Self::Except(Arc::new(names.iter().copied().collect())),
        }
    }

    fn allows(&self, name: Name) -> bool {
        match self {
            Self::All => true,
            Self::Only(names) => names.contains(&name),
            Self::Except(names) => !names.contains(&name),
        }
    }

    fn size(&self) -> usize {
        match self {
            Self::All => 0,
            Self::Only(names) | Self::Except(names) => names.len(),
        }
    }

    fn or(&self, other: &Self) -> Self {
        let both = |one: &FxHashSet<Name>, other: &FxHashSet<Name>| one | other;
        match (self, other) {
            (Self::All, _) | (_, Self::All) => Self::All,
            (Self::Only(one), Self::Only(other)) => Self::Only(Arc::new(both(one, other))),
            (Self::Except(one), Self::Except(other)) => Self::Except(Arc::new(&**one & &**other)),
            (Self::Except(except), Self::Only(only)) | (Self::Only(only), Self::Except(except)) => {
                Self::Except(Arc::new(&**except - &**only))
            }
        }
    }

    fn and(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::All, access) | (access, Self::All) => access.clone(),
            (Self::Only(one), Self::Only(other)) => Self::Only(Arc::new(&**one & &**other)),
            (Self::Except(one), Self::Except(other)) => Self::Except(Arc::new(&**one | &**other)),
            (Self::Except(except), Self::Only(only)) | (Self::Only(only), Self::Except(except)) => {
                Self::Only(Arc::new(&**only - &**except))
            }
        }
    }
}

/// Visibility filters sorted by module ID for binary search.
#[derive(Debug, Clone, Default)]
struct Visible {
    all: Vec<(u32, Access)>,
    /// Unconditional access for modules whose visibility depends on `when`.
    certain: Vec<(u32, Option<Access>)>,
}

impl Visible {
    fn access(&self, module: u32) -> Option<&Access> {
        let place = self
            .all
            .binary_search_by_key(&module, |(module, _)| *module);
        place.ok().map(|place| &self.all[place].1)
    }

    /// `Some(None)` means the entire module is conditional.
    fn reduced(&self, module: u32) -> Option<Option<&Access>> {
        let place = self
            .certain
            .binary_search_by_key(&module, |(module, _)| *module);
        place.ok().map(|place| self.certain[place].1.as_ref())
    }

    fn is_maybe(&self, module: u32, name: Name) -> bool {
        let certain = self.reduced(module);
        certain.is_some_and(|access| !access.is_some_and(|access| access.allows(name)))
    }
}

#[derive(Debug, Clone)]
struct Shown {
    target: u32,
    access: Access,
    with_private: bool,
    is_maybe: bool,
}

impl Shown {
    fn new(target: u32, access: Access, is_maybe: bool) -> Self {
        Self {
            target,
            access,
            with_private: false,
            is_maybe,
        }
    }

    fn all(target: u32) -> Self {
        Self::new(target, Access::All, false)
    }
}

#[derive(Debug)]
struct File {
    path: Box<str>,
    key: Key,
    /// Root module file, or this file if indexed independently.
    root: u32,
    /// Including file and `include` statement index.
    included_by: Option<(u32, u32)>,
    /// Conditional inclusion via `when`.
    is_maybe: bool,
    is_library: bool,
    is_used: bool,
    is_known: bool,
    facts: Facts,
    imports: Vec<Found>,
    includes: Vec<Found>,
    /// Resolved `import` and `include` paths.
    targets: FxHashMap<Name, Found>,
    keys: Vec<Key>,
    decls: Vec<Decl>,
    visible: Visible,
    /// Modules granting access to private declarations.
    private: Vec<u32>,
    /// Modules sharing an included file.
    friends: Vec<Name>,
}

/// Shared Nim index for per-file lookups. A file's module root determines
/// which declarations it shares with other files through `include`.
#[derive(Debug, Default)]
pub struct Project {
    files: Vec<File>,
    paths: FxHashMap<Name, u32>,
    /// (Module, name) to (file, declaration index) pairs.
    by_module: FxHashMap<(u32, Name), Vec<(u32, u32)>>,
    by_name: FxHashMap<Name, Vec<u32>>,
    by_key: FxHashMap<Key, (u32, u32)>,
    members: FxHashMap<(Key, Name), Member>,
    exported: Vec<Visible>,
    /// Repository names plus standard library member names.
    names: FxHashSet<Name>,
    member_names: FxHashSet<Name>,
    /// Largest argument count for each local name, or `None` for values only.
    local_names: FxHashMap<Name, Option<u32>>,
    converters: Vec<(u32, (u32, u32))>,
    is_incomplete: bool,
}

#[derive(Default)]
struct Collected {
    all: FxHashMap<u32, Access>,
    certain: FxHashMap<u32, Option<Access>>,
}

impl Collected {
    /// Add unconditional access first: the first conditional update snapshots it.
    /// Returns true when visibility expands.
    fn add(&mut self, module: u32, access: &Access, is_maybe: bool, budget: &Budget) -> bool {
        let known = self.all.get(&module);
        if !budget.spend(80 + 4 * (access.size() + known.map_or(0, Access::size))) {
            return false;
        }
        let joined = known.map_or_else(|| access.clone(), |known| known.or(access));
        if known == Some(&joined) {
            return false;
        }
        let before = self.all.insert(module, joined);
        if is_maybe {
            self.certain.entry(module).or_insert(before);
        }
        true
    }

    fn remove(&mut self, module: u32) {
        self.all.remove(&module);
        self.certain.remove(&module);
    }

    fn sorted(self) -> Visible {
        let mut all = self.all.into_iter().collect::<Vec<_>>();
        all.sort_unstable_by_key(|(module, _)| *module);
        let mut certain = self.certain.into_iter().collect::<Vec<_>>();
        certain.sort_unstable_by_key(|(module, _)| *module);
        Visible { all, certain }
    }
}

/// Match a forward declaration to its body or declarations in mutually exclusive branches.
fn is_same(earlier: &Item, later: &Item) -> bool {
    match (&earlier.what, &later.what) {
        (What::Routine(one), What::Routine(other)) => {
            (!one.has_body || earlier.excludes(later))
                && one.kind == other.kind
                && earlier.generics.len() == later.generics.len()
                && one.parameters.len() == other.parameters.len()
                && one
                    .parameters
                    .iter()
                    .zip(&other.parameters)
                    .all(|(one, other)| {
                        one.says() == other.says() && one.name.name() == other.name.name()
                    })
        }
        // Members inherit the type's key. Only identical lowered shapes can share it.
        (What::Type(one), What::Type(other)) => {
            earlier.excludes(later) && earlier.generics == later.generics && one == other
        }
        _ => false,
    }
}

fn suffix(what: &What) -> Suffix {
    match what {
        What::Variable { .. } => Suffix::Term,
        What::Type(_) => Suffix::Type,
        What::Routine(routine) => match routine.kind {
            RoutineKind::Template | RoutineKind::Macro => Suffix::Macro,
            _ => Suffix::Method,
        },
    }
}

fn keys(facts: &Facts, module: Key, symbols: &mut Symbols, budget: &Budget) -> Vec<Key> {
    let mut keys = Vec::new();
    let mut earlier: FxHashMap<Name, Vec<(&Item, Key)>> = FxHashMap::default();
    for item in &facts.items {
        let known = earlier.entry(item.name.name()).or_default();
        let size = match &item.what {
            What::Routine(routine) => routine.size(),
            What::Type(body) if !known.is_empty() => {
                let generics = item.generics.iter().map(|generic| {
                    1 + generic.name.text.len() / 16
                        + generic.constraint.as_ref().map_or(0, |ty| ty.size())
                });
                let body = match body {
                    Body::Object { parent, fields, .. } => {
                        let sizes = fields
                            .iter()
                            .map(|field| field.ty.size() + field.name.text.len() / 16);
                        parent.as_ref().map_or(0, |ty| ty.size()) + sizes.sum::<usize>()
                    }
                    Body::Enum { values, .. } => {
                        values.iter().map(|value| 1 + value.text.len() / 16).sum()
                    }
                    Body::Alias(ty) | Body::Distinct(ty) => ty.size(),
                    Body::Magic | Body::Concept | Body::Unknown => 0,
                };
                generics.sum::<usize>() + body
            }
            _ => 0,
        };
        if !budget.spend(1 + known.len() * (1 + size + item.branches.len())) {
            break;
        }
        let same = known.iter().find(|(earlier, _)| is_same(earlier, item));
        let own = match same {
            Some((_, key)) => *key,
            None => symbols.add(module, suffix(&item.what), &item.name.text),
        };
        let can_share = match &item.what {
            What::Routine(routine) => !routine.has_body || !item.branches.is_empty(),
            What::Type(_) => !item.branches.is_empty(),
            // Even identical lowered types can hide different initializers.
            What::Variable { .. } => false,
        };
        if can_share {
            known.push((item, own));
        }
        // Several field names can refer to the same tuple.
        let mut tuples: Vec<(&[TupleField], usize)> = Vec::new();
        let mut seen: FxHashMap<*const TupleField, usize> = FxHashMap::default();
        item.names(&mut |declared, name| {
            if !budget.spend(1 + name.text.len() / 16) {
                return;
            }
            keys.push(match declared {
                Declared::Item(_) => own,
                Declared::Generic => symbols.share(own, Suffix::TypeParameter, &name.text),
                Declared::Parameter => symbols.share(own, Suffix::Parameter, &name.text),
                Declared::Field | Declared::EnumValue => {
                    symbols.share(own, Suffix::Term, &name.text)
                }
                Declared::TupleField(tuple) => {
                    let number = *seen.entry(tuple.as_ptr()).or_insert_with(|| {
                        let size = tuple.iter().map(|field| field.ty.size()).sum::<usize>();
                        let is_counted = budget.spend((1 + tuples.len()) * (1 + size));
                        let known = tuples
                            .iter()
                            .find(|(known, _)| is_counted && *known == tuple);
                        let number = known.map_or(tuples.len(), |(_, number)| *number);
                        tuples.push((tuple, number));
                        number
                    });
                    let around = match number {
                        0 => own,
                        _ => symbols.share(own, Suffix::Type, &format!("tuple{number}")),
                    };
                    symbols.share(around, Suffix::Term, &name.text)
                }
            });
        });
    }
    keys
}

/// Transient identity for distinct names within a single item.
pub(crate) fn address(name: &Ident) -> usize {
    std::ptr::from_ref(name) as usize
}

impl File {
    fn name(&self) -> Name {
        let name = self.path.rsplit('/').next().unwrap_or_default();
        name_of(name.rsplit_once('.').map_or(name, |(name, _)| name))
    }

    /// Index names before resolving types so declarations can refer to one another.
    fn outlines(&self, home: Name, budget: &Budget) -> Vec<Decl> {
        let mut keys = self.keys.iter();
        let mut decls = Vec::new();
        let mut values = Vec::new();
        let outline = |id: Key, name: Name, item: &Item, meaning: Meaning| Decl {
            id: Id::Key(id),
            name,
            home,
            is_exported: item.is_exported,
            is_library: self.is_library,
            is_maybe: !item.branches.is_empty(),
            is_generic: !item.generics.is_empty(),
            meaning,
        };
        for item in &self.facts.items {
            let mut own = None;
            item.names(&mut |declared, name| {
                let Some(key) = keys.next().copied() else {
                    return;
                };
                let name = name.name();
                match declared {
                    Declared::Item(_) => {
                        own = Some(key);
                        let meaning = match &item.what {
                            What::Type(body) => Meaning::Type(self.outline(item, body, home)),
                            _ => Meaning::Value {
                                ty: Ty::Unknown,
                                is_var: false,
                            },
                        };
                        decls.push(outline(key, name, item, meaning));
                    }
                    Declared::EnumValue => {
                        let ty = own.map_or(Ty::Unknown, |own| Ty::Named {
                            id: Id::Key(own),
                            arguments: Arc::default(),
                        });
                        let is_pure =
                            matches!(&item.what, What::Type(Body::Enum { is_pure: true, .. }));
                        let meaning = Meaning::EnumValue { ty, is_pure };
                        values.push(outline(key, name, item, meaning));
                    }
                    _ => {}
                }
            });
        }
        // Equivalent declarations in all `when` branches are unconditional.
        let mut found: FxHashMap<Id, Vec<&Item>> = FxHashMap::default();
        if decls.iter().any(|decl| decl.is_maybe) {
            let items = self.facts.items.iter();
            for (item, decl) in items.clone().zip(&decls) {
                found.entry(decl.id).or_default().push(item);
            }
            let values_of = |item: &Item| match &item.what {
                What::Type(Body::Enum { values, .. }) => values.len(),
                _ => 0,
            };
            let items = items.flat_map(|item| std::iter::repeat_n(item, values_of(item)));
            for (item, value) in items.zip(&values) {
                found.entry(value.id).or_default().push(item);
            }
        }
        let certain = found.iter().filter(|(_, items)| {
            let branches = items.iter().map(|item| &*item.branches);
            are_alike(items) && is_certain(&branches.collect::<Vec<_>>(), budget)
        });
        let certain = certain.map(|(id, _)| *id).collect::<FxHashSet<_>>();
        decls.extend(values);
        for decl in &mut decls {
            decl.is_maybe &= !certain.contains(&decl.id);
        }
        decls
    }

    fn outline(&self, item: &Item, body: &Body, home: Name) -> Nominal {
        if home == name_of_system() || *self.path == *"lib/system.nim" {
            let name = crate::syntax::normalized(&item.name.text);
            let basic = match &*name {
                "any" => Some(Basic::Auto),
                name => Basic::from_name(name),
            };
            if let Some(basic) = basic {
                return Nominal::Basic(basic);
            }
        }
        match body {
            Body::Enum { .. } => Nominal::Enum,
            Body::Concept => Nominal::Concept,
            _ => Nominal::Unknown,
        }
    }
}

fn are_alike(items: &[&Item]) -> bool {
    let defaults = |item: &Item| match &item.what {
        What::Routine(routine) => {
            let parameters = routine.parameters.iter();
            let defaults = parameters.map(|parameter| parameter.default.is_some());
            defaults.collect()
        }
        _ => Vec::new(),
    };
    items.windows(2).all(|pair| {
        pair[0].is_exported == pair[1].is_exported && defaults(pair[0]) == defaults(pair[1])
    })
}

fn name_of_system() -> Name {
    Name::of("$std/system.nim")
}

impl Project {
    pub(crate) fn new(sources: Vec<Source<Facts>>, symbols: &mut Symbols, budget: &Budget) -> Self {
        let package = symbols.package("");
        let mut project = Self::default();
        for (number, source) in (0..).zip(sources) {
            let is_library = source.path.starts_with(PLACE);
            project.is_incomplete |= source.facts.is_none();
            let key = symbols.share(package, Suffix::Namespace, &source.path);
            project.paths.insert(Name::of(&source.path), number);
            project.files.push(File {
                path: source.path.into(),
                key,
                root: number,
                included_by: None,
                is_maybe: false,
                is_library,
                is_used: !is_library,
                is_known: source.facts.is_some(),
                facts: source.facts.unwrap_or_default(),
                imports: Vec::new(),
                includes: Vec::new(),
                targets: FxHashMap::default(),
                keys: Vec::new(),
                decls: Vec::new(),
                visible: Visible::default(),
                private: Vec::new(),
                friends: Vec::new(),
            });
        }
        let system = project.find_imports(budget);
        project.find_roots();
        project.mark_used(system);
        project.add_names(symbols, budget);
        project.find_visible(system, budget);
        if !budget.is_spent() {
            project.resolve_types(budget);
            project.identify_external_parameters(budget);
            project.declare_through(budget);
            project.infer_values(budget);
            (0..project.files.len()).for_each(|number| project.join_alternatives(number, budget));
        }
        project
    }

    /// Forward declarations and `when` alternatives with the same symbol must
    /// give the same answer regardless of which declaration a lookup finds.
    fn join_alternatives(&mut self, number: usize, budget: &Budget) {
        let decls = &mut self.files[number].decls;
        let mut first = FxHashMap::default();
        let mut joined: FxHashMap<Id, Meaning> = FxHashMap::default();
        for (position, decl) in decls.iter().enumerate() {
            let earlier = *first.entry(decl.id).or_insert(position);
            if earlier != position {
                let meaning = joined.entry(decl.id);
                let meaning = meaning.or_insert_with(|| decls[earlier].meaning.clone());
                meaning.join(&decl.meaning, budget);
            }
        }
        for decl in decls {
            if let Some(meaning) = joined.get(&decl.id)
                && budget.spend(8 * meaning.size())
            {
                decl.meaning = meaning.clone();
            }
        }
    }

    /// Resolve import and include paths and identify the implicit `system` module.
    fn find_imports(&mut self, budget: &Budget) -> Option<u32> {
        let modules = Modules::new(self.files.iter().map(|file| Place {
            path: &file.path,
            configured: &file.facts.paths,
            is_known: file.is_known,
        }));
        let mut found = Vec::new();
        for file in &self.files {
            let imports = file.facts.imports.iter().map(|import| &import.path);
            let importer = modules.importer(&file.path, budget);
            let find = |path: &str| {
                if budget.spend(8 + path.len() / 16) {
                    modules.find(&importer, path, budget)
                } else {
                    Found::Unknown
                }
            };
            let imports = imports.map(|path| find(path)).collect::<Vec<_>>();
            let includes = file
                .facts
                .includes
                .iter()
                .map(|include| find(&include.path));
            found.push((imports, includes.collect::<Vec<_>>()));
        }
        let system = modules.system();
        for (file, (imports, includes)) in self.files.iter_mut().zip(found) {
            let paths = file.facts.imports.iter().map(|import| &import.path);
            let paths = paths.chain(file.facts.includes.iter().map(|include| &include.path));
            let targets = paths
                .map(|path| Name::of(path))
                .zip(imports.iter().chain(&includes).copied());
            file.targets = targets.collect();
            (file.imports, file.includes) = (imports, includes);
        }
        system
    }

    /// A file joins its sole includer's module only if no other file imports it.
    fn find_roots(&mut self) {
        let mut included_by: FxHashMap<u32, Option<(u32, u32)>> = FxHashMap::default();
        for (number, file) in (0..).zip(&self.files) {
            for (position, found) in (0..).zip(&file.includes) {
                if let Found::File(target) = found {
                    let known = included_by.entry(*target);
                    let known = known.or_insert(Some((number, position)));
                    if known.is_none_or(|(other, _)| other != number) {
                        *known = None;
                    }
                }
            }
        }
        for found in self.files.iter().flat_map(|file| &file.imports) {
            if let Found::File(target) = found {
                included_by.entry(*target).and_modify(|known| *known = None);
            }
        }
        let mut is_found = vec![false; self.files.len()];
        for number in 0..self.files.len() as u32 {
            let mut path = Vec::new();
            let mut at = number;
            // The first file in an include cycle becomes its root.
            while !std::mem::replace(&mut is_found[at as usize], true) {
                path.push(at);
                let Some(Some(include)) = included_by.get(&at) else {
                    break;
                };
                self.files[at as usize].included_by = Some(*include);
                at = include.0;
            }
            let root = self.files[at as usize].root;
            for number in path.into_iter().rev().filter(|number| *number != root) {
                let include = self.files[number as usize].included_by;
                let is_maybe = include.is_some_and(|(around, include)| {
                    let around = &self.files[around as usize];
                    let include = &around.facts.includes[include as usize];
                    around.is_maybe || !include.branches.is_empty()
                });
                let file = &mut self.files[number as usize];
                (file.root, file.is_maybe) = (root, is_maybe);
            }
        }
    }

    fn mark_used(&mut self, system: Option<u32>) {
        let mut waiting = system.into_iter().collect::<Vec<_>>();
        let used = (0..).zip(&self.files).filter(|(_, file)| file.is_used);
        waiting.extend(used.map(|(number, _)| number));
        waiting
            .iter()
            .for_each(|number| self.files[*number as usize].is_used = true);
        while let Some(number) = waiting.pop() {
            for found in self.files[number as usize].imports.clone() {
                if let Found::File(target) = found
                    && !std::mem::replace(&mut self.files[target as usize].is_used, true)
                {
                    waiting.push(target);
                }
            }
        }
    }

    fn home(&self, number: u32) -> Name {
        let root = self.files[number as usize].root;
        Name::of(&self.files[root as usize].path)
    }

    fn add_names(&mut self, symbols: &mut Symbols, budget: &Budget) {
        for number in 0..self.files.len() as u32 {
            let home = self.home(number);
            let file = &mut self.files[number as usize];
            if !file.is_used {
                continue;
            }
            file.keys = keys(&file.facts, file.key, symbols, budget);
            file.decls = file.outlines(home, budget);
            let (root, is_library) = (file.root, file.is_library);
            for &(name, limit) in &file.facts.locals {
                let max = self.local_names.entry(name).or_default();
                *max = (*max).max(limit);
            }
            for item in &file.facts.items {
                if let What::Routine(routine) = &item.what {
                    let injects = routine.injects.iter().map(|name| (*name, Some(u32::MAX)));
                    self.local_names.extend(injects);
                }
                item.names(&mut |declared, name| {
                    let is_member = matches!(
                        declared,
                        Declared::Field | Declared::EnumValue | Declared::TupleField(..)
                    );
                    if is_member {
                        self.member_names.insert(name.name());
                    }
                    if !is_library {
                        self.names.insert(name.name());
                    }
                });
            }
            for (position, decl) in (0..).zip(&file.decls) {
                let places = self.by_module.entry((root, decl.name)).or_default();
                places.push((number, position));
                if let Id::Key(key) = decl.id {
                    self.by_key.entry(key).or_insert((number, position));
                }
                let what = file
                    .facts
                    .items
                    .get(position as usize)
                    .map(|item| &item.what);
                if let Some(What::Routine(routine)) = what
                    && routine.kind == RoutineKind::Converter
                {
                    self.converters.push((root, (number, position)));
                }
                let modules = self.by_name.entry(decl.name).or_default();
                if modules.last() != Some(&root) {
                    modules.push(root);
                }
            }
        }
        // Included files can come in any order.
        for modules in self.by_name.values_mut() {
            modules.sort_unstable();
            modules.dedup();
        }
    }

    fn find_visible(&mut self, system: Option<u32>, budget: &Budget) {
        let count = self.files.len();
        let used = (0..count as u32).filter(|number| self.files[*number as usize].is_used);
        let used = used.collect::<Vec<_>>();
        // Track whole-module and individual-name re-exports separately.
        let mut handed: Vec<Vec<Shown>> = vec![Vec::new(); count];
        let mut single: Vec<Vec<(Name, bool)>> = vec![Vec::new(); count];
        let mut imports: Vec<Vec<Shown>> = vec![Vec::new(); count];
        for number in &used {
            let file = &self.files[*number as usize];
            let root = file.root as usize;
            if !file.is_known {
                imports[root].push(Shown::all(OUTSIDE));
                handed[root].push(Shown::all(OUTSIDE));
            }
            for (import, found) in file.facts.imports.iter().zip(&file.imports) {
                let target = match found {
                    Found::File(target) => self.files[*target as usize].root,
                    Found::Package | Found::Unknown => OUTSIDE,
                };
                let access = Access::of(&import.choice);
                imports[root].push(Shown {
                    with_private: import.with_private,
                    ..Shown::new(target, access, file.is_maybe || import.is_maybe)
                });
            }
            let mut named: FxHashMap<Name, FxHashMap<Found, bool>> = FxHashMap::default();
            for (import, found) in file.facts.imports.iter().zip(&file.imports) {
                let modules = named.entry(import.name).or_default();
                *modules.entry(*found).or_insert(true) &= import.is_maybe;
            }
            for export in &file.facts.exports {
                let modules = named.get(&export.module.unwrap_or(export.name));
                let is_maybe = file.is_maybe || export.is_maybe;
                if modules.is_none() {
                    single[root].push((export.name, is_maybe));
                }
                for (found, is_import_maybe) in modules.into_iter().flatten() {
                    if !budget.spend(12 + 4 * export.except.len()) {
                        return;
                    }
                    let target = match found {
                        Found::File(target) => self.files[*target as usize].root,
                        Found::Package | Found::Unknown => OUTSIDE,
                    };
                    let access = match export.module {
                        Some(_) => Access::Only(Arc::new([export.name].into_iter().collect())),
                        None if export.except.is_empty() => Access::All,
                        None => Access::of(&Choice::Except(export.except.clone())),
                    };
                    let is_maybe = is_maybe || *is_import_maybe;
                    handed[root].push(Shown::new(target, access, is_maybe));
                }
            }
        }
        if !self.share_files(&used, &mut imports, &mut handed, budget) {
            return;
        }
        // Individual names may pass through several re-exporting modules.
        loop {
            self.exported = (0..count as u32)
                .map(|number| Self::closure(number, &handed, budget))
                .collect();
            for number in &used {
                let own = self.files[*number as usize].root;
                if own != *number {
                    continue;
                }
                let imports = &imports[own as usize];
                let mut visible = Collected::default();
                let system = system.map(Shown::all);
                for is_maybe in [false, true] {
                    let certain = system.iter().chain(imports);
                    for shown in certain.filter(|shown| is_maybe || !shown.is_maybe) {
                        let access = &shown.access;
                        if shown.target == OUTSIDE {
                            visible.add(OUTSIDE, access, shown.is_maybe, budget);
                            continue;
                        }
                        let exported = &self.exported[shown.target as usize];
                        // Unconditional visibility was recorded in the first pass.
                        if is_maybe && !shown.is_maybe && exported.certain.is_empty() {
                            continue;
                        }
                        for (module, inner) in &exported.all {
                            let inner = match exported.reduced(*module) {
                                Some(certain) if !is_maybe => certain,
                                _ => Some(inner),
                            };
                            let Some(inner) = inner else {
                                continue;
                            };
                            if !budget.spend(inner.size() + access.size()) {
                                return;
                            }
                            visible.add(*module, &inner.and(access), is_maybe, budget);
                        }
                    }
                }
                visible.remove(own);
                let private = imports.iter().filter(|shown| shown.with_private);
                let private = private.map(|shown| shown.target).collect();
                let file = &mut self.files[own as usize];
                (file.visible, file.private) = (visible.sorted(), private);
            }
            let mut is_new = false;
            for number in &used {
                for (name, is_maybe) in std::mem::take(&mut single[*number as usize]) {
                    let visible = &self.files[*number as usize].visible;
                    if !budget.spend(1 + visible.all.len()) {
                        return;
                    }
                    let sources = self.sources(visible, name);
                    if sources.is_empty() || !budget.spend(sources.len()) {
                        single[*number as usize].push((name, is_maybe));
                        continue;
                    }
                    is_new = true;
                    let access = Access::Only(Arc::new([name].into_iter().collect()));
                    let sources = sources.into_iter().map(|module| {
                        let is_maybe = is_maybe || visible.is_maybe(module, name);
                        Shown::new(module, access.clone(), is_maybe)
                    });
                    handed[*number as usize].extend(sources);
                }
            }
            if !is_new || budget.is_spent() {
                break;
            }
        }
    }

    /// Shared includes stay separate. Each including module sees the whole file,
    /// while names from individual includers are only potentially visible inside it.
    fn share_files(
        &mut self,
        used: &[u32],
        imports: &mut [Vec<Shown>],
        handed: &mut [Vec<Shown>],
        budget: &Budget,
    ) -> bool {
        let mut inside: FxHashMap<u32, Vec<(u32, bool)>> = FxHashMap::default();
        let mut around: FxHashMap<u32, Vec<(u32, bool)>> = FxHashMap::default();
        for number in used {
            let file = &self.files[*number as usize];
            for (include, found) in file.facts.includes.iter().zip(&file.includes) {
                if let Found::File(target) = found
                    && file.root != *target
                    && self.files[*target as usize].root == *target
                {
                    let is_maybe = file.is_maybe || !include.branches.is_empty();
                    inside
                        .entry(file.root)
                        .or_default()
                        .push((*target, is_maybe));
                    around.entry(*target).or_default().push((file.root, true));
                    let shown = Shown::new(*target, Access::All, is_maybe);
                    handed[file.root as usize].push(shown);
                }
            }
        }
        let mut friends = Vec::new();
        for next in [inside, around] {
            let mut added = Vec::new();
            for module in used.iter().filter(|module| next.contains_key(module)) {
                let mut seen = FxHashSet::from_iter([*module]);
                let mut waiting = next[module].clone();
                while let Some((target, is_maybe)) = waiting.pop() {
                    if !budget.spend(2) {
                        return false;
                    }
                    if !seen.insert(target) {
                        continue;
                    }
                    let own = Shown {
                        with_private: true,
                        ..Shown::all(target)
                    };
                    friends.push((*module, Name::of(&self.files[target as usize].path)));
                    for shown in [&own].into_iter().chain(&imports[target as usize]) {
                        if !budget.spend(200 + 4 * shown.access.size()) {
                            return false;
                        }
                        let is_maybe = is_maybe || shown.is_maybe;
                        let shown = shown.clone();
                        added.push((*module, Shown { is_maybe, ..shown }));
                    }
                    let further = next.get(&target).into_iter().flatten();
                    waiting.extend(further.map(|(module, other)| (*module, is_maybe || *other)));
                }
            }
            for (module, shown) in added {
                imports[module as usize].push(shown);
            }
        }
        for (module, friend) in friends {
            self.files[module as usize].friends.push(friend);
        }
        true
    }

    fn sources(&self, visible: &Visible, name: Name) -> Vec<u32> {
        let visible = visible.all.iter();
        let visible = visible.filter(|(_, access)| access.allows(name));
        let has_name = |module: u32| match module {
            OUTSIDE => true,
            _ => self.by_module.contains_key(&(module, name)),
        };
        let modules = visible.map(|(module, _)| *module);
        let mut modules = modules
            .filter(|module| has_name(*module))
            .collect::<Vec<_>>();
        if modules.len() > 1 {
            modules.retain(|module| *module != OUTSIDE);
        }
        modules
    }

    fn closure(number: u32, handed: &[Vec<Shown>], budget: &Budget) -> Visible {
        let mut found = Collected::default();
        let mut waiting = vec![(number, Access::All)];
        let mut later = Collected::default();
        for is_maybe in [false, true] {
            while let Some((module, access)) = waiting.pop() {
                if !found.add(module, &access, is_maybe, budget) || module == OUTSIDE {
                    continue;
                }
                for shown in &handed[module as usize] {
                    if !budget.spend(1 + access.size() + shown.access.size()) {
                        return Visible::default();
                    }
                    let access = access.and(&shown.access);
                    match shown.is_maybe && !is_maybe {
                        true => _ = later.add(shown.target, &access, false, budget),
                        false => waiting.push((shown.target, access)),
                    }
                }
            }
            waiting = std::mem::take(&mut later).all.into_iter().collect();
        }
        found.sorted()
    }

    fn resolve_types(&mut self, budget: &Budget) {
        for number in 0..self.files.len() {
            if !self.files[number].is_used {
                continue;
            }
            let world = Direct {
                project: self,
                budget,
            };
            let file = &self.files[number];
            let mut decls = Vec::new();
            let mut members = Vec::new();
            {
                let mut engine = Engine::outline(&world, Name::of(&file.path), "");
                let mut keys = file.keys.iter();
                // Count declarations per type and appearances per member.
                let mut counts: FxHashMap<(Id, Option<Name>), u32> = FxHashMap::default();
                for item in &file.facts.items {
                    item.names(&mut |_, name| {
                        if let Some(key) = keys.next() {
                            engine.ids.insert(address(name), Id::Key(*key));
                        }
                    });
                    let first = members.len();
                    engine.outline_context = Some((&file.facts.items, &item.branches));
                    let decl = engine.declaration(item, &mut members);
                    if !item.branches.is_empty() && matches!(item.what, What::Type(_)) {
                        let names = members[first..].iter().map(|((_, name), _)| Some(*name));
                        let names = names.chain([None]).collect::<FxHashSet<_>>();
                        for name in names {
                            *counts.entry((decl.id, name)).or_default() += 1;
                        }
                    }
                    decls.push(decl);
                    engine.ids.clear();
                }
                for ((id, name), member) in &mut members {
                    let count = |name| counts.get(&(*id, name)).copied().unwrap_or(0);
                    member.is_maybe |= count(Some(*name)) < count(None);
                }
            }
            let is_complete = decls.len() == file.facts.items.len();
            for ((id, name), member) in members {
                if let Id::Key(key) = id {
                    let known = self
                        .members
                        .entry((key, name))
                        .or_insert_with(|| member.clone());
                    // `when` branches may omit a field or disagree on its type.
                    if known.ty != member.ty {
                        known.ty = Ty::Unknown;
                    }
                    known.is_maybe |= member.is_maybe;
                }
            }
            if is_complete {
                for (known, decl) in self.files[number].decls.iter_mut().zip(decls) {
                    known.meaning = decl.meaning;
                }
            }
        }
    }

    /// A bare parameter type with one possible external import identifies its supplier.
    /// Grouped imports can reuse that evidence, not module or constructor spellings.
    fn identify_external_parameters(&mut self, budget: &Budget) {
        let mut known = FxHashSet::default();
        let mut pending = Vec::new();
        for (number, file) in self.files.iter_mut().enumerate() {
            if file.is_library
                || file.root as usize != number
                || !file.includes.is_empty()
                || !file.friends.is_empty()
                || !file.imports.contains(&Found::Package)
            {
                continue;
            }
            let mut imports = Vec::new();
            for (import, found) in file.facts.imports.iter().zip(&file.imports) {
                let mut access = Access::of(&import.choice);
                if !budget.spend(8 + access.size() + import.path.len() / 8) {
                    return;
                }
                let source = match found {
                    Found::Package if !import.is_maybe && !import.with_private => {
                        let path = import.path.strip_prefix("pkg/").unwrap_or(&import.path);
                        let package = path.split_once('/').map_or(path, |(package, _)| package);
                        Some((Name::of(package), Name::of(&import.path)))
                    }
                    // An external re-export could supply the name, but not its origin.
                    Found::File(target) => {
                        let Some(other) = self.exported[*target as usize].access(OUTSIDE) else {
                            continue;
                        };
                        if !budget.spend(other.size()) {
                            return;
                        }
                        access = access.and(other);
                        None
                    }
                    _ => None,
                };
                imports.push((access, source));
            }
            let mut grouped = Vec::new();
            for (item, decl) in file.facts.items.iter().zip(&mut file.decls) {
                let (What::Routine(code), Meaning::Routine(routine)) =
                    (&item.what, &mut decl.meaning)
                else {
                    continue;
                };
                if decl.is_maybe || routine.is_meta() {
                    continue;
                }
                for (written, parameter) in code.parameters.iter().zip(&mut routine.parameters) {
                    let (Some(TypeCode::Name(name)), Ty::Outside(identity)) =
                        (&written.ty, &mut parameter.ty)
                    else {
                        continue;
                    };
                    if !budget.spend(8 + 8 * imports.len()) {
                        return;
                    }
                    let allowed = imports.iter().filter(|(access, _)| access.allows(*name));
                    let mut paths = allowed.map(|(_, path)| *path).peekable();
                    let Some(Some((package, path))) = paths.next() else {
                        continue;
                    };
                    if paths.peek().is_none() {
                        known.insert((path, *name));
                        *identity = Some((path, *name));
                    } else if paths.all(|source| source.is_some_and(|(other, _)| package == other))
                    {
                        grouped.push((identity, *name));
                    }
                }
            }
            if !grouped.is_empty() {
                pending.push((imports, grouped));
            }
        }
        // Do not propagate through guesses: require exactly one independently
        // established source among the visible imports of the same package.
        for (imports, grouped) in pending {
            for (identity, name) in grouped {
                let allowed = imports.iter().filter(|(access, _)| access.allows(name));
                let mut matches = allowed
                    .filter_map(|(_, source)| source.map(|(_, path)| (path, name)))
                    .filter(|id| known.contains(id));
                if let (Some(only), None) = (matches.next(), matches.next()) {
                    *identity = Some(only);
                }
            }
        }
    }

    /// Include possible injections from every matching template. These names
    /// prevent definite links rather than introducing definite targets.
    fn declare_through(&mut self, budget: &Budget) {
        type Place = (usize, usize);
        type User<'f> = (Place, &'f [(Name, bool)]);
        let mut users: FxHashMap<Name, Vec<User<'_>>> = FxHashMap::default();
        let mut waiting = Vec::new();
        let mut routines = FxHashMap::default();
        let files = self.files.iter().enumerate();
        for (number, file) in files.filter(|(_, file)| !file.is_library) {
            for (position, item) in file.facts.items.iter().enumerate() {
                let (What::Routine(routine), Some(decl)) = (&item.what, file.decls.get(position))
                else {
                    continue;
                };
                let place = (number, position);
                for (name, _) in &routine.uses {
                    let users = users.entry(*name).or_default();
                    users.push((place, &routine.uses));
                }
                if let Some(own) = decl.routine()
                    && (own.declares_any() || !routine.uses.is_empty())
                    && budget.spend(16 + own.parameters.len() + own.injects.len())
                {
                    waiting.extend(own.declares_any().then_some(place));
                    routines.insert(place, (decl.name, own.clone()));
                }
            }
        }
        while let Some(place) = waiting.pop() {
            let Some((name, other)) = routines.get(&place).cloned() else {
                continue;
            };
            for (user, uses) in users.get(&name).into_iter().flatten() {
                if !budget.spend(8) {
                    break;
                }
                let [own, root] = [user.0, place.0].map(|file| self.files[file].root);
                let visible = &self.files[own as usize].visible;
                // Unbound names may resolve at the call site.
                let is_used = own == root
                    || visible.access(root).is_some()
                    || !self.by_module.contains_key(&(own, name))
                        && budget.spend(1 + visible.all.len())
                        && self
                            .sources(visible, name)
                            .iter()
                            .all(|from| *from == OUTSIDE);
                if is_used
                    && let Some((_, own)) = routines.get_mut(user)
                    && own.declare_through(uses, &other, budget)
                {
                    waiting.push(*user);
                }
            }
        }
        for ((number, position), (_, routine)) in routines {
            self.files[number].decls[position].meaning = Meaning::Routine(routine.into());
        }
    }

    /// Infer initializer and return types in dependency order, imports first.
    fn infer_values(&mut self, budget: &Budget) {
        let mut order = Vec::new();
        let mut is_seen = vec![false; self.files.len()];
        for start in 0..self.files.len() as u32 {
            let mut waiting = vec![(start, 0)];
            while let Some((number, position)) = waiting.pop() {
                let file = &self.files[number as usize];
                if position == 0 && std::mem::replace(&mut is_seen[number as usize], true) {
                    continue;
                }
                let next = file.includes.iter().chain(&file.imports).nth(position);
                match next {
                    Some(found) => {
                        waiting.push((number, position + 1));
                        if let Found::File(target) = found
                            && !is_seen[*target as usize]
                        {
                            waiting.push((*target, 0));
                        }
                    }
                    None => order.push(number as usize),
                }
            }
        }
        for number in order {
            let file = &self.files[number];
            let is_needed = |item: &Item| match &item.what {
                What::Variable { ty, code, .. } => ty.is_none() && code.is_some(),
                What::Routine(routine) => {
                    let mut parameters = routine.parameters.iter();
                    routine.code.is_some() || parameters.any(|parameter| parameter.code.is_some())
                }
                What::Type(_) => false,
            };
            if !file.is_used || !file.facts.items.iter().any(is_needed) {
                continue;
            }
            let world = Direct {
                project: self,
                budget,
            };
            let mut found = Vec::new();
            {
                let mut engine = Engine::outline(&world, Name::of(&file.path), "");
                for (position, item) in file.facts.items.iter().enumerate() {
                    let Some(decl) = file.decls.get(position).filter(|_| is_needed(item)) else {
                        continue;
                    };
                    engine.before = position;
                    let ty = engine.type_from_code(item, decl);
                    found.extend(ty.map(|ty| (position, None, ty)));
                    let count = decl.routine().map_or(0, |routine| routine.parameters.len());
                    for number in 0..count {
                        let ty = engine.type_from_default(item, decl, number);
                        found.extend(ty.map(|ty| (position, Some(number), ty)));
                    }
                }
            }
            for (position, parameter, inferred) in found {
                match (&mut self.files[number].decls[position].meaning, parameter) {
                    (Meaning::Value { ty, .. }, _) => *ty = inferred,
                    (Meaning::Routine(routine), None) => routine.result = inferred,
                    (Meaning::Routine(routine), Some(number)) => {
                        routine.parameters[number].ty = inferred;
                    }
                    _ => {}
                }
            }
        }
    }

    fn file(&self, path: Name) -> Option<(u32, &File)> {
        let number = *self.paths.get(&path)?;
        Some((number, &self.files[number as usize]))
    }

    /// Append visible declarations after `own`, tracking conditional candidates separately.
    fn names<'p>(
        &'p self,
        name: Name,
        visible: &Visible,
        private: &[u32],
        own: Vec<(u32, u32)>,
        budget: &Budget,
    ) -> NamesAnswer<'p> {
        let access = |module: u32| visible.access(module);
        let mut decls = Vec::new();
        let mut maybe = Vec::new();
        for (file, position) in own {
            let file = &self.files[file as usize];
            let decl = file.decls.get(position as usize);
            decls.extend(decl);
            maybe.extend(decl.filter(|_| file.is_maybe).map(|decl| decl.id));
        }
        let mut add = |module: u32| {
            let is_maybe = visible.is_maybe(module, name);
            for (file, position) in self.by_module.get(&(module, name)).into_iter().flatten() {
                if decls.len() > MAX_SAME {
                    return false;
                }
                let file = &self.files[*file as usize];
                let decl = file.decls.get(*position as usize);
                let decl = decl.filter(|decl| decl.is_exported || private.contains(&module));
                if budget.spend(1) {
                    let is_maybe = is_maybe || file.is_maybe;
                    decls.extend(decl);
                    maybe.extend(decl.filter(|_| is_maybe).map(|decl| decl.id));
                }
            }
            true
        };
        // Intersect declaring and visible modules by scanning the smaller set.
        let modules = self.by_name.get(&name).map_or(&[][..], Vec::as_slice);
        if modules.len() <= visible.all.len() {
            for module in modules {
                let is_visible = access(*module).is_some_and(|access| access.allows(name));
                if !budget.spend(4) || is_visible && !add(*module) {
                    break;
                }
            }
        } else {
            for (module, access) in &visible.all {
                if !budget.spend(2) || access.allows(name) && !add(*module) {
                    break;
                }
            }
        }
        let is_open = decls.len() > MAX_SAME;
        if is_open {
            decls.clear();
            maybe.clear();
        }
        NamesAnswer {
            decls: decls.into(),
            is_open: is_open || access(OUTSIDE).is_some_and(|access| access.allows(name)),
            exists: self.is_incomplete || self.names.contains(&name),
            maybe: maybe.into(),
        }
    }

    /// Files included by mutually exclusive `when` branches cannot conflict.
    fn are_apart(&self, one: u32, other: u32, budget: &Budget) -> bool {
        let include = |file: u32| self.files[file as usize].included_by;
        let (Some((around, one)), Some((other_around, other))) = (include(one), include(other))
        else {
            return false;
        };
        if around != other_around {
            return false;
        }
        let includes = &self.files[around as usize].facts.includes;
        let (one, other) = (
            &includes[one as usize].branches,
            &includes[other as usize].branches,
        );
        budget.spend(one.len()) && excludes(one, other)
    }

    /// Private access depends on the caller's module, `{.all.}` imports and shared includes.
    fn module(&self, found: Found, from: u32) -> Option<ModuleAnswer> {
        let Found::File(number) = found else {
            return None;
        };
        let file = &self.files[number as usize];
        let reach = match file.root {
            root if root == from => Reach::Own,
            root if self.files[from as usize].private.contains(&root) => Reach::All,
            _ => Reach::Exported,
        };
        Some(ModuleAnswer {
            key: file.key,
            path: Name::of(&file.path),
            is_library: file.is_library,
            reach,
        })
    }

    pub(crate) fn answer(&self, question: &Question, budget: &Budget) -> Option<Answer<'_>> {
        Some(match question {
            Question::File(path) => {
                let (number, file) = self.file(*path)?;
                Answer::File(FileAnswer {
                    module: file.key,
                    home: self.home(number),
                    friends: &self.files[file.root as usize].friends,
                    keys: &file.keys,
                    decls: &file.decls,
                    is_incomplete: self.is_incomplete,
                })
            }
            Question::Names { file, name } => {
                let (number, file) = self.file(*file)?;
                let root = &self.files[file.root as usize];
                let own = self
                    .by_module
                    .get(&(file.root, *name))
                    .into_iter()
                    .flatten();
                let own = own.filter(|(other, _)| {
                    *other != number && budget.spend(1) && !self.are_apart(number, *other, budget)
                });
                let own = own.take(MAX_SAME + 1).copied().collect();
                Answer::Names(self.names(*name, &root.visible, &root.private, own, budget))
            }
            Question::Exported {
                module,
                reach,
                name,
            } => {
                let (_, file) = self.file(*module)?;
                let visible = self.exported.get(file.root as usize)?;
                let own = std::slice::from_ref(&file.root);
                let names = |visible: &Visible, private: &[u32]| {
                    self.names(*name, visible, private, Vec::new(), budget)
                };
                Answer::Names(match reach {
                    Reach::Exported => names(visible, &[]),
                    Reach::All => names(visible, own),
                    Reach::Own => {
                        if !budget.spend(visible.all.len() / 8) {
                            return None;
                        }
                        let all = visible.all.iter();
                        let all = all.filter(|(module, _)| [file.root, OUTSIDE].contains(module));
                        let visible = Visible {
                            all: all.cloned().collect(),
                            certain: Vec::new(),
                        };
                        names(&visible, own)
                    }
                })
            }
            Question::Module { file, name } => {
                let (_, file) = self.file(*file)?;
                let root = &self.files[file.root as usize];
                let mut found = None;
                for file in [file, root] {
                    let imports = file.facts.imports.iter().zip(&file.imports);
                    if !budget.spend(imports.len()) {
                        return None;
                    }
                    for (_, module) in imports.filter(|(import, _)| import.name == *name) {
                        match found {
                            Some(known) if known != *module => return Some(Answer::Module(None)),
                            _ => found = Some(*module),
                        }
                    }
                }
                let own = || (*name == root.name()).then_some(Found::File(file.root));
                let implicit = || (*name == name_of("system")).then_some(Found::Unknown);
                Answer::Module(self.module(found.or_else(own).or_else(implicit)?, file.root))
            }
            Question::Import { file, path } => {
                let (_, file) = self.file(*file)?;
                Answer::Module(self.module(*file.targets.get(path)?, file.root))
            }
            Question::PackageAlias { file, name, path } => {
                // Module(None) also covers ambiguous paths and colliding imports.
                // An include may introduce another module name in the same scope.
                let (number, file) = self.file(*file)?;
                if file.root != number
                    || !file.includes.is_empty()
                    || !file.friends.is_empty()
                    || *name == file.name()
                    || *name == name_of("system")
                    || !budget.spend(file.imports.len())
                {
                    return None;
                }
                let imports = file.facts.imports.iter().zip(&file.imports);
                let mut named = imports.filter(|(import, _)| import.name == *name);
                let (import, Found::Package) = named.next()? else {
                    return None;
                };
                if import.is_maybe
                    || named.next().is_some()
                    || !budget.spend(import.path.len() / 16)
                    || Name::of(&import.path) != *path
                {
                    return None;
                }
                Answer::Yes
            }
            Question::Type(key) => {
                let (file, position) = self.by_key.get(key)?;
                Answer::Type(self.files[*file as usize].decls.get(*position as usize)?)
            }
            Question::Member { of, name } => Answer::Member(self.members.get(&(*of, *name))?),
            Question::IsMember(name) => self.member_names.contains(name).then_some(Answer::Yes)?,
            Question::HasOther {
                of,
                name,
                arguments,
            } => {
                let is_other = |module: &u32| {
                    let places = self.by_module.get(&(*module, *name)).into_iter().flatten();
                    let mut decls = places.filter_map(|(file, position)| {
                        self.files[*file as usize].decls.get(*position as usize)
                    });
                    decls
                        .any(|decl| !budget.spend(8) || !decl.is_library && decl.id != Id::Key(*of))
                };
                let has_other = self.is_incomplete
                    || self
                        .local_names
                        .get(name)
                        .is_some_and(|limit| limit >= arguments)
                    || arguments.is_none()
                        && self.by_name.get(name).into_iter().flatten().any(is_other);
                has_other.then_some(Answer::Yes)?
            }
            Question::Converters(file) => {
                let (_, file) = self.file(*file)?;
                let visible = &self.files[file.root as usize].visible;
                let mut found = Vec::new();
                for (module, (number, position)) in &self.converters {
                    if !budget.spend(1) {
                        return None;
                    }
                    let decl = self.files[*number as usize].decls.get(*position as usize)?;
                    let is_visible = *module == file.root
                        || visible
                            .access(*module)
                            .is_some_and(|access| decl.is_exported && access.allows(decl.name));
                    if is_visible {
                        found.push(decl);
                    }
                }
                Answer::Names(NamesAnswer {
                    decls: found.into(),
                    is_open: visible.access(OUTSIDE).is_some(),
                    exists: false,
                    maybe: Arc::default(),
                })
            }
            Question::Routines(name) => {
                let mut decls = Vec::new();
                for module in self.by_name.get(name).into_iter().flatten() {
                    let places = self.by_module.get(&(*module, *name))?;
                    if !budget.spend(8 * places.len()) {
                        return None;
                    }
                    let found = places.iter().filter_map(|(file, position)| {
                        self.files[*file as usize].decls.get(*position as usize)
                    });
                    decls.extend(found.filter(|decl| !decl.is_library && decl.routine().is_some()));
                }
                Answer::Names(NamesAnswer {
                    is_open: self.is_incomplete,
                    exists: !decls.is_empty(),
                    maybe: Arc::default(),
                    decls: decls.into(),
                })
            }
        })
    }
}

/// Project queries shared by indexing and per-file resolution.
pub(crate) trait World<'p> {
    fn ask(&self, question: Question) -> Option<Answer<'p>>;
    fn budget(&self) -> &Budget;
}

/// Direct queries during index construction, before a file view exists.
struct Direct<'p> {
    project: &'p Project,
    budget: &'p Budget,
}

impl<'p> World<'p> for Direct<'p> {
    fn ask(&self, question: Question) -> Option<Answer<'p>> {
        self.budget.spend(1).then_some(())?;
        self.project.answer(&question, self.budget)
    }

    fn budget(&self) -> &Budget {
        self.budget
    }
}
