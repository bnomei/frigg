//! Syntax that outlives its parse tree: types, paths, generics and declarations.
//!
//! Everything sits in flat vectors and refers to other parts by number. Declarations and function
//! bodies share [`Ast`], so types are looked up in one place. Lifetimes are left out.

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

// These have the same number in every table.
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
    /// Whether a path that starts with this name starts at a certain module.
    pub(crate) fn is_keyword(self) -> bool {
        matches!(self, Self::CRATE | Self::SELF | Self::SUPER)
    }
}

/// Interned identifiers.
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
    /// A table without the reserved names, for names that were moved to another table.
    pub(crate) fn empty() -> Self {
        Self::only_texts(Vec::new())
    }

    /// A table in which no name can be looked up.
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

/// Names of one body: those of the project, which cannot change, and those only the body uses.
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

/// Byte range in a file. An empty span means that the text is not in the file, for example because
/// a macro wrote it.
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

/// Part of one of the vectors.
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
    /// With its length, if that is written as a number.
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
    /// A constant, whose value is not kept.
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

    /// The name of a path without a qualifier, such as a local variable.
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
    /// All bounds of parameters and in the `where` clause.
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

/// How a function takes its receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelfKind {
    None,
    Value,
    Ref,
    RefMut,
    /// `self: Type`, whose type is the first parameter.
    Typed,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Field {
    /// Position for the fields of a tuple, as text.
    pub name: Name,
    /// Empty for the fields of a tuple.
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

/// One name that a `use` brings in.
#[derive(Debug, Clone)]
pub(crate) struct Import {
    pub path: PathId,
    /// The name in this module, or [`Name::UNDERSCORE`] for `as _`. Without meaning for a glob.
    pub name: Name,
    /// The name after `as`.
    pub alias: Span,
    pub is_glob: bool,
}

/// Something in an item that can have conditions of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    /// An attribute that could be a macro.
    Attribute,
    Derive(u32),
    /// The type of a parameter.
    Parameter(u32),
    /// A field of a struct.
    Field(u32),
    Variant(u32),
    /// A field of a variant.
    VariantField(u32, u32),
}

#[derive(Debug, Clone)]
pub(crate) enum ItemData {
    Module {
        is_inline: bool,
        /// From `#[path = ".."]`, with the condition of `cfg_attr` around it.
        paths: Box<[(Box<str>, Box<str>)]>,
    },
    /// A block that declares items. It is a scope of its own.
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
    /// The super traits are predicates on `Self`.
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
    /// `macro name { .. }`. A path leads to it, and names in it mean what they mean there.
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
    /// The name, or a keyword for items without one. For a block, its start.
    pub span: Span,
    /// Where the whole item is in the text that it was read from.
    pub place: Span,
    /// The module, block, trait or impl around it.
    pub parent: Option<ItemIndex>,
    /// The function, constant or static whose body holds this block.
    pub owner: Option<ItemIndex>,
    pub visibility: Visibility,
    /// Conditions of all `cfg` attributes, joined by newlines.
    pub cfg: Option<Box<str>>,
    /// Conditions of single parts of the item.
    pub conditions: Box<[(Part, Box<str>)]>,
    /// `#[macro_use]` on a module or extern crate.
    pub is_macro_use: bool,
    /// An attribute that could be a macro, which can add impls.
    pub has_unknown_attribute: bool,
    /// The name of the macro that a function of a proc-macro crate implements.
    pub macro_name: Name,
    pub generics: Generics,
    pub data: ItemData,
}

/// What one file declares. This depends on nothing but the text of the file.
#[derive(Debug, Default)]
pub struct FileItems {
    pub(crate) names: Names,
    pub(crate) ast: Ast,
    /// Items come after the item that contains them.
    pub(crate) items: Vec<Item>,
    /// Conditions of `#![cfg(..)]` at the top of the file.
    pub(crate) cfg: Option<Box<str>>,
    /// Names in attributes that could be macros. Such a macro can declare them, as salsa does with
    /// `constructor = new_internal`.
    pub(crate) mentioned: Vec<Name>,
}

impl Item {
    /// Takes away the parts that `cfg` removes. `removals` has one for each condition. Fields and
    /// variants are only marked, because other removed code can mean them.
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
    /// Replaces the numbers of the own table by those of a shared one.
    pub(crate) fn rename(&mut self, shared: &mut Names) {
        let table = self.names.texts.iter().map(|text| shared.intern(text));
        let table = table.collect::<Vec<_>>();
        // A state that somebody forged can have numbers without a name.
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
