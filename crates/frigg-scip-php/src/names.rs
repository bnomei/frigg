//! What names mean in a file: namespaces, imports, and the class around a place.
//!
//! PHP settles the full name of a class from the file alone. Functions and constants without a
//! namespace can also be global ones, which only the project tells.

use std::collections::hash_map::Entry;
use std::rc::Rc;

use frigg_scip::{Budget, Name};
use frigg_syntax::Node;
use rustc_hash::FxHashMap;

use crate::facts::constant_name;
use crate::syntax::{Kind, NodeExt, Span};
use crate::types::{Scope, Ty, class_name};

/// The longest full name that is looked at. Without a limit, a long namespace and many short names
/// would take more memory than the file has bytes.
const MAX_NAME: usize = 500;

/// The namespace and the imports for a part of a file.
#[derive(Debug, Default, Clone)]
pub(crate) struct Imports {
    namespace: Rc<str>,
    /// Full names by the short ones, which are in lower case.
    classes: Imported,
    functions: Imported,
    /// Constants are not in lower case.
    constants: Imported,
}

/// Full names by short ones. `None` if several are imported with the same short name.
type Imported = FxHashMap<Box<str>, Option<Rc<str>>>;

/// A name of a function or constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GlobalName {
    pub name: Name,
    /// What it means if nothing has the first name.
    pub fallback: Option<Name>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImportKind {
    Class,
    Function,
    Constant,
}

/// One name of a `use` statement.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Import {
    pub kind: ImportKind,
    /// `None` if the name is too long.
    pub full: Option<Name>,
    /// The last part of the name.
    pub place: Span,
    pub alias: Option<Span>,
}

/// The class around a place.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ClassAround {
    pub name: Name,
    pub parent: Option<Name>,
    pub is_trait: bool,
}

/// Everything that decides what a name in a type means.
#[derive(Clone)]
pub(crate) struct Context<'c> {
    pub budget: &'c Budget,
    pub imports: &'c Imports,
    pub class: Option<ClassAround>,
    /// Type parameters. Later ones hide earlier ones.
    pub templates: Vec<(Scope, Name)>,
    /// Types with a name of their own.
    pub aliases: Vec<Name>,
    /// Whether there are more type parameters and aliases. Then any short name can be one.
    pub has_more: bool,
}

/// Puts a namespace in front of a name.
fn join(namespace: &str, name: &str) -> Option<String> {
    if namespace.len() + name.len() > MAX_NAME {
        return None;
    }
    Some(match namespace.is_empty() {
        true => name.to_owned(),
        false => format!("{namespace}\\{name}"),
    })
}

/// A name without the spaces and comments that old versions of PHP allow inside of it.
fn written(node: Node<'_>, source: &str) -> String {
    let text = node.text(source);
    match text.contains(|letter: char| letter.is_ascii_whitespace() || letter == '/') {
        false => text.to_owned(),
        true => {
            let tokens = node.descendants().filter(|part| {
                part.k() == Kind::Name || (!part.is_named() && part.children().next().is_none())
            });
            tokens.map(|part| part.text(source)).collect()
        }
    }
}

/// The part of a name that is written last.
pub(crate) fn last_part(node: Node<'_>) -> Node<'_> {
    match node.k() {
        Kind::QualifiedName | Kind::RelativeName | Kind::NamespaceName => {
            let names = node.children().filter(|child| child.k() == Kind::Name);
            names.last().unwrap_or(node)
        }
        _ => node,
    }
}

impl Imports {
    pub(crate) fn new(namespace: Option<Node<'_>>, source: &str) -> Self {
        let namespace = namespace.map(|name| written(name, source));
        let namespace = namespace.unwrap_or_default();
        let namespace = namespace.trim_matches('\\');
        Self {
            // A name that is too long for others is too long for this too.
            namespace: namespace[..namespace.floor_char_boundary(MAX_NAME)].into(),
            ..Self::default()
        }
    }

    /// How many names are imported.
    pub(crate) fn len(&self) -> usize {
        self.classes.len() + self.functions.len() + self.constants.len()
    }

    /// Adds what a `use` statement imports, and hands out every name of it.
    pub(crate) fn add(&mut self, node: Node<'_>, source: &str, mut found: impl FnMut(Import)) {
        let kind_of = |node: Node<'_>| {
            if node.has_token("function") {
                Some(ImportKind::Function)
            } else if node.has_token("const") {
                Some(ImportKind::Constant)
            } else {
                None
            }
        };
        let kind = kind_of(node);
        let group = node.part(Kind::NamespaceUseGroup);
        let prefix = node.part(Kind::NamespaceName);
        let prefix = prefix.map(|prefix| written(prefix, source));
        let prefix = prefix.as_deref().unwrap_or("").trim_matches('\\');
        for clause in group.unwrap_or(node).children() {
            if clause.k() != Kind::NamespaceUseClause {
                continue;
            }
            let kind = kind_of(clause).or(kind).unwrap_or(ImportKind::Class);
            let alias = clause.field("alias");
            let name = clause.children().find(|child| {
                matches!(child.k(), Kind::Name | Kind::QualifiedName) && Some(*child) != alias
            });
            let Some(name) = name else { continue };
            let own = written(name, source);
            let own = own.trim_start_matches('\\');
            let full = join(prefix, own).map(Rc::<str>::from);
            let short = match alias {
                Some(alias) => alias.text(source),
                None => own.rsplit('\\').next().unwrap_or(own),
            };
            found(Import {
                kind,
                full: full.as_ref().map(|full| match kind {
                    ImportKind::Constant => constant_name(full),
                    _ => class_name(full),
                }),
                place: last_part(name).place(),
                alias: alias.map(NodeExt::place),
            });
            let lower = || short.to_ascii_lowercase().into_boxed_str();
            let (imported, short) = match kind {
                ImportKind::Class => (&mut self.classes, lower()),
                ImportKind::Function => (&mut self.functions, lower()),
                ImportKind::Constant => (&mut self.constants, short.into()),
            };
            match imported.entry(short) {
                Entry::Vacant(entry) => {
                    entry.insert(full);
                }
                Entry::Occupied(mut entry) if *entry.get() != full => {
                    entry.insert(None);
                }
                Entry::Occupied(_) => {}
            }
        }
    }

    /// The full name of something that is declared with this name.
    pub(crate) fn declared(&self, name: &str) -> Option<String> {
        join(&self.namespace, name)
    }

    /// The full name of a class.
    pub(crate) fn full_class(&self, name: &str) -> Option<String> {
        if let Some(full) = name.strip_prefix('\\') {
            return join("", full);
        }
        if let Some(rest) = strip_namespace(name) {
            return self.declared(rest);
        }
        let (first, rest) = match name.split_once('\\') {
            Some((first, rest)) => (first, Some(rest)),
            None => (name, None),
        };
        if first.len() > MAX_NAME {
            return None;
        }
        if let Some(imported) = self.classes.get(&*first.to_ascii_lowercase()) {
            let imported = imported.as_ref()?;
            return match rest {
                Some(rest) => join(imported, rest),
                None => Some((**imported).to_owned()),
            };
        }
        self.declared(name)
    }

    pub(crate) fn class(&self, name: &str) -> Option<Name> {
        Some(class_name(&self.full_class(name)?))
    }

    pub(crate) fn function(&self, name: &str) -> Option<GlobalName> {
        let imported = |name: &str| self.functions.get(&*name.to_ascii_lowercase());
        self.global(name, imported, class_name)
    }

    pub(crate) fn constant(&self, name: &str) -> Option<GlobalName> {
        self.global(name, |name| self.constants.get(name), constant_name)
    }

    fn global<'s>(
        &'s self,
        text: &str,
        imported: impl Fn(&str) -> Option<&'s Option<Rc<str>>>,
        name: impl Fn(&str) -> Name,
    ) -> Option<GlobalName> {
        let certain = |name: Name| GlobalName {
            name,
            fallback: None,
        };
        if text.contains('\\') {
            return Some(certain(name(&self.full_class(text)?)));
        }
        if text.len() > MAX_NAME {
            return None;
        }
        if let Some(full) = imported(text) {
            return Some(certain(name(full.as_ref()?)));
        }
        Some(GlobalName {
            name: name(&self.declared(text)?),
            fallback: (!self.namespace.is_empty()).then(|| name(text)),
        })
    }
}

/// The rest of a name that starts with `namespace\`.
fn strip_namespace(name: &str) -> Option<&str> {
    let (first, rest) = name.split_once('\\')?;
    first.eq_ignore_ascii_case("namespace").then_some(rest)
}

/// Names of types that are no classes.
pub(crate) fn builtin_type(lower: &str) -> Option<Ty> {
    Some(match lower {
        "int" | "float" | "bool" | "false" | "true" | "null" | "void" => Ty::Scalar,
        "string" => Ty::AnyText,
        "mixed" | "object" => Ty::Unknown,
        "never" => Ty::Never,
        "array" | "iterable" => Ty::any_array(),
        "callable" => Ty::Callable((Vec::new(), Box::new(Ty::Unknown))),
        _ => return None,
    })
}

/// Whether a name in the place of a class stands for one that depends on the place.
pub(crate) fn is_relative_class(name: &str) -> bool {
    ["self", "static", "parent"]
        .iter()
        .any(|relative| name.eq_ignore_ascii_case(relative))
}

impl<'c> Context<'c> {
    pub(crate) fn new(budget: &'c Budget, imports: &'c Imports) -> Self {
        Self {
            budget,
            imports,
            class: None,
            templates: Vec::new(),
            aliases: Vec::new(),
            has_more: false,
        }
    }

    pub(crate) fn template(&self, name: Name) -> Option<Scope> {
        let mut templates = self.templates.iter().rev();
        let found = templates.find(|(_, template)| *template == name);
        found.map(|(scope, _)| *scope)
    }

    /// What `self` means.
    pub(crate) fn own_class(&self, parts: Vec<Ty>) -> Ty {
        match self.class {
            Some(class) if class.is_trait => Ty::Own,
            Some(class) => Ty::Class((class.name, parts)),
            None => Ty::Unknown,
        }
    }

    pub(crate) fn parent_class(&self) -> Ty {
        match self.class {
            Some(class) if class.is_trait => Ty::Parent,
            Some(class) => class.parent.map_or(Ty::Unknown, Ty::class),
            None => Ty::Unknown,
        }
    }

    /// The type that a declaration names.
    pub(crate) fn native_type(&self, node: Node<'_>, source: &str) -> Ty {
        let ty = self.budget.deeper(|| self.native_part(node, source));
        ty.unwrap_or_else(Ty::unclear)
    }

    fn native_part(&self, node: Node<'_>, source: &str) -> Ty {
        let parts = || node.parts().into_iter();
        match node.k() {
            Kind::PrimitiveType | Kind::BottomType | Kind::Null | Kind::Boolean => {
                let lower = node.text(source).to_ascii_lowercase();
                builtin_type(&lower).unwrap_or(Ty::Unknown)
            }
            Kind::OptionalType => {
                let ty = parts().next().map(|part| self.native_type(part, source));
                ty.map_or(Ty::Unknown, |ty| ty.or(Ty::Scalar))
            }
            Kind::UnionType | Kind::TypeList => {
                Ty::union(parts().map(|part| self.native_type(part, source)))
            }
            Kind::IntersectionType => {
                Ty::intersection(parts().map(|part| self.native_type(part, source)))
            }
            Kind::NamedType => match parts().next() {
                Some(name) => self.native_type(name, source),
                None => Ty::Unknown,
            },
            Kind::Name | Kind::QualifiedName | Kind::RelativeName => {
                let name = written(node, source);
                let lower = match name.len() > "callable".len() {
                    true => String::new(),
                    false => name.to_ascii_lowercase(),
                };
                match &*lower {
                    "self" => self.own_class(Vec::new()),
                    "static" => Ty::Static(Vec::new()),
                    "parent" => self.parent_class(),
                    lower => builtin_type(lower)
                        .or_else(|| self.imports.class(&name).map(Ty::class))
                        .unwrap_or(Ty::Unknown),
                }
            }
            // `(A&B)|null` has parentheses around a part.
            _ => {
                let mut parts = parts();
                match (parts.next(), parts.next()) {
                    (Some(only), None) => self.native_type(only, source),
                    _ => Ty::Unknown,
                }
            }
        }
    }
}

/// The text of a name node, for [`Imports`].
pub(crate) fn name_text(node: Node<'_>, source: &str) -> String {
    written(node, source)
}
