//! Which Goose files can belong to one program.
//!
//! An import only loads a file. Every declaration of a program is visible in all of its files, so
//! a file also sees what another file imports. Programs are not listed anywhere: any file can be
//! compiled, and a repository often has hundreds of tests that declare the same names.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

/// The Goose files of a repository and what they import from each other.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GooseImports {
    pub(crate) by_file: BTreeMap<PathBuf, Vec<GooseImport>>,
    /// What each file leads to, in the order of `by_file`. More entries follow for imports that can
    /// mean files of several packages. Files with the same import share one, as there can be
    /// thousands of both.
    pub(crate) leads_to: Vec<Vec<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GooseImport {
    /// `a/b.goose` for `import a.b;`
    pub(crate) file: String,
    pub(crate) from: ImportedFrom,
}

/// Where the compiler looks for an imported file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ImportedFrom {
    /// The directory of the importing file, as in `import .a;`.
    Beside,
    /// `import lib from "../lib";` also tells where `import lib.a;` finds `a.goose`.
    Directory(String),
    /// The directory of the program or package, then packages, then the standard library.
    Program,
}

pub(crate) fn goose_imports(source: &str) -> Vec<GooseImport> {
    source
        .lines()
        .filter_map(|line| {
            let statement = line.trim_start().strip_prefix("import")?;
            if !statement.starts_with([' ', '\t']) {
                return None;
            }
            let mut quoted = statement.split_once(';')?.0.split('"');
            let path = quoted.next()?.trim();
            let path = path.strip_suffix("from").unwrap_or(path).trim_end();
            let (path, from) = match (path.strip_prefix('.'), quoted.next()) {
                (Some(path), _) => (path, ImportedFrom::Beside),
                (None, Some(directory)) if directory.starts_with('.') => {
                    (path, ImportedFrom::Directory(directory.to_owned()))
                }
                (None, _) => (path, ImportedFrom::Program),
            };
            Some(GooseImport {
                file: format!("{}.goose", path.replace('.', "/")),
                from,
            })
        })
        .collect()
}

impl GooseImports {
    /// Finds the imported files. The imports of every file must be known by now.
    pub(crate) fn resolve(&mut self) {
        let files = self.files();
        let position = |path: PathBuf| files.binary_search(&path.as_path()).ok();
        let mut leads_to = vec![Vec::new(); files.len()];
        let mut packages: BTreeMap<&str, Package<'_>> = BTreeMap::new();
        // Only the repository of a compiler has a standard library.
        let mut standard_library = Package {
            directories: files
                .iter()
                .filter(|file| file.ends_with("std.goose"))
                .filter_map(|file| file.parent())
                .map(Path::to_path_buf)
                .collect(),
            ..Package::default()
        };
        let mut shared_imports = HashMap::new();
        for (importer, (path, imports)) in self.by_file.iter().enumerate() {
            for import in imports {
                let file = import.file.as_str();
                let found = match &import.from {
                    ImportedFrom::Beside => position(joined(path, file)),
                    ImportedFrom::Directory(directory) => {
                        let directory = joined(path, directory);
                        let found = position(directory.join(file));
                        let package = packages.entry(file.trim_end_matches(".goose")).or_default();
                        package.directories.insert(directory);
                        found
                    }
                    // The directory of the program is one of those around the file.
                    ImportedFrom::Program => path
                        .ancestors()
                        .skip(1)
                        .find_map(|directory| position(directory.join(file)))
                        .or_else(|| {
                            Some(*shared_imports.entry(file).or_insert_with(|| {
                                let (package, module) =
                                    file.split_once('/').unwrap_or((file, file));
                                let package = package.trim_end_matches(".goose");
                                let package = packages.entry(package).or_default();
                                package.import(module, leads_to.len());
                                leads_to.push(Vec::new());
                                leads_to.len() - 1
                            }))
                        }),
                };
                leads_to[importer].extend(found);
            }
        }
        for package in packages.values() {
            package.find_modules(&files, &mut leads_to);
        }
        for (file, import) in shared_imports {
            if leads_to[import].is_empty() {
                standard_library.import(file, import);
            }
        }
        standard_library.find_modules(&files, &mut leads_to);
        self.leads_to = leads_to;
    }

    fn files(&self) -> Vec<&Path> {
        self.by_file.keys().map(PathBuf::as_path).collect()
    }

    /// The file at `path` and the files it imports, directly or not.
    pub(super) fn imported_by(&self, path: &Path) -> HashSet<&Path> {
        let files = self.files();
        let start = files.binary_search(&path).ok();
        paths(&files, reach(&self.leads_to, start))
    }

    /// The files of all programs that the file at `path` belongs to.
    pub(super) fn sharing_program_with(&self, path: &Path) -> HashSet<&Path> {
        let files = self.files();
        let mut importers = vec![Vec::new(); self.leads_to.len()];
        for (importer, imported) in self.leads_to.iter().enumerate() {
            for file in imported {
                importers[*file].push(importer);
            }
        }
        let start = files.binary_search(&path).ok();
        paths(&files, reach(&self.leads_to, reach(&importers, start)))
    }
}

/// The directories that files give a package, and the imports that look for a file in them.
#[derive(Default)]
struct Package<'a> {
    directories: BTreeSet<PathBuf>,
    modules: HashMap<&'a Path, Vec<usize>>,
}

impl<'a> Package<'a> {
    fn import(&mut self, module: &'a str, import: usize) {
        let imports = self.modules.entry(Path::new(module)).or_default();
        imports.push(import);
    }

    /// Goes through the files of a directory or the wanted ones, whichever are fewer.
    fn find_modules(&self, files: &[&Path], leads_to: &mut [Vec<usize>]) {
        for directory in &self.directories {
            let first = files.partition_point(|file| *file < directory.as_path());
            let count = files[first..].partition_point(|file| file.starts_with(directory));
            let mut found = |file: usize, imports: &[usize]| {
                for import in imports {
                    leads_to[*import].push(file);
                }
            };
            if count < self.modules.len() {
                for (index, file) in files.iter().enumerate().skip(first).take(count) {
                    let module = file.strip_prefix(directory).unwrap_or(file);
                    if let Some(imports) = self.modules.get(module) {
                        found(index, imports);
                    }
                }
            } else {
                for (module, imports) in &self.modules {
                    if let Ok(index) = files.binary_search(&directory.join(module).as_path()) {
                        found(index, imports);
                    }
                }
            }
        }
    }
}

fn paths<'a>(files: &[&'a Path], reached: Vec<usize>) -> HashSet<&'a Path> {
    reached
        .into_iter()
        .filter_map(|file| files.get(file).copied())
        .collect()
}

/// The nodes in `starts` and all that can be reached from them.
fn reach(edges: &[Vec<usize>], starts: impl IntoIterator<Item = usize>) -> Vec<usize> {
    let mut is_reached = vec![false; edges.len()];
    let mut reached = Vec::new();
    let mut pending = starts.into_iter().collect::<Vec<_>>();
    while let Some(node) = pending.pop() {
        if !std::mem::replace(&mut is_reached[node], true) {
            reached.push(node);
            pending.extend(&edges[node]);
        }
    }
    reached
}

/// `relative`, seen from the directory of the file at `importer`.
fn joined(importer: &Path, relative: &str) -> PathBuf {
    let mut path = importer.parent().unwrap_or(importer).to_path_buf();
    for component in Path::new(relative).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                path.pop();
            }
            other => path.push(other),
        }
    }
    path
}
