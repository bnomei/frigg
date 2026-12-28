//! Finds the crates of a repository from its Cargo manifests.
//!
//! Follows the Cargo book: target discovery, inheritance from the workspace, path dependencies with
//! renames and patches, and which features a build of the whole workspace turns on. Nothing is
//! downloaded and Cargo does not run, so dependencies outside the repository are only known by name.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::cfg::{Flags, Removal};
use crate::toml::{self, Table, Value, get};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TargetKind {
    Lib,
    Bin,
    Example,
    Test,
    Bench,
    Build,
    /// A file that belongs to no other target, such as an input of a compile-fail test.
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

/// A crate that Cargo would build.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub kind: TargetKind,
    /// Name of the crate in code.
    pub name: String,
    /// Path of the root file.
    pub root: String,
    pub package: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Package {
    pub name: String,
    /// Directory of the manifest, empty for the root of the repository.
    pub directory: String,
    pub edition: u16,
    pub flags: Flags,
    /// Names that code can use for other crates.
    pub dependencies: BTreeMap<String, Dependency>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Dependency {
    /// The library of another package of the repository.
    Package(usize),
    External,
}

#[derive(Debug, Default)]
pub(crate) struct Workspace {
    pub packages: Vec<Package>,
    pub targets: Vec<Target>,
}

struct Manifest {
    directory: String,
    table: Table,
}

struct Edge {
    from: usize,
    to: usize,
    /// Key of the dependency in the manifest.
    key: String,
    features: Vec<String>,
}

/// Reads the workspace. `files` are all paths of the repository that matter, sorted, and `read`
/// returns the text of one of them.
pub(crate) fn read_workspace(files: &[String], read: impl Fn(&str) -> Option<String>) -> Workspace {
    let known = files.iter().map(String::as_str).collect::<HashSet<_>>();
    let manifests = files
        .iter()
        .filter(|path| file_name(path) == "Cargo.toml")
        .filter_map(|path| {
            Some(Manifest {
                directory: parent(path).to_owned(),
                table: toml::parse(&read(path)?),
            })
        })
        .collect::<Vec<_>>();
    let roots = manifests
        .iter()
        .filter(|manifest| manifest.table.contains_key("workspace"))
        .map(|manifest| (manifest.directory.as_str(), &manifest.table))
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

    let mut workspace = Workspace::default();
    let mut edges = Vec::new();
    for (number, manifest) in members.iter().enumerate() {
        let root = ancestors(&manifest.directory).find_map(|at| Some((at, *roots.get(at)?)));
        let inherited = |section: &str, key: &str| {
            let own = get(&manifest.table, &[section, key])?;
            match own.as_table().and_then(|own| own.get("workspace")) {
                Some(_) => get(root?.1, &["workspace", section, key]),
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
        add_targets(
            manifest,
            number,
            &package.name,
            files,
            &known,
            &mut workspace.targets,
        );
        let mut own_targets = workspace
            .targets
            .iter()
            .filter(|target| target.package == number);
        package.flags.has_build_script = own_targets.any(|target| target.kind == TargetKind::Build);
        for (key, own) in dependency_entries(&manifest.table) {
            let own_table = own.as_table();
            let is_inherited = own_table.is_some_and(|own| own.contains_key("workspace"));
            let (base, entry) = match root {
                Some((at, root)) if is_inherited => {
                    (at, get(root, &["workspace", "dependencies", key]))
                }
                _ => (manifest.directory.as_str(), Some(own)),
            };
            let table = entry.and_then(Value::as_table);
            let field = |name| table.and_then(|table| table.get(name));
            let package_name = field("package").and_then(Value::as_text);
            let path = field("path").and_then(Value::as_text);
            let directory = path.map(|path| join(base, path)).or_else(|| {
                let (at, root) = root?;
                patched_path(root, package_name.unwrap_or(key)).map(|path| join(at, path))
            });
            let to = directory.and_then(|at| number_by_directory.get(at.as_str()).copied());
            let mut ident = ident(key);
            if let Some(to) = to {
                if package_name.is_none() {
                    ident = library_name(&members[to].table).unwrap_or(ident);
                }
                let features = [table, own_table].into_iter().flatten();
                let features = features.filter_map(|table| table.get("features"));
                let features = features
                    .flat_map(Value::as_array)
                    .filter_map(Value::as_text);
                edges.push(Edge {
                    from: number,
                    to,
                    key: key.to_owned(),
                    features: features.map(str::to_owned).collect(),
                });
            }
            let dependency = to.map_or(Dependency::External, Dependency::Package);
            // The same key can be an ordinary and a development dependency.
            if dependency != Dependency::External || !package.dependencies.contains_key(&ident) {
                package.dependencies.insert(ident, dependency);
            }
        }
        workspace.packages.push(package);
    }
    let edges = Edges::new(edges);
    turn_on_features(&mut workspace.packages, &members, &edges);
    add_other_features(&mut workspace.packages, &members, &edges);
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

fn patched_path<'t>(root: &'t Table, package: &str) -> Option<&'t str> {
    let sources = root.get("patch")?.as_table()?;
    sources.values().find_map(|source| {
        source.as_table()?.iter().find_map(|(key, entry)| {
            let entry = entry.as_table()?;
            let name = entry.get("package").and_then(Value::as_text);
            (name.unwrap_or(key) == package).then(|| entry.get("path")?.as_text())?
        })
    })
}

/// Dependencies between packages of the repository.
struct Edges {
    all: Vec<Edge>,
    /// Packages by the one that depends on them and the key in its manifest.
    by_key: HashMap<(usize, String), Vec<usize>>,
}

impl Edges {
    fn new(all: Vec<Edge>) -> Self {
        let mut by_key = HashMap::<_, Vec<_>>::new();
        for edge in &all {
            let key = (edge.from, edge.key.clone());
            by_key.entry(key).or_default().push(edge.to);
        }
        Self { all, by_key }
    }

    /// The features that `written` in a list of features of a package stands for.
    fn features(&self, package: usize, written: &str) -> Vec<(usize, String)> {
        match written.split_once('/') {
            Some((key, feature)) => {
                let key = (package, key.trim_end_matches('?').to_owned());
                let asked = self.by_key.get(&key).into_iter().flatten();
                asked.map(|to| (*to, feature.to_owned())).collect()
            }
            None => {
                let name = written.strip_prefix("dep:").unwrap_or(written);
                vec![(package, name.to_owned())]
            }
        }
    }
}

/// Collects the features that are not turned on, and what each of them turns on.
fn add_other_features(packages: &mut [Package], members: &[&Manifest], edges: &Edges) {
    let mut turned_on_by = HashMap::<(usize, String), Vec<(usize, String)>>::new();
    let mut waiting = Vec::new();
    for (number, manifest) in members.iter().enumerate() {
        let table = manifest.table.get("features").and_then(Value::as_table);
        for (name, implied) in table.into_iter().flatten() {
            let flags = &mut packages[number].flags;
            if flags.features.contains(name) {
                continue;
            }
            let own = Removal::of_feature(&manifest.directory, name);
            flags.other_features.insert(name.clone(), own);
            waiting.push((number, name.clone()));
            for implied in implied.as_array().iter().filter_map(Value::as_text) {
                for feature in edges.features(number, implied) {
                    let by = turned_on_by.entry(feature).or_default();
                    by.push((number, name.clone()));
                }
            }
        }
    }
    // Every feature gets new bits a few times at most.
    while let Some((number, name)) = waiting.pop() {
        let own = packages[number].flags.other_features.get(&name).copied();
        let own = own.unwrap_or_default();
        for (other, name) in turned_on_by.get(&(number, name)).into_iter().flatten() {
            if let Some(all) = packages[*other].flags.other_features.get_mut(name)
                && all.and(own) != *all
            {
                *all = all.and(own);
                waiting.push((*other, name.clone()));
            }
        }
    }
}

/// Turns on the default features of every package and what they and the dependents ask for.
fn turn_on_features(packages: &mut [Package], members: &[&Manifest], edges: &Edges) {
    let mut waiting = Vec::new();
    // Packages can ask each other in circles, and for the same feature in many ways.
    let mut seen = HashSet::new();
    for number in 0..packages.len() {
        waiting.push((number, "default".to_owned()));
    }
    for edge in &edges.all {
        waiting.extend(edge.features.iter().map(|name| (edge.to, name.clone())));
    }
    while let Some((number, feature)) = waiting.pop() {
        if !seen.insert((number, feature.clone())) {
            continue;
        }
        if feature.contains('/') || feature.starts_with("dep:") {
            waiting.extend(edges.features(number, &feature));
            continue;
        }
        if !packages[number].flags.features.insert(feature.clone()) {
            continue;
        }
        let implied = get(&members[number].table, &["features", &feature]);
        let implied = implied.into_iter().flat_map(Value::as_array);
        waiting.extend(implied.filter_map(|name| Some((number, name.as_text()?.to_owned()))));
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

/// A package or target name as code writes it.
fn ident(name: &str) -> String {
    name.replace('-', "_")
}

pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Directory of a path, empty for the root.
pub(crate) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn ancestors(directory: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(directory), |at| (!at.is_empty()).then(|| parent(at)))
}

/// Joins a path to a directory and removes `.` and `..`. A path that leaves the repository starts
/// with `..` or `/`, so that it is not taken for one inside.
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
                 [features]\ndefault = [\"fast\"]\nfast = [\"shop-core/simd\"]\nslow = []\n\
                 [[bin]]\nname = \"tool\"\npath = \"cmd/tool.rs\"",
            ),
            (
                "core/Cargo.toml",
                "[package]\nname = \"shop-core\"\n[lib]\nname = \"shop\"\n[features]\nextra = [\"dep:x\"]\nsimd = []\nunused = []",
            ),
            (
                "patched/Cargo.toml",
                "[package]\nname = \"patched\"\nautotests = false",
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
        let workspace = read_workspace(&files, |path| {
            texts.get(path).map(|text| (*text).to_owned())
        });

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
        assert_eq!(on(core), "default extra simd x");
        assert_eq!(on(patched), "default");
    }
}
