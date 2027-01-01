//! Resolves module specifiers from `tsconfig.json`, `package.json` and workspace metadata.
//!
//! Applies TypeScript and Node.js resolution rules to the supplied repository paths only.
//! Manifest paths to build outputs are mapped back to repository sources where possible.

use std::cell::Cell;
use std::collections::BTreeMap;

use frigg_scip::{Budget, Name};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::json::Json;
use crate::lower::{factory_name, jsx_module};

/// `a/*/b` in the settings, with at most one star.
#[derive(Debug, Clone, Copy)]
struct Pattern<'p> {
    before: &'p str,
    /// `None` without a star.
    after: Option<&'p str>,
}

impl<'p> Pattern<'p> {
    fn new(text: &'p str) -> Self {
        match text.split_once('*') {
            Some((before, after)) => Self {
                before,
                after: Some(after),
            },
            None => Self {
                before: text,
                after: None,
            },
        }
    }

    /// Text matched by the wildcard.
    fn find<'t>(&self, text: &'t str) -> Option<&'t str> {
        match self.after {
            None => (text == self.before).then_some(""),
            Some(after) => text.strip_prefix(self.before)?.strip_suffix(after),
        }
    }

    /// An exact pattern wins, and then the one with the longest start.
    fn rank(&self) -> (bool, usize) {
        (self.after.is_none(), self.before.len())
    }
}

/// A list of directories and files with `*`, `?` and `**`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Glob {
    parts: Vec<String>,
    /// Minimum comparison cost for budget accounting.
    size: usize,
    /// Directory patterns include descendants.
    is_directory: bool,
}

impl Glob {
    fn new(directory: &str, text: &str) -> Option<Self> {
        let path = join(directory, text)?;
        let last = path.rsplit('/').next().unwrap_or("");
        let is_directory = !last.contains(['*', '?', '.']) || last == "**";
        Some(Self {
            parts: path.split('/').map(str::to_owned).collect(),
            size: path.len() / 16,
            is_directory,
        })
    }

    fn matches(&self, path: &[&str], budget: &Budget) -> bool {
        if !budget.spend(self.parts.len() + path.len() + self.size) {
            return false;
        }
        if self.parts == [""] {
            return self.is_directory;
        }
        // `**` can match any number of complete directory components.
        let (mut part, mut at) = (0, 0);
        let mut retry = None;
        loop {
            if part == self.parts.len() {
                if at == path.len() || self.is_directory {
                    return true;
                }
            } else if self.parts[part] == "**" {
                retry = Some((part + 1, at));
                part += 1;
                if part == self.parts.len() {
                    return true;
                }
                continue;
            } else if at < path.len() && matches_part(&self.parts[part], path[at], budget) {
                part += 1;
                at += 1;
                continue;
            }
            match &mut retry {
                Some((next, from)) if *from < path.len() => {
                    if !budget.spend(1) {
                        return false;
                    }
                    *from += 1;
                    (part, at) = (*next, *from);
                }
                _ => return false,
            }
        }
    }
}

/// `*` and `?` within the name of a file or directory.
fn matches_part(pattern: &str, name: &str, budget: &Budget) -> bool {
    let (pattern, name) = (pattern.as_bytes(), name.as_bytes());
    if !pattern.contains(&b'*') && pattern.len() != name.len() {
        return false;
    }
    if !budget.spend(pattern.len() * name.len() / 64) {
        return false;
    }
    let (mut at, mut own) = (0, 0);
    let mut retry = None;
    while own < name.len() {
        match pattern.get(at) {
            Some(b'*') => {
                retry = Some((at + 1, own));
                at += 1;
            }
            Some(sign) if *sign == b'?' || *sign == name[own] => {
                at += 1;
                own += 1;
            }
            _ => match &mut retry {
                Some((next, from)) => {
                    *from += 1;
                    (at, own) = (*next, *from);
                }
                None => return false,
            },
        }
    }
    pattern[at..].iter().all(|sign| *sign == b'*')
}

/// Normalize a repository-relative path, rejecting absolute paths, URLs and escapes above root.
pub(crate) fn join(directory: &str, path: &str) -> Option<String> {
    let mut parts = Vec::new();
    if path.starts_with(['/', '\\'])
        || path.as_bytes().get(1) == Some(&b':')
        || path.contains("://")
    {
        return None;
    }
    for part in directory.split('/').chain(path.split(['/', '\\'])) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

pub(crate) fn directory_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(directory, _)| directory)
}

/// Treat `~/a` and `@/a` as framework aliases, not installed package names.
fn can_be_installed(specifier: &str) -> bool {
    let name = specifier.strip_prefix('@').unwrap_or(specifier);
    !name.starts_with(['/', '~', '$', '@'])
}

/// Directory and ancestors, nearest first.
fn around(directory: &str) -> impl Iterator<Item = &str> {
    let mut next = Some(directory);
    std::iter::from_fn(move || {
        let current = next?;
        next = (!current.is_empty()).then(|| directory_of(current));
        Some(current)
    })
}

fn is_in(path: &str, directory: &str) -> bool {
    directory.is_empty()
        || path
            .strip_prefix(directory)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[derive(Debug, Default, Clone)]
struct Config {
    path: String,
    directory: String,
    /// Path substitutions in descending match priority.
    paths: Vec<(String, Vec<String>)>,
    /// `baseUrl` (possibly outside the repository), or the directory that declared `paths`.
    paths_base: Option<String>,
    /// Only an explicit `baseUrl` also applies to names that no pattern matched.
    has_base_url: bool,
    root_directories: Vec<String>,
    root: Option<String>,
    /// `outDir` and `declarationDir`.
    outputs: Vec<String>,
    files: Option<FxHashSet<String>>,
    /// Files that `types` names by their path, with or without the ending.
    types: FxHashSet<String>,
    include: Option<Vec<Glob>>,
    exclude: Vec<Glob>,
    references: Vec<String>,
    /// Explicit export conditions and possible additions from missing bases.
    conditions: FxHashSet<String>,
    has_unseen_conditions: bool,
    /// `moduleSuffixes` without the empty one.
    suffixes: Vec<String>,
    /// Resolution mode inferred from `moduleResolution` and `module`.
    search: Option<Search>,
    default_search: Option<Search>,
    /// Automatic JSX runtime imports.
    has_jsx_runtime: bool,
    jsx_source: Option<String>,
    jsx_factory: Option<String>,
    strict: Option<bool>,
    strict_null_checks: Option<bool>,
    strict_function_types: Option<bool>,
    /// A missing base may supply additional settings.
    is_incomplete: bool,
    /// This configuration or a base failed to parse.
    is_damaged: bool,
}

/// Resolution mode for conditional package exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Search {
    Bundler,
    /// Node modes starting with `node16`.
    Node,
    /// Unconditional or unknown resolution mode.
    Other,
}

impl Search {
    fn from_resolution(text: &str) -> Self {
        match &text.to_ascii_lowercase()[..] {
            "bundler" => Self::Bundler,
            "node" | "node10" => Self::Other,
            text if text.starts_with("node") => Self::Node,
            _ => Self::Other,
        }
    }

    fn from_module(text: &str) -> Self {
        match &text.to_ascii_lowercase()[..] {
            "preserve" => Self::Bundler,
            text if text.starts_with("node") => Self::Node,
            _ => Self::Other,
        }
    }

    /// Possible condition sets when the importer's module format or configuration is uncertain.
    fn conditions(self) -> &'static [&'static [&'static str]] {
        match self {
            Self::Bundler => &[&["import"]],
            Self::Node => &[&["import", "node"], &["require", "node"]],
            Self::Other => &[&["import"], &["import", "node"], &["require", "node"]],
        }
    }
}

impl Config {
    fn conditions(&self) -> &'static [&'static [&'static str]] {
        let search = self.search.or(self.default_search);
        search.unwrap_or(Search::Other).conditions()
    }

    fn includes(&self, path: &str, budget: &Budget) -> bool {
        let files = self.files.as_ref();
        let file = path.strip_suffix(".d.ts");
        let directory = path.strip_suffix("/index.d.ts");
        let mut names = [Some(path), file, directory].into_iter().flatten();
        if files.is_some_and(|files| files.contains(path))
            || names.any(|name| self.types.contains(name))
        {
            return true;
        }
        if !budget.spend(path.len() / 16 + 1) {
            return false;
        }
        let parts = path.split('/').collect::<Vec<_>>();
        let is_included = match &self.include {
            Some(globs) => globs.iter().any(|glob| glob.matches(&parts, budget)),
            None => self.files.is_none() && is_in(path, &self.directory),
        };
        is_included
            && !self.exclude.iter().any(|glob| glob.matches(&parts, budget))
            && !path.contains("node_modules/")
    }
}

#[derive(Debug)]
struct Package {
    directory: String,
    manifest: Json,
    is_damaged: bool,
}

struct Settings {
    json: Json,
    is_damaged: bool,
    length: usize,
}

/// Module resolution outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Found {
    File(u32),
    /// No project file expected, as for an external package or a known asset format.
    Outside,
    /// Possible repository module with no definite target.
    Unknown,
    /// Damaged settings prevent a reliable resolution.
    Lost,
}

/// Repository-wide module resolution state.
#[derive(Debug)]
pub(crate) struct Resolver<'p> {
    files: FxHashMap<&'p str, u32>,
    directories: FxHashSet<&'p str>,
    packages: Vec<Package>,
    by_name: FxHashMap<String, Vec<u32>>,
    by_directory: FxHashMap<String, u32>,
    configs: Vec<Config>,
    configs_by_path: FxHashMap<String, u32>,
    /// Workspace roots and package inclusion patterns.
    workspaces: Vec<(String, Vec<(Glob, bool)>)>,
    /// Malformed manifests may hide package names or workspace membership.
    damaged: Vec<String>,
    /// A damaged manifest could affect the current resolution.
    met_damage: Cell<bool>,
    /// Configuration for suffix probing and whether a suffixed file was found.
    suffixes: Cell<Option<u32>>,
    met_suffix: Cell<bool>,
    budget: &'p Budget,
}

/// Package fields relevant to module resolution.
const MANIFEST_KEYS: [&str; 13] = [
    "name",
    "workspaces",
    "exports",
    "imports",
    "types",
    "typings",
    "module",
    "main",
    "source",
    "typesVersions",
    "dependencies",
    "devDependencies",
    "peerDependencies",
];

/// Bound recursive `extends` traversal.
const MAX_EXTENDS: usize = 16;
/// Bound transitive project references.
const MAX_REFERENCES: usize = 1_000;

/// The endings that a specifier can leave out, in the order in which they are tried.
const ENDINGS: [&str; 3] = [".ts", ".tsx", ".d.ts"];

pub(crate) fn is_source(path: &str) -> bool {
    [".ts", ".tsx", ".mts", ".cts"]
        .iter()
        .any(|ending| path.ends_with(ending))
}

pub(crate) fn is_manifest(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let is_named = |word: &str| path.contains(word);
    // Arbitrarily named base configs are possible; only recognized names are indexed.
    name == "package.json"
        || name == "pnpm-workspace.yaml"
        || name == "jsconfig.json"
        || (name.ends_with(".json")
            && (is_named("tsconfig") || is_named("typescript") || name.contains("base")))
}

impl<'p> Resolver<'p> {
    pub(crate) fn new(
        paths: &[&'p str],
        manifests: &BTreeMap<&str, &str>,
        budget: &'p Budget,
    ) -> Self {
        let files = paths.iter().enumerate();
        let mut resolver = Self {
            files: files.map(|(number, path)| (*path, number as u32)).collect(),
            directories: paths.iter().map(|path| directory_of(path)).collect(),
            packages: Vec::new(),
            by_name: FxHashMap::default(),
            by_directory: FxHashMap::default(),
            configs: Vec::new(),
            configs_by_path: FxHashMap::default(),
            workspaces: Vec::new(),
            damaged: Vec::new(),
            met_damage: Cell::new(false),
            suffixes: Cell::new(None),
            met_suffix: Cell::new(false),
            budget,
        };
        let mut texts = BTreeMap::new();
        for (path, text) in manifests {
            if !budget.spend(text.len() / 16 + 1) {
                break;
            }
            let name = path.rsplit('/').next().unwrap_or(path);
            let directory = directory_of(path);
            match name {
                "package.json" => {
                    let (manifest, is_damaged) = Json::parse(text);
                    if is_damaged {
                        resolver.damaged.push(directory.to_owned());
                    }
                    resolver.packages.push(Package {
                        directory: directory.to_owned(),
                        manifest: manifest.only(&MANIFEST_KEYS),
                        is_damaged,
                    });
                }
                "pnpm-workspace.yaml" => {
                    let (globs, is_damaged) = pnpm_packages(text);
                    if is_damaged {
                        resolver.damaged.push(directory.to_owned());
                    }
                    let globs = workspace_globs(directory, globs.iter().map(String::as_str));
                    resolver.workspaces.push((directory.to_owned(), globs));
                }
                _ => {
                    let (json, is_damaged) = Json::parse(text);
                    let settings = Settings {
                        json,
                        is_damaged,
                        length: text.len(),
                    };
                    texts.insert((*path).to_owned(), settings);
                }
            }
        }
        for number in 0..resolver.packages.len() {
            let package = &resolver.packages[number];
            let directory = package.directory.clone();
            if let Some(name) = package.manifest.get("name").and_then(Json::text) {
                let all = resolver.by_name.entry(name.to_owned()).or_default();
                all.push(number as u32);
            }
            if let Some(globs) = package.manifest.get("workspaces") {
                let globs = globs.get("packages").unwrap_or(globs).texts();
                let globs = workspace_globs(&directory, globs.into_iter());
                resolver.workspaces.push((directory.clone(), globs));
            }
            resolver.by_directory.insert(directory, number as u32);
        }
        let paths = texts.keys().cloned().collect::<Vec<_>>();
        for path in paths {
            let mut config = Config {
                path: path.clone(),
                directory: directory_of(&path).to_owned(),
                ..Config::default()
            };
            resolver.read_config(&path, &texts, &mut config, 0);
            let number = resolver.configs.len() as u32;
            resolver.configs_by_path.insert(path, number);
            resolver.configs.push(config);
        }
        // A missing referenced project may own files that appear excluded, as with generated
        // Nuxt configurations.
        for config in &mut resolver.configs {
            let mut references = config.references.iter();
            config.is_incomplete |= config.files.as_ref().is_some_and(FxHashSet::is_empty)
                && config.include.is_none()
                && references.any(|path| !resolver.configs_by_path.contains_key(path));
        }
        resolver
    }

    fn read_config(
        &self,
        path: &str,
        texts: &BTreeMap<String, Settings>,
        config: &mut Config,
        depth: usize,
    ) {
        // Each derived configuration retains its own copy of inherited options.
        let known = texts.get(path).filter(|_| depth <= MAX_EXTENDS);
        let known = known.filter(|known| self.budget.spend(known.length * 8 + 100));
        let Some(Settings {
            json, is_damaged, ..
        }) = known
        else {
            // An unavailable base may override earlier module resolution settings.
            config.is_incomplete = true;
            config.paths.clear();
            config.paths_base = None;
            config.has_base_url = false;
            config.root_directories.clear();
            (config.search, config.default_search) = (None, None);
            (config.strict, config.strict_null_checks) = (None, None);
            config.strict_function_types = None;
            config.has_unseen_conditions = true;
            return;
        };
        config.is_damaged |= is_damaged;
        let directory = directory_of(path);
        for base in json.get("extends").map(Json::texts).unwrap_or_default() {
            if !base.starts_with('.') {
                let base_name = base;
                self.met_damage.set(false);
                let base = self.config_in_package(path, base);
                config.is_damaged |= self.met_damage.get();
                match base {
                    Some(base) => self.read_config(&base, texts, config, depth + 1),
                    None => {
                        // Assume `strict` for these presets per <https://github.com/tsconfig/bases>.
                        let known = [
                            "@tsconfig/node",
                            "@tsconfig/recommended",
                            "@tsconfig/strict",
                        ];
                        let is_known = known.iter().any(|known| base_name.starts_with(known));
                        config.strict = is_known.then_some(true);
                        config.strict_null_checks = None;
                        config.strict_function_types = None;
                        if !is_known {
                            // `expo/tsconfig.base` adds a condition. Other missing bases may
                            // override earlier path mappings.
                            config.has_unseen_conditions = true;
                            config.is_incomplete |= !config.paths.is_empty()
                                || config.has_base_url
                                || !config.root_directories.is_empty();
                            config.paths.clear();
                            config.paths_base = None;
                            config.has_base_url = false;
                            config.root_directories.clear();
                        }
                    }
                }
                continue;
            }
            if let Some(base) = join(directory, base) {
                let base = if base.ends_with(".json") {
                    base
                } else {
                    format!("{base}.json")
                };
                self.read_config(&base, texts, config, depth + 1);
            }
        }
        let top = config.directory.clone();
        let place = |text: &str| match text.strip_prefix("${configDir}") {
            Some(rest) => join(&top, rest.trim_start_matches('/')),
            None => join(directory, text),
        };
        if let Some(options) = json.get("compilerOptions") {
            if let Some(base) = options.get("baseUrl").and_then(Json::text) {
                config.paths_base = place(base);
                config.has_base_url = true;
            }
            if let Some(paths) = options.get("paths") {
                if !config.has_base_url {
                    config.paths_base = Some(directory.to_owned());
                }
                config.paths.clear();
                for (pattern, targets) in paths.entries() {
                    let targets = targets.texts().into_iter().map(str::to_owned).collect();
                    config.paths.push((pattern.clone(), targets));
                }
                config.paths.sort_by_key(|(pattern, _)| {
                    let (is_exact, length) = Pattern::new(pattern).rank();
                    (!is_exact, std::cmp::Reverse(length))
                });
            }
            if let Some(root) = options.get("rootDir").and_then(Json::text) {
                config.root = place(root);
            }
            for key in ["outDir", "declarationDir"] {
                if let Some(output) = options.get(key).and_then(Json::text) {
                    config.outputs.extend(place(output));
                }
            }
            if let Some(all) = options.get("rootDirs") {
                config.root_directories = all.texts().into_iter().filter_map(place).collect();
            }
            if let Some(jsx) = options.get("jsx").and_then(Json::text) {
                config.has_jsx_runtime = jsx.to_ascii_lowercase().starts_with("react-jsx");
            }
            for (key, setting) in [
                ("jsxImportSource", &mut config.jsx_source),
                ("jsxFactory", &mut config.jsx_factory),
            ] {
                if let Some(text) = options.get(key).and_then(Json::text) {
                    *setting = Some(text.to_owned());
                }
            }
            for (key, setting) in [
                ("strict", &mut config.strict),
                ("strictNullChecks", &mut config.strict_null_checks),
                ("strictFunctionTypes", &mut config.strict_function_types),
            ] {
                if let Some(Json::Bool(is_on)) = options.get(key) {
                    *setting = Some(*is_on);
                }
            }
            if let Some(all) = options.get("types") {
                let all = all.texts().into_iter();
                let all = all.filter(|text| text.starts_with("./") || text.starts_with("../"));
                config.types = all.filter_map(place).collect();
            }
            if let Some(all) = options.get("customConditions") {
                config.conditions = all.texts().into_iter().map(str::to_owned).collect();
                config.has_unseen_conditions = false;
            }
            if let Some(all) = options.get("moduleSuffixes") {
                let all = all.texts().into_iter().filter(|suffix| !suffix.is_empty());
                config.suffixes = all.map(str::to_owned).collect();
            }
            if let Some(text) = options.get("moduleResolution").and_then(Json::text) {
                config.search = Some(Search::from_resolution(text));
            }
            if let Some(text) = options.get("module").and_then(Json::text) {
                config.default_search = Some(Search::from_module(text));
            }
        }
        let globs = |list: &Json| {
            let globs = list.texts().into_iter().filter_map(|text| {
                match text.strip_prefix("${configDir}") {
                    Some(rest) => Glob::new(&top, rest.trim_start_matches('/')),
                    None => Glob::new(directory, text),
                }
            });
            globs.collect::<Vec<_>>()
        };
        if let Some(files) = json.get("files") {
            config.files = Some(files.texts().into_iter().filter_map(place).collect());
            config.include = None;
        }
        if let Some(include) = json.get("include") {
            config.include = Some(globs(include));
        }
        if let Some(exclude) = json.get("exclude") {
            config.exclude = globs(exclude);
        }
        // Projects do not inherit references.
        if depth == 0
            && let Some(all) = json.get("references")
        {
            let all = all.list().iter().filter_map(|one| one.get("path")?.text());
            for path in all.filter_map(place) {
                config.references.push(if path.ends_with(".json") {
                    path
                } else if path.is_empty() {
                    "tsconfig.json".to_owned()
                } else {
                    format!("{path}/tsconfig.json")
                });
            }
        }
    }

    fn config_in_package(&self, from: &str, name: &str) -> Option<String> {
        let (package, rest) = self.package_for(from, name)?;
        let package = &self.packages[package? as usize];
        let rest = if rest.is_empty() {
            "tsconfig.json"
        } else {
            rest
        };
        let path = join(&package.directory, rest)?;
        Some(if path.ends_with(".json") {
            path
        } else {
            format!("{path}.json")
        })
    }

    /// Nearest configuration and whether inclusion is proven rather than a fallback.
    pub(crate) fn config_of(&self, path: &str) -> (Option<u32>, bool) {
        let mut nearest = None;
        for directory in around(directory_of(path)) {
            for name in ["tsconfig.json", "jsconfig.json"] {
                if !self.budget.spend(directory.len() / 16 + 1) {
                    return (None, false);
                }
                let config = if directory.is_empty() {
                    self.configs_by_path.get(name)
                } else {
                    self.configs_by_path.get(&format!("{directory}/{name}"))
                };
                let Some(config) = config else {
                    continue;
                };
                if let Some(found) = self.including(*config, path) {
                    let own = &self.configs[found as usize];
                    return (Some(found), !own.is_damaged && !own.is_incomplete);
                }
                nearest.get_or_insert(*config);
            }
        }
        (nearest, false)
    }

    /// Search the configuration and its referenced projects for a file's owner.
    fn including(&self, config: u32, path: &str) -> Option<u32> {
        let mut known = FxHashSet::default();
        let mut waiting = vec![config];
        while let Some(config) = waiting.pop() {
            if !known.insert(config) {
                continue;
            }
            let own = &self.configs[config as usize];
            let is_included = match own.is_damaged {
                true => is_in(path, &own.directory),
                false => own.includes(path, self.budget),
            };
            if is_included {
                return Some(config);
            }
            if known.len() > MAX_REFERENCES || !self.budget.spend(own.references.len() + 1) {
                return None;
            }
            // Reverse stack insertion preserves reference order.
            let others = own.references.iter().rev();
            waiting.extend(others.filter_map(|other| self.configs_by_path.get(other)));
        }
        None
    }

    pub(crate) fn is_damaged(&self, config: u32) -> bool {
        self.configs[config as usize].is_damaged
    }

    pub(crate) fn config_includes(&self, config: u32, path: &str) -> bool {
        self.configs[config as usize].includes(path, self.budget)
    }

    /// Strict null checking has version-dependent defaults; preserve an unspecified setting.
    pub(crate) fn is_strict(&self, config: u32) -> Option<bool> {
        let config = &self.configs[config as usize];
        let known = config.strict_null_checks.or(config.strict);
        known.filter(|_| !config.is_damaged)
    }

    pub(crate) fn has_strict_functions(&self, config: u32) -> Option<bool> {
        let config = &self.configs[config as usize];
        let known = config.strict_function_types.or(config.strict);
        known.filter(|_| !config.is_damaged)
    }

    pub(crate) fn jsx_module(&self, config: u32) -> Option<String> {
        let config = &self.configs[config as usize];
        let source = config.jsx_source.as_deref();
        let source = source.or(config.has_jsx_runtime.then_some("react"));
        source.map(jsx_module)
    }

    /// JSX factory for configurations without an automatic runtime.
    pub(crate) fn jsx_factory(&self, config: Option<u32>) -> Name {
        let config = config.map(|config| &self.configs[config as usize]);
        let factory = config.and_then(|config| config.jsx_factory.as_deref());
        factory_name(factory.unwrap_or("React.createElement"))
    }

    pub(crate) fn config_path(&self, config: u32) -> &str {
        &self.configs[config as usize].path
    }

    pub(crate) fn resolve(&self, from: &str, config: Option<u32>, specifier: &str) -> Found {
        self.met_damage.set(false);
        self.met_suffix.set(false);
        let has_suffixes = |config: &u32| !self.configs[*config as usize].suffixes.is_empty();
        self.suffixes.set(config.filter(has_suffixes));
        let found = self.find(from, config, specifier);
        if self.met_damage.get() {
            Found::Lost
        } else if self.met_suffix.get() {
            // `./a` can mean `a.ios.ts`.
            Found::Unknown
        } else {
            found
        }
    }

    fn find(&self, from: &str, config: Option<u32>, specifier: &str) -> Found {
        if !self.budget.spend((from.len() + specifier.len()) / 8 + 8) || specifier.len() > 1_000 {
            return Found::Unknown;
        }
        let config = config.map(|config| &self.configs[config as usize]);
        let mut could_be_own = config.is_some_and(|config| config.is_incomplete);
        if specifier == "."
            || specifier == ".."
            || specifier.starts_with("./")
            || specifier.starts_with("../")
        {
            return self.resolve_relative(from, config, specifier);
        }
        if specifier.is_empty() {
            return Found::Unknown;
        }
        if let Some(config) = config {
            if config.is_damaged {
                return Found::Lost;
            }
            for (pattern, targets) in &config.paths {
                if !self.budget.spend(pattern.len() / 16 + 2) {
                    return Found::Unknown;
                }
                let pattern = Pattern::new(pattern);
                let Some(star) = pattern.find(specifier) else {
                    continue;
                };
                for target in targets {
                    let from_config = target.strip_prefix("${configDir}");
                    let (base, template) = match (from_config, &config.paths_base) {
                        (Some(rest), _) => (&config.directory, rest),
                        (None, Some(base)) => (base, target.as_str()),
                        (None, None) => return Found::Unknown,
                    };
                    if !self
                        .budget
                        .spend((base.len() + target.len() + star.len()) / 16 + 1)
                    {
                        return Found::Unknown;
                    }
                    // Substitute before normalizing: `*` can stand for `/src/a`, so `./*` and
                    // `*` need not lead to the same file.
                    let expanded = template.replacen('*', star, 1);
                    let relative = if from_config.is_some() {
                        expanded.trim_start_matches(['/', '\\'])
                    } else {
                        &expanded
                    };
                    let Some(path) = join(base, relative) else {
                        // A target outside the repository could win over any later one.
                        return Found::Unknown;
                    };
                    let file = if expanded.ends_with(['/', '\\']) {
                        self.directory(&path)
                    } else {
                        self.file_or_directory(&path)
                    };
                    if let Some(file) = file {
                        return Found::File(file);
                    }
                    if !specifier.starts_with('/')
                        && let Some(package) = self.output_owner(&path)
                        && let Some(file) = self.source_of(package, &path)
                    {
                        return Found::File(file);
                    }
                }
                let is_installed = |target: &String| target.contains("node_modules/");
                if !targets.iter().any(is_installed) && pattern.before.len() > 1 {
                    // A specific `paths` alias can point to an unindexed source.
                    // A failed package lookup cannot rule out that local target.
                    return match self.resolve_package(from, Some(config), specifier) {
                        Found::Outside => Found::Unknown,
                        found => found,
                    };
                }
                break;
            }
            if config.has_base_url
                && let Some(base) = &config.paths_base
                && let Some(path) = join(base, specifier)
            {
                if let Some(file) = self.file_or_directory(&path) {
                    return Found::File(file);
                }
                // An unindexed JavaScript sibling may supply the module.
                could_be_own |=
                    specifier.contains('/') && self.directories.contains(directory_of(&path));
            }
        }
        if specifier.starts_with('#') {
            return self.resolve_import_map(from, config, specifier);
        }
        match self.resolve_package(from, config, specifier) {
            Found::Outside if could_be_own || !can_be_installed(specifier) => Found::Unknown,
            found => found,
        }
    }

    fn resolve_relative(&self, from: &str, config: Option<&Config>, specifier: &str) -> Found {
        let Some(path) = join(directory_of(from), specifier) else {
            return Found::Outside;
        };
        if !specifier.ends_with('/')
            && !matches!(specifier, "." | "..")
            && let Some(file) = self.file(&path)
        {
            return Found::File(file);
        }
        if let Some(file) = self.directory(&path) {
            return Found::File(file);
        }
        let roots = config.map_or(&[][..], |config| &config.root_directories);
        for root in roots {
            if !is_in(&path, root) {
                continue;
            }
            let rest = path[root.len()..].trim_start_matches('/');
            for other in roots {
                let path = if other.is_empty() {
                    rest.to_owned()
                } else {
                    format!("{other}/{rest}")
                };
                if let Some(file) = self.file_or_directory(&path) {
                    return Found::File(file);
                }
            }
        }
        if let Some(package) = self.output_owner(&path)
            && let Some(file) = self.source_of(package, &path)
        {
            return Found::File(file);
        }
        // Treat known asset formats as external. Other extensions may hide declarations.
        let last = path.rsplit('/').next().unwrap_or("");
        let ending = last.rsplit_once('.').map_or("", |(_, ending)| ending);
        match ending {
            "css" | "scss" | "sass" | "less" | "svg" | "png" | "jpg" | "jpeg" | "gif" | "webp"
            | "md" | "txt" | "wasm" | "html" | "woff" | "woff2" | "ttf" => Found::Outside,
            _ => Found::Unknown,
        }
    }

    fn known(&self, path: &str) -> Option<u32> {
        if let Some(config) = self.suffixes.get() {
            let stem = strip_ending(path);
            let ending = &path[stem.len()..];
            let mut suffixes = self.configs[config as usize].suffixes.iter();
            let is_there = suffixes.any(|suffix| {
                self.budget.spend((path.len() + suffix.len()) / 8 + 2)
                    && self
                        .files
                        .contains_key(&format!("{stem}{suffix}{ending}")[..])
            });
            self.met_suffix.set(self.met_suffix.get() || is_there);
        }
        let has_time = self.budget.spend(path.len() / 8 + 2);
        has_time.then(|| self.files.get(path).copied())?
    }

    fn file_or_directory(&self, path: &str) -> Option<u32> {
        self.file(path).or_else(|| self.directory(path))
    }

    /// Try source files for an omitted or emitted extension.
    fn file(&self, path: &str) -> Option<u32> {
        if path.is_empty() {
            return None;
        }
        if is_source(path)
            && let Some(file) = self.known(path)
        {
            return Some(file);
        }
        // JavaScript output extensions can refer to TypeScript sources.
        let sources: [(&str, &[&str]); 4] = [
            (".js", &[".ts", ".tsx", ".d.ts"]),
            (".jsx", &[".tsx", ".d.ts"]),
            (".mjs", &[".mts", ".d.mts"]),
            (".cjs", &[".cts", ".d.cts"]),
        ];
        let mut path = std::borrow::Cow::Borrowed(path);
        for (ending, sources) in sources {
            if let Some(stem) = path.strip_suffix(ending) {
                for source in sources {
                    if let Some(file) = self.known(&format!("{stem}{source}")) {
                        return Some(file);
                    }
                }
            }
        }
        for ending in ENDINGS {
            path.to_mut().push_str(ending);
            let found = self.known(&path);
            let length = path.len() - ending.len();
            path.to_mut().truncate(length);
            if found.is_some() {
                return found;
            }
        }
        // `./a.css` is described by `a.d.css.ts`.
        let (stem, ending) = path.rsplit_once('.')?;
        if ending.contains('/') {
            return None;
        }
        self.known(&format!("{stem}.d.{ending}.ts"))
    }

    fn directory(&self, path: &str) -> Option<u32> {
        if !self.budget.spend(1) {
            return None;
        }
        if let Some(package) = self.by_directory.get(path)
            && let Some(Found::File(file)) = self.main_file(*package, None)
        {
            return Some(file);
        }
        self.index(path)
    }

    fn index(&self, path: &str) -> Option<u32> {
        let start = if path.is_empty() { "" } else { "/" };
        ENDINGS
            .iter()
            .find_map(|ending| self.known(&format!("{path}{start}index{ending}")))
    }

    fn package_around(&self, path: &str) -> Option<u32> {
        around(directory_of(path)).find_map(|directory| {
            self.budget
                .spend(directory.len() / 16 + 1)
                .then(|| self.by_directory.get(directory).copied())?
        })
    }

    /// Split a visible package from its subpath. An absent package index indicates ambiguity.
    fn package_for<'s>(&self, from: &str, specifier: &'s str) -> Option<(Option<u32>, &'s str)> {
        let end = if specifier.starts_with('@') {
            let scope = specifier.find('/')?;
            specifier[scope + 1..].find('/').map(|end| scope + 1 + end)
        } else {
            specifier.find('/')
        };
        let end = end.unwrap_or(specifier.len());
        let (name, rest) = specifier.split_at(end);
        let candidates = self.by_name.get(name).map_or(&[][..], Vec::as_slice);
        let rest = rest.trim_start_matches('/');
        let mut best: Option<(usize, Option<u32>)> = None;
        for candidate in candidates {
            if !self.budget.spend(4) {
                return Some((None, rest));
            }
            let directory = &self.packages[*candidate as usize].directory;
            let Some(rank) = self.reach(from, name, directory) else {
                continue;
            };
            match best {
                Some((other, _)) if other > rank => {}
                Some((other, _)) if other == rank => best = Some((rank, None)),
                _ => best = Some((rank, Some(*candidate))),
            }
        }
        // A damaged manifest can have this name, or say that packages belong together.
        if best.is_none() || candidates.len() > 1 {
            let is_near = |directory: &String| {
                self.budget.spend(4) && self.reach(from, name, directory).is_some()
            };
            if self.damaged.iter().any(is_near) {
                self.met_damage.set(true);
            }
        }
        best.map(|(_, package)| (package, rest))
    }

    fn package(&self, number: u32) -> &Package {
        let package = &self.packages[number as usize];
        if package.is_damaged {
            self.met_damage.set(true);
        }
        package
    }

    /// Rank package visibility from the importing file. `None` excludes the package.
    fn reach(&self, from: &str, name: &str, directory: &str) -> Option<usize> {
        if let Some(at) = directory.rfind("node_modules/") {
            let owner = directory[..at].trim_end_matches('/');
            return is_in(from, owner).then_some(1_000 + owner.len());
        }
        let own = self.package_around(from);
        let own = own.map(|own| &self.packages[own as usize]);
        // Package self-references require an exports map.
        let is_own = own
            .is_some_and(|own| own.directory == directory && own.manifest.get("exports").is_some());
        if is_own {
            return Some(500_000);
        }
        // `file:../x` and the like.
        let mut path = None;
        for list in ["dependencies", "devDependencies", "peerDependencies"] {
            let version = own.and_then(|own| {
                let list = own.manifest.get(list)?;
                let has_time = self.budget.spend(list.entries().len() / 4 + 1);
                has_time.then(|| list.get(name)?.text())?
            });
            let target = version.and_then(|version| {
                ["file:", "link:", "portal:"]
                    .iter()
                    .find_map(|start| version.strip_prefix(start))
            });
            if let (Some(target), Some(own)) = (target, own) {
                path = join(&own.directory, target);
            }
        }
        if path.as_deref() == Some(directory) {
            return Some(400_000);
        }
        let parts = directory.split('/').collect::<Vec<_>>();
        if !self.budget.spend(self.workspaces.len()) {
            return None;
        }
        self.workspaces
            .iter()
            .filter(|(root, _)| is_in(from, root) && is_in(directory, root))
            .filter(|(_, globs)| {
                let mut is_member = false;
                for (glob, is_wanted) in globs {
                    if glob.matches(&parts, self.budget) {
                        is_member = *is_wanted;
                    }
                }
                is_member
            })
            .map(|(root, _)| 200_000 + root.len())
            .max()
            .or_else(|| is_in(from, directory).then_some(100 + directory.len()))
    }

    fn resolve_package(&self, from: &str, config: Option<&Config>, specifier: &str) -> Found {
        // Absolute specifiers such as `/src/a` need a `paths` mapping, not a repository join.
        if specifier.starts_with('/') {
            return Found::Unknown;
        }
        let Some((package, rest)) = self.package_for(from, specifier) else {
            return Found::Outside;
        };
        let Some(package) = package else {
            return Found::Unknown;
        };
        let found = if rest.is_empty() {
            self.main_file(package, config)
        } else {
            self.package_file(package, config, rest)
        };
        found.unwrap_or(Found::Unknown)
    }

    fn resolve_import_map(&self, from: &str, config: Option<&Config>, specifier: &str) -> Found {
        let package = around(directory_of(from)).find_map(|directory| {
            let has_time = self.budget.spend(directory.len() / 16 + 1);
            let package = *self.by_directory.get(directory).filter(|_| has_time)?;
            let manifest = &self.package(package).manifest;
            manifest.get("imports").map(|imports| (package, imports))
        });
        let Some((package, imports)) = package else {
            return Found::Unknown;
        };
        let found = self.mapped(package, imports, specifier, config, |target| {
            Some(self.resolve_package(from, config, target))
        });
        found.unwrap_or(Found::Unknown)
    }

    /// Package names and entry points for consumer default-export lookup.
    pub(crate) fn main_files(&self) -> impl Iterator<Item = (&str, u32)> {
        self.by_name.iter().flat_map(|(name, packages)| {
            packages
                .iter()
                .filter_map(|package| match self.main_file(*package, None) {
                    Some(Found::File(file)) => Some((&name[..], file)),
                    _ => None,
                })
        })
    }

    fn main_file(&self, package: u32, config: Option<&Config>) -> Option<Found> {
        let own = self.package(package);
        if let Some(exports) = own.manifest.get("exports") {
            let found = self.mapped(package, exports, ".", config, |_| None);
            if found.is_some() {
                return found;
            }
        }
        for key in ["types", "typings", "module", "main", "source"] {
            if let Some(target) = own.manifest.get(key).and_then(Json::text)
                && let Some(file) = self.target_file(package, target)
            {
                return Some(Found::File(file));
            }
        }
        let directory = &own.directory;
        let index = self.index(directory).or_else(|| {
            let inner = if directory.is_empty() {
                "src".to_owned()
            } else {
                format!("{directory}/src")
            };
            self.index(&inner)
        });
        index.map(Found::File)
    }

    fn package_file(&self, package: u32, config: Option<&Config>, rest: &str) -> Option<Found> {
        let own = self.package(package);
        if let Some(exports) = own.manifest.get("exports") {
            let wanted = format!("./{rest}");
            let found = self.mapped(package, exports, &wanted, config, |_| None);
            if found.is_some() {
                return found;
            }
        }
        for (_, map) in own
            .manifest
            .get("typesVersions")
            .map_or(&[][..], Json::entries)
        {
            for (pattern, targets) in map.entries() {
                if !self.budget.spend(pattern.len() / 16 + 2) {
                    return None;
                }
                let Some(star) = Pattern::new(pattern).find(rest) else {
                    continue;
                };
                for target in targets.texts() {
                    let target = target.replacen('*', star, 1);
                    if let Some(file) = self.target_file(package, &target) {
                        return Some(Found::File(file));
                    }
                }
            }
        }
        let path = join(&own.directory, rest)?;
        let file = self.file_or_directory(&path);
        let file = file.or_else(|| self.source_of(package, &path));
        file.map(Found::File)
    }

    /// Resolve an `exports` or `imports` path. `None` means no local match; differing
    /// possible targets yield `Found::Unknown`.
    fn mapped(
        &self,
        package: u32,
        map: &Json,
        wanted: &str,
        config: Option<&Config>,
        in_other_package: impl Fn(&str) -> Option<Found>,
    ) -> Option<Found> {
        let (target, star) = self.target(map, wanted)?;
        let file = |target: &str| {
            let target = target.replacen('*', star, 1);
            match target.starts_with('.') {
                true => self.target_file(package, &target).map(Found::File),
                false => in_other_package(&target),
            }
        };
        let is_own = |key: &str| config.is_some_and(|config| config.conditions.contains(key));
        let has_unseen = config.is_some_and(|config| config.has_unseen_conditions);
        let all = config.map_or(Search::Other.conditions(), Config::conditions);
        let mut found = None;
        let mut is_unclear = false;
        for conditions in all {
            let mut targets = Vec::new();
            let is_met = |key: &str| match key {
                "types" | "default" => Some(true),
                key if is_own(key) => Some(true),
                "import" | "require" | "node" => Some(conditions.contains(&key)),
                _ => None,
            };
            self.targets(target, &is_met, true, &mut targets);
            let mut active = targets.iter().enumerate().filter(|(_, (_, own))| *own);
            let first = active.find_map(|(at, (target, _))| Some((at, file(target)?)));
            // Earlier targets may take precedence under unknown conditions.
            let hints = match first {
                Some((at, _)) if has_unseen => &targets[..at],
                Some(_) => &[],
                None => &targets[..],
            };
            let hints = hints.iter().filter(|(_, is_active)| !is_active);
            let hints = hints.filter(|(target, _)| has_unseen || is_source(target));
            let files = hints.filter_map(|(target, _)| file(target));
            for file in files.chain(first.map(|(_, file)| file)) {
                is_unclear |= *found.get_or_insert(file) != file;
            }
        }
        match is_unclear {
            true => Some(Found::Unknown),
            false => found,
        }
    }

    /// Resolve a manifest target, mapping build outputs back to sources.
    fn target_file(&self, package: u32, target: &str) -> Option<u32> {
        let own = &self.packages[package as usize];
        if !self.budget.spend(target.len() / 8 + 1) {
            return None;
        }
        let path = join(&own.directory, target)?;
        self.file(&path)
            .or_else(|| self.index(&path))
            .or_else(|| self.source_of(package, &path))
    }

    /// Match an `exports` or `imports` entry and extract the wildcard substitution.
    fn target<'j>(&self, map: &'j Json, wanted: &'j str) -> Option<(&'j Json, &'j str)> {
        let is_map_of_paths = map
            .entries()
            .first()
            .is_some_and(|(key, _)| key.starts_with(['.', '#']));
        let mut star = "";
        let mut target = None;
        if is_map_of_paths {
            let mut best: Option<(bool, usize)> = None;
            for (key, value) in map.entries() {
                if !self.budget.spend(key.len() / 16 + 2) {
                    return None;
                }
                let pattern = Pattern::new(key);
                if let Some(found) = pattern.find(wanted)
                    && best.is_none_or(|best| pattern.rank() > best)
                {
                    best = Some(pattern.rank());
                    star = found;
                    target = Some(value);
                }
            }
        } else if wanted == "." {
            target = Some(map);
        }
        target.map(|target| (target, star))
    }

    /// Collect definite and possible conditional targets. An uncertain condition can still
    /// identify a source file.
    fn targets<'j>(
        &self,
        target: &'j Json,
        is_met: &impl Fn(&str) -> Option<bool>,
        is_active: bool,
        all: &mut Vec<(&'j str, bool)>,
    ) {
        // The JSON parser already bounds recursion depth.
        let length = target.text().map_or(0, str::len);
        if !self.budget.spend(length / 16 + 1) {
            return;
        }
        match target {
            Json::Text(text) => all.push((text, is_active)),
            Json::List(targets) => {
                for target in targets {
                    self.targets(target, is_met, is_active, all);
                }
            }
            Json::Object(entries) => {
                for (key, value) in entries {
                    if !self.budget.spend(key.len() / 16 + 1) {
                        return;
                    }
                    let own = is_met(key);
                    if own != Some(false) {
                        self.targets(value, is_met, is_active && own.is_some(), all);
                    }
                }
            }
            _ => {}
        }
    }

    fn output_owner(&self, path: &str) -> Option<u32> {
        around(path).find_map(|directory| {
            self.budget
                .spend(directory.len() / 16 + 1)
                .then(|| self.by_directory.get(directory).copied())?
        })
    }

    /// The source of a file that a build makes, such as `src/a.ts` for `dist/a.d.ts`.
    fn source_of(&self, package: u32, path: &str) -> Option<u32> {
        let directory = &self.packages[package as usize].directory;
        // Reconstructing a candidate path for every component can be quadratic.
        if !self.budget.spend(path.len() * path.len() / 256 + 1) {
            return None;
        }
        let stem = strip_ending(path);
        // Prefer configured output directories over naming conventions.
        for name in ["tsconfig.json", "tsconfig.build.json", "tsconfig.lib.json"] {
            let path = if directory.is_empty() {
                name.to_owned()
            } else {
                format!("{directory}/{name}")
            };
            let Some(config) = self.configs_by_path.get(&path) else {
                continue;
            };
            let config = &self.configs[*config as usize];
            if config.is_damaged {
                self.met_damage.set(true);
            }
            for output in &config.outputs {
                if !self.budget.spend(output.len() / 16 + 1) {
                    return None;
                }
                if output.is_empty() || !is_in(stem, output) || output == stem {
                    continue;
                }
                let rest = &stem[output.len() + 1..];
                let roots = config.root.iter().cloned();
                let own = [
                    join(&config.directory, "src"),
                    Some(config.directory.clone()),
                ];
                for root in roots.chain(own.into_iter().flatten()) {
                    if let Some(file) = join(&root, rest).and_then(|path| self.file(&path)) {
                        return Some(file);
                    }
                }
            }
        }
        // Fall back to conventional output paths, skipping format-specific directories.
        let rest = match directory.is_empty() {
            true => stem,
            false => stem.strip_prefix(&directory[..])?.strip_prefix('/')?,
        };
        let mut parts = rest.split('/').collect::<Vec<_>>();
        let is_output = |part: &str| {
            matches!(
                part,
                "dist"
                    | "lib"
                    | "build"
                    | "out"
                    | "output"
                    | "es"
                    | "esm"
                    | "cjs"
                    | "mjs"
                    | "umd"
                    | "types"
                    | "typings"
                    | "dts"
                    | "legacy"
                    | "modern"
                    | "commonjs"
                    | "module"
                    | "node"
                    | "browser"
                    | "_esm"
                    | "_cjs"
                    | "_types"
            )
        };
        if !is_output(parts.first()?) {
            return None;
        }
        while parts.len() > 1 && is_output(parts[0]) {
            parts.remove(0);
            // `dist/src/a.js` keeps the directory.
            for root in ["src/", ""] {
                let rest = parts.join("/");
                if root.is_empty() && !rest.starts_with("src/") {
                    continue;
                }
                if let Some(path) = join(directory, &format!("{root}{rest}"))
                    && let Some(file) = self.file(&path).or_else(|| self.index(&path))
                {
                    return Some(file);
                }
            }
        }
        None
    }
}

/// Consumers identify default exports by module path: both `a/b.ts` and `a/b/index.ts` use `/a/b`.
pub(crate) fn module_name(path: &str) -> String {
    let path = strip_ending(path);
    let path = match path.rsplit_once('/') {
        Some((directory, "index")) => directory,
        None if path == "index" => "",
        _ => path,
    };
    format!("/{path}")
}

/// Canonical module key for a file-relative specifier.
pub(crate) fn module_named_in(file: &str, specifier: &str) -> Option<String> {
    let path = specifier
        .starts_with('.')
        .then(|| join(directory_of(file), specifier));
    Some(module_name(&path.flatten()?))
}

/// Fallback module key for unresolved aliases: both `@/a/b` and `#b` yield `*/b`.
pub(crate) fn module_ending(path: &str) -> Option<String> {
    let name = module_name(path.trim_end_matches('/'));
    let last = name
        .rsplit('/')
        .next()?
        .trim_start_matches(['#', '$', '~', '@']);
    (!last.is_empty()).then(|| format!("*/{last}"))
}

/// Resolve relative template URLs against the containing file (`./b.html` in `a` becomes
/// `/a/b.html`). For unknown base directories, keep only the basename.
pub(crate) fn template_name(file: &str, written: &str) -> Option<Name> {
    let written = written.split(['?', '#']).next()?;
    if written.starts_with("./") || written.starts_with("../") {
        let path = join(directory_of(file), written)?;
        return Some(Name::of(&format!("/{path}")));
    }
    let name = written.rsplit('/').next();
    name.filter(|name| !name.is_empty()).map(Name::of)
}

fn strip_ending(path: &str) -> &str {
    let endings = [
        ".d.ts", ".d.mts", ".d.cts", ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs",
    ];
    let stem = endings.iter().find_map(|ending| path.strip_suffix(ending));
    stem.unwrap_or(path)
}

/// A leading `!` excludes matching workspace packages.
fn workspace_globs<'t>(directory: &str, globs: impl Iterator<Item = &'t str>) -> Vec<(Glob, bool)> {
    let globs = globs.filter_map(|glob| {
        let (glob, is_wanted) = match glob.strip_prefix('!') {
            Some(glob) => (glob, false),
            None => (glob, true),
        };
        let mut glob = Glob::new(directory, glob.trim_end_matches('/'))?;
        glob.is_directory = glob.parts.last().is_some_and(|last| last == "**");
        Some((glob, is_wanted))
    });
    globs.collect()
}

/// The list `packages` in `pnpm-workspace.yaml`, and whether the file is damaged.
fn pnpm_packages(text: &str) -> (Vec<String>, bool) {
    let mut is_inside = false;
    let mut is_damaged = false;
    let mut packages = Vec::new();
    let mut add = |entry: &str| {
        let entry = entry.trim();
        let quote = entry
            .chars()
            .next()
            .filter(|sign| matches!(sign, '"' | '\''));
        let bare = match quote {
            Some(quote) => entry[1..].strip_suffix(quote),
            None => Some(entry),
        };
        packages.extend(bare.map(str::to_owned));
        bare.is_none()
    };
    for line in text.lines() {
        let line = line.split(" #").next().unwrap_or("").trim_end();
        let entry = line.trim_start();
        if entry.is_empty() || entry.starts_with('#') {
            continue;
        }
        if let Some(entry) = entry.strip_prefix('-') {
            if is_inside {
                is_damaged |= add(entry);
            }
            continue;
        }
        let list = line.strip_prefix("packages:");
        is_inside = list.is_some();
        is_damaged |= !entry.contains(':') && !entry.starts_with([']', '}']);
        if let Some(list) = list.map(str::trim).filter(|list| !list.is_empty()) {
            let list = list
                .strip_prefix('[')
                .and_then(|list| list.strip_suffix(']'));
            is_damaged |= list.is_none();
            for entry in list.unwrap_or_default().split(',') {
                is_damaged |= !entry.trim().is_empty() && add(entry);
            }
        }
    }
    (packages, is_damaged)
}
