//! Cargo target discovery, workspace inheritance and feature activation from manifests.
//! Models local paths, renames and patches using Cargo Book rules without running Cargo
//! or fetching dependencies. External crates are known only by name.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::cfg::{Flags, Removal};
use crate::toml::{self, Table, Value, get};
use crate::work::Work;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TargetKind {
    Lib,
    Bin,
    Example,
    Test,
    Bench,
    Build,
    /// Standalone file outside discovered targets, e.g. a compile-fail test input.
    Loose,
}

impl TargetKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Lib => "lib",
            Self::Bin => "bin",
            Self::Example => "example",
            Self::Test => "test",
            Self::Bench => "bench",
            Self::Build => "build",
            Self::Loose => "file",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub kind: TargetKind,
    /// Rust identifier, not necessarily the package name.
    pub name: String,
    pub root: String,
    pub package: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Package {
    pub name: String,
    /// Empty for a manifest at the repository root.
    pub directory: String,
    pub edition: u16,
    pub flags: Flags,
    /// Keyed by the crate name visible to Rust code.
    pub dependencies: BTreeMap<String, Dependency>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Dependency {
    /// Library of another repository package.
    Package(usize),
    External,
}

/// Crate roots and dependencies for module resolution. The default workspace
/// accepts standalone build rules without Rust's implicit dependencies.
#[derive(Debug, Default)]
pub struct Workspace {
    pub(crate) packages: Vec<Package>,
    pub(crate) targets: Vec<Target>,
    /// Map logical module paths to indexed repository paths. Child lookup uses
    /// the link path without creating a second document for the target.
    pub source_links: BTreeMap<String, String>,
    /// Rust's extern prelude and package-wide dependencies. Standalone build
    /// rules expose only their explicit edges.
    pub(crate) implicit_rust_deps: bool,
}

impl Workspace {
    /// Register a library or binary. Both `directory` and the `root` source file
    /// are repository-relative. Dependencies map visible crate names to library
    /// rules by zero-based insertion index, counting binaries too. Forward references
    /// are allowed.
    pub fn add_crate(
        &mut self,
        directory: String,
        name: String,
        root: String,
        is_library: bool,
        dependencies: BTreeMap<String, usize>,
    ) {
        self.targets.push(Target {
            kind: if is_library {
                TargetKind::Lib
            } else {
                TargetKind::Bin
            },
            name: name.clone(),
            root,
            package: self.packages.len(),
        });
        self.packages.push(Package {
            directory,
            name,
            edition: 2021,
            dependencies: dependencies
                .into_iter()
                .map(|(name, id)| (name, Dependency::Package(id)))
                .collect(),
            ..Package::default()
        });
    }
}

struct Manifest {
    directory: String,
    table: Table,
}

struct Edge {
    from: usize,
    /// Manifest key, which may be a rename.
    key: String,
    /// Local package index, absent for external dependencies.
    to: Option<usize>,
    features: Vec<String>,
    is_optional: bool,
}

/// Discover targets from sorted repository paths. Only manifests require text reads.
pub(crate) fn read_workspace<T: AsRef<str>>(
    files: &[String],
    read: impl Fn(&str) -> Option<T>,
    work: &Work,
) -> Workspace {
    let known = files.iter().map(String::as_str).collect::<HashSet<_>>();
    let manifests = files
        .iter()
        .filter(|path| file_name(path) == "Cargo.toml")
        .filter_map(|path| {
            Some(Manifest {
                directory: parent(path).to_owned(),
                table: toml::parse(read(path)?.as_ref()),
            })
        })
        .collect::<Vec<_>>();
    let roots = manifests
        .iter()
        .filter(|manifest| manifest.table.contains_key("workspace"))
        .map(|manifest| {
            let patches = patched_paths(&manifest.table);
            (manifest.directory.as_str(), (&manifest.table, patches))
        })
        .collect::<HashMap<_, _>>();
    let members = manifests
        .iter()
        .filter(|manifest| get(&manifest.table, &["package", "name"]).is_some())
        .collect::<Vec<_>>();
    let number_by_directory = members
        .iter()
        .enumerate()
        .map(|(number, manifest)| (manifest.directory.as_str(), number))
        .collect::<HashMap<_, _>>();

    let mut workspace = Workspace {
        implicit_rust_deps: true,
        ..Workspace::default()
    };
    let mut edges = Vec::new();
    for (number, manifest) in members.iter().enumerate() {
        let root = ancestors(&manifest.directory).find_map(|at| Some((at, roots.get(at)?)));
        let inherited = |section: &str, key: &str| {
            let own = get(&manifest.table, &[section, key])?;
            match own.as_table().and_then(|own| own.get("workspace")) {
                Some(_) => get(root?.1.0, &["workspace", section, key]),
                None => Some(own),
            }
        };
        let name = get(&manifest.table, &["package", "name"]).and_then(Value::as_text);
        let edition = inherited("package", "edition").and_then(Value::as_text);
        let mut package = Package {
            name: name.unwrap_or_default().to_owned(),
            directory: manifest.directory.clone(),
            edition: edition.and_then(|text| text.parse().ok()).unwrap_or(2015),
            ..Package::default()
        };
        let first = workspace.targets.len();
        add_targets(
            manifest,
            number,
            &package.name,
            files,
            &known,
            &mut workspace.targets,
        );
        let mut own_targets = workspace.targets[first..].iter();
        package.flags.has_build_script = own_targets.any(|target| target.kind == TargetKind::Build);
        for (key, own) in dependency_entries(&manifest.table) {
            let own_table = own.as_table();
            let is_inherited = own_table.is_some_and(|own| own.contains_key("workspace"));
            let (base, entry) = match root {
                Some((at, (root, _))) if is_inherited => {
                    (at, get(root, &["workspace", "dependencies", key]))
                }
                _ => (manifest.directory.as_str(), Some(own)),
            };
            let table = entry.and_then(Value::as_table);
            let field = |name| table.and_then(|table| table.get(name));
            let package_name = field("package").and_then(Value::as_text);
            let path = field("path").and_then(Value::as_text);
            // Charge inherited lists per member, not just once at the workspace root.
            let listed = [table, own_table]
                .into_iter()
                .flatten()
                .filter_map(|table| table.get("features"))
                .map(|list| list.as_array().len());
            if !work.spend(16 * listed.sum::<usize>() + path.map_or(0, str::len)) {
                break;
            }
            let directory = path.map(|path| join(base, path)).or_else(|| {
                let (at, (_, patches)) = root?;
                Some(join(at, patches.get(package_name.unwrap_or(key))?))
            });
            let to = directory.and_then(|at| number_by_directory.get(at.as_str()).copied());
            let mut ident = ident(key);
            if let Some(to) = to
                && package_name.is_none()
            {
                ident = library_name(&members[to].table).unwrap_or(ident);
            }
            let written = |name| {
                let tables = [table, own_table].into_iter().flatten();
                tables.filter_map(move |table| table.get(name))
            };
            let features = written("features").flat_map(Value::as_array);
            edges.push(Edge {
                from: number,
                key: key.to_owned(),
                to,
                features: features
                    .filter_map(Value::as_text)
                    .map(str::to_owned)
                    .collect(),
                is_optional: written("optional").any(|value| *value == Value::Bool(true)),
            });
            let dependency = to.map_or(Dependency::External, Dependency::Package);
            // Prefer a local package if regular and development dependency keys overlap.
            if dependency != Dependency::External || !package.dependencies.contains_key(&ident) {
                package.dependencies.insert(ident, dependency);
            }
        }
        workspace.packages.push(package);
    }
    let features = Features::new(&members, &edges, work);
    features.turn_on(&mut workspace.packages);
    features.add_others(&mut workspace.packages);
    workspace
        .targets
        .sort_by_key(|target| (target.package, target.kind));
    workspace
}

fn dependency_entries(table: &Table) -> impl Iterator<Item = (&str, &Value)> {
    let platforms = table.get("target").and_then(Value::as_table);
    let platforms = platforms
        .into_iter()
        .flat_map(|platforms| platforms.values());
    std::iter::once(table)
        .chain(platforms.filter_map(Value::as_table))
        .flat_map(|table| {
            ["dependencies", "dev-dependencies", "build-dependencies"]
                .into_iter()
                .filter_map(|section| table.get(section)?.as_table())
        })
        .flat_map(|section| section.iter().map(|(key, value)| (key.as_str(), value)))
}

/// Workspace `[patch]` paths keyed by package name.
fn patched_paths(root: &Table) -> HashMap<&str, &str> {
    let mut paths = HashMap::new();
    let sources = root.get("patch").and_then(Value::as_table);
    for source in sources.into_iter().flat_map(|sources| sources.values()) {
        for (key, entry) in source.as_table().into_iter().flatten() {
            let field = |name| entry.as_table()?.get(name)?.as_text();
            if let Some(path) = field("path") {
                let name = field("package").unwrap_or(key);
                paths.entry(name).or_insert(path);
            }
        }
    }
    paths
}

/// Feature and dependency switches are distinct even when their names match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Switch<'a> {
    Feature(usize, &'a str),
    Dependency(usize, &'a str),
}

/// Cargo feature graph, including optional dependencies and weak feature edges.
struct Features<'a> {
    members: &'a [&'a Manifest],
    edges: &'a [Edge],
    /// One key can occur in multiple dependency tables.
    by_key: HashMap<(usize, &'a str), Vec<&'a Edge>>,
    /// Explicit `dep:key` references suppress the implicit feature of that name.
    hidden: HashSet<(usize, &'a str)>,
    work: &'a Work,
}

impl<'a> Features<'a> {
    fn new(members: &'a [&'a Manifest], edges: &'a [Edge], work: &'a Work) -> Self {
        let mut features = Self {
            members,
            edges,
            by_key: HashMap::new(),
            hidden: HashSet::new(),
            work,
        };
        for edge in edges {
            let same = features.by_key.entry((edge.from, &edge.key));
            same.or_default().push(edge);
        }
        for package in 0..members.len() {
            for (_, list) in features.of_package(package) {
                let written = list.as_array().iter().filter_map(Value::as_text);
                let keys = written.filter_map(|written| written.strip_prefix("dep:"));
                features.hidden.extend(keys.map(|key| (package, key)));
            }
        }
        features
    }

    fn of_package(
        &self,
        package: usize,
    ) -> impl Iterator<Item = (&'a String, &'a Value)> + use<'a> {
        let table = self.members[package].table.get("features");
        table.and_then(Value::as_table).into_iter().flatten()
    }

    fn list(&self, package: usize, name: &str) -> Option<&'a [Value]> {
        let list = get(&self.members[package].table, &["features", name])?;
        Some(list.as_array())
    }

    fn edges(&self, package: usize, key: &'a str) -> &[&'a Edge] {
        let same = self.by_key.get(&(package, key));
        same.map_or(&[], Vec::as_slice)
    }

    /// Optional dependencies expose an implicit feature unless hidden by `dep:key`.
    fn is_implicit(&self, package: usize, key: &'a str) -> bool {
        let mut edges = self.edges(package, key).iter();
        edges.any(|edge| edge.is_optional) && !self.hidden.contains(&(package, key))
    }

    /// Report direct activations and any prerequisite, e.g. `key` for `key?/feature`.
    fn follow(&self, switch: Switch<'a>, mut add: impl FnMut(Switch<'a>, Option<Switch<'a>>)) {
        let mut add = |found: Switch<'a>, condition| {
            let (Switch::Feature(_, name) | Switch::Dependency(_, name)) = found;
            // Charge each activation edge, including repeated long feature names.
            if self.work.spend(8 + name.len() / 8) {
                add(found, condition);
            }
        };
        let (package, name) = match switch {
            Switch::Feature(package, name) => (package, name),
            Switch::Dependency(package, key) => {
                for edge in self.edges(package, key) {
                    for name in edge.to.iter().flat_map(|_| &edge.features) {
                        add(Switch::Feature(edge.to.unwrap_or(package), name), None);
                    }
                }
                return;
            }
        };
        let Some(list) = self.list(package, name) else {
            if self.is_implicit(package, name) {
                add(Switch::Dependency(package, name), None);
            }
            return;
        };
        for written in list.iter().filter_map(Value::as_text) {
            if let Some(key) = written.strip_prefix("dep:") {
                add(Switch::Dependency(package, key), None);
                continue;
            }
            let Some((key, feature)) = written.split_once('/') else {
                add(Switch::Feature(package, written), None);
                continue;
            };
            let weak = key.strip_suffix('?');
            let key = weak.unwrap_or(key);
            let dependency = Switch::Dependency(package, key);
            if weak.is_none() {
                add(dependency, None);
                // A strong `gif/fast` edge can also activate the local `gif` feature.
                let edges = self.edges(package, key);
                if self.is_implicit(package, key)
                    || self.list(package, key).is_some()
                        && edges.iter().any(|edge| edge.is_optional)
                {
                    add(Switch::Feature(package, key), None);
                }
            }
            for to in self.edges(package, key).iter().filter_map(|edge| edge.to) {
                add(Switch::Feature(to, feature), weak.map(|_| dependency));
            }
        }
    }

    /// Seed workspace-wide activation with every package's defaults and required dependencies.
    fn turn_on(&self, packages: &mut [Package]) {
        let defaults = (0..packages.len()).map(|package| Switch::Feature(package, "default"));
        let needed = self.edges.iter().filter(|edge| !edge.is_optional);
        let needed = needed.map(|edge| Switch::Dependency(edge.from, &edge.key));
        let mut waiting = defaults.chain(needed).collect::<Vec<_>>();
        // Process each switch once, including cyclic activation chains.
        let mut is_on = HashSet::new();
        let mut on_condition = HashMap::<_, Vec<_>>::new();
        while let Some(switch) = waiting.pop() {
            if !is_on.insert(switch) {
                continue;
            }
            if let Switch::Feature(package, name) = switch {
                packages[package].flags.features.insert(name.to_owned());
            }
            waiting.extend(on_condition.remove(&switch).into_iter().flatten());
            self.follow(switch, |found, condition| match condition {
                Some(condition) if !is_on.contains(&condition) => {
                    on_condition.entry(condition).or_default().push(found);
                }
                _ => waiting.push(found),
            });
        }
    }

    /// Propagate transitive activation masks back to disabled features for `cfg` lookup.
    fn add_others(&self, packages: &mut [Package]) {
        let mut turned_on_by = HashMap::<_, Vec<_>>::new();
        let mut waiting = Vec::new();
        for (package, member) in self.members.iter().enumerate() {
            for (name, _) in self.of_package(package) {
                let flags = &mut packages[package].flags;
                if flags.features.contains(name) {
                    continue;
                }
                let own = Removal::of_feature(&member.directory, name);
                flags.other_features.insert(name.clone(), own);
                let switch = Switch::Feature(package, name);
                waiting.push((package, name.as_str()));
                let mut add = |found| {
                    let by = turned_on_by.entry(found).or_default();
                    by.push((package, name.as_str()));
                };
                self.follow(switch, |found, _| match found {
                    Switch::Feature(..) => add(found),
                    Switch::Dependency(..) => self.follow(found, |found, _| add(found)),
                });
            }
        }
        // Monotone bit unions converge even for cyclic feature dependencies.
        while let Some((package, name)) = waiting.pop() {
            let own = packages[package].flags.other_features.get(name).copied();
            let own = own.unwrap_or_default();
            let by = turned_on_by.get(&Switch::Feature(package, name));
            for (other, name) in by.into_iter().flatten() {
                if let Some(all) = packages[*other].flags.other_features.get_mut(*name)
                    && all.and(own) != *all
                {
                    *all = all.and(own);
                    waiting.push((*other, *name));
                }
            }
        }
    }
}

fn library_name(table: &Table) -> Option<String> {
    let name = get(table, &["lib", "name"]).or_else(|| get(table, &["package", "name"]));
    name.and_then(Value::as_text).map(ident)
}

fn add_targets(
    manifest: &Manifest,
    package: usize,
    package_name: &str,
    files: &[String],
    known: &HashSet<&str>,
    targets: &mut Vec<Target>,
) {
    let directory = manifest.directory.as_str();
    let mut roots = HashSet::new();
    let mut add = |kind, name: &str, root: String| {
        if known.contains(root.as_str()) && roots.insert((kind as u8, root.clone())) {
            targets.push(Target {
                kind,
                name: ident(name),
                root,
                package,
            });
        }
    };
    let written = |section: &str| get(&manifest.table, &["package", section]);
    let library = manifest.table.get("lib").and_then(Value::as_table);
    let library_path = library.and_then(|library| library.get("path"));
    let library_path = library_path
        .and_then(Value::as_text)
        .unwrap_or("src/lib.rs");
    let library_name = library_name(&manifest.table).unwrap_or_default();
    add(
        TargetKind::Lib,
        &library_name,
        join(directory, library_path),
    );

    for (kind, section, auto, folder) in [
        (TargetKind::Bin, "bin", "autobins", "src/bin"),
        (TargetKind::Example, "example", "autoexamples", "examples"),
        (TargetKind::Test, "test", "autotests", "tests"),
        (TargetKind::Bench, "bench", "autobenches", "benches"),
    ] {
        let listed = manifest.table.get(section);
        for entry in listed.into_iter().flat_map(Value::as_array) {
            let field = |name| entry.as_table()?.get(name)?.as_text();
            let Some(name) = field("name") else { continue };
            if let Some(path) = field("path") {
                add(kind, name, join(directory, path));
                continue;
            }
            add(kind, name, join(directory, &format!("{folder}/{name}.rs")));
            add(
                kind,
                name,
                join(directory, &format!("{folder}/{name}/main.rs")),
            );
        }
        if written(auto) == Some(&Value::Bool(false)) {
            continue;
        }
        if kind == TargetKind::Bin {
            add(kind, package_name, join(directory, "src/main.rs"));
        }
        let folder = join(directory, folder) + "/";
        let first = files.partition_point(|path| path.as_str() < folder.as_str());
        for path in files[first..]
            .iter()
            .take_while(|path| path.starts_with(&folder))
        {
            let inside = &path[folder.len()..];
            let name = match inside.split_once('/') {
                None => inside.strip_suffix(".rs"),
                Some((name, "main.rs")) => Some(name),
                Some(_) => None,
            };
            if let Some(name) = name {
                add(kind, name, path.clone());
            }
        }
    }
    let build = written("build")
        .and_then(Value::as_text)
        .unwrap_or("build.rs");
    add(
        TargetKind::Build,
        "build_script_build",
        join(directory, build),
    );
}

/// Cargo names use hyphens where Rust identifiers use underscores.
fn ident(name: &str) -> String {
    name.replace('-', "_")
}

pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The repository root has an empty directory name.
pub(crate) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn ancestors(directory: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(directory), |at| (!at.is_empty()).then(|| parent(at)))
}

/// Normalize paths lexically. Retain leading `..` or `/` so out-of-repository paths
/// cannot match repository-relative source names.
pub(crate) fn join(directory: &str, path: &str) -> String {
    let is_absolute = path.starts_with(['/', '\\']);
    let directory = if is_absolute { "/" } else { directory };
    let mut parts = Vec::new();
    for part in directory.split('/').chain(path.split(['/', '\\'])) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    let root = if directory.starts_with('/') { "/" } else { "" };
    root.to_owned() + &parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_that_leave_the_repository_do_not_lead_back_into_it() {
        for (directory, path, joined) in [
            ("app/src", "../core/./lib.rs", "app/core/lib.rs"),
            ("app", "../../util", "../util"),
            ("../util", "../other", "../other"),
            ("app", "/util/src", "/util/src"),
            ("/util", "a.rs", "/util/a.rs"),
        ] {
            assert_eq!(join(directory, path), joined);
        }
    }

    #[test]
    fn targets_dependencies_and_features_follow_the_manifests() {
        let texts = HashMap::from([
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"app\", \"core\"]\n[workspace.package]\nedition = \"2024\"\n\
                 [workspace.dependencies]\nshop-core = { path = \"core\", features = [\"extra\"] }\n\
                 [patch.crates-io]\npatched = { path = \"patched\" }",
            ),
            (
                "app/Cargo.toml",
                "[package]\nname = \"my-app\"\nedition.workspace = true\n[dependencies]\n\
                 shop-core.workspace = true\nold = { package = \"patched\", version = \"1\" }\nserde = \"1\"\n\
                 weak = { package = \"patched\", version = \"1\", optional = true }\n\
                 [features]\ndefault = [\"fast\"]\nfast = [\"shop-core/simd\", \"weak?/unwanted\"]\nslow = []\n\
                 [[bin]]\nname = \"tool\"\npath = \"cmd/tool.rs\"",
            ),
            (
                "core/Cargo.toml",
                "[package]\nname = \"shop-core\"\n[lib]\nname = \"shop\"\n[dependencies]\nx = { path = \"../patched\", optional = true }\n\
                 [features]\nextra = [\"dep:x\", \"x?/wanted\"]\nx = []\nsimd = []\nunused = []",
            ),
            (
                "patched/Cargo.toml",
                "[package]\nname = \"patched\"\nautotests = false\n[features]\nwanted = []\nunwanted = []",
            ),
        ]);
        let mut files = [
            "app/build.rs",
            "app/cmd/tool.rs",
            "app/src/bin/multi/main.rs",
            "app/src/bin/multi/other.rs",
            "app/src/bin/one.rs",
            "app/src/main.rs",
            "app/tests/common/mod.rs",
            "app/tests/it.rs",
            "core/src/lib.rs",
            "patched/src/lib.rs",
            "patched/tests/skipped.rs",
        ]
        .map(str::to_owned)
        .to_vec();
        files.extend(texts.keys().map(|path| (*path).to_owned()));
        files.sort();
        let read = |path: &str| texts.get(path).map(|text| (*text).to_owned());
        let workspace = read_workspace(&files, read, &Work::new(10_000));

        let targets = workspace.targets.iter();
        let targets = targets
            .map(|target| format!("{} {} {}", target.kind.name(), target.name, target.root))
            .collect::<Vec<_>>();
        assert_eq!(
            targets,
            [
                "bin tool app/cmd/tool.rs",
                "bin my_app app/src/main.rs",
                "bin multi app/src/bin/multi/main.rs",
                "bin one app/src/bin/one.rs",
                "test it app/tests/it.rs",
                "build build_script_build app/build.rs",
                "lib shop core/src/lib.rs",
                "lib patched patched/src/lib.rs",
            ]
        );
        let packages = <&[Package; 3]>::try_from(&workspace.packages[..]);
        let [app, core, patched] = packages.expect("there are three packages");
        assert_eq!((app.edition, core.edition), (2024, 2015));
        assert_eq!(app.dependencies["shop"], Dependency::Package(1));
        assert_eq!(app.dependencies["old"], Dependency::Package(2));
        assert_eq!(app.dependencies["serde"], Dependency::External);
        let on = |package: &Package| {
            package
                .flags
                .features
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(on(app), "default fast");
        // `dep:x` does not turn on the feature `x`.
        assert_eq!(on(core), "default extra simd");
        // `weak?/unwanted` counts only if something else turns on `weak`.
        assert_eq!(on(patched), "default wanted");
    }
}
