//! Fixed-point evaluation of Lua files with cyclic dependencies.
//!
//! Each [`Eval`] reads the previous round's [`World`], so worker order cannot affect
//! results. A changed result invalidates its file and readers of the changed entries.
//! A change in completeness invalidates all files.

use frigg_scip::{Budget, Name as PathName, Source, Symbols};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::eval::Eval;
use crate::facts::{Expr, Facts, FunctionId, GLOBALS, List, NONE, Name, SetKind, Type, TypeId};
use crate::keys::Keys;
use crate::library::{self, Known};
use crate::modules::Modules;
use crate::value::Val;
use crate::world::{FileResults, Join, Only, Setters, World};

/// After these rounds, merge in prior results to prevent cyclic dependencies from
/// alternating between incompatible states.
const FREE_ROUNDS: usize = 7;

/// Cumulative evaluation budget per unit of file facts, in addition to `MIN_WORK`.
const WORK: usize = 100;
const MIN_WORK: usize = 1_000;

/// Class factories whose leading table can describe the class being defined.
pub(crate) const CLASS_FACTORIES: &[&str] =
    &["class", "Class", "extend", "extends", "subclass", "derive"];

#[derive(Debug)]
pub(crate) struct File {
    pub path: Box<str>,
    /// Name IDs have already been remapped to project IDs.
    pub facts: Facts,
    pub is_test: bool,
    /// Isolated test overrides cannot establish a global definition for other files.
    pub is_alone: bool,
    /// False when empty facts substitute for an unavailable source.
    pub is_known: bool,
    /// Enclosing function and argument position by parameter local ID.
    pub parameters: Vec<Option<(FunctionId, u32)>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    File(u32),
    Local(u32, u32),
    /// Globals share the same lookup representation as table fields.
    Field(Val, Name),
    /// Annotation-defined class or alias.
    Class(Name),
}

/// Interned metamethod and class convention names.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Words {
    pub index: Name,
    pub call: Name,
    pub includes: Name,
    pub same_class: [Name; 2],
    pub parent_class: [Name; 3],
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LibraryEntry {
    pub known: Known,
    /// Global name of a library table.
    pub table: Name,
    pub skips_handler: bool,
}

#[derive(Debug)]
pub struct Project {
    pub(crate) files: Vec<File>,
    pub(crate) paths: FxHashMap<PathName, u32>,
    pub(crate) names: Vec<Box<str>>,
    pub(crate) words: Words,
    pub(crate) modules: Modules,
    pub(crate) library: Vec<LibraryEntry>,
    pub(crate) string_library: u32,
    /// Standard library members by table ID and name; [`NONE`] denotes globals.
    pub(crate) members: FxHashMap<(u32, Name), u32>,
    /// Conventional class and instance constructor names, not proven call targets.
    pub(crate) makes_class: FxHashSet<Name>,
    pub(crate) makes_instance: FxHashSet<Name>,
    pub(crate) adds_parent: FxHashSet<Name>,
    /// Conventional table copy and merge function names.
    pub(crate) merges: FxHashSet<Name>,
    /// Per-name presence of any field, global or class declaration.
    pub(crate) declared: Vec<bool>,
    /// Names used as the base of a nested field assignment.
    pub(crate) has_fields: Vec<bool>,
    /// Annotation classes retain a file ID only for a unique declaring file.
    pub(crate) classes: FxHashMap<Name, Only<u32>>,
    /// Parameter lists in the declaring class file, keyed by class and field name.
    pub(crate) field_parameters: FxHashMap<(Name, Name), Only<List>>,
    /// Function inputs stored as values under computed keys, including `self` in positions.
    pub(crate) stored_parameters: FxHashSet<(Val, u32)>,
    /// Multiple alias declarations prevent a unique resolution.
    pub(crate) aliases: FxHashMap<Name, Vec<(u32, TypeId)>>,
    pub(crate) globals: FxHashMap<Name, Setters>,
    /// False if any source lacks usable facts.
    pub(crate) is_known: bool,
    pub(crate) world: World,
    pub(crate) keys: Keys,
}

#[derive(Default)]
struct Interner {
    numbers: FxHashMap<Box<str>, Name>,
    names: Vec<Box<str>>,
}

impl Interner {
    fn add(&mut self, text: &str) -> Name {
        if let Some(name) = self.numbers.get(text) {
            return *name;
        }
        let name = self.names.len() as Name;
        self.names.push(text.into());
        self.numbers.insert(text.into(), name);
        name
    }
}

/// Identifies isolated tests and examples by path, not by their imports.
fn is_test_path(path: &str) -> bool {
    let is_test = |part: &str| {
        matches!(
            part,
            "test"
                | "tests"
                | "spec"
                | "specs"
                | "testing"
                | "t"
                | "mocks"
                | "fixtures"
                | "bench"
                | "benchmark"
                | "benchmarks"
                | "example"
                | "examples"
        )
    };
    let (directory, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = file.strip_suffix(".lua").unwrap_or(file);
    directory.split('/').any(is_test) || is_test(stem) || is_test_name(path)
}

fn is_test_name(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.strip_suffix(".lua").unwrap_or(file);
    stem.ends_with("_spec") || stem.ends_with("_test") || stem.starts_with("test_")
}

/// Remaps every file-local name ID to the shared project namespace.
fn rename(facts: &mut Facts, numbers: &[Name]) {
    let new = |name: &mut Name| {
        if *name != NONE {
            *name = numbers[*name as usize];
        }
    };
    for expr in &mut facts.exprs {
        match expr {
            Expr::Text(name)
            | Expr::Ending(name)
            | Expr::Global(name)
            | Expr::Field { name, .. }
            | Expr::ExpectedField { name, .. } => {
                new(name);
            }
            _ => {}
        }
    }
    facts
        .locals
        .iter_mut()
        .for_each(|local| new(&mut local.name));
    facts
        .tables
        .iter_mut()
        .for_each(|table| new(&mut table.class));
    facts.sets.iter_mut().for_each(|set| new(&mut set.name));
    for (_, name, _) in &mut facts.field_parameters {
        new(name);
    }
    for ty in &mut facts.types {
        if let Type::Named { name, .. } | Type::Parameter(name) | Type::Quoted(name) = ty {
            new(name);
        }
    }
    facts
        .classes
        .iter_mut()
        .for_each(|class| new(&mut class.name));
    facts
        .aliases
        .iter_mut()
        .for_each(|alias| new(&mut alias.name));
    facts
        .entities
        .iter_mut()
        .for_each(|entity| new(&mut entity.name));
    facts.open.iter_mut().for_each(new);
    facts.search.iter_mut().for_each(new);
    for module in &mut facts.modules {
        new(&mut module.name);
        new(&mut module.path);
    }
    new(&mut facts.meta);
    facts.names = Vec::new();
}

impl Project {
    pub(crate) fn new(sources: Vec<Source<Facts>>, symbols: &mut Symbols, budget: &Budget) -> Self {
        let mut names = Interner::default();
        let words = Words {
            index: names.add("__index"),
            call: names.add("__call"),
            includes: names.add("__includes"),
            same_class: ["static", "class"].map(|word| names.add(word)),
            parent_class: ["super", "__super", "_base"].map(|word| names.add(word)),
        };
        let mut library = Vec::new();
        let mut string_library = 0;
        let mut members = FxHashMap::default();
        for (table, functions) in library::tables() {
            let own = match table {
                "" => NONE,
                _ => {
                    let name = names.add(table);
                    if table == "string" {
                        string_library = library.len() as u32;
                    }
                    library.push(LibraryEntry {
                        known: Known::Other,
                        table: name,
                        skips_handler: false,
                    });
                    members.insert((NONE, name), library.len() as u32 - 1);
                    library.len() as u32 - 1
                }
            };
            for function in functions {
                library.push(LibraryEntry {
                    known: library::known(table, function),
                    table: NONE,
                    skips_handler: *function == "xpcall",
                });
                members.insert((own, names.add(function)), library.len() as u32 - 1);
            }
        }
        let mut set = |words: &[&str]| words.iter().map(|word| names.add(word)).collect();
        let makes_class = set(CLASS_FACTORIES);
        let makes_instance = set(&["new", "New", "create", "instance", "allocate", "clone"]);
        let adds_parent = set(&["include", "implement", "with", "mixin"]);
        let merges = set(&["tbl_deep_extend", "tbl_extend", "deepcopy", "deep_copy"]);

        // Validate cached indices before remapping file-local names.
        let sources = sources.into_par_iter().map(|source| {
            let facts = source.facts.filter(Facts::is_sound);
            (
                source.path,
                facts.is_some(),
                facts.unwrap_or_else(Facts::nothing),
            )
        });
        let sources = sources.collect::<Vec<_>>();
        let numbers = sources.iter().map(|(_, _, facts)| {
            let bytes = facts.names.iter().map(|name| name.len()).sum::<usize>();
            let is_enough = budget.spend(facts.size() + facts.names.len() + bytes / 16);
            let numbers = facts.names.iter().map(|name| names.add(name));
            is_enough.then(|| numbers.collect::<Vec<_>>())
        });
        let numbers = numbers.collect::<Vec<_>>();
        let files = sources.into_par_iter().zip(numbers);
        let files = files.map(|((path, is_known, facts), numbers)| {
            let is_known = is_known && numbers.is_some();
            let mut facts = if is_known { facts } else { Facts::nothing() };
            rename(&mut facts, &numbers.unwrap_or_default());
            let mut parameters = vec![None; facts.locals.len()];
            for (id, function) in (0..).zip(&facts.functions) {
                let list = &facts.values[function.parameters.range()];
                for (position, local) in (0..).zip(list) {
                    parameters[*local as usize] = Some((id, position));
                }
            }
            File {
                is_test: is_test_path(&path),
                is_alone: is_test_name(&path),
                path: path.into(),
                facts,
                is_known,
                parameters,
            }
        });
        let files = files.collect::<Vec<_>>();
        let names = names.names;

        let modules = Modules::new(&files, |name| &names[name as usize]);
        let mut project = Self {
            declared: vec![false; names.len()],
            has_fields: vec![false; names.len()],
            names,
            words,
            modules,
            library,
            string_library,
            members,
            makes_class,
            makes_instance,
            adds_parent,
            merges,
            classes: FxHashMap::default(),
            field_parameters: FxHashMap::default(),
            stored_parameters: FxHashSet::default(),
            aliases: FxHashMap::default(),
            globals: FxHashMap::default(),
            is_known: files
                .iter()
                .all(|file| file.is_known || !file.path.ends_with(".lua")),
            paths: FxHashMap::default(),
            files: Vec::new(),
            world: World::default(),
            keys: Keys::default(),
        };
        project.add_declarations(&files);
        let paths = files.iter().map(|file| PathName::of(&file.path));
        project.paths = paths.zip(0..).collect();
        project.files = files;
        project.run_rounds(budget);
        if !budget.is_spent() {
            project.keys = Keys::new(&project, symbols, budget);
        }
        project
    }

    fn add_declarations(&mut self, files: &[File]) {
        for (id, file) in (0..).zip(files) {
            let facts = &file.facts;
            for set in &facts.sets {
                if set.name != NONE {
                    self.declared[set.name as usize] = true;
                } else if set.kind == SetKind::Computed
                    && let Expr::Local(local) = facts.exprs[set.value as usize]
                    && !facts.locals[local as usize].is_reassigned
                    && let Some((function, position)) = file.parameters[local as usize]
                {
                    self.stored_parameters
                        .insert((Val::function(id, function), position));
                }
                if set.table == GLOBALS && set.name != NONE {
                    let mut setters = match facts.has_environment || facts.is_old_module {
                        true => Setters::OPEN,
                        false => Setters::one(id, file.is_test),
                    };
                    let value = facts.exprs[set.value as usize];
                    setters.is_plain = matches!(value, Expr::Plain | Expr::Text(_));
                    let known = self.globals.entry(set.name).or_insert(setters);
                    known.join(&setters);
                } else if let Expr::Field { name, .. } = facts.exprs[set.table as usize] {
                    self.has_fields[name as usize] = true;
                }
            }
            for class in &facts.classes {
                self.declared[class.name as usize] = true;
                let known = self.classes.entry(class.name).or_insert(Only::One(id));
                known.join(&Only::One(id));
            }
            for &(class, name, inputs) in &facts.field_parameters {
                let class = facts.classes[class as usize].name;
                self.field_parameters
                    .entry((class, name))
                    .and_modify(|known| *known = Only::Many)
                    .or_insert(Only::One(inputs));
            }
            for alias in &facts.aliases {
                self.declared[alias.name as usize] = true;
                let known = self.aliases.entry(alias.name).or_default();
                known.push((id, alias.ty));
            }
        }
    }

    /// Treat absent values as empty until the first fixed point so cycles can acquire
    /// concrete values. A second pass treats the remaining gaps as unknown.
    fn run_rounds(&mut self, budget: &Budget) {
        let sizes = self.files.iter().map(|file| file.facts.size());
        let mut left = sizes.map(|size| MIN_WORK + size * WORK).collect::<Vec<_>>();
        let mut marks = vec![FxHashSet::default(); self.files.len()];
        self.world
            .files
            .resize_with(self.files.len(), FileResults::default);
        let is_known = self.is_known && self.files.iter().all(|file| !file.facts.is_cut);
        self.world.is_complete = is_known;
        for is_settled in [false, true] {
            self.world.is_settled = is_settled;
            let mut files = (0..self.files.len() as u32).collect::<Vec<_>>();
            for round in 0.. {
                if files.is_empty() {
                    break;
                }
                let results = files.par_iter().map(|file| {
                    let eval = Eval::new(self, *file, left[*file as usize]);
                    let (mut results, seen, left) = eval.run();
                    let earlier = &self.world.files[*file as usize];
                    if round >= FREE_ROUNDS {
                        results.keep(earlier);
                    }
                    let results = (results != *earlier).then_some((*file, results));
                    (*file, results, seen, left)
                });
                let mut changed = Vec::new();
                let mut steps = 0;
                for (file, results, seen, now) in results.collect::<Vec<_>>() {
                    let number = file as usize;
                    steps += self.files[number].facts.size() + left[number] - now;
                    steps += results.as_ref().map_or(0, |(_, results)| results.size());
                    (left[number], marks[number]) = (now, seen);
                    changed.extend(results);
                }
                if !budget.spend(steps) {
                    return;
                }
                let mut is_new = vec![false; self.files.len()];
                changed
                    .iter()
                    .for_each(|(file, _)| is_new[*file as usize] = true);
                // Charge dependency scans even when no files need another round.
                let count = marks
                    .iter()
                    .map(|marks| 1 + marks.len() / 16)
                    .sum::<usize>();
                if !budget.spend(count) {
                    return;
                }
                let (marks_now, steps) = self.world.change(changed);
                if !budget.spend(steps) {
                    return;
                }
                let is_complete = is_known && self.world.files.iter().all(|file| !file.is_spent);
                let was_complete = std::mem::replace(&mut self.world.is_complete, is_complete);
                files = (0..self.files.len() as u32)
                    .into_par_iter()
                    .filter(|file| {
                        let marks = &marks[*file as usize];
                        is_new[*file as usize]
                            || is_complete != was_complete
                            || marks.iter().any(|mark| marks_now.contains(mark))
                    })
                    .collect();
            }
        }
    }

    pub(crate) fn text(&self, name: Name) -> &str {
        self.names.get(name as usize).map_or("", |name| name)
    }
}
