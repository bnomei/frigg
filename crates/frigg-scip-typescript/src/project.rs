//! Project-wide TypeScript name resolution across module specifiers, re-exports,
//! globals and configuration-specific augmentations.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use frigg_scip::{Budget, Key, Name, Source, Suffix, Symbols, stored, written};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::checker::MAX_MERGED;
use crate::config::{self, Found, Resolver, module_ending, module_name};
use crate::facts::{Facts, ModuleFacts, has_symbol, name_or_default};
use crate::ir::{
    Decl, DeclKind, Export, Expr, Imported, Jsx, Local, Meaning, ModuleKind, NONE, Names, Own,
    Type, Unit, WORDS, flags,
};

stored! {
    /// First symbol in a unit and its position among units sharing that symbol,
    /// such as function overloads.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct UnitId {
        pub(crate) first: Key,
        pub(crate) position: u32,
    }

    /// Declaration indices are meaningful only within their unit.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct DeclId {
        pub(crate) unit: UnitId,
        pub(crate) decl: u32,
    }

    /// Dependencies recorded by file resolution. `config` is the querying file's
    /// configuration path or [`NO_CONFIG`]. Imported code uses that same view of
    /// globals, so `Window` denotes one type throughout the query.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Question {
        /// A file's own symbol table.
        File(Name),
        Unit(UnitId),
        /// Declaration spelling for a callback invoked under another property name.
        CallbackName(Key),
        /// Declarations merged with this one under the caller's configuration.
        Merged { id: DeclId, config: Name },
        /// Name resolution in the module's lexical scope.
        Top { module: Key, name: Name, meaning: u8, config: Name },
        /// Global binding visible under this configuration.
        Global { config: Name, name: Name, meaning: u8 },
        /// Unique ambient `var` visible through the file's `globalThis`.
        GlobalVar { module: Key, name: Name },
        /// Resolve a module specifier relative to its importer.
        Target { module: Key, specifier: Name },
        Export { module: Key, name: Name, config: Name },
        /// Namespace supplying JSX element types.
        Jsx(Key),
        /// Whether the project could declare this name.
        Declared(Name),
        /// Possible targets for consumers in other languages.
        Known(Name),
        /// Whether a `templateUrl` references this file.
        Template(Name),
        /// A project augmentation adds this member to an external type.
        AddedOutside(Name),
        /// Unparsed code may declare this name.
        Unsure(Name),
        /// A shorthand callback can implement this contract. Not a call target.
        ReturnedMethod { owner: Key, name: Name },
    }
}

written! {
    #[derive(Debug, Clone)]
    pub enum Answer<'p> {
        File(Rc<FileAnswer<'p>>),
        Unit(&'p UnitInfo),
        CallbackName(&'p str),
        GlobalVar(Key),
        Entity(Entity),
        Yes,
        Known {
            is_declared: bool,
            /// Original declaration spellings behind this alias.
            renamed: &'p [Arc<str>],
        },
    }

    /// Resolution result using stable declaration identities.
    #[derive(Debug, Clone)]
    pub enum Entity {
        /// Merged declarations of the symbol.
        Symbol(Rc<[DeclId]>),
        Module(Space),
        /// Package or platform binding outside the repository.
        Outside,
        /// No unique target could be established.
        Unknown,
        /// Unparsed code may declare this name.
        Lost,
    }

    #[derive(Debug)]
    pub struct FileAnswer<'p> {
        pub(crate) config: Name,
        /// Whether `strictNullChecks` distinguishes `null` and `undefined` from other types.
        pub(crate) is_strict: Option<bool>,
        /// `strictFunctionTypes` controls parameter variance in function comparisons.
        pub(crate) has_strict_functions: Option<bool>,
        pub(crate) modules: Vec<OwnModule<'p>>,
    }

    #[derive(Debug)]
    pub(crate) struct OwnModule<'p> {
        pub key: Key,
        /// Whether other files can augment this module's declarations.
        pub is_open: bool,
        pub units: Vec<OwnUnit<'p>>,
    }

    #[derive(Debug)]
    pub(crate) struct OwnUnit<'p> {
        pub id: UnitId,
        pub keys: &'p [Option<Key>],
    }

    #[derive(Debug)]
    pub struct UnitInfo {
        pub(crate) module: Key,
        /// The primary declaration is external to the repository.
        pub(crate) is_outside: bool,
        /// Unit from the bundled declaration library.
        pub(crate) is_library: bool,
        /// Symbol keys indexed by declaration number.
        pub(crate) keys: Vec<Option<Key>>,
        pub(crate) unit: Unit,
    }
}

stored! {
    /// A module and its visible augmentations.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Space {
        /// Symbol key of the first module in the group.
        pub(crate) key: Key,
        /// The original module is external to the repository.
        pub(crate) is_partial: bool,
        /// Only the bundled library describes this module.
        pub(crate) is_library: bool,
    }
}

/// Resolution of a module specifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// Index of the first module in a merged space.
    Space(u32),
    Outside,
    /// Unresolved target that may be in the repository.
    Unknown,
    /// Damaged settings prevent reliable resolution.
    Lost,
}

/// Source of the module's JSX element types.
#[derive(Debug, Clone, Copy)]
enum JsxSource {
    Module(Target),
    Factory(Name),
}

#[derive(Debug)]
struct ModuleInfo {
    names: Names,
    /// Module specifier indices keyed by name.
    specifiers: FxHashMap<Name, u32>,
    key: Key,
    /// Index of the first unit.
    units: u32,
    unit_count: u32,
    config: Option<u32>,
    /// The file is included by `config`, not just below its directory.
    is_included: bool,
    /// File module enclosing an ambient block.
    around: Option<u32>,
    targets: Vec<Target>,
    jsx: JsxSource,
    /// Additional declarations and augmentations merged into this module.
    added: Vec<u32>,
    /// Target module of this augmentation.
    adds_to: Option<u32>,
    /// An augmentation reaches this module through a re-export.
    has_passed_on: bool,
    /// Only augmentations of this external module are available.
    is_partial: bool,
}

/// Project-local unit index and declaration index within that unit.
type Place = (u32, u32);

/// Resolution result using project-local indices.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Meant {
    Symbol(Vec<Place>),
    Module(u32),
    Outside,
    Unknown,
    /// Unparsed code may declare this name.
    Lost,
}

/// Shared index of declarations and module targets built from pruned file facts.
/// Lookups use the caller's configuration to decide which globals and augmentations merge.
#[derive(Debug)]
pub struct Project {
    /// Module ranges keyed by file path. The first module represents the file itself.
    files: FxHashMap<Name, (u32, u32)>,
    modules: Vec<ModuleInfo>,
    modules_by_key: FxHashMap<Key, u32>,
    units: Vec<UnitInfo>,
    unit_ids: Vec<UnitId>,
    units_by_id: FxHashMap<UnitId, u32>,
    callback_names: FxHashMap<Key, Box<str>>,
    returned_methods: FxHashSet<(Key, Name)>,
    /// Exclusive end of the bundled library's module range.
    library_end: u32,
    /// Declarations in the library that are visible everywhere.
    library: FxHashMap<Name, Vec<Place>>,
    /// First augmentation of a library module for each configuration.
    library_blocks: FxHashMap<(u32, Option<u32>), u32>,
    /// Modules in which a global name is declared.
    globals: FxHashMap<Name, Vec<u32>>,
    /// Globals declared under more than one configuration.
    mixed_globals: FxHashSet<Name>,
    declared: FxHashSet<Name>,
    /// Export aliases mapped to original declaration spellings.
    renamed: FxHashMap<Name, Vec<Arc<str>>>,
    templates: FxHashSet<Name>,
    /// A file with no usable facts may declare any name.
    has_unknown: bool,
    /// Members added to external types by project declarations.
    added_outside: FxHashSet<Name>,
    /// Names in unparsed code or augmentations with unresolved targets.
    unsure: FxHashSet<Name>,
    /// Augmentations applied through re-exports, grouped by original declaration.
    passed_on: FxHashMap<(u32, Name), Vec<(u32, Name)>>,
    /// Original declaration targeted by an augmentation through a re-export.
    adds_to: FxHashMap<(u32, Name), (u32, Name)>,
    configs: Vec<Visible>,
    configs_by_name: FxHashMap<Name, u32>,
    /// Configurations that import each augmentation file directly or transitively.
    viewers: FxHashMap<u32, FxHashSet<Option<u32>>>,
}

/// Global visibility shared by files using one configuration.
#[derive(Debug)]
struct Visible {
    /// Configuration path key.
    name: Name,
    /// Modules contributing global bindings to this configuration.
    modules: FxHashSet<u32>,
    /// Incomplete settings prevent reliable visibility checks.
    is_damaged: bool,
    is_strict: Option<bool>,
    has_strict_functions: Option<bool>,
}

/// Ambient declarations or augmentations grouped by module name and configuration.
type Blocks = BTreeMap<Box<str>, BTreeMap<Option<u32>, Vec<u32>>>;

fn add_block(blocks: &mut Blocks, name: Box<str>, config: Option<u32>, block: u32) {
    let all = blocks.entry(name).or_default().entry(config).or_default();
    all.push(block);
}

/// Configuration path sentinel for files without project settings.
pub(crate) const NO_CONFIG: &str = "";

struct Builder<'b> {
    project: Project,
    symbols: &'b mut Symbols,
    budget: &'b Budget,
    /// File paths paired with module indices.
    paths: Vec<(u32, String)>,
    /// Unparsed code may contain an ambient external module declaration.
    is_describable: bool,
    /// Sorted block indices with unresolved augmentation targets.
    unplaced: Vec<u32>,
    /// Augmentations targeting external modules.
    outside: Blocks,
    /// Return annotations and shorthand names, pending module resolution.
    typed_callbacks: Vec<(Place, Name)>,
}

impl Project {
    pub(crate) fn new(
        sources: Vec<Source<Facts>>,
        library_files: usize,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Self {
        let mut builder = Builder {
            project: Self {
                files: FxHashMap::default(),
                modules: Vec::new(),
                modules_by_key: FxHashMap::default(),
                units: Vec::new(),
                unit_ids: Vec::new(),
                units_by_id: FxHashMap::default(),
                callback_names: FxHashMap::default(),
                returned_methods: FxHashSet::default(),
                library_end: 0,
                library: FxHashMap::default(),
                library_blocks: FxHashMap::default(),
                globals: FxHashMap::default(),
                mixed_globals: FxHashSet::default(),
                declared: FxHashSet::default(),
                renamed: FxHashMap::default(),
                templates: FxHashSet::default(),
                has_unknown: false,
                added_outside: FxHashSet::default(),
                unsure: FxHashSet::default(),
                passed_on: FxHashMap::default(),
                adds_to: FxHashMap::default(),
                configs: Vec::new(),
                configs_by_name: FxHashMap::default(),
                viewers: FxHashMap::default(),
            },
            symbols,
            budget,
            paths: Vec::new(),
            is_describable: false,
            unplaced: Vec::new(),
            outside: Blocks::default(),
            typed_callbacks: Vec::new(),
        };
        let mut manifests = BTreeMap::new();
        let package = builder.symbols.package("");
        let mut unread = Vec::new();
        for (number, source) in sources.into_iter().enumerate() {
            if number == library_files {
                builder.project.library_end = builder.project.modules.len() as u32;
            }
            if budget.is_spent() {
                break;
            }
            match source.facts {
                Some(Facts::Manifest(text)) => {
                    manifests.insert(source.path, text);
                }
                // A stored file without a module is invalid.
                Some(Facts::File(facts)) if facts.modules.is_empty() => unread.push(source.path),
                Some(Facts::File(facts)) => {
                    if number >= library_files {
                        let project = &mut builder.project;
                        project.declared.extend(facts.declared);
                        project.declared.extend(&facts.lost);
                        // Only ambient blocks and scripts can augment external types.
                        let can_add = facts.modules.len() > 1
                            || facts.modules[0].names.kind != ModuleKind::Module
                            || facts.lost.contains(&WORDS.global)
                            || facts.lost.contains(&WORDS.module);
                        if can_add {
                            builder.is_describable |= describes_module(&facts.lost);
                            project.unsure.extend(facts.lost);
                        }
                    }
                    builder.add_file(package, source.path, facts.modules);
                }
                Some(Facts::Words(words)) => {
                    builder.is_describable |= describes_module(&words);
                    builder.project.declared.extend(&words);
                    builder.project.unsure.extend(words);
                    unread.push(source.path);
                }
                None if config::is_manifest(&source.path) => {
                    // Treat an unread manifest as malformed, not absent.
                    manifests.insert(source.path, "{".into());
                }
                None => {
                    builder.project.has_unknown = true;
                    builder.is_describable = true;
                    unread.push(source.path);
                }
            }
        }
        if builder.project.library_end == 0 {
            builder.project.library_end = builder.project.modules.len() as u32;
        }
        // Keep unread paths in module resolution so imports stay open rather than external.
        let known = builder.paths.iter().map(|(_, path)| path.as_str());
        let count = known.len();
        let paths = known.chain(unread.iter().map(String::as_str));
        let paths = paths.map(str::to_owned).collect::<Vec<_>>();
        let paths = paths.iter().map(String::as_str).collect::<Vec<_>>();
        let manifests = manifests.iter();
        let manifests = manifests.map(|(path, text)| (path.as_str(), &**text));
        let resolver = Resolver::new(&paths, &manifests.collect(), budget);
        builder.link(&resolver, count);
        builder.find_globals(&resolver);
        builder.place_additions();
        builder.find_passed_on();
        builder.find_added();
        builder.find_returned_methods();
        let packages = resolver.main_files();
        builder.find_renamed(packages.map(|(name, file)| (name, paths[file as usize])));
        builder.project
    }

    /// Includes and transitive imports both expose augmentations. Missing or damaged
    /// configuration must not rule out a potentially visible block.
    fn sees(&self, config: Option<u32>, block: u32) -> bool {
        let info = &self.modules[block as usize];
        let Some(own) = config.and_then(|config| self.configs.get(config as usize)) else {
            return true;
        };
        let viewers = info.around.and_then(|file| self.viewers.get(&file));
        info.config.is_none()
            || info.config == config
            || own.is_damaged
            || own.modules.contains(&block)
            || viewers.is_some_and(|all| all.contains(&config))
    }
}

/// Symbol group identity includes the enclosing key and, for anonymous scopes,
/// the containing unit and declaration indices.
type Group = (Key, u32, u32, u8, Name, bool);

/// Could the unparsed region contain `declare module "name"`?
fn describes_module(words: &[Name]) -> bool {
    words.contains(&WORDS.declare) && words.contains(&WORDS.module)
}

fn suffix(kind: DeclKind) -> Suffix {
    match kind {
        DeclKind::Class | DeclKind::Interface | DeclKind::Alias | DeclKind::Enum => Suffix::Type,
        DeclKind::Function | DeclKind::Method | DeclKind::Constructor => Suffix::Method,
        DeclKind::Namespace => Suffix::Namespace,
        _ => Suffix::Term,
    }
}

/// Whether a function-local declaration can affect other files.
fn is_seen_from_outside(decl: &Decl) -> bool {
    !decl.has(flags::LOCAL)
        || decl.has(flags::CALLBACK_CANDIDATE)
        || matches!(
            decl.kind,
            DeclKind::Class
                | DeclKind::Property
                | DeclKind::Method
                | DeclKind::Getter
                | DeclKind::Setter
                | DeclKind::Parameter
        )
}

impl Builder<'_> {
    fn add_file(&mut self, package: Key, path: String, modules: Vec<ModuleFacts>) {
        let first = self.project.modules.len() as u32;
        let file = self.symbols.share(package, Suffix::Namespace, &path);
        let count = modules.len() as u32;
        self.project.files.insert(Name::of(&path), (first, count));
        self.paths.push((first, path));
        for (number, module) in modules.into_iter().enumerate() {
            let key = match module.names.kind {
                _ if number == 0 => file,
                ModuleKind::Global => self.symbols.add(file, Suffix::Namespace, "global"),
                _ => {
                    let name = &module.names.name;
                    self.symbols.add(file, Suffix::Namespace, name)
                }
            };
            let units = self.project.units.len() as u32;
            let unit_count = module.units.len() as u32;
            let number = self.project.modules.len() as u32;
            self.add_units(key, module.units);
            let texts = module.names.specifiers.iter().enumerate();
            let specifiers = texts.map(|(number, text)| {
                _ = self.budget.spend(text.len() / 16 + 1);
                (Name::of(text), number as u32)
            });
            let specifiers = specifiers.collect();
            self.project.modules_by_key.insert(key, number);
            self.project.modules.push(ModuleInfo {
                names: module.names,
                specifiers,
                key,
                units,
                unit_count,
                config: None,
                is_included: false,
                around: (number > first).then_some(first),
                targets: Vec::new(),
                jsx: JsxSource::Module(Target::Unknown),
                added: Vec::new(),
                adds_to: None,
                has_passed_on: false,
                is_partial: false,
            });
        }
    }

    fn add_units(&mut self, module: Key, units: Vec<crate::facts::UnitFacts>) {
        let mut groups = FxHashMap::<Group, Key>::default();
        let mut positions = FxHashMap::<Key, u32>::default();
        for (number, facts) in units.into_iter().enumerate() {
            let unit = facts.unit;
            let mut keys = vec![None; unit.decls.len()];
            for decl in 1..unit.decls.len() as u32 {
                let mut maker = KeyMaker {
                    symbols: self.symbols,
                    budget: self.budget,
                    module,
                    number: number as u32,
                    unit: &unit,
                    texts: &facts.texts,
                    callback_names: &mut self.project.callback_names,
                    groups: &mut groups,
                    keys: &mut keys,
                };
                maker.key_of(decl);
                // Open names are spelling-based. A renamed callback does not
                // implicate an unrelated method named after its local binding.
                let property = &unit.decls[decl as usize];
                if property.has(flags::BINDING_PROPERTY)
                    && let Some(object) = unit.decls.get(property.parent as usize)
                    && object.has(flags::RETURNED)
                    && let Some(factory) = unit.decls.get(object.parent as usize)
                    && factory.has(flags::RETURNS_CALLBACK)
                    && let Some(Expr::Name { binding, .. }) =
                        unit.exprs.get(property.value as usize)
                    && binding.name == property.name
                    && let Some(callback) = unit.decls.get(binding.local as usize)
                    && callback.has(flags::CALLBACK_CANDIDATE)
                    && callback.parent == object.parent
                {
                    let annotation = (self.project.units.len() as u32, factory.ty);
                    self.typed_callbacks.push((annotation, property.name));
                }
            }
            let first = keys.iter().flatten().next().copied().unwrap_or(module);
            let position = positions.entry(first).or_default();
            let id = UnitId {
                first,
                position: *position,
            };
            *position += 1;
            let number = self.project.units.len() as u32;
            self.project.units_by_id.insert(id, number);
            self.project.unit_ids.push(id);
            self.project.units.push(UnitInfo {
                module,
                is_outside: false,
                is_library: false,
                keys,
                unit,
            });
        }
    }

    /// Resolve module specifiers. Only the first `known` file paths have module records.
    fn link(&mut self, resolver: &Resolver<'_>, known: usize) {
        let budget = self.budget;
        let library_end = self.project.library_end;
        for (module, path) in &self.paths {
            if *module >= library_end {
                let file = &mut self.project.modules[*module as usize];
                (file.config, file.is_included) = resolver.config_of(path);
            }
        }
        // Ambient blocks augment existing modules in module files and declare them in scripts.
        let mut described = Blocks::default();
        let mut library = FxHashMap::<Box<str>, u32>::default();
        let mut adding = Vec::new();
        for number in 0..self.project.modules.len() as u32 {
            let module = &self.project.modules[number as usize];
            let Some(around) = module.around else {
                continue;
            };
            let around = &self.project.modules[around as usize];
            let config = around.config;
            let is_script = around.names.kind == ModuleKind::Script;
            let name = module.names.name.clone();
            let kind = module.names.kind;
            self.project.modules[number as usize].config = config;
            if kind != ModuleKind::Ambient {
                continue;
            }
            if number < library_end {
                library.insert(name, number);
            } else if is_script {
                add_block(&mut described, name, config, number);
            } else {
                adding.push(number);
            }
        }
        let patterns = described.iter().filter_map(|(name, blocks)| {
            let (before, after) = name.split_once('*')?;
            Some((before, after, blocks))
        });
        // Match wildcard modules by longest literal prefix.
        let mut patterns = patterns.collect::<Vec<_>>();
        patterns.sort_by_key(|(before, ..)| std::cmp::Reverse(before.len()));

        let file_of = |module: u32| self.path_of(module);
        // Prefer the caller's configuration, then a uniquely included group.
        // Fall back to a sole group, never an arbitrary choice among several.
        let visible = |blocks: &BTreeMap<Option<u32>, Vec<u32>>, config: Option<u32>| {
            if config.is_some_and(|config| resolver.is_damaged(config)) {
                let mut all = blocks.values().flatten();
                return all.next().copied().filter(|_| all.next().is_none());
            }
            if let Some(own) = blocks.get(&config) {
                return Some(own[0]);
            }
            let includes = |block: &u32| {
                budget.spend(1)
                    && config
                        .is_some_and(|config| resolver.config_includes(config, file_of(*block)))
            };
            let mut found = blocks.values().filter(|own| own.iter().any(includes));
            match (found.next(), found.next()) {
                (Some(own), None) => Some(own[0]),
                (None, _) if blocks.len() == 1 => blocks.values().next().map(|own| own[0]),
                _ => None,
            }
        };
        let find = |module: u32, specifier: &str| -> Target {
            if module < library_end {
                return library
                    .get(specifier)
                    .map_or(Target::Outside, |module| Target::Space(*module));
            }
            let config = self.project.modules[module as usize].config;
            let found = resolver.resolve(file_of(module), config, specifier);
            // Prefer a resolved project file to an ambient declaration.
            if let Found::File(file) = found {
                return match self.paths[..known].get(file as usize) {
                    Some((module, _)) => Target::Space(*module),
                    None => Target::Unknown,
                };
            }
            if found == Found::Lost {
                return Target::Lost;
            }
            if let Some(blocks) = described.get(specifier) {
                return visible(blocks, config).map_or(Target::Unknown, Target::Space);
            }
            let mut fitting = Vec::new();
            for (before, after, blocks) in &patterns {
                if !budget.spend(4) {
                    return Target::Unknown;
                }
                if fitting
                    .first()
                    .is_some_and(|(length, _)| *length > before.len())
                {
                    break;
                }
                if specifier.len() >= before.len() + after.len()
                    && specifier.starts_with(before)
                    && specifier.ends_with(after)
                {
                    fitting.push((before.len(), visible(blocks, config)));
                }
            }
            // Break equal-prefix ties by source order within one file only.
            // There is no defined order between files.
            if let Some((_, first)) = fitting.first() {
                let blocks = fitting.iter().map(|(_, block)| *block);
                let around = |block: u32| self.project.modules[block as usize].around;
                let blocks = blocks.collect::<Option<Vec<_>>>().unwrap_or_default();
                let is_one_file = blocks
                    .iter()
                    .all(|block| first.is_some_and(|first| around(first) == around(*block)));
                let first = blocks.into_iter().min().filter(|_| is_one_file);
                return first.map_or(Target::Unknown, Target::Space);
            }
            match found {
                Found::Outside => Target::Outside,
                _ => Target::Unknown,
            }
        };
        let mut outside = Blocks::default();
        let mut additions = Vec::new();
        let mut unplaced = Vec::new();
        let groups = described.values().flat_map(BTreeMap::values);
        for blocks in groups {
            additions.extend(blocks[1..].iter().map(|block| (blocks[0], *block)));
        }
        for number in adding {
            let module = &self.project.modules[number as usize];
            let name = &module.names.name;
            match find(number, name) {
                Target::Space(target) => additions.push((target, number)),
                Target::Outside => add_block(&mut outside, name.clone(), module.config, number),
                Target::Unknown | Target::Lost => unplaced.push(number),
            }
        }
        let is_describable = self.is_describable;
        let from_outside = |name: &str| {
            // Select a provisional block until configuration visibility is known.
            let block = outside.get(name).and_then(|blocks| blocks.values().next());
            let block = block.map(|own| own[0]);
            let block = block.or_else(|| library.get(name).copied());
            let other = match is_describable {
                true => Target::Unknown,
                false => Target::Outside,
            };
            block.map_or(other, Target::Space)
        };
        let find_all = |number: u32, specifier: &str| {
            let has_time = budget.spend(specifier.len() / 16 + 1);
            let target = has_time.then(|| find(number, specifier));
            match target.unwrap_or(Target::Unknown) {
                Target::Outside => from_outside(specifier),
                target => target,
            }
        };
        let targets = self.project.modules.iter().enumerate();
        let targets = targets.map(|(number, module)| {
            let number = number as u32;
            let specifiers = module.names.specifiers.iter();
            let targets = specifiers.map(|specifier| find_all(number, specifier));
            let targets = targets.collect::<Vec<_>>();
            let from_settings = || module.config.and_then(|config| resolver.jsx_module(config));
            let jsx = match module.names.jsx {
                Jsx::Module(number) => {
                    let target = targets.get(number as usize).copied();
                    JsxSource::Module(target.unwrap_or(Target::Unknown))
                }
                Jsx::Factory(name) => JsxSource::Factory(name),
                Jsx::Settings if module.config.is_some_and(|own| resolver.is_damaged(own)) => {
                    JsxSource::Module(Target::Lost)
                }
                Jsx::Settings => match from_settings() {
                    Some(text) => JsxSource::Module(find_all(number, &text)),
                    None => JsxSource::Factory(resolver.jsx_factory(module.config)),
                },
            };
            (targets, jsx)
        });
        let targets = targets.collect::<Vec<_>>();
        let groups = outside.iter();
        let groups = groups.flat_map(|(name, all)| all.values().map(move |own| (name, own)));
        for (name, blocks) in groups {
            for block in blocks {
                self.project.modules[*block as usize].is_partial = true;
            }
            additions.extend(blocks[1..].iter().map(|block| (blocks[0], *block)));
            additions.extend(library.get(name).map(|module| (blocks[0], *module)));
        }
        self.outside = outside;
        self.unplaced = unplaced;
        for (module, (targets, jsx)) in self.project.modules.iter_mut().zip(targets) {
            module.targets = targets;
            module.jsx = jsx;
        }
        for (target, block) in additions {
            let added = &mut self.project.modules[target as usize].added;
            if target != block {
                added.push(block);
                if block >= library_end {
                    self.project.modules[block as usize].adds_to = Some(target);
                }
            }
        }
        self.find_viewers();
        for module in &mut self.project.modules[..library_end as usize] {
            module.is_partial = module.names.kind == ModuleKind::Ambient;
        }
    }

    fn find_viewers(&mut self) {
        let modules = &self.project.modules;
        let own = || {
            (0u32..)
                .zip(modules)
                .skip(self.project.library_end as usize)
        };
        let file = |module: u32| modules[module as usize].around.unwrap_or(module);
        let blocks = own().filter(|(_, module)| module.adds_to.is_some() || module.is_partial);
        let blocks = blocks.filter_map(|(_, module)| module.around);
        let blocks = blocks.collect::<BTreeSet<_>>();
        let mut by_config = BTreeMap::<Option<u32>, Vec<u32>>::new();
        for (number, module) in own().filter(|(_, module)| module.around.is_none()) {
            by_config.entry(module.config).or_default().push(number);
        }
        if blocks.is_empty() || by_config.len() == 1 {
            return;
        }
        // Traverse from the smaller set of roots: configurations or augmentation files.
        let is_from_configs = by_config.len() < blocks.len();
        let mut next = vec![Vec::new(); modules.len()];
        for (number, module) in own() {
            for target in &module.targets {
                // Importing an external module does not import its augmentation files.
                if let Target::Space(target) = target
                    && self.budget.spend(1)
                    && !modules[*target as usize].is_partial
                {
                    let (importer, target) = (file(number), file(*target));
                    match is_from_configs {
                        true => next[importer as usize].push(target),
                        false => next[target as usize].push(importer),
                    }
                }
            }
        }
        let mut seen = vec![0; modules.len()];
        let mut round = 0;
        let mut reached = |starts: &[u32]| {
            round += 1;
            let mut all = starts.to_vec();
            all.iter().for_each(|file| seen[*file as usize] = round);
            let mut done = 0;
            while let Some(file) = all.get(done) {
                done += 1;
                let next = &next[*file as usize];
                if !self.budget.spend(next.len() + 1) {
                    break;
                }
                for file in next {
                    if std::mem::replace(&mut seen[*file as usize], round) != round {
                        all.push(*file);
                    }
                }
            }
            all
        };
        let mut viewers = FxHashMap::<u32, FxHashSet<Option<u32>>>::default();
        let mut add = |block: u32, config: Option<u32>| {
            let all = viewers.entry(block).or_default();
            // Charge the budget for each retained configuration membership.
            if !all.contains(&config) && self.budget.spend(16) {
                all.insert(config);
            }
        };
        if is_from_configs {
            for (config, files) in &by_config {
                let all = reached(files);
                let all = all.iter().filter(|file| blocks.contains(file));
                all.for_each(|file| add(*file, *config));
            }
        } else {
            for block in blocks {
                let all = reached(&[block]);
                all.iter()
                    .for_each(|file| add(block, modules[*file as usize].config));
            }
        }
        self.project.viewers = viewers;
    }

    /// Select external module augmentations visible to each file.
    fn place_additions(&mut self) {
        let project = &self.project;
        let library = project.modules[..project.library_end as usize].iter();
        let library = (0u32..)
            .zip(library)
            .filter(|(_, module)| module.is_partial);
        let library = library.map(|(number, module)| (&*module.names.name, number));
        let library = library.collect::<FxHashMap<_, _>>();
        let budget = self.budget;
        // Use the first block as the representative of a visible augmentation group.
        let place = |blocks: &BTreeMap<Option<u32>, Vec<u32>>, config: Option<u32>| {
            if let Some(own) = blocks.get(&config) {
                return Target::Space(own[0]);
            }
            let sees = |block: &u32| budget.spend(1) && project.sees(config, *block);
            let mut found = blocks.values().filter(|own| own.iter().any(sees));
            match (found.next(), found.next()) {
                (None, _) => Target::Outside,
                (Some(own), None) if sees(&own[0]) => Target::Space(own[0]),
                _ => Target::Unknown,
            }
        };
        let from_outside =
            |name: &str, config: Option<u32>| match place(&self.outside[name], config) {
                Target::Outside => match library.get(name) {
                    Some(module) => Target::Space(*module),
                    None if self.is_describable => Target::Unknown,
                    None => Target::Outside,
                },
                target => target,
            };
        let mut found = Vec::new();
        let own = project.modules.iter().enumerate();
        for (number, module) in own.skip(project.library_end as usize) {
            let targets = module.targets.iter().enumerate();
            let targets = targets.map(|(index, target)| (Some(index), *target));
            let jsx = match module.jsx {
                JsxSource::Module(target) => Some((None, target)),
                JsxSource::Factory(_) => None,
            };
            for (index, target) in targets.chain(jsx) {
                if let Target::Space(block) = target
                    && block >= project.library_end
                    && let block = &project.modules[block as usize]
                    && block.is_partial
                {
                    found.push((
                        number,
                        index,
                        from_outside(&block.names.name, module.config),
                    ));
                }
            }
        }
        let configs = project.modules.iter().map(|module| module.config);
        let configs = configs.collect::<FxHashSet<_>>();
        let mut library_blocks = FxHashMap::default();
        for (name, module) in &library {
            let Some(blocks) = self.outside.get(*name) else {
                continue;
            };
            for config in &configs {
                if let Target::Space(block) = place(blocks, *config) {
                    library_blocks.insert((*module, *config), block);
                }
            }
        }
        self.project.library_blocks = library_blocks;
        for (number, index, target) in found {
            let module = &mut self.project.modules[number];
            match index {
                Some(index) => module.targets[index] = target,
                None => module.jsx = JsxSource::Module(target),
            }
        }
    }

    fn find_globals(&mut self, resolver: &Resolver<'_>) {
        let project = &mut self.project;
        let mut with_globals = Vec::new();
        for (number, module) in project.modules.iter().enumerate() {
            let number = number as u32;
            let names = &module.names;
            let is_library = number < project.library_end;
            let has_globals = matches!(names.kind, ModuleKind::Script | ModuleKind::Global);
            if is_library {
                for (name, local) in names.locals.iter().filter(|_| has_globals) {
                    if let Local::Decl { unit, decl } = local
                        && *unit < module.unit_count
                    {
                        let place = (module.units + unit, *decl);
                        project.library.entry(*name).or_default().push(place);
                    }
                }
                continue;
            }
            if let Some(name) = names.global_name {
                project.globals.entry(name).or_default().push(number);
                with_globals.push(number);
            }
            if module.adds_to.is_some() || module.is_partial {
                with_globals.push(number);
            }
            if !has_globals || names.locals.is_empty() {
                continue;
            }
            with_globals.push(number);
            for (name, _) in &names.locals {
                let all = project.globals.entry(*name).or_default();
                if all.last() != Some(&number) {
                    all.push(number);
                }
            }
        }
        let config = |module: &u32| project.modules[*module as usize].config;
        let mixed = project.globals.iter().filter(|(_, modules)| {
            let first = config(&modules[0]);
            !self.budget.spend(modules.len() / 8) || modules.iter().any(|all| config(all) != first)
        });
        project.mixed_globals = mixed.map(|(name, _)| *name).collect();
        let used = project.modules.iter().filter_map(|module| module.config);
        let used = used.collect::<FxHashSet<_>>();
        let count = used.iter().max().map_or(0, |last| last + 1);
        for config in 0..count {
            let name = Name::of(resolver.config_path(config));
            let mut visible = FxHashSet::default();
            for number in with_globals.iter().filter(|_| used.contains(&config)) {
                let at = self.paths.partition_point(|(first, _)| first <= number);
                let path = &self.paths[at - 1].1;
                if !self.budget.spend(4) {
                    break;
                }
                if project.modules[*number as usize].config == Some(config)
                    || resolver.config_includes(config, path)
                {
                    visible.insert(*number);
                }
            }
            project.configs_by_name.insert(name, config);
            project.configs.push(Visible {
                name,
                modules: visible,
                is_damaged: resolver.is_damaged(config),
                is_strict: resolver.is_strict(config),
                has_strict_functions: resolver.has_strict_functions(config),
            });
        }
    }

    /// Collect aliases for non-TypeScript consumers, including package and path
    /// names for default exports.
    fn find_renamed<'n>(&mut self, packages: impl Iterator<Item = (&'n str, &'n str)>) {
        let project = &self.project;
        let mut renamed = FxHashMap::<Name, Vec<Arc<str>>>::default();
        let mut known = FxHashSet::default();
        let mut add = |name: Name, own: Name, text: Arc<str>| {
            if known.insert((name, own)) {
                renamed.entry(name).or_default().push(text);
            }
        };
        for (name, path) in packages {
            let path = module_name(path);
            add(Name::of(name), Name::of(&path), path.into());
        }
        for (module, path) in &self.paths {
            let path = module_name(path);
            let name = Name::of(&path);
            let mut renamed = project.modules[*module as usize].names.renamed.iter();
            if renamed.any(|(own, _)| *own == name)
                && let Some(ending) = module_ending(&path)
            {
                add(Name::of(&ending), name, path.into());
            }
        }
        // Multiple modules can re-export the same declaration.
        let mut modules = FxHashMap::<u32, (Name, Arc<str>)>::default();
        for module in &project.modules[project.library_end as usize..] {
            for (name, own) in &module.names.renamed {
                let target = match own {
                    Own::Name(own) => {
                        add(*name, Name::of(own), own[..].into());
                        continue;
                    }
                    Own::Default(specifier) => module.targets.get(*specifier as usize),
                };
                if let Some(Target::Space(target)) = target {
                    let (own, text) = modules.entry(*target).or_insert_with(|| {
                        let names = &project.modules[*target as usize].names;
                        let text: Arc<str> = match names.kind {
                            ModuleKind::Ambient => names.name[..].into(),
                            _ => module_name(self.path_of(*target)).into(),
                        };
                        (Name::of(&text), text)
                    });
                    add(*name, *own, text.clone());
                }
            }
        }
        self.project.renamed = renamed;
        let modules = self.project.modules.iter();
        let templates = modules.flat_map(|module| &module.names.templates);
        self.project.templates = templates.copied().collect();
    }

    fn path_of(&self, module: u32) -> &str {
        let at = self.paths.partition_point(|(first, _)| *first <= module);
        &self.paths[at - 1].1
    }

    /// If `a` re-exports `X` from `b`, `declare module "a" { interface X {} }` augments `b.X`.
    fn find_passed_on(&mut self) {
        let project = &self.project;
        let mut finder = Finder {
            project,
            budget: self.budget,
            asker: None,
            visited: FxHashSet::default(),
        };
        let mut found = Vec::new();
        for (number, module) in project.modules.iter().enumerate() {
            let Some(main) = module.adds_to else {
                continue;
            };
            let mut last = None;
            for (name, _) in &module.names.locals {
                if last.replace(*name) == Some(*name) || !self.budget.spend(1) {
                    continue;
                }
                let is_own = !project.modules[main as usize]
                    .names
                    .locals_of(*name)
                    .is_empty();
                finder.visited.clear();
                if !is_own
                    && let Some(Meant::Symbol(places)) = finder.module_export(main, *name)
                    && let Some(place) = places.first()
                    && let Some(decl) = project.decl(*place)
                    && decl.parent == NONE
                    && let owner = project.units[place.0 as usize].module
                    && let Some(owner) = project.modules_by_key.get(&owner)
                    && *owner != number as u32
                {
                    found.push(((number as u32, *name), (*owner, decl.name)));
                }
            }
        }
        for (block, owner) in found {
            self.project.passed_on.entry(owner).or_default().push(block);
            self.project.adds_to.insert(block, owner);
            self.project.modules[owner.0 as usize].has_passed_on = true;
        }
    }

    /// Keep coverage open only on the named contract, not every method with
    /// this spelling. No implementation identity flows back through the type.
    fn find_returned_methods(&mut self) {
        let mut finder = Finder {
            project: &self.project,
            budget: self.budget,
            asker: None,
            visited: FxHashSet::default(),
        };
        let mut methods = FxHashSet::default();
        for &(annotation, name) in &self.typed_callbacks {
            if !self.budget.spend(1) {
                break;
            }
            for (unit, decl) in finder.named_by(annotation) {
                if let Some(Some(owner)) = self.project.units[unit as usize].keys.get(decl as usize)
                {
                    methods.insert((*owner, name));
                }
            }
        }
        self.project.returned_methods = methods;
    }

    /// Identify project augmentations of external types and their member names.
    fn find_added(&mut self) {
        let project = &mut self.project;
        let mut waiting = Vec::new();
        let mut unplaced = Vec::new();
        for (number, module) in project.modules.iter().enumerate() {
            let is_library = (number as u32) < project.library_end;
            // `interface A` in a script can add to an `A` that is global in a package.
            let is_script = module.names.kind == ModuleKind::Script;
            let is_global = module.names.kind == ModuleKind::Global
                || (is_script && module.names.is_declaration);
            let is_unplaced = self.unplaced.binary_search(&(number as u32)).is_ok();
            if !is_library && !module.is_partial && !is_global && !is_unplaced {
                continue;
            }
            for unit in module.units..module.units + module.unit_count {
                let info = &mut project.units[unit as usize];
                info.is_library = is_library;
                info.is_outside = is_library || module.is_partial;
                if !is_library && self.budget.spend(info.unit.decls.len()) {
                    let decls = 0..info.unit.decls.len() as u32;
                    let all = if is_unplaced {
                        &mut unplaced
                    } else {
                        &mut waiting
                    };
                    all.extend(decls.map(|decl| (unit, decl)));
                }
            }
        }
        let added = self.members_of(waiting);
        self.project.added_outside.extend(added);
        // `globalThis.a` and `window.a` can mean `declare global { var a }`.
        let globals = self.project.globals.keys().copied();
        self.project.added_outside.extend(globals);
        let added = self.members_of(unplaced);
        self.project.unsure.extend(added);
    }

    /// Collect direct and inherited member names.
    fn members_of(&self, mut waiting: Vec<Place>) -> Vec<Name> {
        let mut finder = Finder {
            project: &self.project,
            budget: self.budget,
            asker: None,
            visited: FxHashSet::default(),
        };
        let mut added = Vec::new();
        let mut known = FxHashSet::default();
        while let Some(place) = waiting.pop() {
            let Some(decl) = finder.project.decl(place) else {
                continue;
            };
            if !known.insert(place) || !self.budget.spend(1) {
                continue;
            }
            match decl.kind {
                DeclKind::Property | DeclKind::Method | DeclKind::Getter => {
                    added.push(decl.name);
                }
                DeclKind::Interface | DeclKind::Class | DeclKind::Alias => {
                    // Base declarations may belong to other modules.
                    let bases = decl.bases.iter().chain([&decl.ty]);
                    for base in bases {
                        waiting.extend(finder.named_by((place.0, *base)));
                    }
                    let members = decl.members.iter();
                    waiting.extend(members.map(|member| (place.0, *member)));
                }
                _ => {}
            }
        }
        added
    }
}

/// Assign symbol keys to externally visible declarations of one unit.
struct KeyMaker<'m> {
    symbols: &'m mut Symbols,
    budget: &'m Budget,
    module: Key,
    number: u32,
    unit: &'m Unit,
    texts: &'m [Box<str>],
    callback_names: &'m mut FxHashMap<Key, Box<str>>,
    groups: &'m mut FxHashMap<Group, Key>,
    keys: &'m mut [Option<Key>],
}

impl KeyMaker<'_> {
    fn key_of(&mut self, number: u32) -> Option<Key> {
        let index = number as usize;
        if let Some(key) = *self.keys.get(index)? {
            return Some(key);
        }
        let decl = &self.unit.decls[index];
        let is_named = decl.has(flags::NAMED)
            || (decl.parent == NONE && !decl.has(flags::EXPRESSION | flags::COMPUTED));
        if !is_named || !has_symbol(decl) || !is_seen_from_outside(decl) {
            return None;
        }
        // Use the nearest ancestor with a symbol. Disambiguate anonymous scopes
        // below it by unit and declaration index.
        let mut around = self.module;
        let mut anonymous = NONE;
        let mut at = decl.parent;
        while at != NONE && self.budget.spend(1) {
            let parent = self.unit.decls.get(at as usize)?;
            if let Some(key) = self.budget.deeper(|| self.key_of(at)).flatten() {
                around = key;
                break;
            }
            if anonymous == NONE {
                anonymous = at;
            }
            at = parent.parent;
        }
        let text = self.texts.get(index).map_or("", |text| text);
        let (name, text) = name_or_default(decl, text);
        // A block-scoped const cannot merge with a sibling block's namesake.
        // Use a method descriptor so the returned property's term key is unchanged.
        if decl.has(flags::CALLBACK_CANDIDATE) {
            let key = self.symbols.add(around, Suffix::Method, &text);
            self.callback_names.insert(key, text);
            self.keys[index] = Some(key);
            return Some(key);
        }
        let suffix = suffix(decl.kind);
        let group = (
            around,
            if anonymous == NONE {
                0
            } else {
                self.number + 1
            },
            anonymous,
            suffix as u8,
            name,
            decl.has(flags::STATIC),
        );
        let key = match self.groups.get(&group) {
            Some(key) => *key,
            None => {
                let key = self.symbols.add(around, suffix, &text);
                self.groups.insert(group, key);
                key
            }
        };
        self.keys[index] = Some(key);
        Some(key)
    }
}

// Project queries.

struct Finder<'p> {
    project: &'p Project,
    budget: &'p Budget,
    /// Outer `None` uses each module's own config. `Some(None)` selects an unconfigured caller.
    asker: Option<Option<u32>>,
    visited: FxHashSet<(u32, Name)>,
}

impl Project {
    pub(crate) fn answer<'p>(&'p self, question: &Question, budget: &Budget) -> Option<Answer<'p>> {
        let mut finder = Finder {
            project: self,
            budget,
            asker: match *question {
                Question::Merged { config, .. }
                | Question::Top { config, .. }
                | Question::Export { config, .. } => {
                    Some(self.configs_by_name.get(&config).copied())
                }
                _ => None,
            },
            visited: FxHashSet::default(),
        };
        let meant = match *question {
            Question::File(path) => return self.file(path, budget),
            Question::Unit(id) => {
                let unit = *self.units_by_id.get(&id)?;
                return Some(Answer::Unit(&self.units[unit as usize]));
            }
            Question::CallbackName(key) => {
                return Some(Answer::CallbackName(self.callback_names.get(&key)?));
            }
            Question::ReturnedMethod { owner, name } => {
                return self
                    .returned_methods
                    .contains(&(owner, name))
                    .then_some(Answer::Yes);
            }
            Question::Declared(name) => return self.is_declared(name).then_some(Answer::Yes),
            Question::Known(name) => {
                let is_declared = self.declared.contains(&name);
                let renamed = self.renamed.get(&name).map_or(&[][..], Vec::as_slice);
                let known = Answer::Known {
                    is_declared,
                    renamed,
                };
                return (is_declared || !renamed.is_empty()).then_some(known);
            }
            Question::Template(name) => {
                let is_named = self.templates.contains(&name);
                return (is_named || self.is_unsure(WORDS.template_url)).then_some(Answer::Yes);
            }
            Question::AddedOutside(name) => {
                let is_added = self.added_outside.contains(&name) || self.is_unsure(name);
                return is_added.then_some(Answer::Yes);
            }
            Question::Unsure(name) => return self.is_unsure(name).then_some(Answer::Yes),
            Question::Merged { id, .. } => {
                let unit = *self.units_by_id.get(&id.unit)?;
                finder.merged_with((unit, id.decl)).map(Meant::Symbol)
            }
            Question::Top {
                module,
                name,
                meaning,
                ..
            } => {
                let module = *self.modules_by_key.get(&module)?;
                Some(finder.top(module, name, Meaning(meaning)))
            }
            Question::Global {
                config,
                name,
                meaning,
            } => {
                let config = self.configs_by_name.get(&config).copied();
                Some(finder.global(name, config, None, Meaning(meaning)))
            }
            Question::GlobalVar { module, name } => {
                return self.global_var(module, name, budget).map(Answer::GlobalVar);
            }
            Question::Target { module, specifier } => {
                let module = *self.modules_by_key.get(&module)?;
                let number = self.modules[module as usize].specifiers.get(&specifier)?;
                Some(finder.target(module, *number))
            }
            Question::Jsx(module) => {
                let module = *self.modules_by_key.get(&module)?;
                Some(finder.jsx(module))
            }
            Question::Export { module, name, .. } => {
                let module = *self.modules_by_key.get(&module)?;
                finder.export(module, name)
            }
        };
        Some(Answer::Entity(self.entity(meant?)))
    }

    fn is_unsure(&self, name: Name) -> bool {
        self.has_unknown || self.unsure.contains(&name)
    }

    fn is_declared(&self, name: Name) -> bool {
        self.has_unknown || self.declared.contains(&name)
    }

    fn entity(&self, meant: Meant) -> Entity {
        match meant {
            Meant::Symbol(places) => {
                let decls = places.into_iter().map(|(unit, decl)| DeclId {
                    unit: self.unit_ids[unit as usize],
                    decl,
                });
                Entity::Symbol(decls.collect())
            }
            Meant::Module(module) => {
                let is_library = module < self.library_end;
                let module = &self.modules[module as usize];
                Entity::Module(Space {
                    key: module.key,
                    is_partial: module.is_partial,
                    is_library,
                })
            }
            Meant::Outside => Entity::Outside,
            Meant::Unknown => Entity::Unknown,
            Meant::Lost => Entity::Lost,
        }
    }

    fn file<'p>(&'p self, path: Name, budget: &Budget) -> Option<Answer<'p>> {
        let (first, count) = *self.files.get(&path)?;
        let modules = &self.modules[first as usize..(first + count) as usize];
        let config = modules[0].config;
        let config = config.map(|config| &self.configs[config as usize]);
        let is_strict = config.and_then(|config| config.is_strict);
        let has_strict_functions = config.and_then(|config| config.has_strict_functions);
        let config = config.map_or(Name::of(NO_CONFIG), |config| config.name);
        let modules = modules.iter().map(|module| {
            let units = module.units as usize..(module.units + module.unit_count) as usize;
            let units = units.map(|unit| OwnUnit {
                id: self.unit_ids[unit],
                keys: &self.units[unit].keys,
            });
            OwnModule {
                key: module.key,
                is_open: module.names.kind != ModuleKind::Module
                    || !module.added.is_empty()
                    || module.has_passed_on,
                units: units.collect(),
            }
        });
        let modules = modules.collect::<Vec<_>>();
        let has_time = budget.spend(modules.iter().map(|module| module.units.len()).sum());
        has_time.then(|| {
            Answer::File(Rc::new(FileAnswer {
                config,
                is_strict,
                has_strict_functions,
                modules,
            }))
        })
    }

    fn decl(&self, (unit, decl): Place) -> Option<&Decl> {
        self.units.get(unit as usize)?.unit.decls.get(decl as usize)
    }

    /// Unlike bare globals, never fall back to a unique spelling elsewhere in the repo.
    fn global_var(&self, module: Key, name: Name, budget: &Budget) -> Option<Key> {
        let file = &self.modules[*self.modules_by_key.get(&module)? as usize];
        let config = &self.configs[file.config? as usize];
        let all = self.globals.get(&name)?;
        let visible = |m: &u32| config.modules.contains(m);
        let mut shadows = self.globals.get(&WORDS.global_this).into_iter().flatten();
        if !file.is_included
            || self.is_unsure(name)
            || self.is_unsure(WORDS.global_this)
            || shadows.any(|m| !budget.spend(1) || visible(m))
            || self.library.contains_key(&name)
            || !budget.spend(all.len())
        {
            return None;
        }
        let mut sources = all.iter().copied().filter(visible);
        let (Some(number), None) = (sources.next(), sources.next()) else {
            return None;
        };
        let source = &self.modules[number as usize];
        let owner = &self.modules[source.around.unwrap_or(number) as usize];
        let [(_, Local::Decl { unit, decl })] = *source.names.locals_of(name) else {
            return None;
        };
        if (owner.config == file.config && !owner.is_included)
            || owner.names.is_broken
            || source.names.is_broken
            || source.names.ambient_vars.binary_search(&name).is_err()
            || unit >= source.unit_count
        {
            return None;
        }
        let info = &self.units[(source.units + unit) as usize];
        *info.keys.get(decl as usize)?
    }

    /// Visible sources of a global, or `None` if project boundaries are ambiguous.
    fn global_modules(
        &self,
        config: Option<u32>,
        name: Name,
        budget: &Budget,
    ) -> Option<impl Iterator<Item = u32> + Clone> {
        let all = self.globals.get(&name).map_or(&[][..], Vec::as_slice);
        let mut visible = None;
        if let Some(config) = config.and_then(|config| self.configs.get(config as usize))
            && !all.is_empty()
        {
            // Platform globals only see visible augmentations. A project-only name
            // can still resolve when the repository has a single unambiguous source.
            let is_known = self.library.contains_key(&name);
            let sees = |module: &u32| budget.spend(1) && config.modules.contains(module);
            if config.is_damaged {
                if all.len() > 1 || is_known {
                    return None;
                }
            } else if is_known || all.iter().any(sees) {
                visible = Some(&config.modules);
            }
        }
        if visible.is_none() && self.mixed_globals.contains(&name) {
            return None;
        }
        let is_visible = move |module: &u32| visible.is_none_or(|all| all.contains(module));
        Some(all.iter().copied().filter(is_visible))
    }
}

fn meant_by(target: Target) -> Meant {
    match target {
        Target::Lost => Meant::Lost,
        Target::Space(module) => Meant::Module(module),
        Target::Outside => Meant::Outside,
        Target::Unknown => Meant::Unknown,
    }
}

impl Finder<'_> {
    /// Declarations behind a simple type reference, with or without type arguments.
    fn named_by(&mut self, (unit, ty): Place) -> Vec<Place> {
        let info = &self.project.units[unit as usize];
        let ty_of = |ty: u32| info.unit.types.get(ty as usize);
        let name = match ty_of(ty) {
            Some(Type::Reference { name, .. }) => ty_of(*name),
            other => other,
        };
        let (Some(Type::Name(binding)), Some(module)) =
            (name, self.project.modules_by_key.get(&info.module))
        else {
            return Vec::new();
        };
        self.visited.clear();
        match self.top(*module, binding.name, Meaning::TYPE) {
            Meant::Symbol(places) => places,
            _ => Vec::new(),
        }
    }

    fn module(&self, module: u32) -> &ModuleInfo {
        &self.project.modules[module as usize]
    }

    /// Use the querying file's configuration for globals, even in imported code.
    fn config_of(&self, module: u32) -> Option<u32> {
        self.asker.unwrap_or(self.module(module).config)
    }

    fn target(&self, module: u32, specifier: u32) -> Meant {
        let targets = &self.module(module).targets;
        let target = targets.get(specifier as usize).copied();
        meant_by(target.unwrap_or(Target::Unknown))
    }

    fn jsx(&mut self, module: u32) -> Meant {
        let around = match self.module(module).jsx {
            JsxSource::Module(target) => meant_by(target),
            JsxSource::Factory(name) => {
                self.top(module, name, Meaning::VALUE.and(Meaning::NAMESPACE))
            }
        };
        if matches!(around, Meant::Lost) {
            return around;
        }
        let found = match &around {
            Meant::Symbol(places) => self.namespace_member(places, WORDS.jsx),
            Meant::Module(space) => self.export(*space, WORDS.jsx),
            Meant::Outside | Meant::Unknown | Meant::Lost => None,
        };
        if let Some(found) = found {
            return found;
        }
        // Fall back to the legacy global `JSX` namespace.
        let config = self.config_of(module);
        match self.global(WORDS.jsx, config, None, Meaning::NAMESPACE) {
            Meant::Symbol(places) => Meant::Symbol(places),
            other => match around {
                Meant::Outside => Meant::Outside,
                Meant::Module(space) if self.module(space).is_partial => Meant::Outside,
                _ => other,
            },
        }
    }

    fn imported(&mut self, module: u32, specifier: u32, name: Imported) -> Meant {
        let target = self.target(module, specifier);
        let Meant::Module(space) = target else {
            return target;
        };
        let name = match name {
            // `export =` takes the place of the module.
            Imported::All if self.module(space).is_partial => return target,
            Imported::All => return self.export(space, WORDS.export_equals).unwrap_or(target),
            Imported::Equals => return self.export(space, WORDS.export_equals).unwrap_or(target),
            Imported::Name(name) => name,
        };
        match self.export(space, name) {
            Some(found) => found,
            None if self.module(space).is_partial => Meant::Outside,
            None => Meant::Unknown,
        }
    }

    /// Resolve a named export, distinguishing absence from an unresolved target.
    fn export(&mut self, space: u32, name: Name) -> Option<Meant> {
        let modules = 0..self.module(space).added.len();
        let found = self.module_export(space, name);
        found.or_else(|| {
            modules.into_iter().find_map(|number| {
                let module = self.module(space).added[number];
                self.module_export(module, name)
            })
        })
    }

    fn module_export(&mut self, module: u32, name: Name) -> Option<Meant> {
        // A repeated re-export path adds no target. A depth cutoff, in contrast,
        // may hide a target and must not look like a missing export.
        if !self.visited.insert((module, name)) {
            return None;
        }
        let budget = self.budget;
        let found = budget.deeper(|| self.find_module_export(module, name));
        found.unwrap_or(Some(Meant::Unknown))
    }

    fn exported_value(&mut self, module: u32, unit: u32, decl: u32) -> Meant {
        let info = self.module(module);
        if unit >= info.unit_count {
            return Meant::Unknown;
        }
        Meant::Symbol(vec![(info.units + unit, decl)])
    }

    fn find_module_export(&mut self, module: u32, name: Name) -> Option<Meant> {
        let project = self.project;
        let names = &project.modules[module as usize].names;
        // Overloads and separate type/value bindings may share a name.
        let mut all: Option<Meant> = None;
        let mut last = None;
        for (_, export) in names.exports_of(name) {
            if !self.budget.spend(1) {
                return Some(Meant::Unknown);
            }
            if last.replace(*export) == Some(*export) {
                continue;
            }
            let found = match *export {
                Export::Local(local) => self.top(module, local, Meaning::ANY),
                Export::Value { unit, decl } => self.exported_value(module, unit, decl),
                Export::From { module: from, name } => self.imported(module, from, name),
            };
            all = Some(match (all, found) {
                (None, found) => found,
                (Some(Meant::Symbol(mut places)), Meant::Symbol(others)) => {
                    let others = others.into_iter().filter(|other| !places.contains(other));
                    let others = others.collect::<Vec<_>>();
                    places.extend(others);
                    if places.len() > MAX_MERGED {
                        return Some(Meant::Unknown);
                    }
                    Meant::Symbol(places)
                }
                (Some(one), other) if one == other => one,
                _ => return Some(Meant::Unknown),
            });
        }
        if all.is_some() {
            return all;
        }
        if names.is_broken {
            return Some(Meant::Lost);
        }
        // Ambient modules implicitly export their declarations.
        if names.kind == ModuleKind::Ambient
            && let Some(found) = self.local(module, name, Meaning::ANY)
        {
            return Some(found);
        }
        if name != WORDS.export_equals
            && let Some((_, export)) = names.exports_of(WORDS.export_equals).first()
        {
            let whole = match *export {
                Export::Local(local) => self.top(module, local, Meaning::ANY),
                Export::Value { unit, decl } => self.exported_value(module, unit, decl),
                Export::From { .. } => Meant::Unknown,
            };
            if name == WORDS.default {
                return Some(whole);
            }
            return match whole {
                Meant::Symbol(places) => self.namespace_member(&places, name),
                Meant::Module(space) => self.export(space, name),
                other => Some(other),
            };
        }
        if name == WORDS.default || name == WORDS.export_equals {
            return None;
        }
        let mut found = None;
        let mut uncertain = None;
        for star in &names.stars {
            if !self.budget.spend(1) {
                return Some(Meant::Unknown);
            }
            let result = match self.target(module, *star) {
                Meant::Module(space) => match self.export(space, name) {
                    None if self.module(space).is_partial => Some(Meant::Outside),
                    result => result,
                },
                other => Some(other),
            };
            match result {
                None => {}
                Some(open @ (Meant::Unknown | Meant::Lost)) => uncertain = Some(open),
                Some(Meant::Outside) => {
                    uncertain.get_or_insert(Meant::Outside);
                }
                Some(result) => match &found {
                    None => found = Some(result),
                    // Conflicting star exports leave the target ambiguous.
                    Some(other) if *other != result => return Some(Meant::Unknown),
                    Some(_) => {}
                },
            }
        }
        // Assume valid code has no conflicting export from an unresolved module.
        found.or(uncertain)
    }

    fn namespace_member(&mut self, places: &[Place], name: Name) -> Option<Meant> {
        let mut found = Vec::new();
        for (unit, decl) in places {
            let decl = self.project.decl((*unit, *decl))?;
            if !matches!(decl.kind, DeclKind::Namespace | DeclKind::Enum) {
                continue;
            }
            if !self.budget.spend(decl.members.len()) {
                return Some(Meant::Unknown);
            }
            let members = decl.members.iter().filter(|member| {
                let member = self.project.decl((*unit, **member));
                member.is_some_and(|member| {
                    member.name == name && member.has(flags::EXPORTED | flags::AMBIENT)
                })
            });
            found.extend(members.map(|member| (*unit, *member)));
        }
        match found.len() {
            0 => None,
            1..=MAX_MERGED => Some(Meant::Symbol(found)),
            _ => Some(Meant::Unknown),
        }
    }

    // Names.

    /// Resolve a name in module scope, then in the enclosing scope.
    fn top(&mut self, module: u32, name: Name, meaning: Meaning) -> Meant {
        if let Some(found) = self.local(module, name, meaning) {
            return found;
        }
        if let Some(around) = self.module(module).around
            && let Some(found) = self.local(around, name, meaning)
        {
            return found;
        }
        let info = self.module(module);
        let from = matches!(info.names.kind, ModuleKind::Script | ModuleKind::Global);
        self.global(
            name,
            self.config_of(module),
            from.then_some(module),
            meaning,
        )
    }

    /// Resolve a top-level declaration or import in this module.
    fn local(&mut self, module: u32, name: Name, meaning: Meaning) -> Option<Meant> {
        let project = self.project;
        let info = &project.modules[module as usize];
        let locals = info.names.locals_of(name);
        if !self.budget.spend(locals.len() + 1) {
            return Some(Meant::Unknown);
        }
        let mut imported = None;
        let mut is_declared = false;
        for (_, local) in locals {
            match *local {
                Local::Decl { unit, decl } => {
                    is_declared = true;
                    let decl = (unit < info.unit_count)
                        .then(|| project.decl((info.units + unit, decl)))?;
                    if decl.is_some_and(|decl| decl.kind.meaning().overlaps(meaning)) {
                        let merged = self.merged(module, name);
                        return Some(merged.map_or(Meant::Unknown, Meant::Symbol));
                    }
                }
                Local::Import { module, name } => {
                    let own = (module, name);
                    if imported.replace(own).is_some_and(|other| other != own) {
                        return Some(Meant::Unknown);
                    }
                }
            }
        }
        if let Some((from, name)) = imported {
            let budget = self.budget;
            let found = budget.deeper(|| self.imported(module, from, name));
            return Some(found.unwrap_or(Meant::Unknown));
        }
        // Augmentations can refer to exports of their target module.
        if !is_declared
            && let Some(main) = info.adds_to
            && !project.modules[main as usize]
                .names
                .exports_of(name)
                .is_empty()
        {
            return self.export(main, name);
        }
        info.names.is_broken.then_some(Meant::Lost)
    }

    fn own_places(&self, module: u32, name: Name, out: &mut Vec<Place>) {
        let info = self.module(module);
        for (_, local) in info.names.locals_of(name) {
            if let Local::Decl { unit, decl } = local
                && *unit < info.unit_count
                && self.budget.spend(1)
            {
                out.push((info.units + unit, *decl));
            }
        }
    }

    /// Collect top-level declarations and visible augmentations within the merge limit.
    fn merged(&mut self, module: u32, name: Name) -> Option<Vec<Place>> {
        let (module, name) = match self.project.adds_to.get(&(module, name)) {
            Some(owner) => *owner,
            None => (module, name),
        };
        let mut places = Vec::new();
        let info = self.module(module);
        match info.names.kind {
            ModuleKind::Script | ModuleKind::Global => {
                let from = (module >= self.project.library_end).then_some(module);
                if let Some(all) = self.global_places(name, self.config_of(module), from) {
                    places = all;
                }
            }
            ModuleKind::Module | ModuleKind::Ambient => {
                let config = self.config_of(module);
                let added_first = self.project.library_blocks.get(&(module, config));
                let main = info.adds_to.or(added_first.copied()).unwrap_or(module);
                self.own_places(main, name, &mut places);
                let own = places.len();
                for block in &self.module(main).added {
                    if self.budget.spend(1) && self.project.sees(config, *block) {
                        self.own_places(*block, name, &mut places);
                    }
                }
                let passed_on = self.project.passed_on.get(&(module, name));
                for (block, name) in passed_on.into_iter().flatten() {
                    if self.budget.spend(1) && self.project.sees(config, *block) {
                        self.own_places(*block, *name, &mut places);
                    }
                }
                // An augmentation cannot substitute for a missing original declaration.
                if self.module(main).names.is_broken {
                    let (own, added) = places.split_at(own);
                    let meaning = |place: &Place| {
                        let decl = self.project.decl(*place);
                        decl.map_or(Meaning::ANY, |decl| decl.kind.meaning())
                    };
                    let is_known = added.iter().all(|added| {
                        let mut own = own.iter();
                        own.any(|own| meaning(own).overlaps(meaning(added)))
                    });
                    if !is_known || !self.budget.spend(own.len() * added.len()) {
                        return None;
                    }
                }
            }
        }
        if places.is_empty() {
            self.own_places(module, name, &mut places);
        }
        (places.len() <= MAX_MERGED).then_some(places)
    }

    /// Merged declarations for this binding, or `None` if the group is uncertain.
    fn merged_with(&mut self, place: Place) -> Option<Vec<Place>> {
        let project = self.project;
        let decl = project.decl(place)?;
        let module = project.units[place.0 as usize].module;
        let module = *project.modules_by_key.get(&module)?;
        let mut all = Vec::new();
        if decl.parent == NONE {
            all = self.merged(module, decl.name)?;
        } else if project
            .decl((place.0, decl.parent))
            .is_some_and(|around| around.kind == DeclKind::Namespace && !decl.has(flags::LOCAL))
        {
            let budget = self.budget;
            let around = budget.deeper(|| self.merged_with((place.0, decl.parent)))??;
            match self.namespace_member(&around, decl.name) {
                Some(Meant::Symbol(places)) => all = places,
                Some(_) => return None,
                None => {}
            }
        }
        Some(if all.contains(&place) {
            all
        } else {
            vec![place]
        })
    }

    /// Merge declarations of a global. For conflicting owners, prefer `from` if
    /// it declares the name; otherwise return `None`.
    fn global_places(
        &mut self,
        name: Name,
        config: Option<u32>,
        from: Option<u32>,
    ) -> Option<Vec<Place>> {
        let project = self.project;
        let modules = project.global_modules(config, name, self.budget);
        let only = from.filter(|_| modules.is_none());
        if modules.is_none() && only.is_none() {
            return None;
        }
        let modules = modules.into_iter().flatten().chain(only);
        let library = project.library.get(&name);
        let mut all = library.cloned().unwrap_or_default();
        let from_library = all.len();
        // Distinguish owning declarations from mergeable global augmentations.
        let mut owners = 0;
        for module in modules.clone() {
            // Bound repeated lookups across files augmenting the same global.
            if !self.budget.spend(1) || owners > 1 || all.len() > from_library + MAX_MERGED {
                break;
            }
            let start = all.len();
            self.own_places(module, name, &mut all);
            let is_owner = all[start..].iter().any(|place| {
                project.decl(*place).is_some_and(|decl| match decl.kind {
                    DeclKind::Interface | DeclKind::Namespace => false,
                    DeclKind::Variable => !decl.has(flags::AMBIENT),
                    _ => true,
                })
            });
            owners += usize::from(is_owner);
        }
        if owners > 1 {
            let own = from.filter(|from| modules.clone().any(|module| module == *from))?;
            all.clear();
            self.own_places(own, name, &mut all);
        } else if owners == 1 {
            // A single project owner supersedes the platform declaration.
            all.drain(..from_library);
        }
        (all.len() <= MAX_MERGED).then_some(all)
    }

    /// Resolve a name outside module scope.
    fn global(
        &mut self,
        name: Name,
        config: Option<u32>,
        from: Option<u32>,
        meaning: Meaning,
    ) -> Meant {
        let project = self.project;
        let Some(places) = self.global_places(name, config, from) else {
            return Meant::Unknown;
        };
        let has_meaning = |place: &Place| {
            let decl = project.decl(*place);
            decl.is_some_and(|decl| decl.kind.meaning().overlaps(meaning))
        };
        if places.iter().any(has_meaning) {
            return Meant::Symbol(places);
        }
        // `export as namespace x`.
        if places.is_empty()
            && let Some(mut modules) = project.global_modules(config, name, self.budget)
            && let (Some(module), None) = (modules.next(), modules.next())
            && self.module(module).names.global_name == Some(name)
        {
            return Meant::Module(module);
        }
        if project.is_declared(name) {
            // Tooling may expose module exports as globals.
            Meant::Unknown
        } else {
            Meant::Outside
        }
    }
}
