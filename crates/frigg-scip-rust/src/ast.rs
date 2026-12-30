//! Flat, indexed Rust syntax shared by declaration and body resolution.
//! Types, paths and generics outlive the parse tree. Lifetimes are omitted.

use rustc_hash::FxHashMap;

use crate::cfg::Removal;
use crate::tokens::Snippet;

/// Number of an identifier in a [`Names`] table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub(crate) struct Name(pub u32);

macro_rules! reserved_names {
    ($($constant:ident = $text:literal,)+) => {
        reserved_names!(@number 0u32, $($constant)+);
        const RESERVED: &[&str] = &[$($text),+];
    };
    (@number $number:expr, $first:ident $($rest:ident)*) => {
        impl Name { pub(crate) const $first: Name = Name($number); }
        reserved_names!(@number $number + 1, $($rest)*);
    };
    (@number $number:expr,) => {};
}

// Reserved IDs must agree across file and project tables.
reserved_names! {
    NONE = "",
    UNDERSCORE = "_",
    SELF = "self",
    SELF_TYPE = "Self",
    SUPER = "super",
    CRATE = "crate",
    STD = "std",
    CORE = "core",
    ALLOC = "alloc",
    OUTPUT = "Output",
    ITEM = "Item",
    TARGET = "Target",
}

impl Name {
    /// `crate`, `self` and `super` anchor paths to a module.
    pub(crate) fn is_keyword(self) -> bool {
        matches!(self, Self::CRATE | Self::SELF | Self::SUPER)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Names {
    texts: Vec<Box<str>>,
    numbers: FxHashMap<Box<str>, Name>,
}

impl Default for Names {
    fn default() -> Self {
        let mut names = Self {
            texts: Vec::new(),
            numbers: FxHashMap::default(),
        };
        for text in RESERVED {
            names.add(text);
        }
        names
    }
}

impl Names {
    /// No reserved prefix: local IDs are offset by the shared table length.
    pub(crate) fn empty() -> Self {
        Self::only_texts(Vec::new())
    }

    /// Decode spellings by index without constructing a reverse lookup table.
    pub(crate) fn only_texts(texts: Vec<Box<str>>) -> Self {
        Self {
            texts,
            numbers: FxHashMap::default(),
        }
    }

    fn add(&mut self, text: &str) -> Name {
        let name = Name(self.texts.len() as u32);
        self.texts.push(text.into());
        self.numbers.insert(text.into(), name);
        name
    }

    pub(crate) fn get(&self, text: &str) -> Option<Name> {
        self.numbers.get(text).copied()
    }

    pub(crate) fn text(&self, name: Name) -> &str {
        &self.texts[name.0 as usize]
    }

    pub(crate) fn texts(&self) -> &[Box<str>] {
        &self.texts
    }

    pub(crate) fn len(&self) -> u32 {
        self.texts.len() as u32
    }
}

pub(crate) trait Intern {
    fn intern(&mut self, text: &str) -> Name;
}

impl Intern for Names {
    fn intern(&mut self, text: &str) -> Name {
        self.get(text).unwrap_or_else(|| self.add(text))
    }
}

/// Body-local identifiers follow the immutable project IDs in one number space.
pub(crate) struct LocalNames<'n> {
    pub shared: &'n Names,
    own: Names,
}

impl<'n> LocalNames<'n> {
    pub(crate) fn new(shared: &'n Names) -> Self {
        Self {
            shared,
            own: Names::empty(),
        }
    }

    pub(crate) fn text(&self, name: Name) -> &str {
        match name.0.checked_sub(self.shared.len()) {
            None => self.shared.text(name),
            Some(own) => self.own.text(Name(own)),
        }
    }
}

impl Intern for LocalNames<'_> {
    fn intern(&mut self, text: &str) -> Name {
        self.shared.get(text).unwrap_or_else(|| {
            let own = self.own.intern(text);
            Name(own.0 + self.shared.len())
        })
    }
}

/// Half-open source byte range. Empty spans mark missing or synthetic source locations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub(crate) struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub(crate) const NONE: Self = Self { start: 0, end: 0 };

    pub(crate) fn is_none(self) -> bool {
        self.start == self.end
    }
}

/// Contiguous range in an AST vector, selected by the containing field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct List {
    pub start: u32,
    pub length: u32,
}

impl List {
    pub(crate) fn of<T>(vector: &mut Vec<T>, items: impl IntoIterator<Item = T>) -> Self {
        let start = vector.len() as u32;
        vector.extend(items);
        Self {
            start,
            length: vector.len() as u32 - start,
        }
    }

    pub(crate) fn range(self) -> std::ops::Range<usize> {
        self.start as usize..(self.start + self.length) as usize
    }
}

pub(crate) type TypeId = u32;
pub(crate) type PathId = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Type {
    /// `_`, a type macro, or a syntax error.
    Unknown,
    Never,
    Path(PathId),
    Ref(bool, TypeId),
    Pointer(bool, TypeId),
    Slice(TypeId),
    /// Length is known only for supported integer literals.
    Array(TypeId, Option<u32>),
    /// Types in `type_lists`.
    Tuple(List),
    /// Parameters and, last, the result.
    Function(List),
    /// Traits in `bounds`.
    Dyn(List),
    Impl(List),
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Path {
    /// Starts with `::`.
    pub is_global: bool,
    /// The type in `<Type>::name` and `<Type as Trait>::name`.
    pub own: Option<TypeId>,
    pub through: Option<PathId>,
    pub segments: List,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Segment {
    pub name: Name,
    pub span: Span,
    pub arguments: List,
    pub has_arguments: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Argument {
    Type(TypeId),
    /// `Name = Type`.
    Binding(Name, Span, TypeId),
    /// `Name: Bounds`.
    Bounded(Name, Span, List),
    /// Preserves the argument slot but not the const value.
    Constant,
}

#[derive(Debug, Default)]
pub(crate) struct Ast {
    pub types: Vec<Type>,
    pub type_lists: Vec<TypeId>,
    pub paths: Vec<Path>,
    pub segments: Vec<Segment>,
    pub arguments: Vec<Argument>,
    pub bounds: Vec<PathId>,
}

impl Ast {
    pub(crate) fn add_type(&mut self, written: Type) -> TypeId {
        self.types.push(written);
        self.types.len() as TypeId - 1
    }

    pub(crate) fn add_path(&mut self, path: Path) -> PathId {
        self.paths.push(path);
        self.paths.len() as PathId - 1
    }

    pub(crate) fn segments(&self, path: PathId) -> &[Segment] {
        &self.segments[self.paths[path as usize].segments.range()]
    }

    /// Unqualified path eligible for local lookup.
    pub(crate) fn single_name(&self, path: PathId) -> Option<Segment> {
        let written = &self.paths[path as usize];
        match self.segments(path) {
            [only] if !written.is_global && written.own.is_none() => Some(*only),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParameterKind {
    Type,
    Const,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GenericParameter {
    pub name: Name,
    pub span: Span,
    pub kind: ParameterKind,
    /// Traits in `Ast::bounds`.
    pub bounds: List,
    pub default: Option<TypeId>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Generics {
    pub parameters: Box<[GenericParameter]>,
    pub predicates: Box<[(TypeId, List)]>,
}

impl Generics {
    /// Includes both inline bounds and `where` predicates.
    pub(crate) fn bounds(&self) -> impl Iterator<Item = List> + '_ {
        let parameters = self.parameters.iter().map(|parameter| parameter.bounds);
        parameters.chain(self.predicates.iter().map(|(_, bounds)| *bounds))
    }
}

pub(crate) type ItemIndex = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Visibility {
    Private,
    Public,
    /// `pub(crate)`.
    Crate,
    /// `pub(super)`.
    Super,
    /// `pub(in path)`.
    In(PathId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelfKind {
    None,
    Value,
    Ref,
    RefMut,
    /// Explicit `self: Type` occupies the first parameter slot.
    Typed,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Field {
    /// Tuple positions are interned as decimal names.
    pub name: Name,
    /// Tuple fields have no source name.
    pub span: Span,
    pub ty: TypeId,
    pub visibility: Visibility,
    pub removal: Removal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Unit,
    Tuple,
    Named,
}

#[derive(Debug, Clone)]
pub(crate) struct Variant {
    pub name: Name,
    pub span: Span,
    pub shape: Shape,
    pub fields: Box<[Field]>,
    pub removal: Removal,
}

/// One leaf of a `use` tree.
#[derive(Debug, Clone)]
pub(crate) struct Import {
    pub path: PathId,
    /// Local binding or [`Name::UNDERSCORE`] for `as _`. Ignored for globs.
    pub name: Name,
    /// Source span of the alias after `as`.
    pub alias: Span,
    pub is_glob: bool,
}

/// Independently configurable part of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    /// An attribute that could be a macro.
    Attribute,
    Derive(u32),
    Parameter(u32),
    Field(u32),
    Variant(u32),
    VariantField(u32, u32),
}

#[derive(Debug, Clone)]
pub(crate) enum ItemData {
    Module {
        is_inline: bool,
        /// `#[path]` values paired with their enclosing `cfg_attr` conditions.
        paths: Box<[(Box<str>, Box<str>)]>,
    },
    /// A block with item declarations introduces a scope.
    Block,
    Struct {
        shape: Shape,
        fields: Box<[Field]>,
        derives: Box<[PathId]>,
    },
    Enum {
        variants: Box<[Variant]>,
        derives: Box<[PathId]>,
    },
    /// Supertraits are stored as predicates on `Self`.
    Trait,
    Impl {
        implemented: Option<PathId>,
        ty: TypeId,
        is_negative: bool,
    },
    Function {
        receiver: SelfKind,
        /// Without the receiver, unless it is [`SelfKind::Typed`].
        parameters: Box<[TypeId]>,
        result: Option<TypeId>,
        is_async: bool,
        has_body: bool,
    },
    Const(TypeId),
    Static(TypeId),
    /// A type alias or an associated type.
    Alias {
        ty: Option<TypeId>,
        bounds: List,
    },
    Use(Box<[Import]>),
    ExternCrate {
        name: Name,
    },
    MacroRules {
        /// The rules with their delimiters.
        rules: Snippet,
        is_exported: bool,
    },
    /// Path-scoped `macro` declaration with definition-site name resolution.
    Macro,
    MacroCall {
        path: PathId,
        /// The arguments with their delimiters.
        arguments: Snippet,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub name: Name,
    /// Name span, keyword for anonymous items, or block start.
    pub span: Span,
    /// Entire item in the parsed input, which may be a macro expansion.
    pub place: Span,
    /// Enclosing module, block, trait or impl.
    pub parent: Option<ItemIndex>,
    /// Function, constant or static containing this block.
    pub owner: Option<ItemIndex>,
    pub visibility: Visibility,
    /// Conditions of all `cfg` attributes, joined by newlines.
    pub cfg: Option<Box<str>>,
    /// Per-part conditions, independent of the enclosing item's `cfg`.
    pub conditions: Box<[(Part, Box<str>)]>,
    /// `#[macro_use]` on a module or extern crate.
    pub is_macro_use: bool,
    /// An unrecognized attribute may generate additional impls.
    pub has_unknown_attribute: bool,
    /// Exported macro name for a procedural macro entry point.
    pub macro_name: Name,
    pub generics: Generics,
    pub data: ItemData,
}

/// File-local declarations before workspace configuration and name remapping.
#[derive(Debug, Default)]
pub struct FileItems {
    pub(crate) names: Names,
    pub(crate) ast: Ast,
    /// Parent and owner indices must precede their children.
    pub(crate) items: Vec<Item>,
    /// Conditions of `#![cfg(..)]` at the top of the file.
    pub(crate) cfg: Option<Box<str>>,
    /// Possible declarations in skipped code or opaque attributes, e.g. salsa's
    /// `constructor = new_internal`.
    pub(crate) mentioned: Vec<Name>,
}

impl Item {
    /// Apply one removal per condition. Keep disabled variants and fields for references
    /// from other disabled code; number active tuple fields after filtering.
    pub(crate) fn apply_conditions(&mut self, removals: &[Removal], names: &mut Names) {
        let mut removed = FxHashMap::default();
        for ((part, _), removal) in self.conditions.iter().zip(removals) {
            if *part == Part::Attribute {
                self.has_unknown_attribute |= removal.is_kept();
            } else if !removal.is_kept() {
                removed.insert(*part, *removal);
            }
        }
        let keep = |all: &mut Box<[u32]>, part: fn(u32) -> Part| {
            let numbered = (0..).zip(std::mem::take(all));
            let kept = numbered.filter(|(number, _)| !removed.contains_key(&part(*number)));
            *all = kept.map(|(_, value)| value).collect();
        };
        let mut mark = |shape: Shape, fields: &mut [Field], part: &dyn Fn(u32) -> Part| {
            let mut position = 0;
            for (number, field) in (0..).zip(fields) {
                field.removal = removed.get(&part(number)).copied().unwrap_or_default();
                if shape == Shape::Tuple {
                    field.name = match field.removal.is_kept() {
                        true => names.intern(&position.to_string()),
                        false => Name::NONE,
                    };
                    position += u32::from(field.removal.is_kept());
                }
            }
        };
        match &mut self.data {
            ItemData::Struct {
                shape,
                fields,
                derives,
            } => {
                keep(derives, Part::Derive);
                mark(*shape, fields, &Part::Field);
            }
            ItemData::Enum { variants, derives } => {
                keep(derives, Part::Derive);
                for (number, variant) in (0..).zip(variants) {
                    let removal = removed.get(&Part::Variant(number));
                    variant.removal = removal.copied().unwrap_or_default();
                    let part = |field| Part::VariantField(number, field);
                    mark(variant.shape, &mut variant.fields, &part);
                }
            }
            ItemData::Function { parameters, .. } => keep(parameters, Part::Parameter),
            _ => {}
        }
    }
}

impl FileItems {
    /// Remap file-local identifiers into the project interner.
    pub(crate) fn rename(&mut self, shared: &mut Names) {
        let table = self.names.texts.iter().map(|text| shared.intern(text));
        let table = table.collect::<Vec<_>>();
        // Untrusted state may contain out-of-range name IDs.
        let rename = |name: &mut Name| {
            *name = table.get(name.0 as usize).copied().unwrap_or(Name::NONE);
        };
        self.ast.rename(rename);
        self.mentioned.iter_mut().for_each(rename);
        for item in &mut self.items {
            rename(&mut item.name);
            rename(&mut item.macro_name);
            for parameter in &mut item.generics.parameters {
                rename(&mut parameter.name);
            }
            match &mut item.data {
                ItemData::Struct { fields, .. } => {
                    fields.iter_mut().for_each(|field| rename(&mut field.name));
                }
                ItemData::Enum { variants, .. } => {
                    for variant in variants {
                        rename(&mut variant.name);
                        let fields = variant.fields.iter_mut();
                        fields.for_each(|field| rename(&mut field.name));
                    }
                }
                ItemData::Use(imports) => {
                    imports
                        .iter_mut()
                        .for_each(|import| rename(&mut import.name));
                }
                ItemData::ExternCrate { name } => rename(name),
                _ => {}
            }
        }
        self.names = Names::empty();
    }
}

impl Ast {
    fn rename(&mut self, rename: impl Fn(&mut Name)) {
        for segment in &mut self.segments {
            rename(&mut segment.name);
        }
        for argument in &mut self.arguments {
            if let Argument::Binding(name, ..) | Argument::Bounded(name, ..) = argument {
                rename(name);
            }
        }
    }
}
