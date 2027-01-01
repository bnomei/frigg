//! Shared interning for Python type unions, argument lists and definition sets. IDs depend
//! on thread scheduling and are valid only within one run. Use stable hashes for ordering,
//! persistence and cross-run comparisons.

use std::hash::Hash;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use crate::names::Mixer;

/// Wider unions collapse to [`Ty::MANY`].
pub(crate) const MAX_ATOMS: usize = 24;

/// Deeper type components lose precision.
const MAX_DEPTH: u8 = 5;

/// Maximum expanded size per alternative; a type can contain [`MAX_ATOMS`] alternatives.
const MAX_SIZE: u32 = 200;

/// Larger target sets remain open.
const MAX_SOURCES: usize = 8;

/// A module, class, function or lambda of the project or the standard library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ScopeId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct VariableId {
    pub scope: ScopeId,
    pub number: u32,
}

/// Source file or namespace package without `__init__.py`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ModuleId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Ty(u32);

/// Interned ordered type sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct List(u32);

/// Interned definition set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Sources(u32);

impl Ty {
    /// Empty union, also the starting point for unresolved inference.
    pub(crate) const NEVER: Self = Self(0);
    /// Unlike `NEVER`, this alternative survives joins and may carry project attributes.
    pub(crate) const UNKNOWN: Self = Self(1);
    pub(crate) const OUTSIDE: Self = Self(2);
    pub(crate) const NONE: Self = Self(3);
    /// Absorbing overflow state. Resetting the count on joins could prevent cyclic types
    /// from ever stabilizing.
    pub(crate) const MANY: Self = Self(4);

    pub(crate) fn is_unknown(self) -> bool {
        matches!(self, Self::UNKNOWN | Self::MANY)
    }
}

impl List {
    pub(crate) const EMPTY: Self = Self(0);
}

impl Sources {
    /// No targets contributed. Joining with a known definition preserves that definition.
    pub(crate) const EMPTY: Self = Self(0);
    /// A possible project definition is unknown, so even a known alternative is incomplete.
    pub(crate) const OPEN: Self = Self(1);
    /// A path with no binding permits fallback to an outer scope or a base class.
    pub(crate) const ABSENT: Self = Self(2);
}

/// Interpretation of a substituted type variable or receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Form {
    /// The type variable itself.
    Value,
    Instance,
    Class,
}

/// Special forms in `typing` that change subscription semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Special {
    Any,
    Optional,
    Union,
    Callable,
    Literal,
    Annotated,
    /// Wrappers such as `ClassVar`, `Final` and `Required` preserve the inner type.
    Transparent,
    Never,
    Own,
    Guard,
    Concatenate,
}

/// One alternative in a type union.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Atom {
    Unknown,
    /// External value without project attributes.
    Outside,
    None,
    Instance(ScopeId, List),
    Class(ScopeId, List),
    Tuple(List),
    /// Function and bound receiver type.
    Function(ScopeId, Ty),
    Property(ScopeId),
    /// Return type first, then known parameter types.
    Callable(List),
    Module(ModuleId),
    /// `super()` lookup starts after this class in the receiver's MRO.
    Super(ScopeId, Ty),
    /// Call-site substitution for an unannotated parameter.
    Argument(ScopeId, u32),
    /// A type variable with its bound.
    Variable(VariableId, Form, Ty),
    /// `self` as an instance or class.
    Own(ScopeId, Form),
    Special(Special),
    /// Annotation value representing a type.
    Form(Ty),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    Scope(ScopeId),
    Variable(VariableId),
    Module(ModuleId),
    /// An unknown project target makes the entire set open.
    Open,
    /// A conditional binding or `del` permits fallback to another scope.
    Absent,
}

/// Cached traversal bounds and dependence on receiver or call arguments.
#[derive(Debug, Clone, Copy, Default)]
struct Shape {
    depth: u8,
    size: u32,
    is_generic: bool,
    /// The receiver itself, not a nested type argument, varies between branch writes.
    is_choice: bool,
}

impl Shape {
    fn add(self, other: Self) -> Self {
        Self {
            depth: self.depth.max(other.depth),
            size: self.size.saturating_add(other.size),
            is_generic: self.is_generic | other.is_generic,
            is_choice: false,
        }
    }

    fn within(self) -> Self {
        Self {
            depth: self.depth + 1,
            size: self.size.saturating_add(1),
            is_generic: self.is_generic,
            is_choice: false,
        }
    }
}

struct Listed<T> {
    hash: u64,
    /// Atoms and targets use stable hash order, independent of interning order.
    parts: Box<[T]>,
    shape: Shape,
}

/// Append-only chunks keep published values at stable addresses for lock-free reads.
struct Arena<T> {
    chunks: [OnceLock<Box<[OnceLock<T>]>>; 27],
    length: AtomicU32,
}

impl<T> Arena<T> {
    const FIRST: u32 = 64;

    fn new() -> Self {
        Self {
            chunks: [const { OnceLock::new() }; 27],
            length: AtomicU32::new(0),
        }
    }

    /// Chunk capacity doubles at each boundary.
    fn place(number: u32) -> (usize, usize) {
        let number = u64::from(number) + u64::from(Self::FIRST);
        let chunk = 63 - number.leading_zeros() - Self::FIRST.trailing_zeros();
        (chunk as usize, (number - (1 << (chunk + 6))) as usize)
    }

    fn add(&self, value: T) -> u32 {
        let number = self.length.fetch_add(1, Ordering::Relaxed);
        let (chunk, place) = Self::place(number);
        let size = (Self::FIRST as usize) << chunk;
        let chunk = self.chunks[chunk]
            .get_or_init(|| std::iter::repeat_with(OnceLock::new).take(size).collect());
        let _ = chunk[place].set(value);
        number
    }

    fn get(&self, number: u32) -> Option<&T> {
        let (chunk, place) = Self::place(number);
        self.chunks.get(chunk)?.get()?.get(place)?.get()
    }
}

struct Interner<T> {
    arena: Arena<Listed<T>>,
    /// A direct-mapped hint per hash bucket. Only the locked map assigns IDs.
    recent: Box<[AtomicU32]>,
    /// Sharded by the high six bits of the stable hash.
    numbers: Box<[Mutex<FxHashMap<u64, u32>>]>,
}

impl<T> Interner<T> {
    const BUCKETS: usize = 4_096;

    fn new() -> Self {
        Self {
            arena: Arena::new(),
            recent: std::iter::repeat_with(AtomicU32::default)
                .take(Self::BUCKETS)
                .collect(),
            numbers: std::iter::repeat_with(Mutex::default).take(64).collect(),
        }
    }

    /// Returns `None` if another value has the same hash.
    fn intern(
        &self,
        hash: u64,
        make: impl FnOnce() -> Listed<T>,
        is_same: impl Fn(&Listed<T>) -> bool,
    ) -> Option<u32> {
        // OnceLock publishes immutable entries. A stale or overwritten hint is fine:
        // check both the full hash and the value, just as on a locked lookup.
        let recent = &self.recent[hash as usize % Self::BUCKETS];
        let number = recent.load(Ordering::Relaxed);
        if let Some(data) = self.arena.get(number)
            && data.hash == hash
        {
            return is_same(data).then_some(number);
        }
        let shard = &self.numbers[(hash >> 58) as usize];
        let mut numbers = shard.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(number) = numbers.get(&hash) {
            recent.store(*number, Ordering::Relaxed);
            return self
                .arena
                .get(*number)
                .is_some_and(is_same)
                .then_some(*number);
        }
        let number = self.arena.add(make());
        numbers.insert(hash, number);
        recent.store(number, Ordering::Relaxed);
        Some(number)
    }

    /// One alternative is already sorted and unique. Use the same set hash and
    /// collision check as a longer input that deduplicates to this alternative.
    fn singleton(&self, kind: u64, hash: u64, part: T, shape: impl FnOnce() -> Shape) -> Option<u32>
    where
        T: Copy + PartialEq,
    {
        let mut mixer = Mixer::new(kind);
        mixer.number(hash);
        let hash = mixer.finish();
        let make = || Listed {
            hash,
            parts: Box::new([part]),
            shape: shape(),
        };
        self.intern(hash, make, |item| *item.parts == [part])
    }
}

pub(crate) struct Types {
    types: Interner<Atom>,
    lists: Interner<Ty>,
    sources: Interner<Target>,
    unknown: Listed<Atom>,
    /// Stable identities for references across runs.
    scopes: Vec<u64>,
    modules: Vec<u64>,
    /// Scope offsets into `variables`, followed by the end sentinel.
    first_variables: Vec<u32>,
    variables: Vec<u64>,
}

impl Types {
    pub(crate) fn new(
        scopes: Vec<u64>,
        modules: Vec<u64>,
        first_variables: Vec<u32>,
        variables: Vec<u64>,
    ) -> Self {
        // Hash 5 is reserved for the overflow type.
        let unknown = || Listed {
            hash: 5,
            parts: Box::new([Atom::Unknown]),
            shape: Shape::default(),
        };
        let types = Self {
            types: Interner::new(),
            lists: Interner::new(),
            sources: Interner::new(),
            unknown: unknown(),
            scopes,
            modules,
            first_variables,
            variables,
        };
        // Insertion order must match the reserved Ty, List and Sources IDs.
        types.of(&[]);
        types.of(&[Atom::Unknown]);
        types.of(&[Atom::Outside]);
        types.of(&[Atom::None]);
        types.types.intern(5, unknown, |_| true);
        types.list(&[]);
        types.sources(&[]);
        types.sources(&[Target::Open]);
        types.sources(&[Target::Absent]);
        types
    }

    fn data(&self, ty: Ty) -> &Listed<Atom> {
        self.types.arena.get(ty.0).unwrap_or(&self.unknown)
    }

    pub(crate) fn atoms(&self, ty: Ty) -> &[Atom] {
        &self.data(ty).parts
    }

    pub(crate) fn is_from_outside(&self, ty: Ty) -> bool {
        self.atoms(ty).contains(&Atom::Outside)
    }

    pub(crate) fn hash(&self, ty: Ty) -> u64 {
        self.data(ty).hash
    }

    pub(crate) fn is_generic(&self, ty: Ty) -> bool {
        self.data(ty).shape.is_generic
    }

    pub(crate) fn is_choice(&self, ty: Ty) -> bool {
        self.data(ty).shape.is_choice
    }

    pub(crate) fn parts(&self, list: List) -> &[Ty] {
        self.lists.arena.get(list.0).map_or(&[], |list| &list.parts)
    }

    pub(crate) fn list_hash(&self, list: List) -> u64 {
        self.lists.arena.get(list.0).map_or(0, |list| list.hash)
    }

    pub(crate) fn targets(&self, sources: Sources) -> &[Target] {
        self.sources
            .arena
            .get(sources.0)
            .map_or(&[], |list| &list.parts)
    }

    pub(crate) fn sources_hash(&self, sources: Sources) -> u64 {
        self.sources
            .arena
            .get(sources.0)
            .map_or(0, |list| list.hash)
    }

    pub(crate) fn scope_hash(&self, scope: ScopeId) -> u64 {
        self.scopes.get(scope.0 as usize).copied().unwrap_or(0)
    }

    /// Public variables retain identity by name even when edits renumber their slots.
    pub(crate) fn variable_hash(&self, variable: VariableId) -> u64 {
        let scope = variable.scope.0 as usize;
        if let [first, end, ..] = self.first_variables.get(scope..).unwrap_or(&[])
            && variable.number < end - first
            && let Some(hash) = self.variables.get((first + variable.number) as usize)
        {
            return *hash;
        }
        // A private slot needs no identity outside its scope.
        let mut mixer = Mixer::new(self.scope_hash(variable.scope));
        mixer.number(u64::from(variable.number));
        mixer.finish()
    }

    pub(crate) fn module_hash(&self, module: ModuleId) -> u64 {
        self.modules.get(module.0 as usize).copied().unwrap_or(0)
    }

    fn shape(&self, atom: Atom) -> Shape {
        let ty = |ty: Ty| self.data(ty).shape;
        let list = |list: List| {
            let list = self.lists.arena.get(list.0);
            list.map_or(Shape::default(), |list| list.shape)
        };
        let generic = Shape {
            size: 1,
            is_generic: true,
            ..Shape::default()
        };
        match atom {
            Atom::Instance(_, arguments)
            | Atom::Class(_, arguments)
            | Atom::Tuple(arguments)
            | Atom::Callable(arguments) => list(arguments).within(),
            Atom::Function(_, inner) | Atom::Form(inner) => ty(inner).within(),
            Atom::Super(_, inner) => ty(inner).within().add(generic),
            Atom::Variable(_, _, bound) => ty(bound).add(generic),
            Atom::Argument(..) | Atom::Own(..) => generic,
            _ => Shape {
                size: 1,
                ..Shape::default()
            },
        }
    }

    /// Truncate innermost components first so recursively nested results converge.
    fn limited(&self, atom: Atom) -> Atom {
        let mut depth = MAX_DEPTH;
        let mut out = atom;
        loop {
            let shape = self.shape(out);
            if shape.depth <= MAX_DEPTH && shape.size <= MAX_SIZE {
                return out;
            }
            out = self.cut_atom(atom, depth);
            depth = match depth.checked_sub(1) {
                Some(depth) => depth,
                None => return Atom::Unknown,
            };
        }
    }

    fn cut_atom(&self, atom: Atom, depth: u8) -> Atom {
        let is_end = depth == 0;
        let list = |list| {
            let parts = self.parts(list).iter();
            let parts = parts.map(|ty| self.cut(*ty, depth - 1));
            self.list(&parts.collect::<SmallVec<[Ty; 8]>>())
        };
        match atom {
            _ if self.shape(atom).depth <= depth => atom,
            Atom::Instance(class, _) if is_end => Atom::Instance(class, List::EMPTY),
            Atom::Class(class, _) if is_end => Atom::Class(class, List::EMPTY),
            Atom::Function(function, _) if is_end => Atom::Function(function, Ty::UNKNOWN),
            _ if is_end => Atom::Unknown,
            Atom::Instance(class, parts) => Atom::Instance(class, list(parts)),
            Atom::Class(class, parts) => Atom::Class(class, list(parts)),
            Atom::Tuple(parts) => Atom::Tuple(list(parts)),
            Atom::Callable(parts) => Atom::Callable(list(parts)),
            Atom::Function(function, object) => {
                Atom::Function(function, self.cut(object, depth - 1))
            }
            Atom::Form(ty) => Atom::Form(self.cut(ty, depth - 1)),
            _ => Atom::Unknown,
        }
    }

    fn cut(&self, ty: Ty, depth: u8) -> Ty {
        if self.data(ty).shape.depth <= depth {
            return ty;
        }
        let atoms = self.atoms(ty).iter();
        let atoms = atoms.map(|atom| self.cut_atom(*atom, depth));
        self.of(&atoms.collect::<SmallVec<[Atom; 8]>>())
    }

    fn atom_hash(&self, atom: Atom) -> u64 {
        let form = |form: Form| match form {
            Form::Value => 0,
            Form::Instance => 1,
            Form::Class => 2,
        };
        let (kind, one, other) = match atom {
            Atom::Unknown => (0, 0, 0),
            Atom::Outside => (1, 0, 0),
            Atom::None => (2, 0, 0),
            Atom::Instance(class, list) => (3, self.scope_hash(class), self.list_hash(list)),
            Atom::Class(class, list) => (4, self.scope_hash(class), self.list_hash(list)),
            Atom::Tuple(list) => (5, self.list_hash(list), 0),
            Atom::Function(scope, ty) => (6, self.scope_hash(scope), self.hash(ty)),
            Atom::Property(scope) => (7, self.scope_hash(scope), 0),
            Atom::Callable(list) => (8, self.list_hash(list), 0),
            Atom::Module(module) => (9, self.module_hash(module), 0),
            Atom::Super(scope, ty) => (10, self.scope_hash(scope), self.hash(ty)),
            Atom::Argument(scope, number) => (11, self.scope_hash(scope), u64::from(number)),
            Atom::Variable(variable, own, bound) => {
                let mut mixer = Mixer::new(self.hash(bound));
                mixer.number(form(own));
                (12, self.variable_hash(variable), mixer.finish())
            }
            Atom::Own(scope, own) => (13, self.scope_hash(scope), form(own)),
            Atom::Special(special) => (14, special as u64, 0),
            Atom::Form(ty) => (15, self.hash(ty), 0),
        };
        let mut mixer = Mixer::new(kind);
        mixer.number(one);
        mixer.number(other);
        mixer.finish()
    }

    pub(crate) fn of(&self, atoms: &[Atom]) -> Ty {
        self.union(atoms, false)
    }

    pub(crate) fn union(&self, atoms: &[Atom], is_choice: bool) -> Ty {
        if let [atom] = atoms {
            let atom = self.limited(*atom);
            return self
                .types
                .singleton(2, self.atom_hash(atom), atom, || self.shape(atom))
                .map_or(Ty::UNKNOWN, Ty);
        }
        let limited = atoms.iter().map(|atom| self.limited(*atom));
        let mut sorted = limited
            .map(|atom| (self.atom_hash(atom), atom))
            .collect::<SmallVec<[(u64, Atom); 8]>>();
        sorted.sort_unstable_by_key(|(hash, _)| *hash);
        sorted.dedup_by_key(|(hash, _)| *hash);
        if sorted.len() > MAX_ATOMS {
            return Ty::MANY;
        }
        // Distinguish runtime choices in incremental answers, but canonicalize a
        // single surviving receiver exactly like a straight-line assignment.
        let is_choice = is_choice && sorted.len() > 1;
        let mut mixer = Mixer::new(if is_choice { 5 } else { 2 });
        sorted.iter().for_each(|(hash, _)| mixer.number(*hash));
        let hash = mixer.finish();
        let is_same = |data: &Listed<Atom>| {
            data.shape.is_choice == is_choice
                && data.parts.iter().eq(sorted.iter().map(|(_, atom)| atom))
        };
        let make = || {
            let mut shape = sorted
                .iter()
                .map(|(_, atom)| self.shape(*atom))
                .fold(Shape::default(), Shape::add);
            shape.is_choice = is_choice;
            Listed {
                hash,
                parts: sorted.iter().map(|(_, atom)| *atom).collect(),
                shape,
            }
        };
        self.types
            .intern(hash, make, is_same)
            .map_or(Ty::UNKNOWN, Ty)
    }

    pub(crate) fn one(&self, atom: Atom) -> Ty {
        match atom {
            Atom::Unknown => Ty::UNKNOWN,
            Atom::Outside => Ty::OUTSIDE,
            Atom::None => Ty::NONE,
            _ => self.of(&[atom]),
        }
    }

    pub(crate) fn join(&self, one: Ty, other: Ty) -> Ty {
        if one == other || other == Ty::NEVER {
            return one;
        }
        if one == Ty::NEVER {
            return other;
        }
        if one == Ty::MANY || other == Ty::MANY {
            return Ty::MANY;
        }
        let (one, other) = (self.data(one), self.data(other));
        let atoms = one.parts.iter().chain(other.parts.iter());
        let atoms = atoms.copied().collect::<SmallVec<[Atom; 8]>>();
        self.union(&atoms, one.shape.is_choice || other.shape.is_choice)
    }

    pub(crate) fn list(&self, types: &[Ty]) -> List {
        let mut mixer = Mixer::new(3);
        types.iter().for_each(|ty| mixer.number(self.hash(*ty)));
        let hash = mixer.finish();
        let make = || Listed {
            hash,
            parts: types.into(),
            shape: types
                .iter()
                .map(|ty| self.data(*ty).shape)
                .fold(Shape::default(), Shape::add),
        };
        self.lists
            .intern(hash, make, |list| *list.parts == *types)
            .map_or(List::EMPTY, List)
    }

    pub(crate) fn returned(&self, callable: List) -> Ty {
        let first = self.parts(callable).first();
        first.copied().unwrap_or(Ty::UNKNOWN)
    }

    fn target_hash(&self, target: Target) -> u64 {
        let (kind, own) = match target {
            Target::Scope(scope) => (0, self.scope_hash(scope)),
            Target::Variable(variable) => (1, self.variable_hash(variable)),
            Target::Module(module) => (2, self.module_hash(module)),
            Target::Open => (3, 0),
            Target::Absent => (4, 0),
        };
        let mut mixer = Mixer::new(kind);
        mixer.number(own);
        mixer.finish()
    }

    /// An open target or too many definitions makes the entire set [`Sources::OPEN`].
    pub(crate) fn sources(&self, targets: &[Target]) -> Sources {
        if let [target] = targets {
            return self
                .sources
                .singleton(4, self.target_hash(*target), *target, Shape::default)
                .map_or(Sources::OPEN, Sources);
        }
        let sorted = targets
            .iter()
            .map(|target| (self.target_hash(*target), *target));
        let mut sorted = sorted.collect::<SmallVec<[(u64, Target); 8]>>();
        sorted.sort_unstable_by_key(|(hash, _)| *hash);
        sorted.dedup_by_key(|(hash, _)| *hash);
        let is_open = sorted.iter().any(|(_, target)| *target == Target::Open);
        if sorted.len() > MAX_SOURCES || is_open && sorted.len() > 1 {
            return Sources::OPEN;
        }
        let mut mixer = Mixer::new(4);
        sorted.iter().for_each(|(hash, _)| mixer.number(*hash));
        let hash = mixer.finish();
        let make = || Listed {
            hash,
            parts: sorted.iter().map(|(_, target)| *target).collect(),
            shape: Shape::default(),
        };
        let is_same = |list: &Listed<Target>| {
            list.parts
                .iter()
                .eq(sorted.iter().map(|(_, target)| target))
        };
        self.sources
            .intern(hash, make, is_same)
            .map_or(Sources::OPEN, Sources)
    }

    /// Removes `Target::Absent` and reports whether any path lacked a binding.
    pub(crate) fn present(&self, sources: Sources) -> (Sources, bool) {
        let targets = self.targets(sources);
        if !targets.contains(&Target::Absent) {
            return (sources, false);
        }
        let all = targets.iter().copied();
        let all = all.filter(|target| *target != Target::Absent);
        (self.sources(&all.collect::<SmallVec<[Target; 8]>>()), true)
    }

    pub(crate) fn join_sources(&self, one: Sources, other: Sources) -> Sources {
        if one == other || other == Sources::EMPTY {
            return one;
        }
        if one == Sources::EMPTY {
            return other;
        }
        if one == Sources::OPEN || other == Sources::OPEN {
            return Sources::OPEN;
        }
        let targets = self.targets(one).iter().chain(self.targets(other));
        self.sources(&targets.copied().collect::<SmallVec<[Target; 8]>>())
    }
}
