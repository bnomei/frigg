//! What is said about a file: SCIP symbols, where they are, and what they are.
//!
//! Symbols look like `frigg cargo <package> . <target>/module/Type#method().`. They leave the
//! version of the package out, because a new version is no reason to write every file again.

use rustc_hash::FxHashMap;

use crate::ast::{Ast, Item, ItemData, List, Name, SelfKind, Span, Type, TypeId};
use crate::cfg::Removal;
use crate::project::{CrateId, DefId, Head, ModuleId, Project, Space};
use crate::resolve::FileLinks;
use crate::stable::{Around, Ids};
use crate::types::{NO_VARIANT, Target, View};

/// What the symbols of everything that the repository declares start with.
pub const SYMBOL_PREFIX: &str = "frigg cargo ";

/// Symbols that stand for names whose meaning the code does not settle start with this. See
/// [`open_symbol`].
pub const OPEN_PREFIX: &str = "frigg . . . open/";

/// The symbol of all places in the project where this name could mean something in it, but where it
/// is not certain what.
pub fn open_symbol(name: &str) -> String {
    let mut symbol = OPEN_PREFIX.to_owned();
    write_name(&mut symbol, name.strip_prefix("r#").unwrap_or(name), 0);
    symbol.push('.');
    symbol
}

/// One Rust file. Symbols are numbers in `symbols`.
#[derive(Debug, Default)]
pub struct Document {
    pub path: String,
    pub symbols: Vec<String>,
    /// Sorted by place.
    pub occurrences: Vec<Occurrence>,
    /// Everything that the file declares.
    pub declarations: Vec<Declaration>,
}

/// Lines and columns count from zero, and columns count bytes. The end is not included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Occurrence {
    pub place: Place,
    pub symbol: u32,
    pub is_definition: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Declaration {
    pub symbol: u32,
    pub name: String,
    pub kind: SymbolKind,
    /// The trait that an impl implements, or the item of that trait.
    pub implements: Option<u32>,
    /// The type that an impl is for.
    pub implemented_for: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    Module,
    Struct,
    Enum,
    Variant,
    Field,
    Trait,
    Impl,
    Function,
    /// A function of a trait or impl that takes `self`.
    Method,
    /// A function of a trait or impl that does not.
    AssociatedFunction,
    Constant,
    Static,
    TypeAlias,
    AssociatedType,
    Macro,
    TypeParameter,
    Variable,
}

/// Longer types and names would make symbols that nobody can read. Many symbols can repeat them.
const MAX_TYPE_TEXT: usize = 200;
/// Longer symbols are left out. They come from modules that are nested very deep.
const MAX_SYMBOL: usize = 1000;

fn shortened(text: &str) -> &str {
    &text[..text.floor_char_boundary(MAX_TYPE_TEXT)]
}

/// Appends a name as SCIP writes it. `position` tells symbols with the same name apart.
fn write_name(out: &mut String, name: &str, position: u32) {
    let is_plain =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'+' | b'-');
    if position == 0 && !name.is_empty() && name.bytes().all(is_plain) {
        return out.push_str(name);
    }
    out.push('`');
    out.push_str(&name.replace('`', "``"));
    if position > 0 {
        out.push_str(&format!("[{position}]"));
    }
    out.push('`');
}

impl Project {
    /// What the symbols of everything in a crate start with, such as `bat . bin/bat/`.
    pub(crate) fn crate_descriptor(&self, id: CrateId) -> String {
        let krate = &self.crates[id as usize];
        let package = self.workspace.packages.get(krate.package);
        let package = package.map_or(".", |package| &package.name);
        let mut out = format!("{} . {}/", package.replace(' ', "  "), krate.kind.name());
        if krate.kind != crate::cargo::TargetKind::Lib {
            write_name(&mut out, &krate.name, 0);
            out.push('/');
        }
        out
    }

    /// The own part of the symbol of a definition, without what tells it apart from others.
    pub(crate) fn descriptor(&self, id: DefId) -> String {
        self.numbered_descriptor(id, 0)
    }

    fn numbered_descriptor(&self, id: DefId, position: u32) -> String {
        let item = self.item(id);
        let mut out = String::new();
        let own = shortened(self.names.text(item.name));
        let mut name = |suffix: &str| {
            write_name(&mut out, own, position);
            out.push_str(suffix);
        };
        match &item.data {
            ItemData::Module { .. } => name("/"),
            ItemData::Struct { .. }
            | ItemData::Enum { .. }
            | ItemData::Trait
            | ItemData::Alias { .. } => name("#"),
            ItemData::Function { .. } => {
                write_name(&mut out, own, 0);
                out.push_str(&match position {
                    0 => "().".to_owned(),
                    _ => format!("(+{position})."),
                });
            }
            ItemData::Const(_) | ItemData::Static(_) => name("."),
            ItemData::MacroRules { .. } => name("!"),
            ItemData::Impl {
                implemented, ty, ..
            } => {
                write_name(&mut out, "impl", position);
                out.push('#');
                let ast = self.ast(id);
                let mut part = |write: &dyn Fn(&mut String)| {
                    let mut text = String::new();
                    write(&mut text);
                    out.push('[');
                    write_name(&mut out, shortened(&text), 0);
                    out.push(']');
                };
                part(&|text| self.write_type(text, ast, *ty));
                if let Some(path) = implemented {
                    part(&|text| self.write_path(text, ast, *path));
                }
            }
            // Nothing refers to these, but they need a name of their own.
            ItemData::Block => out.push_str("{}"),
            ItemData::Use(_) | ItemData::ExternCrate { .. } => out.push_str("use"),
            ItemData::MacroCall { .. } => out.push_str("call"),
        }
        out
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
        // The last part says enough: `fmt::Display` and `Display` are the same to a reader.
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

struct Writer<'a> {
    view: &'a View<'a>,
    ids: &'a Ids,
    text: &'a str,
    /// Where lines start.
    lines: Vec<u32>,
    out: Document,
    numbers: FxHashMap<Target, u32>,
    open: FxHashMap<&'a str, u32>,
}

/// Turns the links of a file into symbols. `text` is what was resolved.
pub(crate) fn document(
    view: &View<'_>,
    ids: &Ids,
    path: &str,
    text: &str,
    module: Option<ModuleId>,
    links: &FileLinks,
) -> Document {
    let breaks = text.bytes().enumerate().filter(|(_, byte)| *byte == b'\n');
    let mut writer = Writer {
        view,
        ids,
        text,
        lines: std::iter::once(0)
            .chain(breaks.map(|(at, _)| at as u32 + 1))
            .collect(),
        out: Document {
            path: path.to_owned(),
            ..Document::default()
        },
        numbers: FxHashMap::default(),
        open: FxHashMap::default(),
    };
    writer.add_all(module, links);
    writer.out
}

impl<'a> Writer<'a> {
    fn add_all(&mut self, module: Option<ModuleId>, links: &FileLinks) {
        // The file itself, at its start.
        if let Some(module) = module {
            self.define(Span::NONE, Target::Module(module));
        }
        let mut definitions = links.definitions.iter().peekable();
        for (span, target) in &links.references {
            while let Some((span, target)) = definitions.next_if(|(other, _)| other <= span) {
                self.define(*span, *target);
            }
            let symbol = match target {
                Target::Open => self.open_number(*span),
                target => self.number(*target),
            };
            if let Some(symbol) = symbol {
                self.add(*span, symbol, false);
            }
        }
        for (span, target) in definitions {
            self.define(*span, *target);
        }
    }

    fn position(&self, at: u32) -> (u32, u32) {
        let line = self.lines.partition_point(|start| *start <= at) - 1;
        (line as u32, at - self.lines[line])
    }

    fn add(&mut self, span: Span, symbol: u32, is_definition: bool) {
        let (start_line, start_column) = self.position(span.start);
        let (end_line, end_column) = self.position(span.end);
        self.out.occurrences.push(Occurrence {
            place: Place {
                start_line,
                start_column,
                end_line,
                end_column,
            },
            symbol,
            is_definition,
        });
    }

    fn define(&mut self, span: Span, target: Target) {
        let Some(symbol) = self.number(target) else {
            return;
        };
        self.add(span, symbol, true);
        let Some((name, kind)) = self.describe(span, target) else {
            return;
        };
        let (implements, implemented_for) = match target {
            Target::Def(def) if !self.view.unrecorded().is_spent => {
                (self.implemented(def), self.own_type(def))
            }
            _ => (None, None),
        };
        let implements = implements.and_then(|def| self.number(Target::Def(def)));
        let implemented_for = implemented_for.and_then(|def| self.number(Target::Def(def)));
        self.out.declarations.push(Declaration {
            symbol,
            name,
            kind,
            implements,
            implemented_for,
        });
    }

    /// The type of the project that an impl is for.
    fn own_type(&self, id: DefId) -> Option<DefId> {
        match self.view.item(id).data {
            ItemData::Impl { .. } => match self.view.header(id)?.head? {
                Head::Adt(def) | Head::Dyn(def) if !self.view.is_std(def) => Some(def),
                _ => None,
            },
            _ => None,
        }
    }

    /// What of the project a definition implements.
    fn implemented(&self, id: DefId) -> Option<DefId> {
        let view = self.view;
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

    fn describe(&self, span: Span, target: Target) -> Option<(String, SymbolKind)> {
        let view = self.view;
        let written = || {
            let text = self.text.get(span.start as usize..span.end as usize)?;
            Some(text.strip_prefix("r#").unwrap_or(text).to_owned())
        };
        Some(match target {
            Target::Def(def) => {
                let item = view.item(def);
                let name = match item.data {
                    ItemData::Impl {
                        implemented, ty, ..
                    } => {
                        let project = view.unrecorded();
                        let mut name = "impl ".to_owned();
                        if let Some(path) = implemented {
                            project.write_path(&mut name, view.ast(def), path);
                            name.push_str(" for ");
                        }
                        project.write_type(&mut name, view.ast(def), ty);
                        name
                    }
                    _ => view.names.text(item.name).to_owned(),
                };
                (name, kind(view, def, item))
            }
            Target::Module(module) => {
                let name = match view.module_name(module) {
                    "" => &view.crate_at(module).name,
                    name => name,
                };
                (name.to_owned(), SymbolKind::Module)
            }
            Target::Variant(..) => (written()?, SymbolKind::Variant),
            Target::Field(..) => (written()?, SymbolKind::Field),
            Target::Parameter(..) => (written()?, SymbolKind::TypeParameter),
            Target::Local(_) => (written()?, SymbolKind::Variable),
            Target::Outside | Target::Open => return None,
        })
    }

    fn open_number(&mut self, span: Span) -> Option<u32> {
        let name = self.text.get(span.start as usize..span.end as usize)?;
        let symbols = &mut self.out.symbols;
        Some(*self.open.entry(name).or_insert_with(|| {
            symbols.push(open_symbol(name));
            symbols.len() as u32 - 1
        }))
    }

    /// The number of a symbol. Fields of tuples have no name and get none.
    fn number(&mut self, target: Target) -> Option<u32> {
        if let Some(number) = self.numbers.get(&target) {
            return Some(*number);
        }
        let symbol = self.symbol(target)?;
        if symbol.len() > MAX_SYMBOL {
            return None;
        }
        self.out.symbols.push(symbol);
        let number = self.out.symbols.len() as u32 - 1;
        self.numbers.insert(target, number);
        Some(number)
    }

    fn symbol(&self, target: Target) -> Option<String> {
        let view = self.view;
        Some(match target {
            Target::Def(def) => self.def_symbol(def),
            Target::Module(module) => self.module_symbol(module),
            Target::Variant(def, number) => {
                let mut symbol = self.def_symbol(def);
                self.write_variant(&mut symbol, def, number)?;
                symbol
            }
            Target::Field(def, variant, number) => {
                let mut symbol = self.def_symbol(def);
                if variant != NO_VARIANT {
                    self.write_variant(&mut symbol, def, variant)?;
                }
                let fields = view.fields(def, variant)?;
                if fields.get(usize::from(number))?.span.is_none() {
                    return None;
                }
                self.write_member(&mut symbol, number, fields, |field| {
                    (field.name, field.removal)
                })?;
                symbol.push('.');
                symbol
            }
            Target::Parameter(def, number) => {
                let mut symbol = self.def_symbol(def);
                let parameter = view.item(def).generics.parameters.get(number as usize)?;
                symbol.push('[');
                write_name(&mut symbol, view.names.text(parameter.name), 0);
                symbol.push(']');
                symbol
            }
            Target::Local(number) => format!("local {number}"),
            Target::Outside | Target::Open => return None,
        })
    }

    fn write_variant(&self, out: &mut String, def: DefId, number: u16) -> Option<()> {
        let ItemData::Enum { variants, .. } = &self.view.item(def).data else {
            return None;
        };
        self.write_member(out, number, variants, |variant| {
            (variant.name, variant.removal)
        })?;
        out.push('#');
        Some(())
    }

    /// Writes the name of a field or variant. Of several with one name, `cfg` keeps only one, which
    /// has the plain name.
    fn write_member<T>(
        &self,
        out: &mut String,
        number: u16,
        all: &[T],
        read: impl Fn(&T) -> (Name, Removal),
    ) -> Option<()> {
        let number = usize::from(number);
        let (name, removal) = read(all.get(number)?);
        let text = self.view.names.text(name);
        if text.len() > MAX_TYPE_TEXT {
            return None;
        }
        let mut position = 0;
        if !removal.is_kept() {
            if !self.view.spend(all.len() / 16) {
                return None;
            }
            let is_same = |member: &&T, is_kept: bool| {
                let (other, removal) = read(member);
                other == name && removal.is_kept() == is_kept
            };
            let removed = all[..number].iter().filter(|member| is_same(member, false));
            position =
                removed.count() + usize::from(all.iter().any(|member| is_same(&member, true)));
        }
        write_name(out, text, position as u32);
        Some(())
    }

    fn def_symbol(&self, id: DefId) -> String {
        let project = self.view.unrecorded();
        let mut symbol = match project.around(id) {
            Around::Def(around) => self.def_symbol(around),
            Around::Module(module) => self.module_symbol(module),
        };
        // A block is not worth mentioning.
        if symbol.len() <= MAX_SYMBOL && !matches!(project.item(id).data, ItemData::Block) {
            symbol.push_str(&project.numbered_descriptor(id, self.ids.position(id)));
        }
        symbol
    }

    fn module_symbol(&self, id: ModuleId) -> String {
        let project = self.view.unrecorded();
        let module = project.module(id);
        match module.def {
            Some(def) => self.def_symbol(def),
            None => {
                let mut symbol = SYMBOL_PREFIX.to_owned();
                symbol.push_str(&project.crate_descriptor(module.krate));
                let position = self.ids.crate_position(module.krate);
                if position > 0 {
                    symbol.push_str(&format!("`[{position}]`/"));
                }
                symbol
            }
        }
    }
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
            SelfKind::None => SymbolKind::AssociatedFunction,
            _ => SymbolKind::Method,
        },
        ItemData::Const(_) => SymbolKind::Constant,
        ItemData::Static(_) => SymbolKind::Static,
        ItemData::Alias { .. } if is_member => SymbolKind::AssociatedType,
        ItemData::Alias { .. } => SymbolKind::TypeAlias,
        ItemData::MacroRules { .. } => SymbolKind::Macro,
        ItemData::Module { .. }
        | ItemData::Block
        | ItemData::Use(_)
        | ItemData::ExternCrate { .. }
        | ItemData::MacroCall { .. } => SymbolKind::Module,
    }
}
