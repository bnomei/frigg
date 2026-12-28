//! Puts the facts of all files together.
//!
//! What a table has in its fields can depend on every file, and the files depend on each other in
//! circles. So [`Project::new`] goes over the files in rounds. In each round, [`Eval`] finds out
//! what the expressions of a file are, with a [`World`] that has the results of the round before.
//! The files of a round do not see each other, so their order and the number of threads change
//! nothing. The next round only has the files that looked at something which is different now.

use frigg_scip::{Budget, Name as PathName, Source, Symbols};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::eval::Eval;
use crate::facts::{Expr, Facts, FunctionId, GLOBALS, NONE, Name, Type, TypeId};
use crate::keys::Keys;
use crate::library::{self, Known};
use crate::modules::Modules;
use crate::value::Val;
use crate::world::{FileResults, Join, Only, Setters, World};

/// The rounds after which what a file says only grows, which has an end. Without this, a few tables
/// would change back and forth for ever, because something is found only as long as something else
/// is not.
const FREE_ROUNDS: usize = 7;

/// How many steps a file can take in all rounds together, for each part of its facts. Files of real
/// projects need a third of it.
const WORK: usize = 100;
const MIN_WORK: usize = 1_000;

#[derive(Debug)]
pub(crate) struct File {
    pub path: Box<str>,
    /// All names are names of the project.
    pub facts: Facts,
    pub is_test: bool,
    /// Whether it is a test that runs by itself. What it exchanges for its own use says nothing
    /// about any other file.
    pub is_alone: bool,
    /// Whether the facts are known. Otherwise they are those of an empty file.
    pub is_known: bool,
    /// The function of each variable that is a parameter, and its position.
    pub parameters: Vec<Option<(FunctionId, u32)>>,
}

/// What a name refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    File(u32),
    Local(u32, u32),
    /// A field of a table or a global variable.
    Field(Val, Name),
    /// A class or alias of an annotation.
    Class(Name),
}

/// Names with a meaning in the language.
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
    /// The global variable, for a table.
    pub table: Name,
    pub skips_handler: bool,
}

#[derive(Debug)]
pub struct Project {
    pub(crate) files: Vec<File>,
    /// The numbers of the files.
    pub(crate) paths: FxHashMap<PathName, u32>,
    pub(crate) names: Vec<Box<str>>,
    pub(crate) words: Words,
    pub(crate) modules: Modules,
    pub(crate) library: Vec<LibraryEntry>,
    /// The table with the functions of strings.
    pub(crate) string_library: u32,
    /// Members of a table of the standard library, or global functions and tables with [`NONE`].
    pub(crate) members: FxHashMap<(u32, Name), u32>,
    /// Functions that make classes, and those that make instances.
    pub(crate) makes_class: FxHashSet<Name>,
    pub(crate) makes_instance: FxHashSet<Name>,
    pub(crate) adds_parent: FxHashSet<Name>,
    /// Functions that copy tables, or put several into one.
    pub(crate) merges: FxHashSet<Name>,
    /// Whether the project has a field, global variable or class with the name.
    pub(crate) declared: Vec<bool>,
    /// Whether code sets a field in a field with this name.
    pub(crate) has_fields: Vec<bool>,
    /// The classes of annotations, with the file if only one declares it.
    pub(crate) classes: FxHashMap<Name, Only<u32>>,
    /// If several files declare one, nothing says which of them is meant.
    pub(crate) aliases: FxHashMap<Name, Vec<(u32, TypeId)>>,
    /// Which files set a global variable.
    pub(crate) globals: FxHashMap<Name, Setters>,
    /// Whether the facts of all files are known.
    pub(crate) is_known: bool,
    pub(crate) world: World,
    pub(crate) keys: Keys,
}

/// Gives equal names of all files the same number.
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

/// Whether nothing else uses a file: tests, examples and the like.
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

/// Whether a file is named like those that a test runner looks for.
fn is_test_name(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.strip_suffix(".lua").unwrap_or(file);
    stem.ends_with("_spec") || stem.ends_with("_test") || stem.starts_with("test_")
}

/// Replaces the names of a file by those of the project.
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
            | Expr::Field { name, .. } => {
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
        let makes_class = set(&["class", "Class", "extend", "extends", "subclass", "derive"]);
        let makes_instance = set(&["new", "New", "create", "instance", "allocate", "clone"]);
        let adds_parent = set(&["include", "implement", "with", "mixin"]);
        let merges = set(&["tbl_deep_extend", "tbl_extend", "deepcopy", "deep_copy"]);

        // An earlier run could have left anything.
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
            // Nothing is linked when the budget is spent.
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
            for alias in &facts.aliases {
                self.declared[alias.name as usize] = true;
                let known = self.aliases.entry(alias.name).or_default();
                known.push((id, alias.ty));
            }
        }
    }

    /// First, what nobody has found yet counts as nothing. If it were unknown from the start, all
    /// that depends on itself would stay unknown. When nothing new turns up any more, the rest is
    /// unknown for good.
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
                // Looking for the next files.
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
