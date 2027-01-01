//! Goose declaration index and namespace lookup across overlapping programs.
//! Each program stops at its first matching namespace. A shared file needs
//! both the visible candidates and which programs can see each one, since a
//! program with no matching overload may still call a built-in.

use std::hash::BuildHasher;
use std::rc::Rc;

use frigg_scip::{Budget, Key, Name, Source, Suffix, Symbols, stored, written};
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use smallvec::{SmallVec, smallvec};

use crate::builtins;
use crate::calls::{Call, Choice, Rival, callbacks, choose, passed};
use crate::facts::{self, Called, Facts, Gives, Item, ItemKind, Origin, Path, Written as Spelled};
use crate::programs::{FileNumber, Imported, LIBRARY, Programs, Unknown};
use crate::types::{Named, Type};

stored! {
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Question {
        File(Name),
        Namespace { file: Name, name: Name },
        /// A struct, enum or alias.
        Type { file: Name, within: Within, name: Name },
        /// A variable outside of functions.
        Variable { file: Name, within: Within, name: Name },
        Functions { file: Name, within: Within, name: Name },
        /// Observed owners at a generic parameter, not an exhaustive set.
        Arguments { function: Key, position: Argument },
        Member { of: Key, name: Name },
        /// Requires a unique member visible in every program containing the file.
        AnyMember { file: Name, is_variant: bool, name: Name },
        /// Repository-wide fallback; `None` searches every namespace.
        Declared { file: Name, space: Space, namespace: Option<Name>, name: Name },
    }

    /// In `run<A>(b)`, `A` and `b` occupy different slots even at position zero.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Argument {
        Value(u32),
        Type(u32),
        /// Enum returned by a trailing function, indexed by type parameter.
        Callback(u32),
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Space {
        Namespaces,
        Types,
        Variables,
        Functions,
        Fields,
        Variants,
    }

    /// Ordered lookup: receiver, local namespace, global. Each program stops at its first match.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Within {
        /// Namespace of the receiver type in `x.f()`.
        pub receiver: Option<Name>,
        /// An unknown receiver admits all namespaces.
        pub anywhere: bool,
        pub own: Option<Name>,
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
        Arguments(&'p [Witness]),
        Member(&'p MemberInfo),
        /// Possible project target without a unique declaration.
        Unclear,
        /// No visible declaration, but a missing file could supply one.
        Missing,
    }

    #[derive(Clone, Copy, PartialEq)]
    pub enum Witness {
        Struct(Key),
        /// Callback shape travels with the result through forwarding overloads.
        Result { of: Key, arity: u32, bare_variants: u32 },
    }

    pub struct FileInfo {
        pub key: Key,
        /// Source order must match the syntax walk in `resolve`.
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
        /// Self-parameterized type, or the resolved target of an alias.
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
        /// A program with no overload can still call a built-in of this name.
        pub covers_all: bool,
        /// Unavailable code may supply additional overloads.
        pub has_more: bool,
    }

    pub struct Overload<'p> {
        pub function: &'p FunctionInfo,
        /// Present in every relevant program that has at least one overload.
        pub is_everywhere: bool,
    }

    pub struct FunctionInfo {
        pub key: Key,
        pub is_outside: bool,
        /// Receiver lookup may select this namespace only for some argument types.
        pub namespace: Name,
        /// A qualified declaration such as `fn image::blur` extends the namespace.
        pub is_extension: bool,
        pub signature: Signature,
    }

    #[derive(Debug, Default)]
    pub struct Signature {
        pub type_parameters: Vec<TypeParameter>,
        pub parameters: Vec<Parameter>,
        /// Empty for both unknown and absent results.
        pub results: Vec<Type>,
    }

    #[derive(Debug)]
    pub struct TypeParameter {
        pub is_integer: bool,
        /// Inferred callback parameter types, when known.
        pub receives: Option<Vec<Type>>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Parameter {
        /// `None` accepts any argument type.
        pub ty: Option<Type>,
        /// Unavailable package types need not be the same just because both are unknown.
        pub unresolved_spelling: Option<u64>,
        pub has_default: bool,
    }
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    file: FileNumber,
    /// Index in the declaration list for this symbol space.
    number: u32,
    /// `main` is visible only when its file is the program root.
    is_main: bool,
}

/// Lookup results across the programs containing one source file.
struct Seen {
    /// Entry index and whether it occurs in every program with a match.
    all: SmallVec<[(u32, bool); 2]>,
    /// Every program containing the caller has at least one match.
    covers_all: bool,
    /// All matches came from the highest-priority namespace group.
    is_first: bool,
    /// Another program has a distinct candidate.
    is_elsewhere: bool,
    /// A parse error in a relevant program could conceal this name.
    is_damaged: bool,
    /// A package could import the library declaration indirectly.
    is_in_library: bool,
}

pub struct Project {
    programs: Programs,
    library_files: usize,
    files: FxHashMap<Name, (FileNumber, Option<FileInfo>)>,
    entries: FxHashMap<(Space, Name, Name), Vec<Entry>>,
    namespaces_of: FxHashMap<Name, Vec<Name>>,
    types: Vec<TypeInfo>,
    variables: Vec<VariableInfo>,
    functions: Vec<FunctionInfo>,
    arguments: FxHashMap<(Key, Argument), Vec<Witness>>,
    /// Hashes of the written parameter lists, before type resolution.
    written: Vec<u64>,
    members: FxHashMap<(Key, Name), MemberInfo>,
    /// Reverse lookup for fields and variants with unknown receiver types.
    members_by_name: FxHashMap<(bool, Name), Vec<(FileNumber, Key)>>,
    damaged: FxHashMap<Name, Vec<FileNumber>>,
    /// Project declarations across all namespaces.
    declared: FxHashSet<(Space, Name)>,
    /// An unread repository file may declare any name.
    is_unread: bool,
    /// Namespace identities by declaring file and program group.
    namespaces: FxHashMap<Name, Vec<(FileNumber, NamespaceInfo)>>,
}

fn namespace_of<'a>(facts: &'a Facts, item: &'a Item) -> &'a str {
    item.namespace.as_deref().unwrap_or(&facts.namespace)
}

impl Within {
    /// Unqualified lookup falls back to the global namespace.
    pub fn from(namespace: &str) -> Self {
        Self {
            receiver: None,
            anywhere: false,
            own: (!namespace.is_empty()).then(|| Name::of(namespace)),
            is_global: true,
        }
    }

    /// Restrict lookup to the explicit namespace, or the global scope for `::name`.
    pub fn only(namespace: &str) -> Self {
        Self {
            is_global: namespace.is_empty(),
            ..Self::from(namespace)
        }
    }

    /// Prioritizes the receiver's namespace for `x.f()`. Returns false for unknown receivers.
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
            arguments: FxHashMap::default(),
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
        if !budget.is_spent() {
            project.describe_all(sources, budget);
            project.add_types();
        }
        project
    }

    fn is_library(&self, file: FileNumber) -> bool {
        (file as usize) < self.library_files
    }

    /// Assign keys before resolving types so forward references work.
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
                            is_extension: item.namespace.as_deref().is_some_and(|s| !s.is_empty()),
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

    /// Merge same-named namespaces only across files connected by program membership.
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
            // The first file gives the group a stable symbol.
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

    fn describe_all(&mut self, sources: &[Source<Facts>], budget: &Budget) {
        let known = || {
            let facts = sources.iter().enumerate();
            facts.filter_map(|(file, source)| Some((file as FileNumber, source.facts.as_ref()?)))
        };
        // Alias targets can be forward references. Limit retries so cycles stay unknown.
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
        let mut generic_paths = FxHashSet::default();
        let mut bare_variants = FxHashMap::default();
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
                        if !budget.spend(variants.len()) {
                            return;
                        }
                        if variants.iter().all(|variant| variant.fields.is_empty()) {
                            bare_variants.insert(of, variants.len() as u32);
                        }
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
                        if !function.type_parameters.is_empty()
                            && !self.functions[functions].is_outside
                        {
                            if !budget.spend(1) {
                                return;
                            }
                            generic_paths.insert((namespace, item.name.as_ref()));
                        }
                        let all =
                            |types: &[Spelled]| types.iter().map(|one| ty(self, one)).collect();
                        let type_parameters = function.type_parameters.iter();
                        let type_parameters = type_parameters.map(|parameter| TypeParameter {
                            is_integer: parameter.is_integer,
                            receives: None,
                        });
                        let parameters = function.parameters.iter().map(|parameter| {
                            let ty = parameter.ty.as_ref().map(|one| ty(self, one));
                            let unresolved_spelling = (ty == Some(Type::Unknown))
                                .then(|| FxBuildHasher.hash_one(&parameter.ty));
                            Parameter {
                                ty,
                                unresolved_spelling,
                                has_default: parameter.has_default,
                            }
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
        // Initializers can use function results; callbacks can in turn pass globals.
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
        // Propagate block argument types across calls that forward callbacks.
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
        // Only after callback inference: `run<S>() { s => api::use(s) }` supplies
        // evidence about the chosen overload, never a constraint on its signature.
        let mut functions = self.functions.iter();
        let mut forwards = FxHashMap::default();
        let mut pending = Vec::new();
        let result = |ty: &Type, arity| {
            let Type::Named(of) = ty else { return None };
            (of.is_enum && !of.is_outside && !of.is_variable).then(|| Witness::Result {
                of: of.key,
                arity,
                bare_variants: bare_variants.get(&of.key).copied().unwrap_or_default(),
            })
        };
        for (file, facts) in known() {
            for item in &facts.items {
                if !budget.spend(1) {
                    return;
                }
                let ItemKind::Function(function) = &item.kind else {
                    continue;
                };
                let Some(caller) = functions.next() else {
                    return;
                };
                if caller.is_outside {
                    continue;
                }
                let namespace = namespace_of(facts, item);
                for edge in &function.forwarded {
                    if !budget.spend(1 + edge.sources.len() + edge.call.types.len()) {
                        return;
                    }
                    // Skip ordinary calls before resolving their arguments.
                    // A hit still needs normal visibility and overload selection.
                    let path = &edge.call.function;
                    let ns = path.namespace.as_deref().unwrap_or(namespace);
                    if !generic_paths.contains(&(ns, path.name.as_ref()))
                        && (path.namespace.is_some()
                            || !generic_paths.contains(&("", path.name.as_ref())))
                    {
                        continue;
                    }
                    let Some(Selected::Function {
                        callee,
                        types,
                        explicit,
                        arguments,
                    }) = self.select(&edge.call, &edge.sources, file, namespace, budget)
                    else {
                        continue;
                    };
                    if callee.is_outside {
                        continue;
                    }
                    // Use the written argument before inference. A value argument
                    // can fill in an unresolved type, but cannot witness `T { .. }`.
                    for (index, ty) in explicit.iter().enumerate() {
                        if let Type::Named(of) = ty
                            && !of.is_enum
                            && !of.is_outside
                            && !of.is_variable
                            && of.arguments.is_empty()
                            && !callee.signature.type_parameters[index].is_integer
                        {
                            pending.push((
                                (callee.key, Argument::Type(index as u32)),
                                Some(Witness::Struct(of.key)),
                            ));
                        }
                    }
                    let signature = &callee.signature;
                    let parameters = &signature.type_parameters;
                    if !budget.spend(parameters.len().saturating_mul(arguments.len() + 1)) {
                        return;
                    }
                    for (i, slot) in callbacks(signature, explicit.len(), &arguments) {
                        if parameters[slot as usize].is_integer {
                            continue;
                        }
                        let destination = (callee.key, Argument::Callback(slot));
                        let source = edge.sources.iter().find(|(at, _)| *at as usize == i);
                        match (source, &edge.call.arguments[i]) {
                            (Some((_, Origin::Callback(input))), _) => forwards
                                .entry((caller.key, Argument::Callback(*input)))
                                .or_insert_with(Vec::new)
                                .push(destination),
                            (Some((_, Origin::Named)), Spelled::Variable(name)) => {
                                let of = self
                                    .callback_result(name, file, namespace, budget)
                                    .and_then(|(ty, arity)| result(ty, arity));
                                pending.push((destination, of));
                            }
                            (Some((_, Origin::Nested { arity, result: ty })), _) => {
                                let ty = self.ty(ty, file, namespace, budget);
                                pending.push((destination, result(&ty, *arity)));
                            }
                            _ => pending.push((destination, None)),
                        }
                    }
                    for &(position, ref source) in &edge.sources {
                        if !matches!(source, Origin::Direct | Origin::Parameter(_)) {
                            continue;
                        }
                        let parameter = callee.signature.parameters.get(position as usize);
                        let ty = parameter.and_then(|p| p.ty.as_ref());
                        let Some(Type::Parameter(n)) = ty.map(Type::target) else {
                            continue;
                        };
                        let Some(bound) = types.get(*n as usize).map(Type::target) else {
                            continue;
                        };
                        // Another argument or an explicit type can bind `T` even when
                        // the forwarded expression itself has no proven type.
                        if arguments.get(position as usize).map(Type::target) != Some(bound) {
                            continue;
                        }
                        let destination = (callee.key, Argument::Value(position));
                        match (source, bound) {
                            (_, Type::Named(of))
                                if !of.is_enum && !of.is_outside && of.arguments.is_empty() =>
                            {
                                pending.push((destination, Some(Witness::Struct(of.key))));
                            }
                            (Origin::Parameter(input), Type::Parameter(_)) => forwards
                                .entry((caller.key, Argument::Value(*input)))
                                .or_insert_with(Vec::new)
                                .push(destination),
                            _ => {}
                        }
                    }
                }
            }
        }
        // Follow only selected overloads, one hop per round regardless of file order.
        // A cycle or a second call with the same owner cannot add work twice.
        let mut arguments = FxHashMap::default();
        let mut unclear = FxHashSet::default();
        for _ in 0..4 {
            if pending.is_empty() {
                break;
            }
            for (parameter, owner) in std::mem::take(&mut pending) {
                let all = arguments.entry(parameter).or_insert_with(Vec::new);
                if !budget.spend(1 + all.len()) {
                    return;
                }
                if let Some(key) = owner {
                    if all.contains(&key) {
                        continue;
                    }
                    all.push(key);
                } else if !unclear.insert(parameter) {
                    continue;
                }
                if let Some(next) = forwards.get(&parameter) {
                    if !budget.spend(next.len()) {
                        return;
                    }
                    pending.extend(next.iter().map(|&target| (target, owner)));
                }
            }
        }
        // An ambiguous callback cannot be outvoted by a known one.
        for parameter in unclear {
            arguments.remove(&parameter);
        }
        self.arguments = arguments;
    }

    /// A bare callback name must designate a single function, not an overload set.
    fn callback_result(
        &self,
        name: &Path,
        file: FileNumber,
        namespace: &str,
        budget: &Budget,
    ) -> Option<(&Type, u32)> {
        let within = within(name, namespace);
        let lookup = |space| self.see(space, file, within, &name.name, budget);
        let unknown = self.programs.unknown(file);
        let seen = lookup(Space::Functions);
        if !seen.covers_all
            || seen.has_more(unknown)
            || within.is_global && builtins::is_function(&name.name)
            || lookup(Space::Variables).can_be_here(unknown)
        {
            return None;
        }
        let function = &self.functions[seen.certain(unknown)? as usize];
        let signature = &function.signature;
        let [result] = &*signature.results else {
            return None;
        };
        (!function.is_outside && signature.type_parameters.is_empty())
            .then_some((result, signature.parameters.len() as u32))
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

    /// Retain a shared target type when the call sites differ only by reference wrappers.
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

    fn select(
        &self,
        call: &Called,
        sources: &[(u32, Origin)],
        file: FileNumber,
        namespace: &str,
        budget: &Budget,
    ) -> Option<Selected<'_>> {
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
            return None;
        }
        let seen = self.see(Space::Functions, file, within, name, budget);
        let built_in = || {
            Some(Selected::BuiltIn(builtins::results(
                name,
                &call.types,
                &call.arguments,
            )))
        };
        if is_built_in && (seen.all.is_empty() || call.is_of_array(name)) {
            return built_in();
        }
        let signatures = seen
            .all
            .iter()
            .map(|(number, _)| &self.functions[*number as usize].signature);
        let signatures = signatures.collect::<Vec<_>>();
        if seen.has_more(self.programs.unknown(file)) || !budget.spend(call.steps(&signatures)) {
            return None;
        }
        let rival = if is_built_in {
            Rival::BuiltIn {
                covers_all: seen.covers_all,
            }
        } else {
            Rival::Nothing
        };
        let forwarded = |i: usize| {
            matches!(&call.arguments[i], Type::Reference(of) if matches!(**of, Type::Parameter(_)))
                && sources.iter().any(|&(position, ref origin)| {
                    position as usize == i && matches!(origin, Origin::Parameter(_))
                })
        };
        match choose(&call, &signatures, rival, forwarded) {
            Choice::One(position, types) if seen.all[position].1 => Some(Selected::Function {
                callee: &self.functions[seen.all[position].0 as usize],
                types,
                explicit: call.types,
                arguments: call.arguments,
            }),
            Choice::Nothing if is_built_in => built_in(),
            _ => None,
        }
    }

    /// Resolves a positional result of a call or an argument passed to its block.
    fn given(
        &self,
        call: &Called,
        gives: Gives,
        file: FileNumber,
        namespace: &str,
        budget: &Budget,
    ) -> Type {
        match self.select(call, &[], file, namespace, budget) {
            Some(Selected::Function { callee, types, .. }) => {
                let signature = &callee.signature;
                match gives {
                    Gives::Result(position) => {
                        let result = signature.results.get(position as usize);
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
            Some(Selected::BuiltIn(results)) => match gives {
                Gives::Result(position) => results
                    .into_iter()
                    .nth(position as usize)
                    .unwrap_or(Type::Unknown),
                Gives::Passed(_) => Type::Unknown,
            },
            None => Type::Unknown,
        }
    }

    fn ty(&self, written: &Spelled, file: FileNumber, namespace: &str, budget: &Budget) -> Type {
        let ty = |inner: &Spelled| self.ty(inner, file, namespace, budget);
        let lookup =
            |space, name: &Path| self.see(space, file, within(name, namespace), &name.name, budget);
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
            Spelled::Variable(name) => {
                let unknown = self.programs.unknown(file);
                let variables = lookup(Space::Variables, name);
                if let Some(number) = variables.certain(unknown) {
                    self.variables[number as usize].ty.clone()
                } else if !variables.can_be_here(unknown)
                    && !lookup(Space::Functions, name).all.is_empty()
                {
                    // A visible overload set is a function value, not a positional
                    // argument for a defaulted parameter before trailing callbacks.
                    Type::Function
                } else {
                    Type::Unknown
                }
            }
            Spelled::Named {
                name,
                is_variable,
                arguments,
            } => {
                let Some(number) = lookup(Space::Types, name).certain(self.programs.unknown(file))
                else {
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
            all: SmallVec::new(),
            covers_all: false,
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
        // Clear each program's bit after its first matching namespace.
        let mut left: SmallVec<[_; 1]> = smallvec![u64::MAX; programs.len().div_ceil(64)];
        let mut found = SmallVec::<[_; 2]>::new();
        let mut elsewhere = SmallVec::<[_; 2]>::new();
        let global = within.is_global.then(|| Name::of(""));
        let namespaces = [within.receiver, within.own, global];
        let mut groups = SmallVec::<[_; 3]>::new();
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
                    let mut programs_with: SmallVec<[_; 1]> = smallvec![0; left.len()];
                    if !self.mark(*entry, file, programs, &mut programs_with, budget) {
                        return seen;
                    }
                    for (word, left) in programs_with.iter_mut().zip(&left) {
                        *word &= left;
                    }
                    if programs_with.iter().any(|word| *word != 0) {
                        found.push((entry.number, programs_with));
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
            // Once every program has a match, even indirectly imported overloads
            // in lower-priority namespaces are hidden.
            let matched = left.iter().map(|word| word.count_zeros() as usize);
            if found.len() > before && matched.sum::<usize>() == programs.len() {
                seen.covers_all = true;
                break;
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
        // Cleared bits are exactly the union of all matches, including in a partial word.
        for word in &mut left {
            *word = !*word;
        }
        seen.all = found
            .iter()
            .map(|(number, own)| (*number, *own == left))
            .collect();
        if elsewhere.is_empty() || found.is_empty() {
            seen.is_elsewhere = !elsewhere.is_empty();
            return seen;
        }
        // Only distinct overloads can coexist. Duplicate signatures, types and variables
        // in other programs cannot add alternatives to a valid program.
        if space == Space::Functions {
            let written = |number: &u32| self.written[*number as usize];
            let known: FxHashSet<_> = found.iter().map(|(number, _)| written(number)).collect();
            seen.is_elsewhere = elsewhere
                .iter()
                .any(|other| !known.contains(&written(other)));
        }
        seen
    }

    /// Marks programs containing both the file and entry. Returns false on budget exhaustion.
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
                // Packages can import library overloads. An unknown receiver also admits
                // namespaces from packages and missing files.
                let of_packages = unknown.outside && (seen.is_in_library || within.anywhere);
                let of_missing = unknown.missing && within.anywhere;
                // A missing declaration in the local namespace could shadow a global.
                let is_hidden = !seen.is_first && (seen.is_damaged || unknown.inside);
                let all = seen.all.iter().map(|(number, is_everywhere)| Overload {
                    function: &self.functions[*number as usize],
                    is_everywhere: *is_everywhere && !is_hidden,
                });
                Some(Answer::Functions(Rc::new(Functions {
                    all: all.collect(),
                    covers_all: seen.covers_all,
                    has_more: seen.has_more(unknown) || of_packages || of_missing,
                })))
            }
            Question::Arguments { function, position } => Some(Answer::Arguments(
                self.arguments.get(&(*function, *position))?,
            )),
            Question::Member { of, name } => self.members.get(&(*of, *name)).map(Answer::Member),
            // Repository-wide evidence can keep a name open, but it cannot
            // establish a link to a declaration outside the caller's programs.
            Question::Declared {
                file,
                space,
                namespace,
                name,
            } => {
                let unknown = self.programs.unknown(self.file(*file)?);
                let around = namespace.unwrap_or_else(|| Name::of(""));
                // Library entries precede project entries.
                let entries = self.entries.get(&(*space, around, *name));
                let entries = entries.map_or(&[][..], Vec::as_slice);
                let is_in_library = |entry: &Entry| self.is_library(entry.file);
                let is_declared = match namespace {
                    // External packages can import library files indirectly.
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

enum Selected<'p> {
    Function {
        callee: &'p FunctionInfo,
        types: Vec<Type>,
        explicit: Vec<Type>,
        arguments: Vec<Type>,
    },
    BuiltIn(Vec<Type>),
}

impl Signature {
    pub fn takes_the_same(&self, other: &Self) -> bool {
        let mut pairs = self.parameters.iter().zip(&other.parameters);
        self.parameters.len() == other.parameters.len()
            && pairs.all(|(one, other)| match (&one.ty, &other.ty) {
                // A generic parameter can match a concrete type without shadowing it.
                (Some(one), Some(other)) => one == other && one.is_same(other),
                (None, None) => true,
                _ => false,
            })
    }
}

/// Namespace group representative, with path compression.
fn first(group: &mut [usize], mut position: usize) -> usize {
    while group[position] != position {
        group[position] = group[group[position]];
        position = group[position];
    }
    position
}

fn share_one(one: &[u32], other: &[u32]) -> bool {
    let (few, many) = if one.len() < other.len() {
        (one, other)
    } else {
        (other, one)
    };
    few.iter()
        .any(|program| many.binary_search(program).is_ok())
}

fn within(name: &Path, namespace: &str) -> Within {
    match &name.namespace {
        Some(namespace) => Within::only(namespace),
        None => Within::from(namespace),
    }
}

impl Seen {
    /// A valid program cannot redeclare a type or variable in the same namespace.
    /// Missing code can still shadow a fallback from a lower-priority namespace.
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

    fn has_more(&self, unknown: Unknown) -> bool {
        unknown.inside || self.is_damaged || unknown.is_part && self.is_elsewhere
    }
}
