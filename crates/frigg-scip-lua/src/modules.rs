//! Finds the file that `require` loads.
//!
//! The name of a module is a path below one of the directories of a search path, and only the
//! program that runs the code knows this path. What the repository says about it comes first: the
//! manifest of a package, the settings of a language server and assignments to `package.path`.
//! Without them, the directories around the file that asks are searched. If they have several
//! modules with the name, none of them is certain.

use rustc_hash::FxHashMap;

use crate::facts::{NONE, Name};
use crate::project::File;

/// Directories that often hold the modules of a project.
const SOURCE_DIRECTORIES: [&str; 3] = ["lua", "src", "lib"];

/// The most parts of the end of a path by which a file is found.
const MAX_ENDING: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Found {
    File(u32),
    /// Several files have the name, or one in an unexpected place.
    Open,
    /// The repository has no such module.
    Outside,
}

/// The number of a directory. The first one is the root of the repository.
type Directory = u32;

/// The number of a part of a path.
type Part = u32;

#[derive(Debug, Default)]
pub(crate) struct Modules {
    parts: FxHashMap<Box<str>, Part>,
    directories: FxHashMap<(Directory, Part), Directory>,
    /// The directory around each directory, and [`NONE`] for the root.
    around: Vec<Directory>,
    /// The files by their directory and their name without the extension, and those that `init.lua`
    /// stands for.
    files: FxHashMap<(Directory, Part), u32>,
    /// The directory of each file, and its part of the path.
    homes: Vec<(Directory, Part)>,
    /// Modules that a manifest or an annotation names, for the files below a directory.
    named: FxHashMap<Box<str>, Vec<(Directory, u32)>>,
    /// Directories on a search path.
    roots: Vec<Directory>,
    sources: Vec<Part>,
    init: Part,
    /// The files by the last parts of their path. `None` if several files end like this.
    endings: FxHashMap<Box<str>, Option<u32>>,
    /// Whether every file is known that could say something about the search path.
    is_sure: bool,
}

/// The only file among several candidates.
#[derive(Debug, Clone, Copy)]
enum Only {
    Nothing,
    One(u32),
    Many,
}

impl Only {
    fn add(&mut self, file: Option<u32>) {
        *self = match (*self, file) {
            (known, None) => known,
            (Self::Nothing, Some(file)) => Self::One(file),
            (Self::One(known), Some(file)) if known == file => Self::One(file),
            _ => Self::Many,
        };
    }
}

/// The path of a module without the extension.
fn stem(path: &str) -> &str {
    path.strip_suffix(".lua").unwrap_or(path)
}

impl Modules {
    /// `text` gives the text of a name.
    pub(crate) fn new<'a>(files: &'a [File], text: impl Fn(Name) -> &'a str) -> Self {
        let mut out = Self {
            is_sure: files.iter().all(|file| file.is_known),
            around: vec![NONE],
            ..Self::default()
        };
        out.sources = SOURCE_DIRECTORIES.map(|name| out.part(name)).to_vec();
        out.init = out.part("init");
        let mut by_path = FxHashMap::default();
        for (id, file) in (0..).zip(files) {
            by_path.insert(&*file.path, id);
            let (mut directory, mut above) = (0, None);
            let mut rest = stem(&file.path);
            while let Some((name, inner)) = rest.split_once('/') {
                let part = out.part(name);
                above = Some((directory, part));
                directory = out.directory(directory, part);
                rest = inner;
            }
            let part = out.part(rest);
            out.homes.push((directory, part));
            if !file.path.ends_with(".lua") {
                continue;
            }
            out.files.entry((directory, part)).or_insert(id);
            let path = stem(&file.path);
            out.add_endings(path, id);
            if part == out.init
                && let Some(place) = above
            {
                out.files.entry(place).or_insert(id);
                out.add_endings(path.strip_suffix("/init").unwrap_or(path), id);
            }
        }
        for (id, file) in (0..).zip(files) {
            let meta = file.facts.meta;
            if meta != NONE && text(meta) != "_" {
                let named = out.named.entry(text(meta).into()).or_default();
                named.push((0, id));
            }
            out.add_manifest(id, file, &by_path, &text);
            for root in &file.facts.search {
                // Settings are about the directory that they are in. Nobody knows where a program
                // starts that changes the path.
                let start = match file.path.ends_with(".json") {
                    true => out.homes[id as usize].0,
                    false => 0,
                };
                let root = text(*root);
                let root = match root.is_empty() {
                    true => Some(start),
                    false => out.below(start, root),
                };
                out.roots.extend(root);
            }
        }
        out.roots.sort_unstable();
        out.roots.dedup();
        out
    }

    fn part(&mut self, name: &str) -> Part {
        if let Some(part) = self.parts.get(name) {
            return *part;
        }
        let part = self.parts.len() as Part;
        self.parts.insert(name.into(), part);
        part
    }

    fn directory(&mut self, around: Directory, part: Part) -> Directory {
        let next = self.around.len() as Directory;
        let directory = *self.directories.entry((around, part)).or_insert(next);
        if directory == next {
            self.around.push(around);
        }
        directory
    }

    fn add_endings(&mut self, path: &str, file: u32) {
        // The whole path is no ending: it is found from the root.
        for (at, _) in path.rmatch_indices('/').take(MAX_ENDING) {
            let ending = &path[at + 1..];
            match self.endings.get_mut(ending) {
                Some(known) if *known != Some(file) => *known = None,
                Some(_) => {}
                None => {
                    self.endings.insert(ending.into(), Some(file));
                }
            }
        }
    }

    /// The paths in a manifest start at the directory of the package. That is the one of the
    /// manifest, or one around it if the manifests have a directory of their own.
    fn add_manifest<'a>(
        &mut self,
        id: u32,
        file: &'a File,
        by_path: &FxHashMap<&str, u32>,
        text: &impl Fn(Name) -> &'a str,
    ) {
        let mut package = self.homes[id as usize].0;
        let mut around = &*file.path;
        while !file.facts.modules.is_empty() {
            around = around.rsplit_once('/').map_or("", |(around, _)| around);
            let mut is_found = false;
            for module in &file.facts.modules {
                let path = text(module.path).trim_start_matches("./");
                let file = match around {
                    "" => by_path.get(path),
                    _ => by_path.get(&*format!("{around}/{path}")),
                };
                if let Some(file) = file {
                    let named = self.named.entry(text(module.name).into()).or_default();
                    named.push((package, *file));
                    is_found = true;
                }
            }
            if is_found || around.is_empty() {
                break;
            }
            package = self.around[package as usize];
        }
    }

    /// A directory below another one.
    fn below(&self, start: Directory, path: &str) -> Option<Directory> {
        path.split('/').try_fold(start, |directory, name| {
            let part = self.parts.get(name)?;
            self.directories.get(&(directory, *part)).copied()
        })
    }

    /// A file below a directory.
    fn file(&self, start: Directory, name: &[Part]) -> Option<u32> {
        let (last, directories) = name.split_last()?;
        let directory = directories.iter().try_fold(start, |directory, part| {
            self.directories.get(&(directory, *part)).copied()
        });
        self.files.get(&(directory?, *last)).copied()
    }

    /// The directory of a file and all around it.
    fn all_around(&self, file: u32) -> impl Iterator<Item = Directory> + '_ {
        let home = self.homes[file as usize].0;
        std::iter::successors(Some(home), |directory| {
            let around = self.around[*directory as usize];
            (around != NONE).then_some(around)
        })
    }

    /// What a search counts.
    pub(crate) fn steps(&self, asking: u32, name: &str) -> usize {
        let named = self.named.get(name).map_or(0, |named| named.len());
        let searched = self.roots.len() + 4 * self.all_around(asking).count() + named;
        // To look for a file takes less than other steps.
        2 + name.len() / 16 + searched / 8
    }

    /// The module with this name for a file.
    pub(crate) fn find(&self, asking: u32, name: &str) -> Found {
        let named = self.named.get(name).map_or(&[][..], |named| named);
        if !named.is_empty() {
            // A package knows its own modules best.
            for directory in self.all_around(asking) {
                let mut found = Only::Nothing;
                let own = named.iter().filter(|(package, _)| *package == directory);
                own.for_each(|(_, file)| found.add(Some(*file)));
                match found {
                    Only::Nothing => {}
                    Only::One(file) if self.is_sure => return Found::File(file),
                    _ => return Found::Open,
                }
            }
        }
        let path = name.replace('.', "/");
        let path = path.trim_start_matches('/');
        let mut found = Only::Nothing;
        named.iter().for_each(|(_, file)| found.add(Some(*file)));
        let parts = path.split('/').map(|name| self.parts.get(name).copied());
        if let Some(parts) = parts.collect::<Option<Vec<_>>>() {
            for root in &self.roots {
                found.add(self.file(*root, &parts));
            }
            for directory in self.all_around(asking) {
                found.add(self.file(directory, &parts));
                for source in &self.sources {
                    let source = self.directories.get(&(directory, *source));
                    found.add(source.and_then(|source| self.file(*source, &parts)));
                }
            }
        }
        let ending = self.endings.get(path);
        match (found, ending) {
            // What is not known could lead to another file with this name.
            (Only::One(file), None) => Found::File(file),
            (Only::One(file), Some(other)) if self.is_sure || *other == Some(file) => {
                Found::File(file)
            }
            // A name with several parts is hardly there by chance.
            (Only::Nothing, Some(Some(file))) if path.contains('/') => Found::File(*file),
            (Only::Nothing, None) if path.split('/').count() <= MAX_ENDING => Found::Outside,
            _ => Found::Open,
        }
    }

    /// The module that a name made from the name of the file stands for. `ending` is behind it.
    pub(crate) fn find_near(&self, asking: u32, ending: &str) -> Found {
        let path = ending.replace('.', "/");
        let name = path.trim_matches('/');
        let parts = name.split('/').map(|name| self.parts.get(name).copied());
        let Some(parts) = parts.collect::<Option<Vec<_>>>() else {
            return Found::Outside;
        };
        // The module is next to the file or below it, and `init.lua` can stand for its directory.
        let (home, own) = self.homes[asking as usize];
        let other = match own == self.init {
            true => Some(self.around[home as usize]).filter(|around| *around != NONE),
            false => self.directories.get(&(home, own)).copied(),
        };
        let mut found = Only::Nothing;
        found.add(self.file(home, &parts));
        found.add(other.and_then(|other| self.file(other, &parts)));
        match found {
            Only::One(file) => Found::File(file),
            Only::Nothing if !self.endings.contains_key(name) => match parts.len() {
                1 if self.files.contains_key(&(0, parts[0])) => Found::Open,
                _ => Found::Outside,
            },
            _ => Found::Open,
        }
    }
}
