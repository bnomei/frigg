//! Project-wide lookup for Roc declarations, imports, type members and platform requirements.

use frigg_scip::{Budget, Key, Name, Source, Suffix, Symbols, written};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{
    Annotation, Facts, HeaderKind, Ident, Import, Item, Requirement, Root, TypeCode, TypeItem,
    TypeKind, Value, WhereCode, name_all,
};
use crate::library;
use crate::modules::{Modules, Place};
use crate::types::{Definition, Id, Scheme, Scope, Ty, Values, WhereSet, values};

/// Bounds alias traversal, including cycles.
const MAX_STEPS: usize = 64;

frigg_scip::stored! {
    /// Identical names can coexist in separate namespaces.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Space { Value, Type, Where }

    /// Expected kind for an unresolved reference.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Sort { Value, Method, Field, Tag, Type }

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        File(Name),
        /// Search the enclosing types and file scope.
        Type { file: Name, around: Option<Key>, name: Name },
        /// `module` supplies the importing file and qualifier for `Module.Type`.
        InnerType { of: Key, name: Name, module: Option<(Name, Name)> },
        /// A type exposed by an explicitly imported dotted module.
        DottedType { file: Name, path: Vec<Name> },
        /// An exported top-level value, not a method on a type.
        DottedValue { file: Name, path: Vec<Name> },
        Definition(Key),
        Value { file: Name, around: Option<Key>, name: Name },
        Member { of: Key, name: Name },
        /// Qualified value access. An ambiguous qualifier yields `TypeAnswer::Unknown`.
        Behind { file: Name, of: Key, name: Name },
        /// Named `where` constraint.
        Where { file: Name, around: Option<Key>, path: Vec<Name> },
        /// Import by source order, not byte offset.
        Import { file: Name, number: u32 },
        /// Module exposed by the file header.
        Exposed { file: Name, name: Name },
        /// A module header names its own top-level declarations, not imports.
        Export { file: Name, space: Space, name: Name },
        /// Platform-required type of an app value.
        Required { file: Name, name: Name },
        /// Built-in lookup ignores shadowing.
        Builtin(Name),
        /// Includes possible declarations in unreadable code.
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
        Declared { key: Key, is_builtin: bool, is_derived: bool, scheme: Option<Scheme> },
        Outside,
        Unknown,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct FileAnswer<'p> {
        pub module: Key,
        /// Symbol keys in [`name_all`] order.
        pub keys: &'p [(Name, Key)],
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct ImportAnswer {
        pub shorthand: Option<Key>,
        /// Module type followed by imported nested types.
        pub types: Vec<TypeAnswer>,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct KnownAnswer {
        pub exists: bool,
        /// Unique method target independent of receiver type.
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
        Export(Key),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Around {
    File(u32),
    Type(u32),
}

/// Lexical context for name lookup.
#[derive(Debug, Clone, Copy)]
struct From {
    file: u32,
    /// Enclosing type's `.{ }` block.
    around: Option<u32>,
    /// Exclude this declaration when resolving a self-shadowing alias.
    besides: Option<u32>,
}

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
    /// Package-relative module paths from older Roc. Conflicting imports have no target.
    dotted: FxHashMap<Vec<Name>, Option<u32>>,
    exports: FxHashSet<Name>,
    /// Module type and nested types for each import path.
    imported: Vec<Vec<Found>>,
    exposes: Vec<(Name, Place)>,
    /// Entry point if package ownership is unambiguous.
    owner: Option<u32>,
    platform: Option<u32>,
    requires: Vec<Requirement>,
    /// The symbols of the shorthands in the header.
    shorthands: Vec<(Name, Key)>,
    broken: Vec<Name>,
    /// False when some declarations may be missing.
    is_whole: bool,
    is_builtin: bool,
    is_closed: bool,
}

struct Declared {
    key: Key,
    file: u32,
    around: Option<u32>,
    /// Nested declarations have separate entries.
    item: Item,
}

/// First declaration and whether the name is unique in its namespace.
#[derive(Debug, Clone, Copy)]
struct Entry {
    first: u32,
    is_alone: bool,
}

/// Answers cross-file queries from declaration facts, without inferring function bodies.
pub struct Project {
    files: Vec<File>,
    numbers: FxHashMap<Name, u32>,
    declared: Vec<Declared>,
    by_key: FxHashMap<Key, u32>,
    by_name: FxHashMap<(Around, Space, Name), Entry>,
    /// Import indices by file and introduced name.
    imported: FxHashMap<(u32, Name), Vec<u32>>,
    known: FxHashSet<(Sort, Name)>,
    /// Member names across all types, including built-ins.
    members: FxHashMap<Name, Entry>,
    /// Function-local members and `where` requirements can hide a competing method.
    required: FxHashSet<Name>,
    /// Potential declarations from parse errors across all files.
    broken: FxHashSet<Name>,
    /// False if any file has incomplete declarations.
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
            let file = &mut project.files[number];
            file.owner = match modules.owners(number as u32) {
                [owner] => Some(*owner),
                _ => None,
            };
            for import in imports {
                let mut place = modules.import(number as u32, import);
                if let Some(path) = import.dotted_path(budget) {
                    let target = modules.dotted(number as u32, file.owner, import, place);
                    let entry = file.dotted.entry(path.collect()).or_insert(target);
                    if *entry != target {
                        *entry = None;
                    }
                    if import.nested.is_empty()
                        && let Some(target) = target
                    {
                        place = Place::File(target);
                    }
                }
                file.places.push(place);
            }
            project.files[number].platform = modules.platform(number as u32);
            if let Some(header) = source
                .facts
                .as_ref()
                .and_then(|facts| facts.header.as_ref())
            {
                for name in &header.exposes {
                    if header.kind == HeaderKind::Module {
                        project.files[number].exports.insert(Name::of(name));
                    } else {
                        let place = modules.exposed(number as u32, name);
                        project.files[number].exposes.push((Name::of(name), place));
                    }
                }
            }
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
            dotted: FxHashMap::default(),
            exports: FxHashSet::default(),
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

    fn follow_imports(&mut self, budget: &Budget) {
        for number in 0..self.files.len() {
            let file = &self.files[number];
            let mut imported = Vec::with_capacity(file.imports.len());
            let mut names = Vec::new();
            let mut exposed = FxHashSet::default();
            for (position, (import, place)) in file.imports.iter().zip(&file.places).enumerate() {
                if !budget.spend(4 + import.nested.len() + import.exposing.len()) {
                    return;
                }
                let mut found = vec![self.module_type(*place)];
                for name in &import.nested {
                    let next = match found.last() {
                        Some(Found::Type(around)) => self.inner(*around, *name, None),
                        Some(Found::Outside) => Found::Outside,
                        _ => Found::Unknown,
                    };
                    found.push(next);
                }
                imported.push(found);
                names.push((import.name, position));
                names.extend(import.exposing.iter().map(|name| (*name, position)));
                if !import.nested.is_empty()
                    && import.dotted.is_some()
                    && import.exposing.contains(&import.name)
                {
                    exposed.insert(import.name);
                }
            }
            for (name, position) in names {
                // With `import Wire` and `import Net.Wire exposing [Wire]`, the
                // bare type is the explicit exposure. `Wire.send` still uses the
                // package module through `dotted`, not the neighboring wrapper.
                let import = &file.imports[position];
                if import.nested.is_empty()
                    && import.dotted.is_some()
                    && import.exposing.is_empty()
                    && exposed.contains(&name)
                    && file.dotted.get(&[name][..]).is_some_and(Option::is_some)
                {
                    continue;
                }
                let entry = self.imported.entry((number as u32, name));
                entry.or_default().push(position as u32);
            }
            self.files[number].imported = imported;
        }
    }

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

// ---- lexical lookup ----

impl Project {
    /// Returns only unambiguous declarations.
    fn entry(&self, around: Around, space: Space, name: Name) -> Option<u32> {
        let entry = self.by_name.get(&(around, space, name))?;
        entry.is_alone.then_some(entry.first)
    }

    /// An unreadable declaration can shadow an otherwise visible name.
    fn is_uncertain(&self, file: u32, name: Name) -> bool {
        let file = &self.files[file as usize];
        !file.is_whole || file.broken.binary_search(&name).is_ok()
    }

    /// Search lexical scopes before imports. `Err` means a declaration cannot be ruled out.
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
            // A type's own name takes precedence over a nested type of the same name.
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
                let import = &file.imports[position];
                let last = file.imported[position].last().copied();
                let last = last.unwrap_or(Found::Unknown);
                // `import Net.Wire` alone does not expose a top-level `Wire`.
                if import.name == name
                    && (last != Found::Unknown
                        || !budget.spend(import.exposing.len())
                        || !import.exposing.contains(&name))
                {
                    return last;
                }
                let export = self.imported_export(from.file, import, name, Space::Type, budget);
                match last {
                    Found::Type(around) => self.inner(around, name, export),
                    Found::Unknown => export.map_or(Found::Unknown, Found::Type),
                    Found::Outside => Found::Outside,
                }
            });
            let first = found.next().unwrap_or(Found::Unknown);
            return match found.all(|found| found == first) {
                true => first,
                false => Found::Unknown,
            };
        }
        // Module type members are visible throughout the file.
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

    fn automatic(&self, name: Name) -> Option<u32> {
        let is_hidden = |hidden: &&str| Name::of(hidden) == name;
        match library::HIDDEN.iter().any(is_hidden) {
            true => None,
            false => self.entry(Around::File(self.builtin?), Space::Type, name),
        }
    }

    /// Nested types take precedence over a legacy module's top-level exports.
    fn inner(&self, around: u32, name: Name, export: Option<u32>) -> Found {
        if let Some(entry) = self.by_name.get(&(Around::Type(around), Space::Type, name)) {
            return match entry.is_alone {
                true => Found::Type(entry.first),
                false => Found::Unknown,
            };
        }
        let declared = &self.declared[around as usize];
        let file = &self.files[declared.file as usize];
        if declared.around.is_some() || declared.item.ident().name() != file.stem {
            return Found::Unknown;
        }
        // `Module.Module` can also denote the module type itself.
        if name == file.stem {
            return Found::Type(around);
        }
        // A local alias and the explicit import must lead to the same module.
        export
            .filter(|number| self.declared[*number as usize].file == declared.file)
            .map_or(Found::Unknown, Found::Type)
    }

    fn type_item(&self, number: u32) -> Option<&TypeItem> {
        match &self.declared[number as usize].item {
            Item::Type(ty) => Some(ty),
            _ => None,
        }
    }

    /// `Color : Color` aliases an outer type; other type bodies can refer to themselves.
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

    /// Follows aliases to the underlying type.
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

    fn imported_export(
        &self,
        file: u32,
        import: &Import,
        name: Name,
        space: Space,
        budget: &Budget,
    ) -> Option<u32> {
        let path: Vec<_> = import.dotted_path(budget)?.chain([name]).collect();
        self.dotted(file, &path, space, budget)
    }

    fn dotted(&self, file: u32, path: &[Name], space: Space, budget: &Budget) -> Option<u32> {
        let (name, module) = path.split_last()?;
        if !budget.spend(path.len()) {
            return None;
        }
        let source = &self.files[file as usize];
        let target = match source.dotted.get(module) {
            Some(target) => (*target)?,
            // Inline tests can qualify a public value with their own module name.
            None if space == Space::Value
                && module == [source.stem]
                && !self.imported.contains_key(&(file, source.stem)) =>
            {
                file
            }
            None => return None,
        };
        self.export(target, space, *name)
    }

    fn export(&self, file: u32, space: Space, name: Name) -> Option<u32> {
        if !self.files[file as usize].exports.contains(&name) || self.is_uncertain(file, name) {
            return None;
        }
        self.entry(Around::File(file), space, name)
    }

    fn type_at(&self, from: From, path: &[Name], budget: &Budget) -> Found {
        let Some((first, others)) = path.split_first() else {
            return Found::Unknown;
        };
        let mut found = match others.is_empty() || *first != self.files[from.file as usize].stem {
            true => self.type_from(from, *first, budget),
            // In a qualified type path the module name takes precedence.
            false => match self.module_type(Place::File(from.file)) {
                // `Wire : Wire.Wire` can refer to the imported module, not the alias itself.
                Found::Type(ty) if Some(ty) == from.besides => self.type_from(from, *first, budget),
                Found::Unknown => self.type_from(from, *first, budget),
                module => module,
            },
        };
        if found == Found::Unknown && path.len() >= 3 {
            return self
                .dotted(from.file, path, Space::Type, budget)
                .map_or(Found::Unknown, Found::Type);
        }
        let export = match others {
            [_] => self.dotted(from.file, path, Space::Type, budget),
            _ => None,
        };
        for name in others {
            let next = budget.deeper(|| self.origin(found, budget));
            found = match next.unwrap_or(Found::Unknown) {
                Found::Type(around) => self.inner(around, *name, export),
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

    /// Return an annotated or derived type without inferring from the body.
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

/// Project lookup scoped to one declaration.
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
            is_derived: value.is_derived,
            scheme: self.scheme(number, value, budget),
        }
    }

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

    fn member_of(&self, around: Found, name: Name, budget: &Budget) -> Option<ValueAnswer> {
        match self.origin(around, budget) {
            Found::Type(around) => self.member(around, name, budget),
            Found::Outside => Some(ValueAnswer::Outside),
            Found::Unknown => Some(ValueAnswer::Unknown),
        }
    }

    /// In cross-file `Module.Type.name` expressions the compiler can prefer a top-level
    /// `Type` over the nested type, despite the documented visibility rules.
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
            // Before a local declaration, the same name may refer to an import.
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
            // Legacy modules export top-level values, not members of a module type.
            // Every import exposing this name must lead to the same declaration.
            Some(Found::Unknown) => {
                let mut values = imports.iter().map(|position| {
                    let import = &file.imports[*position as usize];
                    self.imported_export(from.file, import, name, Space::Value, budget)
                });
                match values.next()? {
                    Some(value) if values.all(|other| other == Some(value)) => {
                        self.value_answer(value, budget)
                    }
                    _ => ValueAnswer::Unknown,
                }
            }
            None => ValueAnswer::Unknown,
        })
    }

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

    /// A possible declaration keeps a reference open. Linking by method name
    /// alone requires a unique target and no unaccounted-for dependencies.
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
            // Parse errors may hide a declaration.
            exists: is_known || !self.is_whole || self.broken.contains(&name),
            only: only.map(|declared| declared.key),
        }
    }

    /// Platform requirements represent app-defined types as named variables.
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
            Question::DottedType {
                file: path,
                path: names,
            } => {
                let number = self.dotted(file(path)?, names, Space::Type, budget)?;
                Answer::Type(self.type_answer(Found::Type(number)))
            }
            Question::DottedValue {
                file: path,
                path: names,
            } => {
                let number = self.dotted(file(path)?, names, Space::Value, budget)?;
                Answer::Value(self.value_answer(number, budget))
            }
            Question::InnerType { of, name, module } => {
                let around = Found::Type(*self.by_key.get(of)?);
                let export = module.and_then(|(path, prefix)| {
                    self.dotted(file(&path)?, &[prefix, *name], Space::Type, budget)
                });
                let found = match self.origin(around, budget) {
                    Found::Type(around) => self.inner(around, *name, export),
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
            Question::Export {
                file: path,
                space,
                name,
            } => {
                let number = self.export(file(path)?, *space, *name)?;
                Answer::Export(self.declared[number as usize].key)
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
