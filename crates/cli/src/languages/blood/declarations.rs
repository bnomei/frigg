//! What the resolver knows about every declaration: its name, its types, and where it is.
//!
//! Each file is parsed on its own and only [`FileDeclarations`] stays in memory. Names in types can
//! only be looked up once all files are read, which [`Project::new`] does. Files then ask through a
//! [`ProjectView`], which remembers what their answers depend on.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::iter::repeat;
use std::mem::discriminant;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use frigg_syntax::Node;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use serde::{Deserialize, Deserializer, Serialize};
use smallvec::SmallVec;

use super::super::registry::node_field_text;
use super::{MAX_DECLARATIONS, MAX_NAME_BYTES, last_segment, path_prefix, starts_uppercase};

pub(super) type ItemId = u32;

/// Marks items of the standard library, which are in no file of the project.
pub(super) const OUTSIDE: u32 = u32::MAX;

/// Name of a type that is written as a keyword.
type Scalar = &'static str;

const SCALARS: [Scalar; 13] = [
    "bool", "str", "u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64", "f16", "f32", "f64",
];

/// `std` items that need no path, apart from those directly in `std`. Follows the prelude in
/// `compiler/resolve/names.blood` of the Blood compiler.
const NESTED_PRELUDE: [&str; 4] = [
    "std.mem.Arena",
    "std.sync.Shared",
    "std.sync.Mutex",
    "std.sync.Atomic",
];

/// Types nest at most this deep, and have fewer than [`MAX_TYPE_PARTS`] parts. What is deeper, and
/// all of a larger type, reads as [`TypeExpr::Unknown`].
const MAX_TYPE_DEPTH: u32 = 32;
pub(super) const MAX_TYPE_PARTS: u32 = 200;
/// Of a declaration with more type parameters only the name is known.
const MAX_TYPE_PARAMETERS: usize = 64;
/// A layer provides one or two services.
const MAX_SERVICES: usize = 32;
/// Declarations nest deeper than this only in broken sources.
const MAX_ITEM_DEPTH: u32 = 64;
/// More items than this with one name are not told apart by their directory.
const MAX_SAME_NAMES: usize = 64;

/// A type as the source writes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) enum TypeExpr {
    Unknown,
    /// A type parameter, or a type that is not declared in the project or in `std`.
    Name(Box<str>, Box<[TypeExpr]>),
    /// Only in a [`Project`], because the number means nothing in another run.
    #[serde(skip)]
    Item(ItemId, Box<[TypeExpr]>),
    Scalar(#[serde(deserialize_with = "scalar")] Scalar),
    /// `[T]`, `[T; N]` and `buf<T>`.
    List(Box<TypeExpr>),
    Tuple(Box<[TypeExpr]>),
    Function(Box<[TypeExpr]>, Box<TypeExpr>),
    SelfType,
}

impl TypeExpr {
    /// Whether it has at most [`MAX_TYPE_PARTS`] parts. All types that a [`FileDeclarations`] reads
    /// from a source do, but a state can hold others if someone else wrote it.
    pub(super) fn is_small(&self) -> bool {
        self.fits(&mut MAX_TYPE_PARTS.clone())
    }

    fn fits(&self, parts_left: &mut u32) -> bool {
        let Some(rest) = parts_left.checked_sub(1) else {
            return false;
        };
        *parts_left = rest;
        match self {
            Self::Name(_, parts) | Self::Item(_, parts) | Self::Tuple(parts) => {
                parts.iter().all(|part| part.fits(parts_left))
            }
            Self::Function(parameters, result) => {
                parameters.iter().all(|part| part.fits(parts_left)) && result.fits(parts_left)
            }
            Self::List(element) => element.fits(parts_left),
            Self::Unknown | Self::Scalar(_) | Self::SelfType => true,
        }
    }
}

fn scalar<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Scalar, D::Error> {
    let written = String::deserialize(deserializer)?;
    let scalar = SCALARS.into_iter().find(|scalar| *scalar == written);
    scalar.ok_or_else(|| serde::de::Error::custom("unknown scalar type"))
}

/// Where a name is. Lines and columns count from zero, and columns count bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "[u32; 3]", into = "[u32; 3]")]
pub(super) struct Position {
    pub line: u32,
    pub column: u32,
    pub length: u32,
}

impl From<[u32; 3]> for Position {
    fn from([line, column, length]: [u32; 3]) -> Self {
        Self {
            line,
            column,
            length,
        }
    }
}

impl From<Position> for [u32; 3] {
    fn from(position: Position) -> Self {
        [position.line, position.column, position.length]
    }
}

impl Position {
    pub(super) fn of(node: Node<'_>) -> Self {
        let start = node.start_position();
        Self {
            line: start.row as u32,
            column: start.column as u32,
            length: (node.end_byte() - node.start_byte()) as u32,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum ItemKind {
    Function,
    /// A function inside an `impl` or a layer. It cannot be called by its own path.
    Implementation,
    Struct,
    Enum,
    Trait,
    Alias,
    Const,
    Service,
    Layer,
}

/// Which files can use a declaration.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) enum Visibility {
    #[default]
    All,
    Package,
    /// `priv fn Line.total`, unlike `priv fn shop.total`.
    File,
}

impl Visibility {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Where a name is written, which decides what it can leave out.
#[derive(Debug, Clone, Copy)]
pub(super) struct Scope<'a> {
    pub namespace: &'a str,
    /// `shop.Line` inside `fn Line.total`, where `count` can mean `shop.Line.count`; else empty.
    pub owner: &'a str,
}

/// What a name declares, seen from one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Found {
    Nothing,
    One(ItemId),
    /// Several declarations, and nothing tells which one is meant.
    Unclear,
}

impl Found {
    pub(super) fn item(self) -> Option<ItemId> {
        match self {
            Self::One(id) => Some(id),
            Self::Nothing | Self::Unclear => None,
        }
    }

    pub(super) fn or_else(self, other: impl FnOnce() -> Self) -> Self {
        if self == Self::Nothing { other() } else { self }
    }
}

/// The state of a run holds one for each declaration of a project. So here and in what it consists
/// of, the state has short names for the fields, and only those that are not empty.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Item {
    #[serde(rename = "k")]
    pub kind: ItemKind,
    /// Dotted name, such as `shop.Line.total`.
    #[serde(rename = "n")]
    pub name: Arc<str>,
    #[serde(rename = "in", default = "no_name", skip_serializing_if = "is_no_name")]
    pub namespace: Arc<str>,
    /// See [`Scope::owner`].
    #[serde(rename = "of", default = "no_name", skip_serializing_if = "is_no_name")]
    pub owner: Arc<str>,
    /// Set when the item becomes part of a [`Project`].
    #[serde(skip)]
    pub file: u32,
    #[serde(rename = "at")]
    pub position: Position,
    #[serde(rename = "v", default, skip_serializing_if = "Visibility::is_default")]
    pub visibility: Visibility,
    /// Without those in `shared`.
    #[serde(rename = "t", default, skip_serializing_if = "<[_]>::is_empty")]
    pub type_parameters: Box<[TypeParameter]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<SharedParameters>,
    #[serde(rename = "s")]
    pub shape: Shape,
    /// Traits in `@derive(..)`, or the services that a layer provides.
    #[serde(rename = "i", default, skip_serializing_if = "<[_]>::is_empty")]
    pub implements: Box<[TypeExpr]>,
}

/// Number of the type parameters of a trait, service, layer or impl. The functions in it have them
/// too, and there can be thousands of both, so they are stored once.
pub(super) type SharedParameters = u32;

fn no_name() -> Arc<str> {
    Arc::from("")
}

fn is_no_name(name: &Arc<str>) -> bool {
    name.is_empty()
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) enum Shape {
    Function(Signature),
    /// Fields of a struct, or constructor parameters of a layer.
    Fields(Box<[Field]>),
    Variants(Box<[Variant]>),
    /// The type of a constant, or what an alias stands for.
    Type(TypeExpr),
    Nothing,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Signature {
    #[serde(rename = "p", default, skip_serializing_if = "<[_]>::is_empty")]
    pub parameters: Box<[TypeExpr]>,
    #[serde(rename = "r")]
    pub result: TypeExpr,
    /// Error types in the `fails` clause.
    #[serde(rename = "f", default, skip_serializing_if = "<[_]>::is_empty")]
    pub failures: Box<[TypeExpr]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct TypeParameter {
    #[serde(rename = "n")]
    pub name: Box<str>,
    #[serde(rename = "b", default, skip_serializing_if = "<[_]>::is_empty")]
    pub bounds: Box<[TypeExpr]>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Field {
    /// Empty for the positional fields of a variant.
    #[serde(rename = "n", default, skip_serializing_if = "str::is_empty")]
    pub name: Box<str>,
    #[serde(rename = "t")]
    pub written_type: TypeExpr,
    #[serde(rename = "at")]
    pub position: Position,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Variant {
    #[serde(rename = "n")]
    pub name: Box<str>,
    #[serde(rename = "at")]
    pub position: Position,
    #[serde(rename = "f", default, skip_serializing_if = "<[_]>::is_empty")]
    pub fields: Box<[Field]>,
}

/// `impl Trait for Type { .. }`.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Impl {
    pub implemented: TypeExpr,
    pub implementing: TypeExpr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<SharedParameters>,
    pub functions: Range<ItemId>,
    pub namespace: Arc<str>,
    /// Set when the `impl` becomes part of a [`Project`].
    #[serde(skip)]
    pub file: u32,
    /// `impl Trait for Type`, as the source writes both types.
    pub written: Box<str>,
    pub keyword: Position,
    /// Position of the implementing type.
    pub position: Position,
}

/// Declarations of one file in source order.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct FileDeclarations {
    items: Vec<Item>,
    impls: Vec<Impl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    shared: Vec<Box<[TypeParameter]>>,
    /// Last names of what goes over a limit. The project declares them, but not where.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    left_out: Vec<Box<str>>,
}

/// The kind of type that an `impl` is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum TypeHead {
    Item(ItemId),
    Scalar(&'static str),
    List,
}

/// A source file of a project.
#[derive(Debug)]
pub(super) struct ProjectFile {
    /// Relative to the root of the project.
    pub path: String,
    /// Relative directory of the nearest `package.blood`; empty for the root.
    pub package: Arc<str>,
}

/// All declarations of a project, with the names in their types looked up.
#[derive(Debug)]
pub(super) struct Project {
    items: Vec<Item>,
    impls: Vec<Impl>,
    shared: Vec<Box<[TypeParameter]>>,
    names: Names,
    items_by_file: Vec<Range<ItemId>>,
    impls_by_file: Vec<Range<usize>>,
    impls_by_type: FxHashMap<TypeHead, Vec<u32>>,
    /// Last names of the items and variants of the project.
    declared_names: HashSet<Box<str>>,
    /// Those of the declarations that a file has and `items` lacks.
    left_out: HashSet<Box<str>>,
    namespaces: HashSet<Arc<str>>,
    /// Whether there is a file that nobody could read. It can declare every name that nothing else
    /// declares.
    has_unread_file: bool,
    /// Fingerprint of the answer to each question that has one.
    answers: FxHashMap<Question, u64>,
}

/// Finds items by their dotted name. Here and in all maps with names as keys, the hash is one for
/// which nobody can choose names that collide. 66,000 of them would take a minute.
#[derive(Debug, Default)]
struct Names {
    items: HashMap<Arc<str>, SmallVec<[Named; 1]>>,
    /// Names with several declarations.
    repeated: HashMap<Arc<str>, Repeated>,
    files: Vec<ProjectFile>,
}

/// What a name means in files that do not declare it.
#[derive(Debug)]
struct Repeated {
    by_package: HashMap<Arc<str>, Found>,
    elsewhere: Found,
}

#[derive(Debug)]
struct Named {
    id: ItemId,
    file: u32,
    visibility: Visibility,
}

impl Names {
    /// Adds the names that a file declares, and counts what is in it.
    fn add(&mut self, file: u32, declarations: &FileDeclarations, before: &mut Before) {
        for (id, item) in (before.items..).zip(&declarations.items) {
            if item.kind != ItemKind::Implementation {
                let same_name = self.items.entry(item.name.clone()).or_default();
                same_name.push(Named {
                    id,
                    file,
                    visibility: item.visibility,
                });
            }
        }
        before.items += declarations.items.len() as ItemId;
        before.impls += declarations.impls.len();
        before.shared += declarations.shared.len() as SharedParameters;
    }

    /// The declaration of `name` that `from_file` sees. A package declares a name once, but a
    /// repository can hold several packages and programs that are built alone.
    fn choose(&self, name: &str, from_file: u32) -> Found {
        let Some(declared) = self.items.get(name) else {
            return Found::Nothing;
        };
        let package = |file: u32| self.files.get(file as usize).map(|file| &file.package);
        let Some(repeated) = self.repeated.get(name) else {
            let item = &declared[0];
            let is_visible = match item.visibility {
                _ if item.file == from_file => true,
                Visibility::All => true,
                Visibility::Package => package(item.file) == package(from_file),
                Visibility::File => false,
            };
            return if is_visible {
                Found::One(item.id)
            } else {
                Found::Nothing
            };
        };
        let Some(package) = package(from_file) else {
            return repeated.elsewhere;
        };
        // They are in the order of files.
        let first = declared.partition_point(|item| item.file < from_file);
        let is_in_file = |item: &&Named| item.file == from_file;
        let mut in_file = declared[first..].iter().take_while(is_in_file);
        match (in_file.next(), in_file.next()) {
            (Some(item), None) => Found::One(item.id),
            (Some(_), Some(_)) => Found::Unclear,
            (None, _) => {
                let near = repeated.by_package.get(package).copied();
                near.unwrap_or(repeated.elsewhere)
            }
        }
    }

    /// Looks at the names with several declarations once. There can be thousands of both these
    /// declarations and files that use the name.
    fn find_repeated(&mut self) {
        let add = |found: &mut Found, id| {
            *found = match found {
                Found::Nothing => Found::One(id),
                _ => Found::Unclear,
            };
        };
        for (name, declared) in self.items.iter().filter(|(_, declared)| declared.len() > 1) {
            let is_in_project = declared.iter().any(|item| item.file != OUTSIDE);
            let mut repeated = Repeated {
                by_package: HashMap::new(),
                elsewhere: Found::Nothing,
            };
            for item in declared {
                if is_in_project && item.file == OUTSIDE {
                    continue;
                }
                let file = self.files.get(item.file as usize);
                if let Some(file) = file.filter(|_| item.visibility != Visibility::File) {
                    let package = repeated.by_package.entry(file.package.clone());
                    add(package.or_insert(Found::Nothing), item.id);
                }
                if item.visibility == Visibility::All {
                    add(&mut repeated.elsewhere, item.id);
                }
            }
            self.repeated.insert(name.clone(), repeated);
        }
    }
}

/// Finds names for one file, each only once.
///
/// It does not keep the names that nothing declares. A long path asks for hundreds of them, which
/// can take hundreds of times the memory of the file.
#[derive(Debug)]
struct FileNames<'a> {
    names: &'a Names,
    file: u32,
    found: RefCell<HashMap<Box<str>, Found>>,
}

impl<'a> FileNames<'a> {
    fn new(names: &'a Names, file: u32) -> Self {
        Self {
            names,
            file,
            found: RefCell::default(),
        }
    }

    /// Calls `look_up` before it looks for a new name.
    fn find(&self, name: &str, look_up: impl FnOnce()) -> Found {
        if let Some(found) = self.found.borrow().get(name) {
            return *found;
        }
        look_up();
        let found = self.names.choose(name, self.file);
        if found != Found::Nothing {
            self.found.borrow_mut().insert(name.into(), found);
        }
        found
    }
}

/// Tries the containing namespace, then the owner, the whole path and the prelude. Follows the lookup
/// in `compiler/resolve/names.blood` of the Blood compiler.
fn resolve(scope: Scope<'_>, path: &str, find: impl Fn(&str) -> Found) -> Found {
    if path.len().max(scope.namespace.len()) > MAX_NAME_BYTES {
        return Found::Unclear;
    }
    let find_declared = |path: &str| {
        let mut found = Found::Nothing;
        if !path.starts_with("std.") {
            for around in [scope.namespace, scope.owner] {
                if !around.is_empty() {
                    found = found.or_else(|| find(&format!("{around}.{path}")));
                }
            }
        }
        found.or_else(|| find(path))
    };
    let found = find_declared(path);
    if found != Found::Nothing {
        return found;
    }
    let (first, member) = path.split_once('.').unwrap_or((path, ""));
    // `u64.MAX` is `std.u64.MAX`, and `str.len` is `std.text.len`.
    if SCALARS.contains(&first) && !member.is_empty() {
        let of_text = match first {
            "str" => find(&format!("std.text.{member}")),
            _ => Found::Nothing,
        };
        return of_text.or_else(|| find(&format!("std.{path}")));
    }
    if !starts_uppercase(path) {
        return Found::Nothing;
    }
    // `Vec.sum` is nothing in `std` where the project has its own `Vec`.
    if first != path && find_declared(first) != Found::Nothing {
        return Found::Nothing;
    }
    find(&format!("std.{path}")).or_else(|| {
        let mut nested = NESTED_PRELUDE.iter();
        match nested.find(|declared| last_segment(declared) == first) {
            Some(declared) => find(&format!("{declared}{}", &path[first.len()..])),
            None => Found::Nothing,
        }
    })
}

/// How many items, impls and shared lists come before those of a file.
#[derive(Clone, Copy, Default)]
struct Before {
    items: ItemId,
    impls: usize,
    shared: SharedParameters,
}

impl Project {
    pub(super) fn new(
        files: Vec<(ProjectFile, FileDeclarations)>,
        standard_library: Vec<FileDeclarations>,
        has_unread_file: bool,
    ) -> Self {
        let mut names = Names::default();
        let (mut declared_names, mut left_out) = (HashSet::new(), HashSet::new());
        let mut namespaces = HashSet::new();
        let mut parts = Vec::with_capacity(files.len() + standard_library.len());
        let (mut items_by_file, mut impls_by_file) = (Vec::new(), Vec::new());
        let mut before = Before::default();
        for (number, (file, mut declarations)) in (0..).zip(files) {
            left_out.extend(std::mem::take(&mut declarations.left_out));
            for item in &declarations.items {
                if !namespaces.contains(&item.namespace) {
                    namespaces.insert(item.namespace.clone());
                }
            }
            for name in declarations.items.iter().flat_map(Item::last_names) {
                if !declared_names.contains(name) {
                    declared_names.insert(name.into());
                }
            }
            names.files.push(file);
            let first = before;
            names.add(number, &declarations, &mut before);
            items_by_file.push(first.items..before.items);
            impls_by_file.push(first.impls..before.impls);
            parts.push((number, first, declarations));
        }
        for declarations in standard_library {
            let first = before;
            names.add(OUTSIDE, &declarations, &mut before);
            parts.push((OUTSIDE, first, declarations));
        }
        names.find_repeated();
        parts
            .par_iter_mut()
            .for_each(|(file, first, declarations)| {
                declarations.join_project(&FileNames::new(&names, *file), *first);
            });

        let mut project = Self {
            items: Vec::with_capacity(before.items as usize),
            impls: Vec::with_capacity(before.impls),
            shared: Vec::with_capacity(before.shared as usize),
            names,
            items_by_file,
            impls_by_file,
            impls_by_type: FxHashMap::default(),
            declared_names,
            left_out,
            namespaces,
            has_unread_file,
            answers: FxHashMap::default(),
        };
        for (.., mut declarations) in parts {
            project.items.append(&mut declarations.items);
            project.impls.append(&mut declarations.impls);
            project.shared.append(&mut declarations.shared);
        }
        for (index, declared) in (0..).zip(&project.impls) {
            let head = match &declared.implementing {
                TypeExpr::Item(id, _) => TypeHead::Item(*id),
                TypeExpr::Scalar(name) => TypeHead::Scalar(name),
                TypeExpr::List(_) => TypeHead::List,
                _ => continue,
            };
            project.impls_by_type.entry(head).or_default().push(index);
        }
        project.answers = project.fingerprints();
        project
    }

    /// Frees the items on all threads. There are hundreds of thousands, with many small parts.
    pub(super) fn free(self) {
        let Self { items, .. } = self;
        items.into_par_iter().for_each(drop);
    }

    /// Type parameters of a declaration: its `own` ones and those it shares.
    fn type_parameters<'p>(
        &'p self,
        own: &'p [TypeParameter],
        shared: Option<SharedParameters>,
    ) -> impl Iterator<Item = &'p TypeParameter> + Clone + use<'p> {
        let shared = shared.map(|number| &*self.shared[number as usize]);
        own.iter().chain(shared.unwrap_or_default())
    }

    pub(super) fn file(&self, file: u32) -> &ProjectFile {
        &self.names.files[file as usize]
    }

    /// Fingerprint of the answers that a file gets to its questions.
    pub(super) fn fingerprint_for(&self, file: u32, questions: &[Question]) -> u64 {
        let mut hasher = DefaultHasher::new();
        (&self.file(file).package, self.has_unread_file).hash(&mut hasher);
        for question in questions {
            self.answers.get(question).hash(&mut hasher);
        }
        hasher.finish()
    }
}

/// Something that a file can ask a project: what a name declares, whether a last name or a namespace
/// occurs, which impls a type has or which ones a file holds. Two questions that share a number share
/// the fingerprint of their answers too, so the worst that comes of it is resolving a file in vain.
pub(super) type Question = u32;

#[derive(Clone, Copy)]
enum Topic {
    Name,
    LastName,
    Namespace,
    ImplsForType,
    ImplsInFile,
}

fn question(topic: Topic, about: &str) -> Question {
    let mut hasher = FxHasher::default();
    (topic as u8, about).hash(&mut hasher);
    hasher.finish() as Question
}

/// Fingerprints of the answers. They leave out positions, which matter only to the file that they
/// are in, and item numbers, which change with every new item.
impl Project {
    fn fingerprints(&self) -> FxHashMap<Question, u64> {
        let fingerprint = |hash: &dyn Fn(&mut DefaultHasher)| {
            let mut hasher = DefaultHasher::new();
            hash(&mut hasher);
            hasher.finish()
        };
        let shared = self.shared.par_iter();
        let shared = shared
            .map(|parameters| fingerprint(&|hasher| self.hash_parameters(parameters, hasher)))
            .collect::<Vec<_>>();
        let shared =
            |number: Option<SharedParameters>| number.map(|number| shared[number as usize]);
        let items = self.items.par_iter().map(|item| {
            let answer = fingerprint(&|hasher| {
                shared(item.shared).hash(hasher);
                self.hash_item(item, hasher);
            });
            (question(Topic::Name, &item.name), answer)
        });
        let items = items.collect::<Vec<_>>();
        let last_names = self.declared_names.iter();
        let last_names = last_names.map(|name| (question(Topic::LastName, name), 1));
        let left_out = self.left_out.iter();
        let left_out = left_out.map(|name| (question(Topic::LastName, name), 2));
        let namespaces = self.namespaces.iter();
        let namespaces = namespaces.map(|name| (question(Topic::Namespace, name), 1));
        let impls = self.impls.iter().flat_map(|declared| {
            let answer = fingerprint(&|hasher| {
                self.hash_file(declared.file, hasher);
                declared.written.hash(hasher);
                shared(declared.shared).hash(hasher);
                self.hash_type(&declared.implemented, hasher);
                self.hash_type(&declared.implementing, hasher);
            });
            let for_type = self.name_of(&declared.implementing);
            let in_file = (declared.file != OUTSIDE).then(|| &*self.file(declared.file).path);
            let questions = [
                for_type.map(|name| question(Topic::ImplsForType, name)),
                in_file.map(|path| question(Topic::ImplsInFile, path)),
            ];
            questions.into_iter().flatten().zip(repeat(answer))
        });
        let mut answers = FxHashMap::<Question, u64>::default();
        answers.reserve(items.len() + self.declared_names.len());
        let names = last_names.chain(left_out).chain(namespaces);
        for (question, fingerprint) in items.into_iter().chain(names).chain(impls) {
            let answer = answers.entry(question).or_default();
            // The first of several impls can win, so their order counts.
            *answer = answer.rotate_left(5).wrapping_add(fingerprint);
        }
        answers
    }

    /// Name of the type that an `impl` is for.
    fn name_of(&self, implementing: &TypeExpr) -> Option<&str> {
        match implementing {
            TypeExpr::Item(id, _) => Some(&self.items[*id as usize].name),
            TypeExpr::Scalar(name) => Some(name),
            TypeExpr::List(_) => Some("[]"),
            _ => None,
        }
    }

    fn hash_file(&self, file: u32, hasher: &mut DefaultHasher) {
        let file = (file != OUTSIDE).then(|| self.file(file));
        file.map(|file| (&file.path, &file.package)).hash(hasher);
    }

    fn hash_item(&self, item: &Item, hasher: &mut DefaultHasher) {
        self.hash_file(item.file, hasher);
        (discriminant(&item.kind), &item.name, item.visibility).hash(hasher);
        self.hash_parameters(&item.type_parameters, hasher);
        self.hash_types(&item.implements, hasher);
        discriminant(&item.shape).hash(hasher);
        match &item.shape {
            Shape::Function(signature) => {
                self.hash_types(&signature.parameters, hasher);
                self.hash_types(&signature.failures, hasher);
                self.hash_type(&signature.result, hasher);
            }
            Shape::Fields(fields) => self.hash_fields(fields, hasher),
            Shape::Variants(variants) => {
                variants.len().hash(hasher);
                for variant in variants {
                    variant.name.hash(hasher);
                    self.hash_fields(&variant.fields, hasher);
                }
            }
            Shape::Type(written) => self.hash_type(written, hasher),
            Shape::Nothing => {}
        }
    }

    fn hash_fields(&self, fields: &[Field], hasher: &mut DefaultHasher) {
        fields.len().hash(hasher);
        for field in fields {
            field.name.hash(hasher);
            self.hash_type(&field.written_type, hasher);
        }
    }

    fn hash_parameters(&self, parameters: &[TypeParameter], hasher: &mut DefaultHasher) {
        parameters.len().hash(hasher);
        for parameter in parameters {
            parameter.name.hash(hasher);
            self.hash_types(&parameter.bounds, hasher);
        }
    }

    fn hash_types(&self, types: &[TypeExpr], hasher: &mut DefaultHasher) {
        types.len().hash(hasher);
        types.iter().for_each(|part| self.hash_type(part, hasher));
    }

    fn hash_type(&self, written: &TypeExpr, hasher: &mut DefaultHasher) {
        discriminant(written).hash(hasher);
        match written {
            TypeExpr::Name(name, parts) => {
                name.hash(hasher);
                self.hash_types(parts, hasher);
            }
            TypeExpr::Item(id, parts) => {
                let item = &self.items[*id as usize];
                item.name.hash(hasher);
                self.hash_file(item.file, hasher);
                self.hash_types(parts, hasher);
            }
            TypeExpr::Scalar(name) => name.hash(hasher),
            TypeExpr::List(element) => self.hash_type(element, hasher),
            TypeExpr::Tuple(parts) => self.hash_types(parts, hasher),
            TypeExpr::Function(parameters, result) => {
                self.hash_types(parameters, hasher);
                self.hash_type(result, hasher);
            }
            TypeExpr::Unknown | TypeExpr::SelfType => {}
        }
    }
}

/// A project as one of its files sees it.
///
/// It notes every question, because the names of the file have to be resolved again when one of the
/// answers changes. Nothing else of a project can be read from here.
pub(super) struct ProjectView<'a> {
    project: &'a Project,
    pub file: u32,
    names: FileNames<'a>,
    questions: RefCell<FxHashSet<Question>>,
}

impl<'a> ProjectView<'a> {
    pub(super) fn new(project: &'a Project, file: u32) -> Self {
        Self {
            project,
            file,
            names: FileNames::new(&project.names, file),
            questions: RefCell::default(),
        }
    }

    fn ask(&self, topic: Topic, about: &str) {
        self.questions.borrow_mut().insert(question(topic, about));
    }

    /// All questions, and the fingerprint of the answers.
    pub(super) fn into_questions(self) -> (Vec<Question>, u64) {
        let mut questions = self.questions.into_inner().into_iter().collect::<Vec<_>>();
        questions.sort_unstable();
        let fingerprint = self.project.fingerprint_for(self.file, &questions);
        (questions, fingerprint)
    }

    pub(super) fn item(&self, id: ItemId) -> &'a Item {
        let item = &self.project.items[id as usize];
        self.ask(Topic::Name, &item.name);
        item
    }

    pub(super) fn type_parameters_of(
        &self,
        item: &'a Item,
    ) -> impl Iterator<Item = &'a TypeParameter> + Clone + use<'a> {
        let project = self.project;
        project.type_parameters(&item.type_parameters, item.shared)
    }

    pub(super) fn type_parameters_of_impl(
        &self,
        declared: &'a Impl,
    ) -> impl Iterator<Item = &'a TypeParameter> + Clone + use<'a> {
        self.project.type_parameters(&[], declared.shared)
    }

    pub(super) fn items_in_file(&self) -> Range<ItemId> {
        self.project.items_by_file[self.file as usize].clone()
    }

    pub(super) fn impls_in_file(&self) -> &'a [Impl] {
        self.ask(Topic::ImplsInFile, &self.project.file(self.file).path);
        &self.project.impls[self.project.impls_by_file[self.file as usize].clone()]
    }

    /// The item of this file whose name is at `position`.
    pub(super) fn item_at(&self, position: Position) -> Option<ItemId> {
        let ids = self.items_in_file();
        let items = &self.project.items[ids.start as usize..ids.end as usize];
        let index = items.binary_search_by_key(&position, |item| item.position);
        Some(ids.start + index.ok()? as ItemId)
    }

    /// The item with exactly this dotted name.
    pub(super) fn find(&self, name: &str) -> Found {
        self.names.find(name, || self.ask(Topic::Name, name))
    }

    /// The only item with exactly this dotted name below a directory of the package.
    pub(super) fn find_below(&self, directory: &str, name: &str) -> Option<ItemId> {
        self.ask(Topic::Name, name);
        let package = &*self.project.file(self.file).package;
        let directory = Path::new(package).join(directory);
        let declared = self.project.names.items.get(name);
        let declared = declared.filter(|items| items.len() <= MAX_SAME_NAMES)?;
        let mut below = declared.iter().filter(|item| {
            item.file != OUTSIDE
                && Path::new(&self.project.file(item.file).path).starts_with(&directory)
        });
        let first = below.next()?;
        below.next().is_none().then_some(first.id)
    }

    /// What `path` means in `scope`.
    pub(super) fn resolve(&self, scope: Scope<'_>, path: &str) -> Found {
        resolve(scope, path, |name| self.find(name))
    }

    /// Whether the project declares this dotted name more than once.
    pub(super) fn is_repeated(&self, name: &str) -> bool {
        self.ask(Topic::Name, name);
        let declared = self.project.names.items.get(name).into_iter().flatten();
        declared
            .filter(|item| item.file != OUTSIDE)
            .nth(1)
            .is_some()
    }

    /// Whether any declaration or namespace could be what `path` means in `scope`.
    pub(super) fn has_path(&self, scope: Scope<'_>, path: &str) -> bool {
        let is_declared = |name: &str| {
            self.ask(Topic::Name, name);
            self.ask(Topic::Namespace, name);
            self.project.names.items.contains_key(name) || self.project.namespaces.contains(name)
        };
        let around = [scope.namespace, scope.owner].into_iter();
        let mut around = around.filter(|around| !around.is_empty());
        is_declared(path) || around.any(|around| is_declared(&format!("{around}.{path}")))
    }

    /// Whether an item or variant of the project has this name, or could have it.
    pub(super) fn declares(&self, name: &str) -> bool {
        self.can_miss(name) || self.project.declared_names.contains(name)
    }

    /// Whether the project can declare this name somewhere without the resolver knowing about it.
    pub(super) fn can_miss(&self, name: &str) -> bool {
        self.ask(Topic::LastName, name);
        self.project.has_unread_file || self.project.left_out.contains(name)
    }

    /// Handwritten impls for a type.
    pub(super) fn impls_for(&self, head: TypeHead) -> impl Iterator<Item = &'a Impl> + use<'a> {
        let name = match head {
            TypeHead::Item(id) => &self.project.items[id as usize].name,
            TypeHead::Scalar(name) => name,
            TypeHead::List => "[]",
        };
        self.ask(Topic::ImplsForType, name);
        let project = self.project;
        let impls = project.impls_by_type.get(&head);
        impls
            .into_iter()
            .flatten()
            .map(|index| &project.impls[*index as usize])
    }
}

impl ItemKind {
    /// Whether it shares its type parameters with the functions in it.
    fn has_functions(self) -> bool {
        matches!(self, Self::Trait | Self::Service | Self::Layer)
    }

    /// Whether a type or a list such as `needs { Clock }` can name it.
    pub(super) fn is_type(self) -> bool {
        !matches!(self, Self::Function | Self::Implementation | Self::Const)
    }
}

impl Item {
    /// The last names that it declares: its own, and those of its variants.
    fn last_names(&self) -> impl Iterator<Item = &str> {
        let variants = match &self.shape {
            Shape::Variants(variants) => &**variants,
            _ => &[],
        };
        let variants = variants.iter().map(|variant| &*variant.name);
        variants.chain([last_segment(&self.name)])
    }

    fn look_up_types(&mut self, names: &FileNames<'_>, shared: &mut [TypeParameter]) {
        let scope = Scope {
            namespace: &self.namespace,
            owner: &self.owner,
        };
        look_up_bounds(&mut self.type_parameters, names, scope);
        if self.kind.has_functions() {
            look_up_bounds(shared, names, scope);
        }
        let parameters = [&*self.type_parameters, shared];
        let look_up = |written: &mut TypeExpr| {
            look_up(written, &|path| find_type(names, scope, parameters, path));
        };
        self.implements.iter_mut().for_each(look_up);
        match &mut self.shape {
            Shape::Function(signature) => {
                signature.parameters.iter_mut().for_each(look_up);
                signature.failures.iter_mut().for_each(look_up);
                look_up(&mut signature.result);
            }
            Shape::Fields(fields) => {
                let types = fields.iter_mut().map(|field| &mut field.written_type);
                types.for_each(look_up);
            }
            Shape::Variants(variants) => {
                let fields = variants.iter_mut().flat_map(|variant| &mut variant.fields);
                fields
                    .map(|field| &mut field.written_type)
                    .for_each(look_up);
            }
            Shape::Type(written) => look_up(written),
            Shape::Nothing => {}
        }
    }
}

fn shared_list(
    shared: &mut [Box<[TypeParameter]>],
    number: Option<SharedParameters>,
) -> &mut [TypeParameter] {
    number.map_or(&mut [], |number| &mut shared[number as usize])
}

/// Finds the item that a type names, unless it is one of the type `parameters`.
fn find_type(
    names: &FileNames<'_>,
    scope: Scope<'_>,
    parameters: [&[TypeParameter]; 2],
    path: &str,
) -> Option<ItemId> {
    let mut parameters = parameters.into_iter().flatten();
    if parameters.any(|parameter| *parameter.name == *path) {
        None
    } else {
        resolve(scope, path, |name| names.find(name, || ())).item()
    }
}

fn look_up_bounds(parameters: &mut [TypeParameter], names: &FileNames<'_>, scope: Scope<'_>) {
    let bounds = parameters
        .iter_mut()
        .flat_map(|parameter| &mut parameter.bounds);
    for bound in bounds {
        look_up(bound, &|path| find_type(names, scope, [&[], &[]], path));
    }
}

/// Replaces the names in a type with the items that `find` gives for them.
pub(super) fn look_up(written: &mut TypeExpr, find: &dyn Fn(&str) -> Option<ItemId>) {
    match written {
        TypeExpr::Name(path, arguments) => {
            arguments.iter_mut().for_each(|part| look_up(part, find));
            if let Some(id) = find(path) {
                *written = TypeExpr::Item(id, std::mem::take(arguments));
            }
        }
        TypeExpr::Item(_, parts) | TypeExpr::Tuple(parts) => {
            parts.iter_mut().for_each(|part| look_up(part, find));
        }
        TypeExpr::List(element) => look_up(element, find),
        TypeExpr::Function(parameters, result) => {
            parameters.iter_mut().for_each(|part| look_up(part, find));
            look_up(result, find);
        }
        TypeExpr::Unknown | TypeExpr::Scalar(_) | TypeExpr::SelfType => {}
    }
}

const SOURCE_PART_BYTES: usize = 32 << 10;

/// Rewrites `std.sig`, which lists one declaration per line, so that the Blood grammar reads it.
///
/// Its names are complete, and its types are relative to the namespace of the declaration. An
/// `impl` line has no name and belongs to the namespace of the line before it. The result comes in
/// parts that can be parsed at the same time.
pub(super) fn standard_library_sources(signatures: &str) -> Vec<String> {
    let mut sources = Vec::new();
    let mut source = String::new();
    let mut current = "";
    for line in signatures.lines().filter(|line| !line.starts_with('#')) {
        let is_impl = line.starts_with("impl");
        let keyword = line.split(' ').find(|word| {
            matches!(
                *word,
                "fn" | "struct" | "enum" | "const" | "trait" | "service" | "layer" | "type"
            )
        });
        if let Some(keyword) = keyword.filter(|_| !is_impl) {
            let (_, declared) = line.split_once(keyword).unwrap_or_default();
            let namespace = namespace_of(path_prefix(declared.trim_start()));
            if namespace != current {
                current = namespace;
                if source.len() > SOURCE_PART_BYTES {
                    sources.push(std::mem::take(&mut source));
                }
                source.extend(["namespace ", namespace, "\n"]);
            }
        }
        source.push_str(&line.replace("{ .. }", "{ }").replace(", .. }", " }"));
        source.push_str(match keyword {
            _ if is_impl => ";\n",
            Some("trait" | "service" | "layer") if !line.contains(" = ") => " { }\n",
            Some("const") if !line.contains(" = ") => " = 0\n",
            _ => "\n",
        });
    }
    sources.push(source);
    sources
}

/// `std.text` for `std.text.split` and for `std.text.Builder.push`.
fn namespace_of(name: &str) -> &str {
    let mut dots = name.match_indices('.').map(|(dot, _)| dot);
    let end = dots
        .find(|dot| starts_uppercase(&name[dot + 1..]))
        .or_else(|| name.rfind('.'));
    &name[..end.unwrap_or(0)]
}

impl FileDeclarations {
    /// Reads declarations from the state of an earlier run. Numbers in them can be wrong if someone else
    /// wrote it.
    pub(super) fn from_state(written: &str) -> Option<Self> {
        let read: Self = serde_json::from_str(written).ok()?;
        read.is_sound().then_some(read)
    }

    /// Whether there are more declarations than the resolver takes from a file.
    pub(super) fn are_too_many(&self) -> bool {
        let parts = self.items.iter().map(|item| match &item.shape {
            Shape::Fields(fields) => fields.len(),
            Shape::Variants(variants) => {
                let fields = variants.iter().map(|variant| variant.fields.len());
                variants.len() + fields.sum::<usize>()
            }
            Shape::Function(_) | Shape::Type(_) | Shape::Nothing => 0,
        });
        self.items.len() + self.impls.len() + parts.sum::<usize>() > MAX_DECLARATIONS
    }

    /// Whether [`Self::collect`] can have made it. Only what would cost time, memory or a panic is
    /// checked.
    fn is_sound(&self) -> bool {
        let is_shared = |shared: Option<SharedParameters>| {
            shared.is_none_or(|number| (number as usize) < self.shared.len())
        };
        let is_name = |name: &str| name.len() <= 4 * MAX_NAME_BYTES;
        let are_few = |parameters: &[TypeParameter]| {
            parameters.len() <= MAX_TYPE_PARAMETERS
                && parameters.iter().all(|parameter| is_name(&parameter.name))
        };
        let has_few_failures = |shape: &Shape| match shape {
            Shape::Function(signature) => signature.failures.len() < MAX_TYPE_PARTS as usize,
            _ => true,
        };
        let functions = self.impls.iter().map(|declared| declared.functions.len());
        !self.are_too_many()
            && self.shared.iter().all(|parameters| are_few(parameters))
            && self.items.iter().all(|item| {
                is_shared(item.shared)
                    && are_few(&item.type_parameters)
                    && [&item.name, &item.namespace, &item.owner].map(|name| is_name(name))
                        == [true; 3]
                    && (item.kind != ItemKind::Layer || item.implements.len() <= MAX_SERVICES)
                    && has_few_failures(&item.shape)
            })
            && self.impls.iter().all(|declared| {
                is_shared(declared.shared)
                    && is_name(&declared.namespace)
                    && is_name(&declared.written)
                    && declared.functions.end as usize <= self.items.len()
            })
            // An impl can be inside others.
            && functions.sum::<usize>() <= MAX_ITEM_DEPTH as usize * self.items.len()
    }

    /// Looks up the names in all types, and turns the numbers in this file into those of the project.
    fn join_project(&mut self, names: &FileNames<'_>, before: Before) {
        for item in &mut self.items {
            item.file = names.file;
            item.look_up_types(names, shared_list(&mut self.shared, item.shared));
            item.shared = item.shared.map(|number| before.shared + number);
        }
        for declared in &mut self.impls {
            declared.file = names.file;
            let scope = Scope {
                namespace: &declared.namespace,
                owner: "",
            };
            let parameters = shared_list(&mut self.shared, declared.shared);
            look_up_bounds(parameters, names, scope);
            for written in [&mut declared.implemented, &mut declared.implementing] {
                look_up(written, &|path| {
                    find_type(names, scope, [&[], parameters], path)
                });
            }
            declared.shared = declared.shared.map(|number| before.shared + number);
            declared.functions.start += before.items;
            declared.functions.end += before.items;
        }
    }

    pub(super) fn collect(source: &str, root: Node<'_>) -> Self {
        let mut collector = Collector {
            source,
            namespace: Arc::from(""),
            depth: 0,
            lowercase_types: HashMap::new(),
            declarations: Self::default(),
        };
        collector.find_lowercase_types(root);
        collector.collect_items(root, None);
        let mut declarations = collector.declarations;
        declarations.items.shrink_to_fit();
        declarations.impls.shrink_to_fit();
        // In a broken source one can be inside another.
        declarations.impls.sort_by_key(|declared| declared.position);
        declarations
    }
}

/// What is around a function: a trait, service, layer or impl.
#[derive(Clone, Copy)]
struct Container<'a> {
    /// Full name of the trait, service, layer or implementing type.
    name: &'a str,
    /// See [`Item::owner`].
    owner: &'a Arc<str>,
    shared: Option<SharedParameters>,
    /// Whether its functions can only be called through the trait or service.
    hides_functions: bool,
}

struct Collector<'a> {
    source: &'a str,
    namespace: Arc<str>,
    depth: u32,
    /// Types that start with a lowercase letter, by namespace.
    lowercase_types: HashMap<Arc<str>, HashSet<String>>,
    declarations: FileDeclarations,
}

impl Collector<'_> {
    fn enter_namespace(&mut self, node: Node<'_>) {
        self.namespace = namespace_name(node, self.source);
    }

    fn find_lowercase_types(&mut self, root: Node<'_>) {
        for node in root.children() {
            if node.kind() == "namespace_item" {
                self.enter_namespace(node);
            } else if matches!(
                node.kind(),
                "struct_item" | "enum_item" | "type_item" | "trait_item" | "service_item"
            ) && let Some((name, _)) = declared_path(node, self.source)
                && !name.contains('.')
                && !starts_uppercase(&name)
            {
                let types = &mut self.lowercase_types;
                types
                    .entry(self.namespace.clone())
                    .or_default()
                    .insert(name);
            }
        }
        self.namespace = Arc::from("");
    }

    /// `shop.Line.total` for `Line.total` in the namespace `shop`. A path that starts with a
    /// lowercase name is complete, unless it starts with a type of this file. Follows
    /// `declared_binding` in `compiler/syntax/surface.blood` of the Blood compiler.
    fn full_name(&self, written: &str) -> String {
        let owner = written.rsplit_once('.').map(|(owner, _)| owner);
        let is_complete = !starts_uppercase(written)
            && owner.is_some_and(|owner| {
                let known = self.lowercase_types.get(&self.namespace);
                !known.is_some_and(|known| known.contains(owner))
            });
        if is_complete || self.namespace.is_empty() {
            written.to_owned()
        } else {
            format!("{}.{written}", self.namespace)
        }
    }

    fn collect_items(&mut self, parent: Node<'_>, container: Option<Container<'_>>) {
        if self.depth == MAX_ITEM_DEPTH {
            return;
        }
        self.depth += 1;
        for node in parent.children() {
            match node.kind() {
                "namespace_item" => self.enter_namespace(node),
                "impl_item" => self.collect_impl(node),
                "ERROR" => self.collect_items(node, container),
                _ => self.collect_item(node, container),
            }
        }
        self.depth -= 1;
    }

    fn collect_item(&mut self, node: Node<'_>, container: Option<Container<'_>>) {
        let source = self.source;
        // Where a brace is missing, the next declarations look as if they were inside.
        let container = container.filter(|_| matches!(node.kind(), "fn_item" | "const_item"));
        let kind = match node.kind() {
            "fn_item" if container.is_some_and(|container| container.hides_functions) => {
                ItemKind::Implementation
            }
            "fn_item" => ItemKind::Function,
            "struct_item" => ItemKind::Struct,
            "enum_item" => ItemKind::Enum,
            "trait_item" => ItemKind::Trait,
            "type_item" | "bundle_item" => ItemKind::Alias,
            "const_item" => ItemKind::Const,
            "service_item" => ItemKind::Service,
            "layer_item" => ItemKind::Layer,
            _ => return,
        };
        let Some((written, position)) = declared_path(node, source) else {
            return;
        };
        if written.len().max(self.namespace.len()) > MAX_NAME_BYTES {
            self.leave_out(node);
            return;
        }
        let name = match container {
            Some(container) => format!("{}.{written}", container.name),
            None => self.full_name(&written),
        };
        let is_private = child_of_kind(node, "visibility")
            .is_some_and(|visibility| text(visibility, source) == "priv");
        let owner = name.rsplit_once('.').map_or("", |(owner, _)| owner);
        let is_dotted = container.is_none() && *owner != *self.namespace;
        let mut item = Item {
            kind,
            name: name.as_str().into(),
            namespace: self.namespace.clone(),
            owner: match container {
                Some(container) => container.owner.clone(),
                None if is_dotted && !is_private => owner.into(),
                None => no_name(),
            },
            file: OUTSIDE,
            position,
            visibility: match is_private {
                false => Visibility::All,
                true if is_dotted && starts_uppercase(last_segment(owner)) => Visibility::File,
                true => Visibility::Package,
            },
            type_parameters: Box::default(),
            shared: container.and_then(|container| container.shared),
            shape: Shape::Nothing,
            implements: Box::default(),
        };
        let is_readable = !has_too_many_type_parameters(node);
        if is_readable {
            item.shape = match node.kind() {
                "fn_item" => Shape::Function(signature(node, source)),
                "struct_item" => Shape::Fields(fields(node, "field", source)),
                "enum_item" => Shape::Variants(variants(node, source)),
                "const_item" => Shape::Type(field_type(node, "type", source)),
                "type_item" => Shape::Type(field_type(node, "value", source)),
                "layer_item" => {
                    let parameters = child_of_kind(node, "parameters");
                    let fields = parameters.map(|list| fields(list, "parameter", source));
                    Shape::Fields(fields.unwrap_or_default())
                }
                _ => Shape::Nothing,
            };
            item.implements = match kind {
                ItemKind::Struct | ItemKind::Enum => derived_traits(node, source),
                ItemKind::Layer => {
                    let services = node.children_by_field_name("service");
                    let services = services.take(MAX_SERVICES);
                    services.map(|service| type_expr(service, source)).collect()
                }
                _ => Box::default(),
            };
            let own = type_parameters(node, source);
            if kind.has_functions() {
                item.shared = self.share(own);
            } else {
                item.type_parameters = own;
            }
        }
        let (owner, shared) = (item.owner.clone(), item.shared);
        self.declarations.items.push(item);
        if !is_readable {
            self.leave_out(node);
        } else if kind.has_functions() {
            let container = Container {
                name: &name,
                owner: &owner,
                shared,
                hides_functions: kind == ItemKind::Layer,
            };
            self.collect_items(node, Some(container));
        }
    }

    fn share(&mut self, parameters: Box<[TypeParameter]>) -> Option<SharedParameters> {
        if parameters.is_empty() {
            return None;
        }
        let shared = &mut self.declarations.shared;
        shared.push(parameters);
        Some(shared.len() as SharedParameters - 1)
    }

    fn leave_out(&mut self, node: Node<'_>) {
        let members = node
            .children()
            .filter(|child| matches!(child.kind(), "fn_item" | "const_item" | "variant"));
        for declaration in members.chain([node]) {
            if let Some((name, _)) = declared_path(declaration, self.source) {
                let left_out = &mut self.declarations.left_out;
                left_out.push(last_segment(&name).into());
            }
        }
    }

    fn collect_impl(&mut self, node: Node<'_>) {
        let (Some(implemented), Some(implementing)) = (
            node.child_by_field_name("trait"),
            node.child_by_field_name("type"),
        ) else {
            return;
        };
        let written = format!(
            "impl {} for {}",
            text(implemented, self.source),
            text(implementing, self.source)
        );
        if written.len() > MAX_NAME_BYTES || has_too_many_type_parameters(node) {
            return;
        }
        let shared = self.share(type_parameters(node, self.source));
        let name = self.full_name(path_prefix(text(implementing, self.source)));
        let container = Container {
            name: &name,
            owner: &no_name(),
            shared,
            hides_functions: true,
        };
        let first = self.declarations.items.len() as ItemId;
        self.collect_items(node, Some(container));
        let keyword = child_of_kind(node, "impl").unwrap_or(node);
        self.declarations.impls.push(Impl {
            implemented: type_expr(implemented, self.source),
            implementing: type_expr(implementing, self.source),
            shared,
            functions: first..self.declarations.items.len() as ItemId,
            namespace: self.namespace.clone(),
            file: OUTSIDE,
            written: written.into(),
            keyword: Position::of(keyword),
            position: Position::of(implementing),
        });
    }
}

/// The dotted name in a `namespace` line.
pub(super) fn namespace_name(node: Node<'_>, source: &str) -> Arc<str> {
    let path = path_of(node.children(), source);
    path.map_or_else(no_name, |(path, _)| path.into())
}

/// Whether a declaration or an impl has more than [`MAX_TYPE_PARAMETERS`], or one with too long a
/// name. Those in `where` count again.
pub(super) fn has_too_many_type_parameters(declaration: Node<'_>) -> bool {
    let lists = declaration
        .children()
        .filter(|child| matches!(child.kind(), "type_parameters" | "where_clause"));
    let mut parameters = lists.flat_map(|list| list.named_children()).enumerate();
    parameters.any(|(index, parameter)| {
        let name = parameter.child_by_field_name("name");
        index >= MAX_TYPE_PARAMETERS || name.is_some_and(is_long_name)
    })
}

fn is_long_name(name: Node<'_>) -> bool {
    name.byte_range().len() > MAX_NAME_BYTES
}

pub(super) fn text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source
        .get(node.start_byte()..node.end_byte())
        .unwrap_or_default()
}

/// The text of a name, without the `r#` that lets it be a keyword.
pub(super) fn name_text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    let written = text(node, source);
    written.strip_prefix("r#").unwrap_or(written)
}

pub(super) fn is_name(node: &Node<'_>) -> bool {
    matches!(node.kind(), "identifier" | "raw_identifier")
}

pub(super) fn child_of_kind<'tree>(node: Node<'tree>, kind: &str) -> Option<Node<'tree>> {
    node.children().find(|child| child.kind() == kind)
}

/// Joins names with dots, and gives the position of the last one.
fn path_of<'tree>(
    nodes: impl Iterator<Item = Node<'tree>>,
    source: &str,
) -> Option<(String, Position)> {
    let mut path = String::new();
    let mut position = None;
    for name in nodes.filter(|node| is_name(node) && !node.is_missing()) {
        if !path.is_empty() {
            path.push('.');
        }
        path.push_str(name_text(name, source));
        position = Some(Position::of(name));
    }
    Some((path, position?))
}

pub(super) fn declared_path(node: Node<'_>, source: &str) -> Option<(String, Position)> {
    path_of(node.children_by_field_name("name"), source)
}

fn fields(parent: Node<'_>, kind: &str, source: &str) -> Box<[Field]> {
    let fields = parent.children().filter(|child| child.kind() == kind);
    fields
        .filter_map(|field| {
            let name = field.child_by_field_name("name");
            let name = name.filter(|name| !is_long_name(*name))?;
            Some(Field {
                name: name_text(name, source).into(),
                written_type: field_type(field, "type", source),
                position: Position::of(name),
            })
        })
        .collect()
}

fn variants(node: Node<'_>, source: &str) -> Box<[Variant]> {
    let variants = node.children().filter(|child| child.kind() == "variant");
    variants
        .filter_map(|variant| {
            let name = variant.child_by_field_name("name");
            let name = name.filter(|name| !is_long_name(*name))?;
            let mut fields = fields(variant, "field", source);
            if fields.is_empty() {
                let types = variant.children().filter(is_type);
                fields = types
                    .map(|written| Field {
                        name: Box::default(),
                        written_type: type_expr(written, source),
                        position: Position::of(written),
                    })
                    .collect();
            }
            Some(Variant {
                name: name_text(name, source).into(),
                position: Position::of(name),
                fields,
            })
        })
        .collect()
}

fn derived_traits(node: Node<'_>, source: &str) -> Box<[TypeExpr]> {
    let derives = node.children().filter(|child| {
        child.kind() == "attribute"
            && child
                .named_children()
                .next()
                .is_some_and(|name| text(name, source) == "derive")
    });
    derives
        .flat_map(|derive| {
            let arguments = derive
                .children()
                .filter(|child| child.kind() == "attribute_argument");
            arguments
                .map(|argument| TypeExpr::Name(text(argument, source).into(), Box::default()))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn type_parameters(node: Node<'_>, source: &str) -> Box<[TypeParameter]> {
    let mut parameters: Vec<(Box<str>, Vec<TypeExpr>)> = Vec::new();
    // A `where` clause repeats a parameter to add bounds to it.
    for list in node
        .children()
        .filter(|child| matches!(child.kind(), "type_parameters" | "where_clause"))
    {
        for parameter in list
            .children()
            .filter(|child| child.kind() == "type_parameter")
        {
            let Some(name) = node_field_text(parameter, source, "name") else {
                continue;
            };
            let bounds = parameter.children().filter(is_type);
            let bounds = bounds.map(|bound| type_expr(bound, source));
            match parameters.iter_mut().find(|(known, _)| **known == *name) {
                Some((_, known)) => known.extend(bounds),
                None => {
                    let bounds = bounds.collect();
                    parameters.push((name.into(), bounds));
                }
            }
        }
    }
    let own = parameters.into_iter().map(|(name, bounds)| TypeParameter {
        name,
        bounds: bounds.into(),
    });
    own.collect()
}

fn signature(node: Node<'_>, source: &str) -> Signature {
    let parameters = child_of_kind(node, "parameters").map(|list| {
        list.children()
            .filter(|child| child.kind() == "parameter")
            .map(|parameter| field_type(parameter, "type", source))
            .collect()
    });
    let failures = child_of_kind(node, "fails_clause").map(|clause| {
        let paths = paths_in(clause).into_iter();
        paths
            .filter_map(|path| path_of(path.into_iter(), source))
            .map(|(path, _)| TypeExpr::Name(path.into(), Box::default()))
            .collect::<Box<[_]>>()
    });
    let failures = failures.filter(|failures| failures.len() < MAX_TYPE_PARTS as usize);
    Signature {
        parameters: parameters.unwrap_or_default(),
        result: result_type(node, source),
        failures: failures.unwrap_or_default(),
    }
}

/// The dotted paths in a clause such as `needs { std.sys.Fs, Clock }` or `fails Bad`.
pub(super) fn paths_in(clause: Node<'_>) -> Vec<Vec<Node<'_>>> {
    let list = child_of_kind(clause, "brace_list")
        .or_else(|| child_of_kind(clause, "path"))
        .unwrap_or(clause);
    let mut paths: Vec<Vec<Node<'_>>> = Vec::new();
    let mut continues = false;
    for child in list.children() {
        let name = match child.kind() {
            "path_segment" => child.children().next().unwrap_or(child),
            _ => child,
        };
        if is_name(&name) {
            match paths.last_mut() {
                Some(path) if continues => path.push(name),
                _ => paths.push(vec![name]),
            }
        }
        continues = child.kind() == ".";
    }
    paths
}

fn field_type(node: Node<'_>, field: &str, source: &str) -> TypeExpr {
    TypeReader::read_whole(source, |reader| reader.field(node, field, MAX_TYPE_DEPTH))
}

/// The type after `->`, which is `()` when nothing is written.
fn result_type(node: Node<'_>, source: &str) -> TypeExpr {
    TypeReader::read_whole(source, |reader| reader.result(node, MAX_TYPE_DEPTH))
}

/// Reads a type. `view T` and `dyn T` count as `T`, because they have its members.
pub(super) fn type_expr(node: Node<'_>, source: &str) -> TypeExpr {
    TypeReader::read_whole(source, |reader| reader.read(node, MAX_TYPE_DEPTH))
}

pub(super) fn is_type(node: &Node<'_>) -> bool {
    matches!(
        node.kind(),
        "type_path"
            | "scalar_type"
            | "self_type"
            | "view_type"
            | "dyn_type"
            | "closure_type"
            | "single_closure_type"
            | "pipe_closure_type"
            | "fn_type"
            | "tuple_type"
            | "slice_type"
            | "array_type"
    )
}

struct TypeReader<'a> {
    source: &'a str,
    parts_left: Cell<u32>,
}

impl<'a> TypeReader<'a> {
    fn read_whole(source: &'a str, read: impl FnOnce(&Self) -> TypeExpr) -> TypeExpr {
        let reader = Self {
            source,
            parts_left: Cell::new(MAX_TYPE_PARTS),
        };
        let found = read(&reader);
        if reader.parts_left.get() == 0 {
            return TypeExpr::Unknown;
        }
        found
    }

    fn read(&self, node: Node<'_>, depth: u32) -> TypeExpr {
        let Some(depth) = depth.checked_sub(1) else {
            return TypeExpr::Unknown;
        };
        let parts_left = self.parts_left.get().saturating_sub(1);
        self.parts_left.set(parts_left);
        if parts_left == 0 {
            return TypeExpr::Unknown;
        }
        match node.kind() {
            "scalar_type" => {
                let name = text(node, self.source);
                let scalar = SCALARS.into_iter().find(|scalar| *scalar == name);
                scalar.map_or(TypeExpr::Unknown, TypeExpr::Scalar)
            }
            "self_type" => TypeExpr::SelfType,
            "type_path" => self.named(node, depth),
            "view_type" | "dyn_type" => first(self.all_in(node, depth)),
            "slice_type" | "array_type" => {
                TypeExpr::List(Box::new(first(self.all_in(node, depth))))
            }
            "tuple_type" => {
                let parts = self.all_in(node, depth);
                if parts.len() == 1 {
                    first(parts)
                } else {
                    TypeExpr::Tuple(parts)
                }
            }
            "closure_type" | "pipe_closure_type" => {
                let parameters = node
                    .children()
                    .filter(|child| child.kind() == "closure_type_parameter")
                    .map(|parameter| self.field(parameter, "type", depth))
                    .collect();
                TypeExpr::Function(parameters, Box::new(self.result(node, depth)))
            }
            "single_closure_type" => {
                let parameters = Box::new([self.field(node, "parameter", depth)]);
                TypeExpr::Function(parameters, Box::new(self.result(node, depth)))
            }
            "fn_type" => {
                let result = node.child_by_field_name("return");
                let parameters = node
                    .children()
                    .filter(|child| is_type(child) && Some(*child) != result)
                    .map(|parameter| self.read(parameter, depth))
                    .collect();
                TypeExpr::Function(parameters, Box::new(self.result(node, depth)))
            }
            _ => TypeExpr::Unknown,
        }
    }

    fn named(&self, node: Node<'_>, depth: u32) -> TypeExpr {
        let mut path = String::new();
        let mut arguments = Box::default();
        for segment in node.children() {
            let Some(name) = segment.children().next() else {
                continue;
            };
            if !path.is_empty() {
                path.push('.');
            }
            path.push_str(name_text(name, self.source));
            if let Some(list) = child_of_kind(segment, "type_arguments") {
                arguments = self.all_in(list, depth);
            }
        }
        if path == "buf" {
            return TypeExpr::List(Box::new(first(arguments)));
        }
        TypeExpr::Name(path.into(), arguments)
    }

    fn all_in(&self, parent: Node<'_>, depth: u32) -> Box<[TypeExpr]> {
        let types = parent.children().filter(is_type);
        types.map(|written| self.read(written, depth)).collect()
    }

    fn field(&self, node: Node<'_>, field: &str, depth: u32) -> TypeExpr {
        let written = node.child_by_field_name(field);
        written.map_or(TypeExpr::Unknown, |written| self.read(written, depth))
    }

    fn result(&self, node: Node<'_>, depth: u32) -> TypeExpr {
        let written = node.child_by_field_name("return");
        written.map_or_else(
            || TypeExpr::Tuple(Box::default()),
            |written| self.read(written, depth),
        )
    }
}

fn first(types: Box<[TypeExpr]>) -> TypeExpr {
    types.into_iter().next().unwrap_or(TypeExpr::Unknown)
}
