//! Resolve Rust type paths, generic bounds and associated types in item signatures and bodies.
//! The project caches signatures without source links. Per-file resolution records lookup
//! dependencies through `View` and links type names at their use sites.

use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use crate::ast::{
    Argument, Ast, Field, Import, Item, ItemData, List, Name, Names, ParameterKind, PathId,
    Segment, SelfKind, Span, Type, TypeId,
};
use crate::cfg::Removal;
use crate::project::{
    CORE, Code, Crate, Def, DefId, Head, ImplHeader, Lang, Meaning, ModuleId, Primitive, Project,
    Res, STD, Space,
};
use crate::stable::Question;
use crate::tokens::{Expansion, Snippet, Token};
use crate::work::Work;

/// Expansion limit for substitutions such as `type A<T> = (T, T)`.
pub(crate) const MAX_SIZE: usize = 500;

fn are_large<'t>(mut types: impl Iterator<Item = &'t Ty>) -> bool {
    let mut left = MAX_SIZE;
    let count = &mut |_: &Ty| {
        left = left.saturating_sub(1);
        left == 0
    };
    types.any(|ty| ty.any(count))
}

/// Oversized type lists retain their arity with unknown entries.
/// Empty lists need neither an allocation nor a shared reference count.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct Args(Option<Arc<[Ty]>>);

impl Deref for Args {
    type Target = [Ty];

    fn deref(&self) -> &[Ty] {
        self.0.as_deref().unwrap_or_default()
    }
}

impl Args {
    fn bounded(types: impl AsRef<[Ty]> + Into<Arc<[Ty]>>) -> Self {
        let slice = types.as_ref();
        if slice.is_empty() {
            return Self::default();
        }
        if are_large(slice.iter()) {
            return Self(Some(
                std::iter::repeat_n(Ty::Unknown, slice.len()).collect(),
            ));
        }
        Self(Some(types.into()))
    }
}

impl From<Vec<Ty>> for Args {
    fn from(types: Vec<Ty>) -> Self {
        Self::bounded(types)
    }
}

impl From<&[Ty]> for Args {
    fn from(types: &[Ty]) -> Self {
        Self::bounded(types)
    }
}

impl<const COUNT: usize> From<[Ty; COUNT]> for Args {
    fn from(types: [Ty; COUNT]) -> Self {
        Self::bounded(types)
    }
}

impl FromIterator<Ty> for Args {
    fn from_iter<I: IntoIterator<Item = Ty>>(types: I) -> Self {
        types.into_iter().collect::<Vec<_>>().into()
    }
}

/// A nested type becomes unknown at the expansion limit.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Inner(Arc<Ty>);

impl Inner {
    pub(crate) fn ty(&self) -> Ty {
        self.0.as_ref().clone()
    }
}

impl Deref for Inner {
    type Target = Ty;

    fn deref(&self) -> &Ty {
        &self.0
    }
}

impl From<Ty> for Inner {
    fn from(ty: Ty) -> Self {
        let is_large = are_large(std::iter::once(&ty));
        Self(Arc::new(if is_large { Ty::Unknown } else { ty }))
    }
}

/// Oversized bounds retain trait identities and arities but lose associated type bindings.
/// Empty lists need neither an allocation nor a shared reference count.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct Bounds(Option<Arc<[Bound]>>);

impl Deref for Bounds {
    type Target = [Bound];

    fn deref(&self) -> &[Bound] {
        self.0.as_deref().unwrap_or_default()
    }
}

impl From<Vec<Bound>> for Bounds {
    fn from(mut bounds: Vec<Bound>) -> Self {
        if bounds.is_empty() {
            return Self::default();
        }
        let types = bounds.iter().flat_map(|bound| {
            let bindings = bound.bindings.iter().map(|(_, ty)| ty);
            bound.arguments.iter().chain(bindings)
        });
        if are_large(types) {
            for bound in &mut bounds {
                bound.arguments = vec![Ty::Unknown; bound.arguments.len()].into();
                bound.bindings = Bindings::default();
            }
        }
        Self(Some(bounds.into()))
    }
}

impl FromIterator<Bound> for Bounds {
    fn from_iter<I: IntoIterator<Item = Bound>>(bounds: I) -> Self {
        bounds.into_iter().collect::<Vec<_>>().into()
    }
}

/// Associated type bindings; empty lists avoid allocating an `Arc`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct Bindings(Option<Arc<[(Name, Ty)]>>);

impl Deref for Bindings {
    type Target = [(Name, Ty)];

    fn deref(&self) -> &[(Name, Ty)] {
        self.0.as_deref().unwrap_or_default()
    }
}

impl From<Vec<(Name, Ty)>> for Bindings {
    fn from(bindings: Vec<(Name, Ty)>) -> Self {
        if bindings.is_empty() {
            Self::default()
        } else {
            Self(Some(bindings.into()))
        }
    }
}

impl<const COUNT: usize> From<[(Name, Ty); COUNT]> for Bindings {
    fn from(bindings: [(Name, Ty); COUNT]) -> Self {
        if COUNT == 0 {
            Self::default()
        } else {
            Self(Some(bindings.into()))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Ty {
    /// Compatible with any type, but insufficient to prove a match.
    Unknown,
    /// Known to come from outside the repository.
    External,
    Never,
    Primitive(Primitive),
    /// A struct, enum or union.
    Adt(DefId, Args),
    Ref(bool, Inner),
    Pointer(bool, Inner),
    Slice(Inner),
    /// `None` for unknown lengths.
    Array(Inner, Option<u32>),
    Tuple(Args),
    /// Parameters followed by the result.
    Function(Args),
    Dyn(Bounds),
    /// Opaque type known only by its bounds.
    Impl(Bounds),
    /// Enclosing trait or impl parameters precede member parameters. Trait `Self` is index 0.
    Parameter(u16),
    /// Unresolved associated type `<own as through>::name`.
    Projection(Arc<Projection>),
    /// Body-local inference variable.
    Var(u32),
    Closure(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Projection {
    pub own: Ty,
    pub through: DefId,
    pub arguments: Args,
    pub name: Name,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Bound {
    /// `None` for external or unresolved traits.
    pub implemented: Option<DefId>,
    /// Distinguishes an external trait from an unresolved one.
    pub is_outside: bool,
    /// Excludes `Self`.
    pub arguments: Args,
    /// Associated type bindings such as `Item = u8`.
    pub bindings: Bindings,
}

impl Bound {
    pub(crate) fn plain(implemented: DefId) -> Self {
        Self {
            implemented: Some(implemented),
            is_outside: false,
            arguments: Args::default(),
            bindings: Bindings::default(),
        }
    }

    fn change<F: FnMut(&Ty) -> Option<Ty>>(&self, change: &mut F) -> Option<Self> {
        let arguments = change_all(&self.arguments, change);
        let mut bindings = None;
        for (index, (_, bound)) in self.bindings.iter().enumerate() {
            if let Some(new) = bound.change(change) {
                bindings.get_or_insert_with(|| self.bindings.to_vec())[index].1 = new;
            }
        }
        if arguments.is_none() && bindings.is_none() {
            return None;
        }
        Some(Self {
            implemented: self.implemented,
            is_outside: self.is_outside,
            arguments: arguments.unwrap_or_else(|| self.arguments.clone()),
            bindings: bindings.map_or_else(|| self.bindings.clone(), Bindings::from),
        })
    }

    pub(crate) fn substitute(&self, arguments: &[Ty]) -> Self {
        let mut change = |ty: &Ty| ty.parameter_from(arguments);
        self.change(&mut change).unwrap_or_else(|| self.clone())
    }

    pub(crate) fn map<F: FnMut(&Ty) -> Option<Ty>>(&self, change: &mut F) -> Self {
        self.change(change).unwrap_or_else(|| self.clone())
    }
}

fn change_all<F: FnMut(&Ty) -> Option<Ty>>(list: &Args, change: &mut F) -> Option<Args> {
    if let [ty] = &**list {
        return ty.change(change).map(|new| [new].into());
    }
    let mut changed: Option<Vec<Ty>> = None;
    for (index, ty) in list.iter().enumerate() {
        if let Some(new) = ty.change(change) {
            changed.get_or_insert_with(|| list.to_vec())[index] = new;
        }
    }
    changed.map(Args::from)
}

impl Ty {
    pub(crate) fn unit() -> Self {
        Self::Tuple(Args::default())
    }

    pub(crate) fn reference(self) -> Self {
        Self::Ref(false, self.into())
    }

    pub(crate) fn project(projection: Projection) -> Self {
        let own = std::iter::once(&projection.own);
        if are_large(own.chain(projection.arguments.iter())) {
            return Self::Unknown;
        }
        Self::Projection(Arc::new(projection))
    }

    pub(crate) fn bool() -> Self {
        Self::Primitive(Primitive::BOOL)
    }

    pub(crate) fn is_unit(&self) -> bool {
        matches!(self, Self::Tuple(parts) if parts.is_empty())
    }

    /// Descend when `change` returns `None`; return `None` if no part was replaced.
    pub(crate) fn change<F: FnMut(&Ty) -> Option<Ty>>(&self, change: &mut F) -> Option<Self> {
        if let Some(new) = change(self) {
            return Some(new);
        }
        Some(match self {
            Self::Adt(def, arguments) => Self::Adt(*def, change_all(arguments, change)?),
            Self::Ref(is_mutable, inner) => Self::Ref(*is_mutable, inner.change(change)?.into()),
            Self::Pointer(is_mutable, inner) => {
                Self::Pointer(*is_mutable, inner.change(change)?.into())
            }
            Self::Slice(inner) => Self::Slice(inner.change(change)?.into()),
            Self::Array(inner, length) => Self::Array(inner.change(change)?.into(), *length),
            Self::Tuple(parts) => Self::Tuple(change_all(parts, change)?),
            Self::Function(parts) => Self::Function(change_all(parts, change)?),
            Self::Dyn(bounds) => Self::Dyn(change_bounds(bounds, change)?),
            Self::Impl(bounds) => Self::Impl(change_bounds(bounds, change)?),
            Self::Projection(projection) => {
                let own = projection.own.change(change);
                let arguments = change_all(&projection.arguments, change);
                if own.is_none() && arguments.is_none() {
                    return None;
                }
                Self::project(Projection {
                    own: own.unwrap_or_else(|| projection.own.clone()),
                    through: projection.through,
                    arguments: arguments.unwrap_or_else(|| projection.arguments.clone()),
                    name: projection.name,
                })
            }
            _ => return None,
        })
    }

    fn parameter_from(&self, arguments: &[Ty]) -> Option<Self> {
        match self {
            Self::Parameter(number) => {
                let found = arguments.get(*number as usize);
                Some(found.cloned().unwrap_or(Self::Unknown))
            }
            _ => None,
        }
    }

    pub(crate) fn substitute(&self, arguments: &[Ty]) -> Self {
        let mut change = |ty: &Self| ty.parameter_from(arguments);
        self.change(&mut change).unwrap_or_else(|| self.clone())
    }

    pub(crate) fn any<F: FnMut(&Ty) -> bool>(&self, test: &mut F) -> bool {
        if test(self) {
            return true;
        }
        match self {
            Self::Ref(_, inner)
            | Self::Pointer(_, inner)
            | Self::Slice(inner)
            | Self::Array(inner, _) => inner.any(test),
            Self::Adt(_, parts) | Self::Tuple(parts) | Self::Function(parts) => {
                parts.iter().any(|part| part.any(test))
            }
            Self::Dyn(bounds) | Self::Impl(bounds) => bounds.iter().any(|bound| {
                bound.arguments.iter().any(|ty| ty.any(test))
                    || bound.bindings.iter().any(|(_, ty)| ty.any(test))
            }),
            Self::Projection(projection) => {
                projection.own.any(test) || projection.arguments.iter().any(|ty| ty.any(test))
            }
            _ => false,
        }
    }

    fn size(&self) -> usize {
        let mut size = 0;
        self.any(&mut |_| {
            size += 1;
            false
        });
        size
    }

    /// Impl lookup key; `None` cannot narrow the candidate set.
    pub(crate) fn head(&self) -> Option<Head> {
        Some(match self {
            Self::External => Head::External,
            Self::Never => Head::Never,
            Self::Primitive(primitive) => Head::Primitive(*primitive),
            Self::Adt(def, _) => Head::Adt(*def),
            Self::Ref(..) => Head::Ref,
            Self::Pointer(..) => Head::Pointer,
            Self::Slice(_) => Head::Slice,
            Self::Array(..) => Head::Array,
            Self::Tuple(_) => Head::Tuple,
            Self::Function(_) => Head::Function,
            Self::Dyn(bounds) => match bounds.first()?.implemented {
                Some(implemented) => Head::Dyn(implemented),
                None => Head::External,
            },
            _ => return None,
        })
    }
}

fn change_bounds<F: FnMut(&Ty) -> Option<Ty>>(bounds: &Bounds, change: &mut F) -> Option<Bounds> {
    let mut changed: Option<Vec<Bound>> = None;
    for (index, bound) in bounds.iter().enumerate() {
        if let Some(new) = bound.change(change) {
            changed.get_or_insert_with(|| bounds.to_vec())[index] = new;
        }
    }
    changed.map(Bounds::from)
}

/// Link destination before conversion to SCIP symbols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Target {
    Def(DefId),
    Module(ModuleId),
    Variant(DefId, u16),
    /// Definition, variant or [`NO_VARIANT`], and field.
    Field(DefId, u16, u16),
    /// Owner and index within its own generic parameters.
    Parameter(DefId, u16),
    Local(u32),
    /// No repository target.
    Outside,
    /// Unresolved; a local definition remains possible.
    Open,
}

/// Sentinel for non-variant fields and exclusive limit on variant and field indices.
pub(crate) const NO_VARIANT: u16 = u16::MAX;

impl From<Res> for Target {
    fn from(res: Res) -> Self {
        match res {
            Res::Module(module) => Self::Module(module),
            Res::Def(def) => Self::Def(def),
            Res::Variant(def, variant) => Self::Variant(def, variant),
            Res::Primitive(_) | Res::External => Self::Outside,
            Res::Unknown => Self::Open,
        }
    }
}

/// Project access that records lookup dependencies for incremental file resolution.
pub(crate) struct View<'p> {
    project: &'p Project,
    pub names: &'p Names,
    pub lang: &'p Lang,
    /// Disabled for shared project work.
    asked: Option<RefCell<FxHashSet<Question>>>,
    /// Current `cfg` context.
    removal: Cell<Removal>,
    /// Fallback search includes all removed candidates.
    allows_removed: Cell<bool>,
    has_skipped: Cell<bool>,
    /// Flags that could change a lookup result.
    disputed_by: Rc<Cell<Removal>>,
    /// Declarations from enclosing macro expansions, innermost last.
    made: RefCell<Vec<Made>>,
    work: Rc<Work>,
}

/// Block declaration from a macro expansion, absent from the project index.
pub(crate) struct Made {
    /// `None` denotes a glob import.
    pub name: Option<Name>,
    pub meaning: Meaning,
    /// Number of outer locals this declaration can shadow.
    pub variables: usize,
}

/// Per-definition work limit for resolving types within a header.
const MAX_HEADER_WORK: usize = 10_000;
/// Project work charged per step of cached signature resolution.
const HEADER_COST: usize = 16;

impl<'p> View<'p> {
    pub(crate) fn new(project: &'p Project, work: Work) -> Self {
        Self {
            asked: Some(RefCell::default()),
            ..Self::silent(project, Rc::new(work), Rc::default())
        }
    }

    fn silent(project: &'p Project, work: Rc<Work>, disputed_by: Rc<Cell<Removal>>) -> Self {
        Self {
            project,
            names: &project.names,
            lang: &project.lang,
            asked: None,
            removal: Cell::default(),
            allows_removed: Cell::new(false),
            has_skipped: Cell::new(false),
            disputed_by,
            made: RefCell::default(),
            work,
        }
    }

    pub(crate) fn spend(&self, steps: usize) -> bool {
        self.work.spend(steps)
    }

    pub(crate) fn is_spent(&self) -> bool {
        self.work.is_spent()
    }

    pub(crate) fn removal(&self) -> Removal {
        self.removal.get()
    }

    /// Removed candidates need a shared `cfg` flag unless fallback lookup is enabled.
    pub(crate) fn keeps(&self, removal: Removal) -> bool {
        let keeps =
            removal.is_kept() || removal.shares_flag(self.removal()) || self.allows_removed.get();
        if !keeps {
            self.has_skipped.set(true);
        }
        keeps
    }

    pub(crate) fn allow_removed(&self, allows: bool) {
        self.allows_removed.set(allows);
    }

    /// Swap the flag tracking rejected candidates across nested searches.
    pub(crate) fn replace_skipped(&self, value: bool) -> bool {
        self.has_skipped.replace(value)
    }

    /// Returns the previous `cfg` context for restoration.
    pub(crate) fn set_removal(&self, removal: Removal) -> Removal {
        self.removal.replace(removal)
    }

    fn seen(&self, meaning: Meaning) -> Meaning {
        let disputed_by = self.disputed_by.get().and(meaning.disputed_by);
        self.disputed_by.set(disputed_by);
        meaning.seen_by(self.removal())
    }

    pub(crate) fn into_asked(self) -> FxHashSet<Question> {
        self.asked.map(RefCell::into_inner).unwrap_or_default()
    }

    /// Record one dependency on the definition, not its individual lookups.
    fn for_other(&self, id: DefId) -> Self {
        self.ask_def(id);
        Self {
            removal: Cell::new(self.removal().and(self.project.def(id).removal)),
            ..Self::silent(
                self.project,
                Rc::clone(&self.work),
                Rc::clone(&self.disputed_by),
            )
        }
    }

    /// Only for queries whose answers are stable while symbols are unchanged.
    pub(crate) fn unrecorded(&self) -> &'p Project {
        self.project
    }

    fn ask(&self, question: Question) {
        if let Some(asked) = &self.asked {
            asked.borrow_mut().insert(question);
        }
    }

    fn ask_def(&self, id: DefId) {
        if !self.project.is_std(id) {
            self.ask(Question::Def(id));
        }
    }

    fn ask_meaning(&self, meaning: Meaning) {
        for res in meaning.each.into_iter().flatten() {
            match res {
                Res::Def(def) | Res::Variant(def, _) => self.ask_def(def),
                Res::Module(module) => self.ask(Question::Module(module)),
                Res::Primitive(_) | Res::External | Res::Unknown => {}
            }
        }
    }

    fn ask_path(&self, ast: &Ast, path: PathId) {
        for segment in ast.segments(path) {
            self.ask(Question::Scope(segment.name));
        }
    }

    pub(crate) fn is_std(&self, id: DefId) -> bool {
        self.project.is_std(id)
    }

    pub(crate) fn item(&self, id: DefId) -> &'p Item {
        self.ask_def(id);
        self.project.item(id)
    }

    pub(crate) fn def(&self, id: DefId) -> &'p Def {
        self.ask_def(id);
        self.project.def(id)
    }

    pub(crate) fn ast(&self, id: DefId) -> &'p Ast {
        self.ask_def(id);
        self.project.ast(id)
    }

    pub(crate) fn types(&self, id: DefId) -> &'p DefTypes {
        self.ask_def(id);
        let types = self.project.types(id);
        match &types.elsewhere {
            Some((removal, elsewhere)) if removal.shares_flag(self.removal()) => elsewhere,
            _ => types,
        }
    }

    pub(crate) fn header(&self, id: DefId) -> Option<ImplHeader> {
        self.ask_def(id);
        self.project.header(id)
    }

    pub(crate) fn is_trait(&self, id: DefId) -> bool {
        self.ask_def(id);
        self.project.is_trait(id)
    }

    pub(crate) fn scope_of(&self, id: DefId) -> ModuleId {
        self.project.scope_of(id)
    }

    pub(crate) fn module_of(&self, id: DefId) -> Option<ModuleId> {
        self.project.module_of(id)
    }

    pub(crate) fn is_file(&self, id: ModuleId) -> bool {
        self.ask(Question::Module(id));
        self.project.module(id).file.is_some()
    }

    pub(crate) fn module_name(&self, id: ModuleId) -> &'p str {
        self.project.names.text(self.project.module(id).name)
    }

    pub(crate) fn is_outside(&self, target: Target) -> bool {
        match target {
            Target::Def(def) | Target::Variant(def, _) | Target::Field(def, ..) => self.is_std(def),
            Target::Module(module) => self.project.module(module).krate == STD,
            Target::Outside => true,
            _ => false,
        }
    }

    pub(crate) fn crate_at(&self, id: ModuleId) -> &'p Crate {
        self.project.crate_at(id)
    }

    pub(crate) fn removal_by(&self, module: ModuleId, condition: Option<&str>) -> Removal {
        self.project.removal(module, condition)
    }

    pub(crate) fn std_item(&self, path: &str) -> Option<DefId> {
        self.project.std_item(path)
    }

    pub(crate) fn as_type(&self, res: Res) -> Res {
        self.project.as_type(res)
    }

    pub(crate) fn declares(&self, name: Name) -> bool {
        self.ask(Question::Declared(name));
        self.project.declares(name)
    }

    /// Without a known owner, a locally declared name remains open.
    pub(crate) fn undeclared(&self, name: Name) -> Target {
        match self.declares(name) {
            true => Target::Open,
            false => Target::Outside,
        }
    }

    /// External types can still have local trait impls.
    fn member_of_outside(&self, name: Name) -> Target {
        let is_own = |ids: &[DefId]| ids.iter().any(|id| !self.is_std(*id));
        let is_implemented = |(implemented, _): &(DefId, DefId)| {
            is_own(self.trait_impls(*implemented, Some(Head::External)))
                || is_own(self.trait_impls(*implemented, None))
        };
        let traits = self.traits_with(name);
        let is_open = !self.spend(traits.len())
            || !self.inherent(Head::External, name).is_empty()
            || traits.iter().any(is_implemented);
        match is_open {
            true => Target::Open,
            false => Target::Outside,
        }
    }

    pub(crate) fn derives(&self, id: DefId, implemented: DefId) -> bool {
        self.ask_def(id);
        self.project.derives(id, implemented)
    }

    pub(crate) fn derives_more(&self, id: DefId) -> bool {
        self.ask_def(id);
        self.project.derives_more(id)
    }

    pub(crate) fn variant_number(&self, id: DefId, name: Name) -> Option<u16> {
        if let ItemData::Enum { variants, .. } = &self.item(id).data {
            self.spend(variants.len());
        }
        self.project.variant_number(id, name, self.removal())
    }

    pub(crate) fn field_number(&self, id: DefId, variant: u16, name: Name) -> Option<u16> {
        if let ItemData::Struct { fields, .. } = &self.item(id).data {
            self.spend(fields.len() / 16);
        }
        self.project.field_number(id, variant, name, self.removal())
    }

    pub(crate) fn has_field(&self, from: ModuleId, id: DefId, name: Name) -> bool {
        self.field_number(id, NO_VARIANT, name)
            .is_some_and(|number| {
                let field = self.field(id, NO_VARIANT, number);
                field.is_some_and(|field| self.keeps(field.removal))
                    && self.sees_field(from, id, number)
            })
    }

    pub(crate) fn fields(&self, id: DefId, variant: u16) -> Option<&'p [Field]> {
        match &self.item(id).data {
            ItemData::Struct { fields, .. } => Some(fields),
            ItemData::Enum { variants, .. } => Some(&variants.get(variant as usize)?.fields),
            _ => None,
        }
    }

    pub(crate) fn field(&self, id: DefId, variant: u16, number: u16) -> Option<&'p Field> {
        self.fields(id, variant)?.get(number as usize)
    }

    pub(crate) fn sees_field(&self, from: ModuleId, id: DefId, number: u16) -> bool {
        self.ask_def(id);
        self.project.sees_field(from, id, number)
    }

    pub(crate) fn sees_item(&self, from: ModuleId, id: DefId) -> bool {
        self.ask_def(id);
        self.project.sees_item(from, id)
    }

    /// Returns the stack length to restore with [`Self::forget_made`].
    pub(crate) fn add_made(&self, made: Vec<Made>) -> usize {
        let mut all = self.made.borrow_mut();
        let count = all.len();
        all.extend(made);
        count
    }

    pub(crate) fn forget_made(&self, count: usize) {
        self.made.borrow_mut().truncate(count);
    }

    /// Only declarations inside the variable's scope can shadow it.
    fn made(&self, name: Name, variable: Option<usize>) -> Meaning {
        let made = self.made.borrow();
        self.spend(made.len());
        let inside = made.iter().rev();
        let inside =
            inside.take_while(|made| variable.is_none_or(|variable| variable < made.variables));
        inside.fold(Meaning::default(), |found, made| match made.name {
            Some(own) if own == name => found.or(made.meaning),
            Some(_) => found,
            None => {
                self.ask(Question::Scope(name));
                found.or(self.project.inside(made.meaning, name))
            }
        })
    }

    /// Search enclosing blocks up to but excluding `until`, respecting local shadowing.
    pub(crate) fn declared_between(
        &self,
        from: ModuleId,
        until: Option<ModuleId>,
        name: Name,
        space: Space,
        variable: Option<usize>,
    ) -> Option<Res> {
        let made = self.made(name, variable).get(space);
        if made.is_some() {
            return made;
        }
        let mut at = from;
        while Some(at) != until && self.project.module(at).is_block {
            self.ask(Question::Scope(name));
            let found = self.project.in_module(at, name).get(space);
            if found.is_some() {
                return found;
            }
            at = self.project.module(at).parent?;
        }
        None
    }

    pub(crate) fn lookup(&self, from: ModuleId, name: Name) -> Meaning {
        self.ask(Question::Scope(name));
        let meaning = self.seen(self.project.lookup(from, name));
        self.ask_meaning(meaning);
        meaning
    }

    pub(crate) fn resolve_path(
        &self,
        from: ModuleId,
        ast: &Ast,
        path: PathId,
        mut visit: impl FnMut(usize, Meaning),
    ) -> (Meaning, usize) {
        self.ask_path(ast, path);
        let first = ast.segments(path).first();
        let first = first.map_or(Meaning::default(), |first| self.made(first.name, None));
        let (meaning, understood) =
            self.project
                .resolve_path(from, ast, path, first, |index, meaning| {
                    visit(index, self.found(meaning));
                });
        (self.seen(meaning), understood)
    }

    pub(crate) fn resolve_import(
        &self,
        from: ModuleId,
        ast: &Ast,
        import: &Import,
        place: (DefId, u32),
        mut visit: impl FnMut(usize, Meaning),
    ) -> (Meaning, usize) {
        self.ask_path(ast, import.path);
        let (meaning, understood) = self.project.resolve_import(
            from,
            ast,
            import,
            &self.code_at(place),
            |index, meaning| visit(index, self.found(meaning)),
        );
        (self.seen(meaning), understood)
    }

    fn found(&self, meaning: Meaning) -> Meaning {
        self.spend(self.project.variants_read(meaning));
        let meaning = self.seen(meaning);
        self.ask_meaning(meaning);
        meaning
    }

    fn code_at(&self, place: (DefId, u32)) -> Code<'_> {
        Code {
            removal: self.removal(),
            place,
            work: &self.work,
        }
    }

    pub(crate) fn trait_at(&self, id: DefId, path: PathId) -> Option<DefId> {
        match self.res_at(id, path) {
            Some(Res::Def(def)) => self.project.is_trait(def).then_some(def),
            _ => None,
        }
    }

    fn res_at(&self, id: DefId, path: PathId) -> Option<Res> {
        self.ask_def(id);
        let ast = self.project.ast(id);
        let scope = self.project.scope_of(id);
        let (meaning, understood) = self.for_other(id).resolve_path(scope, ast, path, |_, _| ());
        self.ask_path(ast, path);
        self.ask_meaning(meaning);
        let is_understood = understood == ast.segments(path).len();
        let found = meaning.get(Space::Types);
        found.filter(|found| is_understood || *found == Res::External)
    }

    /// Resolve a macro at its call offset relative to the containing definition.
    pub(crate) fn find_macro(
        &self,
        from: ModuleId,
        ast: &Ast,
        path: PathId,
        place: (DefId, u32),
    ) -> Option<Res> {
        self.ask_path(ast, path);
        if let [only] = ast.segments(path)
            && let Some(made) = self.made(only.name, None).get(Space::Macros)
        {
            return Some(made);
        }
        let code = self.code_at(place);
        let found = self.project.find_macro(from, ast, path, &code);
        if let Some(Res::Def(def)) = found {
            self.ask_def(def);
        }
        found
    }

    /// Bundled signatures omit macros. Accept an unshadowed prelude name or
    /// a qualified name rooted at the actual `std` or `core` crate.
    pub(crate) fn is_std_macro_path(
        &self,
        from: ModuleId,
        ast: &Ast,
        path: PathId,
        found: Option<Res>,
    ) -> bool {
        if ast.single_name(path).is_some() {
            if found.is_some() || self.crate_at(from).has_macro_imports {
                return false;
            }
            let mut scope = Some(from);
            while let Some(at) = scope {
                self.ask(Question::Module(at));
                let module = self.project.module(at);
                if module.has_foreign_glob {
                    return false;
                }
                scope = module.parent.filter(|_| module.is_block);
            }
            return !self.made.borrow().iter().any(|made| made.name.is_none());
        }
        if ast.segments(path).len() != 2 || matches!(found, Some(Res::Def(_) | Res::Unknown)) {
            return false;
        }
        let mut root = None;
        self.resolve_path(from, ast, path, |index, meaning| {
            if index == 0 {
                root = meaning.get(Space::Types);
            }
        });
        [STD, CORE]
            .into_iter()
            .any(|krate| root == Some(Res::Module(self.project.crates[krate as usize].root)))
    }

    pub(crate) fn expand_macro<'a>(
        &self,
        definition: DefId,
        arguments: &[Token<'a>],
        run: impl FnOnce(Expansion<'_>),
    ) {
        self.ask_def(definition);
        self.project
            .expand_macro(definition, arguments, &self.work, run);
    }

    pub(crate) fn expand_call(&self, call: DefId) -> Option<Snippet> {
        let scope = self.scope_of(call);
        let item = self.item(call);
        if let ItemData::MacroCall { path, .. } = &item.data {
            self.find_macro(scope, self.ast(call), *path, (call, item.place.start));
        }
        self.project.expand_call(scope, call, &self.work)
    }

    pub(crate) fn traits_around(&self, id: Option<DefId>) -> (Vec<DefId>, bool) {
        let mut next = id;
        while let Some(at) = next {
            if let Some(container) = self.def(at).container {
                self.ask_def(container);
            }
            next = self.project.owner(at);
        }
        self.project.traits_around(id)
    }

    pub(crate) fn with_supers(&self, implemented: DefId) -> &'p [DefId] {
        self.ask_def(implemented);
        self.project.with_supers(implemented)
    }

    pub(crate) fn member(&self, container: DefId, name: Name, space: Space) -> Option<DefId> {
        self.ask_def(container);
        if !self.spend(self.project.members(container).len() / 16) {
            return None;
        }
        self.project.member(container, name, space, self.removal())
    }

    /// Prefer a direct member; otherwise require a unique supertrait match.
    pub(crate) fn member_of_trait(&self, id: DefId, name: Name, space: Space) -> Option<DefId> {
        let own = self.member(id, name, space);
        own.or_else(|| {
            let required = self.with_supers(id).iter().skip(1);
            let mut found = required.filter_map(|id| self.member(*id, name, space));
            let only = found.next().filter(|_| found.next().is_none());
            only.filter(|_| !self.is_spent())
        })
    }

    pub(crate) fn inherent(&self, head: Head, name: Name) -> &'p [(DefId, DefId)] {
        self.ask(Question::Inherent(head, name));
        self.project.inherent(head, name)
    }

    pub(crate) fn traits_with(&self, name: Name) -> &'p [(DefId, DefId)] {
        self.ask(Question::TraitsWith(name));
        self.project.traits_with(name)
    }

    pub(crate) fn trait_impls(&self, implemented: DefId, head: Option<Head>) -> &'p [DefId] {
        self.ask(Question::Impls(implemented, head));
        self.project.trait_impls(implemented, head)
    }

    pub(crate) fn is_trait_in_scope(&self, from: ModuleId, wanted: DefId) -> bool {
        self.ask(Question::Scope(self.project.item(wanted).name));
        let made = self.made.borrow();
        self.spend(made.len());
        let mut made = made
            .iter()
            .filter_map(|made| made.meaning.get(Space::Types));
        made.any(|made| match made {
            Res::Def(def) => def == wanted,
            Res::Module(module) => self.project.is_trait_in_scope(module, wanted),
            _ => false,
        }) || self.project.is_trait_in_scope(from, wanted)
    }

    pub(crate) fn may_have_foreign_traits(&self, from: ModuleId) -> bool {
        let mut scope = Some(from);
        while let Some(at) = scope {
            self.ask(Question::Module(at));
            let module = self.project.module(at);
            scope = module.parent.filter(|_| module.is_block);
        }
        let made = self.made.borrow();
        let mut made = made.iter().map(|made| made.meaning.get(Space::Types));
        made.any(|made| made == Some(Res::External)) || self.project.may_have_foreign_traits(from)
    }

    pub(crate) fn first_parameter(&self, id: DefId) -> u16 {
        self.ask_def(id);
        self.project.first_parameter(id)
    }

    fn own_parameters(&self, id: DefId) -> Args {
        self.ask_def(id);
        if !self.spend(self.project.parameter_count(id) as usize) {
            return Args::default();
        }
        self.project.own_parameters(id)
    }

    /// Expand aliases outside the signature cache with a depth limit for cycles.
    fn read_alias(&self, id: DefId, depth: u8) -> Ty {
        let view = self.for_other(id);
        let ItemData::Alias { ty: Some(ty), .. } = view.item(id).data else {
            return Ty::Unknown;
        };
        let mut reader = Reader {
            view: &view,
            ast: view.ast(id),
            scope: view.scope_of(id),
            owner: Some(id),
            link: &mut |_, _| (),
            elide: &mut || Ty::Unknown,
            depth: depth + 1,
            infers: false,
        };
        if depth > 8 {
            Ty::Unknown
        } else {
            reader.ty(ty)
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) enum Signature {
    #[default]
    None,
    Function {
        /// Includes the receiver, if present.
        parameters: Args,
        has_receiver: bool,
        result: Ty,
    },
    /// Constant, static or type alias.
    Value(Ty),
    Associated(Bounds),
    Struct(Args),
    Enum(Box<[Args]>),
    Impl {
        own: Ty,
        implemented: Option<Bound>,
    },
}

/// Resolved signature and generic constraints of one definition.
#[derive(Debug, Default)]
pub(crate) struct DefTypes {
    /// Includes parameters inherited from the enclosing trait or impl.
    pub parameters: u16,
    /// Bounds declared here, excluding those on the enclosing trait or impl.
    pub predicates: Box<[(Ty, Bound)]>,
    /// Default types by parameter index.
    pub defaults: Box<[(u16, Ty)]>,
    pub signature: Signature,
    /// Alternate signature under `cfg` flags that change name resolution.
    pub elsewhere: Option<(Removal, Box<DefTypes>)>,
}

impl DefTypes {
    /// Cacheable signature without file-local links.
    pub(crate) fn new(project: &Project, id: DefId, work: &Work) -> Self {
        let limit = MAX_HEADER_WORK.min(work.left());
        let view = View::silent(project, Rc::new(Work::new(limit)), Rc::default());
        let removal = project.def(id).removal;
        view.set_removal(removal);
        let mut types = Self::read(&view, id, &mut |_, _| ());
        let disputed_by = view.disputed_by.get();
        // A signature can stay active while a `cfg` switch changes what its names
        // mean. Cache a second reading for callers excluded by those same flags.
        if removal.is_kept() && !disputed_by.is_kept() {
            view.set_removal(disputed_by);
            let elsewhere = Self::read(&view, id, &mut |_, _| ());
            types.elsewhere = Some((disputed_by, Box::new(elsewhere)));
        }
        work.spend(HEADER_COST * (1 + limit - view.work.left()));
        types
    }

    /// Resolve the signature and emit links for its type names.
    pub(crate) fn read(view: &View<'_>, id: DefId, link: &mut dyn FnMut(Span, Target)) -> Self {
        let item = view.item(id);
        let mut reader = Reader {
            view,
            ast: view.ast(id),
            scope: view.scope_of(id),
            owner: Some(id),
            link,
            elide: &mut || Ty::Unknown,
            depth: 0,
            infers: false,
        };
        let (mut predicates, mut defaults) = (Vec::new(), Vec::new());
        let first = view.first_parameter(id);
        for (index, parameter) in (0..).zip(&item.generics.parameters) {
            let own = Ty::Parameter(first + index);
            for bound in reader.bounds(parameter.bounds, Some(&own)).iter() {
                predicates.push((own.clone(), bound.clone()));
            }
            if let Some(default) = parameter.default {
                defaults.push((index, reader.ty(default)));
            }
        }
        for (own, bounds) in &item.generics.predicates {
            let own = reader.ty(*own);
            for bound in reader.bounds(*bounds, Some(&own)).iter() {
                predicates.push((own.clone(), bound.clone()));
            }
        }
        let signature = reader.signature(id, item);
        Self {
            parameters: first + item.generics.parameters.len() as u16,
            predicates: predicates.into(),
            defaults: defaults.into(),
            signature,
            elsewhere: None,
        }
    }
}

impl Project {
    /// Skip inherited parameters and the implicit `Self` of a trait.
    pub(crate) fn first_parameter(&self, id: DefId) -> u16 {
        match self.def(id).container {
            Some(container) => self.parameter_count(container),
            None => u16::from(matches!(self.item(id).data, ItemData::Trait)),
        }
    }

    pub(crate) fn parameter_count(&self, id: DefId) -> u16 {
        self.first_parameter(id) + self.item(id).generics.parameters.len() as u16
    }

    /// Identity substitution, including inherited parameters.
    fn own_parameters(&self, id: DefId) -> Args {
        (0..self.parameter_count(id)).map(Ty::Parameter).collect()
    }
}

/// Path prefix before any associated items.
#[derive(Debug, Clone)]
pub(crate) enum Start {
    Ty(Ty),
    /// `<Type as Trait>`.
    Through(Ty, Bound),
    Res(Res),
    /// Unresolved prefix; names already reported as open.
    Nothing,
}

/// Resolves type syntax and links names in the current scope.
pub(crate) struct Reader<'a, 'p> {
    pub view: &'a View<'p>,
    pub ast: &'a Ast,
    pub scope: ModuleId,
    /// Innermost definition whose type parameters are in scope.
    pub owner: Option<DefId>,
    pub link: &'a mut dyn FnMut(Span, Target),
    /// Supplies types for `_` and omitted arguments.
    pub elide: &'a mut dyn FnMut() -> Ty,
    pub depth: u8,
    /// Infer missing arguments in expression and pattern paths.
    pub infers: bool,
}

impl Reader<'_, '_> {
    fn signature(&mut self, id: DefId, item: &Item) -> Signature {
        match &item.data {
            ItemData::Struct { fields, .. } => {
                Signature::Struct(fields.iter().map(|field| self.ty(field.ty)).collect())
            }
            ItemData::Enum { variants, .. } => {
                let mut types = Vec::with_capacity(variants.len());
                for variant in variants {
                    types.push(
                        variant
                            .fields
                            .iter()
                            .map(|field| self.ty(field.ty))
                            .collect(),
                    );
                }
                Signature::Enum(types.into())
            }
            ItemData::Impl {
                implemented, ty, ..
            } => {
                let own = self.ty(*ty);
                let implemented = implemented.map(|path| self.bound(path, Some(&own)));
                Signature::Impl { own, implemented }
            }
            ItemData::Function {
                receiver,
                parameters,
                result,
                is_async,
                ..
            } => {
                let mut types = Vec::with_capacity(parameters.len() + 1);
                match receiver {
                    SelfKind::None | SelfKind::Typed => {}
                    SelfKind::Value => types.push(self.self_type()),
                    SelfKind::Ref => types.push(self.self_type().reference()),
                    SelfKind::RefMut => types.push(Ty::Ref(true, self.self_type().into())),
                }
                types.extend(parameters.iter().map(|parameter| self.ty(*parameter)));
                let mut output = match result {
                    Some(result) => self.ty(*result),
                    None => Ty::unit(),
                };
                if *is_async {
                    output = match self.view.lang.future {
                        Some(future) => Ty::Impl(
                            vec![Bound {
                                bindings: Bindings::from([(Name::OUTPUT, output)]),
                                ..Bound::plain(future)
                            }]
                            .into(),
                        ),
                        None => Ty::Unknown,
                    };
                }
                Signature::Function {
                    parameters: types.into(),
                    has_receiver: *receiver != SelfKind::None,
                    result: output,
                }
            }
            ItemData::Const(ty) | ItemData::Static(ty) => Signature::Value(self.ty(*ty)),
            ItemData::Alias { ty: Some(ty), .. } => Signature::Value(self.ty(*ty)),
            ItemData::Alias { ty: None, bounds } => {
                let own = self.view.def(id).container.map(|through| {
                    Ty::project(Projection {
                        own: Ty::Parameter(0),
                        through,
                        arguments: self
                            .view
                            .own_parameters(through)
                            .get(1..)
                            .unwrap_or(&[])
                            .into(),
                        name: item.name,
                    })
                });
                Signature::Associated(self.bounds(*bounds, own.as_ref()))
            }
            _ => Signature::None,
        }
    }

    pub(crate) fn self_type(&mut self) -> Ty {
        let Some(owner) = self.owner else {
            return Ty::Unknown;
        };
        let around = self.view.def(owner).container.unwrap_or(owner);
        match self.view.item(around).data {
            ItemData::Trait => Ty::Parameter(0),
            ItemData::Struct { .. } | ItemData::Enum { .. } => {
                Ty::Adt(around, self.view.own_parameters(around))
            }
            ItemData::Impl { ty, .. } if self.depth < 8 => {
                let view = self.view.for_other(around);
                let mut inner = Reader {
                    view: &view,
                    ast: view.ast(around),
                    scope: view.scope_of(around),
                    owner: Some(around),
                    link: &mut |_, _| (),
                    elide: &mut || Ty::Unknown,
                    depth: self.depth + 1,
                    infers: false,
                };
                inner.ty(ty)
            }
            _ => Ty::Unknown,
        }
    }

    pub(crate) fn ty(&mut self, id: TypeId) -> Ty {
        // Charge recursive references separately from the enclosing header.
        if self.depth > 0 && !self.view.spend(1) {
            return Ty::Unknown;
        }
        let infers = std::mem::replace(&mut self.infers, false);
        let ty = self.any_ty(id);
        self.infers = infers;
        ty
    }

    fn any_ty(&mut self, id: TypeId) -> Ty {
        match self.ast.types[id as usize] {
            Type::Unknown => (self.elide)(),
            Type::Never => Ty::Never,
            Type::Path(path) => self.path_type(path),
            Type::Ref(is_mutable, inner) => Ty::Ref(is_mutable, self.ty(inner).into()),
            Type::Pointer(is_mutable, inner) => Ty::Pointer(is_mutable, self.ty(inner).into()),
            Type::Slice(inner) => Ty::Slice(self.ty(inner).into()),
            Type::Array(inner, length) => Ty::Array(self.ty(inner).into(), length),
            Type::Tuple(parts) => Ty::Tuple(self.type_list(parts)),
            Type::Function(parts) => Ty::Function(self.type_list(parts)),
            Type::Dyn(bounds) => Ty::Dyn(self.bounds(bounds, None)),
            Type::Impl(bounds) => Ty::Impl(self.bounds(bounds, None)),
        }
    }

    fn type_list(&mut self, parts: List) -> Args {
        let parts = &self.ast.type_lists[parts.range()];
        parts.iter().map(|part| self.ty(*part)).collect()
    }

    pub(crate) fn bounds(&mut self, bounds: List, own: Option<&Ty>) -> Bounds {
        let paths = &self.ast.bounds[bounds.range()];
        paths.iter().map(|path| self.bound(*path, own)).collect()
    }

    /// `own` supplies `Self` when resolving a trait bound.
    pub(crate) fn bound(&mut self, path: PathId, own: Option<&Ty>) -> Bound {
        let (start, _) = self.start(path, Space::Types);
        let implemented = match start {
            Start::Res(Res::Def(def)) if self.view.is_trait(def) => Some(def),
            _ => None,
        };
        let is_outside = matches!(start, Start::Res(Res::External));
        let last = self.ast.segments(path).last().copied();
        let written = last.map(|last| last.arguments).unwrap_or_default();
        let mut arguments = Vec::new();
        let mut bindings = Vec::new();
        for argument in &self.ast.arguments[written.range()] {
            match *argument {
                Argument::Type(ty) => arguments.push(self.ty(ty)),
                Argument::Constant => arguments.push(Ty::Unknown),
                Argument::Binding(name, span, ty) => {
                    let ty = self.ty(ty);
                    bindings.push((name, ty));
                    self.link_associated(implemented, is_outside, name, span);
                }
                Argument::Bounded(name, span, bounds) => {
                    let ty = Ty::Impl(self.bounds(bounds, None));
                    bindings.push((name, ty));
                    self.link_associated(implemented, is_outside, name, span);
                }
            }
        }
        if let Some(implemented) = implemented {
            let parameters = self.view.item(implemented).generics.parameters.len();
            if arguments.len() < parameters {
                let mut known = vec![own.cloned().unwrap_or(Ty::Unknown)];
                known.append(&mut arguments);
                self.add_defaults(implemented, &mut known);
                arguments = known.split_off(1);
            }
            arguments.truncate(parameters);
        }
        Bound {
            implemented,
            is_outside,
            arguments: arguments.into(),
            bindings: bindings.into(),
        }
    }

    fn link_associated(
        &mut self,
        implemented: Option<DefId>,
        is_outside: bool,
        name: Name,
        span: Span,
    ) {
        let member = |of| self.view.member_of_trait(of, name, Space::Types);
        let target = match implemented {
            Some(implemented) => member(implemented).map_or(Target::Open, Target::Def),
            None if is_outside => Target::Outside,
            None => self.view.undeclared(name),
        };
        (self.link)(span, target);
    }

    /// For traits, `known` must start with `Self`.
    fn add_defaults(&mut self, def: DefId, known: &mut Vec<Ty>) {
        let first = self.view.first_parameter(def) as usize;
        let parameters = &self.view.item(def).generics.parameters;
        for parameter in parameters.iter().skip(known.len() - first) {
            let default = match parameter.default {
                Some(default) if self.depth < 8 => {
                    let view = self.view.for_other(def);
                    let mut inner = Reader {
                        view: &view,
                        ast: view.ast(def),
                        scope: view.scope_of(def),
                        owner: Some(def),
                        link: &mut |_, _| (),
                        elide: &mut || Ty::Unknown,
                        depth: self.depth + 1,
                        infers: false,
                    };
                    let default = inner.ty(default);
                    self.view.spend(default.size());
                    default.substitute(known)
                }
                _ => match parameter.kind {
                    ParameterKind::Type => (self.elide)(),
                    ParameterKind::Const => Ty::Unknown,
                },
            };
            known.push(default);
        }
    }

    pub(crate) fn arguments(&mut self, def: DefId, segment: &Segment) -> Args {
        let first = self.view.first_parameter(def) as usize;
        let parameters = self.view.item(def).generics.parameters.len();
        if !self.view.spend(4 * (first + parameters)) {
            return Args::default();
        }
        let mut known = vec![Ty::Unknown; first];
        if self.infers && !segment.has_arguments {
            known.extend((0..parameters).map(|_| (self.elide)()));
            return known.into();
        }
        for argument in &self.ast.arguments[segment.arguments.range()] {
            known.push(match *argument {
                Argument::Type(ty) => self.ty(ty),
                _ => Ty::Unknown,
            });
        }
        known.truncate(first + parameters);
        self.add_defaults(def, &mut known);
        known.into()
    }

    /// Link names in arguments even when their types are unused.
    pub(crate) fn skip_arguments(&mut self, segment: &Segment) {
        for argument in &self.ast.arguments[segment.arguments.range()] {
            if let Argument::Type(ty) = *argument {
                self.ty(ty);
            }
        }
    }

    /// Parameter owner, index within that owner, and index including inherited parameters.
    fn parameter(&self, name: Name) -> Option<(DefId, u16, u16)> {
        let mut owner = self.owner;
        while let Some(def) = owner {
            let parameters = &self.view.item(def).generics.parameters;
            if let Some(at) = parameters.iter().position(|other| other.name == name) {
                let number = self.view.first_parameter(def) + at as u16;
                return Some((def, at as u16, number));
            }
            owner = self.view.def(def).container;
        }
        None
    }

    /// Resolved prefix and number of path segments consumed.
    pub(crate) fn start(&mut self, path: PathId, space: Space) -> (Start, usize) {
        let written = self.ast.paths[path as usize];
        let segments = self.ast.segments(path);
        if let Some(own) = written.own {
            let own = self.ty(own);
            return match written.through {
                Some(through) => {
                    let bound = self.bound(through, Some(&own));
                    (Start::Through(own, bound), 0)
                }
                None => (Start::Ty(own), 0),
            };
        }
        let Some(first) = segments.first().copied() else {
            return (Start::Nothing, 0);
        };
        if !written.is_global {
            if first.name == Name::SELF_TYPE {
                return (Start::Ty(self.self_type()), 1);
            }
            let outer = self.owner.map(|owner| self.view.scope_of(owner));
            let first_space = if segments.len() > 1 {
                Space::Types
            } else {
                space
            };
            if self
                .view
                .declared_between(self.scope, outer, first.name, first_space, None)
                .is_some()
            {
                // Block items shadow generic parameters.
            } else if space == Space::Types || segments.len() > 1 {
                if let Some((def, at, number)) = self.parameter(first.name) {
                    (self.link)(first.span, Target::Parameter(def, at));
                    return (Start::Ty(Ty::Parameter(number)), 1);
                }
            } else if let Some((def, at, _)) = self.parameter(first.name)
                && self.view.item(def).generics.parameters[at as usize].kind == ParameterKind::Const
            {
                (self.link)(first.span, Target::Parameter(def, at));
                return (Start::Ty(Ty::Unknown), 1);
            }
        }
        let count = segments.len();
        let mut found = SmallVec::<[Meaning; 2]>::with_capacity(count);
        let (_, understood) = self
            .view
            .resolve_path(self.scope, self.ast, path, |_, meaning| found.push(meaning));
        let mut last = None;
        for (index, meaning) in found.iter().enumerate() {
            let res = match space {
                Space::Types if count == 1 => meaning.get(space).map(|res| self.view.as_type(res)),
                _ if index + 1 == count => meaning.get(space),
                _ => meaning.get(Space::Types),
            };
            // `use std::u32` brings in a module alongside the primitive type.
            if res.is_none()
                && let Some(Res::Primitive(primitive)) = last.map(|last| self.view.as_type(last))
            {
                return (Start::Ty(Ty::Primitive(primitive)), index);
            }
            let is_member = space == Space::Values && index + 1 == count;
            let target = match (last, res) {
                (Some(Res::External), Some(Res::External)) if is_member => {
                    self.view.member_of_outside(segments[index].name)
                }
                _ => res.map_or(Target::Open, Target::from),
            };
            (self.link)(segments[index].span, target);
            last = res;
        }
        let Some(res) = last else {
            for segment in &segments[understood.min(count)..] {
                (self.link)(segment.span, Target::Open);
            }
            return (Start::Nothing, count);
        };
        if understood < count
            && let Res::Def(def) = res
            && !self.view.is_trait(def)
        {
            return (
                Start::Ty(self.def_type(def, &segments[understood - 1])),
                understood,
            );
        }
        if understood < count
            && let Res::Primitive(primitive) = res
        {
            return (Start::Ty(Ty::Primitive(primitive)), understood);
        }
        (Start::Res(res), understood)
    }

    pub(crate) fn def_type(&mut self, def: DefId, segment: &Segment) -> Ty {
        let ty = match self.view.item(def).data {
            ItemData::Struct { .. } | ItemData::Enum { .. } => {
                Ty::Adt(def, self.arguments(def, segment))
            }
            ItemData::Alias { .. } => {
                let arguments = self.arguments(def, segment);
                let alias = self.view.read_alias(def, self.depth);
                self.view.spend(alias.size());
                alias.substitute(&arguments)
            }
            // Bare trait objects were valid before edition 2021.
            ItemData::Trait => Ty::Dyn(
                vec![Bound {
                    arguments: self.arguments(def, segment).get(1..).unwrap_or(&[]).into(),
                    ..Bound::plain(def)
                }]
                .into(),
            ),
            _ => Ty::Unknown,
        };
        // A partial argument list after budget exhaustion can match unrelated impls.
        match self.view.is_spent() {
            true => Ty::Unknown,
            false => ty,
        }
    }

    fn path_type(&mut self, path: PathId) -> Ty {
        let (start, used) = self.start(path, Space::Types);
        let segments = self.ast.segments(path);
        let mut rest = segments[used.min(segments.len())..].iter();
        let mut ty = match start {
            Start::Ty(ty) => ty,
            Start::Through(own, bound) => {
                let Some(name) = rest.next() else {
                    return own;
                };
                self.skip_arguments(name);
                self.link_associated(bound.implemented, bound.is_outside, name.name, name.span);
                match bound.implemented {
                    Some(through) => self.project_type(own, through, bound.arguments, name.name),
                    None => Ty::Unknown,
                }
            }
            Start::Res(res) => match self.view.as_type(res) {
                Res::Primitive(primitive) => Ty::Primitive(primitive),
                Res::External => match (segments.last(), self.view.lang.result) {
                    // Treat an external `Result<T>` as an alias fixing the error type.
                    (Some(last), Some(result))
                        if last.has_arguments && self.view.item(result).name == last.name =>
                    {
                        self.def_type(result, last)
                    }
                    _ => {
                        for segment in segments {
                            self.skip_arguments(segment);
                        }
                        Ty::External
                    }
                },
                Res::Def(def) => match segments.get(used.wrapping_sub(1)) {
                    Some(segment) => self.def_type(def, segment),
                    None => Ty::Unknown,
                },
                Res::Unknown => {
                    for segment in segments {
                        self.skip_arguments(segment);
                    }
                    return Ty::Unknown;
                }
                _ => Ty::Unknown,
            },
            Start::Nothing => {
                for segment in segments {
                    self.skip_arguments(segment);
                }
                return Ty::Unknown;
            }
        };
        for segment in rest {
            self.skip_arguments(segment);
            ty = self.associated_type(ty, segment);
        }
        ty
    }

    /// Resolve `<own as through>::name` through the trait or a supertrait.
    fn project_type(&self, own: Ty, through: DefId, arguments: Args, name: Name) -> Ty {
        let member = self.view.member_of_trait(through, name, Space::Types);
        let Some(def) = member.and_then(|member| self.view.def(member).container) else {
            return Ty::Unknown;
        };
        let around = self
            .owner
            .map(|owner| self.view.def(owner).container.unwrap_or(owner));
        let arguments = if own == Ty::Parameter(0) && around == Some(def) {
            self.view.own_parameters(def).get(1..).unwrap_or(&[]).into()
        } else if def == through {
            arguments
        } else {
            let count = self.view.item(def).generics.parameters.len();
            vec![Ty::Unknown; count].into()
        };
        Ty::project(Projection {
            own,
            through: def,
            arguments,
            name,
        })
    }

    pub(crate) fn associated_type(&mut self, own: Ty, segment: &Segment) -> Ty {
        let name = segment.name;
        // Prefer the enclosing impl's definition of `Self::Name`.
        let container = self
            .owner
            .map(|owner| self.view.def(owner).container.unwrap_or(owner));
        if let Some(container) = container
            && let ItemData::Impl { implemented, .. } = self.view.item(container).data
            && !matches!(own, Ty::Parameter(_) | Ty::Unknown | Ty::External)
            && own == self.self_type()
        {
            let member = self.view.member(container, name, Space::Types);
            if let Some(path) = implemented {
                let through = self.view.trait_at(container, path);
                let is_outside =
                    through.is_none() && self.view.res_at(container, path) == Some(Res::External);
                self.link_associated(through, is_outside, name, segment.span);
                return match (member, through) {
                    (Some(member), _) => self.view.read_alias(member, self.depth),
                    (None, Some(through)) => self.project_type(own, through, Args::default(), name),
                    (None, None) => Ty::Unknown,
                };
            }
        }
        let traits = self.traits_of(&own, 0);
        self.view.spend(traits.len() * 4);
        let mut found = Vec::new();
        for through in &traits {
            for def in self.view.with_supers(*through) {
                let member = self.view.member(*def, name, Space::Types);
                if let Some(member) = member.filter(|new| found.iter().all(|(_, old)| old != new)) {
                    found.push((*through, member));
                }
            }
        }
        if let [(through, member)] = found[..]
            && !self.view.is_spent()
        {
            (self.link)(segment.span, Target::Def(member));
            let count = self.view.item(through).generics.parameters.len();
            return self.project_type(own, through, vec![Ty::Unknown; count].into(), name);
        }
        (self.link)(segment.span, Target::Open);
        Ty::Unknown
    }

    /// Declared trait bounds on a parameter or associated type.
    fn traits_of(&self, ty: &Ty, depth: u8) -> Vec<DefId> {
        let mut traits = Vec::new();
        if depth > 4 {
            return traits;
        }
        if let Ty::Projection(projection) = ty
            && let Some(member) =
                self.view
                    .member(projection.through, projection.name, Space::Types)
            && let ItemData::Alias { bounds, .. } = self.view.item(member).data
        {
            let ast = self.view.ast(member);
            let paths = ast.bounds[bounds.range()].iter();
            traits.extend(paths.filter_map(|path| self.view.trait_at(member, *path)));
        }
        let mut owner = self.owner;
        while let Some(def) = owner {
            let item = self.view.item(def);
            let ast = self.view.ast(def);
            let first = self.view.first_parameter(def);
            if let Ty::Parameter(number) = ty {
                if *number == 0 && matches!(item.data, ItemData::Trait) {
                    traits.push(def);
                }
                let own = number.checked_sub(first);
                if let Some(parameter) =
                    own.and_then(|own| item.generics.parameters.get(own as usize))
                {
                    if !self.view.spend(4 * parameter.bounds.range().len()) {
                        return Vec::new();
                    }
                    let paths = ast.bounds[parameter.bounds.range()].iter();
                    traits.extend(paths.filter_map(|path| self.view.trait_at(def, *path)));
                }
            }
            for (left, bounds) in &item.generics.predicates {
                if !self.view.spend(4) {
                    return Vec::new();
                }
                let paths = ast.bounds[bounds.range()].iter();
                let mut paths = paths
                    .filter_map(|path| self.view.trait_at(def, *path))
                    .peekable();
                if paths.peek().is_some() && self.is_same(def, ast, *left, ty, depth) {
                    traits.extend(paths);
                }
            }
            owner = self.view.def(def).container;
        }
        traits
    }

    fn is_same(&self, def: DefId, ast: &Ast, written: TypeId, ty: &Ty, depth: u8) -> bool {
        let Type::Path(path) = ast.types[written as usize] else {
            return false;
        };
        let segments = ast.segments(path);
        match ty {
            Ty::Parameter(number) => {
                let Some(only) = ast.single_name(path) else {
                    return false;
                };
                if only.name == Name::SELF_TYPE {
                    return *number == 0
                        && matches!(
                            self.view
                                .item(self.view.def(def).container.unwrap_or(def))
                                .data,
                            ItemData::Trait
                        );
                }
                let reader = Reader {
                    view: self.view,
                    ast,
                    scope: self.scope,
                    owner: Some(def),
                    link: &mut |_, _| (),
                    elide: &mut || Ty::Unknown,
                    depth: self.depth,
                    infers: false,
                };
                reader
                    .parameter(only.name)
                    .is_some_and(|found| found.2 == *number)
            }
            // Check the name first: resolving `T::Item` revisits `T::Item: Trait`.
            Ty::Projection(projection) => {
                let last = segments.last().map(|last| last.name);
                if last != Some(projection.name) || self.depth + depth > 6 {
                    return false;
                }
                let mut reader = Reader {
                    view: self.view,
                    ast,
                    scope: self.view.scope_of(def),
                    owner: Some(def),
                    link: &mut |_, _| (),
                    elide: &mut || Ty::Unknown,
                    depth: self.depth + 3,
                    infers: false,
                };
                matches!(reader.path_type(path), Ty::Projection(other)
                    if other.own == projection.own && other.name == projection.name)
            }
            _ => false,
        }
    }
}
