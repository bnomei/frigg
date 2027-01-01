//! Resolves Nim imports against local files, configured roots and the standard library.

use frigg_scip::Budget;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::library::{DIRECTORIES, PLACE};
use crate::lower::join;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Found {
    File(u32),
    /// Package path with no repository or standard library candidate.
    Package,
    /// Missing, relative or ambiguous module.
    Unknown,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Place<'a> {
    pub path: &'a str,
    /// Search paths relative to this file's directory.
    pub configured: &'a [Box<str>],
    pub is_known: bool,
}

pub(crate) struct Modules<'a> {
    paths: FxHashMap<&'a str, u32>,
    /// Repository modules grouped by basename.
    by_name: FxHashMap<&'a str, Vec<(u32, &'a str)>>,
    /// Search root to directories containing the configurations that enable it.
    roots: FxHashMap<String, FxHashSet<&'a str>>,
    /// Directories containing unreadable configurations.
    unknown: FxHashSet<&'a str>,
    /// Prefer the repository's own `lib/` when indexing Nim itself.
    is_nim: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Importer<'a> {
    path: &'a str,
    /// An unreadable ancestor configuration could introduce arbitrary search roots.
    is_unclear: bool,
}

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

    /// Nim implicitly imports `system`.
    pub(crate) fn system(&self) -> Option<u32> {
        self.standard("system")
    }

    pub(crate) fn importer<'f>(&self, path: &'f str, budget: &Budget) -> Importer<'f> {
        let mut around = std::iter::successors(Some(split(path).0), |directory| {
            (!directory.is_empty()).then(|| split(directory).0)
        });
        let is_unclear = !self.unknown.is_empty()
            && around.any(|directory| {
                !budget.spend(1 + directory.len() / 16) || self.unknown.contains(directory)
            });
        Importer { path, is_unclear }
    }

    /// Prefer roots configured in an ancestor of the importer. The flag gives
    /// these matches precedence over the standard library, even on ambiguity.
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

    /// Bare imports prefer siblings, then the repository root and ancestor-configured
    /// roots, then the standard library, then other configured roots.
    /// `std/` forces a standard module; `pkg/` skips sibling and standard lookup.
    pub(crate) fn find(&self, from: &Importer<'_>, path: &str, budget: &Budget) -> Found {
        // Bundled modules cannot import repository code.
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
                .unwrap_or_else(|| {
                    if !from.is_unclear
                        && (is_package || path.contains('/'))
                        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
                    {
                        Found::Package
                    } else {
                        Found::Unknown
                    }
                }),
        }
    }
}
