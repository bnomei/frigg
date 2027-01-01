//! Maps Rust targets to SCIP symbols, definitions and references.
//! Package versions are omitted to keep `frigg rust <package> . <target>/module/Type#method().`
//! stable across releases.

use std::borrow::Cow;
use std::ops::Range;

use frigg_scip::{Definition, Key, Suffix, SymbolKind, Symbols, Writer};
use rustc_hash::FxHashMap;

use crate::ast::{Ast, Field, Item, ItemData, List, Name, SelfKind, Span, Type, TypeId};
use crate::cargo::TargetKind;
use crate::cfg::Removal;
use crate::project::{CrateId, DefId, Head, ModuleId, Project, STD, Space};
use crate::resolve::FileLinks;
use crate::stable::Ids;
use crate::types::{NO_VARIANT, Target, View};

/// Stop expanding long type expressions in impl names.
const MAX_TYPE_TEXT: usize = 200;

/// Give active `cfg` alternatives the unsuffixed symbol without renumbering source indices.
fn kept_first<T>(
    all: &[T],
    removal: impl Fn(&T) -> Removal + Copy,
) -> impl Iterator<Item = (u16, &T)> {
    let numbered = (0..NO_VARIANT).zip(all);
    let kept = numbered
        .clone()
        .filter(move |(_, part)| removal(part).is_kept());
    kept.chain(numbered.filter(move |(_, part)| !removal(part).is_kept()))
}

impl Project {
    /// Libraries use `lib/`; other targets include their kind and crate name.
    pub(crate) fn name_crate(&self, symbols: &mut Symbols, id: CrateId) -> Key {
        let krate = &self.crates[id as usize];
        if self.module(krate.root).krate == STD {
            return symbols.outside_package(&krate.name);
        }
        let package = self.workspace.packages.get(krate.package);
        let package = symbols.package(package.map_or("", |package| &package.name));
        let kind = krate.kind.name();
        if krate.kind == TargetKind::Lib {
            return symbols.add(package, Suffix::Namespace, kind);
        }
        let kind = symbols.share(package, Suffix::Namespace, kind);
        symbols.add(kind, Suffix::Namespace, &krate.name)
    }

    pub(crate) fn name_def(&self, symbols: &mut Symbols, around: Key, id: DefId) -> Key {
        let item = self.item(id);
        let suffix = match &item.data {
            ItemData::Module { .. } => Suffix::Namespace,
            ItemData::Struct { .. }
            | ItemData::Enum { .. }
            | ItemData::Trait
            | ItemData::Alias { .. } => Suffix::Type,
            ItemData::Function { .. } => Suffix::Method,
            ItemData::Const(_) | ItemData::Static(_) => Suffix::Term,
            ItemData::Macro | ItemData::MacroRules { .. } => Suffix::Macro,
            ItemData::Impl { .. } => {
                let around = symbols.share(around, Suffix::Type, "impl");
                return symbols.add(around, Suffix::TypeParameter, &self.impl_name(id));
            }
            // Unreferenced items still need distinct identities for change detection.
            ItemData::Block => return symbols.add(around, Suffix::Meta, "block"),
            ItemData::Use(_) | ItemData::ExternCrate { .. } => {
                return symbols.add(around, Suffix::Meta, "use");
            }
            ItemData::MacroCall { .. } => return symbols.add(around, Suffix::Meta, "call"),
        };
        symbols.add(around, suffix, self.names.text(item.name))
    }

    pub(crate) fn name_parts(
        &self,
        symbols: &mut Symbols,
        key: Key,
        id: DefId,
        parts: &mut FxHashMap<Target, Key>,
    ) {
        let item = self.item(id);
        let text = |name: Name| self.names.text(name);
        for (number, parameter) in (0..NO_VARIANT).zip(&item.generics.parameters) {
            let named = symbols.add(key, Suffix::TypeParameter, text(parameter.name));
            parts.insert(Target::Parameter(id, number), named);
        }
        let mut name_fields = |symbols: &mut Symbols, around, variant, fields| {
            for (number, field) in kept_first::<Field>(fields, |field| field.removal) {
                // Tuple fields have no name span.
                if !field.span.is_none() {
                    let named = symbols.add(around, Suffix::Term, text(field.name));
                    parts.insert(Target::Field(id, variant, number), named);
                }
            }
        };
        match &item.data {
            ItemData::Struct { fields, .. } => name_fields(symbols, key, NO_VARIANT, fields),
            ItemData::Enum { variants, .. } => {
                let mut named = Vec::new();
                for (number, variant) in kept_first(variants, |variant| variant.removal) {
                    let around = symbols.add(key, Suffix::Type, text(variant.name));
                    name_fields(symbols, around, number, &variant.fields);
                    named.push((Target::Variant(id, number), around));
                }
                parts.extend(named);
            }
            _ => {}
        }
    }

    /// Use `Trait for Type` for trait impls and `Type` for inherent impls.
    fn impl_name(&self, id: DefId) -> String {
        let mut name = String::new();
        if let ItemData::Impl {
            implemented, ty, ..
        } = self.item(id).data
        {
            let ast = self.ast(id);
            if let Some(path) = implemented {
                self.write_path(&mut name, ast, path);
                name.push_str(" for ");
            }
            self.write_type(&mut name, ast, ty);
        }
        name
    }

    fn write_list<T: Copy>(
        &self,
        out: &mut String,
        parts: &[T],
        separator: &str,
        write: impl Fn(&mut String, T),
    ) {
        for (index, part) in parts.iter().enumerate() {
            if out.len() >= MAX_TYPE_TEXT {
                return;
            }
            if index > 0 {
                out.push_str(separator);
            }
            write(out, *part);
        }
    }

    fn write_type(&self, out: &mut String, ast: &Ast, ty: TypeId) {
        if out.len() >= MAX_TYPE_TEXT {
            return;
        }
        let bounds = |out: &mut String, bounds: List| {
            self.write_list(out, &ast.bounds[bounds.range()], " + ", |out, path| {
                self.write_path(out, ast, path);
            });
        };
        let types = |out: &mut String, types: &[TypeId]| {
            self.write_list(out, types, ", ", |out, ty| self.write_type(out, ast, ty));
        };
        match ast.types[ty as usize] {
            Type::Unknown => out.push('_'),
            Type::Never => out.push('!'),
            Type::Path(path) => self.write_path(out, ast, path),
            Type::Ref(is_mutable, inner) => {
                out.push_str(if is_mutable { "&mut " } else { "&" });
                self.write_type(out, ast, inner);
            }
            Type::Pointer(is_mutable, inner) => {
                out.push_str(if is_mutable { "*mut " } else { "*const " });
                self.write_type(out, ast, inner);
            }
            Type::Slice(inner) => {
                out.push('[');
                self.write_type(out, ast, inner);
                out.push(']');
            }
            Type::Array(inner, length) => {
                out.push('[');
                self.write_type(out, ast, inner);
                match length {
                    Some(length) => out.push_str(&format!("; {length}]")),
                    None => out.push_str("; _]"),
                }
            }
            Type::Tuple(parts) => {
                out.push('(');
                types(out, &ast.type_lists[parts.range()]);
                out.push(')');
            }
            Type::Function(parts) => {
                out.push_str("fn(");
                types(out, &ast.type_lists[parts.range()]);
                out.push(')');
            }
            Type::Dyn(list) => {
                out.push_str("dyn ");
                bounds(out, list);
            }
            Type::Impl(list) => {
                out.push_str("impl ");
                bounds(out, list);
            }
        }
    }

    fn write_path(&self, out: &mut String, ast: &Ast, path: u32) {
        use crate::ast::Argument;

        if out.len() >= MAX_TYPE_TEXT {
            return;
        }
        let written = &ast.paths[path as usize];
        if let Some(own) = written.own {
            out.push('<');
            self.write_type(out, ast, own);
            out.push_str(">::");
        }
        // Keep only the final segment unless an explicit receiver qualifies the path.
        let segments = ast.segments(path);
        let first = if written.own.is_some() {
            0
        } else {
            segments.len().saturating_sub(1)
        };
        self.write_list(out, &segments[first..], "::", |out, segment| {
            out.push_str(self.names.text(segment.name));
            let arguments = &ast.arguments[segment.arguments.range()];
            if arguments.is_empty() {
                return;
            }
            out.push('<');
            self.write_list(out, arguments, ", ", |out, argument| match argument {
                Argument::Type(ty) => self.write_type(out, ast, ty),
                Argument::Binding(name, _, ty) => {
                    out.push_str(self.names.text(name));
                    out.push_str(" = ");
                    self.write_type(out, ast, ty);
                }
                Argument::Bounded(name, ..) => out.push_str(self.names.text(name)),
                Argument::Constant => out.push('_'),
            });
            out.push('>');
        });
    }
}

/// Emit definitions before references using spans from the same source snapshot.
pub(crate) fn write_links(
    view: &View<'_>,
    ids: &Ids,
    text: &str,
    module: Option<ModuleId>,
    links: &FileLinks,
    out: &mut Writer<'_, impl frigg_scip::Language>,
) {
    let itself = module.map(|module| (Span::NONE, Target::Module(module)));
    for (span, target) in itself.iter().chain(&links.definitions) {
        let Some(symbol) = ids.symbol(*target) else {
            continue;
        };
        let written = text.get(range(*span)).unwrap_or_default();
        let Some((name, kind)) = describe(view, *target, written) else {
            continue;
        };
        let (implements, of_type) = match target {
            Target::Def(def) if !view.unrecorded().is_spent => {
                (implemented(view, *def), own_type(view, *def))
            }
            _ => (None, None),
        };
        let implements = implements.and_then(|def| ids.def_key(def));
        let what = Definition {
            name: &name,
            kind,
            implements: implements.as_slice(),
            of_type: of_type.and_then(|def| ids.def_key(def)),
        };
        out.define(range(*span), symbol, what);
        if let Target::Local(number) = target
            && links.incomplete_locals.contains(number)
        {
            out.open_candidate(span.start as usize, symbol);
        }
    }
    for (span, target) in &links.references {
        match ids.symbol(*target) {
            Some(symbol) => out.refer(range(*span), symbol),
            None if view.is_outside(*target) => out.outside(range(*span)),
            // Tuple fields have numeric indices but no declaration symbols.
            None if matches!(target, Target::Field(..)) => {}
            None => out.open(range(*span)),
        }
    }
}

fn range(span: Span) -> Range<usize> {
    span.start as usize..span.end as usize
}

/// Only project ADTs and trait objects contribute impl target links.
fn own_type(view: &View<'_>, id: DefId) -> Option<DefId> {
    match view.item(id).data {
        ItemData::Impl { .. } => match view.header(id)?.head? {
            Head::Adt(def) | Head::Dyn(def) if !view.is_std(def) => Some(def),
            _ => None,
        },
        _ => None,
    }
}

/// Link an impl to its project trait, or an impl member to its trait counterpart.
fn implemented(view: &View<'_>, id: DefId) -> Option<DefId> {
    let around = match view.item(id).data {
        ItemData::Impl { .. } => id,
        _ => view.def(id).container?,
    };
    let implemented = view.header(around)?.implemented?;
    let found = if around == id {
        implemented
    } else {
        let item = view.item(id);
        let is_type = matches!(item.data, ItemData::Alias { .. });
        let space = if is_type { Space::Types } else { Space::Values };
        view.member(implemented, item.name, space)?
    };
    (!view.is_std(found)).then_some(found)
}

fn describe<'a>(
    view: &'a View<'_>,
    target: Target,
    written: &'a str,
) -> Option<(Cow<'a, str>, SymbolKind)> {
    let written = || Cow::Borrowed(written.strip_prefix("r#").unwrap_or(written));
    Some(match target {
        Target::Def(def) => {
            let item = view.item(def);
            let name = match item.data {
                ItemData::Impl { .. } => {
                    Cow::Owned(format!("impl {}", view.unrecorded().impl_name(def)))
                }
                _ => Cow::Borrowed(view.names.text(item.name)),
            };
            (name, kind(view, def, item))
        }
        Target::Module(module) => {
            let name = match view.module_name(module) {
                "" => &view.crate_at(module).name,
                name => name,
            };
            (Cow::Borrowed(name), SymbolKind::Module)
        }
        Target::Variant(..) => (written(), SymbolKind::EnumMember),
        Target::Field(..) => (written(), SymbolKind::Field),
        Target::Parameter(..) => (written(), SymbolKind::TypeParameter),
        Target::Local(_) => (written(), SymbolKind::Variable),
        Target::Outside | Target::Open => return None,
    })
}

fn kind(view: &View<'_>, id: DefId, item: &Item) -> SymbolKind {
    let is_member = view.def(id).container.is_some();
    match item.data {
        ItemData::Struct { .. } => SymbolKind::Struct,
        ItemData::Enum { .. } => SymbolKind::Enum,
        ItemData::Trait => SymbolKind::Trait,
        ItemData::Impl { .. } => SymbolKind::Impl,
        ItemData::Function { receiver, .. } => match receiver {
            _ if !is_member => SymbolKind::Function,
            SelfKind::None => SymbolKind::StaticMethod,
            _ => SymbolKind::Method,
        },
        ItemData::Const(_) => SymbolKind::Constant,
        ItemData::Static(_) => SymbolKind::StaticVariable,
        ItemData::Alias { .. } if is_member => SymbolKind::AssociatedType,
        ItemData::Alias { .. } => SymbolKind::TypeAlias,
        ItemData::Macro | ItemData::MacroRules { .. } => SymbolKind::Macro,
        ItemData::Module { .. }
        | ItemData::Block
        | ItemData::Use(_)
        | ItemData::ExternCrate { .. }
        | ItemData::MacroCall { .. } => SymbolKind::Module,
    }
}
