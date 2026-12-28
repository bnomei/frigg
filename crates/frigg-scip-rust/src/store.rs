//! Declarations as bytes, so that a later run does not have to parse files that stayed the same.
//!
//! The bytes come back from a file that anybody could have written. Reading them returns `None` for
//! numbers that lead nowhere, and for types that contain themselves or share too many parts.

use frigg_scip::{In, Out, Stored, Written};

use crate::ast::{
    Argument, Ast, Field, FileItems, GenericParameter, Generics, Import, Item, ItemData, List,
    Name, Names, ParameterKind, Part, Path, PathId, Segment, SelfKind, Shape, Span, Type, TypeId,
    Variant, Visibility,
};
use crate::cfg::Removal;
use crate::tokens::{Origin, Snippet};

/// The deepest type that is read. Parsing stops far earlier.
const MAX_DEPTH: u32 = 1_000;

/// What `frigg_scip::stored!` does, for types that are defined elsewhere and have variants with
/// several values. The compiler complains if a part is missing.
macro_rules! stored {
    (struct $name:ident { $($field:ident),+ }) => {
        impl Written for $name {
            fn write(&self, out: &mut Out) {
                let Self { $($field),+ } = self;
                $($field.write(out);)+
            }
        }

        impl Stored for $name {
            fn read(from: &mut In<'_>) -> Option<Self> {
                $(let $field = Stored::read(from)?;)+
                Some(Self { $($field),+ })
            }
        }
    };
    (enum $name:ident {
        $($number:literal $variant:ident $(($($part:ident),+))? $({ $($field:ident),+ })?),+
    }) => {
        impl Written for $name {
            fn write(&self, out: &mut Out) {
                match self {
                    $(Self::$variant $(($($part),+))? $({ $($field),+ })? => {
                        out.number($number);
                        $($($part.write(out);)+)?
                        $($($field.write(out);)+)?
                    })+
                }
            }
        }

        impl Stored for $name {
            fn read(from: &mut In<'_>) -> Option<Self> {
                Some(match from.number()? {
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

impl Written for Name {
    fn write(&self, out: &mut Out) {
        self.0.write(out);
    }
}

impl Stored for Name {
    fn read(from: &mut In<'_>) -> Option<Self> {
        u32::read(from).map(Self)
    }
}

impl Written for Names {
    fn write(&self, out: &mut Out) {
        self.texts().write(out);
    }
}

impl Stored for Names {
    fn read(from: &mut In<'_>) -> Option<Self> {
        Stored::read(from).map(Self::only_texts)
    }
}

impl Written for Span {
    fn write(&self, out: &mut Out) {
        self.start.write(out);
        (self.end - self.start).write(out);
    }
}

impl Stored for Span {
    fn read(from: &mut In<'_>) -> Option<Self> {
        let start = u32::read(from)?;
        let end = start.checked_add(u32::read(from)?)?;
        Some(Self { start, end })
    }
}

/// The conditions are stored. What they mean depends on the manifests.
impl Written for Removal {
    fn write(&self, _: &mut Out) {}
}

impl Stored for Removal {
    fn read(_: &mut In<'_>) -> Option<Self> {
        Some(Self::KEPT)
    }
}

stored!(enum Origin { 0 Offset(offset), 1 Tokens(tokens) });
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
    13 MacroCall { path, arguments },
    14 Macro
});

impl Written for FileItems {
    fn write(&self, out: &mut Out) {
        let Self {
            names,
            ast,
            items,
            cfg,
            mentioned,
        } = self;
        names.write(out);
        ast.write(out);
        items.write(out);
        cfg.write(out);
        mentioned.write(out);
    }
}

impl Stored for FileItems {
    fn read(from: &mut In<'_>) -> Option<Self> {
        let items = Self {
            names: Stored::read(from)?,
            ast: Stored::read(from)?,
            items: Stored::read(from)?,
            cfg: Stored::read(from)?,
            mentioned: Stored::read(from)?,
        };
        is_sound(&items).then_some(items)
    }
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
                | ItemData::Macro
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
    fn types_that_share_too_many_parts_are_not_sound() {
        let text = "const ONE: u8 = 1;";
        let tree = parse(text).expect("this is Rust");
        let is_sound = |shares: u32| {
            let mut file = read_items(tree.root_node(), text, &Origin::Offset(0));
            let first = file.ast.types.len() as u32;
            file.ast.types.push(Type::Never);
            for number in first..first + shares {
                let parts = List::of(&mut file.ast.type_lists, [number, number]);
                file.ast.types.push(Type::Tuple(parts));
            }
            file.items[0].data = ItemData::Const(first + shares);
            is_sound(&file)
        };
        assert!(is_sound(2));
        // As a tree, this has 2^40 parts.
        assert!(!is_sound(40));
    }
}
