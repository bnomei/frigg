//! File-scoped type and member lookup with JVM visibility and platform rules.

use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::sync::{Arc, LazyLock};

use frigg_scip::{Budget, Key, Name};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::Jvm;
use crate::ast::{
    ClassIndex, ClassKind, Code, Facts, Flags, Language, MemberIndex, MemberKind, Owner, Primitive,
    Span, TypeId, TypePart, TypeRef,
};
use crate::build::{Build, MAX_ABOVE};
use crate::project::{
    AboutMember, Above, Answer, Blank, CONSTRUCTOR, ClassInfo, ClassTypes, FileKeys, Found, Known,
    MemberInfo, Named, Own, Places, Proto, Question, Signature, deeper,
};
use crate::types::{Args, Likely, Null, Path, PathId, Ty, Wild};

/// Query source for declaration building or file resolution.
#[derive(Clone, Copy)]
pub(crate) enum World<'a, 'p> {
    /// Record file queries against the complete project for incremental updates.
    Complete(&'a frigg_scip::View<'p, Jvm>),
    /// Resolve dependencies on demand while constructing the project.
    Partial(&'a Build<'p>),
}

impl<'p> World<'_, 'p> {
    fn ask(&self, question: Question) -> Option<Answer<'p>> {
        match self {
            Self::Complete(view) => view.ask(question),
            Self::Partial(build) => build.ask(&question),
        }
    }

    fn budget(&self) -> &Budget {
        match self {
            Self::Complete(view) => view.budget(),
            Self::Partial(build) => build.budget,
        }
    }
}

/// Reference classification for the document writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Link {
    Key(Key),
    /// Shared `expect` declaration with possible platform implementations.
    Expected(Key),
    /// A variable, by its number in the file.
    Local(u32),
    /// Known not to refer to a project declaration.
    Outside,
    /// No occurrence to emit, as for labels and implicit `it`.
    Nothing,
    /// No unique target can be established.
    Open,
}

impl Link {
    pub(crate) fn is_known(&self) -> bool {
        matches!(self, Self::Key(_) | Self::Expected(_))
    }
}

/// Kotlin types without a corresponding class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Builtin {
    Primitive(Primitive),
    Array,
    ArrayOf(Primitive),
    Unit,
    Nothing,
}

/// Resolution of a name in type position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Meaning {
    Class(Key),
    Alias(Key),
    Parameter(Key),
    Builtin(Builtin),
    /// External type. A single-component path leaves the package unknown.
    Outside(Path),
    Open,
}

/// Lexical position for type lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Place {
    pub owner: Owner,
    /// Most recent local class visible at this position.
    pub previous: Option<ClassIndex>,
    /// Only the class's type parameters are in scope while resolving its header.
    pub header: Option<ClassIndex>,
}

impl Place {
    pub(crate) fn of(owner: Owner) -> Self {
        Self {
            owner,
            previous: None,
            header: None,
        }
    }
}

/// A member viewed through a particular receiver type.
#[derive(Debug, Clone)]
pub(crate) struct Candidate<'p> {
    pub key: Key,
    pub info: &'p MemberInfo,
    pub types: Option<&'p Signature>,
    /// Declaring class parameters paired with the receiver's type arguments.
    pub parameters: &'p [Named],
    pub args: Args,
    /// See [`Found::is_doubtful`].
    pub is_doubtful: bool,
    /// Module visibility is uncertain.
    pub is_far: bool,
    /// An incomplete project class could override this library member.
    pub is_veiled: bool,
}

/// Functions, properties and aliases at the top of files.
#[derive(Debug, Clone, Default)]
pub(crate) struct Functions {
    pub near: Vec<Key>,
    /// Candidates with uncertain module visibility.
    pub far: Arc<[Key]>,
    /// Additional top-level declarations may exist.
    pub is_open: bool,
}

impl Functions {
    pub(crate) fn all(&self) -> impl Iterator<Item = Key> {
        self.near.iter().chain(&*self.far).copied()
    }

    pub(crate) fn is_empty(&self) -> bool {
        !self.is_open && self.all().next().is_none()
    }
}

/// Member lookup result including uncertainty from missing declarations.
#[derive(Debug, Clone, Default)]
pub(crate) struct Candidates<'p> {
    pub found: Vec<Candidate<'p>>,
    /// The candidate list may be incomplete.
    pub is_open: bool,
    /// Missing candidates could belong to the project.
    pub is_unknown: bool,
    /// Parse or budget failure prevents complete lookup.
    pub is_cut: bool,
}

/// Possible origin of missing candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum More {
    Nothing,
    Library,
    Project,
}

/// Access path used for member visibility checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    Object,
    Super,
    /// Class-qualified lookup without an instance.
    Class,
}

impl Candidates<'_> {
    pub(crate) fn more(&self) -> More {
        match (self.is_unknown, self.is_open) {
            (true, _) => More::Project,
            (false, true) => More::Library,
            (false, false) => More::Nothing,
        }
    }

    fn cut(&mut self) {
        self.found.clear();
        self.is_open = true;
        self.is_unknown = true;
        self.is_cut = true;
    }
}

/// Wildcard import resolving to a project package or class.
pub(crate) struct Star {
    pub path: Path,
    is_package: bool,
    pub is_static: bool,
}

/// The members of `Any`.
static IN_ANY: LazyLock<[Name; 3]> =
    LazyLock::new(|| ["equals", "hashCode", "toString"].map(Name::of));

/// Kotlin `String` members. Other operations are extensions, below nearer project extensions.
static IN_TEXT: LazyLock<[Name; 9]> = LazyLock::new(|| {
    let of_any = ["equals", "hashCode", "toString"];
    let others = ["length", "get", "plus", "subSequence", "compareTo", "chars"];
    let names = [&of_any[..], &others].concat();
    std::array::from_fn(|at| Name::of(names[at]))
});

/// Synthetic package for Kotlin members of classes represented by Java types.
pub(crate) const BUILTIN: &str = "kotlin.builtin";

/// Implicit Kotlin imports.
const KOTLIN_PACKAGES: &[&str] = &[
    "kotlin",
    BUILTIN,
    "kotlin.collections",
    "kotlin.io",
    "kotlin.text",
    "kotlin.sequences",
    "kotlin.ranges",
    "kotlin.annotation",
    "kotlin.comparisons",
    "kotlin.jvm",
    "java.lang",
];

static REFLECT: LazyLock<Path> = LazyLock::new(|| path_of("kotlin.reflect"));

/// Kotlin reflection types for callable references.
static REFLECTED: LazyLock<[Name; 8]> = LazyLock::new(|| {
    [
        "KCallable",
        "KFunction",
        "KProperty",
        "KMutableProperty",
        "KProperty0",
        "KMutableProperty0",
        "KProperty1",
        "KMutableProperty1",
    ]
    .map(Name::of)
});

static BUILTINS: LazyLock<FxHashMap<Name, Builtin>> = LazyLock::new(|| {
    let mut all = FxHashMap::default();
    for (primitive, _, _, name) in Primitive::ALL {
        all.insert(Name::of(name), Builtin::Primitive(primitive));
        let array = Name::of(&format!("{name}Array"));
        all.insert(array, Builtin::ArrayOf(primitive));
    }
    all.insert(Name::of("Array"), Builtin::Array);
    all.insert(Name::of("Unit"), Builtin::Unit);
    all.insert(Name::of("Nothing"), Builtin::Nothing);
    all
});

pub(crate) fn path_of(text: &str) -> Path {
    text.split('.').map(Name::of).collect()
}

/// Whether a path is one of `View::foreign_companion`, which extend nothing.
fn is_foreign_companion(path: &[Name]) -> bool {
    matches!(path, [first, _, last] if *first == Name::of("?") && *last == Name::of("Companion"))
}

fn joined(path: &[Name], name: Name) -> Path {
    path.iter().copied().chain([name]).collect()
}

/// Per-file lookup caches and traversal status.
#[derive(Default)]
pub(crate) struct Cache {
    types: RefCell<FxHashMap<(Place, Name), Meaning>>,
    /// Imports by the name that they add.
    imports: OnceCell<FxHashMap<Name, Vec<u32>>>,
    /// Classes and members at the top of the file.
    own: OnceCell<Tops>,
    stars: OnceCell<Vec<Star>>,
    implicit: OnceCell<Vec<Path>>,
    /// Primary constructors by class.
    primary: OnceCell<FxHashMap<ClassIndex, MemberIndex>>,
    /// Hierarchies after platform-specific alias expansion.
    aliased: RefCell<FxHashMap<Key, Arc<Above>>>,
    /// A depth failure keeps dependent references open until the enclosing scope ends.
    is_cut: Cell<bool>,
    /// A lookup limit marks the whole file unfinished, even after scope recovery.
    is_unfinished: Cell<bool>,
}

impl Cache {
    pub(crate) fn is_cut(&self) -> bool {
        self.is_cut.get()
    }

    pub(crate) fn is_unfinished(&self) -> bool {
        self.is_unfinished.get()
    }

    /// Clear the depth failure only after leaving all dependent expressions.
    pub(crate) fn mend(&self) {
        self.is_cut.set(false);
    }
}

/// Top-level declarations of the current file.
#[derive(Default)]
struct Tops {
    /// `None` if several have the name.
    classes: FxHashMap<Name, Option<ClassIndex>>,
    members: FxHashMap<Name, Vec<MemberIndex>>,
}

pub(crate) type Emit<'e> = dyn FnMut(Span, Link) + 'e;

pub(crate) struct View<'a, 'p> {
    pub world: World<'a, 'p>,
    pub facts: &'a Facts,
    pub keys: &'p FileKeys,
    own: Own<'p>,
    pub file: Name,
    pub known: &'p Known,
    pub cache: &'a Cache,
    blanks: &'p [Blank],
    /// Current declaration, used for private access checks.
    pub here: Cell<Owner>,
}

impl<'a, 'p> View<'a, 'p> {
    /// Require project and library metadata and matching declaration counts: file-local
    /// class and member indices address the project's key lists by position.
    pub(crate) fn new(
        world: World<'a, 'p>,
        file: Name,
        facts: &'a Facts,
        cache: &'a Cache,
    ) -> Option<Self> {
        let Some(Answer::File(own)) = world.ask(Question::File(file)) else {
            return None;
        };
        let keys = own.keys;
        let Some(Answer::Known(known)) = world.ask(Question::Known) else {
            return None;
        };
        let Some(Answer::Blanks(blanks)) = world.ask(Question::Blanks) else {
            return None;
        };
        let is_same =
            keys.classes.len() == facts.classes.len() && keys.members.len() == facts.members.len();
        is_same.then_some(Self {
            world,
            facts,
            keys,
            own,
            file,
            known,
            cache,
            blanks,
            here: Cell::new(Owner::File),
        })
    }

    pub(crate) fn is_kotlin(&self) -> bool {
        self.facts.language == Language::Kotlin
    }

    pub(crate) fn budget(&self) -> &Budget {
        self.world.budget()
    }

    /// Exhaustion invalidates subsequent resolution results.
    pub(crate) fn spend(&self, steps: usize) -> bool {
        self.world.budget().spend(steps + 1)
    }

    /// On depth exhaustion `T::default()` must represent an unknown result.
    pub(crate) fn deeper<T: Default>(&self, inner: impl FnOnce() -> T) -> T {
        deeper(self.world.budget(), inner).unwrap_or_else(|| {
            self.cut();
            T::default()
        })
    }

    pub(crate) fn cut(&self) {
        self.cache.is_cut.set(true);
    }

    // Questions.

    pub(crate) fn ask(&self, question: Question) -> Option<Answer<'p>> {
        let answer = self.spend(2).then(|| self.world.ask(question))?;
        if let Some(Answer::Cut) = answer {
            self.cache.is_unfinished.set(true);
        }
        answer
    }

    fn key_of(&self, question: Question) -> Option<Key> {
        match self.ask(question)? {
            Answer::Key(key) => Some(key),
            _ => None,
        }
    }

    pub(crate) fn info(&self, class: Key) -> Option<&'p ClassInfo> {
        match self.ask(Question::Info(class))? {
            Answer::Class(info) => Some(info),
            _ => None,
        }
    }

    pub(crate) fn flags_of(&self, class: Key) -> Flags {
        self.info(class).map_or(Flags::default(), |info| info.flags)
    }

    pub(crate) fn header(&self, class: Key) -> Option<(&'p ClassInfo, Option<&'p ClassTypes>)> {
        match self.ask(Question::Header(class))? {
            Answer::Header { info, types } => Some((info, types)),
            _ => None,
        }
    }

    pub(crate) fn member(&self, member: Key) -> Option<AboutMember<'p>> {
        let _ = self.spend(10);
        if let World::Complete(_) = self.world
            && let Some(own) = self.own.member(member, self.file)
        {
            return self.spend(4).then_some(own);
        }
        match self.ask(Question::Member(member))? {
            Answer::Member { info, types } => Some((info, types)),
            _ => None,
        }
    }

    /// The type of a member, in terms of its type parameters and those of its class.
    pub(crate) fn type_of(&self, member: Key) -> Ty {
        if let Some((_, Some(types))) = self.member(member)
            && let Some(ty) = &types.ty
        {
            return ty.clone();
        }
        match self.ask(Question::Type(member)) {
            Some(Answer::Type(ty)) => ty.clone(),
            _ => Ty::Unknown,
        }
    }

    pub(crate) fn above(&self, class: Key) -> Arc<Above> {
        match self.ask(Question::Above(class)) {
            Some(Answer::Above(above)) => {
                if above.is_cut && above.classes.len() > MAX_ABOVE {
                    self.cache.is_unfinished.set(true);
                }
                match above.is_expected {
                    true => self.with_actuals(class, above),
                    false => above,
                }
            }
            _ => Arc::new(Above {
                is_open: true,
                is_cut: true,
                is_unknown: true,
                ..Above::default()
            }),
        }
    }

    /// Include platform-specific aliases and flag missing `actual` declarations.
    fn with_actuals(&self, class: Key, above: Arc<Above>) -> Arc<Above> {
        if let Some(known) = self.cache.aliased.borrow().get(&class) {
            return known.clone();
        }
        let from = self.keys.set;
        let is_seen = |(class, _): &&(Key, Ty)| {
            let key = *class;
            match self.ask(Question::Actuals { from, key }) {
                Some(Answer::Keys(keys)) => keys.iter().any(|key| self.info(*key).is_none()),
                other => other.is_some(),
            }
        };
        let seen = above.aliased.iter().filter(is_seen).collect::<Vec<_>>();
        let is_unknown = |key: Key| {
            self.flags_of(key).has(Flags::EXPECT)
                && above.aliased.iter().all(|(own, _)| *own != key)
                && match self.ask(Question::Actuals { from, key }) {
                    Some(Answer::Yes) => true,
                    Some(Answer::Keys(keys)) => {
                        let mut flags = keys.iter().map(|key| self.flags_of(*key));
                        flags.any(|flags| flags.has(Flags::BROKEN))
                    }
                    _ => false,
                }
        };
        let unknown = above
            .classes
            .iter()
            .position(|(class, _)| is_unknown(*class));
        let is_same = seen.is_empty() && unknown.is_none();
        let above = match is_same || !self.spend(above.classes.len() * 4) {
            true => above.clone(),
            false => {
                let mut with = (*above).clone();
                with.is_open |= unknown.is_some();
                with.is_unknown |= unknown.is_some();
                let unknown = unknown.map(|index| index as u32 + 1);
                with.certain = with.certain.into_iter().chain(unknown).min();
                for (class, ty) in seen {
                    match ty {
                        Ty::Class(other, args) => self.add_alias(&mut with, *other, args),
                        ty => {
                            with.is_open = true;
                            match ty {
                                Ty::Outside(path, _) => with.outside.push(path.clone()),
                                _ => with.is_unknown = true,
                            }
                            let mut classes = above.classes.iter();
                            let first = classes.position(|(other, _)| other == class);
                            let certain = first.map(|first| first as u32 + 1);
                            with.certain = with.certain.into_iter().chain(certain).min();
                        }
                    }
                }
                Arc::new(with)
            }
        };
        let mut aliased = self.cache.aliased.borrow_mut();
        aliased.insert(class, above.clone());
        above
    }

    /// Merge the alias target's hierarchy into the visible supertypes.
    fn add_alias(&self, with: &mut Above, class: Key, args: &Args) {
        let Some(Answer::Above(above)) = self.ask(Question::Above(class)) else {
            with.is_open = true;
            with.is_unknown = true;
            return;
        };
        with.is_open |= above.is_open;
        with.is_unknown |= above.is_unknown;
        with.has_more |= above.has_more;
        with.is_cut |= above.is_cut || with.classes.len() + above.classes.len() > MAX_ABOVE;
        if with.is_cut || !self.spend(above.classes.len() * (4 + with.classes.len() / 4)) {
            return;
        }
        for (other, own) in &above.classes {
            if !with.classes.iter().any(|(known, _)| known == other) {
                with.classes
                    .push((*other, own.with(&above.parameters, args)));
            }
        }
        with.outside.extend(above.outside.iter().cloned());
    }

    pub(crate) fn has_package(&self, path: &[Name]) -> bool {
        self.ask(Question::Package(PathId::of(path))).is_some()
    }

    pub(crate) fn is_far(&self, class: Key) -> bool {
        let Some(info) = self.info(class).filter(|info| info.owner.is_none()) else {
            return false;
        };
        let at = PathId::at(&info.package, info.name);
        let question = Question::Class {
            from: self.keys.set,
            at,
            is_in_gap: false,
        };
        matches!(self.ask(question), Some(Answer::Far(_)))
    }

    /// Missing names in a project package may be generated rather than external.
    pub(crate) fn is_own(&self, package: &[Name]) -> bool {
        !package.is_empty() && {
            let answer = self.ask(Question::Package(PathId::of(package)));
            matches!(answer, Some(Answer::Package { is_own: true }))
        }
    }

    pub(crate) fn imports_own(&self, index: usize) -> bool {
        let import = &self.facts.imports[index];
        self.is_own(&import.path[..usize::from(import.packages).min(import.path.len())])
    }

    fn elsewhere(&self, path: &[Name], is_own: bool) -> Meaning {
        match is_own {
            true => Meaning::Open,
            false => Meaning::Outside(path.into()),
        }
    }

    pub(crate) fn declares(&self, name: Name) -> bool {
        self.declares_with_arity(name, None)
    }

    /// Account for aliases and implicit JVM names when checking possible project declarations.
    pub(crate) fn declares_with_arity(&self, name: Name, arity: Option<usize>) -> bool {
        // Java uses implicit names for Kotlin object instances and unnamed companions.
        let is_implicit =
            !self.is_kotlin() && ["INSTANCE", "Companion"].map(Name::of).contains(&name);
        let is_declared = |name| match self.ask(Question::Declared(name)) {
            Some(Answer::JavaArity(count)) => arity.is_none_or(|n| n == usize::from(count)),
            answer => answer.is_some(),
        };
        let mut imports = self.imports_of(name).iter().map(|index| *index as usize);
        is_implicit
            || is_declared(name)
            || imports.any(|index| {
                let import = &self.facts.imports[index];
                import.alias.is_some() && import.path.last().is_some_and(|name| is_declared(*name))
            })
    }

    /// One link per prefix of a qualified package name.
    pub(crate) fn package_links(&self, names: &[Name]) -> impl Iterator<Item = Link> {
        let mut is_own = true;
        (1..=names.len()).map(move |count| {
            is_own = is_own && self.has_package(&names[..count]);
            match is_own {
                true => Link::Nothing,
                false => Link::Outside,
            }
        })
    }

    fn places(&self, name: Name) -> Option<Places<'p>> {
        match self.ask(Question::Places(name))? {
            Answer::Places(places) => Some(places),
            _ => None,
        }
    }

    /// Return a candidate path and whether a file with an unknown package might declare it.
    fn place_in(&self, package: &[Name], name: Name) -> Option<(PathId, bool)> {
        let places = self.places(name)?;
        let id = PathId::of(package);
        let is_there = match &places.packages {
            Some(packages) => packages.contains(&id),
            None => true,
        };
        let at = PathId::at(package, name);
        (is_there || places.is_in_gap).then_some((at, places.is_anywhere))
    }

    /// Check for unreadable files in this package. Only Kotlin files can add top-level functions.
    fn is_blank(&self, package: &[Name], has_functions: bool) -> bool {
        let is_there = |package, is_kotlin| {
            let blank = Blank { package, is_kotlin };
            self.blanks.binary_search(&blank).is_ok()
        };
        !self.blanks.is_empty() && {
            let package = PathId::of(package);
            is_there(package, true) || !has_functions && is_there(package, false)
        }
    }

    /// Whether a file that cannot be read could declare something with this name.
    pub(crate) fn has_gap(&self, name: Name) -> bool {
        self.ask(Question::Gap(name)).is_some()
    }

    pub(crate) fn nested(&self, class: Key, name: Name) -> Option<Meaning> {
        let places = self.places(name)?;
        let nested = |class| {
            if places.classes.iter().any(|all| !all.contains(&class)) {
                return None;
            }
            Some(match self.ask(Question::Nested { class, name })? {
                Answer::Key(key) => Meaning::Class(key),
                _ => Meaning::Open,
            })
        };
        nested(class).or_else(|| {
            let flags = self.info(class)?.flags;
            if flags.has(Flags::BROKEN) {
                return Some(Meaning::Open);
            }
            let actuals = flags.has(Flags::EXPECT).then(|| self.actuals(class))?;
            actuals.iter().copied().find_map(nested)
        })
    }

    /// The companion of a class. Common code need not say that a class has one on a platform.
    pub(crate) fn companion(&self, class: Key) -> Option<Key> {
        let info = self.info(class)?;
        info.companion.or_else(|| {
            let actuals = info.flags.has(Flags::EXPECT).then(|| self.actuals(class))?;
            let mut companions = actuals.iter().map(|class| self.info(*class)?.companion);
            companions.find_map(|companion| companion)
        })
    }

    /// The `actual` declarations that this file can use for an `expect` one.
    pub(crate) fn actuals(&self, key: Key) -> Arc<[Key]> {
        let from = self.keys.set;
        match self.ask(Question::Actuals { from, key }) {
            Some(Answer::Keys(keys)) => keys,
            _ => Arc::default(),
        }
    }

    /// The `expect` declaration for an `actual` one.
    pub(crate) fn expected(&self, key: Key, flags: Flags) -> Option<Key> {
        match flags.has(Flags::ACTUAL) {
            true => self.key_of(Question::Expected(key)),
            false => None,
        }
    }

    pub(crate) fn class_in(&self, package: &[Name], name: Name) -> Option<Meaning> {
        self.class_and_sight(package, name).map(|(found, _)| found)
    }

    /// Package lookup with a flag for uncertain source-set visibility.
    fn class_and_sight(&self, package: &[Name], name: Name) -> Option<(Meaning, bool)> {
        let mut is_far = false;
        let found = self.class_with(package, name, &mut is_far)?;
        Some((found, is_far))
    }

    fn class_with(&self, package: &[Name], name: Name, is_far: &mut bool) -> Option<Meaning> {
        // Private top-level classes are file-local.
        if package == self.keys.package.as_ref()
            && let Some(Some(own)) = self.own().classes.get(&name)
            && self.facts.classes[own.at()].flags.has(Flags::PRIVATE)
        {
            return Some(Meaning::Class(self.keys.types[own.at()]));
        }
        // Prefer a known class to a hypothetical duplicate in an unreadable file.
        let open = || self.is_blank(package, false).then_some(Meaning::Open);
        let Some((at, is_in_gap)) = self.place_in(package, name) else {
            return open();
        };
        let question = Question::Class {
            from: self.keys.set,
            at,
            is_in_gap,
        };
        let Some(answer) = self.ask(question) else {
            return open();
        };
        *is_far = matches!(answer, Answer::Far(_));
        Some(match answer {
            Answer::Key(key) | Answer::Far(key) => {
                let info = self.info(key)?;
                if self.is_kotlin() && info.kind == ClassKind::File {
                    return open();
                }
                let is_unclear = || *is_far || self.is_blank(package, true);
                let is_lonely = || self.expected(key, info.flags).is_none();
                match info.flags.has(Flags::ACTUAL) && is_unclear() && is_lonely() {
                    // Type identity belongs to the `expect` class.
                    true => Meaning::Open,
                    false => Meaning::Class(key),
                }
            }
            Answer::Alias(key) => match self.is_kotlin() {
                true => {
                    let (info, _) = self.member(key)?;
                    match info.flags.has(Flags::ACTUAL) && self.is_blank(package, true) {
                        true => Meaning::Open,
                        false => Meaning::Alias(key),
                    }
                }
                false => return open(),
            },
            _ => Meaning::Open,
        })
    }

    /// Functions and properties at the top of Kotlin files.
    pub(crate) fn functions_in(&self, package: &Path, name: Name) -> Functions {
        if !self.is_kotlin() {
            return Functions::default();
        }
        let from = self.keys.set;
        let answer = match self.place_in(package, name) {
            _ if self.is_blank(package, true) => Some(Answer::Open),
            Some((_, true)) => Some(Answer::Open),
            Some((at, false)) => self.ask(Question::Functions { from, at }),
            None => None,
        };
        let mut functions = Functions::default();
        match answer {
            Some(Answer::Tops { near, far }) => {
                functions.near = near.to_vec();
                functions.far = far;
            }
            other => functions.is_open = other.is_some(),
        }
        if *package == self.keys.package
            && let Some(own) = self.own().members.get(&name)
            && self.spend(own.len())
        {
            for index in own {
                let member = &self.facts.members[index.at()];
                if member.flags.has(Flags::PRIVATE) && member.kind != MemberKind::Alias {
                    functions.near.push(self.keys.members[index.at()]);
                }
            }
        }
        functions
    }

    pub(crate) fn plain_all(&self, functions: &Functions) -> Vec<Candidate<'p>> {
        let near = functions.near.iter().map(|key| (*key, false));
        let far = functions.far.iter().map(|key| (*key, true));
        let all = near.chain(far).filter_map(|(key, is_far)| {
            Some(Candidate {
                is_far,
                ..self.plain(key)?
            })
        });
        all.collect()
    }

    fn own(&self) -> &Tops {
        self.cache.own.get_or_init(|| {
            let mut tops = Tops::default();
            for (index, class) in self.facts.classes.iter().enumerate() {
                if class.owner != Owner::File {
                    continue;
                }
                if class.kind != ClassKind::File {
                    let index = ClassIndex(index as u32);
                    let same = tops.classes.entry(class.name.name);
                    same.and_modify(|other| *other = None)
                        .or_insert(Some(index));
                    continue;
                }
                for index in &class.members {
                    let name = self.facts.members[index.at()].name.name;
                    tops.members.entry(name).or_default().push(*index);
                }
            }
            tops
        })
    }

    pub(crate) fn primary(&self, class: ClassIndex) -> Option<MemberIndex> {
        let primary = self.cache.primary.get_or_init(|| {
            let members = self.facts.members.iter().enumerate();
            let primary = members.filter_map(|(index, member)| match member.owner {
                Owner::Class(class) if member.flags.has(Flags::PRIMARY) => {
                    let is_constructor = member.kind == MemberKind::Constructor;
                    is_constructor.then_some((class, MemberIndex(index as u32)))
                }
                _ => None,
            });
            primary.collect()
        });
        primary.get(&class).copied()
    }

    // Classes.

    pub(crate) fn is_std(&self, class: Key) -> bool {
        self.info(class).is_none_or(|info| info.is_std)
    }

    pub(crate) fn declared_class(&self, ty: &Ty) -> Option<Key> {
        match ty {
            Ty::Class(class, _) if !self.is_std(*class) => Some(*class),
            _ => None,
        }
    }

    pub(crate) fn link_to(&self, class: Key) -> Link {
        let Some(info) = self.info(class) else {
            return Link::Outside;
        };
        match info.is_std {
            true => Link::Outside,
            false => Self::link_with(class, info.flags),
        }
    }

    fn link_with(key: Key, flags: Flags) -> Link {
        match flags.has(Flags::EXPECT) {
            true => Link::Expected(key),
            false => Link::Key(key),
        }
    }

    pub(crate) fn link_to_member(&self, member: Key) -> Link {
        match self.member(member) {
            Some((info, _)) if !info.is_std => Self::link_with(member, info.flags),
            _ => Link::Outside,
        }
    }

    /// Type arguments within the declaring class's own scope.
    pub(crate) fn own_args(&self, class: Key) -> Args {
        let parameters = self.info(class).map_or(&[][..], |info| &info.parameters);
        let parameters = parameters.iter().map(|own| Ty::Parameter(own.key));
        Args::new(parameters).unwrap_or(Args::NONE)
    }

    /// Search declared and inherited nested types.
    pub(crate) fn nested_type(&self, class: Key, name: Name) -> Option<Meaning> {
        let _ = self.spend(24);
        self.nested(class, name).or_else(|| {
            let above = self.above(class);
            let classes = above.classes.iter().skip(1).map(|(class, _)| *class);
            self.inherited(&above, classes, name)
        })
    }

    /// Kotlin qualified lookup excludes inherited nested classes.
    pub(crate) fn nested_behind(&self, class: Key, name: Name) -> Option<Meaning> {
        match self.is_kotlin() {
            true => self.nested(class, name),
            false => self.nested_type(class, name),
        }
    }

    fn inherited(
        &self,
        above: &Above,
        classes: impl Iterator<Item = Key>,
        name: Name,
    ) -> Option<Meaning> {
        if above.is_cut {
            return Some(Meaning::Open);
        }
        let mut found = None::<(Key, Key)>;
        let mut unusable = Vec::new();
        for class in classes {
            let nested = match self.nested(class, name) {
                None => continue,
                Some(Meaning::Class(nested)) => nested,
                Some(other) => return Some(other),
            };
            match self.is_hidden(&unusable, class) {
                Likely::No => {}
                Likely::Maybe => return Some(Meaning::Open),
                Likely::Yes => continue,
            }
            let info = self.info(nested)?;
            // Kotlin checks package visibility at the use site, not along the inheritance path.
            let is_far = || {
                let mut near = above.classes.iter().take(above.near as usize);
                !self.is_kotlin()
                    && self.spend(near.len() / 4)
                    && !near.any(|(other, _)| *other == class)
            };
            if info.flags.has(Flags::PRIVATE)
                || !self.is_for_here(info.flags, &info.package)
                || info.flags.has(Flags::PACKAGE) && is_far()
            {
                unusable.push(class);
                continue;
            }
            match found {
                None => found = Some((class, nested)),
                Some((nearer, _)) => {
                    // A nearer declaration hides inherited nested classes.
                    let above = self.above(nearer);
                    if !self.spend(above.classes.len() / 4)
                        || !above.classes.iter().any(|(other, _)| *other == class)
                    {
                        return Some(Meaning::Open);
                    }
                }
            }
        }
        found.map(|(_, nested)| Meaning::Class(nested))
    }

    /// An inaccessible nearer declaration can still hide an inherited nested type.
    fn is_hidden(&self, unusable: &[Key], class: Key) -> Likely {
        let is_below = |below: &Key| {
            let above = self.above(*below);
            self.spend(above.classes.len() / 4)
                && above.classes.iter().any(|(other, _)| *other == class)
        };
        if !unusable.iter().any(is_below) {
            return Likely::No;
        }
        let info = self.info(class);
        // An interface can be above other classes too.
        match info.is_some_and(|info| info.kind == ClassKind::Interface) {
            true => Likely::Maybe,
            false => Likely::Yes,
        }
    }

    fn is_for_here(&self, flags: Flags, package: &Path) -> bool {
        !flags.has(Flags::PACKAGE) || *package == self.keys.package
    }

    /// Project a type's arguments onto a requested supertype.
    pub(crate) fn as_class(&self, ty: &Ty, wanted: Key) -> Option<Args> {
        self.flat(ty).iter().find_map(|ty| match ty {
            Ty::Class(class, args) if *class == wanted => Some(args.clone()),
            Ty::Class(class, args) => {
                let above = self.above(*class);
                if !self.spend(above.classes.len() / 4) {
                    return None;
                }
                let mut classes = above.classes.iter();
                let (_, found) = classes.find(|(class, _)| *class == wanted)?;
                Some(found.with(&above.parameters, args))
            }
            _ => None,
        })
    }

    /// Flatten intersections and substitute bounds, using `Unknown` for unresolved components.
    pub(crate) fn flat<'t>(&self, ty: &'t Ty) -> Cow<'t, [Ty]> {
        if !matches!(ty, Ty::Parameter(_) | Ty::All(_)) {
            return Cow::Borrowed(std::slice::from_ref(ty));
        }
        let mut flat = Vec::new();
        let mut waiting = vec![ty.clone()];
        // Bounds can name each other: `<A extends B & C, B extends A>`.
        for _ in 0..32 {
            match waiting.pop() {
                Some(Ty::All(parts)) => waiting.extend(parts.as_slice().iter().rev().cloned()),
                Some(ty @ Ty::Parameter(_)) => waiting.push(self.bound(&ty)),
                Some(ty) => flat.push(ty),
                None => return Cow::Owned(flat),
            }
        }
        flat.push(Ty::Unknown);
        Cow::Owned(flat)
    }

    /// Follow type parameter bounds, preserving non-parameter types.
    pub(crate) fn bound(&self, ty: &Ty) -> Ty {
        let mut ty = ty.clone();
        // `<A extends B, B extends C>`.
        for _ in 0..8 {
            let Ty::Parameter(key) = &ty else {
                return ty;
            };
            ty = match self.ask(Question::Bound(*key)) {
                Some(Answer::Type(bound)) => bound.clone(),
                _ => return Ty::Unknown,
            };
        }
        Ty::Unknown
    }

    // Names of types.

    /// Resolve the class prefix of a qualified path and count the components consumed.
    pub(crate) fn class_at_path(&self, names: &[Name]) -> Option<(Meaning, usize)> {
        for (index, name) in names.iter().enumerate() {
            if !self.spend(index) {
                return None;
            }
            match self.class_in(&names[..index], *name) {
                Some(Meaning::Class(class)) => {
                    let mut class = class;
                    for (used, name) in names.iter().enumerate().skip(index + 1) {
                        match self.nested_behind(class, *name) {
                            Some(Meaning::Class(nested)) => class = nested,
                            Some(other) => return Some((other, names.len())),
                            None => return Some((Meaning::Class(class), used)),
                        }
                    }
                    return Some((Meaning::Class(class), names.len()));
                }
                // A package excludes a sibling class of the same name.
                Some(Meaning::Open) | None if self.has_package(&names[..=index]) => {}
                Some(other) => return Some((other, index + 1)),
                None => return None,
            }
        }
        None
    }

    pub(crate) fn import_path(&self, index: usize) -> Vec<Name> {
        self.facts.imports[index].path.to_vec()
    }

    pub(crate) fn imports_of(&self, name: Name) -> &'a [u32] {
        let imports = self.cache.imports.get_or_init(|| {
            let mut imports = FxHashMap::<Name, Vec<u32>>::default();
            let mut seen = FxHashSet::default();
            for (index, import) in self.facts.imports.iter().enumerate() {
                let last = import.alias.as_ref().or(import.path.last());
                if let (Some(last), false) = (last, import.is_star)
                    && self.spend(import.path.len())
                    && seen.insert((self.import_path(index), *last, import.is_static))
                {
                    imports.entry(*last).or_default().push(index as u32);
                }
            }
            imports
        });
        let found = imports.get(&name).map_or(&[][..], |found| found);
        match self.spend(found.len() * 8) {
            true => found,
            false => &[],
        }
    }

    /// Imports that end with `*`, without those that lead to nothing in the project.
    pub(crate) fn stars(&self) -> &'a [Star] {
        let stars = self.cache.stars.get_or_init(|| {
            let mut stars = Vec::new();
            let mut seen = FxHashSet::default();
            for (index, import) in self.facts.imports.iter().enumerate() {
                if !import.is_star || !self.spend(import.path.len()) {
                    continue;
                }
                let path = self.import_path(index);
                if !seen.insert((path.clone(), import.is_static)) {
                    continue;
                }
                let is_package = !import.is_static && self.has_package(&path);
                if is_package || self.class_at_path(&path).is_some() {
                    stars.push(Star {
                        path: path.into(),
                        is_package,
                        is_static: import.is_static,
                    });
                }
            }
            stars
        });
        let _ = self.spend(stars.len());
        stars
    }

    /// The class whose members or classes an import adds.
    pub(crate) fn class_of(&self, star: &Star) -> Option<Meaning> {
        if star.is_package {
            return None;
        }
        let (class, used) = self.class_at_path(&star.path)?;
        (used == star.path.len()).then_some(class)
    }

    pub(crate) fn implicit(&self) -> &'a [Path] {
        self.cache
            .implicit
            .get_or_init(|| match self.facts.language {
                Language::Java => vec![path_of("java.lang")],
                Language::Kotlin => KOTLIN_PACKAGES.iter().map(|path| path_of(path)).collect(),
            })
    }

    pub(crate) fn find_type(&self, place: Place, name: Name) -> Meaning {
        // Class members share a type scope except for their own parameters.
        let mut place = place;
        while let Owner::Member(index) = place.owner
            && place == Place::of(place.owner)
        {
            if let Some(own) = self.member_parameter(index, name) {
                return own;
            }
            let member = &self.facts.members[index.at()];
            // The code of a method whose head cannot be read looks like an initializer.
            if member.kind == MemberKind::Initializer
                && let Owner::Class(class) = member.owner
                && self.facts.classes[class.at()].flags.has(Flags::BROKEN)
                && self.class_parameter(class, name).is_some()
            {
                return Meaning::Open;
            }
            place = Place::of(member.owner);
        }
        let key = (place, name);
        if let Some(found) = self.cache.types.borrow().get(&key) {
            return found.clone();
        }
        // Do not cache an answer that depends on unfinished declarations.
        let misses = self.misses();
        let found = self.find_type_around(place, name, &|_| true);
        let found = found.or_else(|| self.find_type_in_file(name, &|_| true));
        let found = found.unwrap_or_else(|| Meaning::Outside([name].into()));
        if misses == self.misses() {
            self.cache.types.borrow_mut().insert(key, found.clone());
        }
        found
    }

    /// Kotlin may continue into outer scopes if a nearer class is inapplicable here.
    pub(crate) fn find_type_for(
        &self,
        place: Place,
        name: Name,
        is_right: &dyn Fn(&Meaning) -> bool,
    ) -> Meaning {
        let first = self.find_type(place, name);
        if !matches!(first, Meaning::Class(_) | Meaning::Alias(_)) || is_right(&first) {
            return first;
        }
        let found = self.find_type_around(place, name, is_right);
        let found = found.or_else(|| self.find_type_in_file(name, is_right));
        found.unwrap_or(first)
    }

    pub(crate) fn misses(&self) -> u32 {
        match self.world {
            World::Complete(_) => 0,
            World::Partial(build) => build.misses(),
        }
    }

    fn parameter_in(
        &self,
        parameters: &[crate::ast::TypeParameter],
        named: impl FnOnce() -> Option<Key>,
        name: Name,
    ) -> Option<Meaning> {
        if !self.spend(parameters.len() / 4) {
            return Some(Meaning::Open);
        }
        let mut names = parameters.iter().map(|own| own.name.name);
        names.position(|own| own == name)?;
        named().map(Meaning::Parameter)
    }

    fn class_parameter(&self, index: ClassIndex, name: Name) -> Option<Meaning> {
        let key = || {
            let info = self.info(self.keys.classes[index.at()])?;
            let mut own = info.parameters.iter();
            own.find(|own| own.name == name).map(|own| own.key)
        };
        self.parameter_in(&self.facts.classes[index.at()].parameters, key, name)
    }

    fn member_parameter(&self, index: MemberIndex, name: Name) -> Option<Meaning> {
        let key = || {
            let (info, _) = self.member(self.keys.members[index.at()])?;
            let mut own = info.parameters.iter();
            own.find(|own| own.name == name).map(|own| own.key)
        };
        self.parameter_in(&self.facts.members[index.at()].more().parameters, key, name)
    }

    fn find_type_around(
        &self,
        place: Place,
        name: Name,
        is_right: &dyn Fn(&Meaning) -> bool,
    ) -> Option<Meaning> {
        // A malformed class header can hide type parameters.
        let mut is_broken = false;
        if let Some(header) = place.header {
            if let Some(found) = self.class_parameter(header, name) {
                return Some(found);
            }
            let class = &self.facts.classes[header.at()];
            is_broken = class.flags.has(Flags::BROKEN);
            let own = Meaning::Class(self.keys.types[header.at()]);
            let is_local = matches!(class.owner, Owner::Member(_));
            if is_local && class.name.name == name && is_right(&own) {
                return Some(own);
            }
        }
        let find_local = |previous: Option<ClassIndex>| {
            let mut at = previous;
            while let Some(index) = at {
                let class = &self.facts.classes[index.at()];
                let found = Meaning::Class(self.keys.types[index.at()]);
                if class.name.name == name && is_right(&found) {
                    return Some(found);
                }
                if !self.spend(0) {
                    return Some(Meaning::Open);
                }
                at = class.previous;
            }
            None
        };
        if let Some(found) = find_local(place.previous) {
            return Some(found);
        }
        let mut owner = place.owner;
        loop {
            match owner {
                Owner::File => return None,
                Owner::Member(index) => {
                    if let Some(found) = self.member_parameter(index, name) {
                        return Some(found);
                    }
                    owner = self.facts.members[index.at()].owner;
                }
                Owner::Class(index) => {
                    let class = &self.facts.classes[index.at()];
                    if let Some(found) = self.class_parameter(index, name) {
                        return Some(match is_broken {
                            true => Meaning::Open,
                            false => found,
                        });
                    }
                    is_broken |= class.flags.has(Flags::BROKEN);
                    let key = self.keys.types[index.at()];
                    if class.kind != ClassKind::File {
                        if let Some(nested) = self.nested_around(key, name)
                            && is_right(&nested)
                        {
                            return Some(nested);
                        }
                        if self.is_kotlin()
                            && let Some(nested) = self.nested_in_companion(key, name)
                            && is_right(&nested)
                        {
                            return Some(nested);
                        }
                    }
                    let is_local = matches!(class.owner, Owner::Member(_));
                    let own = Meaning::Class(key);
                    if is_local && class.name.name == name && is_right(&own) {
                        return Some(own);
                    }
                    if let Some(found) = find_local(class.previous) {
                        return Some(found);
                    }
                    owner = class.owner;
                }
            }
        }
    }

    /// Kotlin does not inherit nested classes from interfaces for unqualified lookup.
    fn nested_around(&self, class: Key, name: Name) -> Option<Meaning> {
        if !self.is_kotlin() {
            return self.nested_type(class, name);
        }
        self.nested(class, name).or_else(|| {
            let above = self.above(class);
            let classes = self.superclasses(class, above.clone()).skip(1);
            self.inherited(&above, classes, name)
        })
    }

    fn superclasses(&self, class: Key, above: Arc<Above>) -> impl Iterator<Item = Key> {
        let count = above.classes.len();
        let all = (0..count).map(move |index| above.classes[index].0);
        let is_class = |key: Key| {
            let info = self.info(key);
            info.is_some_and(|info| info.kind != ClassKind::Interface)
        };
        all.filter(move |key| *key == class || is_class(*key))
    }

    /// Companion lookup excludes inherited nested types.
    fn nested_in_companion(&self, class: Key, name: Name) -> Option<Meaning> {
        self.nested(self.companion(class)?, name)
    }

    fn imported_type(&self, index: usize) -> Option<Meaning> {
        let import = &self.facts.imports[index];
        let path = self.import_path(index);
        let (name, before) = path.split_last()?;
        match self.class_at_path(&path) {
            Some((found, used)) if used == path.len() => Some(found),
            _ if import.is_static => None,
            None => {
                let functions = self.functions_in(&before.into(), *name);
                functions
                    .is_empty()
                    .then(|| self.elsewhere(&path, self.imports_own(index)))
            }
            Some((Meaning::Open, _)) => Some(Meaning::Open),
            // A trailing component can name a Kotlin object member or an external nested class.
            Some((Meaning::Class(class), used)) if used == before.len() && self.is_kotlin() => {
                let ty = Ty::Class(class, Args::NONE);
                let is_member = !self.members(&ty, *name).found.is_empty();
                (!is_member).then(|| Meaning::Outside(path.into()))
            }
            Some(_) => Some(Meaning::Outside(path.into())),
        }
    }

    fn can_import(&self, found: &Meaning) -> bool {
        match found {
            Meaning::Class(class) => {
                let info = self.info(*class);
                info.is_some_and(|info| self.is_for_here(info.flags, &info.package))
            }
            _ => true,
        }
    }

    fn find_type_in_file(
        &self,
        name: Name,
        is_right: &dyn Fn(&Meaning) -> bool,
    ) -> Option<Meaning> {
        let mut imported = None;
        for index in self.imports_of(name) {
            let found = self.imported_type(*index as usize);
            let Some(found) = found.filter(|found| self.can_import(found)) else {
                continue;
            };
            // Two classes cannot be imported with one name, so what is outside must be a function.
            match (&imported, &found) {
                (None | Some(Meaning::Outside(_)), _) => imported = Some(found),
                (Some(_), Meaning::Outside(_)) => {}
                (Some(other), _) if *other == found => {}
                _ => return Some(Meaning::Open),
            }
        }
        if let Some(found) = imported.filter(is_right) {
            return Some(found);
        }
        let own = self.own().classes.get(&name).map(|own| {
            let own = own.map(|own| Meaning::Class(self.keys.types[own.at()]));
            own.unwrap_or(Meaning::Open)
        });
        if let Some(own) = own.filter(is_right) {
            return Some(own);
        }
        let own = self.own().members.get(&name).into_iter().flatten();
        let mut aliases =
            own.filter(|index| self.facts.members[index.at()].kind == MemberKind::Alias);
        let alias = aliases.next().map(|alias| match aliases.next() {
            None => Meaning::Alias(self.keys.members[alias.at()]),
            Some(_) => Meaning::Open,
        });
        if let Some(alias) = alias.filter(is_right) {
            return Some(alias);
        }
        let own = self.class_and_sight(&self.keys.package, name);
        let own = own.filter(|(found, _)| is_right(found));
        if let Some((found, false)) = own {
            return Some(found);
        }
        let mut far = own.map(|(found, _)| found);
        let mut found = None;
        for star in self.stars() {
            let here = match self.class_of(star) {
                Some(Meaning::Class(class)) => self.nested_behind(class, name),
                Some(Meaning::Open) => Some(Meaning::Open),
                Some(_) => None,
                None => {
                    let here = self.class_and_sight(&star.path, name);
                    here.map(|(here, is_far)| {
                        // A second candidate with uncertain visibility cannot settle the choice.
                        match (far.is_some(), is_far) {
                            (true, false) => Meaning::Open,
                            _ => here,
                        }
                    })
                }
            };
            let here = here.filter(|found| self.can_import(found));
            match (&found, here) {
                (_, None) => {}
                (None, here) => found = here,
                (Some(one), Some(other)) if *one == other => {}
                _ => return Some(Meaning::Open),
            }
        }
        match (far.take(), found) {
            (None, None) => {}
            (Some(_), Some(Meaning::Open)) => return Some(Meaning::Open),
            (Some(found), _) => return Some(found),
            (None, Some(found)) if is_right(&found) => return Some(found),
            (None, Some(_)) => {}
        }
        // Kotlin `Long` takes precedence over `java.lang.Long`.
        if self.is_kotlin()
            && let Some(builtin) = BUILTINS.get(&name)
        {
            return Some(Meaning::Builtin(*builtin));
        }
        let mut implicit = self.implicit().iter();
        implicit
            .find_map(|package| self.class_in(package, name))
            .or_else(|| self.proto_type(name).map(|_| Meaning::Open))
    }

    /// Only an unimported, otherwise unresolved name can stand for a same-package generated type.
    fn proto_type(&self, owner: Name) -> Option<Proto> {
        if !self.imports_of(owner).is_empty() {
            return None;
        }
        let at = PathId::at(&self.keys.package, owner);
        match self.ask(Question::ProtoType(at))? {
            Answer::Proto(Proto::Dsl(_)) if !self.is_kotlin() => None,
            Answer::Proto(ty) => Some(ty),
            _ => None,
        }
    }

    pub(crate) fn proto_value(&self, owner: Name, value: Name) -> bool {
        match self.proto_type(owner) {
            Some(Proto::Enum) => {
                let at = PathId::at(&self.keys.package, owner);
                self.ask(Question::ProtoValue { at, value }).is_some()
            }
            Some(Proto::Dsl(_)) => value == Name::of("Dsl"),
            _ => false,
        }
    }

    /// Keep schema evidence separate from `Ty`: it cannot establish overloads or links.
    pub(crate) fn proto_receiver(
        &self,
        place: Place,
        code: &Code,
        id: Option<TypeId>,
        ty: &Ty,
    ) -> Option<Proto> {
        if !self.is_kotlin() || !ty.is_unknown() {
            return None;
        }
        let TypeRef::Named(parts) = code.types.get(id?.at())? else {
            return None;
        };
        let owner = parts.first()?.name.name;
        let proto = self.proto_type(owner)?;
        match (proto, &**parts) {
            (Proto::Message(_), [_]) => {}
            (Proto::Dsl(_), [_, part]) if part.name.name == Name::of("Dsl") => {}
            _ => return None,
        }
        // An alias or a real class with an unresolved nested name can also yield `Unknown`.
        (parts.iter().all(|part| part.arguments.is_empty())
            && self.find_type(place, owner) == Meaning::Open)
            .then_some(proto)
    }

    pub(crate) fn proto_field(&self, receiver: Option<Proto>, value: Name) -> bool {
        let Some(Proto::Dsl(at)) = receiver else {
            return false;
        };
        self.imports_of(value).is_empty() && self.ask(Question::ProtoValue { at, value }).is_some()
    }

    // Types.

    pub(crate) fn link(&self, meaning: &Meaning) -> Link {
        match meaning {
            Meaning::Class(key) => self.link_to(*key),
            Meaning::Alias(key) => self.link_to_member(*key),
            Meaning::Parameter(key) => Link::Key(*key),
            Meaning::Builtin(_) => Link::Outside,
            Meaning::Outside(path) => match &**path {
                // A missing import can leave a project class unqualified.
                [name] if self.has_gap(*name) || self.places(*name).is_some() => Link::Open,
                _ => Link::Outside,
            },
            Meaning::Open => Link::Open,
        }
    }

    /// Resolve a written type and emit references for its name components.
    pub(crate) fn resolve_type(
        &self,
        place: Place,
        code: &Code,
        id: TypeId,
        emit: &mut Emit<'_>,
    ) -> Ty {
        self.deeper(|| self.resolve_type_inside(place, code, id, emit))
    }

    fn resolve_type_inside(
        &self,
        place: Place,
        code: &Code,
        id: TypeId,
        emit: &mut Emit<'_>,
    ) -> Ty {
        let Some(ty) = code.types.get(id.at()) else {
            return Ty::Unknown;
        };
        let part = |id: TypeId, emit: &mut Emit<'_>| self.resolve_type(place, code, id, emit);
        match ty {
            TypeRef::Unknown | TypeRef::Any => Ty::Unknown,
            TypeRef::Void => Ty::Void,
            TypeRef::Primitive(primitive) => Ty::Primitive(*primitive),
            TypeRef::Named(parts) => {
                let mut args = Vec::new();
                for (index, written) in parts.iter().enumerate() {
                    let resolved = written.arguments.iter().map(|id| part(*id, emit));
                    let resolved = resolved.collect::<Vec<_>>();
                    if index + 1 == parts.len() {
                        args = resolved;
                    }
                }
                let mut wild = Wild::default();
                let written = parts.last().map_or(&[][..], |last| &last.arguments);
                for (index, id) in written.iter().enumerate() {
                    let ty = code.types.get(id.at());
                    let own = Wild {
                        outs: matches!(ty, Some(TypeRef::Out(_))).into(),
                        ins: matches!(ty, Some(TypeRef::In(_))).into(),
                    };
                    wild.add(index, own);
                }
                let args = Args::new(args).unwrap_or_default().with_wild(wild);
                self.named_type(place, code, parts, args, emit)
            }
            // Kotlin takes an array of Java for `Array<T>` and for `Array<out T>`.
            TypeRef::Array(element) => Ty::array_like(part(*element, emit), true),
            TypeRef::Out(ty) | TypeRef::In(ty) | TypeRef::Nullable(ty) => part(*ty, emit),
            TypeRef::Function {
                has_receiver,
                contexts,
                parameters,
                result,
            } => {
                let parts = contexts.iter().chain(parameters).chain([result]);
                let parts = parts.map(|id| part(*id, emit)).collect::<Vec<_>>();
                match (u8::try_from(contexts.len()), Args::new(parts)) {
                    (Ok(contexts), Some(parts)) => Ty::Function {
                        contexts,
                        has_receiver: *has_receiver,
                        parts,
                    },
                    _ => Ty::Unknown,
                }
            }
            TypeRef::All(types) => {
                let types = types.iter().map(|id| part(*id, emit));
                Ty::all(types.collect::<Vec<_>>())
            }
        }
    }

    fn named_type(
        &self,
        place: Place,
        code: &Code,
        parts: &[TypePart],
        args: Args,
        emit: &mut Emit<'_>,
    ) -> Ty {
        let Some(first) = parts.first() else {
            return Ty::Unknown;
        };
        let mut found = match parts.get(1) {
            Some(second) if self.is_kotlin() => {
                let has_second = |found: &Meaning| match found {
                    Meaning::Class(class) => self.nested(*class, second.name.name).is_some(),
                    _ => true,
                };
                self.find_type_for(place, first.name.name, &has_second)
            }
            _ => self.find_type(place, first.name.name),
        };
        let mut used = 1;
        if parts.len() > 1 && matches!(&found, Meaning::Outside(path) if path.len() == 1) {
            let names = parts.iter().map(|part| part.name.name);
            let names = names.collect::<Vec<_>>();
            match self.class_at_path(&names) {
                Some((class, count)) => {
                    let spans = parts[..count].iter().map(|part| part.name.span);
                    let spans = spans.collect::<Vec<_>>();
                    self.emit_classes(&class, &names[..count], &spans, emit);
                    found = class;
                    used = count;
                }
                None => {
                    let packages = &names[..names.len() - 1];
                    let found = self.elsewhere(&names, self.is_own(packages));
                    let links = self.package_links(packages).chain([self.link(&found)]);
                    for (part, link) in parts.iter().zip(links) {
                        emit(part.name.span, link);
                    }
                    return self.type_with(&found, args);
                }
            }
        } else {
            emit(first.name.span, self.link(&found));
        }
        for part in &parts[used..] {
            found = self.inside(&found, part.name.name);
            emit(part.name.span, self.link(&found));
        }
        let args = self.with_any(code, parts, &found, args);
        self.type_with(&found, args)
    }

    /// Apply declared parameter bounds to Java `?` and Kotlin `*` projections.
    fn with_any(&self, code: &Code, parts: &[TypePart], found: &Meaning, args: Args) -> Args {
        let is_any = |id: &TypeId| matches!(code.types.get(id.at()), Some(TypeRef::Any));
        let Some(last) = parts
            .last()
            .filter(|last| last.arguments.iter().any(is_any))
        else {
            return args;
        };
        let some = Ty::Class(self.known.some, Args::NONE);
        let what_of = |index: usize| match found {
            Meaning::Class(class) => {
                let (info, types) = self.header(*class)?;
                if !info.parameters.get(index)?.is_bounded {
                    return Some(some.clone());
                }
                let bound = types?.bounds.get(index)?.replace(&|_| Some(Ty::Unknown));
                (!bound.is_unknown()).then(|| Ty::all([some.clone(), bound]))
            }
            // Bundled aliases impose no additional bounds.
            Meaning::Alias(alias) => {
                let (info, _) = self.member(*alias)?;
                info.is_std.then(|| some.clone())
            }
            _ => None,
        };
        let wild = args.wild();
        let args = args.as_slice().iter().enumerate().map(|(index, arg)| {
            let what = last.arguments.get(index).filter(|id| is_any(id));
            what.and_then(|_| what_of(index))
                .unwrap_or_else(|| arg.clone())
        });
        Args::new(args).unwrap_or_default().with_wild(wild)
    }

    /// The companion of a class from the library of Kotlin, which functions can extend.
    pub(crate) fn foreign_companion(&self, class: Key) -> Option<Path> {
        let info = self.info(class).filter(|info| info.is_std)?;
        let path = [Name::of("?"), info.name, Name::of("Companion")];
        Some(path.into_iter().collect())
    }

    pub(crate) fn inside(&self, found: &Meaning, name: Name) -> Meaning {
        let number = |primitive| Meaning::Class(self.known.numbers.of(primitive));
        let class = match found {
            Meaning::Alias(alias) => match self.expand(*alias, &Args::NONE) {
                Ty::Class(key, _) => &Meaning::Class(key),
                Ty::Outside(path, _) => &Meaning::Outside(path),
                Ty::Primitive(primitive) => &number(primitive),
                _ => return Meaning::Open,
            },
            Meaning::Builtin(Builtin::Primitive(primitive)) if self.is_kotlin() => {
                &number(*primitive)
            }
            found => found,
        };
        match class {
            Meaning::Class(class) => {
                let nested = self.nested_behind(*class, name);
                nested.unwrap_or_else(|| {
                    let is_foreign = |class| class != self.known.object && self.is_std(class);
                    let above = self.above(*class);
                    // An unknown Java nested class may be inherited from a library rather
                    // than generated or incompletely typed project code.
                    let is_inherited = !self.is_kotlin()
                        && (above.is_open
                            || above.classes.iter().any(|(above, _)| is_foreign(*above)));
                    if !is_foreign(*class) && !is_inherited
                        || !self.is_kotlin() && above.is_unknown && self.declares(name)
                    {
                        return Meaning::Open;
                    }
                    let companion = self.foreign_companion(*class);
                    let companion = companion.filter(|path| path.last() == Some(&name));
                    let other = || joined(&[Name::of("?")], name);
                    Meaning::Outside(companion.unwrap_or_else(other))
                })
            }
            Meaning::Outside(path) if path.len() == 1 => {
                Meaning::Outside(joined(&[Name::of("?"), path[0]], name))
            }
            Meaning::Outside(path) => Meaning::Outside(joined(path, name)),
            _ => Meaning::Open,
        }
    }

    /// Emit the class suffix of a qualified path, excluding the package prefix.
    pub(crate) fn emit_classes(
        &self,
        found: &Meaning,
        names: &[Name],
        spans: &[Span],
        emit: &mut Emit<'_>,
    ) {
        let mut at = Some(found.clone());
        let mut left = spans;
        while let (Some(found), [before @ .., span]) = (&at, left) {
            emit(*span, self.link(found));
            left = before;
            at = match found {
                Meaning::Class(key) => {
                    let owner = self.info(*key).and_then(|info| info.owner);
                    owner.map(Meaning::Class)
                }
                _ => None,
            };
        }
        let names = &names[..left.len()];
        if !matches!(found, Meaning::Class(_))
            && let Some((before, used)) = self.class_at_path(names)
            && used == names.len()
        {
            return self.emit_classes(&before, names, left, emit);
        }
        for (span, link) in left.iter().zip(self.package_links(names)) {
            emit(*span, link);
        }
    }

    pub(crate) fn type_with(&self, found: &Meaning, args: Args) -> Ty {
        match found {
            Meaning::Class(key) => match self.number(*key) {
                Some(primitive) => Ty::Primitive(primitive),
                None if *key == self.known.array => Ty::array_of(&args),
                None => Ty::Class(*key, args),
            },
            Meaning::Alias(key) => self.expand(*key, &args),
            Meaning::Parameter(key) => Ty::Parameter(*key),
            Meaning::Builtin(builtin) => match builtin {
                Builtin::Primitive(primitive) => Ty::Primitive(*primitive),
                Builtin::Array => Ty::array_of(&args),
                Builtin::ArrayOf(primitive) => Ty::array(Ty::Primitive(*primitive)),
                Builtin::Unit => Ty::Void,
                Builtin::Nothing => Ty::Nothing,
            },
            Meaning::Outside(path) => Ty::Outside(path.clone(), args),
            Meaning::Open => Ty::Unknown,
        }
    }

    fn expand(&self, alias: Key, args: &Args) -> Ty {
        let Some((info, _)) = self.member(alias) else {
            return Ty::Unknown;
        };
        self.type_of(alias).with(&info.parameters, args)
    }

    /// Resolve declared supertypes and type parameter bounds.
    pub(crate) fn resolve_header(&self, index: ClassIndex, emit: &mut Emit<'_>) -> ClassTypes {
        let class = &self.facts.classes[index.at()];
        let place = Place {
            owner: class.owner,
            previous: class.previous,
            header: Some(index),
        };
        let code = &self.facts.code;
        let bounds = self.resolve_bounds(place, &class.parameters, emit);
        let mut supers = Vec::new();
        for parent in &class.supers {
            supers.push(match self.resolve_type(place, code, parent.ty, emit) {
                ty @ (Ty::Class(..) | Ty::Outside(..)) => ty,
                // `class A : (B) -> C`.
                Ty::Function { .. } => continue,
                _ => Ty::Unknown,
            });
        }
        let key = self.keys.types[index.at()];
        let known = self.known;
        match class.kind {
            ClassKind::Enum => {
                supers.push(Ty::class(known.enumeration, [Ty::Class(key, Args::NONE)]));
            }
            ClassKind::Record => supers.push(Ty::Class(known.record, Args::NONE)),
            ClassKind::Annotation => supers.push(Ty::Class(known.annotation, Args::NONE)),
            ClassKind::Anonymous => {
                if let Owner::Member(member) = class.owner {
                    let member = &self.facts.members[member.at()];
                    if let (Some(constant), Owner::Class(owner)) =
                        (member.more().constant_class, member.owner)
                        && constant == index
                    {
                        let owner = self.keys.types[owner.at()];
                        supers.push(Ty::Class(owner, Args::NONE));
                    }
                }
            }
            _ => {}
        }
        // `java.lang.Enum` does not extend itself.
        supers.retain(|ty| !matches!(ty, Ty::Class(other, _) if *other == key));
        ClassTypes {
            supers: supers.into(),
            bounds,
        }
    }

    fn resolve_bounds(
        &self,
        place: Place,
        parameters: &[crate::ast::TypeParameter],
        emit: &mut Emit<'_>,
    ) -> Box<[Ty]> {
        let code = &self.facts.code;
        let bounds = parameters.iter().map(|parameter| {
            let bounds = parameter.bounds.iter();
            let bounds = bounds.map(|bound| self.resolve_type(place, code, *bound, emit));
            let bounds = bounds.collect::<Vec<_>>();
            match bounds.is_empty() {
                true => Ty::Class(self.known.object, Args::NONE),
                false => Ty::all(bounds),
            }
        });
        bounds.collect()
    }

    /// Recover nullability from syntax after type resolution.
    pub(crate) fn null_of(&self, place: Place, code: &Code, id: TypeId, ty: &Ty) -> Null {
        match code.types.get(id.at()) {
            // Bundled Kotlin signatures only specify nullability when `?` is explicit.
            Some(TypeRef::Nullable(_)) => self.written_null(place, code, id, ty),
            _ if self.keys.is_std && self.is_kotlin() => Null::Unknown,
            _ => self.written_null(place, code, id, ty),
        }
    }

    fn written_null(&self, place: Place, code: &Code, id: TypeId, ty: &Ty) -> Null {
        let is_alias = |name: Name| match self.find_type(place, name) {
            // Bundled aliases such as Kotlin `String` map directly to Java classes.
            Meaning::Alias(key) => self.member(key).is_none_or(|(info, _)| !info.is_std),
            _ => false,
        };
        match code.types.get(id.at()) {
            // Only Java primitives guarantee non-null values here.
            _ if matches!(ty, Ty::Primitive(_)) && !self.is_kotlin() => Null::Never,
            _ if !self.is_kotlin() => Null::Unknown,
            Some(TypeRef::Nullable(_)) => Null::Can,
            Some(TypeRef::Named(parts)) if matches!(ty, Ty::Parameter(_)) => {
                let bounds_of = |name: Name| self.bounds_of(place.owner, name);
                let is_present = |bound: &TypeId| match self.facts.code.types.get(bound.at()) {
                    Some(TypeRef::Named(parts)) => matches!(&**parts,
                        [only] if bounds_of(only.name.name).is_none() && !is_alias(only.name.name)),
                    _ => false,
                };
                match &**parts {
                    [only] => match bounds_of(only.name.name) {
                        Some([]) => Null::Can,
                        Some(bounds) if bounds.iter().any(is_present) => Null::Never,
                        _ => Null::Unknown,
                    },
                    _ => Null::Unknown,
                }
            }
            _ if matches!(ty, Ty::Unknown | Ty::Parameter(_)) => Null::Unknown,
            Some(TypeRef::Named(parts)) => match &**parts {
                [only] if !is_alias(only.name.name) => Null::Never,
                [.., outer, own] if self.is_nested_as(ty, outer.name.name, own.name.name) => {
                    Null::Never
                }
                _ => Null::Unknown,
            },
            _ => Null::Never,
        }
    }

    /// An unbounded type parameter admits nullable types.
    fn bounds_of(&self, owner: Owner, name: Name) -> Option<&[TypeId]> {
        let mut owner = owner;
        loop {
            let (parameters, next) = match owner {
                Owner::File => return None,
                Owner::Class(class) => {
                    let class = &self.facts.classes[class.at()];
                    (&class.parameters, class.owner)
                }
                Owner::Member(member) => {
                    let member = &self.facts.members[member.at()];
                    (&member.more().parameters, member.owner)
                }
            };
            if !self.spend(1 + parameters.len() / 4) {
                return None;
            }
            let mut own = parameters.iter().filter(|own| own.name.name == name);
            if let Some(own) = own.next() {
                return Some(&own.bounds);
            }
            owner = next;
        }
    }

    fn is_nested_as(&self, ty: &Ty, outer: Name, own: Name) -> bool {
        let Ty::Class(class, _) = ty else {
            return false;
        };
        let name = |class: Key| self.info(class).map(|info| (info.name, info.owner));
        name(*class).is_some_and(|(name_, owner)| {
            name_ == own && owner.and_then(name).is_some_and(|(name, _)| name == outer)
        })
    }

    /// Resolve types written in a member signature.
    pub(crate) fn resolve_signature(&self, index: MemberIndex, emit: &mut Emit<'_>) -> Signature {
        let member = &self.facts.members[index.at()];
        let more = member.more();
        let place = Place {
            owner: Owner::Member(index),
            previous: more.previous,
            header: None,
        };
        let code = &self.facts.code;
        let bounds = self.resolve_bounds(place, &more.parameters, emit);
        let mut resolve = |id: TypeId| self.resolve_type(place, code, id, emit);
        let receiver = more.receiver.map(|id| Box::new(resolve(id)));
        let values = member.values.iter();
        let values = values.map(|value| value.ty.map(&mut resolve).unwrap_or_default());
        let values = values.collect::<Box<[_]>>();
        let null_of = |id: Option<TypeId>, ty: &Ty| {
            id.map_or(Null::Unknown, |id| self.null_of(place, code, id, ty))
        };
        let values_null = member.values.iter().zip(&values);
        let values_null = values_null.map(|(value, ty)| null_of(value.ty, ty));
        let values_null = values_null.collect();
        let class = match member.owner {
            Owner::Class(class) => Some(class.at()),
            _ => None,
        };
        let class = class.map(|class| (self.keys.types[class], self.keys.classes[class]));
        let ty = match (member.ty, member.kind, class) {
            (Some(ty), ..) => Some(resolve(ty)),
            (None, MemberKind::EnumConstant, Some((class, _))) => {
                Some(Ty::Class(class, Args::NONE))
            }
            (None, MemberKind::Constructor, Some((class, own))) => {
                Some(Ty::Class(class, self.own_args(own)))
            }
            (None, MemberKind::Method, _) if !member.flags.has(Flags::INFERRED) => Some(Ty::Void),
            _ => None,
        };
        let null = match (member.ty, &ty) {
            (Some(id), Some(ty)) => match (null_of(member.ty, ty), code.types.get(id.at())) {
                // Nullability depends on the substituted type argument.
                (Null::Can, Some(TypeRef::Named(_))) => Null::Unknown,
                (null, _) => null,
            },
            (None, Some(_)) => Null::Never,
            (_, None) => Null::Unknown,
        };
        let receiver_null = match (more.receiver, receiver.as_deref()) {
            (Some(_), Some(_)) if member.flags.has(Flags::FOR_NULL) => Null::Can,
            (Some(id), Some(ty)) => self.written_null(place, code, id, ty),
            _ => Null::Unknown,
        };
        Signature {
            values,
            values_null,
            ty,
            null,
            receiver,
            receiver_null,
            bounds,
        }
    }

    // Relations between types.

    /// Check assignability, accounting for Kotlin primitives and Java boxing.
    /// A depth or work cutoff yields `Maybe`, not evidence against an overload.
    pub(crate) fn is_subtype(&self, one: &Ty, other: &Ty) -> Likely {
        self.is_subtype_at(one, other, 0)
    }

    fn is_subtype_at(&self, one: &Ty, other: &Ty, depth: u32) -> Likely {
        use Likely::{Maybe, No, Yes};
        if depth > 12 || !self.spend(2) {
            return Maybe;
        }
        let next = |one: &Ty, other: &Ty| self.is_subtype_at(one, other, depth + 1);
        let object = self.known.object;
        match (one, other) {
            // The type arguments of a call are not known yet.
            (_, Ty::Parameter(..)) if depth > 0 => Yes,
            (Ty::Unknown, _) | (_, Ty::Unknown) => Maybe,
            (Ty::Nothing, _) => Yes,
            (Ty::Null, Ty::Primitive(_)) => Likely::when(self.is_kotlin()),
            (Ty::Null, _) => Yes,
            (_, Ty::Nothing | Ty::Null) => No,
            (_, Ty::All(parts)) => {
                let parts = parts.as_slice().iter();
                parts.fold(Yes, |answer, part| answer.and(next(one, part)))
            }
            (Ty::All(parts), _) => {
                let parts = parts.as_slice().iter();
                parts.fold(No, |answer, part| answer.or(next(part, other)))
            }
            (_, Ty::Class(class, _)) if *class == object || *class == self.known.some => {
                Likely::when(!matches!(one, Ty::Void) || self.is_kotlin())
            }
            (Ty::Parameter(..), Ty::Parameter(..)) if one == other => Yes,
            // Casts and conditions can say more about a parameter than its bound.
            (Ty::Parameter(..), _) => next(&self.bound(one), other),
            (_, Ty::Parameter(..)) => Maybe,
            (Ty::Void, _) | (_, Ty::Void) => Likely::when(one == other),
            (Ty::Primitive(one), Ty::Primitive(other)) => Likely::when(one == other),
            (Ty::Primitive(primitive), Ty::Class(..)) => {
                next(&Ty::Class(self.box_of(*primitive), Args::NONE), other)
            }
            (Ty::Class(class, _), Ty::Primitive(primitive)) => {
                Likely::when(self.box_of(*primitive) == *class)
            }
            (Ty::Class(class, _), Ty::Class(wanted, wanted_args)) => {
                match self.as_class(one, *wanted) {
                    Some(args) => self.are_args_like(Some(*wanted), &args, wanted_args, depth),
                    None if self.can_extend(&self.above(*class), *wanted) => Maybe,
                    None if self.info(*wanted).is_none_or(|info| info.has_alias) => Maybe,
                    None => No,
                }
            }
            (Ty::Class(..), Ty::Outside(path, _)) if is_foreign_companion(path) => No,
            (Ty::Class(class, _), Ty::Outside(path, _)) => {
                let above = self.above(*class);
                let mut classes = above.classes.iter();
                if above.outside.contains(path) {
                    Yes
                } else if above.is_open
                    || self.is_std(*class)
                    || classes.any(|(class, _)| self.can_be_alias(path, *class))
                {
                    Maybe
                } else {
                    No
                }
            }
            (Ty::Outside(path, _), Ty::Class(..)) if is_foreign_companion(path) => No,
            (Ty::Outside(path, _), Ty::Class(class, _)) => {
                let mut above = Above::default();
                above.add_outside(path.clone());
                match self.can_extend(&above, *class) {
                    true => Maybe,
                    false => No,
                }
            }
            (Ty::Outside(one, args), Ty::Outside(other, wanted)) => match one == other {
                true => self.are_args_like(None, args, wanted, depth),
                false if is_foreign_companion(one) || is_foreign_companion(other) => No,
                false => Maybe,
            },
            (Ty::Array(own), Ty::Array(wanted)) => match (own.get(0), wanted.get(0)) {
                (Some(one), Some(other)) => match (one, other) {
                    (Ty::Primitive(_), Ty::Primitive(_)) => Likely::when(one == other),
                    (Ty::Primitive(_), Ty::Class(..)) | (Ty::Class(..), Ty::Primitive(_)) => No,
                    (Ty::Primitive(_), Ty::Parameter(_)) if !self.is_kotlin() => No,
                    _ if self.is_kotlin() => self.are_args_like(None, own, wanted, depth),
                    _ => next(one, other),
                },
                _ => Maybe,
            },
            (Ty::Function { parts: one, .. }, Ty::Function { parts: other, .. }) => {
                let (one, other) = (one.as_slice(), other.as_slice());
                let mut pairs = one.iter().zip(other);
                let result = pairs.next_back().map_or(Maybe, |(one, other)| match other {
                    // A Java `void` target may discard the function's result.
                    Ty::Void if one.is_unknown() || !self.is_kotlin() => Yes.and(Maybe),
                    Ty::Void => Likely::when(matches!(one, Ty::Void | Ty::Nothing)),
                    _ => next(one, other),
                });
                let takes = pairs.map(|(one, other)| match (one, other) {
                    (_, Ty::Parameter(_)) => Yes,
                    (Ty::Parameter(_), Ty::Nothing) => Yes,
                    (Ty::Parameter(_), _) if !other.is_unknown() => No,
                    _ => next(other, one),
                });
                Likely::when(one.len() == other.len())
                    .and(result)
                    .and(takes.fold(Yes, Likely::and))
            }
            (Ty::Function { .. }, Ty::Outside(..)) | (Ty::Outside(..), Ty::Function { .. }) => {
                Maybe
            }
            (Ty::Function { parts, .. }, Ty::Class(class, wanted))
                if *class == self.known.function =>
            {
                match (parts.as_slice().last(), wanted.get(0)) {
                    (Some(result), Some(wanted)) => next(result, wanted),
                    _ => Yes,
                }
            }
            (Ty::Function { .. }, Ty::Class(..)) if self.is_kotlin() => {
                match self.function_type(other) {
                    Some((values, result)) => next(
                        one,
                        &Ty::function(false, values.into_iter().chain([result])),
                    ),
                    None => No,
                }
            }
            (Ty::Function { parts, .. }, Ty::Class(..)) => match self.function_type(other) {
                Some((values, _)) => Likely::when(values.len() + 1 == parts.len()),
                None => No,
            },
            (Ty::Class(..), Ty::Function { .. }) if self.is_reflected(one) => {
                match self.function_type(one) {
                    Some((values, result)) => next(
                        &Ty::function(false, values.into_iter().chain([result])),
                        other,
                    ),
                    None => Maybe,
                }
            }
            (Ty::Class(class, _), Ty::Function { .. }) => match self.above(*class).is_open {
                true => Maybe,
                false => No,
            },
            _ => No,
        }
    }

    /// Could an unknown supertype complete the inheritance path to `wanted`?
    fn can_extend(&self, above: &Above, wanted: Key) -> bool {
        let known = self.known;
        match self.is_std(wanted) {
            // Final built-in classes cannot be supertypes of an unknown subclass.
            true if wanted == known.text || self.number(wanted).is_some() => false,
            true => above.is_open,
            false => above.is_unknown,
        }
    }

    /// External aliases such as `okio.IOException` may denote a known JVM class.
    fn can_be_alias(&self, path: &[Name], class: Key) -> bool {
        let info = self.info(class);
        info.is_some_and(|info| info.is_std && path.last() == Some(&info.name))
    }

    /// Whether a type stands for `?` or `*`.
    pub(crate) fn is_some(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Class(class, _) => *class == self.known.some,
            Ty::All(parts) => parts.get(0).is_some_and(|first| self.is_some(first)),
            _ => false,
        }
    }

    /// Compare type arguments under declaration-site and use-site variance.
    fn are_args_like(&self, class: Option<Key>, args: &Args, wanted: &Args, depth: u32) -> Likely {
        if args.as_slice().is_empty() || wanted.as_slice().is_empty() {
            return Likely::Yes;
        }
        let parameters = class.and_then(|class| self.info(class));
        let parameters = parameters.map_or(&[][..], |info| &info.parameters);
        let pairs = args.as_slice().iter().zip(wanted.as_slice());
        let mut all = Likely::Yes;
        for (index, (one, other)) in pairs.enumerate() {
            if self.is_some(other) {
                continue;
            }
            let declared = parameters.get(index);
            let wild = wanted.wild().at(index);
            let is_out = wild.outs > 0 || declared.is_some_and(|own| own.is_out);
            let is_in = wild.ins > 0 || declared.is_some_and(|own| own.is_in);
            if one == other && one.is_complete() {
                // `MutableList<A>` does not take a `List<out A>`.
                let own = args.wild().at(index);
                if !is_out && !is_in && own.outs != own.ins {
                    all = Likely::Maybe;
                }
                continue;
            }
            if self.is_some(one) && !matches!(other, Ty::Parameter(_)) {
                all = Likely::Maybe;
                continue;
            }
            let up = self.is_subtype_at(one, other, depth + 1);
            let down = self.is_subtype_at(other, one, depth + 1);
            if up.or(down) == Likely::No {
                return Likely::No;
            }
            let is_free = other.mentions(&|_| true);
            let fits = match (is_out, is_in) {
                (false, true) if is_free => up.or(down),
                (false, true) => down,
                (true, _) => up,
                _ if is_free => up,
                // Invariant arguments must match, but context may refine the value's type.
                _ => Likely::Maybe,
            };
            if fits != Likely::Yes {
                all = Likely::Maybe;
            }
        }
        all
    }

    /// Check for contravariant arguments such as `Comparator<in T>`.
    pub(crate) fn has_in(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Class(class, args) => {
                let parameters = self.info(*class).map_or(&[][..], |info| &info.parameters);
                let mut parts = args.as_slice().iter().enumerate();
                parts.any(|(index, part)| {
                    args.wild().at(index).ins > 0
                        || parameters.get(index).is_some_and(|own| own.is_in)
                        || self.has_in(part)
                })
            }
            Ty::Array(parts) | Ty::Outside(_, parts) => {
                parts.as_slice().iter().any(|part| self.has_in(part))
            }
            Ty::Function { parts, .. } => parts.as_slice().len() > 1,
            _ => false,
        }
    }

    /// Parameter and result types for a callable or functional interface.
    pub(crate) fn function_type(&self, ty: &Ty) -> Option<(Vec<Ty>, Ty)> {
        match ty {
            Ty::Function { parts, .. } => {
                let (result, values) = parts.as_slice().split_last()?;
                Some((values.to_vec(), result.clone()))
            }
            Ty::Class(class, args) => {
                if self.is_kotlin() {
                    let info = self.info(*class)?;
                    if self.is_reflected(ty) {
                        // Unbound property references take the receiver as an argument.
                        let is_one_of = |names: [&str; 2]| names.map(Name::of).contains(&info.name);
                        let is_with_object = is_one_of(["KProperty1", "KMutableProperty1"]);
                        let is_alone = is_one_of(["KProperty0", "KMutableProperty0"]);
                        return match args.as_slice() {
                            // An `out` projection leaves the exact receiver type unknown.
                            [_, result] if is_with_object && args.wild().at(0).outs > 0 => {
                                Some((vec![Ty::Unknown], result.clone()))
                            }
                            [on, result] if is_with_object => {
                                Some((vec![on.clone()], result.clone()))
                            }
                            [result] if is_alone => Some((Vec::new(), result.clone())),
                            _ => None,
                        };
                    }
                    let is_fun = info.language == Language::Java || info.flags.has(Flags::FUN);
                    // Kotlin's own `Iterable` and `Comparable` do not support SAM conversion.
                    if !is_fun || [self.known.iterable, self.known.comparable].contains(class) {
                        return None;
                    }
                }
                let Some(Answer::Found(found)) = self.ask(Question::Function(*class)) else {
                    return None;
                };
                let method = self.candidate(found.first()?, *class, args)?;
                let types = method.types?;
                let with = |ty: &Ty| ty.with(method.parameters, &method.args);
                let result = match &types.ty {
                    Some(ty) => with(ty),
                    // An abstract Kotlin method with no return annotation returns `Unit`.
                    None if method.info.language == Language::Kotlin => Ty::Void,
                    None => Ty::Unknown,
                };
                Some((types.values.iter().map(with).collect(), result))
            }
            _ => None,
        }
    }

    /// Reflection types for function and property references.
    pub(crate) fn is_reflected(&self, ty: &Ty) -> bool {
        let info = match ty {
            Ty::Class(class, _) => self.info(*class),
            _ => None,
        };
        info.is_some_and(|info| {
            info.is_std && info.package == *REFLECT && REFLECTED.contains(&info.name)
        })
    }

    /// Every component must be known and external to the project.
    pub(crate) fn is_foreign(&self, ty: &Ty) -> bool {
        let are_foreign = |parts: &Args| {
            let mut parts = parts.as_slice().iter();
            self.deeper(|| parts.all(|part| self.is_foreign(part)))
        };
        match ty {
            Ty::Primitive(_) | Ty::Null | Ty::Void | Ty::Nothing => true,
            Ty::Class(class, args) => self.is_std(*class) && are_foreign(args),
            Ty::Outside(path, args) => path.len() > 1 && are_foreign(args),
            Ty::Array(parts) | Ty::Function { parts, .. } => are_foreign(parts),
            Ty::Unknown | Ty::Parameter(_) | Ty::All(_) => false,
        }
    }

    // Members.

    fn candidate(&self, found: &Found, class: Key, args: &Args) -> Option<Candidate<'p>> {
        let (info, types) = self.member(found.member)?;
        let own = |class: Key| self.info(class).map_or(&[][..], |info| &info.parameters);
        Some(Candidate {
            key: found.member,
            info,
            types,
            args: found.args.with(own(class), args),
            parameters: own(found.class),
            is_doubtful: found.is_doubtful,
            is_far: false,
            is_veiled: false,
        })
    }

    /// Candidate without a receiver, such as a top-level function.
    pub(crate) fn plain(&self, key: Key) -> Option<Candidate<'p>> {
        let (info, types) = self.member(key)?;
        Some(Candidate {
            key,
            info,
            types,
            parameters: &[],
            args: Args::NONE,
            is_doubtful: false,
            is_far: false,
            is_veiled: false,
        })
    }

    /// Direct declarations with the receiver's type arguments applied.
    pub(crate) fn own_members(&self, class: Key, args: &Args, name: Name) -> Candidates<'p> {
        let own = |class: Key| match self.ask(Question::Own { class, name }) {
            Some(Answer::Keys(keys)) => Some(keys.to_vec()),
            Some(_) => None,
            None => Some(Vec::new()),
        };
        let unknown = || Candidates {
            is_open: true,
            is_cut: true,
            ..Candidates::default()
        };
        let (Some(info), Some(mut keys)) = (self.info(class), own(class)) else {
            return unknown();
        };
        if info.flags.has(Flags::BROKEN) || !self.spend(keys.len() * 8) {
            return unknown();
        }
        let is_open = keys.contains(&class);
        let is_expected = info.flags.has(Flags::EXPECT);
        // An unreadable platform file can hide members of the `actual` class.
        let from = self.keys.set;
        if is_expected && let Some(Answer::Yes) = self.ask(Question::Actuals { from, key: class }) {
            return unknown();
        }
        let actuals = if is_expected {
            self.actuals(class)
        } else {
            Arc::default()
        };
        for actual in actuals.iter() {
            let is_new = |key: &Key| {
                let member = self.member(*key);
                keys.is_empty() || member.is_some_and(|(info, _)| !info.flags.has(Flags::ACTUAL))
            };
            if self.flags_of(*actual).has(Flags::BROKEN) {
                return unknown();
            }
            let Some(more) = own(*actual) else {
                return unknown();
            };
            let more = more.into_iter().filter(is_new).collect::<Vec<_>>();
            keys.extend(more);
        }
        let parameters = &*info.parameters;
        let all = keys.into_iter().filter_map(|key| {
            Some(Candidate {
                parameters,
                args: args.clone(),
                ..self.plain(key)?
            })
        });
        Candidates {
            found: all.filter(|found| self.is_visible(found.info)).collect(),
            is_open,
            is_unknown: is_open,
            ..Candidates::default()
        }
    }

    /// Java record components expose implicit accessor methods.
    fn is_visible(&self, member: &MemberInfo) -> bool {
        let is_private = member.flags.has(Flags::PRIVATE) && !member.is_component();
        (!is_private || member.file == self.file && self.is_near(member))
            && self.is_for_here(member.flags, &member.package)
    }

    /// A class without explicit constructors can have an implicit no-argument constructor.
    pub(crate) fn has_constructor(&self, class: Key) -> bool {
        let name = Name::of(CONSTRUCTOR);
        self.ask(Question::Own { class, name }).is_some()
    }

    pub(crate) fn constructors(&self, class: Key, args: &Args) -> Candidates<'p> {
        let mut all = self.own_members(class, args, Name::of(CONSTRUCTOR));
        all.found.retain(|found| {
            !found.info.flags.has(Flags::PROTECTED)
                || self.is_in_package(found.info)
                || found.info.file == self.file && self.is_near(found.info)
        });
        all
    }

    /// Java allows package peers to access protected members.
    fn is_in_package(&self, member: &MemberInfo) -> bool {
        (!self.is_kotlin() || member.language == Language::Java)
            && member.package == self.keys.package
    }

    /// Protected instance access requires an enclosing subclass and a compatible receiver.
    fn is_protected_here(&self, member: &MemberInfo, class: Key, on: Reach) -> Likely {
        if on == Reach::Class || self.is_in_package(member) {
            return Likely::Yes;
        }
        let Some(mut owner) = member.owner else {
            return Likely::Yes;
        };
        let mut is_static = member.flags.has(Flags::STATIC);
        let around = self.info(owner).and_then(|info| info.owner);
        if let Some(around) = around
            && self.companion(around) == Some(owner)
        {
            owner = around;
            is_static = true;
        }
        let mut here = self.here.get();
        if here == Owner::File {
            // An import does not say where it is used.
            return Likely::Yes;
        }
        let is_above = |class: Key, wanted: Key| {
            let above = self.above(class);
            let mut classes = above.classes.iter();
            match classes.any(|(class, _)| *class == wanted) {
                true => Likely::Yes,
                false if above.is_unknown => Likely::Maybe,
                false => Likely::No,
            }
        };
        let mut found = Likely::No;
        while self.spend(MAX_ABOVE / 8) {
            here = match here {
                Owner::File => return found,
                Owner::Member(index) => self.facts.members[index.at()].owner,
                Owner::Class(index) => {
                    let own = self.keys.types[index.at()];
                    let mut is_usable = is_above(own, owner);
                    if !is_static && on == Reach::Object && is_usable != Likely::No {
                        is_usable = is_usable.min(is_above(class, own));
                    }
                    if is_usable == Likely::Yes {
                        return Likely::Yes;
                    }
                    found = found.max(is_usable);
                    self.facts.classes[index.at()].owner
                }
            };
        }
        Likely::Maybe
    }

    /// Java shares private access within a top-level class. Kotlin restricts access to
    /// the declaring class but allows the enclosing class to access companion members.
    fn is_near(&self, member: &MemberInfo) -> bool {
        let Some(owner) = member.owner else {
            return true;
        };
        let info = self.info(owner);
        let around = info.and_then(|info| info.owner);
        let is_companion = around
            .and_then(|around| self.companion(around))
            .is_some_and(|companion| companion == owner);
        let mut wanted = match is_companion {
            true => around.unwrap_or(owner),
            false => owner,
        };
        if !self.is_kotlin() {
            while let Some(around) = self.info(wanted).and_then(|info| info.owner) {
                if !self.spend(0) {
                    return false;
                }
                wanted = around;
            }
        }
        let mut here = self.here.get();
        if here == Owner::File {
            // An import does not say where it is used.
            return true;
        }
        loop {
            here = match here {
                Owner::File => break,
                Owner::Member(index) => self.facts.members[index.at()].owner,
                Owner::Class(index) => {
                    let (class, ty) = (self.keys.classes[index.at()], self.keys.types[index.at()]);
                    if [class, ty].contains(&wanted) {
                        return true;
                    }
                    self.facts.classes[index.at()].owner
                }
            };
            if !self.spend(0) {
                return false;
            }
        }
        // Java allows the enclosing code to access a local class's private members.
        !self.is_kotlin() && self.spend(self.keys.classes.len() / 4) && {
            let mut classes = self.keys.classes.iter().zip(&self.facts.classes);
            classes.any(|(key, class)| *key == wanted && matches!(class.owner, Owner::Member(_)))
        }
    }

    /// All members of a type with a name, from the class itself upwards.
    pub(crate) fn members(&self, ty: &Ty, name: Name) -> Candidates<'p> {
        self.members_on(ty, name, Reach::Object)
    }

    /// Preserve the class qualifier for static lookup: Kotlin resolves `Integer.MAX_VALUE`
    /// on `Integer` even though its instances are treated as `Int`.
    pub(crate) fn members_of(&self, class: Key, name: Name) -> Candidates<'p> {
        let mut out = Candidates::default();
        if self.spend(8) {
            self.add_class_members(class, &self.own_args(class), name, Reach::Object, &mut out);
            self.leave_to_library(&[class], 0, &mut out);
        }
        out
    }

    pub(crate) fn members_on(&self, ty: &Ty, name: Name, on: Reach) -> Candidates<'p> {
        let mut out = Candidates::default();
        if !self.spend(24) {
            return out;
        }
        // Kotlin prefers the most specific member of an intersection type.
        let is_cast = self.is_kotlin() && on == Reach::Object && matches!(ty, Ty::All(_));
        let mut classes = SmallVec::<[Key; 1]>::new();
        for ty in self.flat(ty).iter() {
            // Kotlin has one class for `int` and `Integer`.
            let ty = match self.unboxed(ty) {
                Some(primitive) if self.is_kotlin() => &Ty::Primitive(primitive),
                _ => ty,
            };
            match ty {
                Ty::Class(class, args) => {
                    let first = out.found.len();
                    self.add_class_members(*class, args, name, on, &mut out);
                    match is_cast {
                        true => self.leave_to_library(&[*class], first, &mut out),
                        false => classes.push(*class),
                    }
                }
                Ty::Primitive(primitive) if self.is_kotlin() => {
                    let class = self.known.numbers.of(*primitive);
                    self.add_class_members(class, &Args::NONE, name, on, &mut out);
                }
                Ty::Array(element) if self.is_kotlin() => {
                    self.add_class_members(self.known.array, element, name, on, &mut out);
                }
                Ty::Function { .. } | Ty::Void | Ty::Nothing | Ty::Array(_) | Ty::Primitive(_) => {}
                // A class of a library has no members that the project declares.
                Ty::Outside(path, _) if path.len() > 1 => {}
                _ => out.is_open = true,
            }
        }
        if on != Reach::Class {
            self.leave_to_library(&classes, 0, &mut out);
        }
        out
    }

    fn add_class_members(
        &self,
        class: Key,
        args: &Args,
        name: Name,
        on: Reach,
        out: &mut Candidates<'p>,
    ) {
        let above = self.above(class);
        out.is_open |= above.is_open || above.has_more;
        out.is_unknown |= above.is_unknown;
        if above.is_cut || out.is_cut {
            return out.cut();
        }
        let question = Question::Find {
            class,
            name,
            language: self.facts.language,
        };
        let found = match self.ask(question) {
            Some(Answer::Found(found)) => found,
            Some(_) => return out.cut(),
            None if above.aliased.is_empty() => return,
            None => Arc::default(),
        };
        let found = self.with_aliased(&above, name, found);
        let all = &*found;
        // Platform additions to an `expect` class can shadow inherited members.
        let sure = match above.certain {
            Some(certain) if above.is_expected => above.classes.get(..certain as usize),
            _ => None,
        };
        let others = found.len() + out.found.len() + sure.map_or(0, <[_]>::len);
        if !self.spend(found.len() * (8 + others / 4)) {
            return;
        }
        let mut value = None;
        let mut unusable = Vec::new();
        let mut lost = Vec::<Candidate<'p>>::new();
        let is_protected = |found: &Found| {
            let member = self.member(found.member);
            member.is_some_and(|(info, _)| info.flags.has(Flags::PROTECTED))
        };
        let has_protected = found.iter().any(is_protected);
        let mut may_be_in = None;
        for (index, found) in found.iter().enumerate() {
            let above = match has_protected {
                true => &all[index + 1..],
                false => &[],
            };
            if out.found.iter().any(|other| other.key == found.member) {
                continue;
            }
            match self.is_here(found.class) {
                Likely::Yes => {}
                Likely::No => continue,
                Likely::Maybe => {
                    may_be_in = may_be_in.or(Some(found.class));
                    out.is_open = true;
                    out.is_unknown = true;
                    continue;
                }
            }
            // A generated member can hide inherited declarations.
            if found.member == found.class {
                may_be_in = may_be_in.or(Some(found.class));
                out.is_open = true;
                out.is_unknown = true;
                continue;
            }
            let is_library = || self.info(found.class).is_some_and(|info| info.is_std);
            if may_be_in.is_some_and(|class| class != found.class) && !is_library() {
                continue;
            }
            // `Any` has less than `Object`.
            if self.is_kotlin() && found.class == self.known.object && !IN_ANY.contains(&name) {
                continue;
            }
            let is_text = self.is_kotlin() && found.class == self.known.text;
            let is_java_only = |(info, _): (&MemberInfo, _)| {
                !IN_TEXT.contains(&name) && !info.flags.has(Flags::STATIC)
            };
            if is_text && self.member(found.member).is_some_and(is_java_only) {
                continue;
            }
            let is_own = found.class == class;
            let is_interface = !is_own
                && self
                    .info(found.class)
                    .is_some_and(|info| info.kind == ClassKind::Interface);
            let Some(mut candidate) = self.candidate(found, class, args) else {
                continue;
            };
            let is_sure = |sure: &[(Key, Args)]| sure.iter().any(|(own, _)| *own == found.class);
            candidate.is_doubtful |= !candidate.info.is_std && !sure.is_none_or(is_sure);
            candidate.is_veiled = candidate.info.is_std && out.is_unknown;
            // Private members are not inherited.
            let is_from = |class: Key| {
                let flags = self.flags_of(found.class);
                found.class == class || self.expected(found.class, flags) == Some(class)
            };
            let is_private = candidate.info.flags.has(Flags::PRIVATE)
                && !candidate.info.is_component()
                && !is_from(class);
            // Static interface methods are not inherited.
            let is_static = is_interface
                && candidate.info.kind == MemberKind::Method
                && candidate.info.flags.has(Flags::STATIC);
            // Kotlin instance access checks package visibility at the use site.
            let is_far = found.is_far && !(self.is_kotlin() && on != Reach::Class);
            let is_there = !is_private && !is_static && !is_far;
            let is_usable = match is_there && self.is_visible(candidate.info) {
                true => match self.is_protected(&candidate, above, class, args) {
                    Likely::No => Likely::Yes,
                    likely => {
                        let least = match likely {
                            Likely::Yes => Likely::No,
                            _ => Likely::Maybe,
                        };
                        self.is_protected_here(candidate.info, class, on).or(least)
                    }
                },
                false => Likely::No,
            };
            let is_plain = candidate.types.is_none_or(|types| types.receiver.is_none());
            let is_value = matches!(
                candidate.info.kind,
                MemberKind::Field | MemberKind::Property | MemberKind::EnumConstant
            );
            let is_value = is_value && is_plain && candidate.info.name == name;
            let is_hidden = match is_value {
                true => self.is_hidden(&unusable, found.class),
                false => Likely::No,
            };
            if is_usable == Likely::No {
                if candidate.info.kind != MemberKind::Field {
                    lost.extend(is_there.then_some(candidate));
                } else if !self.is_kotlin() {
                    unusable.push(found.class);
                }
                continue;
            }
            // Inaccessible overrides still hide base members. Fields do not override.
            let is_field = candidate.info.kind == MemberKind::Field;
            let below = lost.iter().filter(|_| !is_field);
            let is_lost = below.fold(Likely::No, |is_lost, below| {
                is_lost.or(self.is_same_method(below, &candidate))
            });
            out.is_open |= [is_usable, is_hidden, is_lost].contains(&Likely::Maybe);
            if is_hidden == Likely::Yes || is_lost != Likely::No {
                continue;
            }
            // Duplicate value declarations make lookup ambiguous.
            if is_value {
                if value == Some(found.class) {
                    return out.cut();
                }
                value = Some(found.class);
            }
            out.found.push(candidate);
        }
    }

    /// Library descriptions may omit interface implementations. A superclass implementation
    /// takes precedence over a project interface redeclaration.
    fn leave_to_library(&self, types: &[Key], first: usize, out: &mut Candidates<'p>) {
        let own = out.found.iter().skip(first).filter(|found| {
            let owner = found.info.owner.and_then(|owner| self.info(owner));
            owner.is_some_and(|owner| !owner.is_std && owner.kind == ClassKind::Interface)
        });
        let own = own.collect::<Vec<_>>();
        if own.is_empty() {
            return;
        }
        let mut is_delegated = false;
        let mut classes = Vec::<(Key, Arc<Above>)>::new();
        for class in types {
            let above = self.above(*class);
            if !self.spend(above.classes.len()) {
                return out.cut();
            }
            for (class, _) in &above.classes {
                let Some(info) = self.info(*class) else {
                    continue;
                };
                // Interface delegation can synthesize implementations.
                is_delegated |= info.flags.has(Flags::DELEGATED);
                if info.is_std && info.kind != ClassKind::Interface && *class != self.known.object {
                    classes.push((*class, self.above(*class)));
                }
            }
        }
        if classes.is_empty() {
            return;
        }
        let theirs = out.found.iter().filter(|found| found.info.is_std);
        let theirs = theirs.collect::<Vec<_>>();
        let steps = classes.iter().map(|(_, above)| above.classes.len());
        if !self.spend(steps.sum::<usize>() * (own.len() * theirs.len() + 1)) {
            return out.cut();
        }
        let above_theirs = classes.iter().flat_map(|(_, above)| &above.classes);
        let above_theirs = above_theirs.map(|(class, _)| *class);
        let above_theirs = above_theirs.filter(|class| *class != self.known.object);
        let above_theirs = above_theirs.collect::<FxHashSet<_>>();
        let is_abstract = |class: Key| self.flags_of(class).has(Flags::ABSTRACT);
        let is_whole = matches!(types, [only] if !is_abstract(*only));
        let all_own = &own;
        let meant = own.iter().map(|own| {
            let mut all = Likely::No;
            // A concrete class must implement all inherited abstract methods.
            let is_missing = own.info.flags.has(Flags::ABSTRACT) && is_whole;
            for their in &theirs {
                let has_it = classes.iter().filter(|(_, above)| {
                    let mut classes = above.classes.iter();
                    classes.any(|(class, _)| Some(*class) == their.info.owner)
                });
                let mut has_it = has_it.map(|(class, _)| *class).peekable();
                if has_it.peek().is_none() {
                    continue;
                }
                let is_sure = their.info.flags.has(Flags::ABSTRACT)
                    && (is_missing || has_it.any(|class| !is_abstract(class)));
                all = all.or(match self.is_same_method(own, their) {
                    Likely::Yes if is_sure && !is_delegated => Likely::Yes,
                    Likely::No => Likely::No,
                    _ => Likely::Maybe,
                });
            }
            // Kotlin may rename Java members, as with `size`. An explicit override with
            // no project target can refer to one of those library members.
            let is_first = |found: &Candidate<'p>| !found.info.flags.has(Flags::OVERRIDE);
            let is_kotlin = own.info.language == Language::Kotlin;
            if all == Likely::No && is_kotlin && !is_first(own) {
                let above = own.info.owner.map(|owner| self.above(owner));
                let mut above = above.iter().flat_map(|above| &above.classes);
                let is_same = |other: &&Candidate<'p>| {
                    is_first(other) && self.is_same_method(own, other) != Likely::No
                };
                if above.any(|(class, _)| self.spend(0) && above_theirs.contains(class))
                    && !all_own.iter().any(is_same)
                {
                    all = Likely::when(is_missing && !is_delegated).or(Likely::Maybe);
                }
            }
            (own.key, all)
        });
        let meant = meant.collect::<Vec<_>>();
        out.found.retain_mut(|found| {
            let meant = meant.iter().find(|(key, _)| *key == found.key);
            let meant = meant.map_or(Likely::No, |(_, meant)| *meant);
            found.is_doubtful |= meant == Likely::Maybe;
            meant != Likely::Yes
        });
    }

    /// Include members introduced by visible `actual typealias` targets.
    fn with_aliased(&self, above: &Above, name: Name, found: Arc<[Found]>) -> Arc<[Found]> {
        let mut all = Vec::new();
        for (_, ty) in &above.aliased {
            let Ty::Class(class, _) = ty else {
                continue;
            };
            // The hierarchy already excludes alias targets on other platforms.
            let Some((_, args)) = above.classes.iter().find(|(other, _)| other == class) else {
                continue;
            };
            let question = Question::Find {
                class: *class,
                name,
                language: self.facts.language,
            };
            let parameters = self.info(*class).map_or(&[][..], |info| &info.parameters);
            if let Some(Answer::Found(more)) = self.ask(question)
                && self.spend(more.len() * 4)
            {
                all.extend(more.iter().map(|found| Found {
                    args: found.args.with(parameters, args),
                    ..found.clone()
                }));
            }
        }
        match all.is_empty() {
            true => found,
            false => found.iter().cloned().chain(all).collect(),
        }
    }

    /// A Kotlin override without explicit visibility can inherit `protected`.
    fn is_protected(
        &self,
        own: &Candidate<'p>,
        above: &[Found],
        class: Key,
        args: &Args,
    ) -> Likely {
        if own.info.flags.has(Flags::PROTECTED) {
            return Likely::Yes;
        }
        let is_like_above = |info: &MemberInfo| {
            let is_kotlin = info.language == Language::Kotlin;
            is_kotlin && info.flags.has(Flags::OVERRIDE) && !info.flags.has(Flags::PUBLIC)
        };
        if !is_like_above(own.info) || !self.spend(above.len() * 4) {
            return Likely::No;
        }
        let mut most = Likely::Yes;
        for found in above {
            let Some(other) = self.candidate(found, class, args) else {
                continue;
            };
            let is_same = self.is_same_method(own, &other);
            if is_same == Likely::No {
                continue;
            }
            most = most.and(is_same);
            if other.info.flags.has(Flags::PROTECTED) {
                return most;
            }
            if !is_like_above(other.info) {
                return Likely::No;
            }
        }
        Likely::No
    }

    /// Platform visibility of an `actual` class. Other classes pass this check.
    pub(crate) fn is_here(&self, class: Key) -> Likely {
        let flags = self.flags_of(class);
        let Some(expected) = self.expected(class, flags) else {
            return Likely::Yes;
        };
        if self.info(class).is_some_and(|info| info.file == self.file) {
            return Likely::Yes;
        }
        let from = self.keys.set;
        let key = expected;
        match self.ask(Question::Actuals { from, key }) {
            Some(Answer::Keys(keys)) => Likely::when(keys.contains(&class)),
            Some(_) => Likely::Maybe,
            None => Likely::No,
        }
    }

    /// Overridden project methods and properties.
    pub(crate) fn overridden(&self, class: Key, member: Key) -> Vec<Key> {
        let mut all = self.same_above(class, member);
        all.retain(|key| self.member(*key).is_some_and(|(info, _)| !info.is_std));
        all
    }

    /// Include overridden library members as well as project members.
    pub(crate) fn same_above(&self, class: Key, member: Key) -> Vec<Key> {
        let Some(own) = self.plain(member) else {
            return Vec::new();
        };
        let can_override = |info: &MemberInfo| {
            matches!(info.kind, MemberKind::Method | MemberKind::Property) || info.is_component()
        };
        let is_hidden = |info: &MemberInfo| {
            info.flags.has(Flags::STATIC) || info.flags.has(Flags::PRIVATE) && !info.is_component()
        };
        let is_unsaid =
            own.info.language == Language::Kotlin && !own.info.flags.has(Flags::OVERRIDE);
        if own.info.is_top || !can_override(own.info) || is_hidden(own.info) || is_unsaid {
            return Vec::new();
        }
        let ty = Ty::Class(class, self.own_args(class));
        let all = self.members_on(&ty, own.info.name, Reach::Class);
        let mut certain = Vec::new();
        let mut possible = Vec::<&Candidate<'p>>::new();
        for other in &all.found {
            if other.info.owner == Some(class) || !can_override(other.info) || is_hidden(other.info)
            {
                continue;
            }
            match self.is_same_method(&own, other) {
                Likely::Yes => certain.push(other),
                Likely::Maybe => possible.push(other),
                Likely::No => {}
            }
        }
        // An explicit override can identify a sole possible target and its override chain.
        if certain.is_empty()
            && !all.is_open
            && own.info.flags.has(Flags::OVERRIDE)
            && let [first, others @ ..] = &*possible
        {
            let above = match (others, first.info.owner) {
                ([_, ..], Some(owner)) => self.deeper(|| self.same_above(owner, first.key)),
                _ => Vec::new(),
            };
            if others.iter().all(|other| above.contains(&other.key)) {
                certain = possible;
            }
        }
        certain.iter().map(|other| other.key).collect()
    }

    /// Compare method signatures across a class hierarchy.
    pub(crate) fn is_same_method(&self, one: &Candidate<'p>, other: &Candidate<'p>) -> Likely {
        if one.info.owner == other.info.owner {
            return Likely::No;
        }
        let is_value = |found: &Candidate<'p>| found.info.kind != MemberKind::Method;
        match (is_value(one), is_value(other)) {
            (false, false) | (true, true) => {}
            (true, false) => return Self::is_accessor(one.info, other.info),
            (false, true) => return Self::is_accessor(other.info, one.info),
        }
        if one.info.values.len() != other.info.values.len() {
            return Likely::No;
        }
        let (Some(one_types), Some(other_types)) = (one.types, other.types) else {
            return Likely::Maybe;
        };
        if one_types.receiver.is_some() != other_types.receiver.is_some()
            || !self.spend(one_types.values.len() * 2)
        {
            return Likely::No;
        }
        let receivers = one_types.receiver.as_deref().into_iter();
        let receivers = receivers.zip(other_types.receiver.as_deref());
        let values = one_types.values.iter().zip(&other_types.values);
        // Java writes the type of the array, and Kotlin that of an element.
        let whole = |found: &Candidate<'p>, ty: &Ty, index: Option<usize>| {
            let ty = ty.with(found.parameters, &found.args);
            let value = index.and_then(|index| found.info.values.get(index));
            let is_vararg = value.is_some_and(|value| value.is_vararg);
            match is_vararg && found.info.language == Language::Kotlin {
                true => Ty::array_like(ty, false),
                false => ty,
            }
        };
        let values = values
            .enumerate()
            .map(|(index, types)| (Some(index), types));
        let mut all = Likely::Yes;
        for (index, (own, theirs)) in receivers.map(|types| (None, types)).chain(values) {
            let own = whole(one, own, index);
            let theirs = whole(other, theirs, index);
            all = all.and(self.is_same_type((one.info, &own), (other.info, &theirs)));
        }
        all
    }

    /// Match a property to an inherited accessor across languages.
    fn is_accessor(value: &MemberInfo, method: &MemberInfo) -> Likely {
        Likely::when(match value.is_component() {
            true => method.values.is_empty(),
            // Only a class in Java has methods in the place of a property.
            false => {
                method.language == Language::Java
                    && method.values.len() < 2
                    && value.is_known_as(method.name)
            }
        })
    }

    /// Parameter type equality after generic argument erasure.
    fn is_same_type(&self, one: (&MemberInfo, &Ty), other: (&MemberInfo, &Ty)) -> Likely {
        let has_kotlin = one.0.language != other.0.language || self.is_kotlin();
        match (one.1, other.1) {
            (Ty::Unknown, _) | (_, Ty::Unknown) => Likely::Maybe,
            (Ty::Class(own, _), Ty::Class(theirs, _)) => Likely::when(own == theirs),
            (Ty::Primitive(own), Ty::Primitive(theirs)) => Likely::when(own == theirs),
            (Ty::Primitive(_), boxed @ Ty::Class(..))
            | (boxed @ Ty::Class(..), Ty::Primitive(_))
                if has_kotlin =>
            {
                Likely::when(self.unboxed(boxed).is_some()).and(Likely::Maybe)
            }
            (Ty::Parameter(own), Ty::Parameter(theirs)) => {
                let place = |info: &MemberInfo, key: &Key| {
                    info.parameters.iter().position(|own| own.key == *key)
                };
                let places = place(one.0, own).zip(place(other.0, theirs));
                if let (Ty::Class(one, _), Ty::Class(other, _), true) =
                    (self.bound(one.1), self.bound(other.1), places.is_some())
                    && one != other
                {
                    return Likely::No;
                }
                match own == theirs || places.is_some_and(|(one, other)| one == other) {
                    true => Likely::Yes,
                    false => Likely::Maybe,
                }
            }
            (Ty::Parameter(_), _) | (_, Ty::Parameter(_)) => Likely::Maybe,
            (Ty::Array(own), Ty::Array(theirs)) => match (own.get(0), theirs.get(0)) {
                (Some(own), Some(theirs)) => self.is_same_type((one.0, own), (other.0, theirs)),
                _ => Likely::Maybe,
            },
            (Ty::Outside(own, _), Ty::Outside(theirs, _)) => {
                if own == theirs {
                    Likely::Yes
                } else if own.last() == theirs.last() && own.len().min(theirs.len()) == 1 {
                    Likely::Maybe
                } else {
                    Likely::No
                }
            }
            (Ty::Function { parts: own, .. }, Ty::Function { parts: theirs, .. }) => {
                Likely::when(own.len() == theirs.len())
            }
            (Ty::Class(class, _), Ty::Outside(path, _))
            | (Ty::Outside(path, _), Ty::Class(class, _))
                if self.can_be_alias(path, *class) =>
            {
                Likely::Maybe
            }
            (Ty::Function { .. }, Ty::Class(..) | Ty::Outside(..))
            | (Ty::Class(..) | Ty::Outside(..), Ty::Function { .. })
            | (Ty::All(_), _)
            | (_, Ty::All(_)) => Likely::Maybe,
            _ => Likely::No,
        }
    }

    fn box_of(&self, primitive: Primitive) -> Key {
        self.known.boxes.of(primitive)
    }

    fn number(&self, class: Key) -> Option<Primitive> {
        let mut all = Primitive::ALL.iter().map(|(primitive, ..)| *primitive);
        all.find(|primitive| self.known.numbers.of(*primitive) == class)
    }

    /// The box of a primitive type in Java. Other types stay as they are.
    pub(crate) fn boxed(&self, ty: Ty) -> Ty {
        match ty {
            Ty::Primitive(primitive) if !self.is_kotlin() => {
                Ty::Class(self.box_of(primitive), Args::NONE)
            }
            ty => ty,
        }
    }

    pub(crate) fn unboxed(&self, ty: &Ty) -> Option<Primitive> {
        match ty {
            Ty::Primitive(primitive) => Some(*primitive),
            Ty::Class(key, _) => {
                let mut all = Primitive::ALL.iter().map(|(primitive, ..)| *primitive);
                all.find(|primitive| self.box_of(*primitive) == *key)
            }
            _ => None,
        }
    }
}
