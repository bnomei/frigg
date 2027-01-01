//! Maps Go import paths to repository directories using module and workspace manifests.
//! Lookup uses module path prefixes, not dependency versions: `require` does not select
//! a release and a version-qualified `replace` is indexed by path alone.

use frigg_scip::stored;
use rustc_hash::FxHashMap;

use crate::names::Name;

/// Longer import paths remain open.
const MAX_PATH: usize = 1_000;

/// Bound on retained replacement directory paths in bytes.
const MAX_DIR: usize = 4_096;

stored! {
    /// A `go.mod` or `go.work` file.
    #[derive(Debug, PartialEq)]
    pub struct Manifest {
        module: Option<Box<str>>,
        /// Import paths and replacement directories; `None` denotes a nonlocal target.
        replaced: Vec<(Box<str>, Option<Box<str>>)>,
        /// Repository directories listed in workspace `use` directives.
        used: Vec<Box<str>>,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    Dir(Box<str>),
    Outside,
    /// Conflicting manifest entries.
    Unclear,
}

type Table = FxHashMap<Box<str>, Place>;

#[derive(Debug)]
pub struct Module {
    pub dir: Box<str>,
    /// Empty for unknown paths; imports and replacements then remain uncertain.
    pub path: Box<str>,
    replaced: Table,
    workspace: Option<usize>,
}

#[derive(Debug, Default)]
struct Workspace {
    dir: Box<str>,
    replaced: Table,
    modules: Table,
    /// Shared replacements from member modules, including conflicts.
    replaced_in_modules: Table,
}

#[derive(Debug, Default)]
pub struct Modules {
    pub all: Vec<Module>,
    by_dir: FxHashMap<Box<str>, usize>,
    workspaces: Vec<Workspace>,
    by_path: Table,
}

fn add_place(table: &mut Table, path: &str, place: Place) {
    let entry = table.entry(path.into());
    let known = entry.or_insert_with(|| place.clone());
    if *known != place {
        *known = Place::Unclear;
    }
}

fn replacements(manifest: Option<&Manifest>) -> Table {
    let mut table = Table::default();
    for (path, dir) in manifest.iter().flat_map(|manifest| &manifest.replaced) {
        let place = dir.clone().map_or(Place::Outside, Place::Dir);
        add_place(&mut table, path, place);
    }
    table
}

/// Rejects absolute paths and paths that escape the repository.
fn join(dir: &str, relative: &str) -> Option<Box<str>> {
    if relative.starts_with('/') {
        return None;
    }
    let mut parts = dir
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/").into())
}

pub(crate) fn below(dir: &str, rest: &str) -> Box<str> {
    match (dir, rest) {
        ("", rest) => rest.into(),
        (dir, "") => dir.into(),
        (dir, rest) => format!("{dir}/{rest}").into(),
    }
}

pub(crate) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Ancestors from the directory itself to the repository root.
fn around(dir: &str) -> impl Iterator<Item = &str> {
    let mut next = Some(dir);
    std::iter::from_fn(move || {
        let dir = next?;
        next = (!dir.is_empty()).then(|| parent(dir));
        Some(dir)
    })
}

/// Work allowance for scanning all path prefixes.
pub(crate) fn steps(path: &str) -> usize {
    let parts = path.bytes().filter(|byte| *byte == b'/').count() + 1;
    parts * (2 + path.len() / 16)
}

fn words(line: &str) -> Vec<&str> {
    let line = line.split("//").next().unwrap_or("");
    let words = line.split_whitespace();
    words
        .map(|word| word.trim_matches(['"', '`']))
        .filter(|word| !word.is_empty())
        .collect()
}

/// Reads module, use and replace directives until the work budget runs out.
pub(crate) fn manifest(path: &str, text: &str, spend: impl Fn(usize) -> bool) -> Manifest {
    let dir = parent(path);
    let mut manifest = Manifest {
        module: None,
        replaced: Vec::new(),
        used: Vec::new(),
    };
    let mut block = "";
    for line in text.lines() {
        if !spend(1 + (dir.len() + line.len()) / 16) {
            break;
        }
        let words = words(line);
        let (keyword, rest) = match words[..] {
            [")"] => {
                block = "";
                continue;
            }
            [keyword, "("] => {
                block = keyword;
                continue;
            }
            [] => continue,
            [keyword, ref rest @ ..] if block.is_empty() => (keyword, rest),
            ref rest => (block, rest),
        };
        match (keyword, rest) {
            ("module", [path]) => {
                manifest.module = (path.len() <= MAX_PATH).then(|| (*path).into());
            }
            ("use", [used]) => manifest.used.extend(join(dir, used)),
            ("replace", rest) => {
                let arrow = rest.iter().position(|word| *word == "=>");
                let Some((old, [_, new, ..])) = arrow.map(|at| rest.split_at(at)) else {
                    continue;
                };
                let Some(old) = old.first() else { continue };
                // Version-only replacements do not redirect the import path.
                if old == new {
                    continue;
                }
                let is_dir = matches!(new.split('/').next(), Some("." | ".."));
                let new = is_dir.then(|| join(dir, new)).flatten();
                let new = new.filter(|new| new.len() <= MAX_DIR);
                manifest.replaced.push(((*old).into(), new));
            }
            _ => {}
        }
    }
    manifest
}

/// Splits on component boundaries, longest module prefix first.
pub(crate) fn prefixes(path: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut end = Some(path.len());
    std::iter::from_fn(move || {
        let at = end?;
        end = path[..at].rfind('/');
        Some((&path[..at], path[at..].trim_start_matches('/')))
    })
}

/// Repository location or reason an import cannot resolve locally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Dir(Box<str>),
    /// Missing package in a local module, possibly generated.
    Missing,
    Outside,
    /// A local package is possible but not uniquely identifiable.
    Unclear,
}

impl Module {
    pub(crate) fn place_of<'d>(&self, dir: &'d str) -> &'d str {
        let rest = dir.strip_prefix(&*self.dir).unwrap_or(dir);
        rest.trim_start_matches('/')
    }
}

impl Modules {
    /// Indexes manifests, retaining `None` entries as unreadable module or workspace boundaries.
    pub(crate) fn new<'a>(
        manifests: impl Iterator<Item = (&'a str, Option<&'a Manifest>)>,
        spend: impl Fn(usize) -> bool,
    ) -> Self {
        let mut modules = Self::default();
        let mut used = Vec::new();
        for (path, manifest) in manifests {
            let dir = parent(path);
            let replaced = replacements(manifest);
            if path.ends_with("go.mod") {
                let path = manifest.and_then(|manifest| manifest.module.clone());
                let path = path.unwrap_or_default();
                modules.by_dir.insert(dir.into(), modules.all.len());
                if !path.is_empty() {
                    add_place(&mut modules.by_path, &path, Place::Dir(dir.into()));
                }
                modules.all.push(Module {
                    dir: dir.into(),
                    path,
                    replaced,
                    workspace: None,
                });
            } else {
                used.push(manifest.map(|manifest| &manifest.used[..]));
                modules.workspaces.push(Workspace {
                    dir: dir.into(),
                    replaced,
                    ..Workspace::default()
                });
            }
        }
        // Process outer workspaces first so the nearest ancestor wins.
        let mut used = used.into_iter().enumerate().collect::<Vec<_>>();
        used.sort_by_key(|(number, _)| modules.workspaces[*number].dir.len());
        for (number, used) in used {
            let workspace = &mut modules.workspaces[number];
            let is_around = |dir: &str| {
                let rest = dir.strip_prefix(&*workspace.dir);
                rest.is_some_and(|rest| {
                    workspace.dir.is_empty() || rest.is_empty() || rest.starts_with('/')
                })
            };
            let Some(used) = used else {
                // An unreadable workspace can replace any module below it.
                let below = modules
                    .all
                    .iter_mut()
                    .filter(|module| is_around(&module.dir));
                below.for_each(|module| module.path = "".into());
                continue;
            };
            for dir in used {
                let Some(module) = modules.by_dir.get(dir) else {
                    continue;
                };
                let module = &mut modules.all[*module];
                if is_around(dir) {
                    module.workspace = Some(number);
                }
                if !module.path.is_empty() {
                    let place = Place::Dir(dir.clone());
                    add_place(&mut workspace.modules, &module.path, place);
                }
                for (path, place) in &module.replaced {
                    // Exhausting the project budget invalidates all project links.
                    if !spend(2 + path.len() / 16) {
                        return modules;
                    }
                    let table = &mut workspace.replaced_in_modules;
                    add_place(table, path, place.clone());
                }
            }
        }
        modules
    }

    pub(crate) fn of_dir(&self, dir: &str) -> Option<usize> {
        around(dir).find_map(|dir| self.by_dir.get(dir)).copied()
    }

    /// Module-relative path when the module name is unknown.
    pub(crate) fn in_nameless<'d>(&self, dir: &'d str) -> Option<&'d str> {
        let module = &self.all[self.of_dir(dir)?];
        module.path.is_empty().then(|| module.place_of(dir))
    }

    /// Standard library root when indexing the Go repository itself.
    pub(crate) fn standard_library(&self) -> Option<&str> {
        match self.by_path.get("std")? {
            Place::Dir(dir) => Some(dir),
            _ => None,
        }
    }

    /// Resolves imports against local packages, workspace replacements and vendor copies.
    /// A matching repository module can stand in for a release the build would download.
    /// Exhausted lookup budgets leave the import open.
    pub(crate) fn find(
        &self,
        module: Option<usize>,
        path: &str,
        is_package: impl Fn(&str) -> bool,
        spend: impl Fn(usize) -> bool,
    ) -> Location {
        if path.is_empty() {
            return Location::Outside;
        }
        // Charge for all path prefixes in each lookup table.
        if path.len() > MAX_PATH || !spend(5 * steps(path)) {
            return Location::Unclear;
        }
        let Some(own) = module.map(|number| &self.all[number]) else {
            return self.find_without_module(path, is_package);
        };
        // An unknown module path also makes replacement lookup unreliable.
        if own.path.is_empty() {
            return Location::Unclear;
        }
        let workspace = own.workspace.map(|number| &self.workspaces[number]);
        // A nested module can own the directory instead of this module.
        let look = |dir: &str, rest: &str| {
            let package = below(dir, rest);
            if !spend(steps(&package) + steps(dir)) {
                return Some(Location::Unclear);
            }
            let is_owned = self.of_dir(&package).is_none_or(|module| {
                let module = &self.all[module];
                around(dir).any(|dir| *dir == *module.dir)
            });
            is_owned.then(|| match is_package(&package) {
                true => Location::Dir(package),
                false => Location::Missing,
            })
        };
        // Prefer the longest matching module prefix in each table.
        let look_up = |table: &Table| {
            let mut starts = prefixes(path).filter(|_| !table.is_empty());
            let (place, rest) = starts.find_map(|(start, rest)| Some((table.get(start)?, rest)))?;
            match place {
                Place::Dir(dir) => look(dir, rest),
                Place::Outside => Some(Location::Outside),
                Place::Unclear => Some(Location::Unclear),
            }
        };

        let rest = path.strip_prefix(&*own.path);
        let rest = rest.filter(|rest| rest.is_empty() || rest.starts_with('/'));
        let in_own = rest.and_then(|rest| look(&own.dir, rest.trim_start_matches('/')));
        let in_workspace = || look_up(&workspace?.modules);
        let mut is_missing = false;
        for found in std::iter::once(in_own).chain(std::iter::once_with(in_workspace)) {
            match found {
                Some(Location::Missing) => is_missing = true,
                Some(found) => return found,
                None => {}
            }
        }
        // A local replacement takes precedence over vendored code when the package exists.
        let replaced = match workspace {
            Some(workspace) => {
                look_up(&workspace.replaced).or_else(|| look_up(&workspace.replaced_in_modules))
            }
            None => look_up(&own.replaced),
        };
        match replaced {
            None | Some(Location::Missing | Location::Outside) => {}
            Some(found) => return found,
        }
        // Search ancestor vendor directories before the workspace fallback.
        let around = around(&own.dir);
        for dir in around.chain(workspace.map(|workspace| &*workspace.dir)) {
            if !spend(4 + (dir.len() + path.len()) / 16) {
                return Location::Unclear;
            }
            let vendor = below(dir, &format!("vendor/{path}"));
            if is_package(&vendor) {
                return Location::Dir(vendor);
            }
        }
        match replaced.or_else(|| look_up(&self.by_path)) {
            None if is_missing => Location::Missing,
            None => Location::Outside,
            Some(found) => found,
        }
    }

    fn find_without_module(&self, path: &str, is_package: impl Fn(&str) -> bool) -> Location {
        let vendor = format!("vendor/{path}");
        if is_package(&vendor) {
            return Location::Dir(vendor.into());
        }
        // Without the GOPATH prefix, a matching suffix need not identify the local directory.
        let starts = path.match_indices('/').map(|(at, _)| &path[at + 1..]);
        match std::iter::once(path).chain(starts).any(is_package) {
            true => Location::Unclear,
            false => Location::Outside,
        }
    }
}

/// Candidate external package names inferred from versioned or prefixed import paths.
pub(crate) fn likely_names(path: &str) -> Vec<Name> {
    let is_version = |part: &str| {
        let digits = part.strip_prefix('v').unwrap_or("");
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    };
    if path.len() > MAX_PATH {
        return Vec::new();
    }
    let mut parts = path.rsplit('/');
    let mut last = parts.next().unwrap_or("");
    if is_version(last) {
        last = parts.next().unwrap_or(last);
    }
    if let Some((before, version)) = last.rsplit_once('.')
        && is_version(version)
    {
        last = before;
    }
    let name = |last: &str| {
        let letters = last.chars();
        let letters = letters.filter(|letter| letter.is_alphanumeric() || *letter == '_');
        Name::of(&letters.collect::<String>())
    };
    let short = last.strip_prefix("go-").unwrap_or(last);
    let ends = ["-go", ".go", "-golang"];
    let short = ends
        .iter()
        .find_map(|end| short.strip_suffix(end))
        .unwrap_or(short);
    // Either component of a hyphenated path may be the package name.
    let words = last.split(['-', '.']).map(Name::of);
    let mut names = vec![name(last), name(short)];
    names.extend(words);
    names.retain(|name| !name.is_blank());
    names.sort_unstable();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: &[(&str, &str)] = &[
        (
            "go.mod",
            "module example.com/app // the app\nrequire example.com/lib v1.0.0\n",
        ),
        (
            "go.work",
            "use (\n\t.\n\t./tools\n)\nreplace example.com/old v1 => ./third/old\n",
        ),
        ("lib/go.mod", "module \"example.com/lib\"\n"),
        (
            "tools/go.mod",
            "module example.com/app/tools\nreplace example.com/far => ../../far\n",
        ),
        (
            "x/go.mod",
            "module example.com/x\nreplace (\n\texample.com/lib => ../fork\n)\n",
        ),
    ];

    #[test]
    fn an_import_path_leads_to_the_directory_that_a_build_takes() {
        let mut texts = FILES.to_vec();
        texts.sort_unstable();
        let manifests = texts
            .iter()
            .map(|(path, text)| (*path, manifest(path, text, |_| true)));
        let manifests = manifests.collect::<Vec<_>>();
        let manifests = manifests
            .iter()
            .map(|(path, manifest)| (*path, Some(manifest)));
        let modules = Modules::new(manifests, |_| true);
        let packages = [
            "",
            "api",
            "lib/net",
            "tools/gen",
            "third/old/a",
            "fork/net",
            "vendor/example.com/v",
        ];
        let find = |from: &str, path: &str| {
            let is_package = |dir: &str| packages.contains(&dir);
            let found = modules.find(modules.of_dir(from), path, is_package, |_| true);
            match found {
                Location::Dir(dir) => dir.into_string(),
                other => format!("{other:?}"),
            }
        };
        assert_eq!(find("api", "example.com/app"), "");
        assert_eq!(find("", "example.com/app/api"), "api");
        assert_eq!(find("", "example.com/app/gone"), "Missing");
        assert_eq!(find("", "example.com/app/tools/gen"), "tools/gen");
        assert_eq!(find("", "example.com/old/a"), "third/old/a");
        assert_eq!(find("lib", "example.com/old/a"), "Outside");
        assert_eq!(find("", "example.com/v"), "vendor/example.com/v");
        assert_eq!(find("lib", "example.com/v"), "vendor/example.com/v");
        assert_eq!(find("", "example.com/lib/net"), "lib/net");
        assert_eq!(find("x", "example.com/lib/net"), "fork/net");
        assert_eq!(find("tools", "example.com/far"), "Outside");
        assert_eq!(find("", "example.com/library"), "Outside");
    }

    #[test]
    fn names_of_packages_from_outside_are_guessed_from_their_path() {
        let is_likely = |path: &str, name: &str| likely_names(path).contains(&Name::of(name));
        assert!(is_likely("gopkg.in/yaml.v3", "yaml"));
        assert!(is_likely("github.com/x/go-y/v2", "y"));
        assert!(is_likely("github.com/nats-io/nats.go", "nats"));
        assert!(!is_likely("github.com/x/go-y/v2", "x"));
    }
}
