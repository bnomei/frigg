//! Repository-wide index of Go packages, declarations and interface candidates.
//! Build-dependent queries include the requesting file's constraints and test visibility
//! so incremental answers distinguish declarations selected by different builds.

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

/// Hash for paths and constraints, distinct from classified Go identifiers.
pub type Text = frigg_scip::Name;

stored! {
    /// Stored declarations or manifest directives for one source.
    #[derive(Debug)]
    pub enum Facts {
        File(File),
        Manifest(Manifest),
    }

    /// Visibility context for a package or method lookup.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Build {
        pub(crate) constraint: Text,
        /// Includes test-only declarations in this package.
        pub(crate) has_tests: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        /// File metadata keyed by path.
        File(Text),
        /// Potential package qualifier in a selector.
        Import { file: Text, name: Name },
        /// Dot imports that could supply an unqualified name.
        Dots { file: Text, name: Name },
        Scope { package: Key, name: Name, build: Build },
        Method { package: Key, ty: Name, name: Name, build: Build },
        /// Sorted across builds.
        MethodNames { package: Key, ty: Name },
        Declared(Key),
        /// Whether any project field or method has this name.
        Member(Name),
        /// Whether an interface requires this method.
        Required(Name),
        /// Candidate interfaces indexed by a required method.
        ByMethod(Name),
        /// Interfaces with no direct methods and types derived from the named interface.
        ByEmbedded(Name),
        /// Reverse dependencies through embedding or type definitions.
        Embedders { package: Key, name: Name },
        /// A missing embedded type could supply an interface's rarest method.
        ByOtherMethod(Name),
    }
}

/// Build-independent lookup key, not a unique declaration.
pub type TypeName = (Package, Name);

written! {
    #[derive(Debug, Clone, Copy)]
    pub enum Answer<'p> {
        File(&'p FileInfo),
        Import(Import),
        Dots(Dots),
        /// Round work to powers of two so small cost changes need not invalidate callers.
        Picked { picked: Picked, steps: u32 },
        /// Sorted method names and a completeness flag.
        Names { names: &'p [Name], is_whole: bool },
        Types(&'p [TypeName]),
        Declared(Declared<'p>),
        Yes,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Imported {
        Package(Package),
        /// Expected local package missing from the repository.
        Missing(Text),
        Outside(Text),
        /// Multiple unavailable packages. `is_own` tracks possible project types.
        Unnamed { is_own: bool },
        /// Possibly local, but not uniquely identifiable.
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
        /// More than two candidate packages make the result ambiguous.
        pub(crate) has_more: bool,
        /// At least one dot import has unknown contents.
        pub(crate) has_unknown: bool,
        /// An unknown import may refer to project code.
        pub(crate) has_missing: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Import {
        Known(Imported),
        /// Inferred from the path; a known declaration takes precedence.
        Likely(Imported),
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Picked {
        One(Found),
        Unclear,
        /// Declared only in other builds.
        Elsewhere,
        /// Only unreadable package text could supply this declaration.
        Unread,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Found {
        pub(crate) key: Key,
        pub(crate) kind: Kind,
        pub(crate) is_generic: bool,
        pub(crate) is_std: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Kind {
        Function,
        Method,
        Struct,
        Interface,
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
        /// Name index within the declaration.
        pub(crate) at: u32,
        pub(crate) iota: u32,
        /// For repeated constants, the declaration supplying the initializer.
        pub(crate) decl: &'p Decl,
        pub(crate) literals: &'p [Members],
    }

    /// Direct struct fields or interface methods in source order.
    #[derive(Debug, Default)]
    pub struct Members {
        /// Blank identifiers have no symbol.
        pub(crate) keys: Vec<Option<Key>>,
    }

    #[derive(Debug)]
    pub struct FileInfo {
        pub(crate) package: Package,
        /// Target package of an external test file.
        pub(crate) tested: Option<Key>,
        /// Only this file emits the package definition.
        pub(crate) is_first: bool,
        pub(crate) is_test: bool,
        pub(crate) constraint: Text,
        /// Also declared in another package file, possibly in another build.
        pub(crate) shared: Vec<Name>,
        /// Sorted keys of build variants that can miss references from shared files.
        pub(crate) alternatives: Vec<Key>,
        /// Import targets in source order.
        pub(crate) imports: Vec<Imported>,
        /// Flattened declaration keys in source order, with placeholders for blank names.
        keys: Vec<Option<Key>>,
        /// Struct and interface literals grouped by declaration index.
        literals: Vec<(u32, Vec<Members>)>,
        /// Method receiver names after resolving unambiguous aliases.
        receivers: Vec<(u32, Name)>,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DeclInfo<'p> {
    pub(crate) keys: &'p [Option<Key>],
    pub(crate) literals: &'p [Members],
    pub(crate) receiver: Option<Name>,
}

impl FileInfo {
    /// Checks name counts before pairing current syntax with stored keys.
    pub(crate) fn is_of(&self, file: &File) -> bool {
        self.keys.len() == count_names(file)
    }

    /// Aligns parsed declarations with stored metadata in source order.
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

/// Per-lookup cap; an over-budget selection stays open.
const MAX_PICK: usize = 50_000;

/// Charges lookup work to the project and reports it to the requesting file.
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

type Code = (String, File);

#[derive(Debug, Default)]
struct FileImports {
    /// Sorted explicit and known package names.
    names: Vec<(Name, Imported)>,
    /// Sorted names inferred from external import paths.
    likely: Vec<(Name, Imported)>,
    /// Fallback for packages with no matching path-derived name.
    unnamed: Option<Imported>,
    dots: Vec<Imported>,
}

/// Merge duplicate import names without discarding ambiguity.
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

#[derive(Debug, Clone, Copy)]
struct Candidate {
    key: Key,
    file: u32,
}

type Candidates = SmallVec<[Candidate; 1]>;

#[derive(Debug, Clone, Copy)]
struct Place {
    file: u32,
    decl: u32,
    /// Name index within a multi-name declaration.
    at: u32,
    /// Initializer source for a repeated constant.
    source: u32,
}

#[derive(Debug, Default)]
pub struct Project {
    code: Vec<Code>,
    files: Vec<FileInfo>,
    imports: Vec<FileImports>,
    by_path: FxHashMap<Text, u32>,
    constraints: Constraints,
    scopes: FxHashMap<(Key, Name), Candidates>,
    /// Keyed by package, receiver type and method name.
    methods: FxHashMap<(Key, Name, Name), Candidates>,
    method_names: FxHashMap<(Key, Name), Vec<Name>>,
    /// Potential field/method collisions across all builds.
    repeated: FxHashSet<(Key, Name, Name)>,
    places: FxHashMap<Key, Place>,
    /// Packages with possible unparsed declarations.
    unread: FxHashSet<Key>,
    has_unread_file: bool,
    members: FxHashSet<Name>,
    /// Method names required by interfaces.
    required: FxHashSet<Name>,
    /// Index each interface by its rarest declared method to narrow candidate searches.
    by_method: FxHashMap<Name, Vec<TypeName>>,
    /// Other declared methods of project interfaces, queried only for open method sets.
    by_other_method: FxHashMap<Name, Vec<TypeName>>,
    by_embedded: FxHashMap<Name, Vec<TypeName>>,
    embedders: FxHashMap<(Key, Name), Vec<TypeName>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PackageKey<'a> {
    dir: &'a str,
    name: Name,
    /// Isolates standalone programs in the same directory.
    file: Option<&'a str>,
    is_std: bool,
}

struct PackageInfo<'a> {
    package: Package,
    name: Name,
    dir: &'a str,
    files: Vec<u32>,
    /// Directory import target, distinct from a Go `main` package.
    is_main: bool,
    /// Equally ranked packages make the directory ambiguous.
    is_doubtful: bool,
    is_alone: bool,
}

impl PackageInfo<'_> {
    /// Prefer `doc.go`, then a namesake file, then non-test files for package navigation.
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

/// Each distinct constraint shares a build selection, including failed searches.
type Constraints = FxHashMap<Text, (Constraint, Option<World>)>;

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

/// Groups files by directory and declared package, isolating standalone programs.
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
            // Bundled source paths are package paths, not filenames.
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

    // Prefer an ordinary package in the default build over commands and test-only packages.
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
        let info = |package| PackageInfo {
            package,
            name: key.name,
            dir: key.dir,
            files,
            is_main: is_main && !key.is_std,
            // External test packages and `documentation` may coexist with a package.
            is_doubtful: main == Some(usize::MAX) && rank > 1 && !key.is_std,
            is_alone: key.file.is_some(),
        };
        if key.is_std {
            let key = symbols.outside_package(key.dir);
            return info(Package { key, is_std: true });
        }
        let module = module(key.dir).map(|number| &modules.all[number]);
        let module = module.filter(|module| !module.path.is_empty());
        let vendored = key.dir.rsplit_once("vendor/");
        let vendored = vendored.filter(|(dir, _)| dir.is_empty() || dir.ends_with('/'));
        // The symbol already includes the module prefix.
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
        // Disambiguate modules sharing an import path by repository directory.
        if !seen.insert((module, path.clone())) {
            path = format!("{path} [{}]", key.dir);
        }
        info(Package {
            key: symbols.share(module, Suffix::Namespace, &path),
            is_std: false,
        })
    });
    packages.collect()
}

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
    // `None` denotes conflicting packages or a directory with only unreadable files.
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
            // In the Go repository, prefer standard library source over bundled declarations.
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
                // A nameless module may own this import.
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

/// Assigns stable member keys to struct and interface literals.
struct Literals<'a> {
    symbols: &'a mut Symbols,
    budget: &'a Budget,
    names: &'a mut FxHashSet<Name>,
    required: &'a mut FxHashSet<Name>,
    found: Vec<Members>,
}

/// Enclosing symbol and next sibling literal index.
struct Around {
    key: Key,
    count: u32,
}

impl Literals<'_> {
    /// Traversal order must match the parser's literal numbering.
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
        // Truncated traversal leaves unvisited literals unkeyed and their members open.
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

    /// Allocate member keys only if the literal index agrees with the parser.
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
                // Only position distinguishes these nested literals from their parent.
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

struct Known<'a> {
    code: &'a [Code],
    scopes: &'a FxHashMap<(Key, Name), Candidates>,
    aliases: &'a FxHashSet<(Key, Name)>,
    places: &'a FxHashMap<Key, Place>,
}

impl<'a> Known<'a> {
    /// Follows unambiguous receiver aliases. When the alias varies by build, retaining
    /// the alias as owner leaves the method open rather than attaching it to the wrong type.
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

    /// Union of direct fields across build variants.
    fn fields(&self, package: Key, ty: Name) -> FxHashSet<Name> {
        let candidates = self.scopes.get(&(package, ty)).into_iter().flatten();
        let structs = candidates.filter_map(|candidate| self.decl(*candidate).0.as_struct());
        let fields = structs
            .flat_map(|ty| &ty.fields)
            .flat_map(|field| &field.names);
        fields.map(|name| name.ident.name).collect()
    }

    fn decl(&self, candidate: Candidate) -> (&'a Decl, usize) {
        let place = self.places[&candidate.key];
        let (_, file) = &self.code[place.file as usize];
        (&file.decls[place.decl as usize], place.at as usize)
    }
}

impl Project {
    /// The first `library` sources are bundled standard library packages.
    pub(crate) fn new(
        sources: Vec<Source<Facts>>,
        library: usize,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Self {
        let mut code = Vec::new();
        let mut manifests = Vec::new();
        // An unreadable file may be the directory's only package source.
        let mut unread = FxHashSet::default();
        // Files without a package clause can still contribute declarations to a sibling package.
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
                alternatives: Vec::new(),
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
            constraints,
            scopes,
            methods,
            method_names,
            repeated,
            places,
            members,
            required,
            ..
        } = self;
        // The predeclared `error` interface requires Error even without a source declaration.
        required.insert(Name::of("Error"));
        let mut aliases = FxHashSet::default();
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
                // Allocate type symbols before their methods to avoid naming collisions.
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
                        // Go forbids references to `init` functions.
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
                // Even `var _ = …` needs an owner for nested literals.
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

        // Portable callers prefer the usual build. A different build's declaration can
        // therefore miss uses, even when every caller resolved. Compare only candidates
        // in the same package and, for methods, on the same receiver.
        let world = |file: &FileInfo| constraints[&file.constraint].1.as_ref();
        let groups = scopes.values().chain(methods.values());
        for candidates in groups.filter(|all| all.len() > 1) {
            if !budget.spend(candidates.len()) {
                return;
            }
            let mut builds = candidates
                .iter()
                .filter_map(|c| world(&files[c.file as usize]));
            let Some(first) = builds.next() else { continue };
            if builds.all(|other| other == first) {
                continue;
            }
            for candidate in candidates {
                let file = &mut files[candidate.file as usize];
                if world(file).is_some_and(|build| *build != World::USUAL) {
                    file.alternatives.push(candidate.key);
                }
            }
        }
        for file in files {
            file.shared.sort_unstable();
            file.alternatives.sort_unstable();
        }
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
                        // Zero local declarations do not rule out promotion from an external type.
                        let rarest = methods.clone().min_by_key(|name| (counts.get(name), *name));
                        match rarest {
                            Some(method) => {
                                self.by_method.entry(method).or_default().push(own);
                                if !info.package.is_std {
                                    for other in methods.filter(|name| *name != method) {
                                        self.by_other_method.entry(other).or_default().push(own);
                                    }
                                }
                            }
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
            .chain(self.by_other_method.values_mut())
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
                // A package-level declaration conflicts with a file's import of the same name.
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
            Question::ByOtherMethod(name) => Answer::Types(self.by_other_method.get(name)?),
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

    /// Tests visibility in the importing file's build. `None` signals budget exhaustion.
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

    /// Tests direct fields only; `None` signals an unavailable answer.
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
        // Go disallows unused imports. An unbound qualifier may name an unknown package
        // even without a matching path; avoid this fallback for exported names.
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

    /// Selects the unique visible declaration for the requesting build.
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
        // With no build, disambiguate multiple candidates only by guaranteed co-inclusion.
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
        // Unread text can supply the declaration missing from this build.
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
