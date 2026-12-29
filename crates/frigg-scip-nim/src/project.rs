//! Puts the files of a project together: which module sees which names, and what they mean.

use std::sync::Arc;

use frigg_scip::{Budget, Key, Name, Source, Suffix, Symbols, stored, written};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::engine::Engine;
use crate::facts::{
    Body, Choice, Declared, Facts, Ident, Item, RoutineKind, TupleField, What, excludes,
    is_certain, name_of,
};
use crate::library::PLACE;
use crate::modules::{Found, Modules, Place};
use crate::types::{Basic, Decl, Id, Meaning, Member, Nominal, Ty};

/// Stands for all modules that are not part of the project.
const OUTSIDE: u32 = u32::MAX;

stored! {
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        /// What a file declares. Only the file itself asks.
        File(Name),
        /// What a file sees under a name, without what it declares itself.
        Names { file: Name, name: Name },
        /// What a module shows others under a name.
        Exported { module: Name, reach: Reach, name: Name },
        /// The module that a file imports under a name.
        Module { file: Name, name: Name },
        /// The module that the path in an `import` leads to.
        Import { file: Name, path: Name },
        /// The type with this key.
        Type(Key),
        /// A field or value that belongs to a type.
        Member { of: Key, name: Name },
        /// Whether any type has something with this name.
        IsMember(Name),
        /// The converters that a file can use without a name.
        Converters(Name),
        /// All routines of the repository with this name.
        Routines(Name),
        /// Whether anything else in the repository has the name of a declaration. For routines
        /// this is only about those that a part of some code sees.
        HasOther { of: Key, name: Name, is_routine: bool },
    }

    /// What `module.name` can lead to.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Reach {
        /// What the module exports, also from others.
        Exported,
        /// What it does not export too, after `import module {.all.}`.
        All,
        /// In the module itself: only what it declares, exported or not.
        Own,
    }
}

written! {
    #[derive(Debug, Clone)]
    pub enum Answer<'p> {
        File(FileAnswer<'p>),
        Names(NamesAnswer<'p>),
        /// `None` stands for a module that is not part of the project.
        Module(Option<ModuleAnswer>),
        Type(&'p Decl),
        Member(&'p Member),
        Yes,
    }

    #[derive(Debug, Clone, Copy)]
    pub(crate) struct FileAnswer<'p> {
        pub module: Key,
        /// The path of the module that the file is part of.
        pub home: Name,
        /// Those of other modules that share files with it, so that it sees their private fields.
        pub friends: &'p [Name],
        /// One for each declared name, in the order of [`Item::names`].
        pub keys: &'p [Key],
        /// One for each item, and then one for each value of an enumeration.
        pub decls: &'p [Decl],
        /// Whether there is a file that nobody can read. It could declare anything.
        pub is_incomplete: bool,
    }

    #[derive(Debug, Clone)]
    pub(crate) struct NamesAnswer<'p> {
        pub decls: Arc<[&'p Decl]>,
        /// Whether a module that is not part of the project could have the name too.
        pub is_open: bool,
        /// Whether anything in the project has the name, or could have it because nobody can read a
        /// file.
        pub exists: bool,
        /// Whether the standard library declares the name.
        pub is_common: bool,
        /// What can be seen only if a `when` says so.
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

/// A name can have this many declarations that a file sees in others. With more it stays open, or
/// many small files that all use it would take very long. In large projects it is 200.
const MAX_SAME: usize = 2_000;

/// Which names of a module can be seen.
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

    /// How many names it compares.
    fn size(&self) -> usize {
        match self {
            Self::All => 0,
            Self::Only(names) | Self::Except(names) => names.len(),
        }
    }

    /// What one or the other allows.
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

    /// What both allow.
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

/// Modules with the names that can be seen of them, sorted.
#[derive(Debug, Clone, Default)]
struct Visible {
    all: Vec<(u32, Access)>,
    /// Those of which less can be seen if no `when` adds anything, with what that is.
    certain: Vec<(u32, Option<Access>)>,
}

impl Visible {
    fn access(&self, module: u32) -> Option<&Access> {
        let place = self
            .all
            .binary_search_by_key(&module, |(module, _)| *module);
        place.ok().map(|place| &self.all[place].1)
    }

    /// What can be seen of a module if no `when` adds anything, if that is less.
    fn reduced(&self, module: u32) -> Option<Option<&Access>> {
        let place = self
            .certain
            .binary_search_by_key(&module, |(module, _)| *module);
        place.ok().map(|place| self.certain[place].1.as_ref())
    }

    /// Whether a name of a module can be seen only if a `when` says so.
    fn is_maybe(&self, module: u32, name: Name) -> bool {
        let certain = self.reduced(module);
        certain.is_some_and(|access| !access.is_some_and(|access| access.allows(name)))
    }
}

/// What a module sees of another one because of an `import`, or shows of it because of an `export`.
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
    /// The file that is a module and includes this one, or the file itself.
    root: u32,
    /// The file that includes this part of a module, and the number of the `include`.
    included_by: Option<(u32, u32)>,
    /// Whether the module has it only if a `when` says so.
    is_maybe: bool,
    is_library: bool,
    /// Whether anything uses what it declares.
    is_used: bool,
    is_known: bool,
    facts: Facts,
    imports: Vec<Found>,
    includes: Vec<Found>,
    /// What each path in an `import` or `include` leads to.
    targets: FxHashMap<Name, Found>,
    keys: Vec<Key>,
    decls: Vec<Decl>,
    /// For a module: what it sees of others.
    visible: Visible,
    /// Modules that show it everything.
    private: Vec<u32>,
    /// The paths of modules that share files with it.
    friends: Vec<Name>,
}

#[derive(Debug, Default)]
pub struct Project {
    files: Vec<File>,
    paths: FxHashMap<Name, u32>,
    /// For the names of modules: files and the numbers of declarations.
    by_module: FxHashMap<(u32, Name), Vec<(u32, u32)>>,
    /// The modules that declare a name.
    by_name: FxHashMap<Name, Vec<u32>>,
    by_key: FxHashMap<Key, (u32, u32)>,
    members: FxHashMap<(Key, Name), Member>,
    /// What each module shows others.
    exported: Vec<Visible>,
    /// Names of anything in the repository, and names of members also in the library.
    names: FxHashSet<Name>,
    member_names: FxHashSet<Name>,
    /// Names that only a part of some code sees, and whether they can be those of routines.
    local_names: FxHashSet<(Name, bool)>,
    /// Names of anything that the parts of the library that are used declare.
    common_names: FxHashSet<Name>,
    /// The modules that declare converters.
    converters: Vec<(u32, (u32, u32))>,
    /// Whether nobody knows what some file of the repository declares.
    is_incomplete: bool,
}

/// Adds up what can be seen of modules.
#[derive(Default)]
struct Collected {
    all: FxHashMap<u32, Access>,
    certain: FxHashMap<u32, Option<Access>>,
}

impl Collected {
    /// Returns whether something new can be seen. What depends on a `when` has to come after
    /// everything else.
    fn add(&mut self, module: u32, access: &Access, is_maybe: bool, budget: &Budget) -> bool {
        // What is kept of it takes the memory of several steps, and joining it with what is known
        // makes that again.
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

/// Whether two items are the same thing: its declaration and its code, or what two alternatives of
/// a `when` declare.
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
        (What::Type(_), What::Type(_)) | (What::Variable { .. }, What::Variable { .. }) => {
            earlier.excludes(later)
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

/// Gives every name in the file a symbol.
fn keys(facts: &Facts, module: Key, symbols: &mut Symbols, budget: &Budget) -> Vec<Key> {
    let mut keys = Vec::new();
    let mut earlier: FxHashMap<Name, Vec<(&Item, Key)>> = FxHashMap::default();
    for item in &facts.items {
        let known = earlier.entry(item.name.name()).or_default();
        let size = match &item.what {
            What::Routine(routine) => routine.size(),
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
        // Nothing else can be the same as something later.
        let is_open = match &item.what {
            What::Routine(routine) => !routine.has_body,
            _ => false,
        };
        if is_open || !item.branches.is_empty() {
            known.push((item, own));
        }
        // Tuples with their numbers. The same one can be there for several names.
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

/// The place of a name in memory tells names of the same item apart.
pub(crate) fn address(name: &Ident) -> usize {
    std::ptr::from_ref(name) as usize
}

impl File {
    /// What the module can call itself.
    fn name(&self) -> Name {
        let name = self.path.rsplit('/').next().unwrap_or_default();
        name_of(name.rsplit_once('.').map_or(name, |(name, _)| name))
    }

    /// The declarations without any types, which are needed to look types up.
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
        // What all alternatives declare in the same way is there for certain.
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

/// Whether others can use all of these declarations of the same thing in the same way.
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
            project.declare_through(budget);
            project.infer_values(budget);
            (0..project.files.len()).for_each(|number| project.join_alternatives(number, budget));
        }
        project
    }

    /// Several declarations of the same thing say only what all of them say.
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

    /// Finds out what the paths in `import` and `include` mean. Returns the module `system`.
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

    /// A file that exactly one other includes and nobody imports is part of its module. All others
    /// are modules of their own.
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
            // Files can include each other. Then the first one is the module.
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

    /// Finds the parts of the library that the repository needs.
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
            self.local_names.extend(&file.facts.locals);
            for item in &file.facts.items {
                if let What::Routine(routine) = &item.what {
                    let injects = routine.injects.iter().map(|name| (*name, true));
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
                if is_library {
                    self.common_names.insert(decl.name);
                }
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

    /// Goes through the statements `export` to find what modules show others.
    fn find_visible(&mut self, system: Option<u32>, budget: &Budget) {
        let count = self.files.len();
        let used = (0..count as u32).filter(|number| self.files[*number as usize].is_used);
        let used = used.collect::<Vec<_>>();
        // What modules hand on, and the names that they hand on alone.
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
                    Found::Unknown => OUTSIDE,
                };
                let access = Access::of(&import.choice);
                imports[root].push(Shown {
                    with_private: import.with_private,
                    ..Shown::new(target, access, file.is_maybe || import.is_maybe)
                });
            }
            // The modules that the file knows under a name, and whether only a `when` says so.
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
                        Found::Unknown => OUTSIDE,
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
        // A name that is handed on alone can come from a module that hands it on alone too.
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
                        // Whatever is there for certain was added before.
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

    /// A file that several modules include, or that is a module too, cannot be a part of all of
    /// them. Instead each of them sees everything in it, and it could see what is in each of them.
    /// Returns whether the budget was enough.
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
                        // It is kept several times, for both modules.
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

    /// The modules from which a module sees a name.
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

    /// Everything that somebody sees who imports a module.
    fn closure(number: u32, handed: &[Vec<Shown>], budget: &Budget) -> Visible {
        let mut found = Collected::default();
        let mut waiting = vec![(number, Access::All)];
        // One for each module, because the same one can be there very often.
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

    /// Finds out which types the declarations have.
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
                // How often a type is declared, and how many of the declarations have a member.
                let mut counts: FxHashMap<(Id, Option<Name>), u32> = FxHashMap::default();
                for item in &file.facts.items {
                    item.names(&mut |_, name| {
                        if let Some(key) = keys.next() {
                            engine.ids.insert(address(name), Id::Key(*key));
                        }
                    });
                    let first = members.len();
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
                    // Alternatives of a `when` can have a field with different types, and it can be
                    // missing in one of them.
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

    /// A template also declares what those declare that it uses. Which one of several with the same
    /// name that is does not matter, because it only leaves names open.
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
                // If the template sees nothing with the name then the code around its call has it.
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

    /// Finds the types of values and results that only their code shows. A module comes after those
    /// that it imports.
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
            // The type of a declaration, or of one of its parameters.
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

    /// Declarations with a name in modules, as far as they can be seen, after those in `own`.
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
        // Returns whether there is room for more.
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
        // They lie apart in memory.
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
            is_common: self.common_names.contains(&name),
            maybe: maybe.into(),
        }
    }

    /// Whether a module includes only one of two files, because a `when` chooses between them.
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

    /// A module as another one sees it, or as it sees itself.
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
            Question::Type(key) => {
                let (file, position) = self.by_key.get(key)?;
                Answer::Type(self.files[*file as usize].decls.get(*position as usize)?)
            }
            Question::Member { of, name } => Answer::Member(self.members.get(&(*of, *name))?),
            Question::IsMember(name) => self.member_names.contains(name).then_some(Answer::Yes)?,
            Question::HasOther {
                of,
                name,
                is_routine,
            } => {
                let is_other = |module: &u32| {
                    let places = self.by_module.get(&(*module, *name)).into_iter().flatten();
                    let mut decls = places.filter_map(|(file, position)| {
                        self.files[*file as usize].decls.get(*position as usize)
                    });
                    // They lie apart in memory.
                    decls
                        .any(|decl| !budget.spend(8) || !decl.is_library && decl.id != Id::Key(*of))
                };
                let has_other = self.is_incomplete
                    || self.local_names.contains(&(*name, true))
                    || !is_routine
                        && (self.local_names.contains(&(*name, false))
                            || self.by_name.get(name).into_iter().flatten().any(is_other));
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
                    is_common: false,
                    maybe: Arc::default(),
                })
            }
            Question::Routines(name) => {
                let mut decls = Vec::new();
                for module in self.by_name.get(name).into_iter().flatten() {
                    let places = self.by_module.get(&(*module, *name))?;
                    // They lie apart in memory.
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
                    is_common: false,
                    maybe: Arc::default(),
                    decls: decls.into(),
                })
            }
        })
    }
}

/// What answers the questions of an [`Engine`].
pub(crate) trait World<'p> {
    fn ask(&self, question: Question) -> Option<Answer<'p>>;
    fn budget(&self) -> &Budget;
}

/// The project while it is put together.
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
