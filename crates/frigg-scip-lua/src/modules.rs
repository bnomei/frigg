//! Resolves Lua `require` calls without assuming a runtime search path.
//!
//! Local package mappings take precedence. Other candidates come from LuaRocks manifests,
//! LuaLS settings, `package.path` assignments and ancestor directories. A unique multi-part
//! path suffix can identify a module when normal lookup fails. LuaLS `runtime.pathStrict`
//! disables both ancestor searches and suffix fallback below the settings directory.

use rustc_hash::FxHashMap;

use crate::facts::{NONE, Name};
use crate::project::File;

const SOURCE_DIRECTORIES: [&str; 3] = ["lua", "src", "lib"];

/// Maximum number of components indexed for suffix lookup.
const MAX_ENDING: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Found {
    File(u32),
    /// Ambiguity or insufficient search-path information.
    Open,
    /// The repository has no such module.
    Outside,
}

/// Directory ID zero denotes the repository root.
type Directory = u32;

/// Interned path component.
type Part = u32;

#[derive(Debug, Default)]
pub(crate) struct Modules {
    parts: FxHashMap<Box<str>, Part>,
    directories: FxHashMap<(Directory, Part), Directory>,
    /// Parent directory ID, or [`NONE`] at the root.
    around: Vec<Directory>,
    /// Files by directory and stem, including `init.lua` aliases for directory modules.
    files: FxHashMap<(Directory, Part), u32>,
    /// Parent directory and filename stem by file ID.
    homes: Vec<(Directory, Part)>,
    /// Manifest and `@meta` names scoped by package directory.
    named: FxHashMap<Box<str>, Vec<(Directory, u32)>>,
    roots: Vec<Directory>,
    strict_roots: Vec<Directory>,
    sources: Vec<Part>,
    init: Part,
    /// Path suffixes with `None` for ambiguous matches.
    endings: FxHashMap<Box<str>, Option<u32>>,
    /// An unread source may change the search path.
    is_sure: bool,
}

/// Deduplicates identical file IDs across search roots without picking between distinct files.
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

fn stem(path: &str) -> &str {
    path.strip_suffix(".lua").unwrap_or(path)
}

impl Modules {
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
            if file.facts.path_strict {
                out.strict_roots.push(out.homes[id as usize].0);
            }
            for root in &file.facts.search {
                // Resolve settings relative to their file. For runtime `package.path`
                // the working directory is unknown, so use the repository root.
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
        // Root-relative lookup already covers the full path.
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

    /// Rockspec paths are package-relative. A dedicated manifest directory may sit
    /// below the package root.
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

    fn below(&self, start: Directory, path: &str) -> Option<Directory> {
        path.split('/').try_fold(start, |directory, name| {
            let part = self.parts.get(name)?;
            self.directories.get(&(directory, *part)).copied()
        })
    }

    fn file(&self, start: Directory, name: &[Part]) -> Option<u32> {
        let (last, directories) = name.split_last()?;
        let directory = directories.iter().try_fold(start, |directory, part| {
            self.directories.get(&(directory, *part)).copied()
        });
        self.files.get(&(directory?, *last)).copied()
    }

    /// Starts at the file's directory and ends at the repository root.
    fn all_around(&self, file: u32) -> impl Iterator<Item = Directory> + '_ {
        let home = self.homes[file as usize].0;
        std::iter::successors(Some(home), |directory| {
            let around = self.around[*directory as usize];
            (around != NONE).then_some(around)
        })
    }

    /// Budget estimate for package mappings, search roots and ancestor lookups.
    pub(crate) fn steps(&self, asking: u32, name: &str) -> usize {
        let named = self.named.get(name).map_or(0, |named| named.len());
        let searched = self.roots.len() + 4 * self.all_around(asking).count() + named;
        2 + name.len() / 16 + searched / 8
    }

    /// Requires a unique target across plausible search roots.
    pub(crate) fn find(&self, asking: u32, name: &str) -> Found {
        let named = self.named.get(name).map_or(&[][..], |named| named);
        if !named.is_empty() {
            // The nearest enclosing package's explicit mapping takes precedence.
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
        let strict = !self.strict_roots.is_empty()
            && self
                .all_around(asking)
                .any(|dir| self.strict_roots.contains(&dir));
        let parts = path.split('/').map(|name| self.parts.get(name).copied());
        if let Some(parts) = parts.collect::<Option<Vec<_>>>() {
            for root in &self.roots {
                found.add(self.file(*root, &parts));
            }
            if !strict {
                for directory in self.all_around(asking) {
                    found.add(self.file(directory, &parts));
                    for source in &self.sources {
                        let source = self.directories.get(&(directory, *source));
                        found.add(source.and_then(|source| self.file(*source, &parts)));
                    }
                }
            }
        }
        let ending = self.endings.get(path);
        match (found, ending) {
            // An unread file could add a search root exposing a different suffix match.
            (Only::One(file), None) => Found::File(file),
            (Only::One(file), Some(other)) if self.is_sure || *other == Some(file) => {
                Found::File(file)
            }
            // A bare filename is too weak for suffix-only lookup.
            (Only::Nothing, Some(Some(file))) if !strict && path.contains('/') => {
                Found::File(*file)
            }
            (Only::Nothing, None) if path.split('/').count() <= MAX_ENDING => Found::Outside,
            _ => Found::Open,
        }
    }

    /// Resolves a suffix appended to the importing file's module name.
    pub(crate) fn find_near(&self, asking: u32, ending: &str) -> Found {
        let path = ending.replace('.', "/");
        let name = path.trim_matches('/');
        let parts = name.split('/').map(|name| self.parts.get(name).copied());
        let Some(parts) = parts.collect::<Option<Vec<_>>>() else {
            return Found::Outside;
        };
        // `init.lua` can name its directory, so consider both sibling and child modules.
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
