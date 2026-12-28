//! What stays the same from one run to the next.
//!
//! Numbers of definitions change with every edit. [`Ids`] names definitions by their symbol, and
//! [`answers`] says for every [`Question`] about the project what the answer looks like. A file has
//! to be resolved again only when an answer that it used is another one now.

use rustc_hash::FxHashMap;

use crate::ast::{Item, ItemData, Name, Visibility};
use crate::cfg::Removal;
use crate::project::{CrateId, DefId, Head, ModuleId, Project, Reach, Res, Space, TextPlace};
use crate::types::{Bound, DefTypes, Signature, Ty};

/// Mixes values into 64 bits. The results are kept on disk, so they must not depend on the version
/// of a library.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mixer(u64);

impl Mixer {
    pub(crate) fn new(start: u64) -> Self {
        let mut mixer = Self(0x243f_6a88_85a3_08d3);
        mixer.number(start);
        mixer
    }

    pub(crate) fn number(&mut self, value: u64) {
        let mixed = u128::from(self.0 ^ value ^ 0xa076_1d64_78bd_642f) * 0xe703_7ed1_a0b4_28db;
        self.0 = (mixed as u64) ^ (mixed >> 64) as u64;
    }

    pub(crate) fn flag(&mut self, value: bool) {
        self.number(u64::from(value));
    }

    pub(crate) fn text(&mut self, text: &str) {
        self.bytes(text.as_bytes());
    }

    fn removal(&mut self, removal: Removal) {
        for bits in removal.bits() {
            self.number(bits);
        }
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        self.number(bytes.len() as u64);
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            self.number(u64::from_le_bytes(*word));
        }
        if !rest.is_empty() {
            let mut word = [0; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.number(u64::from_le_bytes(word));
        }
    }

    pub(crate) fn finish(mut self) -> u64 {
        self.number(0);
        self.0
    }
}

pub(crate) fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut mixer = Mixer::new(0);
    mixer.bytes(bytes);
    mixer.finish()
}

fn hash_text(text: &str) -> u64 {
    hash_bytes(text.as_bytes())
}

/// What a file can want to know about the rest of the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Question {
    /// What a definition says, with its types and the names of its members.
    Def(DefId),
    /// Whether a module is a file, and whether it can have names that are not known.
    Module(ModuleId),
    /// What a name means in every scope that has it.
    Scope(Name),
    /// Whether anything in the project has this name.
    Declared(Name),
    /// Members with a name in the impls of a type.
    Inherent(Head, Name),
    /// Traits that have a member with a name.
    TraitsWith(Name),
    /// Impls of a trait for a type, or those for all types.
    Impls(DefId, Option<Head>),
}

#[derive(Debug, Clone, Copy, Default)]
struct Id {
    hash: u64,
    /// How many definitions with the same symbol come before this one.
    position: u32,
    is_known: bool,
}

/// Names of definitions and modules that do not depend on numbers.
#[derive(Debug, Default)]
pub(crate) struct Ids {
    defs: Vec<Id>,
    modules: Vec<Id>,
    /// Everything that a manifest says about a crate.
    crates: Vec<Id>,
}

struct IdBuilder<'p> {
    project: &'p Project,
    ids: Ids,
    /// How often a symbol was seen, by what is around it and its own part.
    seen: FxHashMap<u64, u32>,
}

impl Ids {
    pub(crate) fn new(project: &Project) -> Self {
        let mut builder = IdBuilder {
            project,
            ids: Self {
                defs: vec![Id::default(); project.defs.len()],
                modules: vec![Id::default(); project.modules.len()],
                crates: Vec::new(),
            },
            seen: FxHashMap::default(),
        };
        for number in 0..project.crates.len() as CrateId {
            let id = builder.add(0, &project.crate_descriptor(number));
            builder.ids.crates.push(id);
        }
        for number in 0..project.defs.len() as u32 {
            builder.def(DefId(number));
        }
        for number in 0..project.modules.len() as u32 {
            builder.module(ModuleId(number));
        }
        builder.ids
    }

    pub(crate) fn def(&self, id: DefId) -> u64 {
        self.defs[id.0 as usize].hash
    }

    pub(crate) fn module(&self, id: ModuleId) -> u64 {
        self.modules[id.0 as usize].hash
    }

    /// How many definitions with the same symbol come before this one.
    pub(crate) fn position(&self, id: DefId) -> u32 {
        self.defs[id.0 as usize].position
    }

    pub(crate) fn crate_position(&self, id: CrateId) -> u32 {
        self.crates[id as usize].position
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

    /// A number for a question that a later run understands. `text` gives the text of a name.
    pub(crate) fn key<'t>(&self, question: Question, text: impl Fn(Name) -> &'t str) -> u64 {
        let name = |name: Name| hash_text(text(name));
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
    fn add(&mut self, around: u64, own: &str) -> Id {
        let mut mixer = Mixer::new(around);
        mixer.text(own);
        let position = self.seen.entry(mixer.finish()).or_default();
        mixer.number(u64::from(*position));
        let id = Id {
            hash: mixer.finish(),
            position: *position,
            is_known: true,
        };
        *position += 1;
        id
    }

    fn def(&mut self, id: DefId) -> u64 {
        let known = self.ids.defs[id.0 as usize];
        if known.is_known {
            return known.hash;
        }
        let around = match self.project.around(id) {
            Around::Def(around) => self.def(around),
            Around::Module(around) => self.module(around),
        };
        let found = self.add(around, &self.project.descriptor(id));
        self.ids.defs[id.0 as usize] = found;
        found.hash
    }

    fn module(&mut self, id: ModuleId) -> u64 {
        let known = self.ids.modules[id.0 as usize];
        if known.is_known {
            return known.hash;
        }
        let module = self.project.module(id);
        let hash = match module.def {
            // Symbols do not mention blocks, so all blocks of a function count as one.
            Some(def) if module.is_block => match self.project.around(def) {
                Around::Def(around) => self.def(around),
                Around::Module(around) => self.module(around),
            },
            Some(def) => self.def(def),
            None => self.ids.crates[module.krate as usize].hash,
        };
        self.ids.modules[id.0 as usize] = Id {
            hash,
            position: 0,
            is_known: true,
        };
        hash
    }
}

/// What the symbol of a definition starts with.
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
        // A block belongs to the function that it is in.
        match self.owner(id) {
            Some(owner) if matches!(self.item(id).data, ItemData::Block) => Around::Def(owner),
            _ => Around::Module(def.module),
        }
    }
}

/// Fingerprints of everything that a question can be about.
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
        mixer.text(self.project.names.text(name));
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
                mixer.text(primitive.name());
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

    /// Everything about a definition that code elsewhere can depend on.
    fn def(&self, id: DefId, derived: &[u64]) -> u64 {
        let project = self.project;
        let item: &Item = project.item(id);
        let types = project.types(id);
        let removal = project.def(id).removal;
        let mut mixer = Mixer::new(0);
        let to = &mut mixer;
        to.removal(removal);
        to.flag(item.has_unknown_attribute);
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
            to.removal(*removal);
            self.def_types(to, elsewhere);
        }
        match &item.data {
            ItemData::Struct { shape, fields, .. } => {
                to.number(*shape as u64);
                for field in fields {
                    self.name(to, field.name);
                    self.visibility(to, field.visibility, id);
                    to.removal(field.removal);
                }
            }
            ItemData::Enum { variants, .. } => {
                for variant in variants {
                    self.name(to, variant.name);
                    to.number(variant.shape as u64);
                    to.number(variant.fields.len() as u64);
                    to.removal(variant.removal);
                    for field in &variant.fields {
                        self.name(to, field.name);
                        to.removal(field.removal);
                    }
                }
            }
            ItemData::Trait => self.defs(to, project.with_supers(id).iter().copied()),
            ItemData::Impl {
                is_negative,
                implemented,
                ..
            } => {
                to.flag(*is_negative);
                // Traits from outside have nothing but their name.
                let bounds = item.generics.bounds();
                let bounds = bounds.flat_map(|list| &project.ast(id).bounds[list.range()]);
                for path in bounds.chain(implemented) {
                    let last = project.ast(id).segments(*path).last();
                    self.name(to, last.map_or(Name::NONE, |last| last.name));
                }
                if let Some(header) = project.header(id) {
                    self.defs(to, header.implemented.as_slice().iter().copied());
                    to.flag(header.is_trait);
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
                to.flag(*is_async);
                to.flag(*has_body);
            }
            ItemData::MacroRules { rules, is_exported } => {
                to.text(&rules.text);
                to.flag(*is_exported);
                // It decides what some rules match.
                to.number(u64::from(project.crate_at(project.def(id).module).edition));
            }
            ItemData::MacroCall { arguments, .. } => to.text(&arguments.text),
            _ => {}
        }
        self.defs(to, project.members(id).iter().copied());
        for member in project.members(id) {
            to.removal(project.def(*member).removal);
        }
        to.flag(project.derives_more(id));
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
                mixer.flag(*has_receiver);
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

/// The fingerprint of every answer, by [`Ids::key`]. A question that is not here has no answer.
pub(crate) fn answers(project: &Project, ids: &Ids) -> FxHashMap<u64, u64> {
    let prints = Prints { project, ids };
    let mut answers = FxHashMap::default();
    let key = |question| ids.key(question, |name| project.names.text(name));

    let mut derived = FxHashMap::<DefId, Vec<u64>>::default();
    for (def, implemented) in project.derived() {
        derived.entry(def).or_default().push(ids.def(implemented));
    }
    for number in 0..project.defs.len() as u32 {
        let id = DefId(number);
        if project.is_std(id) {
            continue;
        }
        let derived = derived.get_mut(&id).map_or(&[] as &[u64], |derived| {
            derived.sort_unstable();
            derived
        });
        answers.insert(key(Question::Def(id)), prints.def(id, derived));
    }

    // Scopes have no order, so what they say about a name is added up.
    let mut scopes = FxHashMap::<Name, u64>::default();
    let mut add = |name: Name, mixer: Mixer| {
        let sum = scopes.entry(name).or_default();
        *sum = sum.wrapping_add(mixer.finish());
    };
    // The modules inside each scope with macros, in the order of the text. Which macros the files of
    // a module can see depends on what comes before it.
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
    for number in 0..project.modules.len() as u32 {
        let id = ModuleId(number);
        let module = project.module(id);
        let mut mixer = Mixer::new(0);
        mixer.flag(module.has_foreign_glob);
        mixer.flag(module.has_foreign_trait);
        mixer.flag(module.file.is_some());
        // Blocks share their question with others.
        let sum: &mut u64 = answers.entry(key(Question::Module(id))).or_default();
        *sum = sum.wrapping_add(mixer.finish());
        if module.krate == crate::project::STD {
            continue;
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
            mixer.removal(entry.removal);
            mixer.removal(entry.disputed_by);
            add(name, mixer);
            // Methods of a trait can be called where the trait has another name.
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
                mixer.removal(project.def(*def).removal);
            }
            let modules = inside.get(&id).map_or(&[][..], |modules| modules);
            for def in defs.iter().filter(|_| !modules.is_empty()) {
                let place = project.place_of(*def);
                let before = modules.partition_point(|(module, _)| *module < place);
                mixer.number(before.checked_sub(1).map_or(0, |last| modules[last].1));
            }
            add(name, mixer);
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
    answers
}

/// Mixes in what a file depends on without asking: the crate that it is in and its place there.
pub(crate) fn surroundings(mixer: &mut Mixer, project: &Project, ids: &Ids, module: ModuleId) {
    let krate = project.crate_at(module);
    mixer.number(ids.module(module));
    mixer.flag(project.is_spent);
    mixer.number(u64::from(krate.edition));
    mixer.text(&krate.name);
    if let Some(package) = project.workspace.packages.get(krate.package) {
        mixer.text(&package.directory);
        mixer.flag(package.flags.has_build_script);
        for (name, removal) in &package.flags.other_features {
            mixer.text(name);
            mixer.removal(*removal);
        }
        mixer.number(package.flags.features.len() as u64);
        package
            .flags
            .features
            .iter()
            .for_each(|feature| mixer.text(feature));
    }
    let library = krate.library.map(|(name, library)| (name, Some(library)));
    let mut dependencies = 0u64;
    for (name, found) in krate.dependencies().chain(library) {
        let mut mixer = Mixer::new(0);
        mixer.text(project.names.text(name));
        mixer.number(found.map_or(0, |found| ids.module(project.crates[found as usize].root)));
        dependencies = dependencies.wrapping_add(mixer.finish());
    }
    mixer.number(dependencies);
}
