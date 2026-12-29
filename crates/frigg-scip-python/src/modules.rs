//! Finds the files that imports mean.
//!
//! Python looks for modules in the directories of `sys.path`, which a repository does not write
//! down. These are tried, in this order:
//!
//! 1. The directory that has to be in the path for the importing file itself: the one around its
//!    outermost package, or its own if it is in none.
//! 2. The standard library.
//! 3. The directories around the first one, and `src`, `lib` and `python` in them.
//! 4. The same directories of every other project in the repository, which are those with a
//!    `pyproject.toml`, `setup.py` or `setup.cfg`.
//!
//! What is in none of them comes from a package that is not here. If several projects have a module
//! with the same name, nothing tells which one an import in yet another project means. Scripts and
//! tests also change the path while they run, so a module with the right name in any other place
//! could be meant as well.

use std::sync::LazyLock;

use frigg_scip::Budget;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::names::{Mixer, Name};
use crate::types::ModuleId;

/// Where projects keep their packages, other than in their own directory.
const SOURCE_DIRECTORIES: [&str; 3] = ["src", "lib", "python"];

/// Projects below these are not there for the rest of the repository, except for their parts of
/// packages without an `__init__.py`.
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

/// How many directories can be parts of one package. Nobody knows what is in one with more.
const MAX_PORTIONS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resolved {
    Module(ModuleId),
    /// From an installed package, or from a part of the standard library that is not described.
    Outside,
    /// It belongs to the project, but there is no file for it.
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
    /// The one that has to be in the path for the files in this one.
    root: u32,
    hash: u64,
    entries: FxHashMap<Name, Entry>,
    /// `__init__.py`
    init: Option<ModuleId>,
    is_project: bool,
    is_private: bool,
}

/// Directories that are together one package without an `__init__.py`.
#[derive(Debug)]
struct Spread {
    portions: Vec<u32>,
    children: FxHashMap<Name, ModuleId>,
}

#[derive(Debug)]
pub(crate) struct Modules {
    directories: Vec<Directory>,
    /// The directory of every file.
    directory_of: Vec<u32>,
    /// How many of the files come with this crate. They are the first ones.
    standard: u32,
    /// Directories of projects that have a package, by the name of the package.
    projects: FxHashMap<Name, Vec<u32>>,
    private_projects: FxHashMap<Name, Vec<u32>>,
    /// The names of all modules that are in no package.
    outermost: FxHashSet<Name>,
    /// The stubs next to files with code.
    stubs: FxHashMap<ModuleId, ModuleId>,
    spread: Vec<Spread>,
    spread_numbers: FxHashMap<Vec<u32>, ModuleId>,
    /// Where imports lead that start with a name, by the directory in the path of their file.
    first: FxHashMap<(u32, Name), Resolved>,
}

/// The directories of the repository and of the standard library.
const REPOSITORY: u32 = 0;
const STANDARD: u32 = 1;

/// The directories that can be the first part of a package, and what was found there.
enum Found {
    One(ModuleId),
    /// Different modules with the same name, where nothing tells which one counts, or more
    /// directories than [`MAX_PORTIONS`].
    Unclear,
    Portions(Vec<u32>),
}

/// Whether a file says that its directory is a project, whatever it contains.
pub(crate) fn is_manifest(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    matches!(name, "pyproject.toml" | "setup.cfg" | "setup.py")
}

impl Modules {
    /// The number of a module is its place in `paths`, which start with the files of the standard
    /// library.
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
                // People look for the code. It is before the stub, because paths are sorted.
                Some(code) if is_stub => _ = modules.stubs.insert(code, module),
                _ => *file = Some(module),
            }
        }
        for number in 0..modules.directories.len() {
            // The one around it has a smaller number.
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

    /// The directory and those in it where a project can have its packages.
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
                // The numbers of the sources only grow, except for those within a project.
                for name in entries.keys() {
                    let known = projects.entry(*name).or_default();
                    // One more than the limit says that there are too many.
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

    /// Something that is the same for a directory in every run.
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

    /// The number of all modules.
    pub(crate) fn len(&self) -> u32 {
        self.files() + self.directories.len() as u32 + self.spread.len() as u32
    }

    /// The directories of a package that is in several of them.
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

    /// Looks for a name in one directory.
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

    /// Looks for a name in directories of which nobody knows the order.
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
        // A module comes before all directories without an `__init__.py`.
        match one {
            Some(module) => Some(Found::One(module)),
            None => (!portions.is_empty()).then_some(Found::Portions(portions)),
        }
    }

    /// The module of several directories, with everything below it that is spread as well.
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

    /// The module with a name in a package. It is [`Resolved::Missing`] if several could be meant.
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
        // Only an `__init__.py` has modules below it.
        let is_init = self.at(directory).init == Some(package);
        is_init.then(|| self.submodule_in(directory, name))?
    }

    fn submodule_in(&self, directory: u32, name: Name) -> Option<Resolved> {
        Some(Resolved::Module(match self.look(directory, name)? {
            Ok(module) => module,
            Err(inner) => self.directory_module(inner),
        }))
    }

    /// Finds the modules that the parts of an import lead to, one after the other. The first one
    /// is what a relative import starts from.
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
                // An installed package can add to a package without an `__init__.py`.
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

    /// Finds the module or package that an import starts with.
    fn first(&mut self, file: ModuleId, name: Name, budget: &Budget) -> Resolved {
        let own = self.directory_of[file.0 as usize];
        let root = self.at(own).root;
        let known = self.first.get(&(root, name)).copied();
        let found = known.unwrap_or_else(|| {
            let found = self.find_first(root, name, budget);
            self.first.insert((root, name), found);
            found
        });
        // A script in a package finds the modules next to it, and the path can be anything else.
        // Nobody calls a module like one of the standard library to use it instead.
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

    /// Whether a project has a package or module with this name.
    pub(crate) fn has_package(&self, name: Name) -> bool {
        let mut sources = self.projects.get(&name).into_iter().flatten();
        sources.any(|source| matches!(self.look(*source, name), Some(Ok(_))))
    }

    /// The stub next to a module with code.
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
            // A module of a private project is not the one that is meant.
            Some(Found::One(_)) | None => {}
        }
        match portions.is_empty() {
            false => Resolved::Module(self.spread_module(portions, budget)),
            true if self.outermost.contains(&name) => Resolved::Missing,
            true => Resolved::Outside,
        }
    }
}

static STANDARD_NAMES: LazyLock<FxHashSet<Name>> =
    LazyLock::new(|| STANDARD_MODULES.iter().map(|name| Name::of(name)).collect());

/// The modules of the standard library, also of older versions.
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
