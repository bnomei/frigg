//! Stable question keys and answer fingerprints for incremental Rust resolution.
//! Run-local definition numbers can shift after edits; persisted dependencies use
//! symbol keys and name spellings instead.

use frigg_scip::{Key, Mixer, Symbols};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::ast::{Item, ItemData, Name, Visibility};
use crate::cfg::Removal;
use crate::project::{DefId, Head, ModuleId, Project, Reach, Res, Space, TextPlace};
use crate::types::{Bound, DefTypes, Signature, Target, Ty};
use crate::work::min_work;

fn mix_flag(mixer: &mut Mixer, value: bool) {
    mixer.number(u64::from(value));
}

fn mix_text(mixer: &mut Mixer, text: &str) {
    mixer.bytes(text.as_bytes());
}

fn mix_removal(mixer: &mut Mixer, removal: Removal) {
    for bits in removal.bits() {
        mixer.number(bits);
    }
}

fn hash_text(text: &str) -> u64 {
    let mut mixer = Mixer::new(0);
    mixer.bytes(text.as_bytes());
    mixer.finish()
}

/// Dependencies recorded during resolution, before conversion to stable keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Question {
    /// Signature, members and resolution-relevant attributes.
    Def(DefId),
    /// File presence and possible foreign imports.
    Module(ModuleId),
    /// Bindings of one spelling across all scopes.
    Scope(Name),
    /// Project-wide name presence.
    Declared(Name),
    /// Inherent members by receiver head and name.
    Inherent(Head, Name),
    /// Traits declaring this member name.
    TraitsWith(Name),
    /// Trait impls for a receiver head or the blanket impl bucket.
    Impls(DefId, Option<Head>),
}

/// Maps run-local IDs to stable SCIP keys.
#[derive(Debug, Default)]
pub(crate) struct Ids {
    defs: Vec<Option<Key>>,
    modules: Vec<Option<Key>>,
    /// Variants, named fields and type parameters.
    parts: FxHashMap<Target, Key>,
    /// Precomputed `hash_text` values for shared `project.names`.
    name_hashes: Vec<u64>,
}

struct IdBuilder<'p> {
    project: &'p Project,
    symbols: &'p mut Symbols,
    ids: Ids,
}

impl Ids {
    pub(crate) fn new(project: &Project, symbols: &mut Symbols) -> Self {
        let name_hashes = project
            .names
            .texts()
            .iter()
            .map(|text| hash_text(text))
            .collect();
        let ids = Self {
            defs: vec![None; project.defs.len()],
            modules: vec![None; project.modules.len()],
            parts: FxHashMap::default(),
            name_hashes,
        };
        let mut builder = IdBuilder {
            project,
            symbols,
            ids,
        };
        for (number, krate) in (0..).zip(&project.crates) {
            let key = project.name_crate(builder.symbols, number);
            builder.ids.modules[krate.root.0 as usize] = Some(key);
        }
        for number in 0..project.defs.len() as u32 {
            builder.def(DefId(number));
        }
        for number in 0..project.modules.len() as u32 {
            builder.module(ModuleId(number));
        }
        builder.ids
    }

    pub(crate) fn symbol(&self, target: Target) -> Option<frigg_scip::Target> {
        let key = match target {
            Target::Def(def) => self.defs[def.0 as usize],
            Target::Module(module) => self.modules[module.0 as usize],
            Target::Variant(..) | Target::Field(..) | Target::Parameter(..) => {
                self.parts.get(&target).copied()
            }
            Target::Local(number) => return Some(frigg_scip::Target::Local(number)),
            Target::Outside | Target::Open => None,
        };
        key.map(Into::into)
    }

    pub(crate) fn def_key(&self, id: DefId) -> Option<Key> {
        self.defs[id.0 as usize]
    }

    fn def(&self, id: DefId) -> u64 {
        self.defs[id.0 as usize].map_or(0, Key::number)
    }

    fn module(&self, id: ModuleId) -> u64 {
        self.modules[id.0 as usize].map_or(0, Key::number)
    }

    fn head(&self, head: Head) -> u64 {
        let (kind, inner) = match head {
            Head::Adt(def) => (0, self.def(def)),
            Head::Primitive(primitive) => (1, hash_text(primitive.name())),
            Head::Ref => (2, 0),
            Head::Pointer => (3, 0),
            Head::Slice => (4, 0),
            Head::Array => (5, 0),
            Head::Tuple => (6, 0),
            Head::Function => (7, 0),
            Head::Dyn(def) => (8, self.def(def)),
            Head::Never => (9, 0),
            Head::External => (10, 0),
        };
        let mut mixer = Mixer::new(kind);
        mixer.number(inner);
        mixer.finish()
    }

    /// Replace run-local IDs with stable symbol and spelling hashes.
    pub(crate) fn key<'t>(&self, question: Question, text: impl Fn(Name) -> &'t str) -> u64 {
        let name = |name: Name| {
            self.name_hashes
                .get(name.0 as usize)
                .copied()
                .unwrap_or_else(|| hash_text(text(name)))
        };
        let (kind, one, other) = match question {
            Question::Def(def) => (0, self.def(def), 0),
            Question::Module(module) => (1, self.module(module), 0),
            Question::Scope(asked) => (2, name(asked), 0),
            Question::Declared(asked) => (3, name(asked), 0),
            Question::Inherent(head, asked) => (4, self.head(head), name(asked)),
            Question::TraitsWith(asked) => (5, name(asked), 0),
            Question::Impls(implemented, head) => (
                6,
                self.def(implemented),
                head.map_or(0, |head| self.head(head)),
            ),
        };
        let mut mixer = Mixer::new(kind);
        mixer.number(one);
        mixer.number(other);
        mixer.finish()
    }
}

impl IdBuilder<'_> {
    fn def(&mut self, id: DefId) -> Key {
        if let Some(known) = self.ids.defs[id.0 as usize] {
            return known;
        }
        let around = match self.project.around(id) {
            Around::Def(around) => self.def(around),
            Around::Module(around) => self.module(around),
        };
        let key = self.project.name_def(self.symbols, around, id);
        self.ids.defs[id.0 as usize] = Some(key);
        let parts = &mut self.ids.parts;
        self.project.name_parts(self.symbols, key, id, parts);
        key
    }

    fn module(&mut self, id: ModuleId) -> Key {
        if let Some(known) = self.ids.modules[id.0 as usize] {
            return known;
        }
        let module = self.project.module(id);
        let key = match module.def {
            // Blocks have no separate scope descriptor in the enclosing function's symbol.
            Some(def) if module.is_block => match self.project.around(def) {
                Around::Def(around) => self.def(around),
                Around::Module(around) => self.module(around),
            },
            Some(def) => self.def(def),
            None => unreachable!("the roots of all crates have a symbol"),
        };
        self.ids.modules[id.0 as usize] = Some(key);
        key
    }
}

/// Enclosing symbol for a definition.
pub(crate) enum Around {
    Def(DefId),
    Module(ModuleId),
}

impl Project {
    pub(crate) fn around(&self, id: DefId) -> Around {
        let def = self.def(id);
        if let Some(container) = def.container {
            return Around::Def(container);
        }
        match self.owner(id) {
            Some(owner) if matches!(self.item(id).data, ItemData::Block) => Around::Def(owner),
            _ => Around::Module(def.module),
        }
    }
}

struct Prints<'p> {
    project: &'p Project,
    ids: &'p Ids,
}

impl Prints<'_> {
    fn reach(&self, mixer: &mut Mixer, reach: Reach) {
        match reach {
            Reach::Public => mixer.number(0),
            Reach::Within(module) => mixer.number(self.ids.module(module)),
        }
    }

    fn res(&self, mixer: &mut Mixer, res: Res) {
        let (kind, value) = match res {
            Res::Module(module) => (0, self.ids.module(module)),
            Res::Def(def) => (1, self.ids.def(def)),
            Res::Variant(def, number) => {
                mixer.number(u64::from(number));
                (2, self.ids.def(def))
            }
            Res::Primitive(primitive) => (3, hash_text(primitive.name())),
            Res::External => (4, 0),
            Res::Unknown => (5, 0),
        };
        mixer.number(kind);
        mixer.number(value);
    }

    fn name(&self, mixer: &mut Mixer, name: Name) {
        mix_text(mixer, self.project.names.text(name));
    }

    fn defs(&self, mixer: &mut Mixer, defs: impl ExactSizeIterator<Item = DefId>) {
        mixer.number(defs.len() as u64);
        for def in defs {
            mixer.number(self.ids.def(def));
        }
    }

    fn types(&self, mixer: &mut Mixer, types: &[Ty]) {
        mixer.number(types.len() as u64);
        types.iter().for_each(|ty| self.ty(mixer, ty));
    }

    fn bounds(&self, mixer: &mut Mixer, bounds: &[Bound]) {
        mixer.number(bounds.len() as u64);
        bounds.iter().for_each(|bound| self.bound(mixer, bound));
    }

    fn bound(&self, mixer: &mut Mixer, bound: &Bound) {
        self.defs(mixer, bound.implemented.as_slice().iter().copied());
        self.types(mixer, &bound.arguments);
        mixer.number(bound.bindings.len() as u64);
        for (name, ty) in bound.bindings.iter() {
            self.name(mixer, *name);
            self.ty(mixer, ty);
        }
    }

    fn ty(&self, mixer: &mut Mixer, ty: &Ty) {
        match ty {
            Ty::Unknown => mixer.number(0),
            Ty::External => mixer.number(1),
            Ty::Never => mixer.number(2),
            Ty::Primitive(primitive) => {
                mixer.number(3);
                mix_text(mixer, primitive.name());
            }
            Ty::Adt(def, arguments) => {
                mixer.number(4);
                mixer.number(self.ids.def(*def));
                self.types(mixer, arguments);
            }
            Ty::Ref(is_mutable, inner) => {
                mixer.number(5 + u64::from(*is_mutable));
                self.ty(mixer, inner);
            }
            Ty::Pointer(is_mutable, inner) => {
                mixer.number(7 + u64::from(*is_mutable));
                self.ty(mixer, inner);
            }
            Ty::Slice(inner) => {
                mixer.number(9);
                self.ty(mixer, inner);
            }
            Ty::Array(inner, length) => {
                mixer.number(10);
                mixer.number(length.map_or(0, |length| u64::from(length) + 1));
                self.ty(mixer, inner);
            }
            Ty::Tuple(parts) => {
                mixer.number(11);
                self.types(mixer, parts);
            }
            Ty::Function(parts) => {
                mixer.number(12);
                self.types(mixer, parts);
            }
            Ty::Dyn(bounds) => {
                mixer.number(13);
                self.bounds(mixer, bounds);
            }
            Ty::Impl(bounds) => {
                mixer.number(14);
                self.bounds(mixer, bounds);
            }
            Ty::Parameter(number) => {
                mixer.number(15);
                mixer.number(u64::from(*number));
            }
            Ty::Projection(projection) => {
                mixer.number(16);
                self.ty(mixer, &projection.own);
                mixer.number(self.ids.def(projection.through));
                self.types(mixer, &projection.arguments);
                self.name(mixer, projection.name);
            }
            Ty::Var(_) | Ty::Closure(_) => mixer.number(17),
        }
    }

    fn visibility(&self, mixer: &mut Mixer, visibility: Visibility, id: DefId) {
        let scope = self.project.scope_of(id);
        self.reach(mixer, self.project.reach_of(visibility, id, scope));
    }

    /// Include every definition property visible to another file's resolver.
    fn def(&self, id: DefId, derived: &[u64]) -> u64 {
        let project = self.project;
        let item: &Item = project.item(id);
        let types = project.types(id);
        let removal = project.def(id).removal;
        let mut mixer = Mixer::new(0);
        let to = &mut mixer;
        mix_removal(to, removal);
        mix_flag(to, item.has_unknown_attribute);
        self.name(to, item.name);
        self.name(to, item.macro_name);
        self.visibility(to, item.visibility, id);
        to.number(item.generics.parameters.len() as u64);
        for parameter in &item.generics.parameters {
            self.name(to, parameter.name);
            to.number(parameter.kind as u64);
        }
        self.def_types(to, types);
        if let Some((removal, elsewhere)) = &types.elsewhere {
            mix_removal(to, *removal);
            self.def_types(to, elsewhere);
        }
        match &item.data {
            ItemData::Struct { shape, fields, .. } => {
                to.number(*shape as u64);
                for field in fields {
                    self.name(to, field.name);
                    self.visibility(to, field.visibility, id);
                    mix_removal(to, field.removal);
                }
            }
            ItemData::Enum { variants, .. } => {
                for variant in variants {
                    self.name(to, variant.name);
                    to.number(variant.shape as u64);
                    to.number(variant.fields.len() as u64);
                    mix_removal(to, variant.removal);
                    for field in &variant.fields {
                        self.name(to, field.name);
                        mix_removal(to, field.removal);
                    }
                }
            }
            ItemData::Trait => self.defs(to, project.with_supers(id).iter().copied()),
            ItemData::Impl {
                is_negative,
                implemented,
                ..
            } => {
                mix_flag(to, *is_negative);
                // A potentially active `cfg` impl cannot rule out an opaque derive.
                mix_flag(to, item.cfg.is_some());
                // External traits lack local definition IDs; include their final path names.
                let bounds = item.generics.bounds();
                let bounds = bounds.flat_map(|list| &project.ast(id).bounds[list.range()]);
                for path in bounds.chain(implemented) {
                    let last = project.ast(id).segments(*path).last();
                    self.name(to, last.map_or(Name::NONE, |last| last.name));
                }
                if let Some(header) = project.header(id) {
                    self.defs(to, header.implemented.as_slice().iter().copied());
                    mix_flag(to, header.is_trait);
                    to.number(header.head.map_or(0, |head| self.ids.head(head)));
                }
            }
            ItemData::Function {
                receiver,
                is_async,
                has_body,
                ..
            } => {
                to.number(*receiver as u64);
                mix_flag(to, *is_async);
                mix_flag(to, *has_body);
            }
            ItemData::MacroRules { rules, is_exported } => {
                mix_text(to, &rules.text);
                mix_flag(to, *is_exported);
                // Fragment matching uses the defining crate's edition.
                to.number(u64::from(project.crate_at(project.def(id).module).edition));
            }
            ItemData::MacroCall { arguments, .. } => mix_text(to, &arguments.text),
            _ => {}
        }
        self.defs(to, project.members(id).iter().copied());
        for member in project.members(id) {
            mix_removal(to, project.def(*member).removal);
        }
        mix_flag(to, project.derives_more(id));
        derived
            .iter()
            .for_each(|implemented| to.number(*implemented));
        mixer.finish()
    }

    fn def_types(&self, mixer: &mut Mixer, types: &DefTypes) {
        for (number, default) in &types.defaults {
            mixer.number(u64::from(*number));
            self.ty(mixer, default);
        }
        mixer.number(u64::from(types.parameters));
        mixer.number(types.predicates.len() as u64);
        for (own, bound) in &types.predicates {
            self.ty(mixer, own);
            self.bound(mixer, bound);
        }
        self.signature(mixer, &types.signature);
    }

    fn signature(&self, mixer: &mut Mixer, signature: &Signature) {
        match signature {
            Signature::None => mixer.number(0),
            Signature::Function {
                parameters,
                has_receiver,
                result,
            } => {
                mixer.number(1);
                self.types(mixer, parameters);
                mix_flag(mixer, *has_receiver);
                self.ty(mixer, result);
            }
            Signature::Value(ty) => {
                mixer.number(2);
                self.ty(mixer, ty);
            }
            Signature::Associated(bounds) => {
                mixer.number(3);
                self.bounds(mixer, bounds);
            }
            Signature::Struct(fields) => {
                mixer.number(4);
                self.types(mixer, fields);
            }
            Signature::Enum(variants) => {
                mixer.number(5);
                variants.iter().for_each(|fields| self.types(mixer, fields));
            }
            Signature::Impl { own, implemented } => {
                mixer.number(6);
                self.ty(mixer, own);
                self.bounds(mixer, implemented.as_slice());
            }
        }
    }
}

/// Implicit dependency on a file's crate context and work allowance.
pub(crate) fn key_of_file(path: &str) -> u64 {
    let mut mixer = Mixer::new(7);
    mixer.bytes(path.as_bytes());
    mixer.finish()
}

/// Precompute fingerprints by stable question or file key. Missing keys represent misses.
pub(crate) fn answers(project: &Project, ids: &Ids) -> FxHashMap<u64, u64> {
    let prints = Prints { project, ids };
    let key = |question| ids.key(question, |name| project.names.text(name));

    let mut derived = FxHashMap::<DefId, Vec<u64>>::default();
    for (def, implemented) in project.derived() {
        derived.entry(def).or_default().push(ids.def(implemented));
    }
    derived
        .values_mut()
        .for_each(|derived| derived.sort_unstable());
    let defs = (0..project.defs.len() as u32).into_par_iter().map(DefId);
    let defs = defs.filter(|id| !project.is_std(*id)).map(|id| {
        let derived = derived.get(&id).map_or(&[][..], Vec::as_slice);
        (key(Question::Def(id)), prints.def(id, derived))
    });
    let mut answers = FxHashMap::from_iter(defs.collect::<Vec<_>>());

    // Textual macro scope depends on which child modules precede each macro.
    // Hash ordered prefixes so movement across a module boundary invalidates callers.
    let mut inside = FxHashMap::<ModuleId, Vec<(TextPlace, u64)>>::default();
    for number in 0..project.modules.len() as u32 {
        let module = project.module(ModuleId(number));
        if let (Some(parent), Some(def), false) = (module.parent, module.def, module.is_block)
            && project.module(parent).macros().next().is_some()
        {
            let entry = (project.place_of(def), ids.module(ModuleId(number)));
            inside.entry(parent).or_default().push(entry);
        }
    }
    for modules in inside.values_mut() {
        modules.sort_unstable();
        let mut sum = 0;
        for (_, module) in modules {
            let mut mixer = Mixer::new(sum);
            mixer.number(*module);
            sum = mixer.finish();
            *module = sum;
        }
    }
    let modules = (0..project.modules.len() as u32)
        .into_par_iter()
        .map(ModuleId);
    let modules = modules.map(|id| {
        let module = project.module(id);
        let mut said = Vec::new();
        let mut add = |name: Name, mixer: Mixer| said.push((name, mixer.finish()));
        let mut mixer = Mixer::new(0);
        mix_flag(&mut mixer, module.has_foreign_glob);
        mix_flag(&mut mixer, module.has_foreign_trait);
        mix_flag(&mut mixer, module.file.is_some());
        let answer = (key(Question::Module(id)), mixer.finish());
        if module.krate == crate::project::STD {
            return (answer, said);
        }
        let start = |kind: u64| {
            let mut mixer = Mixer::new(kind);
            mixer.number(ids.module(id));
            mixer
        };
        for (name, space, entry) in module.entries() {
            let mut mixer = start(space as u64);
            prints.res(&mut mixer, entry.res);
            prints.reach(&mut mixer, entry.reach);
            mixer.number(u64::from(entry.rank));
            mix_removal(&mut mixer, entry.removal);
            mix_removal(&mut mixer, entry.disputed_by);
            add(name, mixer);
            // Importing a trait under an alias also exposes methods under its original identity.
            if let (Space::Types, Res::Def(def)) = (space, entry.res)
                && project.is_trait(def)
                && project.item(def).name != name
            {
                mixer.number(1);
                add(project.item(def).name, mixer);
            }
        }
        for def in module.unnamed_traits() {
            let mut mixer = start(3);
            mixer.number(ids.def(*def));
            add(project.item(*def).name, mixer);
        }
        for (name, defs) in module.macros() {
            let mut mixer = start(4);
            prints.defs(&mut mixer, defs.iter().copied());
            for def in defs {
                mix_removal(&mut mixer, project.def(*def).removal);
            }
            let modules = inside.get(&id).map_or(&[][..], |modules| modules);
            for def in defs.iter().filter(|_| !modules.is_empty()) {
                let place = project.place_of(*def);
                let before = modules.partition_point(|(module, _)| *module < place);
                mixer.number(before.checked_sub(1).map_or(0, |last| modules[last].1));
            }
            add(name, mixer);
        }
        (answer, said)
    });
    // Wrapping sums make per-name fingerprints independent of scope order.
    let mut scopes = FxHashMap::<Name, u64>::default();
    for ((key, answer), said) in modules.collect::<Vec<_>>() {
        // Multiple blocks can contribute to the same module key.
        let sum: &mut u64 = answers.entry(key).or_default();
        *sum = sum.wrapping_add(answer);
        for (name, print) in said {
            let sum = scopes.entry(name).or_default();
            *sum = sum.wrapping_add(print);
        }
    }
    for (name, sum) in scopes {
        answers.insert(key(Question::Scope(name)), sum);
    }

    for name in project.declared() {
        answers.insert(key(Question::Declared(name)), 1);
    }
    let pairs = |pairs: &[(DefId, DefId)]| {
        let mut mixer = Mixer::new(0);
        prints.defs(&mut mixer, pairs.iter().map(|pair| pair.0));
        prints.defs(&mut mixer, pairs.iter().map(|pair| pair.1));
        mixer.finish()
    };
    for ((head, name), members) in project.all_inherent() {
        answers.insert(key(Question::Inherent(*head, *name)), pairs(members));
    }
    for (name, members) in project.all_traits_with() {
        answers.insert(key(Question::TraitsWith(*name)), pairs(members));
    }
    for ((implemented, head), impls) in project.all_trait_impls() {
        let mut mixer = Mixer::new(0);
        prints.defs(&mut mixer, impls.iter().copied());
        answers.insert(key(Question::Impls(*implemented, *head)), mixer.finish());
    }
    for (path, module) in project.files.iter().zip(&project.module_of_file) {
        // A smaller per-file allowance can change which references remain open.
        let mut mixer = Mixer::new(min_work(project.files.len()) as u64);
        mix_flag(&mut mixer, project.unread.any);
        mix_flag(&mut mixer, project.unread.manifests);
        if let Some(module) = module {
            surroundings(&mut mixer, project, ids, *module);
        }
        answers.insert(key_of_file(path), mixer.finish());
    }
    answers
}

/// Include module identity, crate settings and visible dependencies in file invalidation.
fn surroundings(mixer: &mut Mixer, project: &Project, ids: &Ids, module: ModuleId) {
    let krate = project.crate_at(module);
    mixer.number(ids.module(module));
    mix_flag(mixer, project.is_spent);
    mix_flag(mixer, krate.has_macro_imports);
    mixer.number(u64::from(krate.edition));
    mix_text(mixer, &krate.name);
    if let Some(package) = project.workspace.packages.get(krate.package) {
        mix_text(mixer, &package.directory);
        mix_flag(mixer, package.flags.has_build_script);
        for (name, removal) in &package.flags.other_features {
            mix_text(mixer, name);
            mix_removal(mixer, *removal);
        }
        mixer.number(package.flags.features.len() as u64);
        package
            .flags
            .features
            .iter()
            .for_each(|feature| mix_text(mixer, feature));
    }
    let library = krate.library.map(|(name, library)| (name, Some(library)));
    let mut dependencies = 0u64;
    for (name, found) in krate.dependencies().chain(library) {
        let mut mixer = Mixer::new(0);
        mix_text(&mut mixer, project.names.text(name));
        mixer.number(found.map_or(0, |found| ids.module(project.crates[found as usize].root)));
        dependencies = dependencies.wrapping_add(mixer.finish());
    }
    mixer.number(dependencies);
}
