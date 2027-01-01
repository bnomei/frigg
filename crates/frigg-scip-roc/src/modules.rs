//! Resolves Roc imports relative to the file, package root or a package shorthand.
//! Package ownership follows imports from each entry point; a file can have several owners.

use frigg_scip::Budget;
use rustc_hash::FxHashMap;

use crate::facts::{Facts, HeaderKind, Import, Item, Root};

/// Above this limit, package-dependent imports stay unresolved.
const MAX_OWNERS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    File(u32),
    /// Known external package, distinct from an unresolved path.
    Outside,
    Unknown,
}

pub(crate) struct Modules<'a> {
    files: Vec<(&'a str, Option<&'a Facts>)>,
    numbers: FxHashMap<&'a str, u32>,
    /// Entry points for packages, platforms and apps.
    is_main: Vec<bool>,
    /// Package entry points per file.
    owners: Vec<Vec<u32>>,
    budget: &'a Budget,
}

fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(directory, _)| directory)
}

/// A headerless file declaring `main!` is also an app entry point.
fn is_main(facts: Option<&Facts>) -> bool {
    let Some(facts) = facts else {
        return false;
    };
    match &facts.header {
        Some(header) => header.kind != HeaderKind::Module,
        None => facts.items.iter().any(|item| match item {
            Item::Value(value) => &*value.name.text == "main!",
            _ => false,
        }),
    }
}

/// Rejects paths that climb above the repository root.
fn joined(from: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').filter(|part| !part.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

impl<'a> Modules<'a> {
    pub(crate) fn new(files: Vec<(&'a str, Option<&'a Facts>)>, budget: &'a Budget) -> Self {
        let numbers = files.iter().enumerate();
        let numbers = numbers.map(|(number, (path, _))| (*path, number as u32));
        let mut modules = Self {
            numbers: numbers.collect(),
            is_main: files.iter().map(|(_, facts)| is_main(*facts)).collect(),
            owners: vec![Vec::new(); files.len()],
            files,
            budget,
        };
        modules.find_owners();
        modules
    }

    fn facts(&self, file: u32) -> Option<&'a Facts> {
        self.files[file as usize].1
    }

    fn find_owners(&mut self) {
        let mut seen = vec![u32::MAX; self.files.len()];
        for main in 0..self.files.len() as u32 {
            if !self.is_main[main as usize] {
                continue;
            }
            seen[main as usize] = main;
            let mut waiting = vec![main];
            while let Some(file) = waiting.pop() {
                self.owners[file as usize].push(main);
                let Some(facts) = self.facts(file) else {
                    continue;
                };
                let mut next = Vec::new();
                for import in &facts.imports {
                    let mut place = self.import_from(file, main, import);
                    if matches!(import.root, Root::Up(0))
                        && let Some(target) = self.dotted(file, Some(main), import, place)
                    {
                        place = Place::File(target);
                    }
                    next.push(place);
                }
                let header = facts.header.iter().filter(|_| file == main);
                for name in header.flat_map(|header| &header.exposes) {
                    next.push(self.beside(file, name));
                }
                for place in next {
                    let Place::File(next) = place else {
                        continue;
                    };
                    // Another main file is a package of its own.
                    if seen[next as usize] != main && !self.is_main[next as usize] {
                        seen[next as usize] = main;
                        waiting.push(next);
                    }
                }
                if self.budget.is_spent() {
                    return;
                }
            }
        }
    }

    pub(crate) fn owners(&self, file: u32) -> &[u32] {
        &self.owners[file as usize]
    }

    /// Paths above the repository root are outside; missing files inside it remain unknown.
    fn at(&self, from: &str, path: &str) -> Place {
        if !self.budget.spend(4 + (from.len() + path.len()) / 8) {
            return Place::Unknown;
        }
        match joined(from, path) {
            None => Place::Outside,
            Some(path) => match self.numbers.get(&*path) {
                Some(number) => Place::File(*number),
                None => Place::Unknown,
            },
        }
    }

    /// A package can expose `Net.Wire` from `Net/Wire.roc`.
    fn beside(&self, file: u32, name: &str) -> Place {
        let name = name.replace('.', "/");
        self.at(
            directory(self.files[file as usize].0),
            &format!("{name}.roc"),
        )
    }

    /// Older Roc imports name modules, whose top-level exports are not type members.
    /// Inside a legacy package `import Wire` and `import Net.Wire` are distinct,
    /// even in `Net/Client.roc` right next to `Net/Wire.roc`.
    pub(crate) fn dotted(
        &self,
        file: u32,
        owner: Option<u32>,
        import: &Import,
        place: Place,
    ) -> Option<u32> {
        let path = import.dotted.as_deref()?;
        let kind = |file| Some(self.facts(file)?.header.as_ref()?.kind);
        let place = match place {
            Place::File(target) if target != file => {
                // A dotted suffix on a resolved file denotes nested types.
                if !import.nested.is_empty() {
                    return None;
                }
                if matches!(import.root, Root::Up(0))
                    && let Some(package) = owner
                    && kind(package) == Some(HeaderKind::Package)
                    && kind(file) == Some(HeaderKind::Module)
                    && kind(target) == Some(HeaderKind::Module)
                    && let Place::File(root) = self.beside(package, path)
                    && root != file
                    && kind(root) == Some(HeaderKind::Module)
                {
                    return Some(root);
                }
                place
            }
            Place::Outside => return None,
            _ => {
                let package = match &import.root {
                    Root::Up(0) => owner?,
                    Root::Shorthand(name) => match self.package(owner?, name) {
                        Place::File(package) => package,
                        _ => return None,
                    },
                    _ => return None,
                };
                if kind(package) != Some(HeaderKind::Package) {
                    return None;
                }
                match import.root {
                    Root::Shorthand(_) => self.exposed(package, path),
                    _ => self.beside(package, path),
                }
            }
        };
        let Place::File(target) = place else {
            return None;
        };
        (target != file && kind(target) == Some(HeaderKind::Module)).then_some(target)
    }

    /// Resolves within one candidate package, excluding cross-package imports.
    fn import_from(&self, file: u32, main: u32, import: &Import) -> Place {
        let mut path = String::new();
        let from = match &import.root {
            Root::Up(up) => {
                if !self.budget.spend(*up as usize) {
                    return Place::Unknown;
                }
                path = "../".repeat(*up as usize);
                file
            }
            Root::Package => main,
            Root::Shorthand(_) | Root::Nowhere => return Place::Unknown,
        };
        for directory in &import.directories {
            if !self.budget.spend(1 + directory.len() / 16) {
                return Place::Unknown;
            }
            path.push_str(directory);
            path.push('/');
        }
        path.push_str(&import.module);
        path.push_str(".roc");
        self.at(directory(self.files[from as usize].0), &path)
    }

    /// Resolve a package shorthand relative to the declaring header.
    pub(crate) fn package(&self, main: u32, shorthand: &str) -> Place {
        let header = self.facts(main).and_then(|facts| facts.header.as_ref());
        let packages = header.map_or(&[][..], |header| &header.packages);
        if !self.budget.spend(packages.len()) {
            return Place::Unknown;
        }
        let mut found = packages
            .iter()
            .filter(|package| &*package.name.text == shorthand);
        match (found.next(), found.next()) {
            (Some(package), None) if package.path.contains("://") => Place::Outside,
            (Some(package), None) if package.path.starts_with('/') => Place::Outside,
            (Some(package), None) => self.at(directory(self.files[main as usize].0), &package.path),
            _ => Place::Unknown,
        }
    }

    /// Returns the app's platform only when its header identifies a single local candidate.
    pub(crate) fn platform(&self, app: u32) -> Option<u32> {
        let header = self.facts(app)?.header.as_ref()?;
        if header.kind != HeaderKind::App {
            return None;
        }
        let packages = header.packages.iter();
        let places = packages.map(|package| self.package(app, &package.name.text));
        let mut platforms = places.filter_map(|place| match place {
            Place::File(file) => {
                let header = self.facts(file)?.header.as_ref()?;
                (header.kind == HeaderKind::Platform).then_some(file)
            }
            _ => None,
        });
        platforms.next().filter(|_| platforms.next().is_none())
    }

    pub(crate) fn exposed(&self, main: u32, name: &str) -> Place {
        let Some(facts) = self.facts(main) else {
            return Place::Unknown;
        };
        let exposes = facts
            .header
            .as_ref()
            .map_or(&[][..], |header| &header.exposes);
        if !self.budget.spend(exposes.len() + facts.imports.len())
            || !exposes.iter().any(|exposed| &**exposed == name)
        {
            return Place::Unknown;
        }
        let wanted = frigg_scip::Name::of(name);
        let imports = facts.imports.iter();
        let mut imports = imports.filter(|import| import.name == wanted);
        match (imports.next(), imports.next()) {
            (Some(import), None) if import.nested.is_empty() => {
                self.import_from(main, main, import)
            }
            (Some(_), _) => Place::Unknown,
            (None, _) => self.beside(main, name),
        }
    }

    /// Package-dependent imports resolve only when all owners agree.
    pub(crate) fn import(&self, file: u32, import: &Import) -> Place {
        if matches!(import.root, Root::Up(_)) {
            return self.import_from(file, file, import);
        }
        let owners = self.owners(file);
        if owners.is_empty() || owners.len() > MAX_OWNERS || !self.budget.spend(owners.len()) {
            return Place::Unknown;
        }
        let mut places = owners.iter().map(|main| match &import.root {
            Root::Shorthand(shorthand) => match self.package(*main, shorthand) {
                Place::File(package) => self.exposed(package, &import.module),
                place => place,
            },
            _ => self.import_from(file, *main, import),
        });
        let first = places.next().unwrap_or(Place::Unknown);
        match places.all(|place| place == first) {
            true => first,
            false => Place::Unknown,
        }
    }

    /// Marks files eligible for method lookup without a known receiver type.
    /// Missing imports or unreadable declarations in any owning package can
    /// hide another method. Files without an owner also stay open.
    pub(crate) fn closed(&self) -> Vec<bool> {
        let count = self.files.len();
        // Propagate uncertainty through reverse dependencies, including cycles.
        let mut is_open = vec![false; count];
        let mut users: Vec<Vec<u32>> = vec![Vec::new(); count];
        let mut waiting = Vec::new();
        for (file, owners) in self.owners.iter().enumerate() {
            if self.facts(file as u32).is_none_or(|facts| facts.is_cut) {
                // An unreadable file may itself be an entry point.
                for owner in owners.iter().chain([&(file as u32)]) {
                    if !std::mem::replace(&mut is_open[*owner as usize], true) {
                        waiting.push(*owner);
                    }
                }
            }
        }
        for (file, owners) in self.owners.iter().enumerate() {
            let imports = self.facts(file as u32).map(|facts| &facts.imports);
            let mut imports = imports.into_iter().flatten();
            // An unresolved import may introduce arbitrary names.
            if imports.any(|import| self.import(file as u32, import) == Place::Unknown) {
                for owner in owners {
                    if !std::mem::replace(&mut is_open[*owner as usize], true) {
                        waiting.push(*owner);
                    }
                }
            }
        }
        for main in 0..count as u32 {
            let header = self.facts(main).and_then(|facts| facts.header.as_ref());
            for package in header.iter().flat_map(|header| &header.packages) {
                match self.package(main, &package.name.text) {
                    Place::File(used) => users[used as usize].push(main),
                    _ if is_open[main as usize] || &*package.name.text == "roc" => {}
                    _ => {
                        is_open[main as usize] = true;
                        waiting.push(main);
                    }
                }
            }
        }
        while let Some(package) = waiting.pop() {
            for user in std::mem::take(&mut users[package as usize]) {
                if !std::mem::replace(&mut is_open[user as usize], true) {
                    waiting.push(user);
                }
            }
        }
        let is_closed = |file: usize| {
            let owners = &self.owners[file];
            !owners.is_empty()
                && self.budget.spend(owners.len())
                && owners.iter().all(|main| !is_open[*main as usize])
        };
        (0..count).map(is_closed).collect()
    }
}
