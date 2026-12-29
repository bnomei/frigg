//! The declarations of all files together, and what a file can ask about them.

use std::collections::hash_map::Entry;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

use frigg_scip::{Budget, Key, Name, Out, Source, Suffix, Symbols, Written, stored, written};
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet, FxHasher};

use crate::ast::{
    Class, ClassIndex, ClassKind, Code, Facts, Flags, Gap, Language, MAX_PATH, Member, MemberIndex,
    MemberKind, Owner, Primitive, TypeId, TypeRef,
};
use crate::builder::DECLARATION;
use crate::types::{Args, Null, Path, PathId, Ty};

stored! {
    /// What a file can want to know. A name of a file is its path.
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        /// The declarations of the file itself, with everything about its members.
        File(Name),
        /// The classes that belong to the languages.
        Known,
        /// Whether there is a package.
        Package(PathId),
        /// The class or alias at the top of a package that code in a source set means.
        Class { from: Name, at: PathId },
        /// Functions, properties and aliases at the top of Kotlin files, for a source set.
        Functions { from: Name, at: PathId },
        /// The class directly in another one.
        Nested { class: Key, name: Name },
        /// What a class says about itself, without the types.
        Info(Key),
        /// The same with the types.
        Header(Key),
        /// Everything that a class is.
        Above(Key),
        /// The members that a class itself declares.
        Own { class: Key, name: Name },
        /// The members of a class and of everything above it, by the name in a language.
        Find { class: Key, name: Name, language: Language },
        Member(Key),
        /// The type of a member, which its code can decide.
        Type(Key),
        /// What a type parameter extends.
        Bound(Key),
        /// The only method of an interface that somebody has to implement.
        Function(Key),
        /// Whether anything in the project has this name.
        Declared(Name),
        /// Where something at the top of a package, or a class inside of another one, has this
        /// name. Most names in code have no such thing, and then nobody has to look for it in
        /// every package and class.
        Places(Name),
        /// The member of a class with this name, if there is only one in the project.
        OnlyMember(Name),
        /// The members of classes with this name that extend something.
        Extensions(Name),
        /// Whether a file that cannot be read mentions this name, or could.
        Gap(Name),
        /// The packages that could have more than is known, because of files that nobody can read.
        Blanks,
        /// The `actual` declarations that a source set has for an `expect` one.
        Actuals { from: Name, key: Key },
        /// The `expect` declaration for an `actual` one.
        Expected(Key),
    }
}

written! {
    #[derive(Debug, Clone)]
    pub enum Answer<'p> {
        Yes,
        /// Several things have the name, or something that is not known can have it.
        Open,
        /// The same, because there is more than is looked at.
        Cut,
        Key(Key),
        Alias(Key),
        Keys(Arc<[Key]>),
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
    }

    /// A package that a file can be in about which nothing is known at all.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Blank {
        pub package: PathId,
        /// Whether it is a Kotlin file, which can have functions at its top.
        pub is_kotlin: bool,
    }

    /// Where a name is that something at the top of a package, or a class inside of another one, has.
    #[derive(Debug, Clone, Default)]
    pub struct Places {
        /// The packages, or `None` if they are many.
        pub packages: Option<Arc<[PathId]>>,
        /// The same for classes that something is directly in.
        pub classes: Option<Arc<[Key]>>,
        /// Whether a file that cannot be read mentions it.
        pub is_in_gap: bool,
        /// Whether one of those does not say its package.
        pub is_anywhere: bool,
    }

    /// What the declarations of a file are called, in the order of its lists.
    #[derive(Debug)]
    pub struct FileKeys {
        pub classes: Vec<Key>,
        /// What the names of the classes mean. For an `actual` class that is the `expect` one, so
        /// that both have the same type.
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
        /// Whether it has to extend something.
        pub is_bounded: bool,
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
        /// Whether it comes with this crate, and is not a part of the project.
        pub is_std: bool,
        /// Whether an `actual typealias` stands for it on a platform.
        pub has_alias: bool,
    }

    /// The types in the declaration of a class.
    #[derive(Debug, Default)]
    pub struct ClassTypes {
        /// Classes come before interfaces.
        pub supers: Box<[Ty]>,
        /// What each type parameter extends.
        pub bounds: Box<[Ty]>,
    }

    /// A class with everything above it.
    #[derive(Debug, Default)]
    pub struct Above {
        pub parameters: Box<[Named]>,
        /// With type arguments in terms of its own parameters. The class itself comes first.
        pub classes: Vec<(Key, Args)>,
        /// Supertypes that are not in the project.
        pub outside: Vec<Path>,
        /// Whether more can be above it than is listed here.
        pub is_open: bool,
        /// Whether that can be classes of the project. Those of libraries do not extend them.
        pub is_unknown: bool,
        /// How many of the classes come before the first supertype that is not known.
        pub certain: Option<u32>,
        /// How many of them come before the first one in another package. Those after it do not hand
        /// on what is only for their package.
        pub near: u32,
        /// Whether one of these classes could not be read completely, or a limit was reached. Then
        /// nothing is known about what it has.
        pub is_cut: bool,
        /// Whether one of these classes has members that the text does not show.
        pub has_more: bool,
    }

    #[derive(Debug, Clone)]
    pub struct Found {
        pub member: Key,
        /// The class that declares it.
        pub class: Key,
        /// Its type arguments in terms of the parameters of the class that was asked about.
        pub args: Args,
        /// Whether a supertype that is not known comes before the class, and could have it too.
        pub is_doubtful: bool,
        /// Whether it is only for a package, and got lost in a class of another one.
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
        /// The class that it is in, if it is not a function inside of code.
        pub owner: Option<Key>,
        pub parameters: Box<[Named]>,
        pub values: Box<[ValueInfo]>,
        pub is_std: bool,
        /// Whether it is at the top of a Kotlin file.
        pub is_top: bool,
        /// Whether the property `isX` and its method `isX()` are one thing in both languages.
        pub has_one_name: bool,
    }

    /// The types in the declaration of a member.
    #[derive(Debug, Default)]
    pub struct Signature {
        pub values: Box<[Ty]>,
        pub values_null: Box<[Null]>,
        /// The type of the value or result, or what an alias stands for. Without one, the code
        /// decides.
        pub ty: Option<Ty>,
        pub null: Null,
        pub receiver: Option<Box<Ty>>,
        pub bounds: Box<[Ty]>,
    }

    /// Classes that literals and operators have.
    #[derive(Debug, Clone, Copy)]
    pub struct Known {
        pub object: Key,
        /// `?` and `*` in types.
        pub some: Key,
        pub text: Key,
        pub class: Key,
        pub kotlin_class: Key,
        pub enumeration: Key,
        pub record: Key,
        pub annotation: Key,
        pub iterable: Key,
        pub map: Key,
        pub entry: Key,
        pub throwable: Key,
        pub int_range: Key,
        pub long_range: Key,
        pub char_range: Key,
        /// The classes of Java that hold primitive values.
        pub boxes: Boxes,
        /// What Kotlin says about the primitive types.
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
    /// The parts of the path to the module.
    module: Vec<Box<str>>,
    /// `main`, `test`, `commonMain`, or the name of the directory.
    name: Box<str>,
    platforms: Platforms,
    /// Everything as one text, for symbols.
    root: Box<str>,
    /// The path to the module.
    place: Name,
}

/// The platforms that code of a multiplatform project is for, by the name of its source set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platforms {
    /// `main`, `test` and others that are not from a multiplatform project.
    Plain,
    /// The name does not tell.
    Unknown,
    /// One bit for each.
    Some(u8),
}

impl Platforms {
    fn of(name: &str) -> Self {
        const ALL: u8 = 0x7f;
        let Some(name) = name.strip_suffix("Main").or(name.strip_suffix("Test")) else {
            return Self::Plain;
        };
        let bits = |word: &str| match word {
            "jvm" => 1,
            "android" => 2,
            "js" => 4,
            "wasm" => 8,
            "apple" | "ios" | "macos" | "tvos" | "watchos" => 16,
            "linux" => 32,
            "mingw" | "windows" => 64,
            "unix" => 48,
            "native" => 112,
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
        let (mut some, mut others) = (0, 0);
        let mut is_other = false;
        for word in &words {
            match word.as_str() {
                "non" => is_other = true,
                // `wasmJs` is not JavaScript.
                "js" if some == 8 => {}
                word if is_other => others |= bits(word),
                word => some |= bits(word),
            }
        }
        match (some, others) {
            (0, 0) if words.first().is_some_and(|word| word == "common") => Self::Some(ALL),
            (0, 0) => Self::Unknown,
            (0, others) => Self::Some(ALL & !others),
            (some, _) => Self::Some(some),
        }
    }

    /// How few platforms there are, so that code for one comes before code for many.
    fn narrowness(self) -> usize {
        match self {
            Self::Plain | Self::Unknown => 0,
            Self::Some(own) => 8 - own.count_ones() as usize,
        }
    }

    /// Whether code for these can use code for others.
    fn see(self, others: Self) -> bool {
        match (self, others) {
            (Self::Unknown, _) | (_, Self::Unknown | Self::Plain) => true,
            (Self::Plain, Self::Some(others)) => others & 1 != 0,
            (Self::Some(own), Self::Some(others)) => own & !others == 0,
        }
    }
}

impl SourceSet {
    /// Finds `src/main/java` in the directories of a file.
    fn marked(parts: &[&str]) -> Option<usize> {
        let is_language = |name: &&str| matches!(*name, "java" | "kotlin" | "groovy" | "scala");
        (0..parts.len().saturating_sub(1)).rev().find(|at| {
            let follows = parts.get(at + 2);
            parts[*at] == "src" && (follows.is_none() || follows.is_some_and(is_language))
        })
    }

    /// Finds out where the packages start. `package` are the names in the declaration.
    fn new(path: &str, package: &[&str]) -> Self {
        let mut parts = path.split('/').collect::<Vec<_>>();
        parts.pop();
        // Below `src/main/java`, or else above the directories that repeat the package.
        let (module, name, end) = match Self::marked(&parts) {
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
                    _ => (end, "main", end),
                }
            }
        };
        Self {
            place: Name::of(&parts[..module].join("/")),
            module: parts[..module].iter().map(|part| (*part).into()).collect(),
            platforms: Platforms::of(name),
            name: name.into(),
            root: parts[..end].join("/").into(),
        }
    }

    /// How well another set fits as the place that this one means. More is better.
    fn closeness(&self, other: &Self, is_expected: bool) -> [usize; 8] {
        if self.root == other.root {
            return [usize::MAX; 8];
        }
        let pairs = self.module.iter().zip(&other.module);
        let shared = pairs.take_while(|(one, other)| one == other).count();
        let is_same = shared == self.module.len() && shared == other.module.len();
        // `guava-tests` belongs to `guava`.
        let next = |set: &Self| set.module.get(shared).cloned().unwrap_or_default();
        let (own, theirs) = (next(self), next(other));
        let is_related = !theirs.is_empty()
            && own
                .strip_prefix(&*theirs)
                .is_some_and(|rest| rest.starts_with(['-', '_', '.']));
        let same_start = |one: &str, other: &str| {
            let pairs = one.bytes().zip(other.bytes());
            pairs.take_while(|(one, other)| one == other).count()
        };
        let is_seen = self.platforms.see(other.platforms);
        if !is_seen {
            // Nothing says which platform is meant.
            return [0, shared + usize::from(is_same), 0, 0, 0, 0, 0, 0];
        }
        [
            usize::from(is_seen),
            shared + usize::from(is_same),
            usize::from(is_related),
            // One next to it rather than a copy for something else further down.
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

/// Something at the top of a package.
#[derive(Debug, Clone, Copy)]
struct Spot {
    key: Key,
    set: u32,
    is_alias: bool,
    is_expected: bool,
    /// Stands for the types of a function as they are written.
    shape: u64,
}

/// What a file declares. It needs to know everything about its own members, so they are a part of
/// this instead of many questions that nobody else asks.
#[derive(Debug, Clone, Copy)]
pub struct Own<'p> {
    pub keys: &'p FileKeys,
    all: &'p Table<MemberEntry>,
}

impl<'p> Own<'p> {
    /// Finds a member of the file. This does not work for others.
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
    /// Where it is in the lists of the files.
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
    /// The type if the code decides it.
    pub inferred: OnceLock<Box<Ty>>,
}

/// Declarations by their keys. A map with everything in it would have room for twice as many.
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

/// What there is for each key, in the order in which it was added.
#[derive(Debug)]
pub struct Lists<K, V> {
    /// The first one, and how many there are.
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

/// A name of a member, and who uses it.
type MemberName = (Key, Use);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    Both,
    /// Only the language that declares it, because `@JvmName` gives it another name for Java.
    Own,
    /// Only the other one.
    Other,
}

#[derive(Debug, Default)]
pub struct Project {
    pub files: FxHashMap<Name, FileKeys>,
    sets: Vec<SourceSet>,
    set_numbers: FxHashMap<Name, u32>,
    packages: FxHashSet<PathId>,
    classes_at: Lists<PathId, Spot>,
    functions_at: Lists<PathId, Spot>,
    pub classes: Table<ClassEntry>,
    pub members: Table<MemberEntry>,
    /// What declares a type parameter, and its position there.
    pub parameters: FxHashMap<Key, (Key, u32)>,
    named: Lists<(Key, Name), MemberName>,
    /// The members of an interface without a body.
    pub abstracts: Lists<Key, Key>,
    /// `None` if several have the name.
    nested: FxHashMap<(Key, Name), Option<Key>>,
    declared: FxHashSet<Name>,
    /// The packages in whose tables a name is.
    placed: Lists<Name, PathId>,
    /// The classes in which a class with this name is.
    nested_in: Lists<Name, Key>,
    /// Members of classes that others can use, by name.
    members_named: Lists<Name, Key>,
    /// Those of them that extend something.
    extensions_named: Lists<Name, Key>,
    gaps: Gaps,
    /// The `expect` declaration for each `actual` one, and the other way around.
    expected: FxHashMap<Key, Key>,
    pub actuals: FxHashMap<Key, Vec<Key>>,
    pub known: Option<Known>,
}

/// What becomes the lists of the project when all files were added.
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
    /// Classes that Java sees for Kotlin files, by package, name and module. Several files can add
    /// to one.
    file_classes: FxHashMap<(PathId, Name), Key>,
}

/// The files that cannot be read. They can declare anything with the names that are in them.
#[derive(Debug, Default)]
struct Gaps {
    names: FxHashSet<Name>,
    /// The same by package.
    in_packages: FxHashSet<PathId>,
    /// The names of files that do not say their package.
    anywhere: FxHashSet<Name>,
    /// For files about which nothing is known at all. Sorted.
    blanks: Vec<Blank>,
}

impl Gaps {
    fn add(&mut self, facts: &Facts, gap: &Gap) {
        let package = facts.package.iter().map(|word| word.name);
        let package = package.collect::<Vec<_>>();
        for name in &gap.names {
            self.names.insert(*name);
            match gap.has_package {
                true => self.in_packages.insert(PathId::at(&package, *name)),
                false => self.anywhere.insert(*name),
            };
        }
    }

    fn has(&self, name: Name) -> bool {
        self.names.contains(&name)
    }

    /// Whether one of them that says its package could declare this at the top of it.
    fn can_declare(&self, at: PathId) -> bool {
        self.in_packages.contains(&at)
    }

    /// Whether one of them that does not say its package mentions a name.
    fn has_anywhere(&self, name: Name) -> bool {
        self.anywhere.contains(&name)
    }
}

impl Above {
    /// Adds a supertype that is not in the project. A single name says that its package is not
    /// known.
    pub(crate) fn add_outside(&mut self, path: Path) {
        self.is_open = true;
        self.is_unknown |= path.len() == 1;
        self.outside.push(path);
    }
}

impl MemberInfo {
    /// Whether a name is what the other language calls this.
    pub(crate) fn is_known_as(&self, name: Name) -> bool {
        self.name != name || self.has_one_name
    }

    /// Whether this can override a getter or setter of Java, which stays a property for Kotlin.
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

/// The name that constructors are found by. It cannot be written in a program.
pub(crate) const CONSTRUCTOR: &str = "<init>";

/// More functions with one name than this are not told apart. The class with the most in real code
/// has a hundred.
const MAX_SAME: usize = 400;

/// The same for a package in all modules, before those are left out that a file does not see.
const MAX_SPOTS: usize = 2_000;

/// Names in more packages or classes than this are looked for in all that matter to a file.
const MAX_PLACES: usize = 8;

/// Reports how much work something is, and returns whether to go on.
#[must_use]
pub(crate) fn has_time(budget: &Budget, steps: usize) -> bool {
    budget.spend(steps + 1)
}

/// Goes one level deeper. What is too deep counts too, because in facts that somebody forged, many
/// things can have the same part.
pub(crate) fn deeper<T>(budget: &Budget, inner: impl FnOnce() -> T) -> Option<T> {
    let _ = budget.spend(8);
    budget.deeper(inner)
}

impl Project {
    /// Names the declarations. No type is resolved yet.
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
        for (number, source) in sources.iter().enumerate() {
            let is_std = number < library;
            let Some(facts) = &source.facts else {
                blanks.push(&*source.path);
                continue;
            };
            if let Some(gap) = &facts.gap {
                if !has_time(budget, gap.names.len() * 32) {
                    break;
                }
                project.gaps.add(facts, gap);
                let names = facts
                    .package
                    .iter()
                    .map(|word| word.name)
                    .collect::<Vec<_>>();
                let packages = (1..=names.len()).map(|end| PathId::of(&names[..end]));
                project.packages.extend(packages);
                continue;
            }
            if !has_time(budget, facts.words.len() * 16) {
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
            let set = project.add_set(&source.path, &package, is_std);
            let mut place = symbols.package(match is_std {
                true => "library",
                false => &project.sets[set as usize].root,
            });
            let mut names = Vec::new();
            for word in &facts.package {
                names.push(word.name);
                project.packages.insert(PathId::of(&names));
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

    /// Finds out in which packages files can be that nobody can read. Both languages expect them in
    /// directories with the name of their package, and Kotlin can leave out what all have in common.
    fn add_blanks(&mut self, blanks: &[&str], sources: &[Source<Facts>], budget: &Budget) {
        if blanks.is_empty() {
            return;
        }
        fn directory(path: &str) -> &str {
            path.rsplit_once('/').map_or("", |(directory, _)| directory)
        }
        // What other files say about their packages, by the last name in it, and by directory.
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
        for path in blanks {
            // Nobody else sees what a script declares.
            if path.ends_with(".kts") {
                continue;
            }
            let is_kotlin = !path.ends_with(".java");
            let directory = directory(path);
            let texts = directory.split('/').collect::<Vec<_>>();
            let marked = SourceSet::marked(&texts).filter(|at| at + 2 < texts.len());
            let parts = texts.into_iter().map(Name::of).collect::<Vec<_>>();
            let starts = match marked {
                Some(at) => at + 3..at + 4,
                // Any part of it can be the first of the package.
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
                let around = (1..=package.len()).map(|end| PathId::of(&package[..end]));
                self.packages.extend(around);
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

    /// Finds out which declarations of a multiplatform project are one thing.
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
            for (class, ty) in keys.classes.iter().zip(&keys.types) {
                self.pair_parts(*class, *ty);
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

    /// Lets a class of a platform lead to what common code knows of the classes around it.
    fn pair_parts(&mut self, class: Key, expected: Key) {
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
        if let Some(class) = self.classes.get_mut(&expected) {
            class.info.companion = class.info.companion.or(companion);
        }
    }

    /// The things that are declared with `expect` in the module of a file.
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

    fn add_set(&mut self, path: &str, package: &[&str], is_std: bool) -> u32 {
        let set = match is_std {
            true => SourceSet::new("library/a", &[]),
            false => SourceSet::new(path, package),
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
            text: find("java.lang.String")?,
            class: find("java.lang.Class")?,
            kotlin_class: find("kotlin.reflect.KClass")?,
            enumeration: find("java.lang.Enum")?,
            record: find("java.lang.Record")?,
            annotation: find("java.lang.annotation.Annotation")?,
            iterable: find("java.lang.Iterable")?,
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

    /// Those of several things that code in a source set means.
    fn closest(&self, from: Name, spots: &[Spot], budget: &Budget) -> Vec<Spot> {
        let Some(own) = self.set_numbers.get(&from) else {
            return Vec::new();
        };
        if let [only] = spots {
            return vec![*only];
        }
        let own = &self.sets[*own as usize];
        if !has_time(budget, spots.len() * (own.module.len() + 8)) {
            return Vec::new();
        }
        let rank = |spot: &Spot| own.closeness(&self.sets[spot.set as usize], spot.is_expected);
        let mut best = FxHashMap::<(u64, bool), [usize; 8]>::default();
        let ranks = spots.iter().map(rank).collect::<Vec<_>>();
        for (spot, rank) in spots.iter().zip(&ranks) {
            let best = best.entry((spot.shape, spot.is_alias)).or_insert(*rank);
            *best = (*best).max(*rank);
        }
        let spots = spots.iter().zip(&ranks);
        let spots = spots.filter(|(spot, rank)| best[&(spot.shape, spot.is_alias)] == **rank);
        // Everybody means the `expect` declaration.
        let mut seen = FxHashSet::default();
        let spots = spots.map(|(spot, _)| match self.expected.get(&spot.key) {
            Some(key) => Spot {
                key: *key,
                is_expected: true,
                ..*spot
            },
            None => *spot,
        });
        spots.filter(|spot| seen.insert(spot.key)).collect()
    }

    /// What there is to know without looking at code. Answers that take types return nothing until
    /// somebody has resolved those.
    pub(crate) fn answer<'p>(&'p self, question: &Question, budget: &Budget) -> Option<Answer<'p>> {
        Some(match question {
            Question::File(path) => Answer::File(Own {
                keys: self.files.get(path)?,
                all: &self.members,
            }),
            Question::Known => Answer::Known(self.known.as_ref()?),
            Question::Package(path) => {
                if !self.packages.contains(path) {
                    return None;
                }
                Answer::Yes
            }
            Question::Class { from, at } => {
                if self.gaps.can_declare(*at) {
                    return Some(Answer::Open);
                }
                let spots = self.classes_at.get(at)?;
                if spots.len() > MAX_SPOTS {
                    return Some(Answer::Cut);
                }
                let found = self.closest(*from, spots, budget);
                let mut classes = found.iter().filter(|spot| !spot.is_alias);
                match (classes.next(), classes.next(), &*found) {
                    (None, _, []) => return None,
                    (None, _, [alias]) => Answer::Alias(alias.key),
                    // Platforms can have an alias for it.
                    (Some(only), None, all) if all.len() == 1 || only.is_expected => {
                        Answer::Key(only.key)
                    }
                    _ => Answer::Open,
                }
            }
            Question::Functions { from, at } => {
                if self.gaps.can_declare(*at) {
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
                Answer::Keys(found.iter().map(|spot| spot.key).collect())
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
                let closest = self.closest_actuals(*from, around, budget)?;
                if around == *key {
                    return Some(Answer::Keys(closest));
                }
                // The class around it decides. A class that lacks this, as somebody is still
                // writing it, does not get it from other platforms.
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
            Question::Declared(name) => {
                if !self.gaps.has(*name) && !self.declared.contains(name) {
                    return None;
                }
                Answer::Yes
            }
        })
    }

    /// The class at the top of a file that something is in, or the thing itself at the top.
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

    /// The `actual` declarations for an `expect` one that suit the platforms of a set best.
    fn closest_actuals(&self, from: Name, key: Key, budget: &Budget) -> Option<Arc<[Key]>> {
        let actuals = self.actuals.get(&key)?;
        if !has_time(budget, actuals.len() * 4) {
            return None;
        }
        let own = &self.sets[*self.set_numbers.get(&from)? as usize];
        let ranks = actuals.iter().filter_map(|key| {
            let set = self
                .set_numbers
                .get(&self.files.get(&self.file_of(*key)?)?.set)?;
            let set = &self.sets[*set as usize];
            let is_certain = own.platforms != Platforms::Unknown || own.root == set.root;
            let is_seen = is_certain && own.platforms.see(set.platforms);
            is_seen.then(|| (own.closeness(set, false), *key))
        });
        let ranks = ranks.collect::<Vec<_>>();
        let best = ranks.iter().map(|(rank, _)| *rank).max()?;
        let closest = ranks.iter().filter(|(rank, _)| *rank == best);
        Some(closest.map(|(_, key)| *key).collect())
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
            // What is `actual` was found in the `expect` class.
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

/// Adds the declarations of one file.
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
            // Nothing refers to it, but local classes can be in it.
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
            self.declare(class.name.name);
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

    fn declare(&mut self, name: Name) {
        if !self.is_std {
            self.project.declared.insert(name);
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

    /// Notes that something at the top of the package has a name, and returns where it is.
    fn place_name(&mut self, name: Name) -> PathId {
        self.pairs.placed.push((name, PathId::of(&self.package)));
        PathId::at(&self.package, name)
    }

    /// The class in which others find the members of a file.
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
            self.declare(value.name.name);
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
            self.declare(name);
        }
        let finder = match member.owner {
            Owner::Class(index) if is_top => self.file_class(&facts.classes[index.at()]),
            _ => owner,
        };
        if let Some(owner) = finder {
            // Java knows a function only by its other name. A property is found by both, because
            // Java can see its field.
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
                if !self.is_std {
                    self.project.declared.insert(*other);
                }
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

/// The names of the types of a function as they are written.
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
