//! Declarations as bytes, so that a later run does not have to parse files that stayed the same.
//!
//! What a file declares and where it does so are kept apart. Most edits only move declarations, and
//! then nothing can change outside of the file.
//!
//! The bytes come back from a file that anybody could have written. Reading them returns `None` for
//! numbers that lead nowhere, and for types that contain themselves or share too many parts.

use crate::ast::{
    Argument, Ast, Field, FileItems, GenericParameter, Generics, Import, Intern, Item, ItemData,
    List, Name, Names, ParameterKind, Part, Path, PathId, Segment, SelfKind, Shape, Span, Type,
    TypeId, Variant, Visibility,
};
use crate::cfg::Removal;
use crate::tokens::{Origin, Snippet};

/// The declarations of a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Declarations {
    pub facts: Vec<u8>,
    pub places: Vec<u8>,
}

/// The deepest type that is read. Parsing stops far earlier.
const MAX_DEPTH: u32 = 1_000;

pub(crate) fn put_number(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

pub(crate) fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    put_number(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// Takes values from the front of a slice.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub(crate) fn number(&mut self) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let (first, rest) = self.0.split_first()?;
            self.0 = rest;
            value |= u64::from(first & 0x7f) << shift;
            if first & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    pub(crate) fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    pub(crate) fn bytes(&mut self) -> Option<&'a [u8]> {
        let count = usize::try_from(self.number()?).ok()?;
        self.take(count)
    }

    pub(crate) fn text(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.bytes()?).ok()
    }
}

#[derive(Default)]
struct Writer {
    out: Declarations,
    last_place: u32,
}

struct Reader<'a> {
    facts: Bytes<'a>,
    places: Bytes<'a>,
    last_place: u32,
    /// Names of the project by their number in the file.
    names: Vec<Name>,
}

trait Stored: Sized {
    fn write(&self, out: &mut Writer);
    fn read(from: &mut Reader<'_>) -> Option<Self>;
}

/// Implements [`Stored`] by listing all parts of a type. The compiler complains if one is missing.
macro_rules! stored {
    (struct $name:ident { $($field:ident),+ }) => {
        impl Stored for $name {
            fn write(&self, out: &mut Writer) {
                let Self { $($field),+ } = self;
                $($field.write(out);)+
            }

            fn read(from: &mut Reader<'_>) -> Option<Self> {
                $(let $field = Stored::read(from)?;)+
                Some(Self { $($field),+ })
            }
        }
    };
    (enum $name:ident {
        $($number:literal $variant:ident $(($($part:ident),+))? $({ $($field:ident),+ })?),+
    }) => {
        impl Stored for $name {
            fn write(&self, out: &mut Writer) {
                match self {
                    $(Self::$variant $(($($part),+))? $({ $($field),+ })? => {
                        out.out.facts.push($number);
                        $($($part.write(out);)+)?
                        $($($field.write(out);)+)?
                    })+
                }
            }

            fn read(from: &mut Reader<'_>) -> Option<Self> {
                Some(match from.facts.take(1)?[0] {
                    $($number => {
                        $($(let $part = Stored::read(from)?;)+)?
                        $($(let $field = Stored::read(from)?;)+)?
                        Self::$variant $(($($part),+))? $({ $($field),+ })?
                    })+
                    _ => return None,
                })
            }
        }
    };
}

impl Stored for u32 {
    fn write(&self, out: &mut Writer) {
        put_number(&mut out.out.facts, u64::from(*self));
    }

    fn read(from: &mut Reader<'_>) -> Option<Self> {
        from.facts.number()?.try_into().ok()
    }
}

impl Stored for bool {
    fn write(&self, out: &mut Writer) {
        out.out.facts.push(u8::from(*self));
    }

    fn read(from: &mut Reader<'_>) -> Option<Self> {
        Some(from.facts.take(1)?[0] != 0)
    }
}

impl Stored for Box<str> {
    fn write(&self, out: &mut Writer) {
        put_bytes(&mut out.out.facts, self.as_bytes());
    }

    fn read(from: &mut Reader<'_>) -> Option<Self> {
        from.facts.text().map(Self::from)
    }
}

impl<T: Stored> Stored for Option<T> {
    fn write(&self, out: &mut Writer) {
        self.is_some().write(out);
        if let Some(value) = self {
            value.write(out);
        }
    }

    fn read(from: &mut Reader<'_>) -> Option<Self> {
        Some(match bool::read(from)? {
            true => Some(T::read(from)?),
            false => None,
        })
    }
}

impl<T: Stored> Stored for Vec<T> {
    fn write(&self, out: &mut Writer) {
        put_number(&mut out.out.facts, self.len() as u64);
        self.iter().for_each(|value| value.write(out));
    }

    fn read(from: &mut Reader<'_>) -> Option<Self> {
        let count = from.facts.number()?;
        // Every value takes at least a byte.
        let left = from.facts.0.len() + from.places.0.len();
        let mut values = Self::with_capacity(count.min(left as u64) as usize);
        for _ in 0..count {
            values.push(T::read(from)?);
        }
        Some(values)
    }
}

impl<T: Stored> Stored for Box<[T]> {
    fn write(&self, out: &mut Writer) {
        put_number(&mut out.out.facts, self.len() as u64);
        self.iter().for_each(|value| value.write(out));
    }

    fn read(from: &mut Reader<'_>) -> Option<Self> {
        Vec::read(from).map(Self::from)
    }
}

impl<A: Stored, B: Stored> Stored for (A, B) {
    fn write(&self, out: &mut Writer) {
        self.0.write(out);
        self.1.write(out);
    }

    fn read(from: &mut Reader<'_>) -> Option<Self> {
        Some((A::read(from)?, B::read(from)?))
    }
}

impl Stored for Name {
    fn write(&self, out: &mut Writer) {
        self.0.write(out);
    }

    fn read(from: &mut Reader<'_>) -> Option<Self> {
        let number = u32::read(from)?;
        from.names.get(number as usize).copied()
    }
}

/// Distances in both directions as small numbers.
fn put_distance(out: &mut Vec<u8>, distance: i64) {
    put_number(out, ((distance << 1) ^ (distance >> 63)) as u64);
}

fn read_distance(from: &mut Bytes<'_>) -> Option<i64> {
    let value = from.number()?;
    Some((value >> 1) as i64 ^ -((value & 1) as i64))
}

impl Stored for Span {
    fn write(&self, out: &mut Writer) {
        let places = &mut out.out.places;
        put_distance(places, i64::from(self.start) - i64::from(out.last_place));
        put_distance(places, i64::from(self.end) - i64::from(self.start));
        // Places that are not in the file would only make the next distance larger.
        if !self.is_none() {
            out.last_place = self.start;
        }
    }

    fn read(from: &mut Reader<'_>) -> Option<Self> {
        let start = i64::from(from.last_place).checked_add(read_distance(&mut from.places)?)?;
        let end = start.checked_add(read_distance(&mut from.places)?)?;
        let span = Self {
            start: start.try_into().ok()?,
            end: end.try_into().ok()?,
        };
        if !span.is_none() {
            from.last_place = span.start;
        }
        (span.start <= span.end).then_some(span)
    }
}

impl Stored for Origin {
    fn write(&self, out: &mut Writer) {
        match self {
            Self::Offset(offset) => {
                false.write(out);
                put_distance(&mut out.out.places, *offset);
            }
            Self::Tokens(tokens) => {
                true.write(out);
                tokens.write(out);
            }
        }
    }

    fn read(from: &mut Reader<'_>) -> Option<Self> {
        Some(match bool::read(from)? {
            false => Self::Offset(read_distance(&mut from.places)?),
            true => Self::Tokens(Stored::read(from)?),
        })
    }
}

/// The conditions are stored. What they mean depends on the manifests.
impl Stored for Removal {
    fn write(&self, _: &mut Writer) {}

    fn read(_: &mut Reader<'_>) -> Option<Self> {
        Some(Self::KEPT)
    }
}

stored!(struct List { start, length });
stored!(struct Snippet { text, origin });
stored!(struct Path { is_global, own, through, segments });
stored!(struct Segment { name, span, arguments, has_arguments });
stored!(struct Ast { types, type_lists, paths, segments, arguments, bounds });
stored!(struct GenericParameter { name, span, kind, bounds, default });
stored!(struct Generics { parameters, predicates });
stored!(struct Field { name, span, ty, visibility, removal });
stored!(struct Variant { name, span, shape, fields, removal });
stored!(struct Import { path, name, alias, is_glob });
stored!(struct Item {
    name, span, place, parent, owner, visibility, cfg, conditions, is_macro_use,
    has_unknown_attribute, macro_name, generics, data
});
stored!(enum Part {
    0 Attribute, 1 Derive(number), 2 Parameter(number), 3 Field(number), 4 Variant(number),
    5 VariantField(variant, number)
});
stored!(enum Type {
    0 Unknown, 1 Never, 2 Path(path), 3 Ref(is_mutable, inner), 4 Pointer(is_mutable, inner),
    5 Slice(inner), 6 Array(inner, length), 7 Tuple(parts), 8 Function(parts), 9 Dyn(bounds), 10 Impl(bounds)
});
stored!(enum Argument {
    0 Type(ty), 1 Binding(name, span, ty), 2 Bounded(name, span, bounds), 3 Constant
});
stored!(enum ParameterKind { 0 Type, 1 Const });
stored!(enum Visibility { 0 Private, 1 Public, 2 Crate, 3 Super, 4 In(path) });
stored!(enum SelfKind { 0 None, 1 Value, 2 Ref, 3 RefMut, 4 Typed });
stored!(enum Shape { 0 Unit, 1 Tuple, 2 Named });
stored!(enum ItemData {
    0 Module { is_inline, paths },
    1 Block,
    2 Struct { shape, fields, derives },
    3 Enum { variants, derives },
    4 Trait,
    5 Impl { implemented, ty, is_negative },
    6 Function { receiver, parameters, result, is_async, has_body },
    7 Const(ty),
    8 Static(ty),
    9 Alias { ty, bounds },
    10 Use(imports),
    11 ExternCrate { name },
    12 MacroRules { rules, is_exported },
    13 MacroCall { path, arguments }
});

impl Declarations {
    pub(crate) fn of(items: &FileItems) -> Self {
        let mut out = Writer::default();
        let FileItems {
            names,
            ast,
            items,
            cfg,
            mentioned,
        } = items;
        put_number(&mut out.out.facts, names.texts().len() as u64);
        for text in names.texts() {
            text.write(&mut out);
        }
        ast.write(&mut out);
        items.write(&mut out);
        cfg.write(&mut out);
        mentioned.write(&mut out);
        out.out
    }
}

/// Reads declarations and adds their names to those of the project.
pub(crate) fn read_declarations(
    facts: &[u8],
    places: &[u8],
    names: &mut Names,
) -> Option<FileItems> {
    let mut from = Reader {
        facts: Bytes(facts),
        places: Bytes(places),
        last_place: 0,
        names: Vec::new(),
    };
    for _ in 0..from.facts.number()? {
        let text = from.facts.text()?;
        from.names.push(names.intern(text));
    }
    let items = FileItems {
        names: Names::empty(),
        ast: Stored::read(&mut from)?,
        items: Stored::read(&mut from)?,
        cfg: Stored::read(&mut from)?,
        mentioned: Stored::read(&mut from)?,
    };
    let is_complete = from.facts.0.is_empty() && from.places.0.is_empty();
    (is_complete && is_sound(&items)).then_some(items)
}

/// How deep a type or path is, and how many parts it has.
#[derive(Clone, Copy, Default)]
struct Extent {
    depth: u32,
    size: usize,
}

impl Extent {
    fn and(self, other: Self) -> Self {
        Self {
            depth: self.depth.max(other.depth),
            size: self.size.saturating_add(other.size),
        }
    }
}

/// The extents of all types and paths of a file.
///
/// Lowering adds the parts of a type or path before the whole, so they are looked at in that order.
/// A part that was not looked at yet does not exist or contains the whole.
struct Extents<'a> {
    ast: &'a Ast,
    types: Vec<Extent>,
    paths: Vec<Extent>,
    /// How many parts can still be looked at. In what lowering writes, nothing is a part of more
    /// than one thing. In other files, a few types can share so many parts that reading them never
    /// ends.
    left: usize,
}

impl Extents<'_> {
    fn look_at(&mut self, parts: usize) -> Option<()> {
        self.left = self.left.checked_sub(parts)?;
        Some(())
    }

    fn ty(&mut self, ty: TypeId) -> Option<Extent> {
        self.look_at(1)?;
        self.types.get(ty as usize).copied()
    }

    fn path(&mut self, path: PathId) -> Option<Extent> {
        self.look_at(1)?;
        self.paths.get(path as usize).copied()
    }

    fn bounds(&mut self, bounds: List) -> Option<Extent> {
        let mut paths = part(&self.ast.bounds, bounds)?.iter();
        paths.try_fold(Extent::default(), |all, path| {
            Some(all.and(self.path(*path)?))
        })
    }

    /// Looks at the types before this number.
    fn add_types(&mut self, end: usize) -> Option<()> {
        while self.types.len() < end {
            let parts = match *self.ast.types.get(self.types.len())? {
                Type::Unknown | Type::Never => Extent::default(),
                Type::Ref(_, inner)
                | Type::Pointer(_, inner)
                | Type::Slice(inner)
                | Type::Array(inner, _) => self.ty(inner)?,
                Type::Tuple(parts) | Type::Function(parts) => {
                    let mut parts = part(&self.ast.type_lists, parts)?.iter();
                    parts.try_fold(Extent::default(), |all, ty| Some(all.and(self.ty(*ty)?)))?
                }
                Type::Path(path) => self.path(path)?,
                Type::Dyn(bounds) | Type::Impl(bounds) => self.bounds(bounds)?,
            };
            if parts.depth >= MAX_DEPTH {
                return None;
            }
            self.types.push(Extent {
                depth: parts.depth + 1,
                size: parts.size.saturating_add(1),
            });
        }
        Some(())
    }

    fn add_path(&mut self, path: &Path) -> Option<()> {
        let mut all = match path.through {
            Some(path) => self.path(path)?,
            None => Extent::default(),
        };
        let mut types = path.own.into_iter().collect::<Vec<_>>();
        for segment in part(&self.ast.segments, path.segments)? {
            self.look_at(1)?;
            for argument in part(&self.ast.arguments, segment.arguments)? {
                self.look_at(1)?;
                match *argument {
                    Argument::Type(ty) | Argument::Binding(_, _, ty) => types.push(ty),
                    Argument::Bounded(_, _, bounds) => all = all.and(self.bounds(bounds)?),
                    Argument::Constant => {}
                }
            }
        }
        for ty in types {
            self.add_types(ty as usize + 1)?;
            all = all.and(self.ty(ty)?);
        }
        all.size = all.size.saturating_add(1);
        self.paths.push(all);
        Some(())
    }

    // What the items use.

    fn uses(&mut self, extent: Option<Extent>) -> bool {
        extent.is_some_and(|extent| self.look_at(extent.size).is_some())
    }

    fn uses_type(&mut self, ty: TypeId) -> bool {
        let extent = self.ty(ty);
        self.uses(extent)
    }

    fn uses_path(&mut self, path: PathId) -> bool {
        let extent = self.path(path);
        self.uses(extent)
    }

    fn uses_bounds(&mut self, bounds: List) -> bool {
        let extent = self.bounds(bounds);
        self.uses(extent)
    }

    fn uses_visibility(&mut self, visibility: &Visibility) -> bool {
        match visibility {
            Visibility::In(at) => self.uses_path(*at),
            _ => true,
        }
    }

    fn uses_fields(&mut self, fields: &[Field]) -> bool {
        let mut fields = fields.iter();
        fields.all(|field| self.uses_type(field.ty) && self.uses_visibility(&field.visibility))
    }

    fn uses_all(&mut self, item: &Item) -> bool {
        let Generics {
            parameters,
            predicates,
        } = &item.generics;
        self.uses_visibility(&item.visibility)
            && parameters.iter().all(|parameter| {
                self.uses_bounds(parameter.bounds)
                    && parameter.default.is_none_or(|ty| self.uses_type(ty))
            })
            && predicates
                .iter()
                .all(|(own, bounds)| self.uses_type(*own) && self.uses_bounds(*bounds))
            && match &item.data {
                ItemData::Struct {
                    fields, derives, ..
                } => self.uses_fields(fields) && derives.iter().all(|path| self.uses_path(*path)),
                ItemData::Enum { variants, derives } => {
                    variants
                        .iter()
                        .all(|variant| self.uses_fields(&variant.fields))
                        && derives.iter().all(|path| self.uses_path(*path))
                }
                ItemData::Impl {
                    implemented, ty, ..
                } => implemented.is_none_or(|path| self.uses_path(path)) && self.uses_type(*ty),
                ItemData::Function {
                    parameters, result, ..
                } => {
                    parameters.iter().all(|ty| self.uses_type(*ty))
                        && result.is_none_or(|ty| self.uses_type(ty))
                }
                ItemData::Const(ty) | ItemData::Static(ty) => self.uses_type(*ty),
                ItemData::Alias { ty, bounds } => {
                    ty.is_none_or(|ty| self.uses_type(ty)) && self.uses_bounds(*bounds)
                }
                ItemData::Use(imports) => imports.iter().all(|import| self.uses_path(import.path)),
                ItemData::MacroCall { path, .. } => self.uses_path(*path),
                ItemData::Module { .. }
                | ItemData::Block
                | ItemData::Trait
                | ItemData::ExternCrate { .. }
                | ItemData::MacroRules { .. } => true,
            }
    }
}

fn part<T>(all: &[T], list: List) -> Option<&[T]> {
    all.get(list.start as usize..)?.get(..list.length as usize)
}

/// Whether all numbers lead somewhere, and nothing contains itself or has too many parts.
fn is_sound(file: &FileItems) -> bool {
    let ast = &file.ast;
    let parts = ast.types.len()
        + ast.type_lists.len()
        + ast.paths.len()
        + ast.segments.len()
        + ast.arguments.len()
        + ast.bounds.len();
    let mut extents = Extents {
        ast,
        types: Vec::with_capacity(ast.types.len()),
        paths: Vec::with_capacity(ast.paths.len()),
        left: MIN_PARTS + 8 * parts,
    };
    ast.paths
        .iter()
        .all(|path| extents.add_path(path).is_some())
        && extents.add_types(ast.types.len()).is_some()
        && ast
            .bounds
            .iter()
            .all(|path| (*path as usize) < ast.paths.len())
        && file.items.iter().enumerate().all(|(number, item)| {
            let is_before = |other: u32| (other as usize) < number;
            item.parent.is_none_or(is_before)
                && item.owner.is_none_or(is_before)
                && extents.uses_all(item)
        })
}

/// How many parts can be looked at in a small file. For others, it is a multiple of what they have.
const MIN_PARTS: usize = 1000;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lower::read_items;
    use crate::syntax::parse;

    #[test]
    fn types_that_share_too_many_parts_are_not_read() {
        let text = "const ONE: u8 = 1;";
        let tree = parse(text).expect("this is Rust");
        let is_read = |shares: u32| {
            let mut file = read_items(tree.root_node(), text, &Origin::Offset(0));
            let first = file.ast.types.len() as u32;
            file.ast.types.push(Type::Never);
            for number in first..first + shares {
                let parts = List::of(&mut file.ast.type_lists, [number, number]);
                file.ast.types.push(Type::Tuple(parts));
            }
            file.items[0].data = ItemData::Const(first + shares);
            let Declarations { facts, places } = Declarations::of(&file);
            read_declarations(&facts, &places, &mut Names::default()).is_some()
        };
        assert!(is_read(2));
        // As a tree, this has 2^40 parts.
        assert!(!is_read(40));
    }
}
