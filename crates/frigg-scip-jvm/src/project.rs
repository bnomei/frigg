//! Project-wide declaration index, source-set visibility and incremental queries.
//!
//! Java and Kotlin spellings share a declaration key. Member lookup filters aliases
//! by the caller's language, so a Java getter can answer a Kotlin property query
//! without creating a second declaration.

use std::collections::hash_map::Entry;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

use frigg_scip::{Budget, Key, Name, Out, Source, Suffix, Symbols, Written, stored, written};
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet, FxHasher};

use crate::ast::{
    Class, ClassIndex, ClassKind, Code, Facts, Flags, Gap, Language, MAX_PATH, Member, MemberIndex,
    MemberKind, Owner, Primitive, ProtoType, TypeId, TypeRef,
};
use crate::builder::DECLARATION;
use crate::types::{Args, Likely, Null, Path, PathId, Ty};

stored! {
    /// Incremental lookup dependency. File names identify paths.
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        /// File-local declaration keys and member metadata.
        File(Name),
        /// Built-in JVM classes.
        Known,
        Package(PathId),
        /// A schema could generate this Java type or Kotlin DSL object.
        ProtoType(PathId),
        /// One enum constant or Kotlin DSL property of a particular schema type.
        ProtoValue { at: PathId, value: Name },
        /// Source-set lookup for a top-level class or alias. `is_in_gap` indicates a possible
        /// declaration in an unparseable file with an unknown package.
        Class { from: Name, at: PathId, is_in_gap: bool },
        /// Functions, properties and aliases at the top of Kotlin files, for a source set.
        Functions { from: Name, at: PathId },
        /// Directly nested class.
        Nested { class: Key, name: Name },
        /// Class metadata before type resolution.
        Info(Key),
        /// Class metadata with resolved header types.
        Header(Key),
        /// Transitive class hierarchy.
        Above(Key),
        /// The members that a class itself declares.
        Own { class: Key, name: Name },
        /// Declared and inherited members under a language-specific name.
        Find { class: Key, name: Name, language: Language },
        Member(Key),
        /// Declared or inferred member type.
        Type(Key),
        /// Upper bound of a type parameter.
        Bound(Key),
        /// Single abstract method of a functional interface.
        Function(Key),
        /// Possible project declaration, including names in parse gaps.
        Declared(Name),
        /// Narrow top-level and nested lookup to the packages and classes containing this name.
        Places(Name),
        /// The member of a class with this name, if there is only one in the project.
        OnlyMember(Name),
        /// Member extensions with this name.
        Extensions(Name),
        /// A parse gap contains this name or a file is unreadable.
        Gap(Name),
        /// Possible packages of files with no readable text.
        Blanks,
        /// Platform implementations of an `expect` declaration visible to this source set.
        Actuals { from: Name, key: Key },
        /// Common declaration for a platform implementation.
        Expected(Key),
    }
}

written! {
    /// A message and its Kotlin DSL share the qualified message path for field queries.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Proto {
        Enum,
        Message(PathId),
        Dsl(PathId),
    }

    #[derive(Debug, Clone)]
    pub enum Answer<'p> {
        Yes,
        Proto(Proto),
        /// Ambiguous or incomplete candidate set.
        Open,
        /// Lookup exceeded a candidate limit.
        Cut,
        Key(Key),
        Alias(Key),
        /// Declaration with uncertain source-set visibility. See [`SourceSet::sees`].
        Far(Key),
        Keys(Arc<[Key]>),
        /// Group top-level declarations by certain and uncertain visibility.
        Tops { near: Arc<[Key]>, far: Arc<[Key]> },
        /// Whether files of the project are directly in the package.
        Package { is_own: bool },
        Found(Arc<[Found]>),
        File(Own<'p>),
        Known(&'p Known),
        Class(&'p ClassInfo),
        Header { info: &'p ClassInfo, types: Option<&'p ClassTypes> },
        Above(Arc<Above>),
        Member { info: &'p MemberInfo, types: Option<&'p Signature> },
        Type(&'p Ty),
        Places(Places),
        Blanks(&'p [Blank]),
        /// The only declaration is a fixed-arity Java method.
        JavaArity(u8),
    }

    /// Possible package for a file with no readable contents.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Blank {
        pub package: PathId,
        /// Whether it is a Kotlin file, which can have functions at its top.
        pub is_kotlin: bool,
    }

    /// Possible locations of a top-level or nested declaration by name.
    #[derive(Debug, Clone, Default)]
    pub struct Places {
        /// Declaring packages, or `None` above the location limit.
        pub packages: Option<Arc<[PathId]>>,
        /// Directly enclosing classes, or `None` above the location limit.
        pub classes: Option<Arc<[Key]>>,
        /// An unparseable file mentions the name.
        pub is_in_gap: bool,
        /// A file mentioning the name has no known package.
        pub is_anywhere: bool,
    }

    /// Declaration keys in the same order as the file's fact tables.
    #[derive(Debug)]
    pub struct FileKeys {
        pub classes: Vec<Key>,
        /// `actual` classes use the corresponding `expect` key for type identity.
        pub types: Vec<Key>,
        pub members: Vec<Key>,
        pub package: Path,
        pub set: Name,
        pub is_std: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Named {
        pub name: Name,
        pub key: Key,
        pub is_bounded: bool,
        pub is_out: bool,
        pub is_in: bool,
    }

    #[derive(Debug)]
    pub struct ClassInfo {
        pub name: Name,
        pub kind: ClassKind,
        pub flags: Flags,
        pub language: Language,
        pub file: Name,
        pub package: Path,
        /// The class directly around it.
        pub owner: Option<Key>,
        pub parameters: Box<[Named]>,
        pub companion: Option<Key>,
        /// Bundled library declaration, not a project class.
        pub is_std: bool,
        /// Whether an `actual typealias` stands for it on a platform.
        pub has_alias: bool,
    }

    /// Resolved class header.
    #[derive(Debug, Default)]
    pub struct ClassTypes {
        /// Classes come before interfaces.
        pub supers: Box<[Ty]>,
        /// Upper bounds in type parameter order.
        pub bounds: Box<[Ty]>,
    }

    /// Class hierarchy with substituted type arguments.
    #[derive(Debug, Clone, Default)]
    pub struct Above {
        pub parameters: Box<[Named]>,
        /// With type arguments in terms of its own parameters. The class itself comes first.
        pub classes: Vec<(Key, Args)>,
        /// Supertypes that are not in the project.
        pub outside: Vec<Path>,
        /// `expect` classes paired with platform-specific `actual typealias` targets.
        pub aliased: Vec<(Key, Ty)>,
        /// An `expect` class may gain platform-specific members.
        pub is_expected: bool,
        /// The supertype list may be incomplete.
        pub is_open: bool,
        /// Missing supertypes may include project classes, not just library classes.
        pub is_unknown: bool,
        /// Length of the prefix before the first unknown supertype.
        pub certain: Option<u32>,
        /// Prefix before the first superclass in another package. Package-private members
        /// cannot be inherited across that boundary.
        pub near: u32,
        /// A parse failure or traversal limit invalidated the hierarchy.
        pub is_cut: bool,
        /// At least one class may have generated members.
        pub has_more: bool,
    }

    #[derive(Debug, Clone)]
    pub struct Found {
        pub member: Key,
        /// The class that declares it.
        pub class: Key,
        /// Its type arguments in terms of the parameters of the class that was asked about.
        pub args: Args,
        /// An unknown nearer supertype may shadow this member.
        pub is_doubtful: bool,
        /// Package-private inheritance interrupted by a class in another package.
        pub is_far: bool,
    }

    #[derive(Debug)]
    pub struct ValueInfo {
        pub name: Name,
        pub key: Key,
        pub is_vararg: bool,
        pub has_default: bool,
        /// Callers do not pass it.
        pub is_context: bool,
        /// The property that it declares too.
        pub property: Option<Key>,
    }

    #[derive(Debug)]
    pub struct MemberInfo {
        pub name: Name,
        pub kind: MemberKind,
        pub flags: Flags,
        pub language: Language,
        pub file: Name,
        pub package: Path,
        /// Declaring class, absent for local functions.
        pub owner: Option<Key>,
        pub parameters: Box<[Named]>,
        pub values: Box<[ValueInfo]>,
        pub is_std: bool,
        /// Top-level Kotlin declaration.
        pub is_top: bool,
        pub has_jvm_overloads: bool,
        /// A property and its accessor share the same spelling, as in `isX` and `isX()`.
        pub has_one_name: bool,
    }

    /// Resolved member signature before call-site substitution.
    #[derive(Debug, Default)]
    pub struct Signature {
        pub values: Box<[Ty]>,
        pub values_null: Box<[Null]>,
        /// Declared value, return or alias type. Absent types may require inference.
        pub ty: Option<Ty>,
        pub null: Null,
        pub receiver: Option<Box<Ty>>,
        /// Extension receiver nullability.
        pub receiver_null: Null,
        pub bounds: Box<[Ty]>,
    }

    /// Built-in classes used to type literals and operators.
    #[derive(Debug, Clone, Copy)]
    pub struct Known {
        pub object: Key,
        /// `?` and `*` in types.
        pub some: Key,
        /// Common supertype of Kotlin functions.
        pub function: Key,
        pub text: Key,
        pub class: Key,
        pub kotlin_class: Key,
        pub enumeration: Key,
        pub record: Key,
        pub annotation: Key,
        pub iterable: Key,
        pub comparable: Key,
        pub map: Key,
        pub entry: Key,
        pub throwable: Key,
        pub int_range: Key,
        pub long_range: Key,
        pub char_range: Key,
        /// The classes of Java that hold primitive values.
        pub boxes: Boxes,
        /// Kotlin counterparts of primitive types.
        pub numbers: Boxes,
        pub array: Key,
    }

    #[derive(Debug, Clone, Copy)]
    pub struct Boxes {
        pub boolean: Key,
        pub byte: Key,
        pub short: Key,
        pub char: Key,
        pub int: Key,
        pub long: Key,
        pub float: Key,
        pub double: Key,
    }
}

impl Boxes {
    pub(crate) fn of(&self, primitive: Primitive) -> Key {
        match primitive {
            Primitive::Boolean => self.boolean,
            Primitive::Byte => self.byte,
            Primitive::Short => self.short,
            Primitive::Char => self.char,
            Primitive::Int => self.int,
            Primitive::Long => self.long,
            Primitive::Float => self.float,
            Primitive::Double => self.double,
        }
    }
}

/// The directory that the packages of a file start in, such as `core/src/main/java`.
#[derive(Debug)]
struct SourceSet {
    module: Vec<Box<str>>,
    /// `main`, `test`, `commonMain`, or the name of the directory.
    name: Box<str>,
    purpose: Purpose,
    platforms: Platforms,
    /// The directory structure matches the package or a recognized source layout.
    is_certain: bool,
    /// Bundled library source set.
    is_std: bool,
    /// Full source root used in symbols.
    root: Box<str>,
    place: Name,
    /// Isolated data directory, if any.
    data: Option<Name>,
}

/// Isolate declarations in data directories such as `src/test/resources` and `testData`.
fn data_in(directory: &str) -> Option<Name> {
    let mut before = ["", ""];
    let mut end = 0;
    directory.split('/').find_map(|name| {
        end += name.len() + 1;
        let is_data = match name {
            "testData" | "testdata" | "test-data" | "test_data" => true,
            "resources" => before[0] == "src",
            _ => false,
        };
        before = [before[1], name];
        is_data.then(|| Name::of(&directory[..end - 1]))
    })
}

fn data_around(path: &str) -> Option<Name> {
    data_in(path.rsplit_once('/')?.0)
}

/// Source-set role inferred from its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Main,
    Test,
    Unknown,
}

/// The platforms that code of a multiplatform project is for, by the name of its source set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platforms {
    /// `main`, `test` and others that are not from a multiplatform project.
    Plain,
    /// Platform cannot be inferred from the source-set name.
    Unknown,
    /// One bit per platform.
    Some(u8),
}

impl Platforms {
    const COMMON: Self = Self::Some(u8::MAX);

    /// Those of `jvmMain` or `commonTest`.
    fn of(name: &str) -> Self {
        let platform = name.strip_suffix("Main").or(name.strip_suffix("Test"));
        platform.map_or(Self::Plain, Self::of_platform)
    }

    /// Those of `jvm` or `nonJs`.
    fn of_platform(name: &str) -> Self {
        let bits = |word: &str| match word.trim_end_matches(|char: char| char.is_ascii_digit()) {
            "jvm" => 1,
            "android" => 2,
            "js" => 4,
            "wasm" => 8,
            "web" => 12,
            "apple" | "darwin" | "ios" | "macos" | "tvos" | "watchos" => 16,
            "linux" => 32,
            "mingw" | "windows" => 64,
            "unix" => 48,
            "nix" => 176,
            "native" | "posix" => 240,
            _ => 0,
        };
        // The words of `commonJvmAndroid` and `nonJs`.
        let starts = name
            .char_indices()
            .filter(|(_, char)| char.is_ascii_uppercase());
        let mut words = Vec::new();
        let mut start = 0;
        for (end, _) in starts.chain([(name.len(), ' ')]) {
            words.push(name[start..end].to_ascii_lowercase());
            start = end;
        }
        let (mut some, mut others) = (0u8, 0u8);
        let mut before = "";
        for word in &words {
            match (before, word.as_str()) {
                // `wasmJs` is not JavaScript.
                ("wasm", "js") => {}
                // `androidNative` is not Android.
                ("android", word) if word.starts_with("native") => some = some & !2 | 128,
                ("non", word) => others |= bits(word),
                (_, word) => some |= bits(word),
            }
            before = word;
        }
        match (some, others) {
            (0, 0) if words.first().is_some_and(|word| word == "common") => Self::COMMON,
            (0, 0) => Self::Unknown,
            (0, others) => Self::Some(!others),
            // Preserve the Apple family in `appleNonMacos`.
            (some, others) if some & !others == 0 => Self::Some(some),
            (some, others) => Self::Some(some & !others),
        }
    }

    fn is_known(self) -> bool {
        matches!(self, Self::Some(_))
    }

    /// Prefer platform-specific code over shared code.
    fn narrowness(self) -> usize {
        match self {
            Self::Plain | Self::Unknown => 0,
            Self::Some(own) => 8 - own.count_ones() as usize,
        }
    }

    fn see(self, others: Self) -> Likely {
        match (self, others) {
            (_, Self::Plain | Self::COMMON) => Likely::Yes,
            // Common code uses nothing that is not for all platforms.
            (Self::COMMON, _) => Likely::No,
            (Self::Unknown, _) | (_, Self::Unknown) => Likely::Maybe,
            (Self::Plain, Self::Some(others)) => Likely::when(others & 3 != 0),
            (Self::Some(own), Self::Some(others)) => Likely::when(own & !others == 0),
        }
    }
}

/// The modules with directories such as `common/src` and `jvm/test`, by their paths.
#[derive(Debug, Default)]
struct ShortModules<'s> {
    /// Whether it has common code, and code for some platforms.
    found: FxHashMap<&'s str, (bool, bool)>,
    /// A mixed module establishes the layout for common-only modules too.
    is_used: bool,
    /// The directories with a `build.gradle.kts`.
    builds: FxHashSet<&'s str>,
}

impl<'s> ShortModules<'s> {
    fn find(path: &str) -> impl Iterator<Item = (&str, &str, usize)> {
        let ends = path.match_indices('/').map(|(end, _)| end);
        ends.filter_map(move |end| {
            let before = path[..end].strip_suffix("/src");
            let before = before.or_else(|| path[..end].strip_suffix("/test"))?;
            let (module, name) = before.rsplit_once('/').unwrap_or(("", before));
            // `jvm/src/main/java` is not such a directory.
            let is_long = path[end + 1..].split('/').nth(1).is_some_and(is_language);
            (!is_long).then_some((module, name, end))
        })
    }

    fn add(&mut self, path: &'s str) {
        if path.ends_with(".gradle.kts") {
            self.builds
                .insert(path.rsplit_once('/').map_or("", |(place, _)| place));
        }
        for (module, name, _) in Self::find(path) {
            let stem = name.strip_suffix("Main").or(name.strip_suffix("Test"));
            let platforms = Platforms::of_platform(stem.unwrap_or(name));
            if platforms != Platforms::Unknown {
                let found = self.found.entry(module).or_default();
                found.0 |= platforms == Platforms::COMMON;
                found.1 |= platforms != Platforms::COMMON;
                self.is_used |= *found == (true, true);
            }
        }
    }

    /// Module path, source-set directory and byte offset of the source root's end.
    fn of<'t>(&self, path: &'t str) -> Option<(&'t str, &'t str, usize)> {
        if !self.is_used {
            return None;
        }
        let has_common = |module: &str| self.found.get(module).is_some_and(|found| found.0);
        let with_common = Self::find(path).find(|(module, ..)| has_common(module));
        // A module for one platform has only `darwin/src`, and `rx3/src` can be a module too.
        let is_module = |place: &str| self.builds.contains(place);
        with_common.or_else(|| {
            Self::find(path).find(|(module, name, _)| {
                let start = module.len() + usize::from(!module.is_empty());
                is_module(module) && !is_module(&path[..start + name.len()])
            })
        })
    }
}

fn is_language(name: &str) -> bool {
    matches!(name, "java" | "kotlin" | "groovy" | "scala")
}

impl SourceSet {
    /// Locate `src` in layouts like `src/main/java`. A trailing `src/main` also
    /// qualifies unless `main` is the final package component.
    fn marked(parts: &[&str], package: &[&str]) -> Option<usize> {
        (0..parts.len().saturating_sub(1)).rev().find(|at| {
            parts[*at] == "src"
                && match parts.get(at + 2) {
                    Some(follows) => is_language(follows),
                    None => package.last() != parts.last(),
                }
        })
    }

    /// Infer the source root from the file path and declared package.
    fn new(path: &str, package: &[&str], modules: &ShortModules<'_>) -> Self {
        let mut parts = path.split('/').collect::<Vec<_>>();
        parts.pop();
        let marked = Self::marked(&parts, package);
        if marked.is_none_or(|at| at + 2 == parts.len())
            && let Some((module, directory, end)) = modules.of(path)
        {
            let stem = directory.strip_suffix("Main");
            let stem = stem.or(directory.strip_suffix("Test")).unwrap_or(directory);
            let is_test = path[..end].ends_with("/test") || directory.ends_with("Test");
            let (purpose, suffix) = match is_test {
                true => (Purpose::Test, "Test"),
                false => (Purpose::Main, "Main"),
            };
            return Self {
                place: Name::of(module),
                module: module.split('/').map(Into::into).collect(),
                name: format!("{stem}{suffix}").into(),
                purpose,
                platforms: Platforms::of_platform(stem),
                is_certain: true,
                is_std: false,
                root: path[..end].into(),
                data: data_in(&path[..end]),
            };
        }
        // Below `src/main/java`, or else above the directories that repeat the package.
        let mut is_certain = true;
        let (module, name, end) = match marked {
            Some(at) => (at, parts[at + 1], at + 2),
            None => {
                let mut end = parts.len();
                for name in package.iter().rev() {
                    if end == 0 || parts[end - 1] != *name {
                        break;
                    }
                    end -= 1;
                }
                let is_plain = |name: &str| {
                    matches!(
                        name,
                        "src" | "source" | "sources" | "java" | "kotlin" | "main"
                    )
                };
                let is_test = |name: &str| name.to_ascii_lowercase().starts_with("test");
                match end.checked_sub(1) {
                    Some(last) if is_plain(parts[last]) => (last, "main", end),
                    Some(last) if is_test(parts[last]) => (last, parts[last], end),
                    _ => {
                        is_certain = end < parts.len();
                        (end, "main", end)
                    }
                }
            }
        };
        let platforms = Platforms::of(name);
        let is_named = marked.is_some() || end > module;
        let is_for_tests = |part: &&str| matches!(*part, "test" | "tests" | "testData");
        let is_platform = platforms != Platforms::Plain && name.ends_with("Main");
        let purpose = match name {
            "testFixtures" => Purpose::Unknown,
            "test" | "tests" | "testSrc" => Purpose::Test,
            // `androidTest` and `testDebug`.
            _ if marked.is_some() && (name.contains("Test") || name.starts_with("test")) => {
                Purpose::Test
            }
            "main" if is_named => Purpose::Main,
            // Projects used as test input.
            _ if marked.is_none() && parts[..module].iter().any(is_for_tests) => Purpose::Test,
            _ if is_platform => Purpose::Main,
            _ => Purpose::Unknown,
        };
        let root = parts[..end].join("/");
        Self {
            place: Name::of(&parts[..module].join("/")),
            module: parts[..module].iter().map(|part| (*part).into()).collect(),
            name: name.into(),
            purpose,
            platforms,
            is_certain,
            is_std: false,
            data: data_in(&root),
            root: root.into(),
        }
    }

    /// Approximate visibility from paths. Cross-module dependencies need build metadata
    /// and therefore remain uncertain.
    fn sees(&self, other: &Self) -> Likely {
        if self.root == other.root || other.is_std {
            return Likely::Yes;
        }
        if other.data.is_some() && self.data != other.data {
            return Likely::No;
        }
        let platforms = self.see_platforms(other);
        match (self.purpose, other.purpose) {
            (Purpose::Main, Purpose::Test) => Likely::No,
            _ if self.module != other.module => platforms.and(Likely::Maybe),
            // Tests for one platform use those for all, but `integrationTest` may not use `test`.
            (Purpose::Test, Purpose::Test)
                if self.platforms.is_known() && other.platforms.is_known() =>
            {
                platforms
            }
            (_, Purpose::Main) => platforms,
            _ => platforms.and(Likely::Maybe),
        }
    }

    fn see_platforms(&self, other: &Self) -> Likely {
        let platform = |set: &'_ Self| {
            let platform = set.name.strip_suffix("Main");
            let platform = platform.or(set.name.strip_suffix("Test"));
            platform.unwrap_or_default().to_owned()
        };
        // Matching prefixes such as `concurrentTest` and `concurrentMain` imply a shared platform.
        match self.module == other.module && platform(self) == platform(other) {
            true => Likely::Yes,
            false => self.platforms.see(other.platforms),
        }
    }

    /// Can a nearer source set rule out this alternative?
    fn is_settled(&self, best: &Self, other: &Self) -> bool {
        let is_own = |set: &Self| set.module == self.module;
        if best.root == self.root || other.is_std || best.is_std {
            return true;
        }
        match (is_own(best), is_own(other)) {
            // `integrationTest` may see a `test` declaration that shadows one in `main`.
            (true, true) => {
                self.sees(other) == Likely::Yes
                    || (best.purpose, other.purpose) != (Purpose::Main, Purpose::Test)
            }
            (true, false) => true,
            (false, _) => {
                best.module == other.module
                    || best.is_certain && !other.is_certain
                    || self.is_for(best)
                    || self.module.starts_with(&best.module)
                    // `android/guava` and `guava` are two copies.
                    || best.module.last() == other.module.last()
            }
        }
    }

    /// Match a test module to its target, as in `guava-tests` and `guava`.
    fn is_for(&self, other: &Self) -> bool {
        let pairs = self.module.iter().zip(&other.module);
        let shared = pairs.take_while(|(one, other)| one == other).count();
        let next = |set: &Self| set.module.get(shared).cloned().unwrap_or_default();
        let (own, theirs) = (next(self), next(other));
        !theirs.is_empty()
            && own
                .strip_prefix(&*theirs)
                .is_some_and(|rest| rest.starts_with(['-', '_', '.']))
    }

    /// Lexicographic candidate rank, highest first.
    fn closeness(&self, other: &Self, is_expected: bool) -> [usize; 10] {
        if self.root == other.root {
            return [usize::MAX; 10];
        }
        let pairs = self.module.iter().zip(&other.module);
        let shared = pairs.take_while(|(one, other)| one == other).count();
        let is_same = shared == self.module.len() && shared == other.module.len();
        let same_start = |one: &str, other: &str| {
            let pairs = one.bytes().zip(other.bytes());
            pairs.take_while(|(one, other)| one == other).count()
        };
        [
            usize::from(is_same),
            // Prefer bundled Java declarations outside the defining module, but let project
            // sources override optional library descriptions such as coroutines.
            match other.is_std {
                true if &*other.root == LIBRARY => 2,
                true => 0,
                false => 1,
            },
            usize::from(self.see_platforms(other) == Likely::Yes),
            shared + usize::from(is_same),
            usize::from(self.is_for(other)),
            // Prefer a nearby sibling over a more deeply nested copy.
            usize::MAX - other.module.len(),
            if is_same {
                same_start(&self.name, &other.name)
            } else {
                0
            },
            other.platforms.narrowness(),
            usize::from(&*other.name == "main"),
            usize::from(is_expected),
        ]
    }
}

/// Top-level package declaration.
#[derive(Debug, Clone, Copy)]
struct Spot {
    key: Key,
    set: u32,
    is_alias: bool,
    is_expected: bool,
    /// Fingerprint of written types, before resolution.
    shape: u64,
}

/// Batch a file's own member metadata into one incremental dependency.
#[derive(Debug, Clone, Copy)]
pub struct Own<'p> {
    pub keys: &'p FileKeys,
    all: &'p Table<MemberEntry>,
}

impl<'p> Own<'p> {
    pub(crate) fn member(&self, key: Key, file: Name) -> Option<AboutMember<'p>> {
        let entry = self.all.get(&key)?;
        (entry.info.file == file).then(|| (&entry.info, entry.types.get()))
    }
}

impl Written for Own<'_> {
    fn write(&self, out: &mut Out) {
        self.keys.write(out);
        for key in &self.keys.members {
            let entry = self.all.get(key);
            entry
                .map(|entry| (&entry.info, entry.types.get()))
                .write(out);
        }
    }
}

/// A member, and the types in its declaration if they are known.
pub(crate) type AboutMember<'p> = (&'p MemberInfo, Option<&'p Signature>);

#[derive(Debug)]
pub struct ClassEntry {
    pub info: ClassInfo,
    pub file: u32,
    pub index: ClassIndex,
    pub types: OnceLock<ClassTypes>,
    pub above: OnceLock<Arc<Above>>,
    pub function: OnceLock<Option<Found>>,
}

#[derive(Debug)]
pub struct MemberEntry {
    pub info: MemberInfo,
    pub file: u32,
    pub index: MemberIndex,
    pub types: OnceLock<Signature>,
    /// Type inferred from the member body.
    pub inferred: OnceLock<Box<Ty>>,
}

/// Dense declaration storage with a key-to-index map to avoid spare slots for large entries.
#[derive(Debug)]
pub struct Table<T> {
    numbers: FxHashMap<Key, u32>,
    entries: Vec<T>,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self {
            numbers: FxHashMap::default(),
            entries: Vec::new(),
        }
    }
}

impl<T> Table<T> {
    fn with_capacity(count: usize) -> Self {
        Self {
            numbers: FxHashMap::with_capacity_and_hasher(count, FxBuildHasher),
            entries: Vec::with_capacity(count),
        }
    }

    fn insert(&mut self, key: Key, entry: T) {
        self.numbers.insert(key, self.entries.len() as u32);
        self.entries.push(entry);
    }

    pub(crate) fn get(&self, key: &Key) -> Option<&T> {
        self.entries.get(*self.numbers.get(key)? as usize)
    }

    fn get_mut(&mut self, key: &Key) -> Option<&mut T> {
        self.entries.get_mut(*self.numbers.get(key)? as usize)
    }

    pub(crate) fn has(&self, key: &Key) -> bool {
        self.numbers.contains_key(key)
    }
}

/// Per-key lists preserving insertion order.
#[derive(Debug)]
pub struct Lists<K, V> {
    /// Start offset and length for each key.
    places: FxHashMap<K, (u32, u32)>,
    values: Box<[V]>,
}

impl<K, V> Default for Lists<K, V> {
    fn default() -> Self {
        Self {
            places: FxHashMap::default(),
            values: Box::default(),
        }
    }
}

impl<K: Copy + Ord + Hash, V> Lists<K, V> {
    fn new(mut pairs: Vec<(K, V)>) -> Self {
        pairs.sort_by_key(|(key, _)| *key);
        let same = || pairs.chunk_by(|(one, _), (other, _)| one == other);
        let mut places = FxHashMap::with_capacity_and_hasher(same().count(), FxBuildHasher);
        let mut start = 0;
        for pairs in same() {
            let count = pairs.len() as u32;
            places.insert(pairs[0].0, (start, count));
            start += count;
        }
        let values = pairs.into_iter().map(|(_, value)| value).collect();
        Self { places, values }
    }

    pub(crate) fn get(&self, key: &K) -> Option<&[V]> {
        let (start, count) = *self.places.get(key)?;
        self.values.get(start as usize..)?.get(..count as usize)
    }
}

/// Member key and language visibility of this spelling.
type MemberName = (Key, Use);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    Both,
    /// Only the language that declares it, because `@JvmName` gives it another name for Java.
    Own,
    /// The other language's spelling. Kotlin overrides can retain a Java property alias.
    Other,
}

#[derive(Debug, Default)]
pub struct Project {
    pub files: FxHashMap<Name, FileKeys>,
    sets: Vec<SourceSet>,
    set_numbers: FxHashMap<Name, u32>,
    /// Whether files of the project are directly in it.
    packages: FxHashMap<PathId, bool>,
    classes_at: Lists<PathId, Spot>,
    functions_at: Lists<PathId, Spot>,
    pub classes: Table<ClassEntry>,
    pub members: Table<MemberEntry>,
    /// Declaring symbol and parameter index by type parameter key.
    pub parameters: FxHashMap<Key, (Key, u32)>,
    named: Lists<(Key, Name), MemberName>,
    /// The members of an interface without a body.
    pub abstracts: Lists<Key, Key>,
    /// `None` if several have the name.
    nested: FxHashMap<(Key, Name), Option<Key>>,
    /// Keep the arity only for a unique, fixed-arity Java method.
    declared: FxHashMap<Name, Option<u8>>,
    /// Packages indexed by top-level name.
    placed: Lists<Name, PathId>,
    /// Enclosing classes indexed by nested class name.
    nested_in: Lists<Name, Key>,
    /// Members of classes that others can use, by name.
    members_named: Lists<Name, Key>,
    /// Member extensions indexed by name.
    extensions_named: Lists<Name, Key>,
    gaps: Gaps,
    /// Unlike parse gaps, schema names must not make unrelated packages or receivers ambiguous.
    proto_types: FxHashMap<PathId, Proto>,
    proto_values: FxHashSet<(PathId, Name)>,
    /// `actual` to `expect` mapping and its reverse index.
    pub expected: FxHashMap<Key, Key>,
    pub actuals: FxHashMap<Key, Vec<Key>>,
    pub known: Option<Known>,
}

/// Pending index entries grouped after all files have been added.
#[derive(Debug, Default)]
struct Pairs {
    classes_at: Vec<(PathId, Spot)>,
    functions_at: Vec<(PathId, Spot)>,
    named: Vec<((Key, Name), MemberName)>,
    abstracts: Vec<(Key, Key)>,
    placed: Vec<(Name, PathId)>,
    nested_in: Vec<(Name, Key)>,
    members_named: Vec<(Name, Key)>,
    extensions_named: Vec<(Name, Key)>,
    /// Multiple Kotlin files may contribute to one Java facade class.
    file_classes: FxHashMap<(PathId, Name), Key>,
}

/// Possible declarations from incomplete or unreadable files.
#[derive(Debug, Default)]
struct Gaps {
    names: FxHashSet<Name>,
    /// Possible declarations by package and isolated data directory.
    in_packages: FxHashSet<(PathId, Option<Name>)>,
    /// Candidate names from files without a known package.
    anywhere: FxHashSet<Name>,
    /// Sorted package candidates for files with no readable text.
    blanks: Vec<Blank>,
}

impl Gaps {
    fn add(&mut self, path: &str, facts: &Facts, gap: &Gap) {
        let data = data_around(path);
        let package = facts.package.iter().map(|word| word.name);
        let package = package.collect::<Vec<_>>();
        for name in &gap.names {
            self.names.insert(*name);
            if gap.has_package {
                let at = PathId::at(&package, *name);
                self.in_packages.insert((at, data));
            } else if data.is_none() {
                self.anywhere.insert(*name);
            }
        }
    }

    fn has(&self, name: Name) -> bool {
        self.names.contains(&name)
    }

    /// Can an unreadable file declare this top-level name in the same data directory?
    fn can_declare(&self, at: PathId, data: Option<Name>) -> bool {
        self.in_packages.contains(&(at, None))
            || data.is_some() && self.in_packages.contains(&(at, data))
    }

    fn has_anywhere(&self, name: Name) -> bool {
        self.anywhere.contains(&name)
    }
}

impl Above {
    /// An unqualified external supertype leaves its package unknown.
    pub(crate) fn add_outside(&mut self, path: Path) {
        self.is_open = true;
        self.is_unknown |= path.len() == 1;
        self.outside.push(path);
    }
}

impl MemberInfo {
    /// Does this lookup use the member's spelling in the other JVM language?
    pub(crate) fn is_known_as(&self, name: Name) -> bool {
        self.name != name || self.has_one_name
    }

    /// A Kotlin override of a Java accessor can still expose a property.
    fn is_kotlin_accessor(&self) -> bool {
        self.kind == MemberKind::Method
            && self.language == Language::Kotlin
            && self.flags.has(Flags::OVERRIDE)
            && !self.flags.has(Flags::HIDDEN)
    }

    /// Whether this is a part of a Java record, which has a method with the same name.
    pub(crate) fn is_component(&self) -> bool {
        self.kind == MemberKind::Field && self.flags.has(Flags::FROM_PARAMETER)
    }
}

/// Synthetic root for bundled language declarations.
const LIBRARY: &str = "library";

fn library_of(path: &str) -> &'static str {
    match path.split('/').next() {
        Some("java" | "javax" | "kotlin") => "library/a",
        _ => "libraries/a",
    }
}

/// The name that constructors are found by. It cannot be written in a program.
pub(crate) const CONSTRUCTOR: &str = "<init>";

/// Bound same-name candidates within one class or package.
const MAX_SAME: usize = 400;

/// Package candidates across all modules before visibility filtering.
const MAX_SPOTS: usize = 2_000;

/// Above this limit, search visible scopes directly instead of listing every location.
const MAX_PLACES: usize = 8;

#[must_use]
pub(crate) fn has_time(budget: &Budget, steps: usize) -> bool {
    budget.spend(steps + 1)
}

/// Charge even failed descents: untrusted facts can reference the same deep subtree repeatedly.
pub(crate) fn deeper<T>(budget: &Budget, inner: impl FnOnce() -> T) -> Option<T> {
    let _ = budget.spend(8);
    budget.deeper(inner)
}

impl Project {
    /// Assign declaration keys before resolving types.
    pub(crate) fn new(
        sources: &[Source<Facts>],
        library: usize,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Self {
        let facts = || sources.iter().filter_map(|source| source.facts.as_ref());
        let mut project = Self {
            classes: Table::with_capacity(facts().map(|facts| facts.classes.len()).sum()),
            members: Table::with_capacity(facts().map(|facts| facts.members.len()).sum()),
            ..Self::default()
        };
        let mut pairs = Pairs::default();
        let mut paths = FxHashMap::<Vec<Name>, Path>::default();
        let mut blanks = Vec::new();
        let mut modules = ShortModules::default();
        for source in &sources[library.min(sources.len())..] {
            if !has_time(budget, source.path.len() / 8) {
                break;
            }
            if !source.path.ends_with(".proto") {
                modules.add(&source.path);
            }
        }
        for (number, source) in sources.iter().enumerate() {
            if source.path.ends_with(".proto") {
                let Some(facts) = &source.facts else { continue };
                if facts.proto_types.is_empty()
                    || data_around(&source.path).is_some()
                    || SourceSet::new(&source.path, &[], &modules).purpose == Purpose::Test
                {
                    continue;
                }
                let package = facts
                    .package
                    .iter()
                    .map(|part| part.name)
                    .collect::<Vec<_>>();
                for ty in &facts.proto_types {
                    let (name, values, kotlin) = match ty {
                        ProtoType::Enum { name, values } => (name, values, None),
                        ProtoType::Message {
                            name,
                            kotlin,
                            fields,
                        } => (name, fields, Some(*kotlin)),
                    };
                    if !has_time(budget, 2 * package.len() + (values.len() + 2) * 32) {
                        break;
                    }
                    let at = PathId::at(&package, *name);
                    let kind = match kotlin {
                        Some(kotlin) => {
                            let object = PathId::at(&package, kotlin);
                            project.proto_types.entry(object).or_insert(Proto::Dsl(at));
                            Proto::Message(at)
                        }
                        None => Proto::Enum,
                    };
                    project.proto_types.insert(at, kind);
                    project
                        .proto_values
                        .extend(values.iter().map(|value| (at, *value)));
                }
                continue;
            }
            let is_std = number < library;
            let Some(facts) = &source.facts else {
                blanks.push(&*source.path);
                continue;
            };
            if let Some(gap) = &facts.gap {
                if !has_time(budget, gap.names.len() * 32) {
                    break;
                }
                project.gaps.add(&source.path, facts, gap);
                let names = facts
                    .package
                    .iter()
                    .map(|word| word.name)
                    .collect::<Vec<_>>();
                let is_data = data_around(&source.path).is_some();
                for end in 1..=names.len() {
                    project.add_package(&names[..end], end == names.len() && !is_data);
                }
                continue;
            }
            if !has_time(budget, (facts.words.len() + facts.made.len()) * 16) {
                break;
            }
            project.gaps.names.extend(&facts.words);
            let size = facts.classes.len() + facts.members.len() + facts.package.len();
            let size = size
                + facts
                    .members
                    .iter()
                    .map(|own| own.values.len())
                    .sum::<usize>();
            if !has_time(budget, size * DECLARATION) {
                break;
            }
            let package = facts.package.iter().map(|word| &*word.text);
            let package = package.collect::<Vec<_>>();
            let set = project.add_set(&source.path, &package, &modules, is_std);
            let mut place = symbols.package(match is_std {
                true => "library",
                false => &project.sets[set as usize].root,
            });
            let mut names = Vec::new();
            let is_data = project.sets[set as usize].data.is_some();
            for word in &facts.package {
                names.push(word.name);
                let is_own = !is_std && !is_data && names.len() == facts.package.len();
                project.add_package(&names, is_own);
                place = symbols.share(place, Suffix::Namespace, &word.text);
            }
            let package = paths
                .entry(names.clone())
                .or_insert_with(|| names.into())
                .clone();
            let mut add = Adder {
                project: &mut project,
                pairs: &mut pairs,
                symbols,
                facts,
                file: Name::of(&source.path),
                number: number as u32,
                set,
                package: package.clone(),
                place,
                is_std,
                classes: vec![None; facts.classes.len()],
                members: vec![None; facts.members.len()],
            };
            add.all();
            let keys = |keys: Vec<Option<Key>>| keys.into_iter().flatten().collect::<Vec<_>>();
            let (classes, members) = (keys(add.classes), keys(add.members));
            let keys = FileKeys {
                types: classes.clone(),
                classes,
                members,
                package,
                set: Name::of(&project.sets[set as usize].root),
                is_std,
            };
            project.files.insert(Name::of(&source.path), keys);
        }
        project.add_blanks(&blanks, sources, budget);
        project.classes_at = Lists::new(pairs.classes_at);
        project.functions_at = Lists::new(pairs.functions_at);
        project.named = Lists::new(pairs.named);
        project.abstracts = Lists::new(pairs.abstracts);
        pairs.placed.sort_unstable();
        pairs.placed.dedup();
        project.placed = Lists::new(pairs.placed);
        project.nested_in = Lists::new(pairs.nested_in);
        project.members_named = Lists::new(pairs.members_named);
        project.extensions_named = Lists::new(pairs.extensions_named);
        project.pair(sources, budget);
        project.known = project.find_known();
        project
    }

    /// Infer possible packages for unreadable files from directories. Kotlin layouts can
    /// omit the package prefix shared by all files in a source set.
    fn add_blanks(&mut self, blanks: &[&str], sources: &[Source<Facts>], budget: &Budget) {
        if blanks.is_empty() {
            return;
        }
        fn directory(path: &str) -> &str {
            path.rsplit_once('/').map_or("", |(directory, _)| directory)
        }
        // Index known packages by final component and directory.
        let mut packages = FxHashMap::<Name, FxHashSet<&Path>>::default();
        let mut neighbors = FxHashMap::<&str, FxHashSet<&Path>>::default();
        for source in sources {
            let Some(keys) = self.files.get(&Name::of(&source.path)) else {
                continue;
            };
            if let (Some(last), false) = (keys.package.last(), keys.is_std) {
                packages.entry(*last).or_default().insert(&keys.package);
            }
            let neighbors = neighbors.entry(directory(&source.path)).or_default();
            neighbors.insert(&keys.package);
        }
        let mut found = FxHashSet::default();
        let mut done = FxHashSet::default();
        for path in blanks {
            // Script declarations and test data are not visible to ordinary sources.
            if path.ends_with(".kts") || data_around(path).is_some() {
                continue;
            }
            let is_kotlin = !path.ends_with(".java");
            let directory = directory(path);
            if !done.insert((directory, is_kotlin)) {
                continue;
            }
            let texts = directory.split('/').collect::<Vec<_>>();
            let marked = SourceSet::marked(&texts, &[]).filter(|at| at + 2 < texts.len());
            let parts = texts.into_iter().map(Name::of).collect::<Vec<_>>();
            let starts = match marked {
                Some(at) => at + 3..at + 4,
                // Without a source root, any directory suffix could be the package.
                None => parts.len().saturating_sub(MAX_PATH)..parts.len() + 1,
            };
            let mut add = |package: &[Name]| {
                let package = PathId::of(package);
                found.insert(Blank { package, is_kotlin })
            };
            let neighbors = neighbors.get(directory).into_iter().flatten();
            neighbors.for_each(|package| _ = add(package));
            let below = &parts[starts.start..];
            if !has_time(budget, below.len() * below.len()) {
                return;
            }
            for start in starts {
                let package = &parts[start..];
                for end in 1..=package.len() {
                    let is_own = self.packages.entry(PathId::of(&package[..end]));
                    *is_own.or_default() |= end == package.len();
                }
                add(package);
            }
            let similar = below.last().filter(|_| is_kotlin);
            let similar = similar.and_then(|last| packages.get(last));
            for package in similar.into_iter().flatten() {
                if !has_time(budget, below.len()) {
                    return;
                }
                if marked.is_none() || package.ends_with(below) {
                    add(package);
                }
            }
        }
        self.gaps.blanks = found.into_iter().collect();
        self.gaps.blanks.sort_unstable();
    }

    /// Pair `expect` declarations with their platform implementations.
    fn pair(&mut self, sources: &[Source<Facts>], budget: &Budget) {
        for source in sources {
            let Some(facts) = &source.facts else {
                continue;
            };
            let file = Name::of(&source.path);
            let flags = facts.classes.iter().map(|class| class.flags);
            let mut flags = flags.chain(facts.members.iter().map(|member| member.flags));
            if !flags.any(|flags| flags.has(Flags::ACTUAL)) {
                continue;
            }
            let Some(keys) = self.files.remove(&file) else {
                continue;
            };
            let mut keys = keys;
            for (index, class) in facts.classes.iter().enumerate() {
                let expected = match class.owner {
                    Owner::File if class.flags.has(Flags::ACTUAL) => {
                        self.expected_class(&keys, class.name.name, budget)
                    }
                    Owner::Class(owner) => {
                        let owner = self.expected.get(&keys.classes[owner.at()]);
                        owner.and_then(|owner| *self.nested.get(&(*owner, class.name.name))?)
                    }
                    _ => None,
                };
                if let Some(expected) = expected {
                    self.add_pair(expected, keys.classes[index]);
                    keys.types[index] = expected;
                }
            }
            for (index, member) in facts.members.iter().enumerate() {
                if !member.flags.has(Flags::ACTUAL) {
                    continue;
                }
                let key = keys.members[index];
                if member.kind == MemberKind::Alias {
                    if let Some(expected) = self.expected_class(&keys, member.name.name, budget) {
                        self.actuals.entry(expected).or_default().push(key);
                        if let Some(class) = self.classes.get_mut(&expected) {
                            class.info.has_alias = true;
                        }
                    }
                } else if let Some(expected) =
                    self.expected_member(&keys, sources, facts, member, budget)
                {
                    self.add_pair(expected, key);
                }
            }
            for class in &keys.classes {
                self.pair_parts(*class);
            }
            self.files.insert(file, keys);
        }
    }

    fn add_pair(&mut self, expected: Key, actual: Key) {
        self.expected.insert(actual, expected);
        self.actuals.entry(expected).or_default().push(actual);
        for (key, flag) in [(expected, Flags::EXPECT), (actual, Flags::ACTUAL)] {
            if let Some(class) = self.classes.get_mut(&key) {
                class.info.flags.add(flag);
            }
            if let Some(member) = self.members.get_mut(&key) {
                member.info.flags.add(flag);
            }
        }
    }

    /// Associate nested platform declarations with their common enclosing classes.
    fn pair_parts(&mut self, class: Key) {
        let Some(info) = self.classes.get(&class).map(|class| &class.info) else {
            return;
        };
        let meant = |key: Option<Key>| {
            let key = key?;
            Some(self.expected.get(&key).copied().unwrap_or(key))
        };
        let (owner, companion) = (meant(info.owner), meant(info.companion));
        if let Some(class) = self.classes.get_mut(&class) {
            class.info.owner = owner;
            class.info.companion = companion;
        }
    }

    /// Module-local `expect` declarations.
    fn expected_at<'s>(
        &'s self,
        keys: &FileKeys,
        spots: Option<&'s [Spot]>,
        budget: &Budget,
    ) -> impl Iterator<Item = Key> {
        let own = self.set_numbers.get(&keys.set);
        let own = own.map(|number| &self.sets[*number as usize].module);
        let spots = spots.filter(|spots| spots.len() <= MAX_SAME && has_time(budget, spots.len()));
        let spots = spots.into_iter().flatten().filter(move |spot| {
            spot.is_expected && own == Some(&self.sets[spot.set as usize].module)
        });
        spots.map(|spot| spot.key)
    }

    fn expected_class(&self, keys: &FileKeys, name: Name, budget: &Budget) -> Option<Key> {
        let spots = self.classes_at.get(&PathId::at(&keys.package, name));
        let mut expected = self.expected_at(keys, spots, budget);
        expected.next().filter(|_| expected.next().is_none())
    }

    fn expected_member(
        &self,
        keys: &FileKeys,
        sources: &[Source<Facts>],
        facts: &Facts,
        member: &Member,
        budget: &Budget,
    ) -> Option<Key> {
        let name = match member.kind {
            MemberKind::Constructor => Name::of(CONSTRUCTOR),
            _ => member.name.name,
        };
        let Owner::Class(owner) = member.owner else {
            return None;
        };
        let candidates = match facts.classes[owner.at()].kind {
            ClassKind::File => {
                let spots = self.functions_at.get(&PathId::at(&keys.package, name));
                self.expected_at(keys, spots, budget).collect::<Vec<_>>()
            }
            _ => {
                let owner = self.expected.get(&keys.classes[owner.at()])?;
                let named = self.named.get(&(*owner, name))?;
                if named.len() > MAX_SAME {
                    return None;
                }
                let named = named.iter().filter(|(_, own)| *own != Use::Other);
                named.map(|(key, _)| *key).collect()
            }
        };
        if !has_time(budget, candidates.len() * 4) {
            return None;
        }
        let own = shape(facts, member);
        let fitting = candidates.into_iter().filter_map(|key| {
            let entry = self.members.get(&key)?;
            let is_same = entry.info.values.len() == member.values.len();
            let facts = sources.get(entry.file as usize)?.facts.as_ref()?;
            let other = facts.members.get(entry.index.at())?;
            is_same.then(|| (key, shape(facts, other) == own))
        });
        let fitting = fitting.collect::<Vec<_>>();
        let mut exact = fitting.iter().filter(|(_, is_exact)| *is_exact);
        match (&*fitting, exact.next(), exact.next()) {
            ([(only, _)], ..) | (_, Some((only, _)), None) => Some(*only),
            _ => None,
        }
    }

    fn add_package(&mut self, names: &[Name], is_own: bool) {
        *self.packages.entry(PathId::of(names)).or_default() |= is_own;
    }

    fn add_set(
        &mut self,
        path: &str,
        package: &[&str],
        modules: &ShortModules<'_>,
        is_std: bool,
    ) -> u32 {
        let set = match is_std {
            true => SourceSet {
                is_std,
                ..SourceSet::new(library_of(path), &[], modules)
            },
            false => SourceSet::new(path, package, modules),
        };
        let name = Name::of(&set.root);
        if let Some(number) = self.set_numbers.get(&name) {
            return *number;
        }
        let number = self.sets.len() as u32;
        self.sets.push(set);
        self.set_numbers.insert(name, number);
        number
    }

    fn find_known(&self) -> Option<Known> {
        let find = |path: &str| {
            let path = path.split('.').map(Name::of).collect::<Vec<_>>();
            let spots = self.classes_at.get(&PathId::of(&path))?;
            let mut keys = spots.iter().map(|spot| spot.key);
            keys.find(|key| self.classes.get(key).is_some_and(|class| class.info.is_std))
        };
        let map = find("java.util.Map")?;
        let boxes = |package: &str, char: &str, int: &str| {
            let find = |name: &str| find(&format!("{package}.{name}"));
            Some(Boxes {
                boolean: find("Boolean")?,
                byte: find("Byte")?,
                short: find("Short")?,
                char: find(char)?,
                int: find(int)?,
                long: find("Long")?,
                float: find("Float")?,
                double: find("Double")?,
            })
        };
        Some(Known {
            object: find("java.lang.Object")?,
            some: find("kotlin.builtin.Some")?,
            function: find("kotlin.Function")?,
            text: find("java.lang.String")?,
            class: find("java.lang.Class")?,
            kotlin_class: find("kotlin.reflect.KClass")?,
            enumeration: find("java.lang.Enum")?,
            record: find("java.lang.Record")?,
            annotation: find("java.lang.annotation.Annotation")?,
            iterable: find("java.lang.Iterable")?,
            comparable: find("java.lang.Comparable")?,
            map,
            entry: (*self.nested.get(&(map, Name::of("Entry")))?)?,
            throwable: find("java.lang.Throwable")?,
            int_range: find("kotlin.ranges.IntRange")?,
            long_range: find("kotlin.ranges.LongRange")?,
            char_range: find("kotlin.ranges.CharRange")?,
            boxes: boxes("java.lang", "Character", "Integer")?,
            numbers: boxes("kotlin", "Char", "Int")?,
            array: find("kotlin.Array")?,
        })
    }

    /// The directory of [`data_in`] around a source set.
    fn data_of(&self, from: Name) -> Option<Name> {
        self.sets[*self.set_numbers.get(&from)? as usize].data
    }

    /// Rank source-set candidates and flag uncertain visibility.
    fn closest(&self, from: Name, spots: &[Spot], budget: &Budget) -> Vec<(Spot, bool)> {
        let Some(own) = self.set_numbers.get(&from) else {
            return Vec::new();
        };
        let own = &self.sets[*own as usize];
        if !has_time(budget, spots.len() * (own.module.len() + 8)) {
            return Vec::new();
        }
        let set_of = |spot: &Spot| &self.sets[spot.set as usize];
        let seen = spots.iter().filter_map(|spot| {
            let sight = own.sees(set_of(spot));
            let rank = || own.closeness(set_of(spot), spot.is_expected);
            (sight != Likely::No).then(|| (spot, rank(), sight == Likely::Maybe))
        });
        let seen = seen.collect::<Vec<_>>();
        let mut best = FxHashMap::<(u64, bool), (&Spot, [usize; 10])>::default();
        for (spot, rank, _) in &seen {
            let best = best.entry((spot.shape, spot.is_alias));
            let best = best.or_insert((spot, *rank));
            if best.1 < *rank {
                *best = (spot, *rank);
            }
        }
        let spots = seen.iter().filter(|(spot, rank, _)| {
            let (best, best_rank) = best[&(spot.shape, spot.is_alias)];
            best_rank == *rank || !own.is_settled(set_of(best), set_of(spot))
        });
        // Canonicalize platform declarations to their shared `expect` key.
        let mut known = FxHashMap::<Key, usize>::default();
        let mut found = Vec::<(Spot, bool)>::new();
        let spots = spots.map(|(spot, _, is_far)| {
            let spot = match self.expected.get(&spot.key) {
                Some(key) => Spot {
                    key: *key,
                    is_expected: true,
                    ..**spot
                },
                None => **spot,
            };
            (spot, *is_far)
        });
        for (spot, is_far) in spots {
            match known.entry(spot.key) {
                Entry::Occupied(known) => found[*known.get()].1 &= is_far,
                Entry::Vacant(free) => {
                    free.insert(found.len());
                    found.push((spot, is_far));
                }
            }
        }
        found
    }

    /// A type query can return `None` until its declaration is resolved. `Open` means
    /// ambiguous or incomplete lookup; `Cut` means a limit stopped the search.
    pub(crate) fn answer<'p>(&'p self, question: &Question, budget: &Budget) -> Option<Answer<'p>> {
        Some(match question {
            Question::File(path) => Answer::File(Own {
                keys: self.files.get(path)?,
                all: &self.members,
            }),
            Question::Known => Answer::Known(self.known.as_ref()?),
            Question::Package(path) => Answer::Package {
                is_own: *self.packages.get(path)?,
            },
            Question::ProtoType(at) => Answer::Proto(*self.proto_types.get(at)?),
            Question::ProtoValue { at, value } => {
                return self
                    .proto_values
                    .contains(&(*at, *value))
                    .then_some(Answer::Yes);
            }
            Question::Class {
                from,
                at,
                is_in_gap,
            } => {
                let can_have_more = *is_in_gap || self.gaps.can_declare(*at, self.data_of(*from));
                let Some(spots) = self.classes_at.get(at) else {
                    return can_have_more.then_some(Answer::Open);
                };
                if spots.len() > MAX_SPOTS {
                    return Some(Answer::Cut);
                }
                let found = self.closest(*from, spots, budget);
                // Assume a visible class in this module has no duplicate in an unreadable file.
                let place = self.set_numbers.get(from);
                let place = place.map(|set| self.sets[*set as usize].place);
                let is_sure = |(spot, is_far): &(Spot, bool)| {
                    !is_far && Some(self.sets[spot.set as usize].place) == place
                };
                if can_have_more && !found.iter().any(is_sure) {
                    return Some(Answer::Open);
                }
                let mut classes = found.iter().filter(|(spot, _)| !spot.is_alias);
                match (classes.next(), classes.next(), &*found) {
                    (None, _, []) => return None,
                    (None, _, [(alias, _)]) => Answer::Alias(alias.key),
                    // Platforms can have an alias for it.
                    (Some((only, is_far)), None, all) if all.len() == 1 || only.is_expected => {
                        match is_far {
                            true => Answer::Far(only.key),
                            false => Answer::Key(only.key),
                        }
                    }
                    _ => Answer::Open,
                }
            }
            Question::Functions { from, at } => {
                if self.gaps.can_declare(*at, self.data_of(*from)) {
                    return Some(Answer::Open);
                }
                let spots = self.functions_at.get(at)?;
                if spots.len() > MAX_SPOTS {
                    return Some(Answer::Cut);
                }
                let found = self.closest(*from, spots, budget);
                if found.len() > MAX_SAME {
                    return Some(Answer::Cut);
                }
                let which = |wanted: bool| {
                    let found = found.iter().filter(move |(_, is_far)| *is_far == wanted);
                    found.map(|(spot, _)| spot.key).collect()
                };
                Answer::Tops {
                    near: which(false),
                    far: which(true),
                }
            }
            Question::Nested { class, name } => {
                let nested = *self.nested.get(&(*class, *name))?;
                nested.map_or(Answer::Open, Answer::Key)
            }
            Question::Info(class) => Answer::Class(&self.classes.get(class)?.info),
            Question::Header(class) => {
                let class = self.classes.get(class)?;
                Answer::Header {
                    info: &class.info,
                    types: class.types.get(),
                }
            }
            Question::Above(class) => Answer::Above(self.classes.get(class)?.above.get()?.clone()),
            Question::Own { class, name } => {
                let own = self.named.get(&(*class, *name))?;
                if own.len() > MAX_SAME || !has_time(budget, own.len()) {
                    return Some(Answer::Cut);
                }
                let own = own.iter().filter(|(_, own)| *own != Use::Other);
                Answer::Keys(own.map(|(key, _)| *key).collect())
            }
            Question::Find {
                class,
                name,
                language,
            } => {
                let above = self.classes.get(class)?.above.get()?;
                return self.find(above, *name, *language, budget);
            }
            Question::Member(member) => {
                let member = self.members.get(member)?;
                Answer::Member {
                    info: &member.info,
                    types: member.types.get(),
                }
            }
            Question::Type(member) => {
                let member = self.members.get(member)?;
                let written = member.types.get().and_then(|types| types.ty.as_ref());
                Answer::Type(written.or(member.inferred.get().map(|ty| &**ty))?)
            }
            Question::Bound(parameter) => {
                let (declarer, index) = self.parameters.get(parameter)?;
                let bounds = match self.classes.get(declarer) {
                    Some(class) => &class.types.get()?.bounds,
                    None => &self.members.get(declarer)?.types.get()?.bounds,
                };
                Answer::Type(bounds.get(*index as usize)?)
            }
            Question::Function(class) => {
                let found = self.classes.get(class)?.function.get()?.clone();
                Answer::Found([found?].into())
            }
            Question::OnlyMember(name) => {
                let keys = self.members_named.get(name)?;
                if !has_time(budget, keys.len()) {
                    return Some(Answer::Cut);
                }
                let mut keys = keys
                    .iter()
                    .map(|key| *self.expected.get(key).unwrap_or(key));
                let first = keys.next()?;
                match keys.all(|key| key == first) {
                    true => Answer::Key(first),
                    false => Answer::Open,
                }
            }
            Question::Extensions(name) => {
                let keys = self.extensions_named.get(name)?;
                if keys.len() > MAX_SAME || !has_time(budget, keys.len()) {
                    return Some(Answer::Cut);
                }
                Answer::Keys(keys.into())
            }
            Question::Actuals { from, key } => {
                let around = self.outermost(*key, budget)?;
                let closest = match self.closest_actuals(*from, around, budget)? {
                    Answer::Keys(closest) if around != *key => closest,
                    answer => return Some(answer),
                };
                // Do not fill a missing member of an incomplete `actual` class from another platform.
                let files = closest.iter().filter_map(|key| self.file_of(*key));
                let files = files.collect::<Vec<_>>();
                let actuals = self.actuals.get(key)?;
                if !has_time(budget, actuals.len() * files.len()) {
                    return None;
                }
                let is_there = |key: &&Key| {
                    self.file_of(**key)
                        .is_some_and(|file| files.contains(&file))
                };
                Answer::Keys(actuals.iter().filter(is_there).copied().collect())
            }
            Question::Expected(key) => Answer::Key(*self.expected.get(key)?),
            Question::Gap(name) => {
                if !self.gaps.has(*name) && self.gaps.blanks.is_empty() {
                    return None;
                }
                Answer::Yes
            }
            Question::Blanks => Answer::Blanks(&self.gaps.blanks),
            Question::Places(name) => {
                let packages = self.placed.get(name).unwrap_or_default();
                let classes = self.nested_in.get(name).unwrap_or_default();
                let places = Places {
                    packages: (packages.len() <= MAX_PLACES).then(|| packages.into()),
                    classes: (classes.len() <= MAX_PLACES).then(|| classes.into()),
                    is_in_gap: self.gaps.has(*name),
                    is_anywhere: self.gaps.has_anywhere(*name),
                };
                if packages.is_empty() && classes.is_empty() && !places.is_in_gap {
                    return None;
                }
                Answer::Places(places)
            }
            Question::Declared(name) => match self.declared.get(name) {
                _ if self.gaps.has(*name) || !self.gaps.blanks.is_empty() => Answer::Yes,
                Some(Some(arity)) => Answer::JavaArity(*arity),
                Some(None) => Answer::Yes,
                None => return None,
            },
        })
    }

    /// Outermost class or top-level declaration containing this key.
    fn outermost(&self, key: Key, budget: &Budget) -> Option<Key> {
        let mut last = key;
        let mut owner = match self.members.get(&key) {
            Some(member) => member.info.owner,
            None => self.classes.get(&key)?.info.owner,
        };
        while let Some(class) = owner {
            let info = &self.classes.get(&class)?.info;
            if info.kind == ClassKind::File {
                break;
            }
            if !has_time(budget, 1) {
                return None;
            }
            last = class;
            owner = info.owner;
        }
        Some(last)
    }

    fn file_of(&self, key: Key) -> Option<Name> {
        let class = self.classes.get(&key).map(|class| class.info.file);
        class.or(self.members.get(&key).map(|member| member.info.file))
    }

    fn set_of(&self, key: Key) -> Option<&SourceSet> {
        let set = &self.files.get(&self.file_of(key)?)?.set;
        Some(&self.sets[*self.set_numbers.get(set)? as usize])
    }

    /// Select `actual` declarations by platform. [`Answer::Open`] indicates uncertain
    /// visibility; [`Answer::Yes`] allows for additional declarations in unreadable files.
    fn closest_actuals(&self, from: Name, key: Key, budget: &Budget) -> Option<Answer<'static>> {
        let actuals = self.actuals.get(&key).map_or(&[][..], Vec::as_slice);
        if !has_time(budget, actuals.len() * 4) {
            return Some(Answer::Open);
        }
        let own = &self.sets[*self.set_numbers.get(&from)? as usize];
        let sets = actuals.iter();
        let sets = sets.filter_map(|key| Some((*key, self.set_of(*key)?)));
        let mut is_vague = false;
        let ranks = sets.filter_map(|(key, set)| {
            let is_certain = own.platforms != Platforms::Unknown || own.root == set.root;
            is_vague |= !is_certain;
            let is_seen = is_certain && own.sees(set) != Likely::No;
            is_seen.then(|| (own.closeness(set, false), key))
        });
        let ranks = ranks.collect::<Vec<_>>();
        // Unreadable files may hide a more specific `actual`. Common code sees none.
        let info = |key: &Key| match self.members.get(key) {
            Some(member) => Some((&member.info.package, member.info.name)),
            None => self
                .classes
                .get(key)
                .map(|class| (&class.info.package, class.info.name)),
        };
        let (package, name) = info(&key)?;
        let can_have_more = own.platforms != Platforms::COMMON
            && (self.gaps.can_declare(PathId::at(package, name), own.data)
                || self.gaps.has_anywhere(name));
        let best = ranks.iter().map(|(rank, _)| *rank).max();
        let Some(best) = best else {
            return match can_have_more {
                true => Some(Answer::Yes),
                false => is_vague.then_some(Answer::Open),
            };
        };
        let closest = ranks.iter().filter(|(rank, _)| *rank == best);
        let is_exact = |(_, key): &(_, Key)| {
            let set = self.set_of(*key);
            set.is_some_and(|set| match own.platforms {
                Platforms::Plain => matches!(set.platforms, Platforms::Some(1..=3)),
                own => set.platforms == own,
            })
        };
        if can_have_more && !closest.clone().all(is_exact) {
            return Some(Answer::Yes);
        }
        Some(Answer::Keys(closest.map(|(_, key)| *key).collect()))
    }

    pub(crate) fn find(
        &self,
        above: &Above,
        name: Name,
        language: Language,
        budget: &Budget,
    ) -> Option<Answer<'static>> {
        let mut found = Vec::<Found>::new();
        for (index, (class, args)) in above.classes.iter().enumerate() {
            if !has_time(budget, 0) {
                return None;
            }
            let Some(own) = self.named.get(&(*class, name)) else {
                continue;
            };
            if own.len() + found.len() > MAX_SAME || !has_time(budget, own.len() * 16) {
                return Some(Answer::Cut);
            }
            let info = &self.classes.get(class)?.info;
            let is_same = info.language == language;
            // Avoid counting an `actual` member twice via its `expect` declaration.
            let is_known = info.flags.has(Flags::ACTUAL) && !found.is_empty();
            let is_far = |key: &Key| {
                let member = self.members.get(key);
                index >= above.near as usize
                    && member.is_some_and(|member| member.info.flags.has(Flags::PACKAGE))
            };
            for (member, own) in own {
                let is_actual = |key: &Key| {
                    let member = self.members.get(key);
                    member.is_some_and(|member| member.info.flags.has(Flags::ACTUAL))
                };
                let is_accessor = |key: &Key| {
                    let member = self.members.get(key).map(|member| &member.info);
                    member.is_some_and(|member| member.is_kotlin_accessor())
                };
                let is_other = match own {
                    Use::Both => false,
                    Use::Own => !is_same,
                    Use::Other => is_same && !is_accessor(member),
                };
                if !(is_other || is_known && is_actual(member)) {
                    found.push(Found {
                        member: *member,
                        class: *class,
                        args: args.clone(),
                        is_doubtful: !info.is_std
                            && above
                                .certain
                                .is_some_and(|certain| index >= certain as usize),
                        is_far: is_far(member),
                    });
                }
            }
        }
        (!found.is_empty()).then(|| Answer::Found(found.into()))
    }
}

struct Adder<'a> {
    project: &'a mut Project,
    pairs: &'a mut Pairs,
    symbols: &'a mut Symbols,
    facts: &'a Facts,
    file: Name,
    number: u32,
    set: u32,
    package: Path,
    /// The symbol of the package.
    place: Key,
    is_std: bool,
    classes: Vec<Option<Key>>,
    members: Vec<Option<Key>>,
}

impl Adder<'_> {
    fn all(&mut self) {
        for index in 0..self.facts.classes.len() {
            self.class(ClassIndex(index as u32));
        }
        for index in 0..self.facts.members.len() {
            self.member(MemberIndex(index as u32));
        }
        // Generated members use their declaring class as a placeholder key.
        for made in &self.facts.made {
            self.project.declared.insert(made.name, None);
            if let Some(class) = made.class.and_then(|class| self.classes[class.at()]) {
                let named = ((class, made.name), (class, Use::Both));
                self.pairs.named.push(named);
            }
        }
        self.link();
    }

    fn owner(&mut self, owner: Owner) -> Key {
        match owner {
            Owner::File => self.place,
            Owner::Class(class) => self.class(class),
            Owner::Member(member) => self.member(member),
        }
    }

    fn class(&mut self, index: ClassIndex) -> Key {
        if let Some(key) = self.classes[index.at()] {
            return key;
        }
        let class = &self.facts.classes[index.at()];
        let owner = self.owner(class.owner);
        let name = match &*class.name.text {
            "" => "<anonymous>",
            name => name,
        };
        let key = self.symbols.add(owner, Suffix::Type, name);
        self.classes[index.at()] = Some(key);
        key
    }

    fn member(&mut self, index: MemberIndex) -> Key {
        if let Some(key) = self.members[index.at()] {
            return key;
        }
        let member = &self.facts.members[index.at()];
        let owner = self.owner(member.owner);
        let name = &member.name.text;
        let key = match member.kind {
            MemberKind::Method => self.symbols.add(owner, Suffix::Method, name),
            MemberKind::Constructor => self.symbols.add(owner, Suffix::Method, CONSTRUCTOR),
            MemberKind::Alias => self.symbols.add(owner, Suffix::Type, name),
            MemberKind::Field | MemberKind::Property | MemberKind::EnumConstant => {
                self.symbols.add(owner, Suffix::Term, name)
            }
            // Initializers need an owner symbol for their local classes.
            MemberKind::Initializer => self.symbols.share(owner, Suffix::Meta, "init"),
        };
        self.members[index.at()] = Some(key);
        key
    }

    fn parameters(&mut self, key: Key, parameters: &[crate::ast::TypeParameter]) -> Box<[Named]> {
        let mut named = Vec::with_capacity(parameters.len());
        for (index, parameter) in parameters.iter().enumerate() {
            let own = self
                .symbols
                .add(key, Suffix::TypeParameter, &parameter.name.text);
            self.project.parameters.insert(own, (key, index as u32));
            named.push(Named {
                name: parameter.name.name,
                key: own,
                is_bounded: !parameter.bounds.is_empty(),
                is_out: parameter.is_out,
                is_in: parameter.is_in,
            });
        }
        named.into()
    }

    fn link(&mut self) {
        let facts = self.facts;
        let class_key = |this: &Self, index: ClassIndex| this.classes[index.at()];
        for (index, class) in facts.classes.iter().enumerate() {
            let index = ClassIndex(index as u32);
            let Some(key) = class_key(self, index) else {
                continue;
            };
            let parameters = self.parameters(key, &class.parameters);
            let owner = match class.owner {
                Owner::Class(owner) => class_key(self, owner),
                _ => None,
            };
            let mut companion = class.classes.iter().copied();
            let companion = companion.find(|index| {
                let class = &facts.classes[index.at()];
                class.flags.has(Flags::COMPANION)
            });
            self.declare(class.name.name, None);
            let info = ClassInfo {
                name: class.name.name,
                kind: class.kind,
                flags: self.flags(class.flags),
                language: facts.language,
                file: self.file,
                package: self.package.clone(),
                owner,
                parameters,
                companion: companion.and_then(|index| class_key(self, index)),
                is_std: self.is_std,
                has_alias: false,
            };
            self.place_class(key, class, owner);
            let entry = ClassEntry {
                info,
                file: self.number,
                index,
                types: OnceLock::new(),
                above: OnceLock::new(),
                function: OnceLock::new(),
            };
            self.project.classes.insert(key, entry);
        }
        for (index, member) in facts.members.iter().enumerate() {
            let index = MemberIndex(index as u32);
            if let Some(key) = self.members[index.at()]
                && member.kind != MemberKind::Initializer
            {
                self.link_member(key, index, member);
            }
        }
    }

    /// The descriptions of libraries leave out `public`.
    fn flags(&self, flags: Flags) -> Flags {
        let mut flags = flags;
        if self.is_std {
            flags.remove(Flags::PACKAGE);
        }
        flags
    }

    fn declare(&mut self, name: Name, java_arity: Option<u8>) {
        if !self.is_std {
            self.project
                .declared
                .entry(name)
                .and_modify(|arity| *arity = None)
                .or_insert(java_arity);
        }
    }

    fn place_class(&mut self, key: Key, class: &Class, owner: Option<Key>) {
        let name = class.name.name;
        match (class.owner, owner) {
            (Owner::File, _) => {
                if class.kind == ClassKind::File {
                    let module = self.project.sets[self.set as usize].place;
                    let at = (PathId::at(&self.package, name), module);
                    if *self.pairs.file_classes.entry(at).or_insert(key) != key {
                        return;
                    }
                }
                // Only its file sees a private class.
                if class.flags.has(Flags::PRIVATE) {
                    return;
                }
                let at = self.place_name(name);
                let spot = Spot {
                    key,
                    set: self.set,
                    is_alias: false,
                    is_expected: class.flags.has(Flags::EXPECT),
                    shape: 0,
                };
                self.pairs.classes_at.push((at, spot));
            }
            (_, Some(owner)) => match self.project.nested.entry((owner, name)) {
                Entry::Occupied(mut other) => {
                    other.insert(None);
                }
                Entry::Vacant(free) => {
                    free.insert(Some(key));
                    self.pairs.nested_in.push((name, owner));
                }
            },
            _ => {}
        }
    }

    fn place_name(&mut self, name: Name) -> PathId {
        self.pairs.placed.push((name, PathId::of(&self.package)));
        PathId::at(&self.package, name)
    }

    /// Java facade for top-level Kotlin members.
    fn file_class(&self, class: &Class) -> Option<Key> {
        let module = self.project.sets[self.set as usize].place;
        let at = (PathId::at(&self.package, class.name.name), module);
        self.pairs.file_classes.get(&at).copied()
    }

    fn link_member(&mut self, key: Key, index: MemberIndex, member: &Member) {
        let facts = self.facts;
        let more = member.more();
        let parameters = self.parameters(key, &more.parameters);
        let mut values = Vec::with_capacity(member.values.len());
        for value in &member.values {
            let own = self.symbols.add(key, Suffix::Parameter, &value.name.text);
            self.declare(value.name.name, None);
            let property = value.property;
            values.push(ValueInfo {
                name: value.name.name,
                key: own,
                is_vararg: value.is_vararg,
                has_default: value.has_default,
                is_context: value.is_context,
                property: property.and_then(|index| self.members[index.at()]),
            });
        }
        let owner = match member.owner {
            Owner::Class(owner) => Some(owner),
            _ => None,
        };
        let is_top = owner.is_some_and(|owner| facts.classes[owner.at()].kind == ClassKind::File);
        let owner = owner.and_then(|owner| self.classes[owner.at()]);
        let name = match member.kind {
            MemberKind::Constructor => Name::of(CONSTRUCTOR),
            _ => member.name.name,
        };
        if member.kind != MemberKind::Constructor {
            let fixed = facts.language == Language::Java
                && member.kind == MemberKind::Method
                && !member.flags.has(Flags::VARARGS)
                && !member.flags.has(Flags::BROKEN);
            self.declare(name, fixed.then_some(member.values.len() as u8));
        }
        let finder = match member.owner {
            Owner::Class(index) if is_top => self.file_class(&facts.classes[index.at()]),
            _ => owner,
        };
        if let Some(owner) = finder {
            // `@JvmName` replaces a function's Java spelling. Accessor names supplement
            // a property's spelling because Java may also see its field.
            let others = &more.other_names;
            let is_renamed = facts.language == Language::Kotlin
                && member.kind == MemberKind::Method
                && !others.is_empty()
                && !others.contains(&name);
            let own = match member.flags.has(Flags::HIDDEN) {
                true => Use::Other,
                false if is_renamed => Use::Own,
                false => Use::Both,
            };
            self.pairs.named.push(((owner, name), (key, own)));
            for other in &more.other_names {
                self.declare(*other, None);
                self.pairs.named.push(((owner, *other), (key, Use::Other)));
            }
            let is_hidden = is_top || self.is_std || member.flags.has(Flags::PRIVATE);
            if !is_hidden && member.kind != MemberKind::Constructor {
                let names = more.other_names.iter().chain([&name]);
                for name in names {
                    self.pairs.members_named.push((*name, key));
                    if more.receiver.is_some() {
                        self.pairs.extensions_named.push((*name, key));
                    }
                }
            }
            if member.flags.has(Flags::ABSTRACT) && member.kind == MemberKind::Method {
                self.pairs.abstracts.push((owner, key));
            }
        }
        if is_top && !member.flags.has(Flags::PRIVATE) && !member.flags.has(Flags::HIDDEN) {
            let spot = Spot {
                key,
                set: self.set,
                is_alias: member.kind == MemberKind::Alias,
                is_expected: member.flags.has(Flags::EXPECT),
                shape: shape(facts, member),
            };
            let at = self.place_name(name);
            let spots = match spot.is_alias {
                true => &mut self.pairs.classes_at,
                false => &mut self.pairs.functions_at,
            };
            spots.push((at, spot));
        }
        let entry = MemberEntry {
            info: MemberInfo {
                name,
                kind: member.kind,
                flags: self.flags(member.flags),
                language: facts.language,
                file: self.file,
                package: self.package.clone(),
                owner,
                parameters,
                values: values.into(),
                is_std: self.is_std,
                is_top,
                has_jvm_overloads: more.has_jvm_overloads,
                has_one_name: more.other_names.contains(&name),
            },
            file: self.number,
            index,
            types: OnceLock::new(),
            inferred: OnceLock::new(),
        };
        self.project.members.insert(key, entry);
    }
}

/// Fingerprint the written parameter types before type resolution.
fn shape(facts: &Facts, member: &Member) -> u64 {
    fn add(code: &Code, ty: Option<TypeId>, hasher: &mut FxHasher) {
        match ty.and_then(|ty| code.types.get(ty.at())) {
            Some(TypeRef::Named(parts)) => {
                parts.last().map(|part| part.name.name).hash(hasher);
            }
            Some(TypeRef::Primitive(primitive)) => primitive.hash(hasher),
            Some(TypeRef::Function { parameters, .. }) => parameters.len().hash(hasher),
            Some(TypeRef::Array(_)) => 1u8.hash(hasher),
            _ => 0u8.hash(hasher),
        }
    }
    let mut hasher = FxHasher::default();
    member.kind.hash(&mut hasher);
    add(&facts.code, member.more().receiver, &mut hasher);
    for value in &member.values {
        add(&facts.code, value.ty, &mut hasher);
    }
    hasher.finish()
}
