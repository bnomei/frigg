//! Which file an `import` means.

use frigg_scip::Budget;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::library::{DIRECTORIES, PLACE};
use crate::lower::join;

/// What the name of a module leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Found {
    File(u32),
    /// A package that is not part of the repository, or something that is not clear.
    Unknown,
}

/// A file as this looks at it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place<'a> {
    pub path: &'a str,
    /// The search paths that it configures.
    pub configured: &'a [Box<str>],
    pub is_known: bool,
}

/// The files of the project by path.
pub(crate) struct Modules<'a> {
    paths: FxHashMap<&'a str, u32>,
    /// The files by the last part of their path.
    by_name: FxHashMap<&'a str, Vec<(u32, &'a str)>>,
    /// Directories in which modules are looked for, each with those of the configurations that say
    /// so.
    roots: FxHashMap<String, FxHashSet<&'a str>>,
    /// The directories of configurations that nobody can read.
    unknown: FxHashSet<&'a str>,
    /// Whether the repository is that of Nim, which has the standard library in `lib`.
    is_nim: bool,
}

/// A file whose imports are looked up.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Importer<'a> {
    path: &'a str,
    /// Whether nobody can read one of its configurations, which could name any directory.
    is_unclear: bool,
}

/// Whether a file is in a directory, or in one that is in it.
fn is_inside(file: &str, directory: &str) -> bool {
    let rest = file.strip_prefix(directory);
    rest.is_some_and(|rest| directory.is_empty() || rest.starts_with('/'))
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

impl<'a> Modules<'a> {
    pub(crate) fn new(files: impl Iterator<Item = Place<'a>>) -> Self {
        let mut out = Self {
            paths: FxHashMap::default(),
            by_name: FxHashMap::default(),
            roots: FxHashMap::default(),
            unknown: FxHashSet::default(),
            is_nim: false,
        };
        out.roots.entry(String::new()).or_default().insert("");
        for (number, file) in (0..).zip(files) {
            let (around, name) = split(file.path);
            out.paths.insert(file.path, number);
            if !file.path.ends_with(".nim") {
                if !file.is_known {
                    out.unknown.insert(around);
                }
                let own = file.path.ends_with(".nimble").then(|| around.to_owned());
                let configured = file
                    .configured
                    .iter()
                    .filter_map(|place| join(around, place));
                for place in configured.chain(own) {
                    out.roots.entry(place).or_default().insert(around);
                }
            } else if !file.path.starts_with(PLACE) {
                out.by_name
                    .entry(name)
                    .or_default()
                    .push((number, file.path));
            }
        }
        let has = |path: &str| out.paths.contains_key(path);
        out.is_nim = has("lib/system.nim") && has("lib/pure/os.nim");
        out
    }

    fn file(&self, directory: &str, path: &str) -> Option<u32> {
        let path = join(directory, path)?;
        self.paths.get(format!("{path}.nim").as_str()).copied()
    }

    fn standard(&self, path: &str) -> Option<u32> {
        if self.is_nim {
            let mut directories = DIRECTORIES.iter();
            return directories.find_map(|directory| self.file(&format!("lib/{directory}"), path));
        }
        self.paths
            .get(format!("{PLACE}{path}.nim").as_str())
            .copied()
    }

    /// The module that every other one sees without an `import`.
    pub(crate) fn system(&self) -> Option<u32> {
        self.standard("system")
    }

    pub(crate) fn importer<'f>(&self, path: &'f str, budget: &Budget) -> Importer<'f> {
        let mut around = std::iter::successors(Some(split(path).0), |directory| {
            (!directory.is_empty()).then(|| split(directory).0)
        });
        // Looking a directory up takes as long as it is.
        let is_unclear = !self.unknown.is_empty()
            && around.any(|directory| {
                !budget.spend(1 + directory.len() / 16) || self.unknown.contains(directory)
            });
        Importer { path, is_unclear }
    }

    /// The only file that the path can mean in one of the directories of the search path. Those
    /// that a configuration around the importer names come first, and the second value says whether
    /// it is one of them.
    fn only(&self, from: &Importer<'_>, path: &str, budget: &Budget) -> Option<(Found, bool)> {
        let ending = format!("{}.nim", join("", path)?);
        let files = self.by_name.get(split(&ending).1)?;
        let (mut near, mut far) = (None, None);
        for (file, path) in files {
            if !budget.spend(1) {
                return Some((Found::Unknown, true));
            }
            let root = path.strip_suffix(&*ending);
            let root = match root {
                Some("") => "",
                Some(root) => match root.strip_suffix('/') {
                    Some(root) => root,
                    None => continue,
                },
                None => continue,
            };
            if from.is_unclear {
                return Some((Found::Unknown, true));
            }
            let Some(configured_in) = self.roots.get(root) else {
                continue;
            };
            let is_near = configured_in.iter().any(|directory| {
                budget.spend(1 + directory.len() / 16) && is_inside(from.path, directory)
            });
            for found in [is_near.then_some(&mut near), Some(&mut far)]
                .into_iter()
                .flatten()
            {
                *found = match *found {
                    None => Some(Found::File(*file)),
                    Some(_) => Some(Found::Unknown),
                };
            }
        }
        let is_near = near.is_some();
        Some((near.or(far)?, is_near))
    }

    /// The file that `path` means in the file `from`.
    pub(crate) fn find(&self, from: &Importer<'_>, path: &str, budget: &Budget) -> Found {
        // The library has all of its own modules.
        if from.path.starts_with(PLACE) {
            let path = path.strip_prefix("std/").unwrap_or(path);
            return self.standard(path).map_or(Found::Unknown, Found::File);
        }
        if let Some(path) = path.strip_prefix("std/") {
            return self.standard(path).map_or(Found::Unknown, Found::File);
        }
        let (path, is_package) = match path.strip_prefix("pkg/") {
            Some(path) => (path, true),
            None => (path, false),
        };
        let beside = self.file(split(from.path).0, path);
        let beside = beside.filter(|_| !is_package);
        if let Some(file) = beside {
            return Found::File(file);
        }
        if path.starts_with('.') {
            return Found::Unknown;
        }
        let only = self.only(from, path, budget);
        let standard = || self.standard(path).filter(|_| !is_package).map(Found::File);
        match only {
            Some((found, true)) => found,
            other => standard()
                .or(other.map(|(found, _)| found))
                .unwrap_or(Found::Unknown),
        }
    }
}
