//! Reconstruct Goose programs from `main` functions and transitive imports.
//! Visibility is program-wide, not file-local. A shared file retains all its
//! program memberships; unreachable files can form partial programs whose
//! callers may supply additional declarations.

use frigg_scip::{Budget, Source};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{Facts, Import, ImportedFrom, ItemKind};

/// Bundled library files occupy the first IDs.
pub type FileNumber = u32;

/// Synthetic program isolating library declarations from their callers.
pub const LIBRARY: u32 = 0;

/// Packages that the compiler knows without a declaration.
const KNOWN_PACKAGES: &[&str] = &["audio", "gfx", "physics", "ui"];

/// Imports with more candidate files remain unresolved.
const MAX_CHOICES: usize = 4;

/// Reserved path prefix for bundled sources.
const IN_LIBRARY: &str = "<library>/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Imported {
    File(FileNumber),
    /// External package dependency.
    Outside,
    /// Expected repository file absent from the index.
    Missing,
    /// Multiple possible repository targets or disagreement between programs.
    Unclear,
}

pub struct Programs {
    library_files: usize,
    /// The file with the entry point, by program.
    pub roots: Vec<FileNumber>,
    /// Interned membership sets with sorted program IDs.
    sets: Vec<Vec<u32>>,
    /// Program set ID by file.
    set: Vec<u32>,
    /// Aggregated uncertainty for each interned set.
    unknown: Vec<Unknown>,
    pub imports: Vec<Vec<Imported>>,
    /// Standard library file IDs, including a local copy if present.
    library: Vec<FileNumber>,
}

#[derive(Clone, Default)]
struct Visits {
    /// Even an incompatible program can reach the file. Zero before the first visit.
    last: u32,
    /// Only programs satisfying the file's requirements contribute to lookup.
    programs: Vec<u32>,
}

/// Sources of uncertainty shared by files with identical program membership.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unknown {
    /// External packages conventionally declare names in their own namespaces.
    pub outside: bool,
    /// An expected source file is missing.
    pub missing: bool,
    /// An unresolved import or unread file may introduce repository declarations.
    pub inside: bool,
    /// A parse error may conceal declarations.
    pub is_damaged: bool,
    /// No complete program includes this file, so its caller may load additional files.
    pub is_part: bool,
}

impl Unknown {
    /// A partial program or stale import path can admit other repository files.
    pub fn can_have_others(self) -> bool {
        self.is_part || self.outside || self.missing
    }
}

/// Import search context shared by files in a program or package.
#[derive(PartialEq, Eq, Hash, Clone)]
struct Surroundings {
    directory: String,
    /// Only an entry point supplies a complete package list.
    is_program: bool,
    packages: Vec<(String, Option<String>)>,
}

#[derive(Clone)]
enum Edge {
    /// Target and search context for its transitive imports.
    One(Imported, u32),
    /// Plausible targets when the import root is uncertain.
    Several(Vec<(FileNumber, u32)>),
}

struct Finder<'a> {
    sources: &'a [Source<Facts>],
    library_files: usize,
    by_path: FxHashMap<&'a str, FileNumber>,
    by_name: FxHashMap<&'a str, Vec<FileNumber>>,
    /// A unique local copy of the standard library overrides the bundled copy.
    own_library: Option<String>,
    budget: &'a Budget,
    surroundings: Vec<Surroundings>,
    numbers: FxHashMap<Surroundings, u32>,
    /// `None` if the root does not satisfy a requirement of this file.
    edges: FxHashMap<(FileNumber, u32), Option<Vec<Edge>>>,
}

/// The directory of a path, empty or with a `/` at its end.
fn directory(path: &str) -> &str {
    path.rfind('/').map_or("", |end| &path[..=end])
}

/// A package source relative to its importer. `None` for external sources.
fn joined(directory: &str, relative: &str) -> Option<String> {
    if !relative.starts_with(['.', '/']) {
        return None;
    }
    let mut parts = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    for part in relative.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => _ = parts.pop()?,
            part => parts.push(part),
        }
    }
    let mut path = parts.join("/");
    if !path.is_empty() {
        path.push('/');
    }
    Some(path)
}

impl<'a> Finder<'a> {
    fn new(sources: &'a [Source<Facts>], library_files: usize, budget: &'a Budget) -> Self {
        let mut by_path = FxHashMap::default();
        let mut by_name = FxHashMap::<_, Vec<_>>::default();
        for (number, source) in sources.iter().enumerate().skip(library_files) {
            let path = source.path.as_str();
            by_path.insert(path, number as FileNumber);
            let name = &path[directory(path).len()..];
            by_name.entry(name).or_default().push(number as FileNumber);
        }
        // `std.goose` alone is not enough. Only one directory containing it
        // and a majority of the bundled filenames can replace the library.
        let has_library = |directory: &&str| {
            let files = sources[..library_files].iter();
            let has = |file: &&Source<Facts>| {
                let name = &file.path[self::directory(&file.path).len()..];
                by_path.contains_key(format!("{directory}{name}").as_str())
            };
            files.filter(has).count() * 2 > library_files
        };
        let candidates = by_name.get("std.goose").into_iter().flatten();
        let candidates = candidates.map(|file| directory(&sources[*file as usize].path));
        let mut libraries = candidates.filter(has_library);
        let own_library = libraries.next().filter(|_| libraries.next().is_none());
        Self {
            sources,
            library_files,
            own_library: own_library.map(str::to_owned),
            by_path,
            by_name,
            budget,
            surroundings: Vec::new(),
            numbers: FxHashMap::default(),
            edges: FxHashMap::default(),
        }
    }

    fn number(&mut self, surroundings: Surroundings) -> u32 {
        let next = self.surroundings.len() as u32;
        *self.numbers.entry(surroundings).or_insert_with_key(|key| {
            self.surroundings.push(key.clone());
            next
        })
    }

    fn facts(&self, file: FileNumber) -> Option<&'a Facts> {
        self.sources[file as usize].facts.as_ref()
    }

    fn file(&self, directory: &str, path: &str) -> Option<FileNumber> {
        self.by_path
            .get(format!("{directory}{path}.goose").as_str())
            .copied()
    }

    /// Chooses the directory resolving the most program-relative imports, breaking ties
    /// in favor of the nearest ancestor of the root file, including its own directory.
    fn start(&mut self, root: FileNumber, is_program: bool) -> u32 {
        let path = self.sources[root as usize].path.as_str();
        let own = directory(path);
        let imports = self.facts(root).map_or(&[][..], |facts| &facts.imports);
        let mut packages = Vec::new();
        for import in imports {
            if let ImportedFrom::Source(source) = &import.from {
                packages.push(((*import.path).to_owned(), joined(own, source)));
            }
        }
        packages.sort();
        packages.dedup_by(|one, other| one.0 == other.0);
        let is_elsewhere = |path: &str| {
            let package = path.split('/').next().unwrap_or(path);
            packages.iter().any(|(name, _)| name == package) || self.library_file(path).is_some()
        };
        // Follow relative imports breadth-first until a file constrains the import root.
        let mut wanted = Vec::new();
        let mut files = vec![root];
        let mut seen = FxHashSet::from_iter([root]);
        let mut next = 0;
        while let Some(file) = files.get(next).copied()
            && wanted.is_empty()
        {
            next += 1;
            let imports = self.facts(file).map_or(&[][..], |facts| &facts.imports);
            if !self.budget.spend(imports.len() + 1) {
                break;
            }
            let beside = directory(&self.sources[file as usize].path);
            for import in imports {
                match import.from {
                    ImportedFrom::Program if !is_elsewhere(&import.path) => {
                        wanted.push(&*import.path)
                    }
                    ImportedFrom::Beside => {
                        let found = self.file(beside, &import.path);
                        files.extend(found.filter(|file| seen.insert(*file)));
                    }
                    _ => {}
                }
            }
        }
        let mut best = (wanted.len(), own);
        let mut around = own;
        loop {
            if best.0 == 0 || !self.budget.spend(wanted.len() + 1) {
                break;
            }
            let missing = wanted
                .iter()
                .filter(|path| self.file(around, path).is_none())
                .count();
            if missing < best.0 {
                best = (missing, around);
            }
            if around.is_empty() {
                break;
            }
            around = directory(&around[..around.len() - 1]);
        }
        let directory = best.1.to_owned();
        self.number(Surroundings {
            directory,
            is_program,
            packages,
        })
    }

    /// Prefer the repository's standard library over the bundled copy.
    fn library_file(&self, path: &str) -> Option<FileNumber> {
        if let Some(directory) = &self.own_library {
            return self.file(directory, path);
        }
        let mut files = self.sources[..self.library_files].iter();
        let is_wanted = |file: &Source<Facts>| {
            let name = &file.path[directory(&file.path).len()..];
            name.strip_suffix(".goose") == Some(path)
        };
        files.position(is_wanted).map(|number| number as FileNumber)
    }

    fn library(&self) -> Vec<FileNumber> {
        let files = 0..self.sources.len() as FileNumber;
        let Some(own) = &self.own_library else {
            return files.take(self.library_files).collect();
        };
        let is_in_it = |file: &FileNumber| directory(&self.sources[*file as usize].path) == own;
        files.skip(self.library_files).filter(is_in_it).collect()
    }

    fn edges(&mut self, file: FileNumber, from: u32) -> Option<&[Edge]> {
        if !self.edges.contains_key(&(file, from)) {
            let imports = self.facts(file).map_or(&[][..], |facts| &facts.imports);
            let edges = imports
                .iter()
                .map(|import| self.edge(file, from, import))
                .collect();
            self.edges.insert((file, from), edges);
        }
        self.edges[&(file, from)].as_deref()
    }

    fn edge(&mut self, file: FileNumber, from: u32, import: &Import) -> Option<Edge> {
        let (path, kind) = (&*import.path, &import.from);
        let edge = |to| Some(Edge::One(to, from));
        let path_bytes = path.len() + self.sources[file as usize].path.len();
        let packages = self.surroundings[from as usize].packages.len();
        if !self.budget.spend(path_bytes / 16 + packages + 4) {
            return edge(Imported::Unclear);
        }
        let importer = directory(&self.sources[file as usize].path);
        let surroundings = self.surroundings[from as usize].clone();
        let package = path.split('/').next().unwrap_or(path);
        // Inside a package its own name is an ordinary path segment.
        let is_outside =
            |directory: &Option<String>| directory.as_ref() != Some(&surroundings.directory);
        let mut declared = surroundings.packages.iter();
        let declared = declared.find(|(name, directory)| {
            name == package && (*kind != ImportedFrom::Program || is_outside(directory))
        });
        let package_directory = match (kind, declared) {
            (ImportedFrom::Beside, _) => {
                return match self.file(importer, path) {
                    Some(found) => edge(Imported::File(found)),
                    None => {
                        let found = self
                            .elsewhere(path)
                            .into_iter()
                            .map(|(file, _)| (file, from));
                        Some(Edge::one_of(found.collect(), surroundings.is_program, from))
                    }
                };
            }
            (ImportedFrom::Source(source), declared) => {
                // A sourced import outside the root is a requirement, relative to this file.
                if !self.budget.spend(source.len() / 16) {
                    return edge(Imported::Unclear);
                }
                let required = joined(importer, source);
                match declared {
                    Some((_, directory)) if *directory != required => return None,
                    None if surroundings.is_program && required.is_some() => return None,
                    _ => required,
                }
            }
            (ImportedFrom::Program, Some((_, directory))) => directory.clone(),
            (ImportedFrom::Program, None) => {
                if let Some(found) = self.file(&surroundings.directory, path) {
                    return edge(Imported::File(found));
                }
                let library = self.library_file(path);
                let library_directory = self.own_library.clone().unwrap_or(IN_LIBRARY.to_owned());
                let elsewhere = if library.is_some() {
                    Vec::new()
                } else {
                    self.elsewhere(path)
                };
                let mut within = |directory: &str| {
                    let directory = directory.to_owned();
                    self.number(Surroundings {
                        directory,
                        ..surroundings.clone()
                    })
                };
                if let Some(library) = library {
                    let from = within(&library_directory);
                    return Some(Edge::One(Imported::File(library), from));
                }
                if KNOWN_PACKAGES.contains(&package) {
                    return edge(Imported::Outside);
                }
                let found = elsewhere
                    .into_iter()
                    .map(|(file, around)| (file, within(around)));
                return Some(Edge::one_of(found.collect(), surroundings.is_program, from));
            }
        };
        let Some(directory) = package_directory else {
            return edge(Imported::Outside);
        };
        let module = match kind {
            ImportedFrom::Program => path.split_once('/').map_or(path, |(_, module)| module),
            _ => path,
        };
        let found = self.file(&directory, module).map(Imported::File);
        let missing = || match self.has_files(&directory) {
            _ if !self.elsewhere(module).is_empty() => Imported::Unclear,
            true => Imported::Missing,
            false => Imported::Outside,
        };
        let to = found.unwrap_or_else(missing);
        let from_directory = self.number(Surroundings {
            directory,
            ..surroundings
        });
        Some(Edge::One(to, from_directory))
    }

    fn has_files(&self, directory: &str) -> bool {
        let files = &self.sources[self.library_files..];
        let first = files.partition_point(|file| file.path.as_str() < directory);
        files
            .get(first)
            .is_some_and(|file| file.path.starts_with(directory))
    }

    /// Suffix matches and their import roots, including one extra to detect overflow.
    fn elsewhere(&self, path: &str) -> Vec<(FileNumber, &'a str)> {
        let name = format!("{}.goose", &path[directory(path).len()..]);
        let files = self
            .by_name
            .get(name.as_str())
            .map_or(&[][..], Vec::as_slice);
        if !self.budget.spend(files.len()) {
            return Vec::new();
        }
        let found = files.iter().filter_map(|file| {
            let candidate = self.sources[*file as usize].path.as_str();
            let around = candidate.strip_suffix(".goose")?.strip_suffix(path)?;
            (around.is_empty() || around.ends_with('/')).then_some((*file, around))
        });
        found.take(MAX_CHOICES + 1).collect()
    }
}

impl Edge {
    /// Only complete programs can disambiguate imports by path suffix.
    fn one_of(others: Vec<(FileNumber, u32)>, is_program: bool, from: u32) -> Self {
        match *others {
            [] => Self::One(Imported::Missing, from),
            [(only, from)] if is_program => Self::One(Imported::File(only), from),
            [_, _, ..] if is_program && others.len() <= MAX_CHOICES => Self::Several(others),
            _ => Self::One(Imported::Unclear, from),
        }
    }

    fn choose(&self, way: usize) -> (Imported, u32) {
        match self {
            Self::One(to, from) => (*to, *from),
            Self::Several(all) => {
                let (file, from) = all[way.min(all.len() - 1)];
                (Imported::File(file), from)
            }
        }
    }

    fn ways(&self) -> usize {
        match self {
            Self::One(..) => 1,
            Self::Several(all) => all.len(),
        }
    }
}

impl Programs {
    /// Groups files by the programs that can see them. The first `library_files`
    /// sources belong to the synthetic library program even when no user imports them.
    pub fn new(sources: &[Source<Facts>], library_files: usize, budget: &Budget) -> Self {
        let mut finder = Finder::new(sources, library_files, budget);
        let mut programs = Self {
            library_files,
            roots: vec![FileNumber::MAX],
            sets: Vec::new(),
            set: Vec::new(),
            unknown: Vec::new(),
            imports: vec![Vec::new(); sources.len()],
            library: finder.library(),
        };
        let mut unknown = vec![Unknown::default()];
        let mut by_file = vec![Visits::default(); sources.len()];
        for file in &mut by_file[..library_files] {
            file.programs.push(LIBRARY);
        }
        let mut add = |finder: &mut Finder<'_>, by_file: &mut [Visits], root, is_program| {
            let start = finder.start(root, is_program);
            // Resolve alternatives as separate programs so only shared targets survive.
            let (mut way, mut ways) = (0, 1);
            while way < ways {
                programs.roots.push(root);
                let (state, found) = programs.follow(finder, by_file, (root, start), way);
                ways = ways.max(found);
                way += 1;
                unknown.push(Unknown {
                    is_part: !is_program,
                    ..state
                });
            }
        };
        let project = library_files as FileNumber..sources.len() as FileNumber;
        for file in project.clone() {
            let items = finder.facts(file).map_or(&[][..], |facts| &facts.items);
            let is_main = items
                .iter()
                .any(|item| &*item.name == "main" && matches!(item.kind, ItemKind::Function(_)));
            if is_main && !budget.is_spent() {
                add(&mut finder, &mut by_file, file, true);
            }
        }
        // Files unreachable from `main` may be fragments of an external program.
        let alone = project
            .clone()
            .filter(|file| by_file[*file as usize].last == 0);
        let alone = alone.collect::<Vec<_>>();
        let mut imported = FxHashSet::default();
        for file in &alone {
            let from = finder.start(*file, false);
            let edges = finder.edges(*file, from).unwrap_or_default().iter();
            imported.extend(edges.filter_map(|edge| match edge.choose(0).0 {
                Imported::File(to) => (to != *file).then_some(to),
                _ => None,
            }));
        }
        for is_first in [true, false] {
            for file in &alone {
                let is_free = by_file[*file as usize].last == 0;
                if is_free && !(is_first && imported.contains(file)) && !budget.is_spent() {
                    add(&mut finder, &mut by_file, *file, false);
                }
            }
        }
        programs.keep_sets(by_file, unknown);
        programs
    }

    /// Follows one import alternative and reports how many alternatives the edges expose.
    fn follow(
        &mut self,
        finder: &mut Finder<'_>,
        by_file: &mut [Visits],
        root: (FileNumber, u32),
        way: usize,
    ) -> (Unknown, usize) {
        let program = self.roots.len() as u32 - 1;
        let mut ways = 1;
        let mut unknown = Unknown::default();
        let mut pending = vec![root];
        by_file[root.0 as usize].last = program;
        while let Some((file, from)) = pending.pop() {
            // Charge both the per-file membership and its copy in the interned set.
            if !finder.budget.spend(2) {
                break;
            }
            let facts = finder.facts(file);
            unknown.inside |= facts.is_none_or(|facts| facts.can_have_imports);
            unknown.is_damaged |=
                facts.is_none_or(|facts| facts.can_have_members || !facts.damaged.is_empty());
            let Some(edges) = finder.edges(file, from) else {
                unknown.inside = true;
                continue;
            };
            by_file[file as usize].programs.push(program);
            let imports = &mut self.imports[file as usize];
            if imports.is_empty() {
                imports.extend(edges.iter().map(|edge| edge.choose(way).0));
            }
            for (edge, import) in edges.iter().zip(imports) {
                let (to, from_directory) = edge.choose(way);
                ways = ways.max(edge.ways());
                if *import != to {
                    *import = Imported::Unclear;
                }
                match to {
                    Imported::File(to) => {
                        let visits = &mut by_file[to as usize];
                        if visits.last != program {
                            visits.last = program;
                            pending.push((to, from_directory));
                        }
                    }
                    Imported::Outside => unknown.outside = true,
                    Imported::Missing => unknown.missing = true,
                    Imported::Unclear => unknown.inside = true,
                }
            }
            let count = edges.len();
            _ = finder.budget.spend(count);
        }
        (unknown, ways)
    }

    fn keep_sets(&mut self, by_file: Vec<Visits>, mut unknown: Vec<Unknown>) {
        let mut numbers = FxHashMap::default();
        for (file, visits) in by_file.into_iter().enumerate() {
            let mut programs = visits.programs;
            // Isolate a file reached only by incompatible roots. Treating it as a new
            // entry point would let it satisfy its own requirements.
            if programs.is_empty() && visits.last != 0 {
                programs.push(self.roots.len() as u32);
                self.roots.push(file as FileNumber);
                unknown.push(Unknown {
                    inside: true,
                    is_part: true,
                    ..Unknown::default()
                });
            }
            let next = self.sets.len() as u32;
            let number = *numbers
                .entry(programs)
                .or_insert_with_key(|programs: &Vec<u32>| {
                    self.sets.push(programs.clone());
                    let all = || programs.iter().map(|program| unknown[*program as usize]);
                    // A complete program takes precedence over fragments for
                    // import uncertainty, but neither can rule out parse damage.
                    let is_part = !programs.is_empty() && all().all(|one| one.is_part);
                    self.unknown.push(Unknown {
                        outside: all().any(|one| one.outside && one.is_part == is_part),
                        missing: all().any(|one| one.missing && one.is_part == is_part),
                        inside: all().any(|one| one.inside && one.is_part == is_part),
                        is_damaged: all().any(|one| one.is_damaged),
                        is_part,
                    });
                    next
                });
            self.set.push(number);
        }
    }

    pub fn of(&self, file: FileNumber) -> &[u32] {
        &self.sets[self.set[file as usize] as usize]
    }

    /// Packages may implicitly load standard library files.
    pub fn is_in_library(&self, file: FileNumber) -> bool {
        self.library.binary_search(&file).is_ok()
    }

    pub fn have_the_same(&self, one: FileNumber, other: FileNumber) -> bool {
        self.set[one as usize] == self.set[other as usize]
    }

    /// Library resolution is independent of importing programs.
    pub fn unknown(&self, file: FileNumber) -> Unknown {
        if (file as usize) < self.library_files {
            return Unknown::default();
        }
        self.unknown[self.set[file as usize] as usize]
    }
}
