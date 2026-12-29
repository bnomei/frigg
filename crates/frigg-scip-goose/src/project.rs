//! The files put together, and what one file can ask about the others.

use std::hash::BuildHasher;
use std::rc::Rc;

use frigg_scip::{Budget, Key, Name, Source, Suffix, Symbols, stored, written};
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};

use crate::builtins;
use crate::calls::{Call, Choice, Rival, choose, passed};
use crate::facts::{self, Called, Facts, Gives, Item, ItemKind, Path, Written as Spelled};
use crate::programs::{FileNumber, Imported, LIBRARY, Programs, Unknown};
use crate::types::{Named, Type};

stored! {
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        /// What the file with this path declares.
        File(Name),
        Namespace { file: Name, name: Name },
        /// A struct, enum or alias.
        Type { file: Name, within: Within, name: Name },
        /// A variable outside of functions.
        Variable { file: Name, within: Within, name: Name },
        Functions { file: Name, within: Within, name: Name },
        /// A field of a struct or of a variant, or a variant of an enum.
        Member { of: Key, name: Name },
        /// The only field or variant with this name that the file can mean.
        AnyMember { file: Name, is_variant: bool, name: Name },
        /// Whether the repository can declare the name in any of its programs. Without a namespace, it
        /// counts in all of them.
        Declared { file: Name, space: Space, namespace: Option<Name>, name: Name },
    }

    /// What a name is declared as.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Space {
        Namespaces,
        Types,
        Variables,
        Functions,
        Fields,
        Variants,
    }

    /// The namespaces in which a name is looked for, one after the other. The first one that has
    /// it counts, and the others are not looked at.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Within {
        /// That of the type before the dot in `x.f()`, or `None` for `f()`.
        pub receiver: Option<Name>,
        /// Whether nobody knows the type before the dot. Then every namespace counts.
        pub anywhere: bool,
        pub own: Option<Name>,
        /// Outside of all namespaces.
        pub is_global: bool,
    }
}

written! {
    #[derive(Clone)]
    pub enum Answer<'p> {
        File(&'p FileInfo),
        Namespace(&'p NamespaceInfo),
        Type(&'p TypeInfo),
        Variable(&'p VariableInfo),
        Functions(Rc<Functions<'p>>),
        Member(&'p MemberInfo),
        /// It could be something that the project declares, but it is not certain what.
        Unclear,
        /// Nothing has the name, but a file is missing that could declare it.
        Missing,
    }

    pub struct FileInfo {
        pub key: Key,
        /// What the file declares, in the order of the text.
        pub declared: Vec<Declared>,
        pub imports: Vec<Import>,
    }

    #[derive(Debug, Clone, Copy)]
    pub struct Declared {
        pub key: Key,
        /// The type of a field or variable, if the project declares it.
        pub ty: Option<Key>,
    }

    #[derive(Debug, Clone, Copy)]
    pub enum Import {
        File(Key),
        Outside,
        Unclear,
    }

    pub struct NamespaceInfo {
        pub key: Key,
        pub is_outside: bool,
    }

    pub struct TypeInfo {
        pub key: Key,
        pub is_outside: bool,
        pub parameters: u32,
        /// The type itself, with its type parameters as arguments, or what an alias stands for.
        pub ty: Type,
    }

    pub struct VariableInfo {
        pub key: Key,
        pub is_outside: bool,
        pub ty: Type,
    }

    pub struct MemberInfo {
        pub key: Key,
        pub is_outside: bool,
        /// With the type parameters of the struct or enum.
        pub ty: Type,
    }

    pub struct Functions<'p> {
        pub all: Vec<Overload<'p>>,
        /// Whether code that nobody knows can have more of them.
        pub has_more: bool,
    }

    pub struct Overload<'p> {
        pub function: &'p FunctionInfo,
        /// Whether every program that has the file and any of the functions has this one.
        pub is_everywhere: bool,
    }

    pub struct FunctionInfo {
        pub key: Key,
        pub is_outside: bool,
        /// The namespace that declares it. It counts only for some types if that is not known.
        pub namespace: Name,
        pub signature: Signature,
    }

    /// What a call has to know about a function.
    #[derive(Debug, Default)]
    pub struct Signature {
        pub type_parameters: Vec<TypeParameter>,
        pub parameters: Vec<Parameter>,
        /// Empty if there are none, or if they are not known.
        pub results: Vec<Type>,
    }

    #[derive(Debug)]
    pub struct TypeParameter {
        pub is_integer: bool,
        /// If it stands for a function: what that function gets, if this is known.
        pub receives: Option<Vec<Type>>,
    }

    #[derive(Debug)]
    pub struct Parameter {
        /// Every type can be given if there is none.
        pub ty: Option<Type>,
        pub has_default: bool,
    }
}

/// Something with a name outside of functions.
#[derive(Debug, Clone, Copy)]
struct Entry {
    file: FileNumber,
    /// Its position in the list for the space.
    number: u32,
    /// The entry point is only there if its file is the root of the program.
    is_main: bool,
}

/// What a file sees under a name.
struct Seen {
    /// Positions, and whether every program that has any of them has this one.
    all: Vec<(u32, bool)>,
    /// Whether other names that nobody knows could hide these.
    is_first: bool,
    /// Whether the repository has the name, but not where the file could see it.
    is_elsewhere: bool,
    /// Whether broken code of a program can have it.
    is_damaged: bool,
    /// Whether the library has it in a file that no program loads itself.
    is_in_library: bool,
}

pub struct Project {
    programs: Programs,
    library_files: usize,
    files: FxHashMap<Name, (FileNumber, Option<FileInfo>)>,
    entries: FxHashMap<(Space, Name, Name), Vec<Entry>>,
    /// The namespaces that have a function with this name.
    namespaces_of: FxHashMap<Name, Vec<Name>>,
    types: Vec<TypeInfo>,
    variables: Vec<VariableInfo>,
    functions: Vec<FunctionInfo>,
    /// The parameters of every function as they are written.
    written: Vec<u64>,
    members: FxHashMap<(Key, Name), MemberInfo>,
    /// Files and types of all fields or variants with a name.
    members_by_name: FxHashMap<(bool, Name), Vec<(FileNumber, Key)>>,
    /// Files with broken code that could declare a name.
    damaged: FxHashMap<Name, Vec<FileNumber>>,
    /// What the repository declares, in all namespaces.
    declared: FxHashSet<(Space, Name)>,
    /// Whether nobody knows what a file of the repository declares.
    is_unread: bool,
    /// Files that declare something in a namespace, and which of these belong together.
    namespaces: FxHashMap<Name, Vec<(FileNumber, NamespaceInfo)>>,
}

/// The namespace of a name in a declaration, and of the names inside of it.
fn namespace_of<'a>(facts: &'a Facts, item: &'a Item) -> &'a str {
    item.namespace.as_deref().unwrap_or(&facts.namespace)
}

impl Within {
    /// Where a name without a namespace is looked for by code in `namespace`.
    pub fn from(namespace: &str) -> Self {
        Self {
            receiver: None,
            anywhere: false,
            own: (!namespace.is_empty()).then(|| Name::of(namespace)),
            is_global: true,
        }
    }

    /// Where `namespace::name` is looked for, or `::name` if it is empty.
    pub fn only(namespace: &str) -> Self {
        Self {
            is_global: namespace.is_empty(),
            ..Self::from(namespace)
        }
    }

    /// Looks for a function first where the type before the dot in `x.f()` is declared. False if
    /// nobody knows where that is.
    pub fn look_at(&mut self, receiver: &Type) -> bool {
        let of = match receiver.target() {
            Type::Named(named) => named,
            Type::Variant(variant) => &variant.of,
            Type::Unknown | Type::Parameter(_) | Type::Element(_) => return false,
            _ => return true,
        };
        self.receiver = Some(of.namespace).filter(|namespace| *namespace != Name::of(""));
        true
    }
}

impl Project {
    pub fn new(
        sources: &[Source<Facts>],
        library_files: usize,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Self {
        let mut project = Self {
            programs: Programs::new(sources, library_files, budget),
            library_files,
            files: FxHashMap::default(),
            entries: FxHashMap::default(),
            namespaces_of: FxHashMap::default(),
            types: Vec::new(),
            variables: Vec::new(),
            functions: Vec::new(),
            written: Vec::new(),
            members: FxHashMap::default(),
            members_by_name: FxHashMap::default(),
            damaged: FxHashMap::default(),
            declared: FxHashSet::default(),
            is_unread: false,
            namespaces: FxHashMap::default(),
        };
        project.name_all(sources, symbols, budget);
        project.group_namespaces(sources, symbols, budget);
        // Without a budget, not everything has a name, and nothing is linked anyway.
        if !budget.is_spent() {
            project.describe_all(sources, budget);
            project.add_types();
        }
        project
    }

    fn is_library(&self, file: FileNumber) -> bool {
        (file as usize) < self.library_files
    }

    /// Gives a key to everything, so that types can refer to what comes later.
    fn name_all(&mut self, sources: &[Source<Facts>], symbols: &mut Symbols, budget: &Budget) {
        let packages = [symbols.package("goose"), symbols.package("")];
        let mut file_keys = Vec::new();
        for (number, source) in sources.iter().enumerate() {
            let package = packages[usize::from(number >= self.library_files)];
            file_keys.push(symbols.share(package, Suffix::Namespace, &source.path));
        }
        for (number, source) in sources.iter().enumerate() {
            let path = Name::of(&source.path);
            let file = number as FileNumber;
            let is_outside = self.is_library(file);
            let Some(facts) = source.facts.as_ref().filter(|_| budget.spend(1)) else {
                if !is_outside {
                    self.files.insert(path, (file, None));
                    self.is_unread = true;
                }
                continue;
            };
            for name in facts.damaged.iter().filter(|_| budget.spend(1)) {
                self.damaged.entry(Name::of(name)).or_default().push(file);
            }
            let around = file_keys[number];
            let mut declared = Vec::new();
            for item in &facts.items {
                if !budget.spend(1) {
                    break;
                }
                let namespace = Name::of(namespace_of(facts, item));
                let suffix = match &item.kind {
                    ItemKind::Struct { .. } | ItemKind::Enum { .. } | ItemKind::Alias(_) => {
                        Suffix::Type
                    }
                    ItemKind::Function(_) => Suffix::Method,
                    ItemKind::Variable(_) => Suffix::Term,
                };
                let key = symbols.add(around, suffix, &item.name);
                declared.push(Declared { key, ty: None });
                let mut fields = |project: &mut Self, of: Key, fields: &[facts::Field]| {
                    for field in fields {
                        if !budget.spend(1) {
                            break;
                        }
                        let key = symbols.add(of, Suffix::Term, &field.name);
                        declared.push(Declared { key, ty: None });
                        project.add_member(file, false, of, &field.name, key);
                    }
                };
                let named = |parameters: u32, is_enum| TypeInfo {
                    key,
                    is_outside,
                    parameters,
                    ty: Type::named(Named {
                        key,
                        namespace,
                        is_enum,
                        is_outside,
                        is_variable: false,
                        arguments: (0..parameters.min(64)).map(Type::Parameter).collect(),
                    }),
                };
                let (space, number) = match &item.kind {
                    ItemKind::Struct {
                        parameters,
                        fields: all,
                    } => {
                        fields(self, key, all);
                        self.types.push(named(*parameters, false));
                        (Space::Types, self.types.len())
                    }
                    ItemKind::Enum {
                        parameters,
                        variants,
                    } => {
                        for variant in variants {
                            if !budget.spend(1) {
                                break;
                            }
                            let variant_key = symbols.add(key, Suffix::Type, &variant.name);
                            declared.push(Declared {
                                key: variant_key,
                                ty: None,
                            });
                            self.add_member(file, true, key, &variant.name, variant_key);
                            let mut fields = |project: &mut Self| {
                                for field in &variant.fields {
                                    if !budget.spend(1) {
                                        break;
                                    }
                                    let key = symbols.add(variant_key, Suffix::Term, &field.name);
                                    declared.push(Declared { key, ty: None });
                                    project.add_member(file, false, variant_key, &field.name, key);
                                }
                            };
                            fields(self);
                        }
                        self.types.push(named(*parameters, true));
                        (Space::Types, self.types.len())
                    }
                    ItemKind::Alias(_) => {
                        self.types.push(TypeInfo {
                            key,
                            is_outside,
                            parameters: 0,
                            ty: Type::Unknown,
                        });
                        (Space::Types, self.types.len())
                    }
                    ItemKind::Function(function) => {
                        let types = function.parameters.iter().map(|parameter| &parameter.ty);
                        let types = types.collect::<Vec<_>>();
                        self.written.push(FxBuildHasher.hash_one(types));
                        self.functions.push(FunctionInfo {
                            key,
                            is_outside,
                            namespace,
                            signature: Signature::default(),
                        });
                        let all = self.namespaces_of.entry(Name::of(&item.name)).or_default();
                        if all.last() != Some(&namespace) {
                            all.push(namespace);
                        }
                        (Space::Functions, self.functions.len())
                    }
                    ItemKind::Variable(_) => {
                        self.variables.push(VariableInfo {
                            key,
                            is_outside,
                            ty: Type::Unknown,
                        });
                        (Space::Variables, self.variables.len())
                    }
                };
                if !is_outside {
                    self.declared.insert((space, Name::of(&item.name)));
                }
                let entries = self.entries.entry((space, namespace, Name::of(&item.name)));
                entries.or_default().push(Entry {
                    file,
                    number: number as u32 - 1,
                    is_main: space == Space::Functions && &*item.name == "main",
                });
            }
            let imports = self.programs.imports[number]
                .iter()
                .map(|import| match import {
                    Imported::File(file) if self.is_library(*file) => Import::Outside,
                    Imported::File(file) => Import::File(file_keys[*file as usize]),
                    Imported::Outside => Import::Outside,
                    Imported::Missing | Imported::Unclear => Import::Unclear,
                });
            let info = FileInfo {
                key: around,
                declared,
                imports: imports.collect(),
            };
            if !is_outside {
                self.files.insert(path, (file, Some(info)));
            }
        }
        for namespaces in self.namespaces_of.values_mut() {
            namespaces.sort_unstable();
            namespaces.dedup();
        }
    }

    fn add_member(&mut self, file: FileNumber, is_variant: bool, of: Key, name: &str, key: Key) {
        let name = Name::of(name);
        let member = MemberInfo {
            key,
            is_outside: self.is_library(file),
            ty: Type::Unknown,
        };
        if !member.is_outside {
            let space = match is_variant {
                true => Space::Variants,
                false => Space::Fields,
            };
            self.declared.insert((space, name));
        }
        self.members.entry((of, name)).or_insert(member);
        let all = self.members_by_name.entry((is_variant, name)).or_default();
        all.push((file, of));
    }

    /// Two programs can have namespaces with the same name that have nothing to do with each other.
    fn group_namespaces(
        &mut self,
        sources: &[Source<Facts>],
        symbols: &mut Symbols,
        budget: &Budget,
    ) {
        let mut files = FxHashMap::<&str, Vec<FileNumber>>::default();
        let mut names = Vec::new();
        for (number, source) in sources.iter().enumerate() {
            let Some(facts) = &source.facts else {
                continue;
            };
            let written = facts
                .items
                .iter()
                .filter_map(|item| item.namespace.as_deref());
            for name in std::iter::once(&*facts.namespace).chain(written) {
                if name.is_empty() || !budget.spend(1) {
                    continue;
                }
                let files = files.entry(name).or_insert_with(|| {
                    names.push(name);
                    Vec::new()
                });
                if files.last() != Some(&(number as FileNumber)) {
                    files.push(number as FileNumber);
                }
            }
        }
        for name in names {
            let files = &files[name];
            // The first file of a group stands for it.
            let mut first_of_program = FxHashMap::default();
            let mut group = (0..files.len()).collect::<Vec<_>>();
            for (position, file) in files.iter().enumerate() {
                let programs = self.programs.of(*file);
                if !budget.spend(programs.len() + 1) {
                    return;
                }
                for program in programs {
                    let other = *first_of_program.entry(*program).or_insert(position);
                    let (one, other) = (first(&mut group, position), first(&mut group, other));
                    group[one.max(other)] = one.min(other);
                }
            }
            let infos = files.iter().enumerate().map(|(position, file)| {
                let start = files[first(&mut group, position)];
                let is_outside = self.is_library(start);
                let package = symbols.package(if is_outside { "goose" } else { "" });
                let around =
                    symbols.share(package, Suffix::Namespace, &sources[start as usize].path);
                let key = symbols.share(around, Suffix::Namespace, name);
                (*file, NamespaceInfo { key, is_outside })
            });
            let infos = infos.collect::<Vec<_>>();
            if infos.iter().any(|(_, info)| !info.is_outside) {
                self.declared.insert((Space::Namespaces, Name::of(name)));
            }
            self.namespaces.insert(Name::of(name), infos);
        }
    }

    /// Finds out the types in all declarations.
    fn describe_all(&mut self, sources: &[Source<Facts>], budget: &Budget) {
        let known = || {
            let facts = sources.iter().enumerate();
            facts.filter_map(|(file, source)| Some((file as FileNumber, source.facts.as_ref()?)))
        };
        // Aliases come first, because all others can use them. They can use each other in any
        // order, and a few rounds are enough for all that make sense.
        for _ in 0..4 {
            let mut number = 0;
            let mut has_more = false;
            for (file, facts) in known() {
                for item in &facts.items {
                    match &item.kind {
                        ItemKind::Struct { .. } | ItemKind::Enum { .. } => number += 1,
                        ItemKind::Alias(target) => {
                            if self.types[number].ty == Type::Unknown {
                                let namespace = namespace_of(facts, item);
                                let ty = self.ty(target, file, namespace, budget);
                                has_more |= ty == Type::Unknown;
                                self.types[number].ty = ty;
                            }
                            number += 1;
                        }
                        _ => {}
                    }
                }
            }
            if !has_more {
                break;
            }
        }
        let (mut types, mut functions) = (0, 0);
        for (file, facts) in known() {
            for item in &facts.items {
                let namespace = namespace_of(facts, item);
                let ty = |project: &Self, ty: &Spelled| project.ty(ty, file, namespace, budget);
                let fields = |project: &mut Self, of: Key, fields: &[facts::Field]| {
                    for field in fields {
                        let ty = ty(project, &field.ty);
                        if let Some(member) = project.members.get_mut(&(of, Name::of(&field.name)))
                        {
                            member.ty = ty;
                        }
                    }
                };
                match &item.kind {
                    ItemKind::Struct { fields: all, .. } => {
                        fields(self, self.types[types].key, all);
                        types += 1;
                    }
                    ItemKind::Enum { variants, .. } => {
                        let of = self.types[types].key;
                        for variant in variants {
                            let key = self
                                .members
                                .get(&(of, Name::of(&variant.name)))
                                .map(|member| member.key);
                            if let Some(key) = key {
                                fields(self, key, &variant.fields);
                            }
                        }
                        types += 1;
                    }
                    ItemKind::Alias(_) => types += 1,
                    ItemKind::Function(function) => {
                        let all =
                            |types: &[Spelled]| types.iter().map(|one| ty(self, one)).collect();
                        let type_parameters = function.type_parameters.iter();
                        let type_parameters = type_parameters.map(|parameter| TypeParameter {
                            is_integer: parameter.is_integer,
                            receives: None,
                        });
                        let parameters = function.parameters.iter().map(|parameter| Parameter {
                            ty: parameter.ty.as_ref().map(|one| ty(self, one)),
                            has_default: parameter.has_default,
                        });
                        self.functions[functions].signature = Signature {
                            type_parameters: type_parameters.collect(),
                            parameters: parameters.collect(),
                            results: all(&function.results),
                        };
                        functions += 1;
                    }
                    ItemKind::Variable(_) => {}
                }
            }
        }
        // A function can pass on what another one passes to it, and that one too.
        for _ in 0..4 {
            let mut functions = 0;
            let mut has_changed = false;
            for (file, facts) in known() {
                for item in &facts.items {
                    let ItemKind::Function(function) = &item.kind else {
                        continue;
                    };
                    let namespace = namespace_of(facts, item);
                    for (number, parameter) in function.type_parameters.iter().enumerate() {
                        let all = parameter.receives.as_ref().map(|all| {
                            let all = all.iter();
                            let all = all.map(|all| self.one_type(all, file, namespace, budget));
                            all.collect::<Vec<_>>()
                        });
                        let before = &mut self.functions[functions].signature.type_parameters;
                        has_changed |= before[number].receives != all;
                        before[number].receives = all;
                    }
                    functions += 1;
                }
            }
            if !has_changed {
                break;
            }
        }
        // These can have the type of what a function returns.
        let mut variables = 0;
        for (file, facts) in known() {
            for item in &facts.items {
                if let ItemKind::Variable(ty) = &item.kind {
                    let ty = self.ty(ty, file, namespace_of(facts, item), budget);
                    self.variables[variables].ty = ty;
                    variables += 1;
                }
            }
        }
    }

    fn add_types(&mut self) {
        let members = self.members.values().map(|member| (member.key, &member.ty));
        let variables = self
            .variables
            .iter()
            .map(|variable| (variable.key, &variable.ty));
        let types = members
            .chain(variables)
            .filter_map(|(key, ty)| Some((key, ty.declared()?)));
        let types = types.collect::<FxHashMap<_, _>>();
        let files = self
            .files
            .values_mut()
            .filter_map(|(_, info)| info.as_mut());
        for declared in files.flat_map(|info| &mut info.declared) {
            declared.ty = types.get(&declared.key).copied();
        }
    }

    /// The type of something that is written in several ways, if all of them are the same. Some can
    /// be references, which makes no difference for what is behind them.
    fn one_type(
        &self,
        all: &[Spelled],
        file: FileNumber,
        namespace: &str,
        budget: &Budget,
    ) -> Type {
        let mut types = all.iter().map(|one| self.ty(one, file, namespace, budget));
        let first = types.next().unwrap_or(Type::Unknown);
        let (mut is_same, mut has_same_target) = (true, true);
        for ty in types {
            is_same &= ty == first;
            has_same_target &= ty.target() == first.target();
        }
        match (is_same, has_same_target) {
            (true, _) => first,
            (false, true) => first.target().clone(),
            _ => Type::Unknown,
        }
    }

    /// What a call returns first, or passes to its block.
    fn given(
        &self,
        call: &Called,
        gives: Gives,
        file: FileNumber,
        namespace: &str,
        budget: &Budget,
    ) -> Type {
        let all = |types: &[Spelled]| {
            let types = types
                .iter()
                .map(|one| self.ty(one, file, namespace, budget));
            types.collect::<Vec<_>>()
        };
        let mut within = within(&call.function, namespace);
        let name = &call.function.name;
        let is_built_in = within.is_global && builtins::is_function(name);
        let call = Call {
            types: all(&call.types),
            arguments: all(&call.arguments),
            has_block: call.has_block,
            has_receiver: call.has_receiver,
        };
        if call.has_receiver && !within.look_at(&call.arguments[0]) {
            return Type::Unknown;
        }
        let seen = self.see(Space::Functions, file, within, name, budget);
        let results = |results: Vec<Type>| match gives {
            Gives::Result => results.into_iter().next().unwrap_or(Type::Unknown),
            Gives::Passed(_) => Type::Unknown,
        };
        let built_in = || results(builtins::results(name, &call.types, &call.arguments));
        if is_built_in && (seen.all.is_empty() || call.is_of_array(name)) {
            return built_in();
        }
        let signatures = seen
            .all
            .iter()
            .map(|(number, _)| &self.functions[*number as usize].signature);
        let signatures = signatures.collect::<Vec<_>>();
        if seen.has_more(self.programs.unknown(file)) || !budget.spend(call.steps(&signatures)) {
            return Type::Unknown;
        }
        let rival = if is_built_in {
            Rival::BuiltIn
        } else {
            Rival::Nothing
        };
        match choose(&call, &signatures, rival) {
            Choice::One(position, types) if seen.all[position].1 => {
                let signature = signatures[position];
                match gives {
                    Gives::Result => {
                        let result = signature.results.first();
                        result.map_or(Type::Unknown, |result| result.with(&types))
                    }
                    Gives::Passed(position) => {
                        let passed = passed(signature, &types).into_iter().flatten();
                        passed
                            .into_iter()
                            .nth(position as usize)
                            .unwrap_or(Type::Unknown)
                    }
                }
            }
            Choice::Nothing if is_built_in => built_in(),
            _ => Type::Unknown,
        }
    }

    /// What a written type means in a namespace of a file.
    fn ty(&self, written: &Spelled, file: FileNumber, namespace: &str, budget: &Budget) -> Type {
        let ty = |inner: &Spelled| self.ty(inner, file, namespace, budget);
        if !budget.spend(1) {
            return Type::Unknown;
        }
        match written {
            Spelled::Unknown => Type::Unknown,
            Spelled::Scalar(scalar) => Type::Scalar(*scalar),
            Spelled::Number => Type::Number,
            Spelled::Integer => Type::Integer,
            Spelled::Float => Type::Float,
            Spelled::Function => Type::Function,
            Spelled::Parameter(number) => Type::Parameter(*number),
            Spelled::Named {
                name,
                is_variable,
                arguments,
            } => {
                let seen = self.see(
                    Space::Types,
                    file,
                    within(name, namespace),
                    &name.name,
                    budget,
                );
                let Some(number) = seen.certain(self.programs.unknown(file)) else {
                    return Type::Unknown;
                };
                let arguments = arguments.iter().map(ty).collect::<Vec<_>>();
                match self.types[number as usize].ty.with(&arguments) {
                    Type::Named(named) => Type::Named(Named {
                        is_variable: named.is_variable || *is_variable,
                        ..named
                    }),
                    other => other,
                }
            }
            Spelled::Variant { of, name } => match ty(of) {
                Type::Named(of) => match self.members.get(&(of.key, Name::of(name))) {
                    Some(member) if of.is_enum => Type::variant(of, member.key),
                    _ => Type::Unknown,
                },
                _ => Type::Unknown,
            },
            Spelled::List { kind, element } => Type::list(*kind, ty(element)),
            Spelled::Reference(inner) => ty(inner).reference(),
            Spelled::Optional(inner) => ty(inner).optional(),
            Spelled::Element(inner) => ty(inner).element(),
            Spelled::Field { of, name } => {
                let of = ty(of);
                let (key, arguments) = match of.target() {
                    Type::Named(named) if !named.is_enum => (named.key, &named.arguments),
                    Type::Variant(variant) => (variant.key, &variant.of.arguments),
                    Type::List(_) if builtins::is_property(name) => return Type::I64,
                    _ => return Type::Unknown,
                };
                let member = self.members.get(&(key, Name::of(name)));
                member.map_or(Type::Unknown, |member| member.ty.with(arguments))
            }
            Spelled::Call { call, gives } => self.given(call, *gives, file, namespace, budget),
        }
    }

    /// Looks for a name as the programs with a file see it.
    fn see(
        &self,
        space: Space,
        file: FileNumber,
        within: Within,
        name: &str,
        budget: &Budget,
    ) -> Seen {
        self.see_name(space, file, within, Name::of(name), budget)
    }

    fn see_name(
        &self,
        space: Space,
        file: FileNumber,
        within: Within,
        name: Name,
        budget: &Budget,
    ) -> Seen {
        let mut seen = Seen {
            all: Vec::new(),
            is_first: true,
            is_elsewhere: false,
            is_damaged: false,
            is_in_library: false,
        };
        if self.programs.unknown(file).is_damaged {
            let programs = self.programs.of(file);
            let damaged = self.damaged.get(&name).map_or(&[][..], Vec::as_slice);
            seen.is_damaged = damaged.iter().any(|other| {
                let others = self.programs.of(*other);
                !budget.spend(programs.len().min(others.len()) + 1) || share_one(programs, others)
            });
        }
        let programs: &[u32] = match self.is_library(file) {
            true => &[LIBRARY],
            false => self.programs.of(file),
        };
        // The programs in which the name was not found yet.
        let mut left = vec![u64::MAX; programs.len().div_ceil(64)];
        let mut found = Vec::new();
        let mut elsewhere = Vec::new();
        let global = within.is_global.then(|| Name::of(""));
        let namespaces = [within.receiver, within.own, global];
        let mut groups = Vec::new();
        if within.anywhere {
            let all = self.namespaces_of.get(&name);
            groups.push(all.map_or(&[][..], Vec::as_slice));
        } else {
            groups.extend(namespaces.iter().flatten().map(std::slice::from_ref));
        }
        for (position, namespaces) in groups.into_iter().enumerate() {
            let before = found.len();
            for namespace in namespaces {
                let entries = self.entries.get(&(space, *namespace, name));
                for entry in entries.into_iter().flatten() {
                    let mut programs_with = vec![0; left.len()];
                    if !self.mark(*entry, file, programs, &mut programs_with, budget) {
                        return seen;
                    }
                    let new = programs_with
                        .iter()
                        .zip(&left)
                        .map(|(one, left)| one & left);
                    let new = new.collect::<Vec<_>>();
                    if new.iter().any(|word| *word != 0) {
                        found.push((entry.number, new));
                        seen.is_first &= position == 0;
                    } else {
                        seen.is_in_library |= self.programs.is_in_library(entry.file);
                        if !self.is_library(entry.file) && !entry.is_main {
                            elsewhere.push(entry.number);
                        }
                    }
                }
            }
            for (_, programs) in &found[before..] {
                for (left, found) in left.iter_mut().zip(programs) {
                    *left &= !found;
                }
            }
        }
        if !budget.spend(
            found
                .len()
                .saturating_mul(left.len())
                .saturating_add(elsewhere.len()),
        ) {
            return seen;
        }
        let mut any = vec![0; left.len()];
        for (_, programs) in &found {
            any.iter_mut()
                .zip(programs)
                .for_each(|(any, own)| *any |= own);
        }
        seen.all = found
            .iter()
            .map(|(number, own)| (*number, *own == any))
            .collect();
        // No program can have two functions with the same parameters, such as those in a copy of
        // the file. And if it has a type or variable, it has no other one with the name.
        let written = |number: &u32| self.written[*number as usize];
        let known = match space {
            Space::Functions => found.iter().map(|(number, _)| written(number)).collect(),
            _ => FxHashSet::default(),
        };
        let is_other = |other: &u32| space == Space::Functions && !known.contains(&written(other));
        seen.is_elsewhere = match found.is_empty() {
            true => !elsewhere.is_empty(),
            false => elsewhere.iter().any(is_other),
        };
        seen
    }

    /// Marks the programs of a file that also have an entry. False if the budget is spent.
    fn mark(
        &self,
        entry: Entry,
        file: FileNumber,
        programs: &[u32],
        marks: &mut [u64],
        budget: &Budget,
    ) -> bool {
        let mut mark = |position: usize| marks[position / 64] |= 1 << (position % 64);
        if entry.is_main {
            let is_root = |program: &u32| self.programs.roots[*program as usize] == entry.file;
            let roots = programs
                .iter()
                .enumerate()
                .filter(|(_, program)| is_root(program));
            roots.for_each(|(position, _)| mark(position));
            return budget.spend(programs.len());
        }
        if self.is_library(file) {
            if self.is_library(entry.file) {
                mark(0);
            }
            return budget.spend(1);
        }
        if self.programs.have_the_same(file, entry.file) {
            (0..programs.len()).for_each(mark);
            return budget.spend(programs.len() / 16 + 1);
        }
        let others = self.programs.of(entry.file);
        let (few, many) = (
            programs.len().min(others.len()),
            programs.len().max(others.len()),
        );
        if !budget.spend(few * (many.ilog2() as usize / 2 + 1)) {
            return false;
        }
        if programs.len() <= others.len() {
            let has = |(_, program): &(usize, &u32)| others.binary_search(program).is_ok();
            programs
                .iter()
                .enumerate()
                .filter(has)
                .for_each(|(position, _)| mark(position));
        } else {
            let positions = others
                .iter()
                .filter_map(|program| programs.binary_search(program).ok());
            positions.for_each(mark);
        }
        true
    }

    fn file(&self, path: Name) -> Option<FileNumber> {
        self.files.get(&path).map(|(number, _)| *number)
    }

    pub fn answer<'p>(&'p self, question: &Question, budget: &Budget) -> Option<Answer<'p>> {
        // If one thing is not certain, or if nothing is there but could be.
        let one = |seen: Seen, file, answer: &dyn Fn(u32) -> Answer<'p>| {
            let unknown = self.programs.unknown(file);
            match seen.certain(unknown) {
                Some(number) => Some(answer(number)),
                None if seen.can_be_here(unknown) => Some(Answer::Unclear),
                None => unknown.missing.then_some(Answer::Missing),
            }
        };
        match question {
            Question::File(path) => {
                let info = self.files.get(path)?.1.as_ref()?;
                Some(Answer::File(info))
            }
            Question::Namespace { file, name } => {
                let file = self.file(*file)?;
                let all = self.namespaces.get(name).map_or(&[][..], Vec::as_slice);
                let mut found = None::<&NamespaceInfo>;
                for (other, info) in all {
                    let (few, many) = (self.programs.of(file), self.programs.of(*other));
                    if !budget.spend(few.len().min(many.len()) + 1) {
                        return None;
                    }
                    if !share_one(few, many) {
                        continue;
                    }
                    if found.is_some_and(|found| found.key != info.key) {
                        return Some(Answer::Unclear);
                    }
                    found = Some(info);
                }
                let unknown = self.programs.unknown(file);
                let is_elsewhere = all.iter().any(|(_, info)| !info.is_outside);
                let can_be_here = unknown.inside || is_elsewhere && unknown.can_have_others();
                match found {
                    Some(info) => Some(Answer::Namespace(info)),
                    None if can_be_here => Some(Answer::Unclear),
                    None => unknown.missing.then_some(Answer::Missing),
                }
            }
            Question::Type { file, within, name } => {
                let file = self.file(*file)?;
                let seen = self.see_name(Space::Types, file, *within, *name, budget);
                one(seen, file, &|number| {
                    Answer::Type(&self.types[number as usize])
                })
            }
            Question::Variable { file, within, name } => {
                let file = self.file(*file)?;
                let seen = self.see_name(Space::Variables, file, *within, *name, budget);
                one(seen, file, &|number| {
                    Answer::Variable(&self.variables[number as usize])
                })
            }
            Question::Functions { file, within, name } => {
                let file = self.file(*file)?;
                let seen = self.see_name(Space::Functions, file, *within, *name, budget);
                let unknown = self.programs.unknown(file);
                if seen.all.is_empty() {
                    return match seen.can_be_here(unknown) {
                        true => Some(Answer::Unclear),
                        false => unknown.missing.then_some(Answer::Missing),
                    };
                }
                if !budget.spend(seen.all.len()) {
                    return None;
                }
                // Packages can load files of the library. And if nobody knows the type before a dot,
                // it can be one of theirs, or of a file that is missing.
                let of_packages = unknown.outside && (seen.is_in_library || within.anywhere);
                let of_missing = unknown.missing && within.anywhere;
                // One in the namespace of the code would hide those outside of all namespaces.
                let is_hidden = !seen.is_first && (seen.is_damaged || unknown.inside);
                let all = seen.all.iter().map(|(number, is_everywhere)| Overload {
                    function: &self.functions[*number as usize],
                    is_everywhere: *is_everywhere && !is_hidden,
                });
                Some(Answer::Functions(Rc::new(Functions {
                    all: all.collect(),
                    has_more: seen.has_more(unknown) || of_packages || of_missing,
                })))
            }
            Question::Member { of, name } => self.members.get(&(*of, *name)).map(Answer::Member),
            Question::Declared {
                file,
                space,
                namespace,
                name,
            } => {
                let unknown = self.programs.unknown(self.file(*file)?);
                let around = namespace.unwrap_or_else(|| Name::of(""));
                // Those of the library come first.
                let entries = self.entries.get(&(*space, around, *name));
                let entries = entries.map_or(&[][..], Vec::as_slice);
                let is_in_library = |entry: &Entry| self.is_library(entry.file);
                let is_declared = match namespace {
                    // Packages can load files of the library.
                    _ if unknown.outside && entries.first().is_some_and(is_in_library) => false,
                    Some(_) => entries.last().is_some_and(|entry| !is_in_library(entry)),
                    None => {
                        self.declared.contains(&(*space, *name)) || self.damaged.contains_key(name)
                    }
                };
                (is_declared || self.is_unread).then_some(Answer::Unclear)
            }
            Question::AnyMember {
                file,
                is_variant,
                name,
            } => {
                let file = self.file(*file)?;
                let all = self.members_by_name.get(&(*is_variant, *name));
                let programs = self.programs.of(file);
                let mut found = None;
                for (other, of) in all.into_iter().flatten() {
                    let others = self.programs.of(*other);
                    if !budget.spend(programs.len().min(others.len()) + 1) {
                        return None;
                    }
                    if !share_one(programs, others) {
                        continue;
                    }
                    let is_everywhere = self.programs.have_the_same(file, *other)
                        || programs
                            .iter()
                            .all(|program| others.binary_search(program).is_ok());
                    if found.replace(*of).is_some() || !is_everywhere {
                        return Some(Answer::Unclear);
                    }
                }
                let unknown = self.programs.unknown(file);
                match found.and_then(|of| self.members.get(&(of, *name))) {
                    Some(member) if unknown == Unknown::default() => Some(Answer::Member(member)),
                    Some(_) => Some(Answer::Unclear),
                    None => {
                        let is_elsewhere = all.is_some_and(|all| !all.is_empty());
                        let can_be_here = unknown.inside || unknown.is_damaged;
                        match can_be_here || is_elsewhere && unknown.can_have_others() {
                            true => Some(Answer::Unclear),
                            false => unknown.missing.then_some(Answer::Missing),
                        }
                    }
                }
            }
        }
    }
}

impl Signature {
    /// Whether two functions certainly have the same types of parameters.
    pub fn takes_the_same(&self, other: &Self) -> bool {
        let mut pairs = self.parameters.iter().zip(&other.parameters);
        self.parameters.len() == other.parameters.len()
            && pairs.all(|(one, other)| match (&one.ty, &other.ty) {
                (Some(one), Some(other)) => one.is_same(other),
                (None, None) => true,
                _ => false,
            })
    }
}

/// The first of a group, and shorter ways to it for the next time.
fn first(group: &mut [usize], mut position: usize) -> usize {
    while group[position] != position {
        group[position] = group[group[position]];
        position = group[position];
    }
    position
}

/// Whether two ascending lists have a number in common.
fn share_one(one: &[u32], other: &[u32]) -> bool {
    let (few, many) = if one.len() < other.len() {
        (one, other)
    } else {
        (other, one)
    };
    few.iter()
        .any(|program| many.binary_search(program).is_ok())
}

/// The namespaces for a name in a declaration.
fn within(name: &Path, namespace: &str) -> Within {
    match &name.namespace {
        Some(namespace) => Within::only(namespace),
        None => Within::from(namespace),
    }
}

impl Seen {
    /// The only thing that the name can be. Two with the same name are an error in one program,
    /// so files that nobody knows do not have another one.
    fn certain(&self, unknown: Unknown) -> Option<u32> {
        match *self.all {
            [(number, true)] if !self.is_damaged && (self.is_first || !unknown.inside) => {
                Some(number)
            }
            _ => None,
        }
    }

    fn can_be_here(&self, unknown: Unknown) -> bool {
        let is_elsewhere = self.is_elsewhere && unknown.can_have_others();
        !self.all.is_empty() || self.has_more(unknown) || is_elsewhere
    }

    /// Whether files that nobody knows can have others with the name.
    fn has_more(&self, unknown: Unknown) -> bool {
        unknown.inside || self.is_damaged || unknown.is_part && self.is_elsewhere
    }
}
