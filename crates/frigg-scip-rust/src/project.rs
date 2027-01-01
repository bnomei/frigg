//! Rust module graph, namespace bindings and impl indices across workspace targets.
//! Item expansion and import resolution iterate to a fixed point. Unresolved explicit
//! imports reserve their names so weaker bindings cannot silently replace them.

use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use frigg_scip::Mixer;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ast::{
    Ast, FileItems, Import, Intern, Item, ItemData, ItemIndex, Name, Names, PathId, Shape, Type,
    TypeId, Visibility,
};
use crate::cargo::{Dependency, Target, TargetKind, Workspace, file_name, join, parent};
use crate::cfg::{self, Flags, Removal};
use crate::lower::read_items;
use crate::syntax::parse;
use crate::tokens::{
    Expansion, MacroCrate, Origin, PARSE_COST, Snippet, Token, TokenKind, expand, inside, position,
    split_tokens, tokenize, write_tokens,
};
use crate::types::{DefTypes, NO_VARIANT};
use crate::work::Work;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct DefId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ModuleId(pub u32);

pub(crate) type CrateId = u32;
pub(crate) type FileId = u32;

/// Bundled `std` has no repository file. Its `core_crate` and `alloc_crate`
/// modules supply the roots of `core` and `alloc`, distinct from `std::alloc`.
pub(crate) const STD: CrateId = 0;
pub(crate) const CORE: CrateId = 1;
const ALLOC: CrateId = 2;
/// Repository crate IDs follow the three reserved library IDs.
const FIRST: usize = 3;
pub(crate) const NO_FILE: FileId = u32::MAX;

const PRIMITIVES: [&str; 19] = [
    "u8", "i8", "u16", "i16", "u32", "i32", "u64", "i64", "u128", "i128", "usize", "isize", "f32",
    "f64", "bool", "char", "str", "f16", "f128",
];

/// Number of a type in [`PRIMITIVES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Primitive(pub u8);

impl Primitive {
    pub(crate) const U8: Self = Self(0);
    pub(crate) const I32: Self = Self(5);
    pub(crate) const USIZE: Self = Self(10);
    pub(crate) const F32: Self = Self(12);
    pub(crate) const F64: Self = Self(13);
    pub(crate) const BOOL: Self = Self(14);
    pub(crate) const CHAR: Self = Self(15);
    pub(crate) const STR: Self = Self(16);

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        let number = PRIMITIVES.iter().position(|text| *text == name)?;
        Some(Self(number as u8))
    }

    pub(crate) fn name(self) -> &'static str {
        PRIMITIVES[self.0 as usize]
    }

    pub(crate) fn is_integer(self) -> bool {
        self.0 < 12
    }

    pub(crate) fn is_float(self) -> bool {
        matches!(self.0, 12 | 13 | 17 | 18)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Res {
    Module(ModuleId),
    Def(DefId),
    Variant(DefId, u16),
    Primitive(Primitive),
    /// Known to be external to the repository.
    External,
    /// Occupied by an unresolved or conflicting binding; blocks weaker candidates.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Reach {
    #[default]
    Public,
    /// Visible in this module and descendants.
    Within(ModuleId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    pub res: Res,
    pub reach: Reach,
    /// Active `cfg` beats disabled, then explicit beats external and glob imports.
    pub rank: u8,
    pub removal: Removal,
    /// See [`Meaning::disputed_by`].
    pub disputed_by: Removal,
}

const RANK_ACTIVE: u8 = 4;
const RANK_GLOB: u8 = 0;
/// An external import of unknown namespace yields to explicit local bindings.
/// For example, a derive macro `Error` can coexist with an `enum Error`.
const RANK_OUTSIDE: u8 = 1;
const RANK_EXPLICIT: u8 = 2;

/// Independent type, value and macro bindings for one spelling in a scope.
#[derive(Debug, Clone, Default)]
struct Entries {
    res: [Option<Res>; 3],
    reach: [Reach; 3],
    rank: [u8; 3],
    /// Per-namespace exclusion and conflict masks, allocated only when needed.
    removals: Option<Box<[(Removal, Removal); 3]>>,
}

impl Entries {
    fn get(&self, space: Space) -> Option<Entry> {
        let space = space as usize;
        let (removal, disputed_by) = match &self.removals {
            Some(removals) => removals[space],
            None => Default::default(),
        };
        Some(Entry {
            res: self.res[space]?,
            reach: self.reach[space],
            rank: self.rank[space],
            removal,
            disputed_by,
        })
    }

    fn set(&mut self, space: Space, entry: Entry) {
        let space = space as usize;
        self.res[space] = Some(entry.res);
        self.reach[space] = entry.reach;
        self.rank[space] = entry.rank;
        let removals = (entry.removal, entry.disputed_by);
        if self.removals.is_some() || removals != Default::default() {
            self.removals.get_or_insert_default()[space] = removals;
        }
    }

    fn iter(&self) -> impl Iterator<Item = (Space, Entry)> + '_ {
        let spaces = SPACES.into_iter();
        spaces.filter_map(|space| Some((space, self.get(space)?)))
    }

    fn meaning(&self) -> Meaning {
        if self.removals.is_none() {
            return Meaning::from(self.res);
        }
        let is_active = |entry: &Entry| entry.rank & RANK_ACTIVE != 0;
        let has_active = self.iter().any(|(_, entry)| is_active(&entry));
        Meaning {
            // A disabled struct's constructor must not survive a replacement type.
            each: SPACES.map(|space| match self.get(space) {
                Some(entry) if has_active && !is_active(&entry) => Some(Res::Unknown),
                entry => entry.map(|entry| entry.res),
            }),
            disputed_by: self.iter().fold(Removal::KEPT, |flags, (_, entry)| {
                let own = if has_active {
                    entry.removal
                } else {
                    Removal::KEPT
                };
                flags.and(entry.disputed_by).and(own)
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Space {
    Types,
    Values,
    Macros,
}

pub(crate) const SPACES: [Space; 3] = [Space::Types, Space::Values, Space::Macros];

/// Path resolution across type, value and macro namespaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Meaning {
    pub each: [Option<Res>; 3],
    /// Flags that could change this binding or an earlier path segment.
    pub disputed_by: Removal,
}

impl From<[Option<Res>; 3]> for Meaning {
    fn from(each: [Option<Res>; 3]) -> Self {
        Self {
            each,
            disputed_by: Removal::KEPT,
        }
    }
}

impl Meaning {
    pub(crate) fn everywhere(res: Res) -> Self {
        Self::from([Some(res); 3])
    }

    pub(crate) fn ty(res: Res) -> Self {
        Self::from([Some(res), None, None])
    }

    pub(crate) fn get(self, space: Space) -> Option<Res> {
        self.each[space as usize]
    }

    pub(crate) fn is_empty(self) -> bool {
        self.each.iter().all(Option::is_none)
    }

    /// Excluded code cannot rely on bindings disputed by the same flags.
    pub(crate) fn seen_by(mut self, code: Removal) -> Self {
        if self.disputed_by.shares_flag(code) {
            self.each = self.each.map(|res| res.map(|_| Res::Unknown));
        }
        self
    }

    pub(crate) fn or(self, other: Self) -> Self {
        let mut merged = self;
        for (own, other) in merged.each.iter_mut().zip(other.each) {
            *own = own.or(other);
        }
        merged.disputed_by = merged.disputed_by.and(other.disputed_by);
        merged
    }
}

/// Require a single match among active candidates and those sharing an exclusion flag.
/// If that set is empty, require a single candidate overall.
fn only_possible<T>(same: impl Iterator<Item = (T, Removal)> + Clone, code: Removal) -> Option<T> {
    let mut all = same.clone();
    let mut likely = same.filter(|(_, removal)| removal.is_kept() || removal.shares_flag(code));
    let (only, has_more) = match likely.next() {
        Some((only, _)) => (only, likely.next().is_some()),
        None => (all.next()?.0, all.next().is_some()),
    };
    (!has_more).then_some(only)
}

#[derive(Debug)]
pub(crate) struct Module {
    pub krate: CrateId,
    /// Lexical parent, including enclosing block scopes.
    pub parent: Option<ModuleId>,
    /// Declaring `mod` or block; absent for crate roots.
    pub def: Option<DefId>,
    pub is_block: bool,
    pub name: Name,
    depth: usize,
    pub file: Option<FileId>,
    /// Search directory for child module files.
    directory: Box<str>,
    scope: FxHashMap<Name, Entries>,
    /// Macros by their textual scope, sorted by [`Project::place_in_text`].
    macros: FxHashMap<Name, SmallDefs>,
    /// `#[macro_use]` extends textual scope beyond the module.
    is_macro_use: bool,
    /// Imported with `as _`.
    unnamed_traits: Vec<DefId>,
    pub has_foreign_glob: bool,
    traits: OnceLock<FxHashSet<DefId>>,
    /// Possible external extension trait, inferred from `as _` or an `Ext` suffix.
    pub has_foreign_trait: bool,
}

type SmallDefs = smallvec::SmallVec<[DefId; 1]>;

/// Lexicographic source order across files and expansions. Enclosing `mod` and macro
/// call offsets prefix the offset within the innermost unit.
pub(crate) type TextPlace = smallvec::SmallVec<[u32; 6]>;

#[derive(Debug)]
pub(crate) struct Crate {
    pub name: String,
    pub package: usize,
    pub kind: TargetKind,
    pub edition: u16,
    pub root: ModuleId,
    /// `#[macro_use] extern crate` can shadow prelude macros throughout the crate.
    pub has_macro_imports: bool,
    /// Stable `$crate` identity across runs.
    mark: u64,
    /// Same-package library visible to sibling targets.
    pub library: Option<(Name, CrateId)>,
    dependencies: Arc<Dependencies>,
}

/// Crates by local spelling. `None` denotes an external dependency.
type Dependencies = FxHashMap<Name, Option<CrateId>>;

/// Items sharing a parse tree and AST: one file or one expansion.
#[derive(Debug)]
struct Unit {
    file: FileId,
    first: u32,
    items: FileItems,
    /// Expansion depth, zero for source files.
    depth: u8,
    call: Option<DefId>,
}

pub(crate) struct UnitItems {
    /// `None` for the original file, otherwise the generating macro call.
    pub call: Option<DefId>,
    pub items: std::ops::Range<u32>,
}

#[derive(Debug)]
pub(crate) struct Def {
    unit: u32,
    pub module: ModuleId,
    /// Enclosing trait or impl, independent of module scope.
    pub container: Option<DefId>,
    pub removal: Removal,
    types: OnceLock<Box<DefTypes>>,
}

/// Outermost type constructor used to narrow impl candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Head {
    Adt(DefId),
    Primitive(Primitive),
    Ref,
    Pointer,
    Slice,
    Array,
    Tuple,
    Function,
    Dyn(DefId),
    Never,
    External,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ImplHeader {
    /// `is_trait` distinguishes unresolved trait impls from inherent impls.
    pub implemented: Option<DefId>,
    pub is_trait: bool,
    /// Absent for a type parameter or an unresolved receiver.
    pub head: Option<Head>,
}

pub(crate) struct Project {
    pub dialect: crate::Dialect,
    pub names: Names,
    pub files: Vec<String>,
    pub workspace: Workspace,
    no_flags: Flags,
    no_types: DefTypes,
    pub crates: Vec<Crate>,
    marks: FxHashMap<u64, CrateId>,
    pub modules: Vec<Module>,
    units: Vec<Unit>,
    pub defs: Vec<Def>,
    /// Single owning scope per repository file.
    pub module_of_file: Vec<Option<ModuleId>>,
    /// Scopes introduced by `mod` items and blocks.
    module_of_def: FxHashMap<DefId, ModuleId>,
    /// Expansion unit IDs by originating file.
    expanded_units: FxHashMap<FileId, Vec<u32>>,
    preludes: [Option<ModuleId>; 4],
    headers: FxHashMap<DefId, ImplHeader>,
    members: FxHashMap<DefId, Vec<DefId>>,
    /// Candidate members by receiver and name. Opaque macro calls reserve possible names.
    inherent: FxHashMap<(Head, Name), Vec<(DefId, DefId)>>,
    /// Trait and receiver head. `None` groups blanket impls.
    trait_impls: FxHashMap<(DefId, Option<Head>), Vec<DefId>>,
    traits_with: FxHashMap<Name, Vec<(DefId, DefId)>>,
    declared: FxHashSet<Name>,
    /// Each trait followed by its transitive supertraits.
    supers: FxHashMap<DefId, Box<[DefId]>>,
    /// Recognized standard trait derives.
    derived: FxHashSet<(DefId, DefId)>,
    /// Unknown derives can add further impls.
    derives_more: FxHashSet<DefId>,
    pub lang: Lang,
    pub unread: Unread,
    /// Project work exhausted: partial results cannot justify links.
    pub is_spent: bool,
}

macro_rules! lang_items {
    ($($field:ident = $name:literal,)+) => {
        /// Standard library definitions used by Rust's built-in operations.
        #[derive(Debug, Default)]
        pub(crate) struct Lang { $(pub $field: Option<DefId>,)+ }

        impl Lang {
            fn new(find: impl Fn(&str) -> Option<DefId>) -> Self {
                Self { $($field: find($name),)+ }
            }
        }
    };
}

lang_items! {
    as_ref = "AsRef",
    async_fn = "AsyncFn",
    async_fn_mut = "AsyncFnMut",
    async_fn_once = "AsyncFnOnce",
    boxed = "Box",
    clone = "Clone",
    copy = "Copy",
    deref = "Deref",
    fn_mut = "FnMut",
    fn_once = "FnOnce",
    fn_shared = "Fn",
    from = "From",
    future = "Future",
    index = "Index",
    into_future = "IntoFuture",
    into_iterator = "IntoIterator",
    option = "Option",
    result = "Result",
    send = "Send",
    sized = "Sized",
    string = "String",
    sync = "Sync",
    try_from = "TryFrom",
    unpin = "Unpin",
    vec = "Vec",
}

/// Unknown source or manifest facts, including unreadable files.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Unread {
    pub any: bool,
    pub manifests: bool,
}

struct PendingImport {
    module: ModuleId,
    def: DefId,
    index: u32,
    /// A build script may control this import.
    is_unsure: bool,
    /// Previous glob source and position in its change log.
    copied: Option<(Res, usize)>,
    /// Scope read set and timestamp, absent when scope changes alone cannot track the import.
    read: Option<(u32, ModuleList)>,
    is_empty: bool,
}

type ModuleList = smallvec::SmallVec<[ModuleId; 4]>;

/// Lookup context for conditional and textually scoped names.
pub(crate) struct Code<'w> {
    pub removal: Removal,
    /// Definition and byte offset in its file or expansion.
    pub place: (DefId, u32),
    pub work: &'w Work,
}

struct Builder<'w> {
    project: Project,
    library_of: FxHashMap<usize, CrateId>,
    /// Shared by all targets of each package.
    dependencies_of: FxHashMap<usize, Arc<Dependencies>>,
    file_numbers: FxHashMap<String, FileId>,
    /// For `#[path]` inside a module loaded through a link.
    linked_paths: FxHashMap<FileId, String>,
    imports: Vec<PendingImport>,
    calls: Vec<(ModuleId, DefId)>,
    /// Opaque item calls awaiting conservative name reservation.
    unread: Vec<(ModuleId, DefId)>,
    /// Possible generated members as (container, name, opaque call).
    unread_members: Vec<(DefId, Name, DefId)>,
    /// Per-module change logs consumed incrementally by glob imports.
    changes: Vec<Vec<Name>>,
    /// Last change per scope, on a common monotonic clock.
    changed_at: Vec<u32>,
    now: u32,
    work: &'w Work,
}

/// Prefix of the defining crate's stable `$crate` marker in expansions.
const CRATE_MARK: &str = "__frigg_crate_";
const MAX_MACRO_DEPTH: u8 = 24;
/// Charge for copying one binding into a destination scope.
const COPY_COST: usize = 100;
/// Deeper module files remain eligible for standalone indexing.
const MAX_MODULE_DEPTH: usize = 250;
/// Fall back to the trait alone when the supertrait closure exceeds this limit.
const MAX_SUPERS: usize = 200;

impl Project {
    /// Requires path-sorted source declarations for file ID lookup.
    pub(crate) fn new(
        dialect: crate::Dialect,
        workspace: Workspace,
        standard_library: FileItems,
        sources: Vec<(String, FileItems)>,
        unread: Unread,
        work: &Work,
    ) -> Self {
        let project = Self {
            dialect,
            names: Names::default(),
            files: Vec::with_capacity(sources.len()),
            workspace,
            crates: Vec::new(),
            marks: FxHashMap::from_iter([(0, STD)]),
            modules: Vec::new(),
            units: Vec::with_capacity(sources.len() + 1),
            defs: Vec::new(),
            module_of_file: vec![None; sources.len()],
            module_of_def: FxHashMap::default(),
            expanded_units: FxHashMap::default(),
            preludes: [None; 4],
            headers: FxHashMap::default(),
            members: FxHashMap::default(),
            inherent: FxHashMap::default(),
            trait_impls: FxHashMap::default(),
            traits_with: FxHashMap::default(),
            declared: FxHashSet::default(),
            supers: FxHashMap::default(),
            derived: FxHashSet::default(),
            derives_more: FxHashSet::default(),
            no_flags: Flags::default(),
            no_types: DefTypes::default(),
            lang: Lang::default(),
            unread,
            is_spent: false,
        };
        let mut builder = Builder {
            project,
            library_of: FxHashMap::default(),
            dependencies_of: FxHashMap::default(),
            file_numbers: FxHashMap::default(),
            linked_paths: FxHashMap::default(),
            imports: Vec::new(),
            calls: Vec::new(),
            unread: Vec::new(),
            unread_members: Vec::new(),
            changes: Vec::new(),
            changed_at: Vec::new(),
            now: 0,
            work,
        };
        builder.add_file(NO_FILE, standard_library);
        for (number, (path, items)) in (0..).zip(sources) {
            builder.file_numbers.insert(path.clone(), number);
            builder.project.files.push(path);
            builder.add_file(number, items);
        }
        for (link, target) in std::mem::take(&mut builder.project.workspace.source_links) {
            if let Some(&file) = builder.file_numbers.get(&target) {
                builder.file_numbers.entry(link).or_insert(file);
            }
        }
        builder.add_crates();
        builder.fill_scopes();
        let mut project = builder.project;
        project.lang = Lang::new(|path| project.std_item(path));
        project.index_impls(work);
        for (container, name, call) in builder.unread_members {
            let header = project.header(container);
            if let Some(head) = header.filter(|header| !header.is_trait)
                && let Some(head) = head.head
            {
                let same = project.inherent.entry((head, name)).or_default();
                same.push((container, call));
            }
        }
        project
    }

    /// On exhaustion, discard partial types so worker scheduling cannot affect saved answers.
    pub(crate) fn give_up(&mut self) {
        self.is_spent = true;
        for def in &mut self.defs {
            def.types.take();
        }
    }

    /// Precompute project signature types and return work consumed. Library types stay lazy.
    pub(crate) fn read_types(&self, left: usize) -> usize {
        // Concurrent chunks report their costs on completion, so the total may overshoot.
        let done = AtomicUsize::new(0);
        self.defs
            .par_chunks(64)
            .enumerate()
            .for_each(|(piece, defs)| {
                let left = left.saturating_sub(done.load(Ordering::Relaxed));
                let work = Work::new(left);
                for (number, def) in (piece as u32 * 64..).zip(defs) {
                    let id = DefId(number);
                    if !self.is_std(id) && self.has_types(id) {
                        let _ = def.types.set(Box::new(DefTypes::new(self, id, &work)));
                    }
                }
                done.fetch_add(left - work.left(), Ordering::Relaxed);
            });
        done.into_inner()
    }

    fn has_types(&self, id: DefId) -> bool {
        let has_none = matches!(
            self.item(id).data,
            ItemData::Module { .. }
                | ItemData::Block
                | ItemData::Use(_)
                | ItemData::ExternCrate { .. }
                | ItemData::MacroRules { .. }
        );
        !has_none || self.def(id).container.is_some()
    }

    pub(crate) fn std_item(&self, path: &str) -> Option<DefId> {
        let mut at = self.crates[STD as usize].root;
        for name in path.split("::") {
            match self
                .in_module(at, self.names.get(name)?)
                .get(Space::Types)?
            {
                Res::Module(module) => at = module,
                Res::Def(def) => return Some(def),
                _ => return None,
            }
        }
        None
    }

    pub(crate) fn module(&self, id: ModuleId) -> &Module {
        &self.modules[id.0 as usize]
    }

    pub(crate) fn def(&self, id: DefId) -> &Def {
        &self.defs[id.0 as usize]
    }

    fn unit_of(&self, id: DefId) -> &Unit {
        &self.units[self.def(id).unit as usize]
    }

    pub(crate) fn item(&self, id: DefId) -> &Item {
        let unit = self.unit_of(id);
        &unit.items.items[(id.0 - unit.first) as usize]
    }

    pub(crate) fn ast(&self, id: DefId) -> &Ast {
        &self.unit_of(id).items.ast
    }

    pub(crate) fn file_of(&self, id: DefId) -> FileId {
        self.unit_of(id).file
    }

    pub(crate) fn is_std(&self, id: DefId) -> bool {
        self.def(id).unit == 0
    }

    pub(crate) fn crate_at(&self, module: ModuleId) -> &Crate {
        &self.crates[self.module(module).krate as usize]
    }

    pub(crate) fn owner(&self, id: DefId) -> Option<DefId> {
        let owner = self.item(id).owner?;
        Some(DefId(self.unit_of(id).first + owner))
    }

    pub(crate) fn is_trait(&self, id: DefId) -> bool {
        matches!(self.item(id).data, ItemData::Trait)
    }

    pub(crate) fn with_supers(&self, id: DefId) -> &[DefId] {
        self.supers.get(&id).map_or(&[], |supers| supers)
    }

    pub(crate) fn derives(&self, id: DefId, implemented: DefId) -> bool {
        self.derived.contains(&(id, implemented))
    }

    pub(crate) fn derives_more(&self, id: DefId) -> bool {
        self.derives_more.contains(&id)
    }

    pub(crate) fn header(&self, id: DefId) -> Option<ImplHeader> {
        self.headers.get(&id).copied()
    }

    pub(crate) fn members(&self, id: DefId) -> &[DefId] {
        self.members.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Return only an unambiguous member under the caller's `cfg` conditions.
    pub(crate) fn member(
        &self,
        container: DefId,
        name: Name,
        space: Space,
        code: Removal,
    ) -> Option<DefId> {
        let members = self.members(container).iter().copied();
        let members = members.filter(|member| {
            let item = self.item(*member);
            let is_type = matches!(item.data, ItemData::Alias { .. });
            item.name == name && is_type == (space == Space::Types)
        });
        let members = members.map(|member| (member, self.def(member).removal));
        only_possible(members, code)
    }

    pub(crate) fn inherent(&self, head: Head, name: Name) -> &[(DefId, DefId)] {
        self.inherent.get(&(head, name)).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn trait_impls(&self, implemented: DefId, head: Option<Head>) -> &[DefId] {
        let impls = self.trait_impls.get(&(implemented, head));
        impls.map_or(&[], Vec::as_slice)
    }

    pub(crate) fn traits_with(&self, name: Name) -> &[(DefId, DefId)] {
        self.traits_with.get(&name).map_or(&[], Vec::as_slice)
    }

    /// An unreadable file prevents ruling out any project name.
    pub(crate) fn declares(&self, name: Name) -> bool {
        self.unread.any || self.declared.contains(&name)
    }

    pub(crate) fn module_of(&self, id: DefId) -> Option<ModuleId> {
        self.module_of_def.get(&id).copied()
    }

    pub(crate) fn types(&self, id: DefId) -> &DefTypes {
        if !self.has_types(id) {
            return &self.no_types;
        }
        let steps = if self.is_spent { 0 } else { usize::MAX };
        let types = &self.def(id).types;
        types.get_or_init(|| Box::new(DefTypes::new(self, id, &Work::new(steps))))
    }

    pub(crate) fn scope_of(&self, id: DefId) -> ModuleId {
        self.def(id).module
    }

    /// Skip block scopes to find the enclosing Rust module.
    pub(crate) fn enclosing_module(&self, mut id: ModuleId) -> ModuleId {
        while self.module(id).is_block {
            match self.module(id).parent {
                Some(parent) => id = parent,
                None => break,
            }
        }
        id
    }

    pub(crate) fn is_inside(&self, mut inner: ModuleId, outer: ModuleId) -> bool {
        loop {
            if inner == outer {
                return true;
            }
            match self.module(inner).parent {
                Some(parent) => inner = parent,
                None => return false,
            }
        }
    }

    fn sees(&self, from: ModuleId, reach: Reach) -> bool {
        match reach {
            Reach::Public => true,
            Reach::Within(module) => self.is_inside(from, module),
        }
    }

    fn reach(&self, id: DefId, scope: ModuleId) -> Reach {
        // Generated standard library signatures omit `pub`.
        if self.is_std(id) {
            return Reach::Public;
        }
        self.reach_of(self.item(id).visibility, id, scope)
    }

    pub(crate) fn reach_of(&self, visibility: Visibility, id: DefId, scope: ModuleId) -> Reach {
        let root = self.crates[self.module(scope).krate as usize].root;
        match visibility {
            Visibility::Public => Reach::Public,
            Visibility::Private => Reach::Within(scope),
            Visibility::Crate => Reach::Within(root),
            Visibility::Super => {
                let around = self.module(self.enclosing_module(scope));
                Reach::Within(around.parent.unwrap_or(scope))
            }
            Visibility::In(path) => {
                let (meaning, _) =
                    self.resolve_path(scope, self.ast(id), path, Meaning::default(), |_, _| ());
                match meaning.get(Space::Types) {
                    Some(Res::Module(module)) => Reach::Within(module),
                    _ => Reach::Within(root),
                }
            }
        }
    }

    pub(crate) fn in_module(&self, module: ModuleId, name: Name) -> Meaning {
        let entries = self.module(module).scope.get(&name);
        entries.map_or(Meaning::default(), |entries| entries.meaning())
    }

    pub(crate) fn inside(&self, around: Meaning, name: Name) -> Meaning {
        match around.get(Space::Types) {
            Some(Res::Module(module)) => self.in_module(module, name),
            Some(Res::Def(def)) => self.variant(def, name).unwrap_or_default(),
            _ => Meaning::default(),
        }
    }

    fn prelude(&self, krate: CrateId) -> Option<ModuleId> {
        self.preludes[match self.crates[krate as usize].edition {
            ..2018 => 0,
            2018..2021 => 1,
            2021..2024 => 2,
            _ => 3,
        }]
    }

    fn scopes_around(&self, from: ModuleId) -> ModuleList {
        let mut scopes = ModuleList::new();
        let mut scope = Some(from);
        while let Some(at) = scope {
            scopes.push(at);
            let module = self.module(at);
            scope = module.parent.filter(|_| module.is_block);
        }
        let krate = self.module(from).krate;
        // Bundled signatures and pre-2018 paths can also start at the crate root.
        if krate == STD || self.crates[krate as usize].edition < 2018 {
            scopes.push(self.crates[krate as usize].root);
        }
        scopes.extend(self.prelude(krate));
        scopes
    }

    fn extern_crate(&self, krate: CrateId, name: Name) -> Option<Res> {
        match self.crates[krate as usize].dependency(name)? {
            Some(found) => Some(Res::Module(self.crates[found as usize].root)),
            // An unreadable manifest may map this dependency to a local package.
            None if self.unread.manifests => Some(Res::Unknown),
            None => Some(Res::External),
        }
    }

    pub(crate) fn lookup(&self, from: ModuleId, name: Name) -> Meaning {
        let mut meaning = Meaning::default();
        let mut scope = Some(from);
        while let Some(at) = scope {
            meaning = meaning.or(self.in_module(at, name));
            let module = self.module(at);
            scope = module.parent.filter(|_| module.is_block);
        }
        let krate = self.module(from).krate;
        if meaning.each[0].is_none() && krate != STD {
            meaning.each[0] = self.extern_crate(krate, name);
        }
        if let Some(prelude) = self.prelude(krate) {
            meaning = meaning.or(self.in_module(prelude, name));
        }
        if meaning.each[0].is_none() {
            let text = self.names.texts().get(name.0 as usize);
            meaning.each[0] = text
                .and_then(|text| Primitive::from_name(text))
                .map(Res::Primitive);
        }
        meaning
    }

    /// Resolve the module or enum prefix and return its meaning and consumed length.
    /// `first` takes precedence over scope lookup. Remaining segments may be associated items.
    pub(crate) fn resolve_path(
        &self,
        from: ModuleId,
        ast: &Ast,
        path: PathId,
        first: Meaning,
        mut visit: impl FnMut(usize, Meaning),
    ) -> (Meaning, usize) {
        let written = &ast.paths[path as usize];
        let segments = ast.segments(path);
        let krate = self.module(from).krate;
        let edition = self.crates[krate as usize].edition;
        let mut at = 0;
        let mut meaning = Meaning::default();
        for (index, segment) in segments.iter().enumerate() {
            let next = if index == 0 {
                match segment.name {
                    // An unreadable module may claim an otherwise loose file.
                    Name::CRATE
                        if self.unread.any
                            && self.crates[krate as usize].kind == TargetKind::Loose =>
                    {
                        Meaning::everywhere(Res::Unknown)
                    }
                    Name::CRATE => Meaning::ty(Res::Module(self.crates[krate as usize].root)),
                    Name::SELF => Meaning::ty(Res::Module(self.enclosing_module(from))),
                    Name::SUPER => self.parent_module(from),
                    name if written.is_global => match self.extern_crate(krate, name) {
                        Some(found) => Meaning::ty(found),
                        None if edition < 2018 || krate == STD => {
                            self.in_module(self.crates[krate as usize].root, name)
                        }
                        None => Meaning::default(),
                    },
                    name => match self.marked_crate(name) {
                        Some(root) => Meaning::ty(Res::Module(root)),
                        None => first.or(self.lookup(from, name)),
                    },
                }
            } else {
                match meaning.get(Space::Types) {
                    Some(Res::Module(module)) => match segment.name {
                        Name::SUPER => self.parent_module(module),
                        Name::SELF => Meaning::ty(Res::Module(module)),
                        name => {
                            let found = self.in_module(module, name);
                            let is_type = self.as_type(Res::Module(module)) != Res::Module(module);
                            let module = self.module(module);
                            if found.is_empty() && module.krate == STD && !is_type {
                                // Bundled signatures omit macros and platform-specific APIs.
                                Meaning::everywhere(Res::External)
                            } else if found.is_empty() && module.has_foreign_glob {
                                Meaning::everywhere(Res::Unknown)
                            } else {
                                found
                            }
                        }
                    },
                    Some(Res::Def(def)) => match self.variant(def, segment.name) {
                        Some(variant) => variant,
                        None => break,
                    },
                    Some(res @ (Res::External | Res::Unknown)) => Meaning::everywhere(res),
                    _ => break,
                }
            };
            let disputed_by = meaning.disputed_by.and(next.disputed_by);
            meaning = Meaning {
                disputed_by,
                ..next
            };
            at = index + 1;
            visit(index, meaning);
            if meaning.is_empty() {
                break;
            }
        }
        (meaning, at)
    }

    /// Resolve `use` paths without letting the import supply its own name.
    pub(crate) fn resolve_import(
        &self,
        from: ModuleId,
        ast: &Ast,
        import: &Import,
        code: &Code<'_>,
        mut visit: impl FnMut(usize, Meaning),
    ) -> (Meaning, usize) {
        let krate = &self.crates[self.module(from).krate as usize];
        let segments = ast.segments(import.path);
        let Some(first) = segments.first() else {
            // `use *` and `use ::*`.
            return (Meaning::ty(Res::Module(krate.root)), 0);
        };
        let is_plain = !first.name.is_keyword();
        // Plain import paths are crate-relative before Rust 2018.
        let start = if krate.edition < 2018 && is_plain {
            krate.root
        } else {
            from
        };
        // Avoid resolving `use foo;` or `use log::log` through its own binding.
        if segments.len() == 1 && is_plain {
            let meaning = if import.name == first.name {
                let outer = self.extern_crate(self.module(from).krate, first.name);
                outer.map(Meaning::ty).unwrap_or_default()
            } else {
                let none = Meaning::default();
                self.resolve_path(start, ast, import.path, none, |_, _| ())
                    .0
            };
            let earlier = self.earlier_macro(from, first.name, code);
            let meaning = meaning.or(earlier.unwrap_or_default());
            visit(0, meaning);
            return (meaning, 1);
        }
        self.resolve_path(start, ast, import.path, Meaning::default(), visit)
    }

    /// A module such as `std::u32` does not shadow the primitive in type position.
    pub(crate) fn as_type(&self, res: Res) -> Res {
        match res {
            Res::Module(module) => {
                let name = self.names.text(self.module(module).name);
                Primitive::from_name(name).map_or(res, Res::Primitive)
            }
            _ => res,
        }
    }

    fn parent_module(&self, from: ModuleId) -> Meaning {
        let parent = self.module(self.enclosing_module(from)).parent;
        parent.map_or(Meaning::default(), |parent| {
            Meaning::ty(Res::Module(self.enclosing_module(parent)))
        })
    }

    fn marked_crate(&self, name: Name) -> Option<ModuleId> {
        let mark = self.names.texts().get(name.0 as usize)?;
        let mark = mark.strip_prefix(CRATE_MARK)?.parse::<u64>().ok()?;
        Some(self.crates[*self.marks.get(&mark)? as usize].root)
    }

    fn variant(&self, def: DefId, name: Name) -> Option<Meaning> {
        let number = self.variant_number(def, name, Removal::KEPT)?;
        let variant = Some(Res::Variant(def, number));
        let mut meaning = Meaning::from([variant, variant, None]);
        let others = self.variants(def, name);
        let others = others.filter(|(other, _)| *other != usize::from(number));
        meaning.disputed_by = others.fold(Removal::KEPT, |flags, (_, removal)| flags.and(removal));
        Some(meaning)
    }

    fn variants(&self, def: DefId, name: Name) -> impl Iterator<Item = (usize, Removal)> + Clone {
        let variants = match &self.item(def).data {
            ItemData::Enum { variants, .. } => &**variants,
            _ => &[],
        };
        let same = variants.iter().enumerate();
        let same = same.filter(move |(_, variant)| variant.name == name);
        same.map(|(number, variant)| (number, variant.removal))
    }

    /// Variant scan cost for the caller's work counter.
    pub(crate) fn variants_read(&self, meaning: Meaning) -> usize {
        match meaning.get(Space::Types) {
            Some(Res::Variant(def, _)) => match &self.item(def).data {
                ItemData::Enum { variants, .. } => variants.len(),
                _ => 0,
            },
            _ => 0,
        }
    }

    pub(crate) fn variant_number(&self, def: DefId, name: Name, code: Removal) -> Option<u16> {
        let number = u16::try_from(only_possible(self.variants(def, name), code)?).ok();
        number.filter(|number| *number != NO_VARIANT)
    }

    pub(crate) fn field_number(
        &self,
        def: DefId,
        variant: u16,
        name: Name,
        code: Removal,
    ) -> Option<u16> {
        let fields = match &self.item(def).data {
            ItemData::Struct { fields, .. } => fields,
            ItemData::Enum { variants, .. } => &variants.get(variant as usize)?.fields,
            _ => return None,
        };
        let same = (0_usize..).zip(fields);
        let same = same.filter(|(_, field)| field.name == name);
        let same = same.map(|(number, field)| (number, field.removal));
        let number = u16::try_from(only_possible(same, code)?).ok();
        number.filter(|number| *number != NO_VARIANT)
    }

    fn sees_member(&self, from: ModuleId, visibility: Visibility, id: DefId) -> bool {
        let declared = self.scope_of(id);
        // Relax visibility across same-package targets: shared files have only one owner here.
        self.is_std(id)
            || self.sees(from, self.reach_of(visibility, id, declared))
            || self.crate_at(from).package == self.crate_at(declared).package
                && self.module(from).krate != self.module(declared).krate
    }

    pub(crate) fn sees_field(&self, from: ModuleId, def: DefId, number: u16) -> bool {
        match &self.item(def).data {
            ItemData::Struct { fields, .. } => {
                self.sees_member(from, fields[number as usize].visibility, def)
            }
            _ => true,
        }
    }

    pub(crate) fn sees_item(&self, from: ModuleId, id: DefId) -> bool {
        self.sees_member(from, self.item(id).visibility, id)
    }

    /// Enclosing traits and trait impls are implicitly in scope. The flag marks foreign traits.
    pub(crate) fn traits_around(&self, id: Option<DefId>) -> (Vec<DefId>, bool) {
        let (mut traits, mut has_foreign) = (Vec::new(), false);
        let mut next = id;
        while let Some(at) = next {
            let around = self.def(at).container.unwrap_or(at);
            if self.is_trait(around) {
                traits.push(around);
            } else if let Some(header) = self.header(around).filter(|header| header.is_trait) {
                traits.extend(header.implemented);
                has_foreign |= header.implemented.is_none();
            }
            next = self.owner(at);
        }
        (traits, has_foreign)
    }

    pub(crate) fn is_trait_in_scope(&self, from: ModuleId, wanted: DefId) -> bool {
        let is_wanted = |res: Option<Res>| res == Some(Res::Def(wanted));
        let mut scope = Some(from);
        while let Some(at) = scope {
            let module = self.module(at);
            if module.unnamed_traits.contains(&wanted) || self.traits_in(at).contains(&wanted) {
                return true;
            }
            scope = module.parent.filter(|_| module.is_block);
        }
        let prelude = self.prelude(self.module(from).krate);
        prelude.is_some_and(|prelude| {
            is_wanted(
                self.in_module(prelude, self.item(wanted).name)
                    .get(Space::Types),
            )
        })
    }

    pub(crate) fn may_have_foreign_traits(&self, from: ModuleId) -> bool {
        let mut scope = Some(from);
        while let Some(at) = scope {
            let module = self.module(at);
            if module.has_foreign_glob || module.has_foreign_trait {
                return true;
            }
            scope = module.parent.filter(|_| module.is_block);
        }
        false
    }

    fn traits_in(&self, module: ModuleId) -> &FxHashSet<DefId> {
        let traits = &self.module(module).traits;
        traits.get_or_init(|| {
            let entries = self.module(module).scope.values();
            let types = entries.filter_map(|entries| entries.res[Space::Types as usize]);
            types
                .filter_map(|res| match res {
                    Res::Def(def) if matches!(self.item(def).data, ItemData::Trait) => Some(def),
                    _ => None,
                })
                .collect()
        })
    }

    fn place_in_text(&self, around: DefId, offset: u32) -> TextPlace {
        let mut place = TextPlace::from_slice(&[offset]);
        let mut unit = self.unit_of(around);
        loop {
            let module = self.module_of_file.get(unit.file as usize);
            let module = module.copied().flatten();
            let through = unit
                .call
                .or_else(|| module.and_then(|module| self.module(module).def));
            let Some(through) = through else {
                place.reverse();
                return place;
            };
            place.push(self.item(through).place.start);
            unit = self.unit_of(through);
        }
    }

    pub(crate) fn place_of(&self, id: DefId) -> TextPlace {
        self.place_in_text(id, self.item(id).place.start)
    }

    /// Search preceding `macro_rules!` declarations from the innermost scope outward.
    fn earlier_macro(&self, from: ModuleId, name: Name, code: &Code<'_>) -> Option<Meaning> {
        /// Bound the backward scan per scope and spelling.
        const MAX_SAME: usize = 64;

        let mut kept = None;
        let mut removed = smallvec::SmallVec::<[(DefId, Removal); 2]>::new();
        let mut place = None;
        let mut scope = Some(from);
        while let Some(at) = scope {
            let module = self.module(at);
            scope = module.parent;
            code.work.spend(1);
            let Some(defs) = module.macros.get(&name) else {
                continue;
            };
            let place = place.get_or_insert_with(|| self.place_in_text(code.place.0, code.place.1));
            if !code
                .work
                .spend(place.len() * (2 + defs.len().ilog2() as usize))
            {
                return Some(Meaning::everywhere(Res::Unknown));
            }
            let earlier = defs.partition_point(|id| self.place_of(*id) < *place);
            for id in defs[..earlier].iter().rev().take(MAX_SAME) {
                match self.def(*id).removal {
                    Removal::KEPT => kept = kept.or(Some(*id)),
                    removal => removed.push((*id, removal)),
                }
            }
        }
        if kept.is_none() && removed.is_empty() {
            return None;
        }
        let only = kept.or_else(|| only_possible(removed.iter().copied(), code.removal));
        let mut meaning = Meaning::from([None, None, Some(only.map_or(Res::Unknown, Res::Def))]);
        if kept.is_some() {
            let flags = removed.iter().map(|(_, removal)| *removal);
            meaning.disputed_by = flags.fold(Removal::KEPT, Removal::and);
        }
        Some(meaning)
    }

    /// Single-segment macro calls prefer textual scope over path lookup.
    pub(crate) fn find_macro(
        &self,
        from: ModuleId,
        ast: &Ast,
        path: PathId,
        code: &Code<'_>,
    ) -> Option<Res> {
        let earlier = match ast.segments(path) {
            [only] => self.earlier_macro(from, only.name, code),
            _ => None,
        };
        let meaning = earlier.unwrap_or_else(|| {
            self.resolve_path(from, ast, path, Meaning::default(), |_, _| ())
                .0
        });
        meaning.seen_by(code.removal).get(Space::Macros)
    }

    /// Unknown `cfg` conditions are potentially active.
    pub(crate) fn holds(&self, module: ModuleId, condition: &str) -> bool {
        self.removal(module, Some(condition)).is_kept()
    }

    pub(crate) fn removal(&self, module: ModuleId, conditions: Option<&str>) -> Removal {
        let lines = conditions.into_iter().flat_map(str::lines);
        let removals = lines.map(|condition| cfg::removal(condition, self.flags(module)));
        removals.fold(Removal::KEPT, Removal::and)
    }

    fn flags(&self, module: ModuleId) -> &Flags {
        let krate = &self.crates[self.module(module).krate as usize];
        let package = self.workspace.packages.get(krate.package);
        package.map_or(&self.no_flags, |package| &package.flags)
    }

    fn code_of_call<'w>(&self, call: DefId, work: &'w Work) -> Code<'w> {
        Code {
            removal: self.def(call).removal,
            place: (call, self.item(call).place.start),
            work,
        }
    }

    /// Expand a local item macro or approximate a recognized external invocation.
    pub(crate) fn expand_call(
        &self,
        module: ModuleId,
        call: DefId,
        work: &Work,
    ) -> Option<Snippet> {
        let ItemData::MacroCall { path, arguments } = &self.item(call).data else {
            return None;
        };
        if self.unit_of(call).depth == MAX_MACRO_DEPTH {
            return None;
        }
        let ast = self.ast(call);
        let arguments = tokenize(&arguments.text, &arguments.origin);
        let arguments = inside(&arguments);
        // Even an empty expansion allocates a unit.
        if !work.spend((arguments.len() + 20) * PARSE_COST) {
            return None;
        }
        let code = self.code_of_call(call, work);
        if let Some(Res::Def(definition)) = self.find_macro(module, ast, *path, &code) {
            let mut snippet = None;
            self.expand_macro(definition, arguments, work, |expansion| {
                if let Expansion::Tokens(tokens) = expansion {
                    snippet = Some(write_tokens(&tokens, "", ""));
                }
            });
            return snippet;
        }
        let name = ast
            .segments(*path)
            .last()
            .map(|last| self.names.text(last.name));
        let holds = |condition: &str| self.holds(module, condition);
        let snippet = foreign_item_macro(name.unwrap_or(""), arguments, holds)?;
        // Charge generated bytes too: `bitflags!` can amplify small inputs.
        if !work.spend(snippet.text.len() * 4) {
            return None;
        }
        // Accept inferred external declarations only if they parse as items.
        let has_error = parse(self.dialect.grammar, &snippet.text)?
            .root_node()
            .has_error();
        (!has_error).then_some(snippet)
    }

    /// Original file unit followed by its item expansions.
    pub(crate) fn units_in_file(&self, file: FileId) -> Vec<UnitItems> {
        let expanded = self.expanded_units.get(&file);
        let units = std::iter::once(file + 1).chain(expanded.into_iter().flatten().copied());
        let units = units.map(|unit| {
            let unit = &self.units[unit as usize];
            UnitItems {
                call: unit.call,
                items: unit.first..unit.first + unit.items.items.len() as u32,
            }
        });
        units.collect()
    }

    pub(crate) fn expand_macro<'a>(
        &self,
        definition: DefId,
        arguments: &[Token<'a>],
        work: &Work,
        run: impl FnOnce(Expansion<'_>),
    ) {
        let ItemData::MacroRules { rules, .. } = &self.item(definition).data else {
            return;
        };
        let krate = self.crate_at(self.def(definition).module);
        let mark = format!("{CRATE_MARK}{}", krate.mark);
        let macro_crate = MacroCrate {
            name: &mark,
            edition: krate.edition,
            is_rattle: self.dialect.extension == ".rt",
        };
        if !work.spend(rules.text.len() / 4) {
            return;
        }
        let rules = tokenize(&rules.text, &rules.origin);
        if let Some(expansion) = expand(inside(&rules), arguments, macro_crate, work) {
            run(expansion);
        }
    }
}

// Crate ownership, module discovery and import propagation.

impl Builder<'_> {
    fn add_file(&mut self, file: FileId, mut items: FileItems) {
        items.rename(&mut self.project.names);
        self.add_unit(file, items, 0, None);
    }

    fn add_unit(&mut self, file: FileId, items: FileItems, depth: u8, call: Option<DefId>) -> u32 {
        let project = &mut self.project;
        let unit = project.units.len() as u32;
        let first = project.defs.len() as u32;
        project.declared.extend(&items.mentioned);
        for _ in &items.items {
            project.defs.push(Def {
                unit,
                module: ModuleId(0),
                container: None,
                removal: Removal::KEPT,
                types: OnceLock::new(),
            });
        }
        project.units.push(Unit {
            file,
            first,
            items,
            depth,
            call,
        });
        unit
    }

    fn add_module(&mut self, mut module: Module) -> ModuleId {
        let around = module.parent.map(|parent| self.project.module(parent));
        module.depth = around.map_or(0, |around| around.depth + 1);
        self.project.modules.push(module);
        self.changes.push(Vec::new());
        self.changed_at.push(self.now);
        ModuleId(self.project.modules.len() as u32 - 1)
    }

    fn add_root(&mut self, krate: CrateId, file: Option<FileId>) -> ModuleId {
        self.add_module(Module::new(krate, None, None, Name::NONE, file))
    }

    fn add_crates(&mut self) {
        let library = |name: &str, root| Crate {
            name: name.to_owned(),
            package: usize::MAX,
            kind: TargetKind::Lib,
            edition: 2021,
            root,
            has_macro_imports: false,
            mark: 0,
            library: None,
            dependencies: Arc::default(),
        };
        let root = self.add_root(STD, None);
        self.project.crates.push(library("std", root));
        self.collect(0, root, "".into(), None, Removal::KEPT);
        for (name, module) in [("core", "core_crate"), ("alloc", "alloc_crate")] {
            let module = self.project.names.get(module);
            let found = module.and_then(|module| {
                let meaning = self.project.in_module(root, module);
                meaning.get(Space::Types)
            });
            let Some(Res::Module(root)) = found else {
                unreachable!("the standard library has a module for `{name}`");
            };
            self.project.crates.push(library(name, root));
        }

        let targets = self.project.workspace.targets.clone();
        let mut library_of = FxHashMap::default();
        for target in &targets {
            let number = self.add_crate(target);
            if target.kind == TargetKind::Lib {
                library_of.insert(target.package, number);
            }
        }
        self.library_of = library_of;
        let crates = self.project.crates.len();
        for number in FIRST..crates {
            self.link_dependencies(number);
        }
        for krate in &self.project.crates[FIRST..] {
            if let Some(name) = self.project.names.get(&krate.name) {
                self.project.declared.insert(name);
            }
        }
        // Assign shared files to library targets before other targets claim them.
        let mut order = (FIRST..crates).collect::<Vec<_>>();
        order.sort_by_key(|number| (self.project.crates[*number].kind, *number));
        for number in order {
            let root = self.project.crates[number].root;
            if let Some(file) = self.project.module(root).file {
                self.load_file(file, &targets[number - FIRST].root, root, Removal::KEPT);
            }
        }
    }

    fn add_crate(&mut self, target: &Target) -> CrateId {
        let number = self.project.crates.len() as CrateId;
        let file = self.file_numbers.get(&target.root).copied();
        let root = self.add_root(number, file);
        let package = self.project.workspace.packages.get(target.package);
        let mut mark = Mixer::new(target.kind as u64);
        mark.bytes(target.root.as_bytes());
        let mark = mark.finish();
        self.project.marks.insert(mark, number);
        // Intern `$crate` markers before body resolution freezes the shared name table.
        self.project.names.intern(&format!("{CRATE_MARK}{mark}"));
        self.project.crates.push(Crate {
            name: target.name.clone(),
            package: target.package,
            kind: target.kind,
            edition: package.map_or(2021, |package| package.edition),
            root,
            has_macro_imports: false,
            mark,
            library: None,
            dependencies: Arc::default(),
        });
        number
    }

    fn link_dependencies(&mut self, number: usize) {
        let (project, library_of) = (&mut self.project, &self.library_of);
        let (package, kind) = (project.crates[number].package, project.crates[number].kind);
        let same = self.dependencies_of.entry(package);
        let linked = same.or_insert_with(|| {
            let mut linked = Dependencies::default();
            if project.workspace.implicit_rust_deps {
                for (name, found) in [(Name::STD, STD), (Name::CORE, CORE), (Name::ALLOC, ALLOC)] {
                    linked.insert(name, Some(found));
                }
                for name in ["proc_macro", "test"] {
                    linked.insert(project.names.intern(name), None);
                }
            }
            let package = project.workspace.packages.get(package);
            for (name, dependency) in package.into_iter().flat_map(|own| &own.dependencies) {
                let found = match dependency {
                    Dependency::Package(package) => library_of.get(package).copied(),
                    Dependency::External => None,
                };
                linked.insert(project.names.intern(name), found);
            }
            linked.into()
        });
        project.crates[number].dependencies = Arc::clone(linked);
        if kind != TargetKind::Lib
            && let Some(library) = library_of.get(&package).copied()
        {
            let name = &project.crates[library as usize].name;
            let name = project.names.intern(name);
            project.crates[number].library = Some((name, library));
        }
    }

    /// Treat unclaimed source files as standalone crates.
    fn add_loose_files(&mut self) {
        for file in 0..self.project.files.len() as FileId {
            if self.project.module_of_file[file as usize].is_some() {
                continue;
            }
            let path = self.project.files[file as usize].clone();
            let packages = self.project.workspace.packages.iter().enumerate();
            let around = packages
                .filter(|(_, package)| {
                    package.directory.is_empty()
                        || path
                            .strip_prefix(&package.directory)
                            .is_some_and(|rest| rest.starts_with('/'))
                })
                .max_by_key(|(_, package)| package.directory.len());
            let name = file_name(&path)
                .trim_end_matches(self.project.dialect.extension)
                .replace('-', "_");
            let target = Target {
                kind: TargetKind::Loose,
                name,
                root: path.clone(),
                package: around.map_or(usize::MAX, |(number, _)| number),
            };
            let number = self.add_crate(&target);
            // Proximity to a standalone rule does not establish membership in it.
            if self.project.workspace.implicit_rust_deps {
                self.link_dependencies(number as usize);
            }
            let root = self.project.crates[number as usize].root;
            self.load_file(file, &path, root, Removal::KEPT);
        }
    }

    fn load_file(&mut self, file: FileId, path: &str, module: ModuleId, removal: Removal) {
        if self.project.module_of_file[file as usize].is_some() {
            return;
        }
        self.project.module_of_file[file as usize] = Some(module);
        // Resolve child modules beside the link, but keep the one indexed source's identity.
        if path != self.project.files[file as usize] {
            self.linked_paths.insert(file, path.to_owned());
        }
        let is_root = self.project.module(module).parent.is_none();
        let name = file_name(path);
        let extension = self.project.dialect.extension;
        let directory = if is_root || name.strip_suffix(extension) == Some("mod") {
            parent(path).to_owned()
        } else {
            path.trim_end_matches(extension).to_owned()
        };
        self.project.modules[module.0 as usize].directory = directory.as_str().into();
        let condition = self.project.units[file as usize + 1].items.cfg.as_deref();
        let removal = removal.and(self.project.removal(module, condition));
        self.collect(file + 1, module, directory.into(), None, removal);
    }

    fn apply_conditions(&mut self, id: DefId, scope: ModuleId) {
        let conditions = self.project.item(id).conditions.iter();
        let removals =
            conditions.map(|(_, condition)| self.project.removal(scope, Some(condition)));
        let removals = removals.collect::<Vec<_>>();
        let unit = self.project.def(id).unit;
        let unit = &mut self.project.units[unit as usize];
        let item = &mut unit.items.items[(id.0 - unit.first) as usize];
        item.apply_conditions(&removals, &mut self.project.names);
    }

    /// Collect one unit in its enclosing scope. Expansions inherit the call's trait or impl.
    fn collect(
        &mut self,
        unit: u32,
        module: ModuleId,
        directory: Rc<str>,
        outer: Option<DefId>,
        removal: Removal,
    ) {
        let first = self.project.units[unit as usize].first;
        let count = self.project.units[unit as usize].items.items.len() as u32;
        let mut inner =
            FxHashMap::<ItemIndex, (ModuleId, Rc<str>, Option<DefId>, Removal)>::default();
        for index in 0..count {
            let id = DefId(first + index);
            let item = &self.project.units[unit as usize].items.items[index as usize];
            let around = item.parent.and_then(|parent| inner.get(&parent));
            let (scope, directory, container, removal) = match around {
                Some(around) => around.clone(),
                None if item.parent.is_none() => (module, directory.clone(), outer, removal),
                None => (module, directory.clone(), None, removal),
            };
            let removal = removal.and(self.project.removal(scope, item.cfg.as_deref()));
            if !item.conditions.is_empty() {
                self.apply_conditions(id, scope);
            }
            let reach = self.project.reach(id, scope);
            let item = &self.project.units[unit as usize].items.items[index as usize];
            let (name, is_macro_use) = (item.name, item.is_macro_use);
            let def = &mut self.project.defs[id.0 as usize];
            def.module = scope;
            def.container = container;
            def.removal = removal;

            let item = &self.project.units[unit as usize].items.items[index as usize];
            if let ItemData::MacroCall { .. } = item.data {
                self.calls.push((scope, id));
                continue;
            }
            if let Some(container) = container {
                self.project.members.entry(container).or_default().push(id);
                if unit != 0 {
                    self.project.declared.insert(name);
                }
                continue;
            }
            let item = &self.project.units[unit as usize].items.items[index as usize];
            let only_type = Meaning::ty(Res::Def(id));
            let only_value = Meaning::from([None, Some(Res::Def(id)), None]);
            let meaning = match &item.data {
                ItemData::Module { is_inline, paths } => {
                    let written = self.project.names.text(name).to_owned();
                    let is_inline = *is_inline;
                    let holds = |condition: &str| self.project.holds(scope, condition);
                    let path = paths.iter().find(|(condition, _)| holds(condition));
                    let path = path.map(|(_, path)| path.clone());
                    let target = self.open_module(
                        id,
                        scope,
                        name,
                        &written,
                        &directory,
                        is_inline,
                        path.as_deref(),
                        is_macro_use,
                        removal,
                    );
                    if is_inline {
                        let directory = match path {
                            Some(path) => join(&directory, &path),
                            None => join(&directory, &written),
                        };
                        let module = &mut self.project.modules[target.0 as usize];
                        module.directory = directory.as_str().into();
                        inner.insert(index, (target, directory.into(), None, removal));
                    }
                    self.project.module_of_def.insert(id, target);
                    Meaning::ty(Res::Module(target))
                }
                ItemData::Block => {
                    let krate = self.project.module(scope).krate;
                    let mut block = Module::new(krate, Some(scope), Some(id), Name::NONE, None);
                    block.is_block = true;
                    let block = self.add_module(block);
                    self.project.module_of_def.insert(id, block);
                    inner.insert(index, (block, directory, None, removal));
                    continue;
                }
                ItemData::Struct { shape, fields, .. } => {
                    if unit != 0 {
                        let names = fields.iter().map(|field| field.name);
                        self.project.declared.extend(names);
                    }
                    match shape {
                        Shape::Named => only_type,
                        _ => Meaning::from([Some(Res::Def(id)), Some(Res::Def(id)), None]),
                    }
                }
                ItemData::Enum { variants, .. } => {
                    if unit != 0 {
                        for variant in variants {
                            let names = variant.fields.iter().map(|field| field.name);
                            self.project.declared.extend(names.chain([variant.name]));
                        }
                    }
                    only_type
                }
                ItemData::Alias { .. } => only_type,
                ItemData::Trait => {
                    inner.insert(index, (scope, directory, Some(id), removal));
                    only_type
                }
                ItemData::Impl { .. } => {
                    inner.insert(index, (scope, directory, Some(id), removal));
                    continue;
                }
                ItemData::Function { .. } if item.macro_name != Name::NONE => {
                    let macro_name = item.macro_name;
                    let meaning = Meaning::from([None, None, Some(Res::Def(id))]);
                    self.project.declared.insert(macro_name);
                    self.declare(scope, macro_name, meaning, reach, removal, RANK_EXPLICIT);
                    only_value
                }
                ItemData::Function { .. } | ItemData::Const(_) | ItemData::Static(_) => only_value,
                ItemData::Use(imports) => {
                    let count = imports.len() as u32;
                    let flags = self.project.flags(scope);
                    let mut conditions = item.cfg.as_deref().into_iter().flat_map(str::lines);
                    let is_unsure =
                        conditions.any(|condition| cfg::holds(condition, flags).is_none());
                    self.imports.extend((0..count).map(|index| PendingImport {
                        module: scope,
                        def: id,
                        index,
                        is_unsure,
                        copied: None,
                        read: None,
                        is_empty: false,
                    }));
                    continue;
                }
                ItemData::ExternCrate { name } => {
                    let krate = self.project.module(scope).krate;
                    if is_macro_use {
                        self.project.crates[krate as usize].has_macro_imports = true;
                    }
                    let found = self.project.extern_crate(krate, *name);
                    let missing = if self.project.workspace.implicit_rust_deps {
                        Res::External
                    } else {
                        Res::Unknown
                    };
                    Meaning::ty(found.unwrap_or(missing))
                }
                ItemData::Macro => Meaning::from([None, None, Some(Res::Def(id))]),
                ItemData::MacroRules { is_exported, .. } => {
                    let is_exported = *is_exported;
                    let place = self.project.place_of(id);
                    let mut around = Some(scope);
                    while let Some(at) = around {
                        let defs = self.project.module(at).macros.get(&name);
                        let steps = 2 + defs.map_or(0, |defs| defs.len().ilog2() as usize);
                        if !self.work.spend(place.len() * steps) {
                            break;
                        }
                        let earlier = defs.map_or(0, |defs| {
                            defs.partition_point(|other| self.project.place_of(*other) < place)
                        });
                        let module = &mut self.project.modules[at.0 as usize];
                        module.macros.entry(name).or_default().insert(earlier, id);
                        around = module.parent.filter(|_| module.is_macro_use);
                    }
                    if is_exported {
                        let krate = self.project.module(scope).krate;
                        let root = self.project.crates[krate as usize].root;
                        let meaning = Meaning::from([None, None, Some(Res::Def(id))]);
                        self.declare(root, name, meaning, Reach::Public, removal, RANK_EXPLICIT);
                    }
                    self.project.declared.insert(name);
                    continue;
                }
                ItemData::MacroCall { .. } => continue,
            };
            if unit != 0 && name != Name::NONE {
                self.project.declared.insert(name);
            }
            self.declare(scope, name, meaning, reach, removal, RANK_EXPLICIT);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open_module(
        &mut self,
        def: DefId,
        scope: ModuleId,
        name: Name,
        written: &str,
        directory: &str,
        is_inline: bool,
        path: Option<&str>,
        is_macro_use: bool,
        removal: Removal,
    ) -> ModuleId {
        let krate = self.project.module(scope).krate;
        let new = |file| Module {
            is_macro_use,
            ..Module::new(krate, Some(scope), Some(def), name, file)
        };
        // Charge retained path bytes per module.
        self.work.spend(directory.len());
        if is_inline || self.project.module(scope).depth >= MAX_MODULE_DEPTH {
            return self.add_module(new(None));
        }
        let extension = self.project.dialect.extension;
        let candidates = match path {
            // Explicit paths are relative to the source file, not its child module directory.
            Some(path) => {
                let file = self.project.file_of(def);
                let base = self
                    .linked_paths
                    .get(&file)
                    .or_else(|| self.project.files.get(file as usize))
                    .map(|file| parent(file));
                let is_nested = self.project.item(def).parent.is_some();
                let base = if is_nested {
                    directory
                } else {
                    base.unwrap_or("")
                };
                vec![join(base, path)]
            }
            None => vec![
                join(directory, &format!("{written}{extension}")),
                join(directory, &format!("{written}/mod{extension}")),
            ],
        };
        let mut matches = candidates
            .iter()
            .filter_map(|path| Some((*self.file_numbers.get(path)?, path)));
        let found = matches
            .next()
            .filter(|_| extension == ".rs" || matches.next().is_none());
        // Multiple targets can include a file, but resolution assigns it one module.
        let file = found.map(|(file, _)| file);
        if let Some(existing) = file.and_then(|file| self.project.module_of_file[file as usize]) {
            return existing;
        }
        let module = self.add_module(new(file));
        if let Some((file, path)) = found {
            self.load_file(file, path, module, removal);
        }
        module
    }

    /// Merge ranked bindings and notify dependent imports only on change.
    fn declare(
        &mut self,
        module: ModuleId,
        name: Name,
        meaning: Meaning,
        reach: Reach,
        removal: Removal,
        rank: u8,
    ) -> bool {
        let rank = rank + if removal.is_kept() { RANK_ACTIVE } else { 0 };
        let scope = &mut self.project.modules[module.0 as usize].scope;
        let entries = scope.entry(name).or_default();
        let mut has_changed = false;
        for space in SPACES {
            let Some(res) = meaning.get(space) else {
                continue;
            };
            let mut entry = Entry {
                res,
                reach,
                rank,
                removal,
                disputed_by: meaning.disputed_by,
            };
            let old = entries.get(space);
            if let Some(old) = old {
                let is_twin = old.res != res && (old.rank ^ rank) & RANK_ACTIVE != 0;
                entry.disputed_by = entry.disputed_by.and(old.disputed_by);
                if is_twin {
                    entry.disputed_by = entry.disputed_by.and(old.removal).and(removal);
                }
                if old.rank >= rank {
                    (entry.res, entry.rank, entry.removal) = (old.res, old.rank, old.removal);
                    if old.rank != rank || old.res != res || reach != Reach::Public {
                        entry.reach = old.reach;
                    }
                    // Equal-rank conflicts stay open, except that an unresolved glob
                    // cannot displace a known binding.
                    let is_known = res != Res::Unknown || rank & RANK_EXPLICIT != 0;
                    if old.rank == rank && old.res != res && is_known {
                        entry.res = Res::Unknown;
                    }
                }
            }
            if old != Some(entry) {
                has_changed = true;
                entries.set(space, entry);
            }
        }
        if has_changed {
            self.changes[module.0 as usize].push(name);
            self.touch(module);
        }
        has_changed
    }

    fn touch(&mut self, module: ModuleId) {
        self.now += 1;
        self.changed_at[module.0 as usize] = self.now;
    }

    fn mark(&mut self, id: ModuleId, flag: impl Fn(&mut Module) -> &mut bool) -> bool {
        let is_new = !std::mem::replace(flag(&mut self.project.modules[id.0 as usize]), true);
        if is_new {
            self.touch(id);
        }
        is_new
    }

    fn fill_scopes(&mut self) {
        for (slot, edition) in ["rust_2015", "rust_2018", "rust_2021", "rust_2024"]
            .iter()
            .enumerate()
        {
            let root = self.project.crates[0].root;
            let find = |module: ModuleId, name: &str| {
                let name = self.project.names.get(name)?;
                match self.project.in_module(module, name).get(Space::Types)? {
                    Res::Module(module) => Some(module),
                    _ => None,
                }
            };
            self.project.preludes[slot] =
                find(root, "prelude").and_then(|prelude| find(prelude, edition));
        }
        self.expand_all();
        // Macro-generated `mod` items can claim otherwise loose files.
        self.add_loose_files();
        self.expand_all();
        self.open_unread();
        // Reserve unresolved imports, then propagate the resulting uncertainty.
        self.resolve_imports(true);
        while self.resolve_imports(false) {}
        debug_assert!(
            !self.has_missed_import(),
            "an import was not resolved again"
        );
    }

    /// Verify convergence with the import dependency cache disabled.
    fn has_missed_import(&mut self) -> bool {
        for pending in &mut self.imports {
            pending.read = None;
        }
        self.resolve_imports(false)
    }

    /// Reserve likely declarations from opaque macro arguments without overriding
    /// explicit project declarations.
    fn open_unread(&mut self) {
        for (module, def) in std::mem::take(&mut self.unread) {
            let ItemData::MacroCall { path, arguments } = &self.project.item(def).data else {
                continue;
            };
            let last = self.project.ast(def).segments(*path).last();
            let macro_name = last.map_or("", |last| self.project.names.text(last.name));
            let only_checks = ["assert", "const_assert", "compile_error"];
            let only_checks = only_checks.iter().any(|name| macro_name.starts_with(name));
            let tokens = tokenize(&arguments.text, &arguments.origin);
            let is_name = |(_, token): &(usize, &Token<'_>)| token.kind == TokenKind::Ident;
            let names = tokens.iter().enumerate().filter(is_name);
            let names = names.map(|(at, token)| {
                let name = token.text.strip_prefix("r#").unwrap_or(token.text);
                (
                    name.to_owned(),
                    !only_checks && can_be_declared(&tokens, at),
                )
            });
            let names = names.collect::<Vec<_>>();
            let container = self.project.def(def).container;
            let removal = self.project.def(def).removal;
            for (name, can_be_declared) in names {
                let name = self.project.names.intern(&name);
                self.project.declared.insert(name);
                let meaning = Meaning::everywhere(Res::Unknown);
                match container {
                    _ if !can_be_declared => {}
                    Some(container) => self.unread_members.push((container, name, def)),
                    None => {
                        let rank = RANK_OUTSIDE;
                        self.declare(module, name, meaning, Reach::Public, removal, rank);
                    }
                }
            }
        }
    }

    fn expand_all(&mut self) {
        loop {
            while self.resolve_imports(false) {}
            if !self.expand_items(true) && !self.expand_items(false) {
                break;
            }
        }
    }

    /// Request another pass only if bindings changed and work remains.
    fn resolve_imports(&mut self, is_last: bool) -> bool {
        let mut has_changed = false;
        let mut imports = std::mem::take(&mut self.imports);
        for pending in &mut imports {
            if !self.work.spend(1) {
                break;
            }
            // Revisit cached misses on the final pass to reserve unresolved names.
            if !(is_last && pending.is_empty)
                && let Some((time, modules)) = &pending.read
                && modules
                    .iter()
                    .all(|module| self.changed_at[module.0 as usize] <= *time)
            {
                continue;
            }
            let item = self.project.item(pending.def);
            let ItemData::Use(list) = &item.data else {
                continue;
            };
            let import: &Import = &list[pending.index as usize];
            let ast = self.project.ast(pending.def);
            let (name, is_glob) = (import.name, import.is_glob);
            let segments = ast.segments(import.path).len();
            if !self.work.spend(segments) {
                break;
            }
            let removal = self.project.def(pending.def).removal;
            let module = pending.module;
            let reach = self.project.reach(pending.def, module);
            let code = Code {
                removal,
                place: (pending.def, item.place.start),
                work: self.work,
            };
            let mut read = self.project.scopes_around(module);
            let (mut meaning, understood) =
                self.project
                    .resolve_import(module, ast, import, &code, |_, meaning| {
                        if let Some(Res::Module(module)) = meaning.get(Space::Types) {
                            read.push(module);
                        }
                    });
            if understood < segments {
                meaning = Meaning::default();
            }
            // Scope timestamps do not track textual macro lookup or `pub(in ...)` paths.
            let can_be_macro =
                matches!(ast.segments(import.path), [only] if !only.name.is_keyword());
            let has_time = !can_be_macro && !matches!(item.visibility, Visibility::In(_));
            pending.read = has_time.then_some((self.now, read));
            pending.is_empty = meaning.is_empty();
            self.work.spend(self.project.variants_read(meaning));
            if is_glob {
                has_changed |= match meaning.get(Space::Types) {
                    Some(Res::Module(source)) => {
                        let copied = pending
                            .copied
                            .filter(|(res, _)| *res == Res::Module(source));
                        let copied = copied.map_or(0, |(_, copied)| copied);
                        // Snapshot the cursor before copying: cycles may append new changes.
                        let length = self.changes[source.0 as usize].len();
                        pending.copied = Some((Res::Module(source), length));
                        self.copy_scope(source, copied, module, reach, removal)
                    }
                    Some(res @ Res::Def(def)) => {
                        let is_new =
                            pending.copied.replace((res, 0)).map(|(res, _)| res) != Some(res);
                        is_new && self.copy_variants(def, module, reach, removal)
                    }
                    Some(Res::External | Res::Unknown) => {
                        self.mark(module, |module| &mut module.has_foreign_glob)
                    }
                    _ => false,
                };
                continue;
            }
            if meaning.is_empty() {
                if !is_last {
                    continue;
                }
                meaning = Meaning::everywhere(Res::Unknown);
            }
            let res = meaning.get(Space::Types);
            if matches!(res, Some(Res::External | Res::Unknown)) {
                let last = ast.segments(import.path).last();
                let is_trait = name == Name::UNDERSCORE
                    || last.is_some_and(|last| self.project.names.text(last.name).ends_with("Ext"));
                if is_trait {
                    self.mark(module, |module| &mut module.has_foreign_trait);
                }
            }
            if name == Name::UNDERSCORE {
                if let Some(Res::Def(def)) = res {
                    let traits = &mut self.project.modules[module.0 as usize].unnamed_traits;
                    self.work.spend(traits.len() / 4);
                    if !traits.contains(&def) {
                        traits.push(def);
                        self.touch(module);
                        has_changed = true;
                    }
                }
                continue;
            }
            // Build-script conditions can make an external import replace a local declaration.
            let is_outside =
                matches!(res, Some(Res::External | Res::Unknown)) && !pending.is_unsure;
            let rank = if is_outside {
                RANK_OUTSIDE
            } else {
                RANK_EXPLICIT
            };
            has_changed |= self.declare(module, name, meaning, reach, removal, rank);
        }
        self.imports = imports;
        has_changed && !self.work.is_spent()
    }

    /// Propagate only changes since the glob's previous source cursor.
    fn copy_scope(
        &mut self,
        source: ModuleId,
        copied: usize,
        target: ModuleId,
        reach: Reach,
        removal: Removal,
    ) -> bool {
        if source == target {
            return false;
        }
        let mut has_changed = false;
        if self.project.module(source).has_foreign_glob {
            has_changed |= self.mark(target, |target| &mut target.has_foreign_glob);
        }
        if self.project.module(source).has_foreign_trait {
            has_changed |= self.mark(target, |target| &mut target.has_foreign_trait);
        }
        let mut names = self.changes[source.0 as usize][copied..].to_vec();
        names.sort_unstable();
        names.dedup();
        if !self.work.spend(COPY_COST * names.len()) {
            return false;
        }
        for name in names {
            let entries = self.project.module(source).scope[&name].clone();
            for (space, entry) in entries.iter() {
                if !self.project.sees(target, entry.reach) {
                    continue;
                }
                let mut meaning = Meaning {
                    disputed_by: entry.disputed_by,
                    ..Meaning::default()
                };
                meaning.each[space as usize] = Some(entry.res);
                let removal = removal.and(entry.removal);
                has_changed |= self.declare(target, name, meaning, reach, removal, RANK_GLOB);
            }
        }
        let traits = self.project.module(source).unnamed_traits.clone();
        for def in traits {
            let own = &mut self.project.modules[target.0 as usize].unnamed_traits;
            if !self.work.spend(1 + own.len() / 4) {
                return false;
            }
            if !own.contains(&def) {
                own.push(def);
                self.touch(target);
                has_changed = true;
            }
        }
        has_changed
    }

    fn copy_variants(
        &mut self,
        def: DefId,
        target: ModuleId,
        reach: Reach,
        removal: Removal,
    ) -> bool {
        let ItemData::Enum { variants, .. } = &self.project.item(def).data else {
            return false;
        };
        if !self.work.spend(COPY_COST * variants.len()) {
            return false;
        }
        let names = variants
            .iter()
            .map(|variant| (variant.name, removal.and(variant.removal)))
            .collect::<Vec<_>>();
        let mut has_changed = false;
        for (number, (name, removal)) in (0..NO_VARIANT).zip(names) {
            let variant = Some(Res::Variant(def, number));
            let meaning = Meaning::from([variant, variant, None]);
            has_changed |= self.declare(target, name, meaning, reach, removal, RANK_GLOB);
        }
        has_changed
    }

    /// Defer unresolved calls until known expansions stop introducing macros.
    fn expand_items(&mut self, only_known: bool) -> bool {
        let calls = std::mem::take(&mut self.calls);
        self.work.spend(calls.len());
        let mut has_changed = false;
        for (module, def) in calls {
            let file = self.project.file_of(def);
            let limit = self.project.dialect.max_item_expansions_per_file;
            if self
                .project
                .expanded_units
                .get(&file)
                .is_some_and(|units| units.len() >= limit)
            {
                self.unread.push((module, def));
                continue;
            }
            let item = self.project.item(def);
            if let ItemData::MacroCall { path, .. } = &item.data
                && only_known
                && let ast = self.project.ast(def)
                && let code = self.project.code_of_call(def, self.work)
                && let found = self.project.find_macro(module, ast, *path, &code)
                && !matches!(found, Some(Res::Def(_)))
            {
                self.calls.push((module, def));
                continue;
            }
            let depth = self.project.unit_of(def).depth;
            let snippet = self.project.expand_call(module, def, self.work);
            let items = snippet.and_then(|snippet| {
                let tree = parse(self.project.dialect.grammar, &snippet.text)?;
                Some(read_items(tree.root_node(), &snippet.text, &snippet.origin))
            });
            let Some(mut items) = items.filter(|items| !items.items.is_empty()) else {
                self.unread.push((module, def));
                continue;
            };
            items.rename(&mut self.project.names);
            let removal = self.project.def(def).removal;
            let directory = self.project.module(module).directory.as_ref().into();
            let unit = self.add_unit(file, items, depth + 1, Some(def));
            self.project
                .expanded_units
                .entry(file)
                .or_default()
                .push(unit);
            let container = self.project.def(def).container;
            self.collect(unit, module, directory, container, removal);
            has_changed = true;
        }
        has_changed
    }
}

/// Exclude apparent path, type and call uses from possible macro-generated declarations.
fn can_be_declared(tokens: &[Token<'_>], at: usize) -> bool {
    let before = at.checked_sub(1).map_or("", |before| tokens[before].text);
    let after = tokens.get(at + 1).map_or("", |after| after.text);
    matches!(before, "fn" | "struct" | "enum" | "static" | "const")
        || !matches!(before, "::" | "." | ":" | "<" | "&" | "->" | "=" | "'")
            && !matches!(after, "::" | "." | "!" | "(")
}

pub(crate) fn is_std_derive(name: &str) -> bool {
    matches!(
        name,
        "Clone" | "Copy" | "Debug" | "Default" | "PartialEq" | "Eq" | "PartialOrd" | "Ord" | "Hash"
    )
}

/// Approximate documented external item macros without executing them.
fn foreign_item_macro(
    name: &str,
    arguments: &[Token<'_>],
    holds: impl Fn(&str) -> bool,
) -> Option<Snippet> {
    match name {
        "cfg_if" => {
            // `if #[cfg(..)] { .. } else if #[cfg(..)] { .. } else { .. }`
            let mut is_taken = true;
            let mut at = 0;
            while at < arguments.len() {
                let token = &arguments[at];
                let end = at + token.length as usize;
                if token.text == "[" {
                    let group = arguments.get(at + 2)?;
                    let from = at + 3;
                    let to = (at + 2 + group.length as usize).min(arguments.len());
                    let condition = arguments.get(from..to)?.iter().map(|token| token.text);
                    is_taken = holds(&condition.collect::<Vec<_>>().join(" "));
                } else if token.text == "{" {
                    if is_taken {
                        return Some(write_tokens(inside(&arguments[at..]), "", ""));
                    }
                    is_taken = true;
                }
                at = end + 1;
            }
            None
        }
        // Both `criterion_group!` forms generate a function calling the listed targets.
        "criterion_group" => {
            let after = |key: &str| {
                let start = position(arguments, key)? + 2;
                let rest = arguments.get(start..)?;
                Some(&rest[..position(rest, ";").unwrap_or(rest.len())])
            };
            let parts = split_tokens(arguments, ",");
            let (name, targets) = match (after("name"), after("targets")) {
                (Some(name), Some(targets)) => (name, split_tokens(targets, ",")),
                _ => (*parts.first()?, parts.get(1..)?.to_vec()),
            };
            Some(calls(name, &targets))
        }
        "criterion_main" => Some(calls(
            &[Token::made("main", TokenKind::Ident)],
            &split_tokens(arguments, ","),
        )),
        "bitflags" => bitflags(arguments),
        "lazy_static" => Some(wrap_statics(arguments, "::std::sync::LazyLock<")),
        "thread_local" | "task_local" => Some(wrap_statics(arguments, "::std::thread::LocalKey<")),
        "compile_error" | "include" | "assert" | "const_assert" => None,
        _ => Some(write_tokens(arguments, "", "")),
    }
}

fn calls<'a>(name: &[Token<'a>], targets: &[&[Token<'a>]]) -> Snippet {
    let mut tokens = vec![
        Token::made("pub", TokenKind::Ident),
        Token::made("fn", TokenKind::Ident),
    ];
    tokens.extend(name);
    tokens.extend(["(", ")", "{"].map(|text| Token::made(text, TokenKind::Punctuation)));
    for target in targets {
        tokens.extend(*target);
        tokens.push(Token::made(";", TokenKind::Punctuation));
    }
    tokens.push(Token::made("}", TokenKind::Punctuation));
    write_tokens(&tokens, "", "")
}

/// Model the documented `bitflags!` API for declarations such as `struct Name: u8 { const A = 1; }`.
fn bitflags(arguments: &[Token<'_>]) -> Option<Snippet> {
    const SIGNATURES: &str = "
        pub const fn empty() -> Self { loop {} }
        pub const fn all() -> Self { loop {} }
        pub const fn bits(&self) -> Bits { loop {} }
        pub const fn from_bits(bits: Bits) -> ::std::option::Option<Self> { loop {} }
        pub const fn from_bits_truncate(bits: Bits) -> Self { loop {} }
        pub const fn from_bits_retain(bits: Bits) -> Self { loop {} }
        pub fn from_name(name: &str) -> ::std::option::Option<Self> { loop {} }
        pub const fn is_empty(&self) -> bool { loop {} }
        pub const fn is_all(&self) -> bool { loop {} }
        pub const fn intersects(&self, other: Self) -> bool { loop {} }
        pub const fn contains(&self, other: Self) -> bool { loop {} }
        pub fn insert(&mut self, other: Self) {}
        pub fn remove(&mut self, other: Self) {}
        pub fn toggle(&mut self, other: Self) {}
        pub fn set(&mut self, other: Self, value: bool) {}
        pub const fn intersection(self, other: Self) -> Self { loop {} }
        pub const fn union(self, other: Self) -> Self { loop {} }
        pub const fn difference(self, other: Self) -> Self { loop {} }
        pub const fn symmetric_difference(self, other: Self) -> Self { loop {} }
        pub const fn complement(self) -> Self { loop {} }
        pub fn iter(&self) -> impl ::std::iter::Iterator<Item = Self> { loop {} }
        pub fn iter_names(&self) -> impl ::std::iter::Iterator<Item = (&'static str, Self)> { loop {} }
    ";
    const OPERATORS: [(&str, &str); 4] = [
        ("BitOr", "bitor"),
        ("BitAnd", "bitand"),
        ("BitXor", "bitxor"),
        ("Sub", "sub"),
    ];
    let made = |text: &str, bits: &str| text.replace("Bits", bits);
    let mut out = Vec::new();
    let mut rest = arguments;
    let mut traits = String::new();
    let mut signatures = String::new();
    while !rest.is_empty() {
        let keyword = rest
            .iter()
            .position(|token| matches!(token.text, "struct" | "impl"))?;
        let [name, colon, after @ ..] = rest.get(keyword + 1..)? else {
            return None;
        };
        let body = position_of_group(after)?;
        if !colon.is(":") || name.kind != TokenKind::Ident {
            return None;
        }
        let bits = after[..body]
            .iter()
            .map(|token| token.text)
            .collect::<Vec<_>>()
            .join(" ");
        if rest[keyword].text == "struct" {
            out.extend(&rest[..=keyword]);
            out.extend([*name, Token::made(";", TokenKind::Punctuation)]);
        }
        out.extend([
            Token::made("impl", TokenKind::Ident),
            *name,
            Token::made("{", TokenKind::Open),
        ]);
        for constant in split_tokens(inside(&after[body..]), ";") {
            let Some(keyword) = position(constant, "const") else {
                continue;
            };
            let [name, _, value @ ..] = constant.get(keyword + 1..)? else {
                continue;
            };
            out.extend(&constant[..keyword]);
            let head = ["pub", "const"].map(|text| Token::made(text, TokenKind::Ident));
            out.extend(head.into_iter().chain([*name]));
            let between = [":", "Self", "=", "(", "{"];
            out.extend(between.map(|text| Token::made(text, TokenKind::Punctuation)));
            out.extend(value);
            out.extend(
                ["}", ",", "loop", "{", "}", ")", ".", "1", ";"]
                    .map(|text| Token::made(text, TokenKind::Punctuation)),
            );
        }
        out.push(Token::made("}", TokenKind::Close));
        signatures.push_str(&format!(
            "impl {} {{ {} }}",
            name.text,
            made(SIGNATURES, &bits)
        ));
        for (operator, function) in OPERATORS {
            traits.push_str(&format!(
                "impl ::std::ops::{operator} for {0} {{ type Output = Self; fn {function}(self, other: Self) -> Self {{ self }} }}",
                name.text
            ));
        }
        traits.push_str(&format!(
            "impl ::std::ops::Not for {0} {{ type Output = Self; fn not(self) -> Self {{ self }} }}
             impl ::std::marker::Copy for {0} {{}}
             impl ::std::clone::Clone for {0} {{ fn clone(&self) -> Self {{ loop {{}} }} }}
             impl ::std::iter::FromIterator<{0}> for {0} {{
                 fn from_iter<I: ::std::iter::IntoIterator<Item = {0}>>(from: I) -> Self {{ loop {{}} }}
             }}
             impl ::std::iter::IntoIterator for {0} {{
                 type Item = {0}; type IntoIter = ::std::vec::IntoIter<{0}>;
                 fn into_iter(self) -> ::std::vec::IntoIter<{0}> {{ loop {{}} }}
             }}",
            name.text
        ));
        rest = &after[(body + after[body].length as usize + 1).min(after.len())..];
    }
    Some(write_tokens(&out, "", &(signatures + &traits)))
}

fn position_of_group(tokens: &[Token<'_>]) -> Option<usize> {
    tokens.iter().position(|token| token.is("{"))
}

/// Wrap each static's declared type while preserving the initializer for inner-type lookup.
fn wrap_statics(arguments: &[Token<'_>], wrapper: &str) -> Snippet {
    let mut text = String::new();
    let mut places = Vec::new();
    let mut in_type = false;
    let mut in_static = false;
    let mut depth = 0i32;
    for token in arguments {
        match token.kind {
            TokenKind::Open => depth += 1,
            TokenKind::Close => depth -= 1,
            _ => {}
        }
        match token.text {
            "static" if depth == 0 => in_static = true,
            "ref" if in_static && depth == 0 => continue,
            "=" if in_type && depth == 0 => {
                text.push_str("> = { let value = ");
                in_type = false;
                continue;
            }
            ";" if depth == 0 && in_static => {
                if in_type {
                    text.push('>');
                } else {
                    text.push_str("; value }");
                }
                (in_static, in_type) = (false, false);
            }
            _ => {}
        }
        if !token.span.is_none() {
            places.push((text.len() as u32, token.span));
        }
        text.push_str(token.text);
        text.push(' ');
        if token.text == ":" && in_static && !in_type && depth == 0 {
            text.push_str(wrapper);
            in_type = true;
        }
    }
    if in_static {
        text.push_str(if in_type { "> ;" } else { "; value } ;" });
    }
    Snippet {
        text: text.into(),
        origin: Origin::Tokens(places.into()),
    }
}

// Impl indices and supertrait closure.

impl Project {
    fn index_impls(&mut self, work: &Work) {
        let mut headers = Vec::new();
        for number in 0..self.defs.len() as u32 {
            let id = DefId(number);
            match self.item(id).data {
                ItemData::Impl {
                    implemented,
                    ty,
                    is_negative: false,
                } => {
                    let head = self.head_of(id, ty, 0);
                    let header = ImplHeader {
                        implemented: implemented.and_then(|path| self.trait_at(id, path)),
                        is_trait: implemented.is_some(),
                        head,
                    };
                    // Keep the trait link for navigation without dispatching an
                    // unresolved concrete receiver as a blanket impl.
                    if head.is_none() && !self.is_open_type(id, ty) {
                        if header.implemented.is_some() {
                            self.headers.insert(id, header);
                        }
                        continue;
                    }
                    headers.push((id, header));
                }
                ItemData::Struct { ref derives, .. } | ItemData::Enum { ref derives, .. } => {
                    let derives = derives.clone();
                    if self.item(id).has_unknown_attribute {
                        self.derives_more.insert(id);
                    }
                    for path in derives {
                        match self.derived_trait(id, path) {
                            Some(Some(implemented)) => drop(self.derived.insert((id, implemented))),
                            Some(None) => {}
                            None => drop(self.derives_more.insert(id)),
                        }
                    }
                }
                ItemData::Trait => {
                    let mut supers = vec![id];
                    let mut at = 0;
                    while let Some(next) = supers.get(at).copied() {
                        for required in self.required_traits(next, work) {
                            if supers.len() <= MAX_SUPERS && !supers.contains(&required) {
                                supers.push(required);
                            }
                        }
                        at += 1;
                    }
                    if supers.len() > MAX_SUPERS {
                        supers.truncate(1);
                    }
                    self.supers.insert(id, supers.into());
                    for member in self.members(id).to_vec() {
                        let name = self.item(member).name;
                        self.traits_with.entry(name).or_default().push((id, member));
                    }
                }
                _ => {}
            }
        }
        for (id, header) in headers {
            self.headers.insert(id, header);
            match (header.implemented, header.head) {
                (Some(implemented), head) => {
                    let impls = self.trait_impls.entry((implemented, head)).or_default();
                    impls.push(id);
                }
                (None, Some(head)) => {
                    for member in self.members(id).to_vec() {
                        let name = self.item(member).name;
                        let same = self.inherent.entry((head, name)).or_default();
                        same.push((id, member));
                    }
                }
                (None, None) => {}
            }
        }
    }

    fn required_traits(&self, id: DefId, work: &Work) -> Vec<DefId> {
        let ast = self.ast(id);
        let mut required = Vec::new();
        for (own, bounds) in &self.item(id).generics.predicates {
            if work.spend(1)
                && let Type::Path(path) = ast.types[*own as usize]
                && ast
                    .single_name(path)
                    .is_some_and(|name| name.name == Name::SELF_TYPE)
            {
                let bounds = ast.bounds[bounds.range()].iter();
                let bounds = bounds.take_while(|_| work.spend(16));
                required.extend(bounds.filter_map(|path| self.trait_at(id, *path)));
            }
        }
        required
    }

    /// Outer `None` means unknown effects; inner `None` means no identified standard trait.
    fn derived_trait(&self, id: DefId, path: PathId) -> Option<Option<DefId>> {
        let segments = self.ast(id).segments(path);
        let last = segments.last()?;
        // A user import such as `derive_more::Debug` can shadow the standard derive.
        let (meaning, _) = self.resolve_in_header(id, path);
        let is_foreign = |space| match meaning.get(space) {
            Some(Res::External | Res::Unknown) => true,
            Some(Res::Def(def)) => !self.is_std(def),
            _ => false,
        };
        let is_foreign = is_foreign(Space::Types) || is_foreign(Space::Macros);
        let text = self.names.text(last.name);
        if is_foreign && is_std_derive(text) {
            return None;
        }
        match text {
            _ if is_std_derive(text) => {
                let found = self.std_item(match text {
                    "Debug" => "fmt::Debug",
                    "Hash" => "hash::Hash",
                    _ => text,
                });
                Some(found)
            }
            "Serialize" | "Deserialize" | "Parser" | "Args" | "Subcommand" | "ValueEnum" => {
                Some(None)
            }
            _ => None,
        }
    }

    fn resolve_in_header(&self, id: DefId, path: PathId) -> (Meaning, usize) {
        let (scope, ast) = (self.scope_of(id), self.ast(id));
        let (meaning, understood) =
            self.resolve_path(scope, ast, path, Meaning::default(), |_, _| ());
        (meaning.seen_by(self.def(id).removal), understood)
    }

    fn trait_at(&self, id: DefId, path: PathId) -> Option<DefId> {
        let (meaning, understood) = self.resolve_in_header(id, path);
        match meaning.get(Space::Types) {
            Some(Res::Def(def))
                if understood == self.ast(id).segments(path).len() && self.is_trait(def) =>
            {
                Some(def)
            }
            _ => None,
        }
    }

    fn head_of(&self, id: DefId, ty: TypeId, depth: u8) -> Option<Head> {
        let ast = self.ast(id);
        Some(match ast.types[ty as usize] {
            Type::Unknown => return None,
            Type::Never => Head::Never,
            Type::Ref(..) => Head::Ref,
            Type::Pointer(..) => Head::Pointer,
            Type::Slice(_) => Head::Slice,
            Type::Array(..) => Head::Array,
            Type::Tuple(_) => Head::Tuple,
            Type::Function(_) => Head::Function,
            Type::Impl(_) => return None,
            Type::Dyn(bounds) => {
                let first = ast.bounds[bounds.range()].first()?;
                match self.trait_at(id, *first) {
                    Some(implemented) => Head::Dyn(implemented),
                    None => Head::External,
                }
            }
            Type::Path(path) => {
                if let Some(only) = ast.single_name(path)
                    && self.has_parameter(id, only.name)
                {
                    return None;
                }
                let (meaning, understood) = self.resolve_in_header(id, path);
                if understood < ast.segments(path).len() {
                    return None;
                }
                match self.as_type(meaning.get(Space::Types)?) {
                    Res::Primitive(primitive) => Head::Primitive(primitive),
                    Res::External => Head::External,
                    Res::Def(def) => match self.item(def).data {
                        ItemData::Struct { .. } | ItemData::Enum { .. } => Head::Adt(def),
                        ItemData::Alias { ty: Some(ty), .. } if depth < 8 => {
                            return self.head_of(def, ty, depth + 1);
                        }
                        // Legacy bare trait objects: `impl Trait` denotes `impl dyn Trait`.
                        ItemData::Trait => Head::Dyn(def),
                        _ => return None,
                    },
                    _ => return None,
                }
            }
        })
    }

    /// A bare type parameter permits a blanket impl.
    fn is_open_type(&self, id: DefId, ty: TypeId) -> bool {
        let ast = self.ast(id);
        match ast.types[ty as usize] {
            Type::Path(path) => match ast.paths[path as usize].own {
                Some(_) => true,
                None => {
                    let first = ast.segments(path).first();
                    first.is_some_and(|first| self.has_parameter(id, first.name))
                }
            },
            _ => false,
        }
    }

    fn has_parameter(&self, id: DefId, name: Name) -> bool {
        let parameters = &self.item(id).generics.parameters;
        parameters.iter().any(|parameter| parameter.name == name)
    }
}

// Inputs to the incremental fingerprints in `stable`.

impl Project {
    pub(crate) fn derived(&self) -> impl Iterator<Item = (DefId, DefId)> + '_ {
        self.derived.iter().copied()
    }

    pub(crate) fn declared(&self) -> impl Iterator<Item = Name> + '_ {
        self.declared.iter().copied()
    }

    pub(crate) fn all_inherent(&self) -> &FxHashMap<(Head, Name), Vec<(DefId, DefId)>> {
        &self.inherent
    }

    pub(crate) fn all_traits_with(&self) -> &FxHashMap<Name, Vec<(DefId, DefId)>> {
        &self.traits_with
    }

    pub(crate) fn all_trait_impls(&self) -> &FxHashMap<(DefId, Option<Head>), Vec<DefId>> {
        &self.trait_impls
    }
}

impl Crate {
    /// Outer `None` means no dependency; inner `None` means external crate.
    fn dependency(&self, name: Name) -> Option<Option<CrateId>> {
        match self.library {
            Some((own, library)) if own == name => Some(Some(library)),
            _ => self.dependencies.get(&name).copied(),
        }
    }

    pub(crate) fn dependencies(&self) -> impl Iterator<Item = (Name, Option<CrateId>)> + '_ {
        self.dependencies
            .iter()
            .map(|(name, found)| (*name, *found))
    }
}

impl Module {
    pub(crate) fn entries(&self) -> impl Iterator<Item = (Name, Space, Entry)> + '_ {
        self.scope.iter().flat_map(|(name, entries)| {
            let entries = entries.iter();
            entries.map(|(space, entry)| (*name, space, entry))
        })
    }

    pub(crate) fn unnamed_traits(&self) -> &[DefId] {
        &self.unnamed_traits
    }

    pub(crate) fn macros(&self) -> impl Iterator<Item = (Name, &[DefId])> {
        self.macros
            .iter()
            .map(|(name, defs)| (*name, defs.as_slice()))
    }

    fn new(
        krate: CrateId,
        parent: Option<ModuleId>,
        def: Option<DefId>,
        name: Name,
        file: Option<FileId>,
    ) -> Self {
        Self {
            krate,
            parent,
            def,
            is_block: false,
            name,
            depth: 0,
            file,
            directory: Box::default(),
            scope: FxHashMap::default(),
            macros: FxHashMap::default(),
            is_macro_use: false,
            unnamed_traits: Vec::new(),
            has_foreign_glob: false,
            traits: OnceLock::new(),
            has_foreign_trait: false,
        }
    }
}
