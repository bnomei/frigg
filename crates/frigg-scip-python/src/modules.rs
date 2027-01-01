//! Python import resolution without a runtime `sys.path`. Search outside the outermost
//! package (or beside a standalone file), then the standard library, ancestor source
//! roots and finally other projects. Equally ranked modules are ambiguous; namespace
//! packages can span multiple roots.

use std::sync::LazyLock;

use frigg_scip::Budget;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::names::{Mixer, Name};
use crate::types::ModuleId;

const SOURCE_DIRECTORIES: [&str; 3] = ["src", "lib", "python"];

/// Private projects contribute only namespace portions to cross-project lookup.
const PRIVATE_DIRECTORIES: &[&str] = &[
    "doc",
    "docs",
    "example",
    "examples",
    "fixtures",
    "node_modules",
    "templates",
    "test",
    "testdata",
    "testing",
    "tests",
    "third_party",
    "vendor",
    "vendored",
];

/// Larger namespace searches are ambiguous.
const MAX_PORTIONS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resolved {
    Module(ModuleId),
    /// Installed package or unmodeled standard library module.
    Outside,
    /// Unresolved or ambiguous repository module.
    Missing,
}

#[derive(Debug, Default, Clone, Copy)]
struct Entry {
    file: Option<ModuleId>,
    directory: Option<u32>,
}

#[derive(Debug, Default)]
struct Directory {
    parent: u32,
    /// Import root outside the outermost package.
    root: u32,
    hash: u64,
    entries: FxHashMap<Name, Entry>,
    init: Option<ModuleId>,
    is_project: bool,
    is_private: bool,
}

/// Namespace package spanning multiple directories without `__init__.py`.
#[derive(Debug)]
struct Spread {
    portions: Vec<u32>,
    children: FxHashMap<Name, ModuleId>,
}

#[derive(Debug)]
pub(crate) struct Modules {
    directories: Vec<Directory>,
    directory_of: Vec<u32>,
    /// Length of the bundled standard library prefix.
    standard: u32,
    /// Candidate source roots by top-level name.
    projects: FxHashMap<Name, Vec<u32>>,
    private_projects: FxHashMap<Name, Vec<u32>>,
    /// Top-level names, including those outside inferred search roots.
    outermost: FxHashSet<Name>,
    /// Implementation ID to adjacent stub ID.
    stubs: FxHashMap<ModuleId, ModuleId>,
    spread: Vec<Spread>,
    spread_numbers: FxHashMap<Vec<u32>, ModuleId>,
    /// Absolute import cache keyed by search root and first component.
    first: FxHashMap<(u32, Name), Resolved>,
}

const REPOSITORY: u32 = 0;
const STANDARD: u32 = 1;

enum Found {
    One(ModuleId),
    /// Conflicting modules or more than [`MAX_PORTIONS`] namespace portions.
    Unclear,
    Portions(Vec<u32>),
}

/// Project detection uses manifest names, not contents.
pub(crate) fn is_manifest(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    matches!(name, "pyproject.toml" | "setup.cfg" | "setup.py")
}

impl Modules {
    /// Module IDs index sorted paths within two groups: bundled stubs, then repository files.
    pub(crate) fn new<'a>(
        paths: impl Iterator<Item = &'a str>,
        standard: usize,
        budget: &Budget,
    ) -> Self {
        let root = |hash| Directory {
            hash,
            ..Directory::default()
        };
        let mut modules = Self {
            directories: vec![root(0), root(1)],
            directory_of: Vec::new(),
            standard: standard as u32,
            projects: FxHashMap::default(),
            private_projects: FxHashMap::default(),
            outermost: FxHashSet::default(),
            stubs: FxHashMap::default(),
            spread: Vec::new(),
            spread_numbers: FxHashMap::default(),
            first: FxHashMap::default(),
        };
        let mut numbers = FxHashMap::<(u32, &str), u32>::default();
        for (number, path) in paths.enumerate() {
            if !budget.spend(1) {
                break;
            }
            let module = ModuleId(number as u32);
            let root = if number < standard {
                STANDARD
            } else {
                REPOSITORY
            };
            let path = path.strip_prefix('/').unwrap_or(path);
            let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
            let directory = modules.directory(&mut numbers, root, directory, budget);
            modules.directory_of.push(directory);
            let directory = &mut modules.directories[directory as usize];
            directory.is_project |= is_manifest(path);
            let (stem, is_stub) = match (name.strip_suffix(".py"), name.strip_suffix(".pyi")) {
                (Some(stem), _) => (stem, false),
                (_, Some(stem)) => (stem, true),
                _ => continue,
            };
            let file = match stem {
                "__init__" => &mut directory.init,
                _ => &mut directory.entries.entry(Name::of(stem)).or_default().file,
            };
            match *file {
                // Sorted paths put `.py` before `.pyi`. Keep the implementation as the target.
                Some(code) if is_stub => _ = modules.stubs.insert(code, module),
                _ => *file = Some(module),
            }
        }
        for number in 0..modules.directories.len() {
            // Parents precede children, so the parent root is already known.
            let directory = &modules.directories[number];
            let is_top = number as u32 <= STANDARD || directory.init.is_none();
            modules.directories[number].root = match is_top {
                true => number as u32,
                false => modules.directories[directory.parent as usize].root,
            };
        }
        modules.find_projects(budget);
        modules
    }

    fn directory<'a>(
        &mut self,
        numbers: &mut FxHashMap<(u32, &'a str), u32>,
        root: u32,
        path: &'a str,
        budget: &Budget,
    ) -> u32 {
        if path.is_empty() {
            return root;
        }
        if let Some(number) = numbers.get(&(root, path)) {
            return *number;
        }
        let mut parent = root;
        let ends = path.match_indices('/').map(|(at, _)| at);
        let mut start = 0;
        for end in ends.chain([path.len()]) {
            if !budget.spend(1 + end / 16) {
                break;
            }
            let (own, name) = (&path[..end], &path[start..end]);
            start = end + 1;
            if let Some(number) = numbers.get(&(root, own)) {
                parent = *number;
                continue;
            }
            let number = self.directories.len() as u32;
            let around = &mut self.directories[parent as usize];
            let mut mixer = Mixer::new(around.hash);
            mixer.number(Name::of(name).hash());
            let is_private = around.is_private || PRIVATE_DIRECTORIES.contains(&name);
            let entry = around.entries.entry(Name::of(name)).or_default();
            entry.directory = Some(number);
            self.directories.push(Directory {
                parent,
                hash: mixer.finish(),
                is_private,
                ..Directory::default()
            });
            numbers.insert((root, own), number);
            parent = number;
        }
        parent
    }

    fn at(&self, directory: u32) -> &Directory {
        &self.directories[directory as usize]
    }

    /// Conventional source roots qualify only if they are not packages themselves.
    fn sources(&self, directory: u32) -> impl Iterator<Item = u32> {
        let own = self.at(directory);
        let inner = SOURCE_DIRECTORIES
            .iter()
            .filter_map(|name| own.entries.get(&Name::of(name))?.directory);
        let inner = inner.filter(|inner| self.at(*inner).init.is_none());
        std::iter::once(directory).chain(inner)
    }

    fn find_projects(&mut self, budget: &Budget) {
        let mut projects = FxHashMap::<Name, Vec<u32>>::default();
        let mut private_projects = FxHashMap::<Name, Vec<u32>>::default();
        let mut outermost = FxHashSet::default();
        for (number, directory) in self.directories.iter().enumerate() {
            if number as u32 == STANDARD || directory.init.is_some() {
                continue;
            }
            if !budget.spend(directory.entries.len()) {
                return;
            }
            let modules = directory.entries.iter().filter(|(_, entry)| {
                let inner = entry.directory.map(|inner| self.at(inner));
                entry.file.is_some() || inner.is_some_and(|inner| inner.init.is_some())
            });
            outermost.extend(modules.map(|(name, _)| *name));
            if !directory.is_project {
                continue;
            }
            let projects = match directory.is_private {
                true => &mut private_projects,
                false => &mut projects,
            };
            for source in self.sources(number as u32) {
                let entries = &self.at(source).entries;
                if !budget.spend(entries.len()) {
                    return;
                }
                for name in entries.keys() {
                    let known = projects.entry(*name).or_default();
                    // Keep one excess entry to distinguish overflow from an exact fit.
                    if known.len() <= MAX_PORTIONS && !known.contains(&source) {
                        known.push(source);
                    }
                }
            }
        }
        self.projects = projects;
        self.private_projects = private_projects;
        self.outermost = outermost;
    }

    /// Stable identity for a directory or a set of namespace portions.
    pub(crate) fn directory_hash(&self, module: ModuleId) -> u64 {
        let Some(portions) = self.portions(module) else {
            let number = module.0.checked_sub(self.files());
            let directory = number.and_then(|number| self.directories.get(number as usize));
            return directory.map_or(0, |directory| directory.hash);
        };
        let mut mixer = Mixer::new(5);
        for portion in portions {
            mixer.number(self.at(*portion).hash);
        }
        mixer.finish()
    }

    fn files(&self) -> u32 {
        self.directory_of.len() as u32
    }

    /// Includes synthetic IDs for directories and multi-directory packages.
    pub(crate) fn len(&self) -> u32 {
        self.files() + self.directories.len() as u32 + self.spread.len() as u32
    }

    fn portions(&self, module: ModuleId) -> Option<&[u32]> {
        let number = module.0.checked_sub(self.files())? as usize;
        let spread = self
            .spread
            .get(number.checked_sub(self.directories.len())?)?;
        Some(&spread.portions)
    }

    fn directory_module(&self, directory: u32) -> ModuleId {
        match self.at(directory).init {
            Some(init) => init,
            None => ModuleId(self.files() + directory),
        }
    }

    pub(crate) fn is_package_without_file(&self, module: ModuleId) -> bool {
        module.0 >= self.files()
    }

    pub(crate) fn is_standard(&self, module: ModuleId) -> bool {
        module.0 < self.standard
    }

    /// Prefer a package initializer, then a module file, then a namespace portion (`Err`).
    fn look(&self, directory: u32, name: Name) -> Option<Result<ModuleId, u32>> {
        let entry = self.at(directory).entries.get(&name)?;
        if let Some(inner) = entry.directory
            && let Some(init) = self.at(inner).init
        {
            return Some(Ok(init));
        }
        match (entry.file, entry.directory) {
            (Some(file), _) => Some(Ok(file)),
            (None, Some(inner)) => Some(Err(inner)),
            _ => None,
        }
    }

    /// Search roots of equal priority without assuming a path order.
    fn look_in(&self, directories: impl Iterator<Item = u32>, name: Name) -> Option<Found> {
        let mut portions = Vec::new();
        let mut one = None;
        for directory in directories {
            match self.look(directory, name) {
                Some(Ok(module)) if one.is_some_and(|one| one != module) => {
                    return Some(Found::Unclear);
                }
                Some(Ok(module)) => one = Some(module),
                Some(Err(portion)) if !portions.contains(&portion) => {
                    if portions.len() == MAX_PORTIONS {
                        return Some(Found::Unclear);
                    }
                    portions.push(portion);
                }
                _ => {}
            }
        }
        // A concrete module takes precedence over namespace portions.
        match one {
            Some(module) => Some(Found::One(module)),
            None => (!portions.is_empty()).then_some(Found::Portions(portions)),
        }
    }

    /// Intern a namespace package and its nested multi-directory packages.
    fn spread_module(&mut self, mut portions: Vec<u32>, budget: &Budget) -> ModuleId {
        if let [directory] = portions[..] {
            return self.directory_module(directory);
        }
        portions.sort_unstable();
        if let Some(module) = self.spread_numbers.get(&portions) {
            return *module;
        }
        let first = self.files() + self.directories.len() as u32;
        let root = ModuleId(first + self.spread.len() as u32);
        let add = |this: &mut Self, portions: Vec<u32>| {
            let module = ModuleId(first + this.spread.len() as u32);
            this.spread_numbers.insert(portions.clone(), module);
            this.spread.push(Spread {
                portions,
                children: FxHashMap::default(),
            });
            module
        };
        add(self, portions);
        let mut next = (root.0 - first) as usize;
        while let Some(spread) = self.spread.get(next) {
            let mut inner = FxHashMap::<Name, u32>::default();
            for portion in &spread.portions {
                let entries = &self.at(*portion).entries;
                if !budget.spend(entries.len()) {
                    return root;
                }
                for (name, entry) in entries {
                    if entry.directory.is_some() {
                        *inner.entry(*name).or_default() += 1;
                    }
                }
            }
            let inner = inner.into_iter().filter(|(_, count)| *count > 1);
            let mut names = inner.map(|(name, _)| name).collect::<Vec<_>>();
            names.sort_unstable();
            for name in names {
                let portions = self.spread[next].portions.clone();
                if let Some(Found::Portions(mut portions)) =
                    self.look_in(portions.into_iter(), name)
                    && portions.len() > 1
                {
                    portions.sort_unstable();
                    let known = self.spread_numbers.get(&portions).copied();
                    let module = known.unwrap_or_else(|| add(self, portions));
                    self.spread[next].children.insert(name, module);
                }
            }
            next += 1;
        }
        root
    }

    /// Ambiguous submodules yield [`Resolved::Missing`], absent ones `None`.
    pub(crate) fn submodule(&self, package: ModuleId, name: Name) -> Option<Resolved> {
        if let Some(portions) = self.portions(package) {
            let number = (package.0 - self.files()) as usize - self.directories.len();
            if let Some(module) = self.spread[number].children.get(&name) {
                return Some(Resolved::Module(*module));
            }
            return match self.look_in(portions.iter().copied(), name)? {
                Found::One(module) => Some(Resolved::Module(module)),
                Found::Portions(portions) => {
                    let first = *portions.first()?;
                    Some(Resolved::Module(self.directory_module(first)))
                }
                Found::Unclear => Some(Resolved::Missing),
            };
        }
        if let Some(directory) = package.0.checked_sub(self.files()) {
            return self.submodule_in(directory, name);
        }
        let directory = *self.directory_of.get(package.0 as usize)?;
        // Of file-backed modules, only package initializers can have children.
        let is_init = self.at(directory).init == Some(package);
        is_init.then(|| self.submodule_in(directory, name))?
    }

    fn submodule_in(&self, directory: u32, name: Name) -> Option<Resolved> {
        Some(Resolved::Module(match self.look(directory, name)? {
            Ok(module) => module,
            Err(inner) => self.directory_module(inner),
        }))
    }

    /// Written components start at index one. Index zero holds the package selected
    /// by leading dots (including `from . import x`) or repeats the first absolute component.
    pub(crate) fn resolve(
        &mut self,
        file: ModuleId,
        level: u32,
        parts: &[Name],
        budget: &Budget,
    ) -> Vec<Resolved> {
        let mut out = Vec::with_capacity(parts.len() + 1);
        let mut parts = parts.iter();
        let mut module = if level > 0 {
            let mut directory = self.directory_of[file.0 as usize];
            for _ in 1..level {
                if directory <= STANDARD || !budget.spend(1) {
                    out.resize(parts.len() + 1, Resolved::Missing);
                    return out;
                }
                directory = self.at(directory).parent;
            }
            let module = self.directory_module(directory);
            out.push(Resolved::Module(module));
            module
        } else {
            let Some(first) = parts.next() else {
                return vec![Resolved::Missing];
            };
            let found = self.first(file, *first, budget);
            let Resolved::Module(module) = found else {
                out.resize(parts.len() + 2, found);
                return out;
            };
            out.push(Resolved::Module(module));
            out.push(Resolved::Module(module));
            module
        };
        let mut is_spread = self.is_package_without_file(module);
        while let Some(part) = parts.next() {
            let found = self.submodule(module, *part);
            let Some(Resolved::Module(inner)) = found else {
                // Installed distributions can extend namespace packages.
                let can_be_outside = level == 0 && (is_spread || self.is_standard(module));
                let missing = match found.is_none() && can_be_outside {
                    true => Resolved::Outside,
                    false => Resolved::Missing,
                };
                out.resize(out.len() + parts.len() + 1, missing);
                return out;
            };
            is_spread &= self.is_package_without_file(inner);
            module = inner;
            out.push(Resolved::Module(module));
        }
        out
    }

    fn first(&mut self, file: ModuleId, name: Name, budget: &Budget) -> Resolved {
        let own = self.directory_of[file.0 as usize];
        let root = self.at(own).root;
        let known = self.first.get(&(root, name)).copied();
        let found = known.unwrap_or_else(|| {
            let found = self.find_first(root, name, budget);
            self.first.insert((root, name), found);
            found
        });
        // Running a package file as a script can expose sibling modules.
        // Assume scripts do not shadow the standard library.
        let is_clear = match found {
            Resolved::Module(module) => self.is_standard(module),
            Resolved::Outside => false,
            Resolved::Missing => true,
        };
        let mut directory = own;
        while !is_clear && directory != root && budget.spend(1) {
            if let Some(Ok(module)) = self.look(directory, name)
                && module != file
                && found != Resolved::Module(module)
            {
                return Resolved::Missing;
            }
            directory = self.at(directory).parent;
        }
        found
    }

    pub(crate) fn has_package(&self, name: Name) -> bool {
        let mut sources = self.projects.get(&name).into_iter().flatten();
        sources.any(|source| matches!(self.look(*source, name), Some(Ok(_))))
    }

    pub(crate) fn stub(&self, module: ModuleId) -> Option<ModuleId> {
        self.stubs.get(&module).copied()
    }

    fn find_first(&mut self, root: u32, name: Name, budget: &Budget) -> Resolved {
        let mut portions = Vec::new();
        match self.look(root, name) {
            Some(Ok(module)) => return Resolved::Module(module),
            Some(Err(portion)) => portions.push(portion),
            None => {}
        }
        if let Some(Ok(module)) = self.look(STANDARD, name) {
            return Resolved::Module(module);
        }
        if root == STANDARD || STANDARD_NAMES.contains(&name) {
            return Resolved::Outside;
        }
        let mut around = Vec::new();
        let mut directory = root;
        while budget.spend(1) {
            if self.at(directory).init.is_none() {
                around.extend(self.sources(directory));
            }
            if directory == REPOSITORY {
                break;
            }
            directory = self.at(directory).parent;
        }
        let look_in_projects = |projects: &FxHashMap<Name, Vec<u32>>| {
            let projects = projects.get(&name).map_or(&[][..], |projects| projects);
            match projects.len() > MAX_PORTIONS {
                true => Some(Found::Unclear),
                false => self.look_in(projects.iter().copied(), name),
            }
        };
        for found in [
            self.look_in(around.into_iter(), name),
            look_in_projects(&self.projects),
        ] {
            match found {
                Some(Found::Unclear) => return Resolved::Missing,
                Some(Found::One(module)) => return Resolved::Module(module),
                Some(Found::Portions(found)) => {
                    for portion in found {
                        if !portions.contains(&portion) {
                            portions.push(portion);
                        }
                    }
                }
                None => {}
            }
        }
        match look_in_projects(&self.private_projects) {
            Some(Found::Unclear) => return Resolved::Missing,
            Some(Found::Portions(found)) => {
                let known = portions.len();
                for portion in found {
                    if !portions[..known].contains(&portion) {
                        portions.push(portion);
                    }
                }
            }
            Some(Found::One(_)) | None => {}
        }
        match portions.is_empty() {
            false => Resolved::Module(self.spread_module(portions, budget)),
            // An unmodeled `sys.path` entry could expose a module outside the inferred roots.
            true if self.outermost.contains(&name) => Resolved::Missing,
            true => Resolved::Outside,
        }
    }
}

static STANDARD_NAMES: LazyLock<FxHashSet<Name>> =
    LazyLock::new(|| STANDARD_MODULES.iter().map(|name| Name::of(name)).collect());

/// Standard library names across Python versions, including modules without stubs.
const STANDARD_MODULES: &[&str] = &[
    "ConfigParser",
    "Cookie",
    "HTMLParser",
    "Queue",
    "StringIO",
    "__builtin__",
    "__future__",
    "abc",
    "aifc",
    "annotationlib",
    "argparse",
    "array",
    "ast",
    "asynchat",
    "asyncio",
    "asyncore",
    "atexit",
    "audioop",
    "base64",
    "bdb",
    "binascii",
    "binhex",
    "bisect",
    "builtins",
    "bz2",
    "cPickle",
    "cProfile",
    "cStringIO",
    "calendar",
    "cgi",
    "cgitb",
    "chunk",
    "cmath",
    "cmd",
    "code",
    "codecs",
    "codeop",
    "collections",
    "colorsys",
    "commands",
    "compileall",
    "compression",
    "concurrent",
    "configparser",
    "contextlib",
    "contextvars",
    "cookielib",
    "copy",
    "copyreg",
    "crypt",
    "csv",
    "ctypes",
    "curses",
    "dataclasses",
    "datetime",
    "dbm",
    "decimal",
    "difflib",
    "dis",
    "distutils",
    "doctest",
    "dummy_threading",
    "email",
    "encodings",
    "ensurepip",
    "enum",
    "errno",
    "faulthandler",
    "fcntl",
    "filecmp",
    "fileinput",
    "fnmatch",
    "formatter",
    "fractions",
    "ftplib",
    "functools",
    "gc",
    "genericpath",
    "getopt",
    "getpass",
    "gettext",
    "glob",
    "graphlib",
    "grp",
    "gzip",
    "hashlib",
    "heapq",
    "hmac",
    "html",
    "htmlentitydefs",
    "http",
    "httplib",
    "imaplib",
    "imghdr",
    "imp",
    "importlib",
    "inspect",
    "io",
    "ipaddress",
    "itertools",
    "json",
    "keyword",
    "lib2to3",
    "linecache",
    "locale",
    "logging",
    "lzma",
    "macpath",
    "mailbox",
    "mailcap",
    "marshal",
    "math",
    "mimetypes",
    "mmap",
    "modulefinder",
    "msilib",
    "msvcrt",
    "multiprocessing",
    "netrc",
    "nis",
    "nntplib",
    "nt",
    "ntpath",
    "nturl2path",
    "numbers",
    "opcode",
    "operator",
    "optparse",
    "os",
    "ossaudiodev",
    "parser",
    "pathlib",
    "pdb",
    "pickle",
    "pickletools",
    "pipes",
    "pkgutil",
    "platform",
    "plistlib",
    "poplib",
    "posix",
    "posixpath",
    "pprint",
    "profile",
    "pstats",
    "pty",
    "pwd",
    "py_compile",
    "pyclbr",
    "pydoc",
    "pydoc_data",
    "pyexpat",
    "queue",
    "quopri",
    "random",
    "re",
    "readline",
    "reprlib",
    "resource",
    "rlcompleter",
    "runpy",
    "sched",
    "secrets",
    "select",
    "selectors",
    "shelve",
    "shlex",
    "shutil",
    "signal",
    "site",
    "smtpd",
    "smtplib",
    "sndhdr",
    "socket",
    "socketserver",
    "spwd",
    "sqlite3",
    "sre_compile",
    "sre_constants",
    "sre_parse",
    "ssl",
    "stat",
    "statistics",
    "string",
    "stringprep",
    "struct",
    "subprocess",
    "sunau",
    "symbol",
    "symtable",
    "sys",
    "sysconfig",
    "syslog",
    "tabnanny",
    "tarfile",
    "telnetlib",
    "tempfile",
    "termios",
    "textwrap",
    "thread",
    "threading",
    "time",
    "timeit",
    "tkinter",
    "token",
    "tokenize",
    "tomllib",
    "trace",
    "traceback",
    "tracemalloc",
    "tty",
    "turtle",
    "turtledemo",
    "types",
    "typing",
    "unicodedata",
    "unittest",
    "urllib",
    "urllib2",
    "urlparse",
    "uu",
    "uuid",
    "venv",
    "warnings",
    "wave",
    "weakref",
    "webbrowser",
    "winreg",
    "winsound",
    "wsgiref",
    "xdrlib",
    "xml",
    "xmlrpc",
    "zipapp",
    "zipfile",
    "zipimport",
    "zlib",
    "zoneinfo",
];
