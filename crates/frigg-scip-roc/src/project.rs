//! The files put together: what the names at the top of a file and in a type mean, and which types
//! the declarations have.

use frigg_scip::{Budget, Key, Name, Source, Suffix, Symbols, written};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{
    Annotation, Facts, Ident, Import, Item, Requirement, Root, TypeCode, TypeItem, TypeKind, Value,
    WhereCode, name_all,
};
use crate::library;
use crate::modules::{Modules, Place};
use crate::types::{Definition, Id, Scheme, Scope, Ty, Values, WhereSet, values};

/// How far other names for a type are followed. They can lead back to themselves.
const MAX_STEPS: usize = 64;

frigg_scip::stored! {
    /// Names of different kinds of things can be the same.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Space { Value, Type, Where }

    /// What a name can be that nobody finds.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Sort { Value, Method, Field, Tag, Type }

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        /// The symbols of what a file declares.
        File(Name),
        /// A type at the top of a file, or in a type around the place.
        Type { file: Name, around: Option<Key>, name: Name },
        /// A type in another one.
        InnerType { of: Key, name: Name },
        Definition(Key),
        /// A value at the top of a file, or in a type around the place.
        Value { file: Name, around: Option<Key>, name: Name },
        /// A value in a type.
        Member { of: Key, name: Name },
        /// A value behind the name of a type, in the code of a file. The answer is a type that
        /// nobody knows if the name could mean another type.
        Behind { file: Name, of: Key, name: Name },
        /// A `where` that has a name.
        Where { file: Name, around: Option<Key>, path: Vec<Name> },
        /// What the words of an import mean, by its position.
        Import { file: Name, number: u32 },
        /// A module that the header of a file shows others.
        Exposed { file: Name, name: Name },
        /// The type that the platform of an app requires for a value.
        Required { file: Name, name: Name },
        /// A type that every file sees, whatever else is called like it.
        Builtin(Name),
        /// Whether anything in the project is called like this, or could be.
        Known { file: Name, name: Name, sort: Sort },
    }
}

written! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum TypeAnswer {
        Declared { key: Key, is_builtin: bool, is_alias: bool },
        Outside,
        Unknown,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub enum ValueAnswer {
        Declared { key: Key, is_builtin: bool, scheme: Option<Scheme> },
        Outside,
        Unknown,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct FileAnswer<'p> {
        pub module: Key,
        /// Everything that gets a symbol, in the order of [`name_all`].
        pub keys: &'p [(Name, Key)],
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct ImportAnswer {
        pub shorthand: Option<Key>,
        /// The type of the module, and those in it that the import names.
        pub types: Vec<TypeAnswer>,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct KnownAnswer {
        pub exists: bool,
        /// The only method that a call can mean, whatever it is called on.
        pub only: Option<Key>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub enum Answer<'p> {
        File(FileAnswer<'p>),
        Type(TypeAnswer),
        Definition(Definition),
        Value(ValueAnswer),
        Where(WhereSet),
        Import(ImportAnswer),
        Required(Ty),
        Known(KnownAnswer),
    }
}

fn key_of(answer: &ValueAnswer) -> Option<Key> {
    match answer {
        ValueAnswer::Declared { key, .. } => Some(*key),
        ValueAnswer::Outside | ValueAnswer::Unknown => None,
    }
}

/// Where something is declared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Around {
    File(u32),
    Type(u32),
}

/// A place in the code from which names are looked for.
#[derive(Debug, Clone, Copy)]
struct From {
    file: u32,
    /// The type whose `.{ }` is around the place.
    around: Option<u32>,
    /// The declaration that the place belongs to, if its own name means something else in it.
    besides: Option<u32>,
}

/// What the name of a type leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Type(u32),
    Outside,
    Unknown,
}

struct File {
    path: Name,
    key: Key,
    /// The name of the module without `.roc`.
    stem: Name,
    keys: Vec<(Name, Key)>,
    imports: Vec<Import>,
    places: Vec<Place>,
    /// The type of the module and those in it that every import names.
    imported: Vec<Vec<Found>>,
    /// What the header shows others.
    exposes: Vec<(Name, Place)>,
    /// The main file of the package, if there is only one that the file belongs to.
    owner: Option<u32>,
    /// The platform of an app.
    platform: Option<u32>,
    requires: Vec<Requirement>,
    /// The symbols of the shorthands in the header.
    shorthands: Vec<(Name, Key)>,
    broken: Vec<Name>,
    /// Whether everything is known that the file declares.
    is_whole: bool,
    is_builtin: bool,
    is_closed: bool,
}

struct Declared {
    key: Key,
    file: u32,
    around: Option<u32>,
    /// Without what is in the type.
    item: Item,
}

/// Something with a name, and whether there are more of them.
#[derive(Debug, Clone, Copy)]
struct Entry {
    first: u32,
    is_alone: bool,
}

pub struct Project {
    files: Vec<File>,
    numbers: FxHashMap<Name, u32>,
    declared: Vec<Declared>,
    by_key: FxHashMap<Key, u32>,
    by_name: FxHashMap<(Around, Space, Name), Entry>,
    /// The imports of a file that bring a name, by their positions.
    imported: FxHashMap<(u32, Name), Vec<u32>>,
    /// Names that the repository declares.
    known: FxHashSet<(Sort, Name)>,
    /// What types have as members, also those of the library.
    members: FxHashMap<Name, Entry>,
    /// Methods that some `where` asks for.
    required: FxHashSet<Name>,
    /// Words in code that nobody can read, of all files.
    broken: FxHashSet<Name>,
    /// Whether everything is known that all files declare.
    is_whole: bool,
    builtin: Option<u32>,
}

fn module_key(symbols: &mut Symbols, path: &str) -> Key {
    let package = symbols.package(match path.starts_with(library::PLACE) {
        true => "builtin",
        false => "",
    });
    let path = path.strip_suffix(".roc").unwrap_or(path);
    let parts = path.split('/');
    parts.fold(package, |around, part| {
        symbols.share(around, Suffix::Namespace, part)
    })
}

impl Project {
    pub(crate) fn new(
        mut sources: Vec<Source<Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Self {
        let mut project = Self {
            files: Vec::with_capacity(sources.len()),
            numbers: FxHashMap::default(),
            declared: Vec::new(),
            by_key: FxHashMap::default(),
            by_name: FxHashMap::default(),
            imported: FxHashMap::default(),
            known: FxHashSet::default(),
            members: FxHashMap::default(),
            required: FxHashSet::default(),
            broken: FxHashSet::default(),
            is_whole: true,
            builtin: None,
        };
        for source in &mut sources {
            project.add_file(source, symbols, budget);
        }
        let files = sources.iter();
        let files = files.map(|source| (&*source.path, source.facts.as_ref()));
        let modules = Modules::new(files.collect(), budget);
        for (file, is_closed) in project.files.iter_mut().zip(modules.closed()) {
            file.is_closed = is_closed;
        }
        for (number, source) in sources.iter().enumerate() {
            let imports = source.facts.iter().flat_map(|facts| &facts.imports);
            let places = imports.map(|import| modules.import(number as u32, import));
            project.files[number].places = places.collect();
            project.files[number].owner = match modules.owners(number as u32) {
                [owner] => Some(*owner),
                _ => None,
            };
            project.files[number].platform = modules.platform(number as u32);
            let exposes = source
                .facts
                .iter()
                .filter_map(|facts| facts.header.as_ref());
            let exposes = exposes.flat_map(|header| &header.exposes);
            let exposes =
                exposes.map(|name| (Name::of(name), modules.exposed(number as u32, name)));
            project.files[number].exposes = exposes.collect();
        }
        for (number, source) in sources.into_iter().enumerate() {
            let Some(facts) = source.facts else {
                continue;
            };
            project.add_items(number as u32, None, facts.items, budget);
            project.files[number].imports = facts.imports;
            let requires = facts.header.map(|header| header.requires);
            project.files[number].requires = requires.unwrap_or_default();
            if budget.spend(facts.inner.len()) {
                project.required.extend(&facts.inner);
            }
            if budget.spend(facts.broken.len()) {
                project.broken.extend(&facts.broken);
            }
            project.files[number].broken = facts.broken;
        }
        project.follow_imports(budget);
        project
    }

    fn add_file(&mut self, source: &mut Source<Facts>, symbols: &mut Symbols, budget: &Budget) {
        let number = self.files.len() as u32;
        let key = match budget.spend(8 + source.path.len()) {
            true => module_key(symbols, &source.path),
            false => symbols.package(""),
        };
        let mut keys = Vec::new();
        let mut shorthands = Vec::new();
        if let Some(facts) = &mut source.facts {
            name_all(facts, key, &mut |around, suffix, name| {
                let is_counted = budget.spend(8 + name.len() / 16);
                let key = is_counted.then(|| symbols.add(around, suffix, name))?;
                keys.push((Name::of(name), key));
                Some(key)
            });
            let packages = facts.header.iter().flat_map(|header| &header.packages);
            let packages = packages.filter_map(|package| {
                let key = package.name.mark.key?;
                Some((package.name.name(), key))
            });
            shorthands.extend(packages);
        }
        let path = Name::of(&source.path);
        let name = source.path.rsplit('/').next().unwrap_or("");
        let is_builtin = source.path.starts_with(library::PLACE);
        if is_builtin {
            self.builtin = Some(number);
        }
        self.numbers.insert(path, number);
        let is_whole = source.facts.as_ref().is_some_and(|facts| !facts.is_cut);
        self.is_whole &= is_whole;
        self.files.push(File {
            path,
            key,
            stem: Name::of(name.strip_suffix(".roc").unwrap_or(name)),
            keys,
            imports: Vec::new(),
            places: Vec::new(),
            imported: Vec::new(),
            exposes: Vec::new(),
            owner: None,
            platform: None,
            requires: Vec::new(),
            shorthands,
            broken: Vec::new(),
            is_whole,
            is_builtin,
            is_closed: false,
        });
    }

    /// Finds the types that the imports name, and what the files call them.
    fn follow_imports(&mut self, budget: &Budget) {
        for number in 0..self.files.len() {
            let file = &self.files[number];
            let mut imported = Vec::with_capacity(file.imports.len());
            let mut names = Vec::new();
            for (position, (import, place)) in file.imports.iter().zip(&file.places).enumerate() {
                if !budget.spend(4 + import.nested.len() + import.exposing.len()) {
                    return;
                }
                let mut found = vec![self.module_type(*place)];
                for name in &import.nested {
                    let next = match found.last() {
                        Some(Found::Type(around)) => self.inner(*around, *name),
                        Some(Found::Outside) => Found::Outside,
                        _ => Found::Unknown,
                    };
                    found.push(next);
                }
                imported.push(found);
                names.push((import.name, position));
                names.extend(import.exposing.iter().map(|name| (*name, position)));
            }
            self.files[number].imported = imported;
            for (name, position) in names {
                let entry = self.imported.entry((number as u32, name));
                entry.or_default().push(position as u32);
            }
        }
    }

    /// The type that a module shows others.
    fn module_type(&self, place: Place) -> Found {
        match place {
            Place::File(file) => {
                let stem = self.files[file as usize].stem;
                self.entry(Around::File(file), Space::Type, stem)
                    .map_or(Found::Unknown, Found::Type)
            }
            Place::Outside => Found::Outside,
            Place::Unknown => Found::Unknown,
        }
    }

    fn add_items(&mut self, file: u32, around: Option<u32>, items: Vec<Item>, budget: &Budget) {
        let place = around.map_or(Around::File(file), Around::Type);
        let is_builtin = self.files[file as usize].is_builtin;
        for mut item in items {
            let Some(key) = item.ident().mark.key.filter(|_| budget.spend(8)) else {
                continue;
            };
            let number = self.declared.len() as u32;
            let name = item.ident().name();
            let mut inner = Vec::new();
            let (space, sort) = match &mut item {
                Item::Value(value) => {
                    if around.is_some() {
                        add_entry(&mut self.members, name, number);
                        if !is_builtin {
                            self.known.insert((Sort::Method, name));
                        }
                    }
                    if let Some(annotation) = value.annotation.as_ref().filter(|_| !is_builtin) {
                        self.know_annotation(annotation, budget);
                    }
                    (Space::Value, Sort::Value)
                }
                Item::Type(ty) => {
                    inner = std::mem::take(&mut ty.items);
                    if !is_builtin {
                        self.know_parts(&ty.backing, budget);
                    }
                    (Space::Type, Sort::Type)
                }
                Item::Where(alias) => {
                    self.know_required(&alias.wheres, budget);
                    (Space::Where, Sort::Type)
                }
            };
            if !is_builtin {
                self.known.insert((sort, name));
            }
            add_entry(&mut self.by_name, (place, space, name), number);
            self.by_key.insert(key, number);
            self.declared.push(Declared {
                key,
                file,
                around,
                item,
            });
            if !inner.is_empty() {
                self.add_items(file, Some(number), inner, budget);
            }
        }
    }

    fn know_annotation(&mut self, annotation: &Annotation, budget: &Budget) {
        self.know_parts(&annotation.ty, budget);
        self.know_required(&annotation.wheres, budget);
    }

    fn know_required(&mut self, wheres: &[WhereCode], budget: &Budget) {
        for required in wheres {
            if let WhereCode::Method { name, ty, .. } = required {
                self.known.insert((Sort::Method, name.name()));
                self.required.insert(name.name());
                self.know_parts(ty, budget);
            }
        }
    }

    /// Notes the names of fields and tags.
    fn know_parts(&mut self, code: &TypeCode, budget: &Budget) {
        let mut waiting = vec![code];
        while let Some(code) = waiting.pop() {
            if !budget.spend(1) {
                return;
            }
            match code {
                TypeCode::Any | TypeCode::Variable(_) => {}
                TypeCode::Named { arguments, .. } | TypeCode::Tuple(arguments) => {
                    waiting.extend(arguments);
                }
                TypeCode::Record { fields, .. } => {
                    for field in fields {
                        self.known.insert((Sort::Field, field.name.name()));
                        waiting.push(&field.ty);
                    }
                }
                TypeCode::Tags { tags, .. } => {
                    for tag in tags {
                        self.known.insert((Sort::Tag, tag.name.name()));
                        waiting.extend(&tag.values);
                    }
                }
                TypeCode::Function { parameters, result } => {
                    waiting.extend(parameters);
                    waiting.push(result);
                }
            }
        }
    }
}

fn add_entry<K: std::hash::Hash + Eq>(entries: &mut FxHashMap<K, Entry>, name: K, number: u32) {
    let entry = entries.entry(name);
    entry
        .and_modify(|entry| entry.is_alone = false)
        .or_insert(Entry {
            first: number,
            is_alone: true,
        });
}

// ---- what names mean ----

impl Project {
    /// The only declaration with a name in some place.
    fn entry(&self, around: Around, space: Space, name: Name) -> Option<u32> {
        let entry = self.by_name.get(&(around, space, name))?;
        entry.is_alone.then_some(entry.first)
    }

    /// Whether a place that does not declare a name could do so in code that nobody can read.
    fn is_uncertain(&self, file: u32, name: Name) -> bool {
        let file = &self.files[file as usize];
        !file.is_whole || file.broken.binary_search(&name).is_ok()
    }

    /// Looks for a declaration from the inside to the outside, without imports. `Err` says that
    /// it could be there, but that this is not certain.
    fn declared(
        &self,
        from: From,
        space: Space,
        name: Name,
        budget: &Budget,
    ) -> Result<Option<u32>, ()> {
        let mut around = from.around;
        loop {
            let place = around.map_or(Around::File(from.file), Around::Type);
            // The name of a type means the type itself in it, also if there is another one in it.
            if let Some(ty) = around.filter(|ty| {
                space == Space::Type && self.declared[*ty as usize].item.ident().name() == name
            }) {
                return Ok(Some(ty));
            }
            match self.by_name.get(&(place, space, name)) {
                Some(entry) if Some(entry.first) == from.besides => {}
                Some(entry) if entry.is_alone => return Ok(Some(entry.first)),
                Some(_) => return Err(()),
                None if self.is_uncertain(from.file, name) => return Err(()),
                None => {}
            }
            let Some(ty) = around else {
                return Ok(None);
            };
            if !budget.spend(1) {
                return Err(());
            }
            around = self.declared[ty as usize].around;
        }
    }

    fn type_from(&self, from: From, name: Name, budget: &Budget) -> Found {
        match self.declared(from, Space::Type, name, budget) {
            Ok(Some(found)) => return Found::Type(found),
            Ok(None) => {}
            Err(()) => return Found::Unknown,
        }
        let imports = self.imported.get(&(from.file, name));
        if let Some(imports) = imports.filter(|imports| budget.spend(imports.len())) {
            let file = &self.files[from.file as usize];
            let mut found = imports.iter().map(|position| {
                let position = *position as usize;
                let last = file.imported[position].last().copied();
                let last = last.unwrap_or(Found::Unknown);
                match (last, file.imports[position].name == name) {
                    (last, true) => last,
                    // `exposing [Request]`
                    (Found::Type(around), false) => self.inner(around, name),
                    (last, false) => last,
                }
            });
            let first = found.next().unwrap_or(Found::Unknown);
            return match found.all(|found| found == first) {
                true => first,
                false => Found::Unknown,
            };
        }
        // The whole file sees what is in the type of the module.
        if let Found::Type(module) = self.module_type(Place::File(from.file))
            && let Some(entry) = self.by_name.get(&(Around::Type(module), Space::Type, name))
            && Some(entry.first) != from.besides
        {
            return match entry.is_alone {
                true => Found::Type(entry.first),
                false => Found::Unknown,
            };
        }
        self.automatic(name).map_or(Found::Unknown, Found::Type)
    }

    /// A type that every file sees without an import.
    fn automatic(&self, name: Name) -> Option<u32> {
        let is_hidden = |hidden: &&str| Name::of(hidden) == name;
        match library::HIDDEN.iter().any(is_hidden) {
            true => None,
            false => self.entry(Around::File(self.builtin?), Space::Type, name),
        }
    }

    /// A type that is declared in another one. `Module.Module` is the type of a module too.
    fn inner(&self, around: u32, name: Name) -> Found {
        if let Some(found) = self.entry(Around::Type(around), Space::Type, name) {
            return Found::Type(found);
        }
        let declared = &self.declared[around as usize];
        let file = &self.files[declared.file as usize];
        let is_module = declared.around.is_none() && file.stem == name;
        let has_none = !self
            .by_name
            .contains_key(&(Around::Type(around), Space::Type, name));
        match is_module && has_none && declared.item.ident().name() == name {
            true => Found::Type(around),
            false => Found::Unknown,
        }
    }

    fn type_item(&self, number: u32) -> Option<&TypeItem> {
        match &self.declared[number as usize].item {
            Item::Type(ty) => Some(ty),
            _ => None,
        }
    }

    /// The place of what is written inside of a declaration. `Color : Color` gives another name to
    /// a type further outside, but any other type sees itself and what is in it.
    fn inside(&self, number: u32) -> From {
        let declared = &self.declared[number as usize];
        let is_alias = self.type_item(number).map(|ty| ty.kind == TypeKind::Alias);
        From {
            file: declared.file,
            around: match is_alias {
                Some(false) => Some(number),
                _ => declared.around,
            },
            besides: is_alias.unwrap_or(false).then_some(number),
        }
    }

    /// Follows other names for a type to the type itself.
    fn origin(&self, mut found: Found, budget: &Budget) -> Found {
        for _ in 0..MAX_STEPS {
            let Found::Type(number) = found else {
                return found;
            };
            match self.type_item(number) {
                Some(TypeItem {
                    kind: TypeKind::Alias,
                    backing: TypeCode::Named { path, .. },
                    ..
                }) => found = self.type_at(self.inside(number), path, budget),
                Some(TypeItem {
                    kind: TypeKind::Alias,
                    ..
                })
                | None => return Found::Unknown,
                Some(_) => return found,
            }
        }
        Found::Unknown
    }

    fn type_at(&self, from: From, path: &[Name], budget: &Budget) -> Found {
        let Some((first, others)) = path.split_first() else {
            return Found::Unknown;
        };
        let mut found = match others.is_empty() || *first != self.files[from.file as usize].stem {
            true => self.type_from(from, *first, budget),
            // The name of the module in front of another one means the module everywhere.
            false => match self.module_type(Place::File(from.file)) {
                Found::Unknown => self.type_from(from, *first, budget),
                module => module,
            },
        };
        for name in others {
            let next = budget.deeper(|| self.origin(found, budget));
            found = match next.unwrap_or(Found::Unknown) {
                Found::Type(around) => self.inner(around, *name),
                found => found,
            };
        }
        found
    }

    fn definition(&self, number: u32, budget: &Budget) -> Option<Definition> {
        let ty = self.type_item(number)?;
        let file = &self.files[self.declared[number as usize].file as usize];
        Some(Definition {
            parameters: ty.parameters.as_slice().into(),
            kind: ty.kind,
            backing: self.scope(self.inside(number), budget).ty(&ty.backing),
            file: file.path,
            is_builtin: file.is_builtin,
        })
    }

    fn scope<'s>(&'s self, from: From, budget: &'s Budget) -> Seen<'s> {
        Seen {
            project: self,
            from,
            budget,
        }
    }

    /// The type of a value. `None` if only its code says it.
    fn scheme(&self, number: u32, value: &Value, budget: &Budget) -> Option<Scheme> {
        let declared = &self.declared[number as usize];
        if let Some(annotation) = &value.annotation {
            let scope = self.scope(self.inside(number), budget);
            return Some(scope.scheme(annotation));
        }
        let around = declared.around.filter(|_| value.is_derived)?;
        let ty = self.type_item(around)?;
        let arguments = ty.parameters.iter().map(|name| Ty::Variable(*name));
        let this = Ty::Named {
            id: Id::Key(self.declared[around as usize].key),
            arguments: arguments.collect(),
        };
        let bool = self.automatic(Name::of("Bool"))?;
        let bool = Ty::Named {
            id: Id::Key(self.declared[bool as usize].key),
            arguments: [].into(),
        };
        (&*value.name.text == "is_eq")
            .then(|| Scheme::of(Ty::function(vec![this.clone(), this], bool)))
    }
}

/// The project as a place in it sees it.
struct Seen<'a> {
    project: &'a Project,
    from: From,
    budget: &'a Budget,
}

impl Scope for Seen<'_> {
    fn budget(&self) -> &Budget {
        self.budget
    }

    fn id(&self, ident: &Ident) -> Option<Id> {
        match self.project.files[self.from.file as usize].is_builtin {
            true => Some(Id::Outside),
            false => ident.mark.key.map(Id::Key),
        }
    }

    fn named(&self, path: &[Name], arguments: Vec<Ty>) -> Ty {
        match self.project.type_at(self.from, path, self.budget) {
            Found::Outside => Ty::Outside,
            Found::Unknown => Ty::Unknown,
            Found::Type(number) => {
                let Some(ty) = self.project.type_item(number) else {
                    return Ty::Unknown;
                };
                if ty.kind != TypeKind::Alias {
                    return Ty::Named {
                        id: Id::Key(self.project.declared[number as usize].key),
                        arguments: arguments.into(),
                    };
                }
                let inside = self.project.scope(self.project.inside(number), self.budget);
                let backing = inside.ty(&ty.backing);
                match ty.parameters.is_empty() {
                    true => backing,
                    false => {
                        let values = values(&ty.parameters, &arguments, self.budget);
                        backing.with(&values, self.budget)
                    }
                }
            }
        }
    }

    fn where_set(&self, path: &[Name]) -> Option<WhereSet> {
        let (name, types) = path.split_last()?;
        let found = match types {
            [] => {
                let found = self
                    .project
                    .declared(self.from, Space::Where, *name, self.budget);
                found.ok()??
            }
            types => {
                let around = self.project.type_at(self.from, types, self.budget);
                let Found::Type(around) = self.project.origin(around, self.budget) else {
                    return None;
                };
                self.project
                    .entry(Around::Type(around), Space::Where, *name)?
            }
        };
        let Item::Where(alias) = &self.project.declared[found as usize].item else {
            return None;
        };
        let inside = self.project.scope(self.project.inside(found), self.budget);
        let required = self.budget.deeper(|| inside.required(&alias.wheres))?;
        Some(WhereSet {
            key: self.project.declared[found as usize].key,
            variable: alias.variable,
            parameters: alias.parameters.as_slice().into(),
            required: required.into(),
        })
    }
}

// ---- answers ----

impl Project {
    fn type_answer(&self, found: Found) -> TypeAnswer {
        match found {
            Found::Type(number) => {
                let declared = &self.declared[number as usize];
                TypeAnswer::Declared {
                    key: declared.key,
                    is_builtin: self.files[declared.file as usize].is_builtin,
                    is_alias: self
                        .type_item(number)
                        .is_some_and(|ty| ty.kind == TypeKind::Alias),
                }
            }
            Found::Outside => TypeAnswer::Outside,
            Found::Unknown => TypeAnswer::Unknown,
        }
    }

    fn value_answer(&self, number: u32, budget: &Budget) -> ValueAnswer {
        let declared = &self.declared[number as usize];
        let Item::Value(value) = &declared.item else {
            return ValueAnswer::Unknown;
        };
        ValueAnswer::Declared {
            key: declared.key,
            is_builtin: self.files[declared.file as usize].is_builtin,
            scheme: self.scheme(number, value, budget),
        }
    }

    /// `None` if nothing is called like this.
    fn member(&self, around: u32, name: Name, budget: &Budget) -> Option<ValueAnswer> {
        let file = self.declared[around as usize].file;
        match self
            .by_name
            .get(&(Around::Type(around), Space::Value, name))
        {
            Some(entry) if entry.is_alone => Some(self.value_answer(entry.first, budget)),
            Some(_) => Some(ValueAnswer::Unknown),
            None => self
                .is_uncertain(file, name)
                .then_some(ValueAnswer::Unknown),
        }
    }

    /// The same for a type that can have another name.
    fn member_of(&self, around: Found, name: Name, budget: &Budget) -> Option<ValueAnswer> {
        match self.origin(around, budget) {
            Found::Type(around) => self.member(around, name, budget),
            Found::Outside => Some(ValueAnswer::Outside),
            Found::Unknown => Some(ValueAnswer::Unknown),
        }
    }

    /// The value that `Module.Type.name` in another file means for the compiler if the top of the
    /// file of the module has a `Type.name` too. The documentation says that others do not see it.
    fn at_the_top(&self, from: u32, of: u32, name: Name, budget: &Budget) -> Option<Key> {
        let file = self.declared[of as usize].file;
        if file == from || self.files[file as usize].is_builtin {
            return None;
        }
        let mut path = Vec::new();
        let mut inner = of;
        while let Some(around) = self.declared[inner as usize].around {
            if !budget.spend(1) {
                return None;
            }
            path.push(self.declared[inner as usize].item.ident().name());
            inner = around;
        }
        let mut found = self.entry(Around::File(file), Space::Type, path.pop()?)?;
        for name in path.into_iter().rev() {
            let Found::Type(around) = self.origin(Found::Type(found), budget) else {
                return None;
            };
            found = self.entry(Around::Type(around), Space::Type, name)?;
        }
        key_of(&self.member_of(Found::Type(found), name, budget)?)
    }

    fn value(&self, from: From, name: Name, budget: &Budget) -> Option<ValueAnswer> {
        match self.declared(from, Space::Value, name, budget) {
            // Before the declaration the name means what the import has.
            Ok(Some(found))
                if self.declared[found as usize].around.is_none()
                    && self.imported.contains_key(&(from.file, name)) =>
            {
                return Some(ValueAnswer::Unknown);
            }
            Ok(Some(found)) => return Some(self.value_answer(found, budget)),
            Ok(None) => {}
            Err(()) => return Some(ValueAnswer::Unknown),
        }
        let imports = self.imported.get(&(from.file, name))?;
        if !budget.spend(imports.len()) {
            return None;
        }
        let file = &self.files[from.file as usize];
        let mut places = imports
            .iter()
            .map(|position| file.imported[*position as usize].last());
        let first = places.next()?;
        Some(match first.filter(|_| places.all(|place| place == first)) {
            Some(Found::Type(around)) => self
                .member(*around, name, budget)
                .unwrap_or(ValueAnswer::Unknown),
            Some(Found::Outside) => ValueAnswer::Outside,
            _ => ValueAnswer::Unknown,
        })
    }

    /// A place in a file and a type in it.
    fn place(&self, file: Name, around: Option<Key>) -> Option<From> {
        let around = match around {
            Some(key) => Some(*self.by_key.get(&key)?),
            None => None,
        };
        Some(From {
            file: *self.numbers.get(&file)?,
            around,
            besides: None,
        })
    }

    fn import(&self, file: &File, number: usize) -> Option<ImportAnswer> {
        let types = file.imported.get(number)?;
        let shorthand = match &file.imports.get(number)?.root {
            Root::Shorthand(name) => {
                let name = Name::of(name);
                let owner = file.owner.map(|owner| &self.files[owner as usize]);
                let mut found = owner
                    .iter()
                    .flat_map(|owner| &owner.shorthands)
                    .filter(|(shorthand, _)| *shorthand == name);
                match (found.next(), found.next()) {
                    (Some((_, key)), None) => Some(*key),
                    _ => None,
                }
            }
            _ => None,
        };
        Some(ImportAnswer {
            shorthand,
            types: types.iter().map(|found| self.type_answer(*found)).collect(),
        })
    }

    fn known(&self, file: u32, name: Name, sort: Sort) -> KnownAnswer {
        let is_certain = sort == Sort::Method
            && self.files[file as usize].is_closed
            && !self.required.contains(&name)
            && !self.broken.contains(&name);
        let member = self.members.get(&name).filter(|_| is_certain);
        let only = member
            .filter(|entry| entry.is_alone)
            .map(|entry| &self.declared[entry.first as usize])
            .filter(|declared| !self.files[declared.file as usize].is_builtin);
        let is_known = self.known.contains(&(sort, name));
        KnownAnswer {
            // Code that cannot be read could declare it.
            exists: is_known || !self.is_whole || self.broken.contains(&name),
            only: only.map(|declared| declared.key),
        }
    }

    /// The type that the platform requires for a value of an app. A type that only the app knows
    /// is a variable with the name that the platform gives it.
    fn required(&self, app: u32, name: Name, budget: &Budget) -> Option<Ty> {
        let platform = self.files[app as usize].platform?;
        let all = &self.files[platform as usize].requires;
        if !budget.spend(all.len()) {
            return None;
        }
        let requirement = all.iter().find(|requirement| requirement.name == name)?;
        let declared = self.entry(Around::File(platform), Space::Value, name)?;
        let Item::Value(value) = &self.declared[declared as usize].item else {
            return None;
        };
        let ty = self.scheme(declared, value, budget)?.ty;
        // The variables of this requirement, and the names of all types.
        let types = all.iter().flat_map(|requirement| &requirement.types);
        let names = types.map(|(_, ty)| (*ty, *ty));
        let known = names.chain(requirement.types.iter().copied());
        let known = known.take_while(|_| budget.spend(1));
        let known: Values = known.map(|(name, ty)| (name, Ty::Variable(ty))).collect();
        Some(ty.with(&known, budget))
    }

    pub(crate) fn answer(&self, question: &Question, budget: &Budget) -> Option<Answer<'_>> {
        let file = |path: &Name| self.numbers.get(path).copied();
        Some(match question {
            Question::File(path) => {
                let file = &self.files[file(path)? as usize];
                Answer::File(FileAnswer {
                    module: file.key,
                    keys: &file.keys,
                })
            }
            Question::Type { file, around, name } => {
                let from = self.place(*file, *around)?;
                Answer::Type(self.type_answer(self.type_from(from, *name, budget)))
            }
            Question::InnerType { of, name } => {
                let around = Found::Type(*self.by_key.get(of)?);
                let found = match self.origin(around, budget) {
                    Found::Type(around) => self.inner(around, *name),
                    found => found,
                };
                Answer::Type(self.type_answer(found))
            }
            Question::Definition(key) => {
                Answer::Definition(self.definition(*self.by_key.get(key)?, budget)?)
            }
            Question::Value { file, around, name } => {
                Answer::Value(self.value(self.place(*file, *around)?, *name, budget)?)
            }
            Question::Member { of, name } => {
                let around = Found::Type(*self.by_key.get(of)?);
                Answer::Value(self.member_of(around, *name, budget)?)
            }
            Question::Behind {
                file: path,
                of,
                name,
            } => {
                let of = *self.by_key.get(of)?;
                let own = self.member_of(Found::Type(of), *name, budget);
                match self.at_the_top(file(path)?, of, *name, budget) {
                    Some(other) if own.as_ref().and_then(key_of) != Some(other) => {
                        Answer::Type(TypeAnswer::Unknown)
                    }
                    _ => Answer::Value(own?),
                }
            }
            Question::Where { file, around, path } => {
                let from = self.place(*file, *around)?;
                Answer::Where(self.scope(from, budget).where_set(path)?)
            }
            Question::Import { file: path, number } => {
                let file = &self.files[file(path)? as usize];
                Answer::Import(self.import(file, *number as usize)?)
            }
            Question::Exposed { file: path, name } => {
                let file = &self.files[file(path)? as usize];
                if !budget.spend(file.exposes.len()) {
                    return None;
                }
                let place = file.exposes.iter().find(|(exposed, _)| exposed == name);
                Answer::Type(self.type_answer(self.module_type(place?.1)))
            }
            Question::Required { file: path, name } => {
                Answer::Required(self.required(file(path)?, *name, budget)?)
            }
            Question::Builtin(name) => Answer::Type(
                self.type_answer(self.automatic(*name).map_or(Found::Unknown, Found::Type)),
            ),
            Question::Known {
                file: path,
                name,
                sort,
            } => Answer::Known(self.known(file(path)?, *name, *sort)),
        })
    }
}
