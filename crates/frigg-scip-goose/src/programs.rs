//! Which files form a program.
//!
//! An import only loads a file. Everything that a program declares is visible in all of its files,
//! so a file also sees what another file imports. Programs are not listed anywhere: any file can be
//! compiled, and a repository often has hundreds of tests that declare the same names. A name is
//! certain if it means the same in every program that has the file.

use frigg_scip::{Budget, Source};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{Facts, ImportedFrom, ItemKind};

/// The number of a file, with those of the library first.
pub type FileNumber = u32;

/// The program that has all files of the library and nothing else. Library files only see each
/// other.
pub const LIBRARY: u32 = 0;

/// Packages that the compiler knows without a declaration.
const KNOWN_PACKAGES: &[&str] = &["audio", "gfx", "physics", "ui"];

/// If more files than this could be the one that an import means, nothing is known about it.
const MAX_CHOICES: usize = 4;

/// Stands for the directory of the library that comes with this crate. No file can be there.
const IN_LIBRARY: &str = "<library>/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Imported {
    File(FileNumber),
    /// Something of a package that is not in the repository.
    Outside,
    /// A file that the repository should have. A build could make it, or it has another name now.
    Missing,
    /// The programs of the file disagree, or it could be another one of the repository.
    Unclear,
}

pub struct Programs {
    library_files: usize,
    /// The file with the entry point, by program.
    pub roots: Vec<FileNumber>,
    /// All different sets of programs, in ascending order.
    sets: Vec<Vec<u32>>,
    /// By file.
    set: Vec<u32>,
    /// By set: whether a program has files of which nothing is known, and whether they can be from
    /// this repository.
    unknown: Vec<Unknown>,
    /// What the imports of every file lead to.
    pub imports: Vec<Vec<Imported>>,
    /// The files of the library that programs use, which can be one of the repository.
    library: Vec<FileNumber>,
}

/// What nobody knows about a program.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unknown {
    /// Code of packages is a part of it. By convention, they declare everything in namespaces of
    /// their own.
    pub outside: bool,
    /// Files of it are missing. What they declare is hardly ever something that the program has
    /// anyway.
    pub missing: bool,
    /// Code of the repository can be a part of it.
    pub inside: bool,
    /// A file of it is broken where it declares something.
    pub is_damaged: bool,
    /// It has no entry point, so it is a part of others that can load more files. A file that also
    /// is in a whole program makes sense without those, so this does not count for it.
    pub is_part: bool,
}

impl Unknown {
    /// Whether what the repository has elsewhere can be a part of the program. The path of an import
    /// can be out of date.
    pub fn can_have_others(self) -> bool {
        self.is_part || self.outside || self.missing
    }
}

/// A directory and the name of each package, for imports that a file of a program makes.
#[derive(PartialEq, Eq, Hash, Clone)]
struct Surroundings {
    /// The directory of the program or package.
    directory: String,
    /// Whether the root file has an entry point. Only then are these all the packages.
    is_program: bool,
    packages: Vec<(String, Option<String>)>,
}

/// What an import leads to.
#[derive(Clone)]
enum Edge {
    /// Also where the imported file looks for its own ones.
    One(Imported, u32),
    /// The program is compiled in a way that only its build knows, such as from a copy, and these
    /// are the files that the import can mean.
    Several(Vec<(FileNumber, u32)>),
}

struct Finder<'a> {
    sources: &'a [Source<Facts>],
    library_files: usize,
    by_path: FxHashMap<&'a str, FileNumber>,
    /// Files by the last part of their path.
    by_name: FxHashMap<&'a str, Vec<FileNumber>>,
    /// The directory of a standard library in the repository, which is a compiler's then.
    own_library: Option<String>,
    budget: &'a Budget,
    surroundings: Vec<Surroundings>,
    numbers: FxHashMap<Surroundings, u32>,
    edges: FxHashMap<(FileNumber, u32), Vec<Edge>>,
}

/// The directory of a path, empty or with a `/` at its end.
fn directory(path: &str) -> &str {
    path.rfind('/').map_or("", |end| &path[..=end])
}

/// `relative`, seen from a directory. `None` if that is outside of the repository.
fn joined(directory: &str, relative: &str) -> Option<String> {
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

    /// Where the imports of a program start, which is the directory of its root file.
    ///
    /// If something is not there, the program is compiled in some other way, for example from a
    /// copy. Then it is the next directory around the file that has the most of it.
    fn start(&mut self, root: FileNumber, is_program: bool) -> u32 {
        let path = self.sources[root as usize].path.as_str();
        let own = directory(path);
        let imports = self.facts(root).map_or(&[][..], |facts| &facts.imports);
        let mut packages = Vec::new();
        for import in imports {
            if let ImportedFrom::Source(source) = &import.from {
                let is_path = source.starts_with(['.', '/']);
                let from = is_path.then(|| joined(own, source)).flatten();
                packages.push(((*import.path).to_owned(), from));
            }
        }
        packages.sort();
        packages.dedup_by(|one, other| one.0 == other.0);
        let is_elsewhere = |path: &str| {
            let package = path.split('/').next().unwrap_or(path);
            packages.iter().any(|(name, _)| name == package) || self.library_file(path).is_some()
        };
        // If the root file has no import that starts there, it is the first of the files beside it
        // that has one, or the files beside those.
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

    /// A module of the standard library, in the repository or as this crate has it.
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

    fn edges(&mut self, file: FileNumber, from: u32) -> &[Edge] {
        if !self.edges.contains_key(&(file, from)) {
            let imports = self.facts(file).map_or(&[][..], |facts| &facts.imports);
            let edges = imports
                .iter()
                .map(|import| self.edge(file, from, &import.path, &import.from));
            let edges = edges.collect::<Vec<_>>();
            self.edges.insert((file, from), edges);
        }
        &self.edges[&(file, from)]
    }

    fn edge(&mut self, file: FileNumber, from: u32, path: &str, kind: &ImportedFrom) -> Edge {
        let edge = |to| Edge::One(to, from);
        // Paths and lists of packages are put together for every import.
        let path_bytes = path.len() + self.sources[file as usize].path.len();
        let packages = self.surroundings[from as usize].packages.len();
        if !self.budget.spend(path_bytes / 16 + packages + 4) {
            return edge(Imported::Unclear);
        }
        let importer = directory(&self.sources[file as usize].path);
        let surroundings = self.surroundings[from as usize].clone();
        let package = path.split('/').next().unwrap_or(path);
        // In the package itself, its name is that of a directory or file like any other.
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
                        Edge::one_of(found.collect(), surroundings.is_program, from)
                    }
                };
            }
            (_, Some((_, directory))) => directory.clone(),
            // Only the root file has to declare packages, but a library alone says it too.
            (ImportedFrom::Source(source), None) => {
                let is_path = source.starts_with(['.', '/']);
                is_path.then(|| joined(importer, source)).flatten()
            }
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
                    return Edge::One(Imported::File(library), within(&library_directory));
                }
                if KNOWN_PACKAGES.contains(&package) {
                    return edge(Imported::Outside);
                }
                let found = elsewhere
                    .into_iter()
                    .map(|(file, around)| (file, within(around)));
                return Edge::one_of(found.collect(), surroundings.is_program, from);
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
        Edge::One(to, from_directory)
    }

    /// Whether the repository has anything in a directory.
    fn has_files(&self, directory: &str) -> bool {
        let files = &self.sources[self.library_files..];
        let first = files.partition_point(|file| file.path.as_str() < directory);
        files
            .get(first)
            .is_some_and(|file| file.path.starts_with(directory))
    }

    /// The files that an import can mean if there is none where it should be, and the directories
    /// where its path starts.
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
    /// An import whose file is not where it should be, but which can mean one of others.
    fn one_of(others: Vec<(FileNumber, u32)>, is_program: bool, from: u32) -> Self {
        match *others {
            [] => Self::One(Imported::Missing, from),
            [(only, from)] if is_program => Self::One(Imported::File(only), from),
            [_, _, ..] if is_program && others.len() <= MAX_CHOICES => Self::Several(others),
            _ => Self::One(Imported::Unclear, from),
        }
    }

    /// Where the import leads in one of the ways to compile the program.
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
    /// `sources` start with the library.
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
        let mut by_file = vec![Vec::new(); sources.len()];
        by_file[..library_files].fill(vec![LIBRARY]);
        let mut add = |finder: &mut Finder<'_>, by_file: &mut [Vec<u32>], root, is_program| {
            let start = finder.start(root, is_program);
            // If an import can mean several files, each of them makes another program. What all of
            // these agree on is certain.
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
        // Others are compiled as a part of a program that is not here, such as a library.
        let alone = project
            .clone()
            .filter(|file| by_file[*file as usize].is_empty());
        let alone = alone.collect::<Vec<_>>();
        let mut imported = FxHashSet::default();
        for file in &alone {
            let from = finder.start(*file, false);
            let edges = finder.edges(*file, from).iter();
            imported.extend(edges.filter_map(|edge| match edge.choose(0).0 {
                Imported::File(to) => (to != *file).then_some(to),
                _ => None,
            }));
        }
        for is_first in [true, false] {
            for file in &alone {
                let is_free = by_file[*file as usize].is_empty();
                if is_free && !(is_first && imported.contains(file)) && !budget.is_spent() {
                    add(&mut finder, &mut by_file, *file, false);
                }
            }
        }
        programs.keep_sets(by_file, &unknown);
        programs
    }

    /// Goes through the files of the last program. Also returns how many ways there are to compile
    /// it.
    fn follow(
        &mut self,
        finder: &mut Finder<'_>,
        by_file: &mut [Vec<u32>],
        root: (FileNumber, u32),
        way: usize,
    ) -> (Unknown, usize) {
        let program = self.roots.len() as u32 - 1;
        let mut ways = 1;
        let mut unknown = Unknown::default();
        let mut pending = vec![root];
        by_file[root.0 as usize].push(program);
        while let Some((file, from)) = pending.pop() {
            // Four bytes are kept, and as many again in the sets.
            if !finder.budget.spend(2) {
                break;
            }
            let facts = finder.facts(file);
            unknown.inside |= facts.is_none_or(|facts| facts.can_have_imports);
            unknown.is_damaged |=
                facts.is_none_or(|facts| facts.can_have_members || !facts.damaged.is_empty());
            let imports = &mut self.imports[file as usize];
            let edges = finder.edges(file, from);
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
                        let programs = &mut by_file[to as usize];
                        if programs.last() != Some(&program) {
                            programs.push(program);
                            pending.push((to, from_directory));
                        }
                    }
                    Imported::Outside => unknown.outside = true,
                    Imported::Missing => unknown.missing = true,
                    Imported::Unclear => unknown.inside = true,
                }
            }
            let count = finder.edges[&(file, from)].len();
            _ = finder.budget.spend(count);
        }
        (unknown, ways)
    }

    fn keep_sets(&mut self, by_file: Vec<Vec<u32>>, unknown: &[Unknown]) {
        let mut numbers = FxHashMap::default();
        for programs in by_file {
            let next = self.sets.len() as u32;
            let number = *numbers
                .entry(programs)
                .or_insert_with_key(|programs: &Vec<u32>| {
                    self.sets.push(programs.clone());
                    let all = || programs.iter().map(|program| unknown[*program as usize]);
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

    /// The programs that have a file.
    pub fn of(&self, file: FileNumber) -> &[u32] {
        &self.sets[self.set[file as usize] as usize]
    }

    /// Whether a package can load a file although the repository does not say so.
    pub fn is_in_library(&self, file: FileNumber) -> bool {
        self.library.binary_search(&file).is_ok()
    }

    pub fn have_the_same(&self, one: FileNumber, other: FileNumber) -> bool {
        self.set[one as usize] == self.set[other as usize]
    }

    /// What is not known about the programs that have a file. Files of the library do not know the
    /// programs that load them.
    pub fn unknown(&self, file: FileNumber) -> Unknown {
        if (file as usize) < self.library_files {
            return Unknown::default();
        }
        self.unknown[self.set[file as usize] as usize]
    }
}
