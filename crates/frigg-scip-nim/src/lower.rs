//! Extracts unresolved Nim declarations and module search paths into [`Facts`].

use std::path::{Component, Path};

use frigg_scip::{Budget, Name};
use frigg_syntax::{Node, Tree};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{
    At, Body, Branch, Choice, Export, Facts, Field, Generic, Ident, Import, Include, Item, Keyword,
    Parameter, Pointer, Routine, RoutineKind, TupleField, TypeCode, ValueCode, What, name_of,
};
use crate::library::PLACE;
use crate::syntax::{Kind, NodeExt, normalized, parse};

/// Recognized pragmas. Treat `async` and unlisted names as potential pragma macros.
pub(crate) const PRAGMAS: &[&str] = &[
    "acyclic",
    "align",
    "alloca",
    "asmnostackframe",
    "assertions",
    "async",
    "base",
    "bitsize",
    "borrow",
    "boundchecks",
    "bycopy",
    "byref",
    "callconv",
    "cast",
    "cdecl",
    "checks",
    "closure",
    "codegendecl",
    "compile",
    "compiletime",
    "completestruct",
    "computedgoto",
    "constructor",
    "cppnonpod",
    "cursor",
    "deadcodeelim",
    "define",
    "deprecated",
    "dirty",
    "discardable",
    "dynlib",
    "effects",
    "effectsof",
    "emit",
    "error",
    "experimental",
    "explain",
    "exportc",
    "exportcpp",
    "exportnims",
    "extern",
    "fastcall",
    "fatal",
    "final",
    "forbids",
    "gcsafe",
    "gensym",
    "global",
    "guard",
    "header",
    "hint",
    "hints",
    "implicitstatic",
    "importc",
    "importcpp",
    "importjs",
    "importobjc",
    "incompletestruct",
    "inheritable",
    "inject",
    "inline",
    "intdefine",
    "link",
    "linearscanend",
    "localpassc",
    "localpassl",
    "locks",
    "magic",
    "nimcall",
    "noalias",
    "nochecks",
    "noconv",
    "nodecl",
    "nodestroy",
    "noinit",
    "noinline",
    "noreturn",
    "nosideeffect",
    "nosinks",
    "optimization",
    "overflowchecks",
    "overloadableenums",
    "packed",
    "passc",
    "passl",
    "pop",
    "pragma",
    "procvar",
    "profiler",
    "pure",
    "push",
    "raises",
    "register",
    "requiresinit",
    "rtl",
    "safecall",
    "shallow",
    "shadow",
    "sideeffect",
    "size",
    "stacktrace",
    "stdcall",
    "strdefine",
    "syscall",
    "tags",
    "thiscall",
    "thread",
    "threadvar",
    "union",
    "unroll",
    "used",
    "varargs",
    "virtual",
    "volatile",
    "warning",
    "warningaserror",
    "warnings",
];

/// Byte limit for source fragments retained for type inference.
pub(crate) const MAX_CODE: usize = 1_000;

pub(crate) struct Lower<'a> {
    pub text: &'a str,
    pub budget: &'a Budget,
    whens: u32,
    branches: Vec<Branch>,
    /// Implicit parameter types from `using`, with source lengths for copy budgeting.
    using: FxHashMap<Name, (TypeCode, usize)>,
    /// Nesting exceeded the limit, so the declaration set may be incomplete.
    is_cut: bool,
    /// Inside a trailing block supplied to a call.
    is_block: bool,
}

/// Detects an unparenthesized union after a type modifier.
fn is_open_choice(node: Node<'_>, text: &str) -> bool {
    let mut inner = node.parts().next();
    while let Some(node) = inner.filter(|node| node.k() == Kind::TypeExpression) {
        inner = node.parts().next();
    }
    let sign = inner
        .filter(|inner| inner.k() == Kind::Infix)
        .and_then(|inner| inner.field("operator"));
    sign.is_some_and(|sign| matches!(sign.text(text), "|" | "or"))
}

/// Exclude declarations, labels, selectors and components of quoted names.
pub(crate) fn is_value_name(name: Node<'_>) -> bool {
    let around = name.parent().map(NodeExt::k);
    match name.field_name() {
        Some("function" | "operator" | "name") => false,
        Some("left") => !matches!(around, Some(Kind::Equal | Kind::Colon)),
        Some("right") => around != Some(Kind::Dot),
        _ => !matches!(
            around,
            Some(Kind::TypeExpression | Kind::Quoted | Kind::Exported)
        ),
    }
}

pub(crate) fn declare(path: &str, text: &str, budget: &Budget) -> Option<Facts> {
    if path.ends_with(".cfg") {
        return Some(Facts {
            paths: configured_paths(text),
            ..Facts::default()
        });
    }
    declare_tree(path, text, &parse(text)?, budget)
}

pub(crate) fn declare_tree(path: &str, text: &str, tree: &Tree, budget: &Budget) -> Option<Facts> {
    let mut lower = Lower::new(text, budget);
    let mut facts = Facts::default();
    lower.block(tree.root_node(), &mut facts);
    if !path.starts_with(PLACE) {
        facts.locals = lower.locals(tree.root_node(), &facts.items);
    }
    if path.ends_with(".nims") || path.ends_with(".nimble") {
        facts.paths = configured_paths(text);
        // Model `system`'s `defined(nimconfig)` include without introducing a module alias.
        facts.imports.push(Import {
            path: "std/system/nimscript".into(),
            name: name_of(""),
            choice: Choice::All,
            with_private: false,
            is_maybe: false,
        });
    }
    // A nesting cutoff can hide declarations, so partial facts cannot rule out a name.
    (!lower.is_cut).then_some(facts)
}

/// Read `path` and Nimble `srcDir` relative to the configuration directory (`$projectDir`).
fn configured_paths(text: &str) -> Vec<Box<str>> {
    let mut found = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        let rest = line.strip_prefix("--").unwrap_or(line);
        let setting = rest
            .strip_prefix("switch(\"")
            .or_else(|| rest.strip_prefix("switch \""));
        let setting = setting.unwrap_or(rest);
        let Some(value) = ["path", "srcDir"]
            .iter()
            .find_map(|name| setting.strip_prefix(name))
        else {
            continue;
        };
        let value = value.trim_start_matches(['"', ',', ' ', ':', '=', '+']);
        let value = value.split(['"', ')', '#']).next().unwrap_or("").trim();
        let places = [
            "$projectDir",
            "$projectdir",
            "$projectPath",
            "$projectpath",
            "$config",
        ];
        let inside = places.iter().find_map(|place| value.strip_prefix(place));
        let value = inside.map_or(value, |value| value.trim_start_matches('/'));
        if !value.contains('$') && !value.starts_with(['/', '~']) {
            found.push(value.into());
        }
    }
    found
}

/// Reject paths that escape the repository root.
pub(crate) fn join(directory: &str, path: &str) -> Option<String> {
    let mut parts = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    for part in Path::new(path).components() {
        match part {
            Component::Normal(part) => parts.push(part.to_str()?),
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.join("/"))
}

fn name_code(name: &str) -> TypeCode {
    TypeCode::Name(Name::of(name))
}

fn literal_type(node: Node<'_>, text: &str) -> Option<TypeCode> {
    let (name, _) = literal(node, text)?;
    Some(name_code(name))
}

fn is_typeof(call: Node<'_>, text: &str) -> bool {
    let function = call
        .field("function")
        .map_or("", |function| function.text(text));
    let list = call
        .part(Kind::Arguments)
        .map_or("", |list| list.text(text));
    matches!(function, "type" | "typeof") && list.starts_with('(')
}

pub(crate) fn number(written: &str) -> Option<i64> {
    let digits = written.replace('_', "").to_ascii_lowercase();
    let (sign, digits) = match digits.strip_prefix('-') {
        Some(digits) => (-1, digits),
        None => (1, digits.as_str()),
    };
    let value = match digits.get(..2) {
        Some("0x") => i64::from_str_radix(&digits[2..], 16),
        Some("0o") => i64::from_str_radix(&digits[2..], 8),
        Some("0b") => i64::from_str_radix(&digits[2..], 2),
        _ => digits.parse(),
    };
    Some(sign * value.ok()?)
}

/// Literal type and whether the source explicitly specifies it.
pub(crate) fn literal(node: Node<'_>, text: &str) -> Option<(&'static str, bool)> {
    let number = |default: &'static str| {
        let written = node.text(text).to_ascii_lowercase();
        // `1u8` is the same as `1'u8`. The digits of `0xf8` can look like a suffix.
        let marks: &[char] = match written.contains("0x") {
            true => &['i', 'u'],
            false => &['i', 'u', 'f', 'd'],
        };
        let suffix = match written.split_once('\'') {
            Some((_, suffix)) => suffix,
            None => written.find(marks).map_or("", |start| &written[start..]),
        };
        let is_large = |number: i64| i32::try_from(number).is_err();
        let name = match suffix {
            "" if default == "int" && number(&written).is_some_and(is_large) => "int64",
            "" => return Some((default, false)),
            "i8" => "int8",
            "i16" => "int16",
            "i32" => "int32",
            "i64" => "int64",
            "u" => "uint",
            "u8" => "uint8",
            "u16" => "uint16",
            "u32" => "uint32",
            "u64" => "uint64",
            "f" | "f32" => "float32",
            "d" | "f64" => "float64",
            // A user-defined literal suffix delegates parsing to a routine.
            _ => return None,
        };
        Some((name, true))
    };
    Some(match node.k() {
        Kind::Integer => number("int")?,
        Kind::Float => number("float")?,
        Kind::String | Kind::RawString | Kind::LongString => ("string", true),
        Kind::Char => ("char", true),
        Kind::Identifier if matches!(node.text(text), "true" | "false") => ("bool", true),
        _ => return None,
    })
}

impl<'a> Lower<'a> {
    pub(crate) fn new(text: &'a str, budget: &'a Budget) -> Self {
        Self {
            text,
            budget,
            whens: 0,
            branches: Vec::new(),
            using: FxHashMap::default(),
            is_cut: false,
            is_block: false,
        }
    }

    fn block(&mut self, node: Node<'_>, facts: &mut Facts) {
        let budget = self.budget;
        for child in node.parts() {
            if !budget.spend(1) {
                return;
            }
            let inside = |lower: &mut Self, node: Node<'_>, facts: &mut Facts| {
                let done = budget.deeper(|| lower.block(node, facts));
                lower.is_cut |= done.is_none();
            };
            match child.k() {
                Kind::Import => self.imports(child, &mut facts.imports),
                Kind::ImportFrom => self.import_from(child, &mut facts.imports),
                Kind::Include => {
                    for path in child.parts().flat_map(list) {
                        self.paths(path, "", &mut |path, _, _| {
                            if self.copy(self.branches.len()) {
                                facts.includes.push(Include {
                                    path: path.into(),
                                    branches: self.branches.clone(),
                                });
                            }
                        });
                    }
                }
                Kind::Export => self.exports(child, &mut facts.exports),
                Kind::Using => self.using(child),
                Kind::When => {
                    let when = self.whens;
                    self.whens += 1;
                    let count = count_of_all(child);
                    for (alternative, part) in (0..).zip(alternatives(child)) {
                        self.branches.push(Branch {
                            when,
                            alternative,
                            count,
                        });
                        inside(self, part, facts);
                        self.branches.pop();
                    }
                }
                // An exported declaration in a template argument belongs to the module.
                Kind::Call => {
                    let arguments = child.part(Kind::Arguments);
                    let blocks = arguments.into_iter().flat_map(NodeExt::parts);
                    let first = facts.items.len();
                    let is_inner = std::mem::replace(&mut self.is_block, true);
                    for block in blocks.filter(|part| part.k() == Kind::Statements) {
                        inside(self, block, facts);
                    }
                    self.is_block = is_inner;
                    if !is_inner {
                        let mut own = facts.items.split_off(first);
                        own.retain(|item| item.is_exported);
                        facts.items.append(&mut own);
                    }
                }
                _ => self.items(child, &mut facts.items),
            }
        }
    }

    fn locals(&self, root: Node<'_>, items: &[Item]) -> Vec<(Name, Option<u32>)> {
        let all = root.descendants();
        if !self.budget.spend(all.len() / 4 + items.len()) {
            return Vec::new();
        }
        let items = items.iter().map(|item| item.name.at.start);
        let items = items.collect::<FxHashSet<_>>();
        let mut found = FxHashSet::default();
        // Fields and enum values are members, not local bindings.
        let mut types_end = 0;
        for node in all {
            if node.k() == Kind::Infix {
                self.given_names(node, &mut found);
                continue;
            }
            let is_routine = match node.k() {
                Kind::TypeSection => {
                    types_end = node.byte_range().end;
                    continue;
                }
                Kind::Symbol if node.byte_range().start < types_end => continue,
                Kind::Symbol | Kind::TypeSymbol => false,
                kind if routine_kind(kind).is_some() => true,
                _ => continue,
            };
            let name = node.field("name").filter(|name| name.is_name());
            if let Some(name) = name
                && !items.contains(&(name.name_range().start as u32))
                && self.budget.spend(8 + name.byte_range().len() / 16)
            {
                let limit = is_routine.then(|| self.max_arguments(node));
                found.insert((name_of(name.text(self.text)), limit));
            }
        }
        let mut found = found.into_iter().collect::<Vec<_>>();
        found.sort_unstable();
        found
    }

    /// Local overloads can compete at template instantiation, but not if the
    /// call has more arguments than the routine can take.
    fn max_arguments(&self, routine: Node<'_>) -> u32 {
        if self.has_pragma(routine, "varargs") {
            return u32::MAX;
        }
        let Some(list) = routine.field("parameters") else {
            return 0;
        };
        if list.has_error() || !self.budget.spend(list.descendants().len()) {
            return u32::MAX;
        }
        let mut limit = 0;
        for part in list.parts().filter(|part| part.k() == Kind::Parameter) {
            // An omitted type may come from a `using` declaration.
            let Some(ty) = part.field("type").or_else(|| part.field("value")) else {
                return u32::MAX;
            };
            if ty
                .descendants()
                .filter(|ty| ty.is_name())
                .any(|ty| *normalized(ty.text(self.text)) == *"varargs")
            {
                return u32::MAX;
            }
            let Some(names) = part.part(Kind::Symbols) else {
                return u32::MAX;
            };
            limit += names.parts().count() as u32;
        }
        limit
    }

    /// Collect arrow parameters and `except Type as name` bindings. Returns true for arrows.
    pub(crate) fn given_names(
        &self,
        node: Node<'_>,
        found: &mut FxHashSet<(Name, Option<u32>)>,
    ) -> bool {
        let sign = node.field("operator").map(|sign| sign.text(self.text));
        let is_arrow = sign == Some("=>");
        let side = match sign {
            Some("=>") => node.field("left"),
            Some("as") => node.field("right"),
            _ => return false,
        };
        let all = side.into_iter().flat_map(|side| {
            let parts = side.parts().map(|part| part.field("left").unwrap_or(part));
            std::iter::once(side).chain(parts)
        });
        for name in all.filter(|name| name.is_name()) {
            if !self.budget.spend(8 + name.byte_range().len() / 16) {
                break;
            }
            found.insert((name_of(name.text(self.text)), None));
        }
        is_arrow
    }

    /// Charge for each copy of lowered data, which can exceed its source length.
    fn copy(&self, length: usize) -> bool {
        self.budget.spend(32 * length)
    }

    pub(crate) fn items(&mut self, node: Node<'_>, items: &mut Vec<Item>) {
        match node.k() {
            Kind::TypeSection => {
                let declarations = node.parts();
                for declaration in declarations.filter(|part| part.k() == Kind::TypeDeclaration) {
                    items.extend(self.type_declaration(declaration));
                }
            }
            Kind::Let => self.variables(node, Keyword::Let, items),
            Kind::Var => self.variables(node, Keyword::Var, items),
            Kind::Const => self.variables(node, Keyword::Const, items),
            kind => {
                if let Some(kind) = routine_kind(kind) {
                    items.extend(self.routine(node, kind));
                }
            }
        }
    }

    pub(crate) fn ident(&self, node: Node<'_>) -> Option<Ident> {
        let name = match node.k() {
            Kind::Exported => node.parts().next()?,
            _ => node,
        };
        if !name.is_name() {
            return None;
        }
        let range = name.name_range();
        Some(Ident {
            text: self.text.get(range.clone())?.into(),
            at: At {
                start: range.start as u32,
                end: range.end as u32,
            },
        })
    }

    pub(crate) fn has_pragma(&self, node: Node<'_>, name: &str) -> bool {
        let mut lists = node.children().filter(|child| child.k() == Kind::Pragmas);
        lists.any(|list| has_pragma(list, name, self.text))
    }

    fn item(&self, name: Node<'_>, generics: Vec<Generic>, what: What) -> Option<Item> {
        if !self.copy(self.branches.len()) {
            return None;
        }
        Some(Item {
            name: self.ident(name)?,
            is_exported: name.k() == Kind::Exported,
            branches: self.branches.clone(),
            generics,
            what,
        })
    }

    fn type_declaration(&mut self, node: Node<'_>) -> Option<Item> {
        let head = node.part(Kind::TypeSymbol)?;
        let generics = head.part(Kind::Generics);
        let generics = generics.map_or(Vec::new(), |list| self.generics(list));
        let body = node.parts().find(|part| part.k() != Kind::TypeSymbol);
        let body = match body {
            Some(body) => self.body(body, self.has_pragma(head, "pure")),
            None if self.has_pragma(head, "magic") => Body::Magic,
            None => Body::Unknown,
        };
        self.item(head.field("name")?, generics, What::Type(body))
    }

    fn body(&mut self, node: Node<'_>, is_pure: bool) -> Body {
        match node.k() {
            Kind::TypeExpression => match node.parts().next() {
                Some(inner) if inner.k() != Kind::TypeExpression => self.body(inner, is_pure),
                _ => Body::Unknown,
            },
            Kind::RefType | Kind::PointerType => {
                let inner = node.parts().next();
                let object =
                    inner.filter(|inner| matches!(inner.k(), Kind::Object | Kind::ObjectType));
                match object.map(|object| self.body(object, false)) {
                    Some(Body::Object { parent, fields, .. }) => Body::Object {
                        parent,
                        fields,
                        pointer: match node.k() {
                            Kind::RefType => Pointer::Ref,
                            _ => Pointer::Ptr,
                        },
                    },
                    _ => Body::Alias(self.type_code(node)),
                }
            }
            Kind::Object | Kind::ObjectType => {
                let parent = node.field("inherits").map(|parent| self.type_code(parent));
                let mut fields = Vec::new();
                self.fields(node, false, &mut fields);
                Body::Object {
                    parent,
                    fields,
                    pointer: Pointer::None,
                }
            }
            Kind::Enum => {
                let fields = node.parts().filter(|part| part.k() == Kind::EnumField);
                let names = fields.filter_map(|field| field.part(Kind::Symbol)?.field("name"));
                Body::Enum {
                    values: names.filter_map(|name| self.ident(name)).collect(),
                    is_pure,
                }
            }
            Kind::Distinct => {
                let inner = node.parts().next();
                Body::Distinct(inner.map_or(TypeCode::Unknown, |inner| self.type_code(inner)))
            }
            Kind::Concept => Body::Concept,
            _ => Body::Alias(self.type_code(node)),
        }
    }

    fn fields(&mut self, node: Node<'_>, is_maybe: bool, out: &mut Vec<Field>) {
        let budget = self.budget;
        for part in node.parts() {
            if !budget.spend(1) {
                return;
            }
            match part.k() {
                Kind::Field | Kind::Discriminator => {
                    let written = part.field("type");
                    let ty = written.map(|ty| self.type_code(ty));
                    let ty = ty.unwrap_or(TypeCode::Unknown);
                    let names = part.part(Kind::Symbols);
                    let symbols = names.into_iter().flat_map(NodeExt::parts);
                    let names = symbols.filter_map(|symbol| symbol.field("name"));
                    for (position, name) in names.enumerate() {
                        if position > 0 && !self.copy(length(written)) {
                            return;
                        }
                        out.extend(self.ident(name).map(|ident| Field {
                            name: ident,
                            is_exported: name.k() == Kind::Exported,
                            is_maybe,
                            ty: ty.clone(),
                        }));
                    }
                }
                Kind::Fields
                | Kind::Variant
                | Kind::Conditional
                | Kind::OfBranch
                | Kind::ElifBranch
                | Kind::ElseBranch => {
                    let is_maybe = is_maybe || part.k() == Kind::Conditional;
                    let done = budget.deeper(|| self.fields(part, is_maybe, out));
                    self.is_cut |= done.is_none();
                }
                _ => {}
            }
        }
    }

    fn generics(&mut self, list: Node<'_>) -> Vec<Generic> {
        let mut out = Vec::new();
        for part in list.parts().filter(|part| part.k() == Kind::Parameter) {
            let written = part.field("type");
            let constraint = written.map(|ty| self.type_code(ty));
            let names = part.part(Kind::Symbols);
            for (position, symbol) in names.into_iter().flat_map(NodeExt::parts).enumerate() {
                if position > 0 && !self.copy(length(written)) {
                    return out;
                }
                let name = symbol.field("name").and_then(|name| self.ident(name));
                out.extend(name.map(|name| Generic {
                    name,
                    constraint: constraint.clone(),
                }));
            }
        }
        out
    }

    fn using(&mut self, node: Node<'_>) {
        for part in node.descendants().filter(|part| part.k() == Kind::Variable) {
            let written = part.field("type");
            let ty = written.map(|ty| self.type_code(ty));
            let names = part
                .part(Kind::Symbols)
                .into_iter()
                .flat_map(NodeExt::parts);
            for name in names.filter_map(|symbol| symbol.field("name")) {
                if let (Some(name), Some(ty)) = (self.ident(name), &ty)
                    && self.copy(length(written))
                {
                    self.using
                        .insert(name.name(), (ty.clone(), length(written)));
                }
            }
        }
    }

    pub(crate) fn parameters(&mut self, list: Node<'_>) -> Vec<Parameter> {
        let mut out = Vec::new();
        for part in list.parts().filter(|part| part.k() == Kind::Parameter) {
            if !self.budget.spend(1) {
                break;
            }
            let written = part.field("type");
            let ty = written.map(|ty| self.type_code(ty));
            let default = part
                .field("value")
                .map(|value| literal_type(value, self.text).unwrap_or(TypeCode::Unknown));
            let names = part.part(Kind::Symbols);
            // Unlike `a: int, b = value`, `a, b = value` exposes neither name to the default.
            let is_single = names.is_some_and(|names| names.parts().nth(1).is_none());
            let code = part.field("value").filter(|value| {
                is_single
                    && ty.is_none()
                    && default == Some(TypeCode::Unknown)
                    && value.byte_range().len() <= MAX_CODE
            });
            for (position, symbol) in names.into_iter().flat_map(NodeExt::parts).enumerate() {
                let Some(name) = symbol.field("name").and_then(|name| self.ident(name)) else {
                    continue;
                };
                let used = self.using.get(&name.name());
                let used = used.filter(|_| ty.is_none() && default.is_none());
                let copied = match (used, position) {
                    (Some((_, length)), _) => *length,
                    (None, 0) => 0,
                    _ => length(written),
                };
                if !self.copy(copied) {
                    return out;
                }
                let ty = ty.clone().or_else(|| used.map(|(ty, _)| ty.clone()));
                out.push(Parameter {
                    name,
                    ty,
                    default: default.clone(),
                    code: code.map(|value| value.text(self.text).into()),
                });
            }
        }
        out
    }

    pub(crate) fn routine(&mut self, node: Node<'_>, kind: RoutineKind) -> Option<Item> {
        let name = node.field("name")?;
        let generics = node.field("generic_parameters");
        let generics = generics.map_or(Vec::new(), |list| self.generics(list));
        let parameters = node.field("parameters");
        let parameters = parameters.map_or(Vec::new(), |list| self.parameters(list));
        let result = node.field("return_type").map(|ty| self.type_code(ty));
        let body = node.field("body");
        let mut routine = Routine {
            kind,
            parameters,
            macros: self.macros(node),
            result,
            has_body: body.is_some(),
            injects: Vec::new(),
            declares: Vec::new(),
            hides: Vec::new(),
            blind: Vec::new(),
            is_vast: false,
            uses: Vec::new(),
            code: None,
        };
        if let Some(body) = body {
            if kind == RoutineKind::Template {
                self.injected(node, body, &mut routine);
            }
            let is_unknown = match &routine.result {
                None => kind == RoutineKind::Template,
                Some(TypeCode::Name(name)) => ["auto", "untyped", "typed"]
                    .iter()
                    .any(|word| *name == Name::of(word)),
                Some(_) => false,
            };
            let is_short = body.parts().nth(1).is_none() && node.byte_range().len() <= MAX_CODE;
            if is_unknown && is_short && kind != RoutineKind::Macro {
                routine.code = Some(node.text(self.text).into());
            }
        }
        self.item(name, generics, What::Routine(routine.into()))
    }

    pub(crate) fn macros(&self, node: Node<'_>) -> Vec<Name> {
        let lists = node.children().filter(|child| child.k() == Kind::Pragmas);
        let names = lists
            .flat_map(NodeExt::parts)
            .filter_map(|pragma| match pragma.k() {
                Kind::Colon => pragma.field("left"),
                Kind::Call => pragma.field("function"),
                _ => Some(pragma),
            });
        let names = names
            .filter(|name| name.is_name())
            .map(|name| normalized(name.text(self.text)));
        let names = names.filter(|name| !PRAGMAS.contains(&&**name) || **name == *"async");
        names.map(|name| Name::of(&name)).collect()
    }

    fn value_code(&self, value: Node<'_>) -> Option<ValueCode> {
        if value.byte_range().len() <= MAX_CODE {
            return Some(ValueCode::Expression(value.text(self.text).into()));
        }
        // Keep just the name for object syntax. Dropping ordinary arguments
        // and replaying `f()` could select an unrelated factory overload.
        if value.k() != Kind::Call || value.has_error() {
            return None;
        }
        let head = value.field("function")?;
        let args = value.part(Kind::Arguments)?;
        if !head.is_name()
            || head.byte_range().len() > MAX_CODE
            || !args.text(self.text).starts_with('(')
        {
            return None;
        }
        let mut fields = args.parts().peekable();
        fields.peek()?;
        let is_field = |field: Node<'_>| {
            self.budget.spend(1)
                && field.k() == Kind::Colon
                && field.field("left").is_some_and(NodeExt::is_name)
        };
        fields
            .all(is_field)
            .then(|| ValueCode::Constructor(name_of(head.text(self.text))))
    }

    fn variables(&mut self, section: Node<'_>, keyword: Keyword, items: &mut Vec<Item>) {
        for node in section.parts().filter(|part| part.k() == Kind::Variable) {
            let value = node.field("value");
            let written = node.field("type");
            let ty = written.map(|ty| self.type_code(ty));
            let ty = ty.or_else(|| match self.number_type(value?) {
                // Numeric constants retain literal overload matching.
                TypeCode::Number(number) if keyword == Keyword::Const => {
                    Some(TypeCode::Number(number))
                }
                _ => literal_type(value?, self.text),
            });
            let code = value
                .filter(|_| ty.is_none())
                .and_then(|value| self.value_code(value));
            if let Some(names) = node.part(Kind::Symbols) {
                // Each binding duplicates the type or initializer in project facts.
                let code_length = match &code {
                    Some(ValueCode::Expression(code)) => 2 * code.len(),
                    _ => 0,
                };
                let mut copied = 0;
                self.variable_names(names, &mut Vec::new(), &mut |lower, name, path| {
                    if !lower.copy(copied) {
                        return;
                    }
                    copied = length(written) + code_length;
                    items.extend(lower.item(
                        name,
                        Vec::new(),
                        What::Variable {
                            keyword,
                            ty: ty.clone(),
                            code: code.clone(),
                            path: path.to_vec(),
                        },
                    ));
                });
            }
        }
    }

    /// Pair destructured names with their tuple index paths.
    pub(crate) fn variable_names<'t>(
        &mut self,
        names: Node<'t>,
        path: &mut Vec<u32>,
        found: &mut dyn FnMut(&mut Self, Node<'t>, &[u32]),
    ) {
        let budget = self.budget;
        let is_pattern = names.k() == Kind::TuplePattern;
        for (position, part) in (0..).zip(names.parts()) {
            if !budget.spend(path.len() + 1) {
                return;
            }
            if is_pattern {
                path.push(position);
            }
            match part.k() {
                Kind::Symbol => {
                    if let Some(name) = part.field("name") {
                        found(self, name, path);
                    }
                }
                Kind::TuplePattern => {
                    let done = budget.deeper(|| self.variable_names(part, path, found));
                    self.is_cut |= done.is_none();
                }
                _ => {}
            }
            if is_pattern {
                path.pop();
            }
        }
    }

    pub(crate) fn type_code(&mut self, node: Node<'_>) -> TypeCode {
        let budget = self.budget;
        let code = budget.deeper(|| self.read_type(node));
        code.unwrap_or(TypeCode::Unknown)
    }

    fn read_type(&mut self, node: Node<'_>) -> TypeCode {
        let text = self.text;
        let boxed = |lower: &mut Self| {
            let inner = node.parts().next();
            Box::new(inner.map_or(TypeCode::Unknown, |inner| lower.type_code(inner)))
        };
        match node.k() {
            Kind::Identifier | Kind::Quoted => TypeCode::Name(name_of(node.text(text))),
            Kind::TypeExpression | Kind::Parenthesized => *boxed(self),
            Kind::RefType if node.parts().next().is_none() => name_code("ref"),
            Kind::PointerType if node.parts().next().is_none() => name_code("ptr"),
            // `ref A|B` means `(ref A)|B`.
            Kind::RefType | Kind::PointerType | Kind::VarType if is_open_choice(node, text) => {
                let mut code = *boxed(self);
                if let TypeCode::Or(types) = &mut code
                    && let Some(first) = types.first_mut()
                {
                    let ty = Box::new(std::mem::replace(first, TypeCode::Unknown));
                    *first = match node.k() {
                        Kind::RefType => TypeCode::Ref(ty),
                        Kind::PointerType => TypeCode::Ptr(ty),
                        _ => TypeCode::Var(ty),
                    };
                }
                code
            }
            Kind::RefType => TypeCode::Ref(boxed(self)),
            Kind::PointerType => TypeCode::Ptr(boxed(self)),
            Kind::VarType => TypeCode::Var(boxed(self)),
            Kind::Dot => match (node.field("left"), node.field("right")) {
                (Some(module), Some(name)) if module.is_name() && name.is_name() => {
                    TypeCode::Qualified {
                        module: name_of(module.text(text)),
                        name: name_of(name.text(text)),
                    }
                }
                _ => TypeCode::Unknown,
            },
            // Distinguish the type of a value from the constraint in `T: type Foo`.
            Kind::Call if is_typeof(node, text) => TypeCode::Unknown,
            Kind::Bracket | Kind::Call => {
                let (base, arguments) = match node.k() {
                    Kind::Bracket => (node.field("left"), node.field("right")),
                    _ => (node.field("function"), node.part(Kind::Arguments)),
                };
                let base = base.map_or(TypeCode::Unknown, |base| self.type_code(base));
                let arguments = arguments.into_iter().flat_map(NodeExt::parts);
                let arguments = arguments
                    .map(|part| self.type_code(part))
                    .collect::<Vec<_>>();
                TypeCode::Apply {
                    base: Box::new(base),
                    arguments,
                }
            }
            Kind::Infix => match node.field("operator").map(|sign| sign.text(text)) {
                Some("|" | "or") => {
                    // Long lists nest on the left side.
                    let mut types = Vec::new();
                    let mut rest = node;
                    loop {
                        types.extend(rest.field("right").map(|ty| self.type_code(ty)));
                        match rest.field("left") {
                            Some(left)
                                if left.k() == Kind::Infix
                                    && left.field("operator").is_some_and(|sign| {
                                        matches!(sign.text(text), "|" | "or")
                                    }) =>
                            {
                                rest = left;
                            }
                            left => {
                                types.extend(left.map(|ty| self.type_code(ty)));
                                break;
                            }
                        }
                    }
                    types.reverse();
                    TypeCode::Or(types)
                }
                Some("and" | "not") => TypeCode::Unknown,
                // The module `sugar` lets `(int, string) -> bool` stand for a `proc`.
                Some("->") => {
                    let left = node.field("left");
                    let parameters = match left {
                        Some(left) if left.k() == Kind::Tuple => {
                            let parts = self.tuple_parts(left).into_iter();
                            parts.map(|part| part.ty).collect()
                        }
                        left => left.map(|left| self.type_code(left)).into_iter().collect(),
                    };
                    let result = node.field("right");
                    TypeCode::Routine {
                        parameters,
                        result: result.map(|result| Box::new(self.type_code(result))),
                        macros: Vec::new(),
                        is_iterator: false,
                    }
                }
                // Only the range's base type is retained.
                Some("..") | Some("..<") => {
                    let ends = [node.field("left"), node.field("right")]
                        .into_iter()
                        .flatten();
                    let mut types = ends.filter_map(|end| literal_type(end, text));
                    types.next().unwrap_or(TypeCode::Value)
                }
                _ => TypeCode::Value,
            },
            Kind::Tuple => TypeCode::Tuple(self.tuple_parts(node)),
            Kind::TupleType => {
                let mut fields = Vec::new();
                self.fields(node, false, &mut fields);
                if node.parts().next().is_none() {
                    return name_code("tuple");
                }
                let fields = fields.into_iter().map(|field| TupleField {
                    name: Some(field.name),
                    ty: field.ty,
                });
                TypeCode::Tuple(fields.collect())
            }
            Kind::ProcType | Kind::IteratorType | Kind::ProcValue | Kind::IteratorValue => {
                let is_iterator = matches!(node.k(), Kind::IteratorType | Kind::IteratorValue);
                let Some(list) = node.field("parameters") else {
                    let is_bare = node.field("return_type").is_none();
                    return match (is_bare, is_iterator) {
                        (true, true) => name_code("iterator"),
                        (true, false) => name_code("proc"),
                        _ => TypeCode::Unknown,
                    };
                };
                let parameters = self.parameters(list).into_iter();
                let parameters = parameters.map(|parameter| {
                    parameter
                        .ty
                        .or(parameter.default)
                        .unwrap_or(TypeCode::Unknown)
                });
                let result = node
                    .field("return_type")
                    .map(|ty| Box::new(self.type_code(ty)));
                TypeCode::Routine {
                    parameters: parameters.collect(),
                    result,
                    macros: self.macros(node),
                    is_iterator,
                }
            }
            // `string{lit}` restricts the accepted values without changing their type.
            Kind::Curly => {
                let ty = node.field("left").map(|ty| self.type_code(ty));
                ty.unwrap_or(TypeCode::Unknown)
            }
            Kind::Object | Kind::ObjectType => name_code("object"),
            Kind::Enum | Kind::EnumType => name_code("enum"),
            Kind::Integer => self.number_type(node),
            Kind::Float | Kind::Char | Kind::String | Kind::RawString | Kind::LongString => {
                TypeCode::Value
            }
            Kind::Prefix => match (node.field("operator"), node.parts().next()) {
                (Some(sign), Some(ty)) if sign.text(text) == "not" => {
                    TypeCode::Not(Box::new(self.type_code(ty)))
                }
                _ => TypeCode::Value,
            },
            _ => TypeCode::Unknown,
        }
    }

    fn number_type(&self, node: Node<'_>) -> TypeCode {
        let number = match literal(node, self.text) {
            Some(("int", false)) => number(node.text(self.text)),
            _ => None,
        };
        number.map_or(TypeCode::Value, TypeCode::Number)
    }

    fn tuple_parts(&mut self, node: Node<'_>) -> Vec<TupleField> {
        let parts = node.parts();
        let parts = parts.map(|part| match part.k() {
            Kind::Colon => TupleField {
                name: part.field("left").and_then(|name| self.ident(name)),
                ty: part
                    .field("right")
                    .map_or(TypeCode::Unknown, |ty| self.type_code(ty)),
            },
            _ => TupleField {
                name: None,
                ty: self.type_code(part),
            },
        });
        parts.collect()
    }

    fn imports(&mut self, node: Node<'_>, imports: &mut Vec<Import>) {
        let except = self.names(node.part(Kind::ExceptClause));
        let choice = match except.is_empty() {
            true => Choice::All,
            false => Choice::Except(except),
        };
        let paths = node.parts().filter(|part| part.k() != Kind::ExceptClause);
        for path in paths.flat_map(list) {
            self.paths(path, "", &mut |path, name, with_private| {
                if !self.copy(size(&choice)) {
                    return;
                }
                imports.push(Import {
                    path: path.into(),
                    name,
                    choice: choice.clone(),
                    with_private,
                    is_maybe: !self.branches.is_empty(),
                });
            });
        }
    }

    fn import_from(&mut self, node: Node<'_>, imports: &mut Vec<Import>) {
        let Some(module) = node.field("module") else {
            return;
        };
        let only = node.parts().filter(|part| part.k() == Kind::List);
        let only = only.flat_map(NodeExt::parts).filter(|name| name.is_name());
        let only = only
            .map(|name| name_of(name.text(self.text)))
            .collect::<Vec<_>>();
        let choice = Choice::Only(only);
        self.paths(module, "", &mut |path, name, with_private| {
            if !self.copy(size(&choice)) {
                return;
            }
            imports.push(Import {
                path: path.into(),
                name,
                choice: choice.clone(),
                with_private,
                is_maybe: !self.branches.is_empty(),
            });
        });
    }

    fn names(&self, clause: Option<Node<'_>>) -> Vec<Name> {
        let names = clause.into_iter().flat_map(NodeExt::parts).flat_map(list);
        let names = names.filter(|name| name.is_name());
        names.map(|name| name_of(name.text(self.text))).collect()
    }

    fn exports(&mut self, node: Node<'_>, exports: &mut Vec<Export>) {
        let except = self.names(node.part(Kind::ExceptClause));
        let parts = node.parts().filter(|part| part.k() != Kind::ExceptClause);
        for part in parts.flat_map(list) {
            let (module, name) = match part.k() {
                Kind::Dot => (part.field("left"), part.field("right")),
                _ => (None, Some(part)),
            };
            if let Some(name) = name.filter(|name| name.is_name())
                && self.copy(except.len())
            {
                exports.push(Export {
                    module: module.map(|module| name_of(module.text(self.text))),
                    name: name_of(name.text(self.text)),
                    except: except.clone(),
                    is_maybe: !self.branches.is_empty(),
                });
            }
        }
    }

    /// Expand grouped imports into paths, local aliases and private visibility flags.
    pub(crate) fn paths(
        &self,
        node: Node<'_>,
        before: &str,
        found: &mut dyn FnMut(&str, Name, bool),
    ) {
        let text = self.text;
        let mut node = node;
        let mut alias = None;
        let mut with_private = false;
        if node.k() == Kind::PragmaExpression {
            with_private = self.has_pragma(node, "all");
            let Some(inner) = node.parts().next() else {
                return;
            };
            node = inner;
        }
        let operator = |node: Node<'_>| node.field("operator").map_or("", |sign| sign.text(text));
        if node.k() == Kind::Infix && operator(node) == "as" {
            alias = node.field("right").map(|name| name_of(name.text(text)));
            let Some(left) = node.field("left") else {
                return;
            };
            node = left;
        }
        // `a/b/[c, d]` and `../[c, d]`
        let listed = match node.k() {
            Kind::Infix => node.field("left").zip(node.field("right")),
            Kind::Prefix => node.field("operator").zip(node.parts().last()),
            _ => None,
        };
        if let Some((first, list)) = listed.filter(|(_, list)| list.k() == Kind::Array) {
            let mut directory = format!("{before}{}", plain_path(first.text(text)));
            if node.k() == Kind::Infix {
                directory += operator(node);
            }
            // Each nested group duplicates the path prefix.
            for part in list.parts() {
                if !self.budget.spend(1 + directory.len()) {
                    return;
                }
                let inside = || self.paths(part, &directory, found);
                self.budget.deeper(inside);
            }
            return;
        }
        let path = format!("{before}{}", plain_path(node.text(text)));
        let last = path.rsplit('/').next().unwrap_or(&path);
        found(&path, alias.unwrap_or_else(|| name_of(last)), with_private);
    }
}

pub(crate) fn has_pragma(list: Node<'_>, name: &str, text: &str) -> bool {
    let mut pragmas = list
        .parts()
        .map(|pragma| pragma.field("left").unwrap_or(pragma));
    pragmas.any(|pragma| pragma.is_name() && *normalized(pragma.text(text)) == *name)
}

fn length(node: Option<Node<'_>>) -> usize {
    node.map_or(0, |node| node.byte_range().len())
}

fn size(choice: &Choice) -> usize {
    match choice {
        Choice::All => 0,
        Choice::Only(names) | Choice::Except(names) => names.len(),
    }
}

/// Strip quotes, spaces and the file extension from module paths.
pub(crate) fn plain_path(code: &str) -> String {
    let path = code.replace(['"', ' ', '\n', '\r', '\t', '`'], "");
    path.strip_suffix(".nim")
        .map_or(path.clone(), str::to_owned)
}

pub(crate) fn list(node: Node<'_>) -> Vec<Node<'_>> {
    match node.k() {
        Kind::List => node.parts().collect(),
        _ => vec![node],
    }
}

/// How many alternatives a `when` has, or 0 if there is no `else`.
pub(crate) fn count_of_all(node: Node<'_>) -> u32 {
    match node.part(Kind::ElseBranch) {
        Some(_) => alternatives(node).count() as u32,
        None => 0,
    }
}

/// Branch bodies in source order, including the initial `when` or `if` body.
pub(crate) fn alternatives(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    node.parts().filter_map(|part| match part.k() {
        Kind::ElifBranch | Kind::ElseBranch => part.field("consequence"),
        _ => (part.field_name() == Some("consequence")).then_some(part),
    })
}

pub(crate) fn routine_kind(kind: Kind) -> Option<RoutineKind> {
    Some(match kind {
        Kind::Proc => RoutineKind::Proc,
        Kind::Func => RoutineKind::Func,
        Kind::Method => RoutineKind::Method,
        Kind::Converter => RoutineKind::Converter,
        Kind::Iterator => RoutineKind::Iterator,
        Kind::Template => RoutineKind::Template,
        Kind::Macro => RoutineKind::Macro,
        _ => return None,
    })
}
