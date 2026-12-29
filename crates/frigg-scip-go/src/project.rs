//! What all files of a repository declare, by package and name.
//!
//! A file asks a [`Question`] about it and gets an [`Answer`]. Which declaration of a name counts
//! can depend on the system that a file is for, so questions about names say for which [`Build`]
//! they are.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::hash_map::Entry;

use frigg_scip::{Budget, Key, Source, Suffix, Symbols, stored, written};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::ast::{
    After, Decl, DeclData, Element, Expr, File, First, ImportKind, Interface, Named, Params,
    Signature, Struct,
};
use crate::constraint::{Constraint, World, name_tags};
use crate::modules::{Location, Manifest, Modules, below, likely_names, parent, prefixes, steps};
use crate::names::Name;

/// A path or something else that is no name of Go.
pub type Text = frigg_scip::Name;

stored! {
    /// What a file declares.
    #[derive(Debug)]
    pub enum Facts {
        File(File),
        Manifest(Manifest),
    }

    /// For which files a declaration is looked up.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Build {
        /// The build constraint of the file that asks.
        pub(crate) constraint: Text,
        /// Whether it can use what tests of the package declare.
        pub(crate) has_tests: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        /// What a file has to know about itself, by its path.
        File(Text),
        /// What a name in front of a `.` means, if it is a package.
        Import { file: Text, name: Name },
        /// Which packages could declare a name, of those that a file can use all names of directly.
        Dots { file: Text, name: Name },
        /// What a name means in a package.
        Scope { package: Key, name: Name, build: Build },
        Method { package: Key, ty: Name, name: Name, build: Build },
        /// The names of all methods of a type, sorted.
        MethodNames { package: Key, ty: Name },
        /// What a declaration says.
        Declared(Key),
        /// Whether anything has a field or method with a name.
        Member(Name),
        /// Whether any interface has a method with a name.
        Required(Name),
        /// Interfaces to look at for a type with this method.
        ByMethod(Name),
        /// Types to look at once a type implements an interface with this name: interfaces that
        /// embed it and have no methods of their own, and types that are made from it.
        ByEmbedded(Name),
        /// Types that embed a type, or that are made from it in another way.
        Embedders { package: Key, name: Name },
    }
}

/// A type by its package and name. Which declaration it means depends on the build.
pub type TypeName = (Package, Name);

written! {
    #[derive(Debug, Clone, Copy)]
    pub enum Answer<'p> {
        File(&'p FileInfo),
        Import(Import),
        Dots(Dots),
        /// What a name means, and how many steps it took to find out. They are rounded, so that a
        /// little more work is no other answer.
        Picked { picked: Picked, steps: u32 },
        /// Names, and whether there can be no others.
        Names { names: &'p [Name], is_whole: bool },
        Types(&'p [TypeName]),
        Declared(Declared<'p>),
        Yes,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Imported {
        Package(Package),
        /// A package that the repository should have but does not, by its path.
        Missing(Text),
        Outside(Text),
        /// One of several packages that are not in the repository. If one is missing, its types
        /// can have to do with those of the project.
        Unnamed { is_own: bool },
        /// It could be a package of the repository, but it is not certain which one.
        Unclear,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Package {
        pub(crate) key: Key,
        pub(crate) is_std: bool,
    }

    #[derive(Debug, Clone, Copy, Default)]
    pub struct Dots {
        pub(crate) packages: (Option<Package>, Option<Package>),
        /// Whether there are more than two.
        pub(crate) has_more: bool,
        /// Whether there is a package that nobody can look at.
        pub(crate) has_unknown: bool,
        /// Whether such a one should be in the repository.
        pub(crate) has_missing: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Import {
        Known(Imported),
        /// Nobody can look at the package to see what it calls itself, but its path fits. So this
        /// is what a name means if nothing declares it.
        Likely(Imported),
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Picked {
        One(Found),
        /// Several could be meant.
        Unclear,
        /// It is only declared where the file that asks is not built.
        Elsewhere,
        /// Nothing declares it, except maybe some text of the package that could not be read.
        Unread,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Found {
        pub(crate) key: Key,
        pub(crate) kind: Kind,
        /// Whether it has type parameters.
        pub(crate) is_generic: bool,
        pub(crate) is_std: bool,
    }

    /// What a declaration declares.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Kind {
        Function,
        Method,
        Struct,
        Interface,
        /// Any other type.
        Type,
        Alias,
        Var,
        Const,
    }

    #[derive(Debug, Clone, Copy)]
    pub struct Declared<'p> {
        pub(crate) key: Key,
        pub(crate) package: Package,
        pub(crate) file: Text,
        pub(crate) name: Name,
        pub(crate) kind: Kind,
        /// Which of the names of the declaration it is.
        pub(crate) at: u32,
        /// The value of `iota`.
        pub(crate) iota: u32,
        /// For a constant without a value the one that has it.
        pub(crate) decl: &'p Decl,
        pub(crate) literals: &'p [Members],
    }

    /// The fields or methods of a struct or interface type, as they are written.
    #[derive(Debug, Default)]
    pub struct Members {
        /// Nothing for a `_`.
        pub(crate) keys: Vec<Option<Key>>,
    }

    #[derive(Debug)]
    pub struct FileInfo {
        pub(crate) package: Package,
        /// The package that the tests in this file are for, if they are in another one.
        pub(crate) tested: Option<Key>,
        /// Whether this file stands for the whole package.
        pub(crate) is_first: bool,
        pub(crate) is_test: bool,
        pub(crate) constraint: Text,
        /// Names that other files of the package declare, too, for this build or another one.
        pub(crate) shared: Vec<Name>,
        /// What the imports mean, as they are written.
        pub(crate) imports: Vec<Imported>,
        /// For all names of all declarations in a row, and nothing for a `_`.
        keys: Vec<Option<Key>>,
        /// The struct and interface types in a declaration, by their number. Most have none.
        literals: Vec<(u32, Vec<Members>)>,
        /// The type that a method belongs to, also if the code has another name for it.
        receivers: Vec<(u32, Name)>,
    }
}

/// What the project says about a declaration.
#[derive(Debug, Clone, Copy)]
pub struct DeclInfo<'p> {
    pub(crate) keys: &'p [Option<Key>],
    pub(crate) literals: &'p [Members],
    pub(crate) receiver: Option<Name>,
}

impl FileInfo {
    /// Whether the project knows as many names as the file declares.
    pub(crate) fn is_of(&self, file: &File) -> bool {
        self.keys.len() == count_names(file)
    }

    /// The declarations of the file with what the project says about them.
    pub(crate) fn decls<'p>(
        &'p self,
        file: &'p File,
    ) -> impl Iterator<Item = (&'p Decl, DeclInfo<'p>)> {
        let mut rest = &self.keys[..];
        file.decls.iter().enumerate().map_while(move |(at, decl)| {
            let keys;
            (keys, rest) = rest.split_at_checked(decl.names.len())?;
            let info = DeclInfo {
                keys,
                literals: self.literals_of(at as u32),
                receiver: of_decl(&self.receivers, at as u32).copied(),
            };
            Some((decl, info))
        })
    }

    fn literals_of(&self, decl: u32) -> &[Members] {
        of_decl(&self.literals, decl).map_or(&[], |literals| literals)
    }
}

fn count_names(file: &File) -> usize {
    file.decls.iter().map(|decl| decl.names.len()).sum()
}

/// What a list that is sorted by declaration has for one.
fn of_decl<T>(list: &[(u32, T)], decl: u32) -> Option<&T> {
    let found = list.binary_search_by_key(&decl, |(decl, _)| *decl);
    found.ok().map(|found| &list[found].1)
}

impl Kind {
    pub(crate) fn of(decl: &Decl) -> Self {
        match &decl.data {
            DeclData::Function { receiver, .. } => match receiver {
                Some(_) => Self::Method,
                None => Self::Function,
            },
            DeclData::Type { is_alias: true, .. } => Self::Alias,
            DeclData::Type { ty, .. } => match ty.inner() {
                Expr { first, after } if after.is_empty() => match first {
                    First::Struct(_) => Self::Struct,
                    First::Interface(_) => Self::Interface,
                    _ => Self::Type,
                },
                _ => Self::Type,
            },
            DeclData::Var { .. } => Self::Var,
            DeclData::Const { .. } => Self::Const,
        }
    }

    pub(crate) fn is_type(self) -> bool {
        matches!(
            self,
            Self::Struct | Self::Interface | Self::Type | Self::Alias
        )
    }

    fn suffix(self) -> Suffix {
        match self {
            Self::Function | Self::Method => Suffix::Method,
            Self::Var | Self::Const => Suffix::Term,
            _ => Suffix::Type,
        }
    }
}

impl Imported {
    /// What a name means that two imports can have.
    fn or(self, other: Self) -> Self {
        let is_own = |one| match one {
            Self::Missing(_) => Some(true),
            Self::Outside(_) => Some(false),
            Self::Unnamed { is_own } => Some(is_own),
            Self::Package(_) | Self::Unclear => None,
        };
        match (is_own(self), is_own(other)) {
            _ if self == other => self,
            (Some(one), Some(other)) => Self::Unnamed {
                is_own: one || other,
            },
            _ => Self::Unclear,
        }
    }
}

/// The package and the name in `*package.name[argument]`.
fn type_name(ty: &Expr) -> Option<(Option<Name>, Name)> {
    let mut ty = ty.inner();
    if let (First::Star(inner), []) = (&ty.first, &ty.after[..]) {
        ty = inner.inner();
    }
    let First::Ident(first) = &ty.first else {
        return None;
    };
    match &ty.after[..] {
        [] | [After::Index(_)] => Some((None, first.name)),
        [After::Selector(name)] | [After::Selector(name), After::Index(_)] => {
            Some((Some(first.name), name.name))
        }
        _ => None,
    }
}

/// How many steps it can take to choose the declaration that a build has. With more, a name stays
/// open. Real projects need up to a few thousand.
const MAX_PICK: usize = 50_000;

/// Counts the steps for an answer. The file that asks has a limit for them, too.
struct Work<'b> {
    budget: &'b Budget,
    steps: Cell<usize>,
}

impl<'b> Work<'b> {
    fn new(budget: &'b Budget) -> Self {
        let steps = Cell::new(0);
        Self { budget, steps }
    }

    fn spend(&self, steps: usize) -> bool {
        self.steps.set(self.steps.get().saturating_add(steps));
        self.budget.spend(steps)
    }

    fn steps(&self) -> u32 {
        let steps = u32::try_from(self.steps.get()).ok();
        steps
            .and_then(u32::checked_next_power_of_two)
            .unwrap_or(u32::MAX)
    }
}

impl Decl {
    /// The struct type that it declares.
    fn as_struct(&self) -> Option<&Struct> {
        match &self.data {
            DeclData::Type { ty, .. } => match &ty.inner().first {
                First::Struct(ty) => Some(ty),
                _ => None,
            },
            _ => None,
        }
    }
}

impl DeclData {
    pub(crate) fn type_params(&self) -> &[Params] {
        match self {
            Self::Function { type_params, .. } => type_params,
            Self::Type { params, .. } => params,
            _ => &[],
        }
    }
}

/// A file that declares something, with its path.
type Code = (String, File);

/// What a file imports.
#[derive(Debug, Default)]
struct FileImports {
    /// Names under which something is imported, sorted.
    names: Vec<(Name, Imported)>,
    /// Names under which a package that nobody can look at is probably used, sorted.
    likely: Vec<(Name, Imported)>,
    /// What other names of such packages mean.
    unnamed: Option<Imported>,
    dots: Vec<Imported>,
}

/// Puts entries for the same name together. They are sorted after that.
fn join_names(names: &mut Vec<(Name, Imported)>) {
    names.sort_by_key(|(name, _)| *name);
    names.dedup_by(|(name, next), (kept, imported)| {
        let is_same = name == kept;
        if is_same {
            *imported = imported.or(*next);
        }
        is_same
    });
}

/// A declaration of a name in one of the files.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    key: Key,
    file: u32,
}

type Candidates = SmallVec<[Candidate; 1]>;

/// Where a name is declared.
#[derive(Debug, Clone, Copy)]
struct Place {
    file: u32,
    decl: u32,
    /// Which of the names of the declaration it is.
    at: u32,
    /// The declaration with the value of a constant.
    source: u32,
}

#[derive(Debug, Default)]
pub struct Project {
    code: Vec<Code>,
    files: Vec<FileInfo>,
    imports: Vec<FileImports>,
    by_path: FxHashMap<Text, u32>,
    /// With the build that files with a constraint are looked at in, if there is one.
    constraints: Constraints,
    scopes: FxHashMap<(Key, Name), Candidates>,
    /// By package, type and name.
    methods: FxHashMap<(Key, Name, Name), Candidates>,
    method_names: FxHashMap<(Key, Name), Vec<Name>>,
    /// Methods with the name of a field that the same type has, maybe in another build.
    repeated: FxHashSet<(Key, Name, Name)>,
    places: FxHashMap<Key, Place>,
    /// Packages with text that could not be read, so that nobody knows what it declares.
    unread: FxHashSet<Key>,
    /// Whether there is a whole file that could not be read.
    has_unread_file: bool,
    /// Names of fields and methods.
    members: FxHashSet<Name>,
    /// Names of methods in interfaces.
    required: FxHashSet<Name>,
    /// Interfaces that list a method. Each is only here for the method that the fewest types have.
    by_method: FxHashMap<Name, Vec<TypeName>>,
    by_embedded: FxHashMap<Name, Vec<TypeName>>,
    /// Types that embed a type, or that are made from it in another way.
    embedders: FxHashMap<(Key, Name), Vec<TypeName>>,
}

/// Which package a file belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PackageKey<'a> {
    dir: &'a str,
    name: Name,
    /// Set for a file that is a program of its own.
    file: Option<&'a str>,
    is_std: bool,
}

struct PackageInfo<'a> {
    package: Package,
    name: Name,
    dir: &'a str,
    files: Vec<u32>,
    /// Whether an import of the directory means it.
    is_main: bool,
    /// Whether another package in the directory could be it just as well. Go does not allow that,
    /// so somebody is changing the name of the package.
    is_doubtful: bool,
    /// Whether it is a file that is a program of its own.
    is_alone: bool,
}

impl PackageInfo<'_> {
    /// The file that stands for the package: one that readers would open first.
    fn first(&self, code: &[Code]) -> Option<u32> {
        let rank = |file: &u32| {
            let (path, _) = &code[*file as usize];
            let file = path.rsplit('/').next().unwrap_or(path);
            let own = file.strip_suffix(".go").unwrap_or(file);
            let is_named = Name::of(own) == self.name;
            (file != "doc.go", !is_named, file.ends_with("_test.go"))
        };
        self.files.iter().copied().min_by_key(rank)
    }
}

/// Build constraints by their hashes, with the build that their files are looked at in.
type Constraints = FxHashMap<Text, (Constraint, Option<World>)>;

/// The constraint of each file, and all of them.
fn constraints(code: &[Code]) -> (Vec<Text>, Constraints) {
    let mut hashes = FxHashMap::default();
    let mut all = Vec::new();
    let of_files = code.iter().map(|(path, file)| {
        let key = (&*file.constraint, name_tags(path));
        *hashes.entry(key).or_insert_with(|| {
            let (text, (os, arch)) = key;
            let hash = Text::of(&format!("{text}\n{os} {arch}"));
            all.push((hash, key));
            hash
        })
    });
    let of_files = of_files.collect();
    let all = all.into_par_iter().map(|(hash, (text, tags))| {
        let constraint = Constraint::new(text, tags);
        let world = constraint.world();
        (hash, (constraint, world))
    });
    (of_files, all.collect())
}

/// Finds the packages. `world` tells where a file is looked at, and `module` to which one a
/// directory belongs.
fn packages<'a, 'w>(
    code: &'a [Code],
    library: usize,
    world: impl Fn(usize) -> Option<&'w World>,
    module: impl Fn(&str) -> Option<usize>,
    modules: &Modules,
    symbols: &mut Symbols,
) -> Vec<PackageInfo<'a>> {
    let mut numbers = FxHashMap::<PackageKey<'_>, usize>::default();
    let mut packages = Vec::<(PackageKey<'_>, &str, Vec<u32>)>::new();
    for (number, (path, file)) in code.iter().enumerate() {
        let is_std = number < library;
        let name = file.package.as_ref();
        let key = PackageKey {
            // The path of a file of the standard library is that of its package.
            dir: if is_std { path } else { parent(path) },
            name: name.map_or_else(Name::none, |name| name.ident.name),
            file: world(number).is_some_and(World::is_ignored).then_some(path),
            is_std,
        };
        let package = *numbers.entry(key).or_insert_with(|| {
            packages.push((key, name.map_or("", |name| &name.text), Vec::new()));
            packages.len() - 1
        });
        packages[package].2.push(number as u32);
    }

    // The package that an import of a directory means: the only one that a usual build has there.
    // Nobody can import a program, or what only tests have.
    let mut mains = FxHashMap::<&str, (u32, Option<usize>)>::default();
    for (number, (key, name, files)) in packages.iter().enumerate() {
        if key.is_std || key.file.is_some() || name.is_empty() {
            continue;
        }
        let ranks = files.iter().map(|file| {
            let is_test = code[*file as usize].0.ends_with("_test.go");
            let is_usual = world(*file as usize) == Some(&World::USUAL);
            match (is_test, *name) {
                (true, _) => 0,
                (_, "main" | "documentation") => 1,
                _ => 2 + u32::from(is_usual),
            }
        });
        let rank = ranks.max().unwrap_or(0);
        let main = mains.entry(key.dir).or_insert((rank, None));
        *main = match rank.cmp(&main.0) {
            Ordering::Greater => (rank, Some(number)),
            Ordering::Equal if main.1.is_none() => (rank, Some(number)),
            Ordering::Equal => (rank, Some(usize::MAX)),
            Ordering::Less => *main,
        };
    }

    let mut seen = FxHashSet::<(Key, String)>::default();
    let packages = packages.into_iter().enumerate();
    let packages = packages.map(|(number, (key, name, files))| {
        let (rank, main) = mains.get(key.dir).copied().unwrap_or_default();
        let is_main = main == Some(number);
        let around = PackageInfo {
            package: Package {
                // No symbol of it is ever written, and no module can have this name.
                key: symbols.package("the standard library"),
                is_std: key.is_std,
            },
            name: key.name,
            dir: key.dir,
            files,
            is_main: is_main && !key.is_std,
            // Tests have two packages, and `documentation` can be anywhere.
            is_doubtful: main == Some(usize::MAX) && rank > 1 && !key.is_std,
            is_alone: key.file.is_some(),
        };
        if key.is_std {
            let key = symbols.share(around.package.key, Suffix::Namespace, key.dir);
            let package = Package { key, is_std: true };
            return PackageInfo { package, ..around };
        }
        let module = module(key.dir).map(|number| &modules.all[number]);
        let module = module.filter(|module| !module.path.is_empty());
        let vendored = key.dir.rsplit_once("vendor/");
        let vendored = vendored.filter(|(dir, _)| dir.is_empty() || dir.ends_with('/'));
        // The path of the module comes before it in every symbol, so it is not repeated.
        let path = match (vendored, module) {
            (Some((_, path)), _) => path,
            (None, Some(module)) => module.place_of(key.dir),
            (None, None) => key.dir,
        };
        let mut path = match path {
            "" => ".".to_owned(),
            path => path.to_owned(),
        };
        if let Some(file) = key.file {
            let file = file.rsplit('/').next().unwrap_or(file);
            path = format!("{path} [{file}]");
        } else if !is_main {
            path = format!("{path} [{name}]");
        }
        let module = symbols.package(module.map_or("", |module| &module.path));
        // Two modules can have the same path.
        if !seen.insert((module, path.clone())) {
            path = format!("{path} [{}]", key.dir);
        }
        let package = Package {
            key: symbols.share(module, Suffix::Namespace, &path),
            is_std: false,
        };
        PackageInfo { package, ..around }
    });
    packages.collect()
}

/// What the imports of each file mean.
fn imports(
    code: &[Code],
    library: usize,
    module: impl Fn(&str) -> Option<usize>,
    modules: &Modules,
    packages: &[PackageInfo<'_>],
    unread: &FxHashSet<String>,
    budget: &Budget,
) -> Vec<(FileImports, Vec<Imported>)> {
    let std = packages.iter().filter(|package| package.package.is_std);
    let std = std.map(|package| (package.dir, package));
    let std = std.collect::<FxHashMap<_, _>>();
    // `None` for a directory with several packages, or with files that nobody can read.
    let mains = unread.iter().map(|dir| (dir.as_str(), None));
    let mut mains = mains.collect::<FxHashMap<&str, Option<&PackageInfo<'_>>>>();
    for package in packages.iter().filter(|package| !package.package.is_std) {
        let main = mains.entry(package.dir).or_default();
        *main = main.or(package.is_main.then_some(package));
    }
    let nameless = mains.keys().filter_map(|dir| modules.in_nameless(dir));
    let nameless = nameless.collect::<FxHashSet<_>>();
    let mut found = FxHashMap::<(Option<usize>, &str), (Imported, Option<Name>)>::default();
    let mut find = |module: Option<usize>, path| match found.entry((module, path)) {
        Entry::Occupied(entry) => *entry.get(),
        Entry::Vacant(entry) => {
            let spend = |steps| budget.spend(steps);
            let is_package = |dir: &str| mains.contains_key(dir);
            // In the repository of Go itself, the standard library is a module like others.
            let own = modules
                .standard_library()
                .filter(|_| spend(path.len() / 16));
            let own = own
                .map(|dir| below(dir, path))
                .filter(|dir| is_package(dir));
            let location = match (own, std.contains_key(path)) {
                (Some(dir), _) => Location::Dir(dir),
                (None, true) => Location::Outside,
                (None, false) => modules.find(module, path, is_package, spend),
            };
            let package = match &location {
                Location::Dir(dir) => mains.get(&**dir).copied().flatten(),
                _ => std.get(path).copied(),
            };
            let other = match location {
                Location::Missing => Imported::Missing(Text::of(path)),
                // It could be in a module whose path nobody knows.
                Location::Outside
                    if package.is_none()
                        && !nameless.is_empty()
                        && prefixes(path).any(|(_, rest)| nameless.contains(rest)) =>
                {
                    Imported::Unclear
                }
                Location::Outside => Imported::Outside(Text::of(path)),
                Location::Unclear | Location::Dir(_) => Imported::Unclear,
            };
            *entry.insert(match package {
                Some(package) => (Imported::Package(package.package), Some(package.name)),
                None => (other, None),
            })
        }
    };
    let files = code.iter().enumerate().map(|(number, (path, file))| {
        let is_own = number >= library;
        let module = is_own.then(|| module(parent(path))).flatten();
        let mut all = Vec::with_capacity(file.imports.len());
        let mut imports = FileImports::default();
        for import in &file.imports {
            let (target, name) = find(module, &*import.path);
            all.push(target);
            match (import.kind, name) {
                (ImportKind::Named(name), _) => imports.names.push((name.name, target)),
                (ImportKind::Plain, Some(name)) => imports.names.push((name, target)),
                (ImportKind::Plain, None) => {
                    let likely = likely_names(&import.path).into_iter();
                    imports.likely.extend(likely.map(|name| (name, target)));
                    let unnamed = imports.unnamed;
                    imports.unnamed = Some(unnamed.map_or(target, |other| other.or(target)));
                }
                (ImportKind::Dot, _) => imports.dots.push(target),
                (ImportKind::Blank, _) => {}
            }
        }
        join_names(&mut imports.names);
        join_names(&mut imports.likely);
        (imports, all)
    });
    files.collect()
}

/// Gives keys to the struct and interface types in a declaration.
struct Literals<'a> {
    symbols: &'a mut Symbols,
    budget: &'a Budget,
    names: &'a mut FxHashSet<Name>,
    required: &'a mut FxHashSet<Name>,
    found: Vec<Members>,
}

/// What a literal is in, and how many others are there before it.
struct Around {
    key: Key,
    count: u32,
}

impl Literals<'_> {
    /// Goes through a declaration in the order of the text, as the parser does.
    fn decl(&mut self, decl: &Decl, key: Key) {
        let around = &mut Around { key, count: 0 };
        self.params(decl.data.type_params(), around);
        match &decl.data {
            DeclData::Function { signature, .. } => self.signature(signature, around),
            DeclData::Type { ty, .. } => self.expr(ty, around),
            DeclData::Var { ty, values } | DeclData::Const { ty, values, .. } => {
                self.all(ty.iter().chain(values), around);
            }
        }
    }

    fn params(&mut self, params: &[Params], around: &mut Around) {
        self.all(params.iter().map(|params| &params.ty), around);
    }

    fn signature(&mut self, signature: &Signature, around: &mut Around) {
        self.params(&signature.params, around);
        self.params(&signature.results, around);
    }

    fn all<'e>(&mut self, exprs: impl Iterator<Item = &'e Expr>, around: &mut Around) {
        exprs.for_each(|expr| self.expr(expr, around));
    }

    fn expr(&mut self, expr: &Expr, around: &mut Around) {
        // Where it ends too early, literals have no keys, and names in them stay open.
        let budget = self.budget;
        budget.deeper(|| {
            match &expr.first {
                First::Star(inner) | First::SliceOf(inner) | First::Paren(inner) => {
                    self.expr(inner, around);
                }
                First::Unary { inner, .. } | First::Chan { element: inner, .. } => {
                    self.expr(inner, around);
                }
                First::Array { length, element } => {
                    self.all(length.as_deref().into_iter(), around);
                    self.expr(element, around);
                }
                First::Map { key, value } => {
                    self.expr(key, around);
                    self.expr(value, around);
                }
                First::Function(function) => self.signature(&function.signature, around),
                First::FunctionType(signature) => self.signature(signature, around),
                First::Struct(ty) => self.struct_type(ty, around),
                First::Interface(ty) => self.interface(ty, around),
                First::Elements(elements) => self.elements(elements, around),
                First::Unknown | First::Ident(_) | First::Int(_) | First::Literal(_) => {}
            }
            for after in &expr.after {
                match after {
                    After::Index(all) | After::Slice(all) | After::Call { arguments: all, .. } => {
                        self.all(all.iter(), around)
                    }
                    After::Assert(ty) => self.all(ty.iter(), around),
                    After::Elements(elements) => self.elements(elements, around),
                    After::Binary { right, .. } => self.expr(right, around),
                    After::Selector(_) | After::Unsettled(_) => {}
                }
            }
        });
    }

    fn elements(&mut self, elements: &[Element], around: &mut Around) {
        for Element { key, value } in elements {
            self.all(key.iter().chain([value]), around);
        }
    }

    /// The place for the members of a literal, and its key, if it has the number that it says.
    fn start(
        &mut self,
        literal: Option<u32>,
        members: usize,
        around: &mut Around,
    ) -> Option<(usize, Key)> {
        let number = self.found.len();
        if literal? as usize != number || !self.budget.spend(1) {
            return None;
        }
        self.found.push(Members {
            keys: Vec::with_capacity(members),
        });
        let count = around.count;
        around.count += 1;
        let key = match count {
            0 => around.key,
            _ => {
                let name = format!("{count}");
                self.symbols.share(around.key, Suffix::Type, &name)
            }
        };
        Some((number, key))
    }

    fn struct_type(&mut self, ty: &Struct, around: &mut Around) {
        let count = ty.fields.iter().map(|fields| fields.names.len()).sum();
        let Some((number, own)) = self.start(ty.literal, count, around) else {
            return;
        };
        for fields in &ty.fields {
            let mut key = None;
            for name in &fields.names {
                if !self.budget.spend(1 + name.text.len() / 16) {
                    return;
                }
                let is_blank = name.ident.name.is_blank();
                let new = (!is_blank).then(|| self.symbols.add(own, Suffix::Term, &name.text));
                self.names.insert(name.ident.name);
                self.found[number].keys.push(new);
                key = key.or(new);
            }
            let mut around = Around {
                key: key.unwrap_or(own),
                // Nothing but the place tells these from the literal around them.
                count: u32::from(key.is_none()) * (number as u32 + 1),
            };
            self.expr(&fields.ty, &mut around);
        }
    }

    fn interface(&mut self, ty: &Interface, around: &mut Around) {
        let Some((number, own)) = self.start(ty.literal, ty.methods.len(), around) else {
            return;
        };
        for method in &ty.methods {
            let (name, text) = (method.name.ident.name, &method.name.text);
            if !self.budget.spend(1 + text.len() / 16) {
                return;
            }
            let key = self.symbols.add(own, Suffix::Method, text);
            self.names.insert(name);
            self.required.insert(name);
            self.found[number].keys.push(Some(key));
            self.signature(&method.signature, &mut Around { key, count: 0 });
        }
        let mut around = Around {
            key: own,
            count: number as u32 + 1,
        };
        self.all(ty.elements.iter(), &mut around);
    }
}

/// The declarations of all packages by name, as far as they are known.
struct Known<'a> {
    code: &'a [Code],
    scopes: &'a FxHashMap<(Key, Name), Candidates>,
    /// Names with an alias among their declarations.
    aliases: &'a FxHashSet<(Key, Name)>,
    places: &'a FxHashMap<Key, Place>,
}

impl<'a> Known<'a> {
    /// The type that `func (name) …` declares a method for. The name can be an alias.
    ///
    /// An alias with several declarations keeps the method for itself, because the build decides
    /// which type it stands for. Then nothing finds the method, and its name is open.
    fn method_owner(&self, package: Key, name: &'a Named) -> &'a Named {
        let mut base = name;
        for _ in 0..10 {
            let own = (package, base.ident.name);
            let candidates = self.scopes.get(&own).map_or(&[][..], |all| all);
            if !self.aliases.contains(&own) {
                return if candidates.is_empty() { name } else { base };
            }
            let [candidate] = candidates else { break };
            let (alias, _) = self.decl(*candidate);
            let DeclData::Type { ty, .. } = &alias.data else {
                break;
            };
            let other = ty.inner().as_ident().map(|other| (package, other.name));
            let other = other.and_then(|other| self.scopes.get(&other)?.first());
            let Some(other) = other else { break };
            let (decl, at) = self.decl(*other);
            base = &decl.names[at];
        }
        name
    }

    /// The fields that any declaration of a type has.
    fn fields(&self, package: Key, ty: Name) -> FxHashSet<Name> {
        let candidates = self.scopes.get(&(package, ty)).into_iter().flatten();
        let structs = candidates.filter_map(|candidate| self.decl(*candidate).0.as_struct());
        let fields = structs
            .flat_map(|ty| &ty.fields)
            .flat_map(|field| &field.names);
        fields.map(|name| name.ident.name).collect()
    }

    /// The declaration of a candidate, and which of its names that is.
    fn decl(&self, candidate: Candidate) -> (&'a Decl, usize) {
        let place = self.places[&candidate.key];
        let (_, file) = &self.code[place.file as usize];
        (&file.decls[place.decl as usize], place.at as usize)
    }
}

impl Project {
    /// `library` is how many of the sources belong to the standard library.
    pub(crate) fn new(
        sources: Vec<Source<Facts>>,
        library: usize,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Self {
        let mut code = Vec::new();
        let mut manifests = Vec::new();
        // Directories with a file that nobody can read, so it could be the only one of a package.
        let mut unread = FxHashSet::default();
        // Directories with a file that does not name its package, as while somebody starts to write
        // it. What it declares belongs to the package of the others.
        let mut unnamed = FxHashSet::default();
        let mut has_unread_file = false;
        let mut in_library = 0;
        for (number, Source { path, facts }) in sources.into_iter().enumerate() {
            let is_std = number < library;
            match (facts, is_std || path.ends_with(".go")) {
                (Some(Facts::File(file)), true) => {
                    in_library += usize::from(is_std);
                    if file.package.is_none() {
                        unnamed.insert(parent(&path).to_owned());
                    }
                    code.push((path, file));
                }
                (Some(Facts::Manifest(manifest)), false) => manifests.push((path, Some(manifest))),
                (_, true) => {
                    has_unread_file = true;
                    unread.insert(parent(&path).to_owned());
                }
                (_, false) => manifests.push((path, None)),
            }
        }
        let library = in_library;
        let modules = manifests.iter();
        let modules = modules.map(|(path, manifest)| (path.as_str(), manifest.as_ref()));
        let modules = Modules::new(modules, |steps| budget.spend(steps));

        let (of_files, constraints) = constraints(&code);
        let mut of_dirs = FxHashMap::default();
        for (path, _) in &code[library..] {
            let dir = parent(path);
            if !of_dirs.contains_key(dir) {
                if !budget.spend(steps(dir)) {
                    return Self::default();
                }
                of_dirs.insert(dir, modules.of_dir(dir));
            }
        }
        let module = |dir: &str| of_dirs.get(dir).copied().flatten();
        let world = |file: usize| constraints[&of_files[file]].1.as_ref();
        let packages = packages(&code, library, world, module, &modules, symbols);
        let imports = imports(&code, library, module, &modules, &packages, &unread, budget);
        let mut in_dirs = FxHashMap::<(&str, Name), Key>::default();
        let mut of_file = vec![0; code.len()];
        for (number, package) in packages.iter().enumerate() {
            let own = package.files.iter();
            own.for_each(|file| of_file[*file as usize] = number);
            if !package.package.is_std && !package.is_alone {
                in_dirs.insert((package.dir, package.name), package.package.key);
            }
        }
        let firsts = packages.iter().filter_map(|package| package.first(&code));
        let firsts = firsts.collect::<FxHashSet<_>>();
        let mut project = Self {
            constraints,
            has_unread_file,
            ..Self::default()
        };
        let files = imports.into_iter().zip(of_files).enumerate();
        for (number, ((names, all), constraint)) in files {
            let package = &packages[of_file[number]];
            let (path, file) = &code[number];
            if !budget.spend(1 + all.len() + file.decls.len()) {
                return project;
            }
            let is_test = number >= library && path.ends_with("_test.go");
            let name = file.package.as_ref().filter(|_| is_test);
            let tested = name.and_then(|name| name.text.strip_suffix("_test"));
            let tested = tested.map(|tested| (package.dir, Name::of(tested)));
            let is_unread = unread.contains(package.dir) || unnamed.contains(package.dir);
            if !file.is_whole || package.is_doubtful || is_unread {
                project.unread.insert(package.package.key);
            }
            project.imports.push(names);
            project.by_path.insert(Text::of(path), number as u32);
            project.files.push(FileInfo {
                package: package.package,
                tested: tested.and_then(|tested| in_dirs.get(&tested).copied()),
                is_first: firsts.contains(&(number as u32)),
                is_test,
                constraint,
                shared: Vec::new(),
                imports: all,
                keys: Vec::with_capacity(count_names(file)),
                literals: Vec::new(),
                receivers: Vec::new(),
            });
        }
        project.code = code;
        project.add_declarations(symbols, budget);
        project.add_interfaces(budget);
        project
    }

    fn add_declarations(&mut self, symbols: &mut Symbols, budget: &Budget) {
        let Self {
            code,
            files,
            scopes,
            methods,
            method_names,
            repeated,
            places,
            members,
            required,
            ..
        } = self;
        // Go declares the interface with it by itself.
        required.insert(Name::of("Error"));
        let mut aliases = FxHashSet::default();
        // The fields of types with methods.
        let mut fields = FxHashMap::<(Key, Name), FxHashSet<Name>>::default();
        for (number, (_, file)) in code.iter().enumerate() {
            let package = files[number].package.key;
            let mut source = 0;
            for (at, decl) in file.decls.iter().enumerate() {
                let kind = Kind::of(decl);
                if !matches!(decl.data, DeclData::Const { repeats: true, .. }) {
                    source = at as u32;
                }
                let receiver = match &decl.data {
                    DeclData::Function { receiver, .. } => receiver.as_ref(),
                    _ => None,
                };
                // Methods come after all types, so that a type keeps its name for itself.
                for (nth, name) in decl.names.iter().enumerate() {
                    if !budget.spend(4 + name.text.len() / 16) {
                        return;
                    }
                    let ident = name.ident.name;
                    let is_left_out = receiver.is_some() || ident.is_blank();
                    let key = (!is_left_out).then(|| {
                        let key = symbols.add(package, kind.suffix(), &name.text);
                        let candidate = Candidate {
                            key,
                            file: number as u32,
                        };
                        // Nothing can refer to `init`.
                        let is_init = kind == Kind::Function && &*name.text == "init";
                        if !is_init {
                            scopes.entry((package, ident)).or_default().push(candidate);
                        }
                        if kind == Kind::Alias {
                            aliases.insert((package, ident));
                        }
                        let place = Place {
                            file: number as u32,
                            decl: at as u32,
                            at: nth as u32,
                            source,
                        };
                        places.insert(key, place);
                        key
                    });
                    files[number].keys.push(key);
                }
            }
        }
        for ((_, name), candidates) in scopes.iter().filter(|(_, all)| all.len() > 1) {
            for candidate in candidates {
                files[candidate.file as usize].shared.push(*name);
            }
        }
        for file in &mut *files {
            file.shared.sort_unstable();
        }
        for (number, (_, file)) in code.iter().enumerate() {
            let info = &mut files[number];
            let package = info.package.key;
            let mut end = 0;
            for (at, decl) in file.decls.iter().enumerate() {
                let start = end;
                end += decl.names.len();
                if let DeclData::Function {
                    receiver: Some(receiver),
                    ..
                } = &decl.data
                    && let [name] = &decl.names[..]
                    && !name.ident.name.is_blank()
                {
                    if !budget.spend(8 + (name.text.len() + receiver.base.text.len()) / 16) {
                        return;
                    }
                    let known = Known {
                        code,
                        scopes,
                        aliases: &aliases,
                        places,
                    };
                    let base = known.method_owner(package, &receiver.base);
                    let (ty, ident) = (base.ident.name, name.ident.name);
                    let fields = fields.entry((package, ty));
                    let fields = fields.or_insert_with(|| known.fields(package, ty));
                    if fields.contains(&ident) {
                        repeated.insert((package, ty, ident));
                    }
                    info.receivers.push((at as u32, ty));
                    let around = symbols.share(package, Suffix::Type, &base.text);
                    let key = symbols.add(around, Suffix::Method, &name.text);
                    let all = methods.entry((package, ty, ident)).or_default();
                    if all.is_empty() {
                        method_names.entry((package, ty)).or_default().push(ident);
                    }
                    all.push(Candidate {
                        key,
                        file: number as u32,
                    });
                    members.insert(ident);
                    let place = Place {
                        file: number as u32,
                        decl: at as u32,
                        at: 0,
                        source: at as u32,
                    };
                    places.insert(key, place);
                    info.keys[start] = Some(key);
                }
                let mut literals = Literals {
                    symbols: &mut *symbols,
                    budget,
                    names: &mut *members,
                    required: &mut *required,
                    found: Vec::new(),
                };
                let own = info.keys[start..end].iter().flatten().next();
                // Something for the literals in `var _ = …`.
                literals.decl(decl, *own.unwrap_or(&package));
                if !literals.found.is_empty() {
                    literals.found.shrink_to_fit();
                    info.literals.push((at as u32, literals.found));
                }
            }
            info.literals.shrink_to_fit();
            info.receivers.shrink_to_fit();
        }
        method_names
            .values_mut()
            .for_each(|names| names.sort_unstable());
    }

    fn add_interfaces(&mut self, budget: &Budget) {
        let mut counts = FxHashMap::<Name, u32>::default();
        for (_, _, method) in self.methods.keys() {
            *counts.entry(*method).or_default() += 1;
        }
        for (number, ((_, file), info)) in self.code.iter().zip(&self.files).enumerate() {
            for decl in &file.decls {
                let (DeclData::Type { ty, .. }, [name]) = (&decl.data, &decl.names[..]) else {
                    continue;
                };
                let own = (info.package, name.ident.name);
                let (first, mut parts) = (&ty.inner().first, Vec::new());
                match (first, Kind::of(decl)) {
                    (First::Interface(ty), Kind::Interface) => {
                        let methods = ty.methods.iter().map(|method| method.name.ident.name);
                        parts.extend(&ty.elements);
                        // A type can also get a method from outside of the repository, by embedding
                        // one that has it. So a method that no own type has does not rule out
                        // anything.
                        let rarest = methods.min_by_key(|name| (counts.get(name), *name));
                        match rarest {
                            Some(method) => self.by_method.entry(method).or_default().push(own),
                            None => {
                                for (_, name) in ty.elements.iter().filter_map(type_name) {
                                    self.by_embedded.entry(name).or_default().push(own);
                                }
                            }
                        }
                        if !budget.spend(1 + ty.methods.len() + ty.elements.len()) {
                            return;
                        }
                    }
                    (First::Struct(ty), Kind::Struct) => {
                        let fields = ty.fields.iter().filter(|field| field.is_embedded);
                        parts.extend(fields.map(|field| &field.ty));
                        if !budget.spend(1 + ty.fields.len()) {
                            return;
                        }
                    }
                    (_, kind) => {
                        let Some((_, name)) = type_name(ty) else {
                            continue;
                        };
                        if kind == Kind::Type {
                            self.by_embedded.entry(name).or_default().push(own);
                        }
                        parts.push(ty);
                        if !budget.spend(1) {
                            return;
                        }
                    }
                }
                if info.package.is_std {
                    continue;
                }
                for (package, name) in parts.into_iter().filter_map(type_name) {
                    let package = match package.map(|package| self.import(number, package)) {
                        None => info.package.key,
                        Some(Some(Import::Known(Imported::Package(package)))) => package.key,
                        Some(_) => continue,
                    };
                    self.embedders.entry((package, name)).or_default().push(own);
                }
            }
        }
        let embedders = self.embedders.values_mut();
        let lists = self
            .by_method
            .values_mut()
            .chain(self.by_embedded.values_mut());
        for list in lists.chain(embedders) {
            list.sort_unstable();
            list.dedup();
        }
    }

    // Answers

    pub(crate) fn answer(&self, question: &Question, budget: &Budget) -> Option<Answer<'_>> {
        let file = |path: &Text| Some(*self.by_path.get(path)? as usize);
        Some(match question {
            Question::File(path) => Answer::File(&self.files[file(path)?]),
            Question::Import { file: path, name } => {
                let file = file(path)?;
                let import = self.import(file, *name)?;
                // The package cannot declare the name of an import, too.
                let is_known = matches!(import, Import::Known(_));
                let is_repeated = is_known && self.is_declared(file, *name, budget)?;
                Answer::Import(match is_repeated {
                    true => Import::Known(Imported::Unclear),
                    false => import,
                })
            }
            Question::Dots { file: path, name } => {
                Answer::Dots(self.dots(&self.imports[file(path)?].dots, *name, budget)?)
            }
            Question::Scope {
                package,
                name,
                build,
            } => {
                let found = self.scopes.get(&(*package, *name));
                let work = Work::new(budget);
                let picked = self.pick(found, *package, build, &work)?;
                Answer::Picked {
                    picked,
                    steps: work.steps(),
                }
            }
            Question::Method {
                package,
                ty,
                name,
                build,
            } => {
                let found = self.methods.get(&(*package, *ty, *name));
                let work = Work::new(budget);
                let picked = self.pick(found, *package, build, &work)?;
                // A type cannot have a field with the name of a method.
                let is_repeated = matches!(picked, Picked::One(_))
                    && self.repeated.contains(&(*package, *ty, *name))
                    && self.has_field((*package, *ty), *name, build, &work)?;
                let picked = if is_repeated { Picked::Unclear } else { picked };
                Answer::Picked {
                    picked,
                    steps: work.steps(),
                }
            }
            Question::MethodNames { package, ty } => {
                let names = self.method_names.get(&(*package, *ty));
                let is_whole = !self.unread.contains(package);
                Answer::Names {
                    names: names.map_or(&[], |names| names),
                    is_whole,
                }
            }
            Question::Declared(key) => Answer::Declared(self.declared(*key)?),
            Question::Member(name) => {
                (self.has_unread_file || self.members.contains(name)).then_some(Answer::Yes)?
            }
            Question::Required(name) => self.required.contains(name).then_some(Answer::Yes)?,
            Question::ByMethod(name) => Answer::Types(self.by_method.get(name)?),
            Question::ByEmbedded(name) => Answer::Types(self.by_embedded.get(name)?),
            Question::Embedders { package, name } => {
                Answer::Types(self.embedders.get(&(*package, *name))?)
            }
        })
    }

    fn dots(&self, dots: &[Imported], name: Name, budget: &Budget) -> Option<Dots> {
        let mut found = Dots::default();
        if !budget.spend(2 * dots.len()) {
            return None;
        }
        for imported in dots {
            let Imported::Package(package) = imported else {
                found.has_unknown = true;
                found.has_missing |= !matches!(imported, Imported::Outside(_));
                continue;
            };
            let key = package.key;
            if self.scopes.contains_key(&(key, name)) || self.unread.contains(&key) {
                match &mut found.packages {
                    (place @ None, _) | (_, place @ None) => *place = Some(*package),
                    _ => found.has_more = true,
                }
            }
        }
        Some(found)
    }

    /// Whether the package of a file declares a name for this file. `None` without budget.
    fn is_declared(&self, file: usize, name: Name, budget: &Budget) -> Option<bool> {
        let info = &self.files[file];
        let package = info.package.key;
        let Some(candidates) = self.scopes.get(&(package, name)) else {
            return Some(false);
        };
        let build = Build {
            constraint: info.constraint,
            has_tests: info.is_test,
        };
        let picked = self.pick(Some(candidates), package, &build, &Work::new(budget))?;
        Some(matches!(picked, Picked::One(_) | Picked::Unclear))
    }

    /// Whether a struct type has a field with a name itself. `None` without budget.
    fn has_field(
        &self,
        ty: (Key, Name),
        name: Name,
        build: &Build,
        work: &Work<'_>,
    ) -> Option<bool> {
        let picked = self.pick(self.scopes.get(&ty), ty.0, build, work);
        let Some(Picked::One(found)) = picked else {
            return (!work.budget.is_spent()).then_some(false);
        };
        let place = self.places.get(&found.key)?;
        let decl = &self.code[place.file as usize].1.decls[place.decl as usize];
        let fields = decl.as_struct().map_or(&[][..], |ty| &ty.fields);
        let names = fields.iter().flat_map(|field| &field.names);
        let has_field = names.clone().any(|own| own.ident.name == name);
        work.spend(1 + names.count() / 4).then_some(has_field)
    }

    fn import(&self, file: usize, name: Name) -> Option<Import> {
        let imports = &self.imports[file];
        let find = |list: &[(Name, Imported)]| {
            let found = list.binary_search_by_key(&name, |(name, _)| *name);
            found.ok().map(|found| list[found].1)
        };
        if let Some(found) = find(&imports.names) {
            return Some(Import::Known(found));
        }
        // Go would not allow an import whose name nobody uses. So a name without a declaration is
        // one of the packages that nobody can look at, whatever their paths are. But names of
        // packages are not exported.
        let is_possible = |other: &Imported| !name.is_exported() || *other == Imported::Unclear;
        let other = || imports.unnamed.filter(is_possible);
        find(&imports.likely).or_else(other).map(Import::Likely)
    }

    fn declared(&self, key: Key) -> Option<Declared<'_>> {
        let place = self.places.get(&key)?;
        let (path, file) = &self.code[place.file as usize];
        let info = &self.files[place.file as usize];
        let own = &file.decls[place.decl as usize];
        let source = place.source as usize;
        let is_shared = own.names.len() > 1 || place.source != place.decl;
        if is_shared && file.decls[source].is_long {
            return None;
        }
        Some(Declared {
            key,
            package: info.package,
            file: Text::of(path),
            name: own.names[place.at as usize].ident.name,
            kind: Kind::of(own),
            at: place.at,
            iota: match own.data {
                DeclData::Const { iota, .. } => iota,
                _ => 0,
            },
            decl: &file.decls[source],
            literals: info.literals_of(place.source),
        })
    }

    /// Chooses the declaration that a build has.
    fn pick(
        &self,
        candidates: Option<&Candidates>,
        package: Key,
        build: &Build,
        work: &Work<'_>,
    ) -> Option<Picked> {
        let is_unread = self.unread.contains(&package);
        let Some(candidates) = candidates else {
            return is_unread.then_some(Picked::Unread);
        };
        let Some((own, world)) = self.constraints.get(&build.constraint) else {
            return Some(Picked::Unclear);
        };
        let usual = World::USUAL;
        // Without a build, only what is always there together with the file is certain.
        let is_guess = world.is_none() && candidates.len() > 1;
        let world = world.as_ref().unwrap_or(&usual);
        let mut found = None;
        for candidate in candidates {
            let info = &self.files[candidate.file as usize];
            let constraint = &self.constraints[&info.constraint].0;
            if !work.spend(2 + 2 * constraint.size) {
                return None;
            }
            if work.steps.get() > MAX_PICK {
                return Some(Picked::Unclear);
            }
            let is_there = match is_guess {
                true => constraint.is_always_with(own),
                false => info.constraint == build.constraint || constraint.holds(world),
            };
            let is_built = is_there && (!info.is_test || build.has_tests);
            if is_built && found.replace(candidate).is_some() {
                return Some(Picked::Unclear);
            }
        }
        // The one for this build can be in the text that could not be read.
        if found.is_none() && (is_unread || is_guess) {
            return Some(Picked::Unclear);
        }

        let Some(found) = found else {
            return Some(Picked::Elsewhere);
        };
        let place = self.places.get(&found.key)?;
        let decl = &self.code[place.file as usize].1.decls[place.decl as usize];
        Some(Picked::One(Found {
            key: found.key,
            kind: Kind::of(decl),
            is_generic: !decl.data.type_params().is_empty(),
            is_std: self.files[place.file as usize].package.is_std,
        }))
    }
}
