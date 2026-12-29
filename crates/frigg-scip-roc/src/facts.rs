//! What a file declares, as it is written.

use frigg_scip::{In, Key, Name, Out, Stored, Suffix, Written, stored};

/// Where a name is, and what it declares. This is known only for a while: facts are the same
/// wherever things are, so it is neither stored nor compared.
#[derive(Debug, Clone, Copy, Default)]
pub struct Mark {
    pub start: u32,
    pub end: u32,
    /// Given by [`name_all`].
    pub key: Option<Key>,
}

impl PartialEq for Mark {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Written for Mark {
    fn write(&self, _: &mut Out) {}
}

impl Stored for Mark {
    fn read(_: &mut In<'_>) -> Option<Self> {
        Some(Self::default())
    }
}

stored! {
    /// A name where it is declared.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Ident {
        pub text: Box<str>,
        pub mark: Mark,
    }

    /// A type as the code writes it.
    #[derive(Debug, Clone, PartialEq)]
    pub enum TypeCode {
        /// Something that cannot be read, or `_` alone.
        Any,
        /// `_` and `_name` are something else each time, and have numbers as names.
        Variable(Name),
        /// `Url.ParseErr(a)`
        Named { path: Vec<Name>, arguments: Vec<TypeCode> },
        Record { fields: Vec<FieldCode>, rest: Rest },
        Tags { tags: Vec<TagCode>, rest: Rest },
        Tuple(Vec<TypeCode>),
        Function { parameters: Vec<TypeCode>, result: Box<TypeCode> },
    }

    /// What `..` at the end of a type says.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub enum Rest { Nothing, Anything, Variable(Name) }

    #[derive(Debug, Clone, PartialEq)]
    pub struct FieldCode {
        pub name: Ident,
        /// `name ?: Str`
        pub is_optional: bool,
        pub ty: TypeCode,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct TagCode {
        pub name: Ident,
        pub values: Vec<TypeCode>,
    }

    /// What a type variable has to have.
    #[derive(Debug, Clone, PartialEq)]
    pub enum WhereCode {
        /// `a.to_str : a -> Str`
        Method { variable: Name, name: Ident, ty: TypeCode },
        /// `a.Showable(b)`
        Alias { variable: Name, path: Vec<Name>, arguments: Vec<TypeCode> },
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Annotation {
        pub ty: TypeCode,
        pub wheres: Vec<WhereCode>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Value {
        pub name: Ident,
        pub annotation: Option<Annotation>,
        pub is_function: bool,
        /// `is_eq : _`, which the compiler writes.
        pub is_derived: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum TypeKind { Alias, Nominal, Opaque }

    #[derive(Debug, Clone, PartialEq)]
    pub struct TypeItem {
        pub name: Ident,
        pub parameters: Vec<Name>,
        pub kind: TypeKind,
        pub backing: TypeCode,
        pub items: Vec<Item>,
    }

    /// `a.Showable(b) : where [a.to_str : a -> Str]`
    #[derive(Debug, Clone, PartialEq)]
    pub struct WhereItem {
        pub variable: Name,
        pub name: Ident,
        pub parameters: Vec<Name>,
        pub wheres: Vec<WhereCode>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub enum Item { Value(Value), Type(TypeItem), Where(WhereItem) }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum HeaderKind { App, Package, Platform, Module }

    /// `json: "../json/main.roc"`
    #[derive(Debug, Clone, PartialEq)]
    pub struct Package {
        pub name: Ident,
        pub path: Box<str>,
    }

    /// A value that a platform needs from its app.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Requirement {
        pub name: Name,
        /// The variables and names of types that only the app knows: `[Model : model] for`
        pub types: Vec<(Name, Name)>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Header {
        pub kind: HeaderKind,
        pub packages: Vec<Package>,
        /// The modules that others can import.
        pub exposes: Vec<Box<str>>,
        pub requires: Vec<Requirement>,
    }

    /// Where the path of an import begins.
    #[derive(Debug, Clone, PartialEq)]
    pub enum Root {
        /// In the directory of the file, or this many directories further up.
        Up(u32),
        /// `/Public/Api`
        Package,
        /// `json.Parser`
        Shorthand(Box<str>),
        /// `./../lib/Shape`, which Roc rejects.
        Nowhere,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Import {
        pub root: Root,
        pub directories: Vec<Box<str>>,
        pub module: Box<str>,
        /// `ParseErr` of `import Url.ParseErr`.
        pub nested: Vec<Name>,
        /// What the type is called in this file.
        pub name: Name,
        pub exposing: Vec<Name>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Facts {
        pub header: Option<Header>,
        pub imports: Vec<Import>,
        pub items: Vec<Item>,
        /// Words in code that the parser could not read. The file could declare them.
        pub broken: Vec<Name>,
        /// The names of the values in types that functions declare.
        pub inner: Vec<Name>,
        /// Whether something is nested too deep, so that not everything is known.
        pub is_cut: bool,
    }
}

impl Ident {
    pub(crate) fn name(&self) -> Name {
        Name::of(&self.text)
    }
}

impl Item {
    pub(crate) fn ident(&self) -> &Ident {
        match self {
            Self::Value(value) => &value.name,
            Self::Type(ty) => &ty.name,
            Self::Where(alias) => &alias.name,
        }
    }
}

/// Goes through every name that gets a symbol, always in the same order, and gives it one. `make`
/// gets the symbol around it.
pub(crate) fn name_all(
    facts: &mut Facts,
    module: Key,
    make: &mut dyn FnMut(Key, Suffix, &str) -> Option<Key>,
) {
    let packages = facts.header.iter_mut();
    for package in packages.flat_map(|header| &mut header.packages) {
        package.name.mark.key = make(module, Suffix::Namespace, &package.name.text);
    }
    name_items(&mut facts.items, module, make);
}

fn name_items(
    items: &mut [Item],
    around: Key,
    make: &mut dyn FnMut(Key, Suffix, &str) -> Option<Key>,
) {
    for item in items {
        match item {
            Item::Value(value) => {
                let suffix = match value.is_function {
                    true => Suffix::Method,
                    false => Suffix::Term,
                };
                value.name.mark.key = make(around, suffix, &value.name.text);
                if let (Some(key), Some(annotation)) = (value.name.mark.key, &mut value.annotation)
                {
                    name_parts(&mut annotation.ty, key, make);
                    name_required(&mut annotation.wheres, key, make);
                }
            }
            Item::Type(ty) => {
                ty.name.mark.key = make(around, Suffix::Type, &ty.name.text);
                if let Some(key) = ty.name.mark.key {
                    name_parts(&mut ty.backing, key, make);
                    name_items(&mut ty.items, key, make);
                }
            }
            Item::Where(alias) => {
                alias.name.mark.key = make(around, Suffix::Type, &alias.name.text);
                if let Some(key) = alias.name.mark.key {
                    name_required(&mut alias.wheres, key, make);
                }
            }
        }
    }
}

fn name_required(
    wheres: &mut [WhereCode],
    around: Key,
    make: &mut dyn FnMut(Key, Suffix, &str) -> Option<Key>,
) {
    for required in wheres {
        if let WhereCode::Method { name, ty, .. } = required {
            name.mark.key = make(around, Suffix::Method, &name.text);
            if let Some(key) = name.mark.key {
                name_parts(ty, key, make);
            }
        }
    }
}

/// Fields and tags of a type.
fn name_parts(
    code: &mut TypeCode,
    around: Key,
    make: &mut dyn FnMut(Key, Suffix, &str) -> Option<Key>,
) {
    match code {
        TypeCode::Any | TypeCode::Variable(_) => {}
        TypeCode::Named { arguments, .. } | TypeCode::Tuple(arguments) => {
            for argument in arguments {
                name_parts(argument, around, make);
            }
        }
        TypeCode::Record { fields, .. } => {
            for field in fields {
                field.name.mark.key = make(around, Suffix::Term, &field.name.text);
                name_parts(&mut field.ty, around, make);
            }
        }
        TypeCode::Tags { tags, .. } => {
            for tag in tags {
                tag.name.mark.key = make(around, Suffix::Term, &tag.name.text);
                for value in &mut tag.values {
                    name_parts(value, around, make);
                }
            }
        }
        TypeCode::Function { parameters, result } => {
            for parameter in parameters {
                name_parts(parameter, around, make);
            }
            name_parts(result, around, make);
        }
    }
}
