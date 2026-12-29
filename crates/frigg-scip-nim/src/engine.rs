//! What a file knows while it is read from top to bottom: the names in scope, and what types are.
//!
//! [`crate::code`] goes through the code with it, and [`crate::overloads`] chooses between
//! routines with the same name.

use std::cell::OnceCell;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use frigg_scip::{Budget, Key, Name, SymbolKind};
use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{
    Body, Branch, Declared, Field, Generic, Ident, Item, Keyword, Pointer, RoutineKind, TypeCode,
    What, excludes, is_certain, name_of,
};
use crate::lower::MAX_CODE;
use crate::overloads::{has_parameter, wanted};
use crate::project::{Answer, FileAnswer, ModuleAnswer, NamesAnswer, Question, World, address};
use crate::syntax::{NodeExt, parse};
use crate::types::{
    Basic, Decl, Id, MAX_INJECTS, Meaning, Member, Nominal, ParameterDecl, Part, RoutineDecl,
    Signature, Ty,
};

/// How far aliases and parent types are followed. They can lead back to themselves.
const MAX_STEPS: usize = 64;

/// A declaration that a name can refer to.
#[derive(Debug, Clone)]
pub(crate) enum DeclRef<'p> {
    Project(&'p Decl),
    Local(Rc<Decl>),
}

impl Deref for DeclRef<'_> {
    type Target = Decl;

    fn deref(&self) -> &Decl {
        match self {
            Self::Project(decl) => decl,
            Self::Local(decl) => decl,
        }
    }
}

/// Which names are looked up again where the code around them is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Again {
    Never,
    /// In a generic routine: those that several routines have.
    Shared,
    /// In a template: also those in `value.name`.
    Dotted,
}

/// What a name in scope stands for.
#[derive(Debug, Clone)]
pub(crate) enum Binding<'p> {
    Decl(DeclRef<'p>),
    /// Something without a declaration in the code, such as `result`, or a name that a template
    /// declares around the code that it gets.
    Implicit(Ty, Mention),
}

#[derive(Debug, Clone)]
struct Entry<'p> {
    depth: u32,
    branches: Rc<[Branch]>,
    binding: Binding<'p>,
}

/// Everything that a name can mean at some place, from the inside to the outside.
#[derive(Debug, Default)]
pub(crate) struct Candidates<'p> {
    /// With a number that is the same for those of the same scope.
    pub all: Vec<(u32, DeclRef<'p>)>,
    /// Those of them that are there only if a `when` says so. Without them the name means
    /// something else.
    pub maybe: Vec<Id>,
    /// The type of something without a declaration, which hides everything further outside.
    pub implicit: Option<(Ty, Mention)>,
    /// Whether something without a declaration is further outside than all of them.
    pub is_behind: bool,
    /// Whether a module that is not part of the project could have the name too.
    pub is_open: bool,
    /// Whether anything in the project has the name.
    pub exists: bool,
    /// Whether the standard library declares the name.
    pub is_common: bool,
    /// Whether everything is declared later in the file.
    pub is_late: bool,
}

impl<'p> Candidates<'p> {
    fn add(&mut self, names: &NamesAnswer<'p>, seen: &mut FxHashSet<Id>, budget: &Budget) {
        if budget.spend(8 * names.decls.len()) {
            for decl in names.decls.iter().filter(|decl| seen.insert(decl.id)) {
                self.all.push((0, DeclRef::Project(decl)));
                self.maybe.extend(decl.is_maybe.then_some(decl.id));
            }
            self.maybe.extend(names.maybe.iter());
        }
        self.is_open = names.is_open;
        self.exists = names.exists;
        self.is_common = names.is_common;
    }

    /// Whether this is what the name means only if a `when` says so, and there is something else.
    pub(crate) fn is_maybe(&self, decl: &Decl) -> bool {
        (self.all.len() > 1 || self.is_behind) && self.maybe.contains(&decl.id)
    }

    /// Whether only a package that is not in the repository can have the name.
    pub(crate) fn is_outside(&self) -> bool {
        self.all.is_empty() && self.implicit.is_none() && self.is_open && !self.exists
    }
}

/// What is known about a place in the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mention {
    Refer(Id),
    Outside,
    /// Nothing that is seen from here has the name. It is open if another part of the file does.
    Nowhere,
    Open,
}

/// Something that the file declares.
#[derive(Debug, Clone)]
pub(crate) struct Defined {
    pub at: (u32, u32),
    pub id: Id,
    pub kind: SymbolKind,
    pub of_type: Option<Key>,
    pub implements: Vec<Key>,
}

/// The routine around the current place.
#[derive(Debug, Clone)]
pub(crate) struct Frame {
    pub result: Ty,
}

/// Converters by the declared type that they take. Those that can take several are under `None`.
type Converters<'p> = FxHashMap<Option<Id>, Vec<&'p Decl>>;

pub(crate) struct Engine<'a, 'p> {
    pub text: &'a str,
    world: &'a dyn World<'p>,
    pub path: Name,
    pub file: Option<FileAnswer<'p>>,
    /// Symbols of the names that an item declares, by their [`address`].
    pub ids: FxHashMap<usize, Id>,
    /// The type parameters of the declaration that is read.
    generics: Vec<Name>,
    scopes: FxHashMap<Name, Vec<Entry<'p>>>,
    /// All names that were in a scope, and words that a macro could make a name of.
    pub words: FxHashSet<Name>,
    /// The names of every open scope.
    opened: Vec<Vec<Name>>,
    /// All declarations of the file, for what is used before its place.
    own: Option<FxHashMap<Name, Vec<(usize, &'p Decl)>>>,
    /// The number of the declaration whose code is read, which sees only those before it.
    pub before: usize,
    /// Members and declarations of types that only this file knows.
    members: FxHashMap<(Id, Name), Rc<Member>>,
    local_types: FxHashMap<u32, Rc<Decl>>,
    pub locals: u32,
    /// Types that were found since the project was put together.
    inferred: FxHashMap<Id, Ty>,
    pub branches: Rc<[Branch]>,
    pub frames: Vec<Frame>,
    pub mentions: Vec<(u32, u32, Mention)>,
    pub defined: Vec<Defined>,
    /// Nothing is said about the names while this is set.
    pub is_silent: bool,
    /// Whether the module is only read for what it declares. Then everything in it is seen from
    /// everywhere.
    is_outline: bool,
    /// Names that a template declares only for the code that it gets.
    pub lent: Vec<Name>,
    /// The types of the module whose declaration was read, of which the values are there for sure.
    pub read_types: FxHashSet<Id>,
    /// Whether something was nested too deep. What it declares is not known, so from then on no
    /// name is certain.
    pub is_cut: bool,
    /// What the file declares for others, by the places of the names.
    pub items: FxHashMap<u32, (&'a Item, &'p Decl)>,
    /// Those of them that were found in the current block after a call.
    pub found_items: Vec<&'p Decl>,
    /// The parameters of the templates around the current place. They take the place of any name.
    pub placeholders: Vec<(Name, Id)>,
    /// The names of the blocks around the current place.
    pub labels: Vec<(Name, Id)>,
    /// What the routines around the current place do with names.
    pub again: Again,
    /// Whether the names in it mean what they mean at the place of the call.
    pub is_dirty: bool,
    /// Whether the next expression is what a loop goes through.
    pub is_loop: bool,
    /// Whether the last call was one of an iterator.
    pub was_iterator: bool,
    /// The number of the last `when`.
    pub whens: u32,
    /// How many macros are around that can make anything of the code.
    pub macros: u32,
    converters: OnceCell<Converters<'p>>,
}

/// Words of the language that stand for types.
fn keyword(name: Name) -> Option<Basic> {
    static WORDS: OnceLock<FxHashMap<Name, Basic>> = OnceLock::new();
    let words = WORDS.get_or_init(|| {
        let words = [
            "ref", "ptr", "object", "enum", "tuple", "proc", "iterator", "distinct",
        ];
        let words = words.into_iter();
        words
            .filter_map(|word| Some((Name::of(word), Basic::from_name(word)?)))
            .collect()
    });
    words.get(&name).copied()
}

impl<'a, 'p> Engine<'a, 'p> {
    pub(crate) fn new(world: &'a dyn World<'p>, path: Name, text: &'a str) -> Self {
        let file = match world.ask(Question::File(path)) {
            Some(Answer::File(file)) => Some(file),
            _ => None,
        };
        Self {
            text,
            world,
            path,
            file,
            ids: FxHashMap::default(),
            generics: Vec::new(),
            scopes: FxHashMap::default(),
            words: FxHashSet::default(),
            opened: vec![Vec::new()],
            own: None,
            before: usize::MAX,
            members: FxHashMap::default(),
            local_types: FxHashMap::default(),
            locals: 0,
            lent: Vec::new(),
            read_types: FxHashSet::default(),
            inferred: FxHashMap::default(),
            branches: Rc::default(),
            frames: Vec::new(),
            mentions: Vec::new(),
            defined: Vec::new(),
            is_silent: false,
            is_outline: false,
            is_cut: false,
            items: FxHashMap::default(),
            found_items: Vec::new(),
            placeholders: Vec::new(),
            labels: Vec::new(),
            again: Again::Never,
            is_dirty: false,
            is_loop: false,
            was_iterator: false,
            whens: 0,
            macros: 0,
            converters: OnceCell::new(),
        }
    }

    /// Reads a module for what it declares, and nothing else.
    pub(crate) fn outline(world: &'a dyn World<'p>, path: Name, text: &'a str) -> Self {
        Self {
            is_outline: true,
            is_silent: true,
            ..Self::new(world, path, text)
        }
    }

    pub(crate) fn budget(&self) -> &'a Budget {
        self.world.budget()
    }

    pub(crate) fn home(&self) -> Name {
        self.file.map_or(self.path, |file| file.home)
    }

    /// Whether a module shows this one its private fields.
    fn is_home(&self, module: Name) -> bool {
        let friends = self.file.map_or(&[][..], |file| file.friends);
        let is_counted = self.budget().spend(friends.len() / 8);
        module == self.home() || is_counted && friends.contains(&module)
    }

    pub(crate) fn ask(&self, question: Question) -> Option<Answer<'p>> {
        self.world.ask(question)
    }

    /// Whether anything in the project has a name.
    pub(crate) fn is_known(&self, node: Node<'_>) -> bool {
        let name = name_of(node.text(self.text));
        if self.words.contains(&name) {
            return true;
        }
        let question = Question::Names {
            file: self.path,
            name,
        };
        matches!(self.ask(question), Some(Answer::Names(names)) if names.exists)
    }

    pub(crate) fn new_local(&mut self) -> Id {
        self.locals += 1;
        Id::Local(self.locals - 1)
    }

    pub(crate) fn mention(&mut self, node: Node<'_>, mention: Mention) {
        if !self.is_silent {
            let is_incomplete = self.file.is_some_and(|file| file.is_incomplete);
            let mention = match mention {
                Mention::Outside if is_incomplete => Mention::Open,
                _ if self.is_cut => Mention::Open,
                _ => mention,
            };
            let range = node.name_range();
            self.mentions
                .push((range.start as u32, range.end as u32, mention));
        }
    }

    pub(crate) fn open_scope(&mut self) {
        self.opened.push(Vec::new());
    }

    /// Returns the names that were declared in it.
    pub(crate) fn close_scope(&mut self) -> Vec<Name> {
        // The scope of the module stays.
        if self.opened.len() < 2 {
            return Vec::new();
        }
        let names = self.opened.pop().unwrap_or_default();
        for name in &names {
            if let Some(entries) = self.scopes.get_mut(name) {
                entries.pop();
            }
        }
        names
    }

    pub(crate) fn bind(&mut self, name: Name, binding: Binding<'p>) {
        let depth = self.opened.len() as u32;
        self.words.insert(name);
        self.scopes.entry(name).or_default().push(Entry {
            depth,
            branches: self.branches.clone(),
            binding,
        });
        if let Some(names) = self.opened.last_mut() {
            names.push(name);
        }
    }

    /// Whether the last thing with this name in the scope is one that is not known.
    pub(crate) fn is_hidden(&self, name: Name) -> bool {
        let entry = self.scopes.get(&name).and_then(|entries| entries.last());
        entry.is_some_and(|entry| {
            entry.depth == self.opened.len() as u32
                && Rc::ptr_eq(&entry.branches, &self.branches)
                && matches!(entry.binding, Binding::Implicit(Ty::Unknown, Mention::Open))
        })
    }

    /// The local variable that another alternative of a `when` declares under this name.
    pub(crate) fn twin(&self, name: Name) -> Option<&Decl> {
        let depth = self.opened.len() as u32;
        let entry = self.scopes.get(&name)?.last()?;
        if !self.budget().spend(self.branches.len()) {
            return None;
        }
        match &entry.binding {
            Binding::Decl(decl)
                if entry.depth == depth
                    && matches!(decl.meaning, Meaning::Value { .. })
                    && excludes(&entry.branches, &self.branches) =>
            {
                Some(decl)
            }
            _ => None,
        }
    }

    /// What makes other types out of arguments.
    pub(crate) fn converters(&self) -> &Converters<'p> {
        self.converters.get_or_init(|| {
            let mut found = Converters::default();
            let Some(Answer::Names(names)) = self.ask(Question::Converters(self.path)) else {
                return found;
            };
            for decl in names.decls.iter() {
                if !self.budget().spend(16) {
                    break;
                }
                let routine = decl.routine();
                if let Some(parameter) = routine.and_then(|routine| routine.parameters.first()) {
                    let (taken, _) = self.object(&parameter.ty);
                    let id = match taken {
                        Ty::Named { id, .. } if self.is_nominal(&taken) => Some(id),
                        _ => None,
                    };
                    found.entry(id).or_default().push(*decl);
                }
            }
            found
        })
    }

    /// What the module declares under a name, wherever that is, with the numbers.
    fn own(&mut self, name: Name) -> Vec<(usize, &'p Decl)> {
        let decls = self.file.map_or(&[][..], |file| file.decls);
        let budget = self.world.budget();
        let own = self.own.get_or_insert_with(|| {
            let mut own: FxHashMap<Name, Vec<(usize, &Decl)>> = FxHashMap::default();
            if budget.spend(decls.len()) {
                let decls = decls.iter().enumerate();
                decls.for_each(|(at, decl)| own.entry(decl.name).or_default().push((at, decl)));
            }
            own
        });
        let found = own.get(&name).map_or(&[][..], Vec::as_slice);
        // Whoever asked looks at all of them, and they lie apart in memory.
        match budget.spend(32 * found.len()) {
            true => found.to_vec(),
            false => Vec::new(),
        }
    }

    /// Whether the module declares a type before the declaration with this number.
    fn is_before(&mut self, ty: &Ty, before: usize) -> bool {
        let Ty::Named { id, .. } = ty else {
            return false;
        };
        let name = self.type_decl(*id).map(|decl| decl.name);
        let own = name.map_or(Vec::new(), |name| self.own(name));
        own.iter().any(|(at, decl)| decl.id == *id && *at < before)
    }

    /// Everything that a name can mean. The search ends at the first thing that hides all others,
    /// unless `all` asks for more.
    pub(crate) fn candidates(&mut self, name: Name, all: bool) -> Candidates<'p> {
        let mut found = Candidates::default();
        let mut seen = FxHashSet::default();
        let budget = self.budget();
        let entries = self.scopes.get(&name).map_or(&[][..], Vec::as_slice);
        if !budget.spend(entries.len()) {
            return found;
        }
        // What all alternatives declare is there for certain.
        let mut twins = FxHashSet::default();
        let each = 1 + self.branches.len();
        if entries.iter().any(|entry| !entry.branches.is_empty())
            && budget.spend(8 * each * entries.len())
        {
            let mut all: FxHashMap<Id, Vec<&[Branch]>> = FxHashMap::default();
            let mut uneven = FxHashSet::default();
            for entry in entries {
                if let Binding::Decl(decl) = &entry.binding {
                    let both = entry.branches.iter().zip(&*self.branches);
                    let shared = both.take_while(|(one, other)| one == other).count();
                    let rest = &entry.branches[shared..];
                    all.entry(decl.id).or_default().push(rest);
                    // For the project it is not certain if the alternatives differ.
                    if !rest.is_empty() && decl.is_maybe && matches!(decl.id, Id::Key(_)) {
                        uneven.insert(decl.id);
                    }
                }
            }
            let certain = all.iter().filter(|(id, all)| {
                let is_here = all.iter().any(|branches| branches.is_empty());
                is_here || !uneven.contains(id) && is_certain(all, budget)
            });
            twins.extend(certain.map(|(id, _)| *id));
        }
        for entry in entries.iter().rev() {
            // Another alternative of a `when` is never there together with this one.
            if !entry.branches.is_empty()
                && budget.spend(self.branches.len())
                && excludes(&entry.branches, &self.branches)
            {
                continue;
            }
            match &entry.binding {
                Binding::Implicit(ty, mention) => {
                    match found.all.is_empty() {
                        true => found.implicit = Some((ty.clone(), *mention)),
                        false => found.is_behind = true,
                    }
                    found.exists = true;
                    return found;
                }
                Binding::Decl(decl) => {
                    let is_maybe = !entry.branches.is_empty() && !twins.contains(&decl.id);
                    // A template that makes a name of an argument can make a routine of it.
                    let is_unknown = matches!(
                        decl.meaning,
                        Meaning::Value {
                            ty: Ty::Unknown,
                            ..
                        }
                    );
                    found.is_behind |= is_unknown && !found.all.is_empty();
                    if seen.insert(decl.id) {
                        found.all.push((entry.depth, decl.clone()));
                        found.maybe.extend(is_maybe.then_some(decl.id));
                    }
                    if !decl.is_overloadable() && !all && !is_maybe {
                        found.exists = true;
                        return found;
                    }
                }
            }
        }
        if self.is_outline {
            let before = self.before;
            for (at, decl) in self.own(name) {
                // The values of enumerations come after everything else.
                let is_seen = match &decl.meaning {
                    Meaning::EnumValue { ty, .. } => self.is_before(ty, before),
                    _ => at < before,
                };
                let is_value = matches!(decl.meaning, Meaning::EnumValue { .. });
                if (is_seen || is_value) && seen.insert(decl.id) {
                    found.all.push((1, DeclRef::Project(decl)));
                    found
                        .maybe
                        .extend((decl.is_maybe || !is_seen).then_some(decl.id));
                }
            }
            let maybe = found.maybe.iter().collect::<FxHashSet<_>>();
            let is_end = |(_, decl): &(u32, DeclRef<'p>)| {
                !decl.is_overloadable() && !maybe.contains(&decl.id)
            };
            if !all && budget.spend(found.all.len()) && found.all.iter().any(is_end) {
                found.exists = true;
                return found;
            }
        }
        if !self.is_outline {
            // Generic code and templates can use the values of types that come later.
            for (_, decl) in self.own(name) {
                if let Meaning::EnumValue { ty, .. } = &decl.meaning
                    && seen.insert(decl.id)
                {
                    let is_read =
                        matches!(ty, Ty::Named { id, .. } if self.read_types.contains(id));
                    found.is_late |= found.all.is_empty();
                    found.all.push((1, DeclRef::Project(decl)));
                    found
                        .maybe
                        .extend((decl.is_maybe || !is_read).then_some(decl.id));
                }
            }
        }
        if let Some(Answer::Names(names)) = self.ask(Question::Names {
            file: self.path,
            name,
        }) {
            found.add(&names, &mut seen, budget);
        }
        if found.all.is_empty() {
            // Templates and generic code can use what comes later.
            let later = self
                .own(name)
                .into_iter()
                .map(|(_, decl)| decl)
                .filter(|decl| seen.insert(decl.id));
            let later = later.map(|decl| (1, DeclRef::Project(decl))).collect();
            found.all = later;
            found.is_late |= !found.all.is_empty();
        }
        found.exists |= !found.all.is_empty() || self.words.contains(&name);
        // Whoever asked goes through them several times.
        let _ = budget.spend(8 * found.all.len());
        found
    }

    /// The module that a name stands for. `Some(None)` is one that is not part of the project.
    pub(crate) fn module(&self, name: Name) -> Option<Option<ModuleAnswer>> {
        match self.ask(Question::Module {
            file: self.path,
            name,
        }) {
            Some(Answer::Module(module)) => Some(module),
            _ => None,
        }
    }

    /// What a module shows under a name.
    pub(crate) fn exported(&self, module: &ModuleAnswer, name: Name) -> Candidates<'p> {
        let mut found = Candidates::default();
        let question = Question::Exported {
            module: module.path,
            reach: module.reach,
            name,
        };
        if let Some(Answer::Names(names)) = self.ask(question) {
            found.add(&names, &mut FxHashSet::default(), self.budget());
        }
        // Whoever asked goes through them several times.
        let _ = self.budget().spend(8 * found.all.len());
        found
    }

    /// The declaration of a type.
    pub(crate) fn type_decl(&self, id: Id) -> Option<DeclRef<'p>> {
        match id {
            Id::Local(number) => self.local_types.get(&number).cloned().map(DeclRef::Local),
            Id::Key(key) => match self.ask(Question::Type(key))? {
                Answer::Type(decl) => Some(DeclRef::Project(decl)),
                _ => None,
            },
        }
    }

    /// What a value holds, with what was found out about it since.
    pub(crate) fn value_type(&self, decl: &Decl) -> Ty {
        let Meaning::Value { ty, is_var } = &decl.meaning else {
            return Ty::Unknown;
        };
        let ty = match ty {
            Ty::Unknown => self.inferred.get(&decl.id).unwrap_or(ty),
            ty => ty,
        };
        match is_var {
            true => ty.clone().var(),
            false => ty.clone(),
        }
    }

    /// What was found out about the type of something since the project was put together.
    pub(crate) fn found_type(&self, id: Id) -> &Ty {
        self.inferred.get(&id).unwrap_or(&Ty::Unknown)
    }

    /// Keeps the type of something that the project does not know.
    pub(crate) fn infer(&mut self, id: Id, ty: Ty) {
        // Alternatives of a `when` can give the same name different types.
        let is_other = |known: &Ty| !self.branches.is_empty() && *known != ty;
        let ty = match self.inferred.get(&id) {
            Some(known) if is_other(known) => Ty::Unknown,
            _ => ty,
        };
        self.inferred.insert(id, ty);
    }

    // ---- types ----

    /// The type that some code describes.
    pub(crate) fn ty(&mut self, code: &TypeCode) -> Ty {
        let budget = self.budget();
        budget
            .deeper(|| self.read_type(code))
            .unwrap_or(Ty::Unknown)
    }

    fn types(&mut self, codes: &[TypeCode]) -> Vec<Ty> {
        codes.iter().map(|code| self.ty(code)).collect()
    }

    fn read_type(&mut self, code: &TypeCode) -> Ty {
        match code {
            TypeCode::Unknown => Ty::Unknown,
            TypeCode::Value => Ty::Value,
            TypeCode::Number(number) => Ty::Number(*number),
            TypeCode::Name(name) => self.type_named(None, *name, Vec::new()),
            TypeCode::Qualified { module, name } => {
                self.type_named(Some(*module), *name, Vec::new())
            }
            TypeCode::Apply { base, arguments } => {
                let arguments = self.types(arguments);
                match &**base {
                    TypeCode::Name(name) => self.type_named(None, *name, arguments),
                    TypeCode::Qualified { module, name } => {
                        self.type_named(Some(*module), *name, arguments)
                    }
                    _ => Ty::Unknown,
                }
            }
            TypeCode::Ref(inner) => Ty::Ref(self.ty(inner).into()),
            TypeCode::Ptr(inner) => Ty::Ptr(self.ty(inner).into()),
            TypeCode::Var(inner) => Ty::Var(self.ty(inner).into()),
            TypeCode::Not(inner) => Ty::Not(self.ty(inner).into()),
            TypeCode::Tuple(fields) => {
                let parts = fields.iter().map(|field| Part {
                    name: field.name.as_ref().map(Ident::name),
                    id: field
                        .name
                        .as_ref()
                        .and_then(|name| self.ids.get(&address(name)).copied()),
                    ty: self.ty(&field.ty),
                });
                Ty::Tuple(parts.collect())
            }
            TypeCode::Routine {
                parameters,
                result,
                macros,
                is_iterator,
            } => Ty::Routine(Arc::new(Signature {
                parameters: self.types(parameters),
                result: self.result_of(result.as_deref(), macros),
                is_iterator: *is_iterator,
            })),
            TypeCode::Or(types) => Ty::Or(self.types(types).into()),
        }
    }

    fn type_named(&mut self, module: Option<Name>, name: Name, arguments: Vec<Ty>) -> Ty {
        if module.is_none() {
            if !self.budget().spend(self.generics.len() / 8) {
                return Ty::Unknown;
            }
            if let Some(number) = self.generics.iter().rposition(|generic| *generic == name) {
                return Ty::Param(number as u32);
            }
            if let Some(basic) = keyword(name) {
                return basic_type(basic, arguments);
            }
        }
        let candidates = match module {
            None => self.candidates(name, false),
            Some(module) => match self.module(module) {
                Some(Some(module)) => self.exported(&module, name),
                Some(None) => return self.outside(&arguments),
                None => return Ty::Unknown,
            },
        };
        if candidates.is_outside() {
            return self.outside(&arguments);
        }
        let Some(decl) = only_type(&candidates) else {
            return Ty::Unknown;
        };
        match &decl.meaning {
            Meaning::Type(Nominal::Basic(basic)) => basic_type(*basic, arguments),
            Meaning::Type(_) => Ty::Named {
                id: decl.id,
                arguments: arguments.into(),
            },
            // `array[size, int]`, where `size` is a constant.
            Meaning::Value {
                ty: Ty::Number(number),
                ..
            } => Ty::Number(*number),
            _ => Ty::Unknown,
        }
    }

    /// Whether a parameter of this type belongs to the routine, which is not part of its type.
    pub(crate) fn is_sink(&mut self, ty: &TypeCode) -> bool {
        let sink = name_of("sink");
        matches!(ty, TypeCode::Apply { base, .. } if **base == TypeCode::Name(sink))
            && only_type(&self.candidates(sink, false))
                .is_some_and(|decl| decl.meaning == Meaning::Type(Nominal::Basic(Basic::Sink)))
    }

    /// What a package that is not in the repository makes of some types.
    pub(crate) fn outside(&self, types: &[Ty]) -> Ty {
        match types.iter().all(|ty| self.is_foreign(ty)) {
            true => Ty::Outside,
            false => Ty::Unknown,
        }
    }

    /// Whether a type has nothing to do with those that the project declares.
    fn is_foreign(&self, ty: &Ty) -> bool {
        let all = |types: &[Ty]| types.iter().all(|ty| self.is_foreign(ty));
        let is_foreign = self.budget().deeper(|| match self.expanded(ty) {
            Ty::Unknown | Ty::Param(_) | Ty::Choice(_) | Ty::Routine(_) | Ty::Not(_) => false,
            Ty::Outside | Ty::Value | Ty::Number(_) | Ty::FloatLiteral | Ty::Nil | Ty::Void => true,
            Ty::Basic { arguments, .. } | Ty::Or(arguments) => all(&arguments),
            Ty::Named { id, arguments } => {
                self.type_decl(id).is_some_and(|decl| decl.is_library) && all(&arguments)
            }
            Ty::Ref(ty) | Ty::Ptr(ty) | Ty::Var(ty) | Ty::Typedesc(ty) | Ty::Below(ty) => {
                self.is_foreign(&ty)
            }
            Ty::Tuple(parts) => parts.iter().all(|part| self.is_foreign(&part.ty)),
        });
        is_foreign.unwrap_or(false)
    }

    /// Follows other names for a type to the type itself.
    pub(crate) fn expanded(&self, ty: &Ty) -> Ty {
        let mut ty = ty.clone();
        for _ in 0..MAX_STEPS {
            let Ty::Named { id, arguments } = &ty else {
                return ty;
            };
            let Some(decl) = self.type_decl(*id) else {
                return ty;
            };
            let Meaning::Type(Nominal::Alias(target)) = &decl.meaning else {
                return ty;
            };
            ty = target.with(arguments, self.budget());
        }
        Ty::Unknown
    }

    /// What a type is without the names that `distinct` gives it, and without the limits of a range.
    pub(crate) fn in_memory(&self, ty: &Ty) -> Ty {
        let mut ty = self.expanded(ty);
        for _ in 0..MAX_STEPS {
            let base = match &ty {
                Ty::Basic {
                    kind: Basic::Range,
                    arguments,
                } => arguments.first().cloned(),
                Ty::Named { id, arguments } => {
                    let decl = self.type_decl(*id);
                    match decl.as_deref().map(|decl| &decl.meaning) {
                        Some(Meaning::Type(Nominal::Distinct(base))) => {
                            Some(base.with(arguments, self.budget()))
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            let Some(base) = base else {
                break;
            };
            ty = self.expanded(&base);
        }
        ty
    }

    /// The type that an object or a reference to one inherits from.
    pub(crate) fn parent(&self, ty: &Ty) -> Option<Ty> {
        let Ty::Named { id, arguments } = ty else {
            return None;
        };
        let decl = self.type_decl(*id)?;
        let Meaning::Type(Nominal::Object {
            parent: Some(parent),
            ..
        }) = &decl.meaning
        else {
            return None;
        };
        Some(self.expanded(&parent.with(arguments, self.budget())))
    }

    /// The object behind references, and whether there was one.
    pub(crate) fn object(&self, ty: &Ty) -> (Ty, bool) {
        let mut ty = self.expanded(ty.plain());
        let mut is_reference = false;
        for _ in 0..4 {
            let (Ty::Ref(inner) | Ty::Ptr(inner)) = &ty else {
                break;
            };
            is_reference = true;
            ty = self.expanded(inner.plain());
        }
        if let Ty::Named { id, .. } = &ty
            && let Some(decl) = self.type_decl(*id)
            && let Meaning::Type(Nominal::Object { pointer, .. }) = &decl.meaning
        {
            is_reference |= *pointer != Pointer::None;
        }
        (ty, is_reference)
    }

    fn member(&self, of: Id, name: Name) -> Option<MemberRef<'p>> {
        match of {
            Id::Local(_) => self.members.get(&(of, name)).cloned().map(MemberRef::Local),
            Id::Key(key) => match self.ask(Question::Member { of: key, name })? {
                Answer::Member(member) => Some(MemberRef::Project(member)),
                _ => None,
            },
        }
    }

    /// Whether a type could have members that are not known, because it or one that it inherits
    /// from is not part of the project.
    pub(crate) fn is_unclear(&self, ty: &Ty) -> bool {
        let (mut object, _) = self.object(ty);
        for _ in 0..MAX_STEPS {
            match &object {
                Ty::Unknown
                | Ty::Outside
                | Ty::Value
                | Ty::Param(_)
                | Ty::Choice(_)
                | Ty::Or(_) => return true,
                Ty::Named { id, .. } => {
                    let decl = self.type_decl(*id);
                    let nominal = decl.as_deref().map(|decl| &decl.meaning);
                    if let None | Some(Meaning::Type(Nominal::Unknown | Nominal::Concept)) = nominal
                    {
                        return true;
                    }
                }
                _ => return false,
            }
            match self.parent(&object) {
                Some(parent) => (object, _) = self.object(&parent),
                None => return false,
            }
        }
        true
    }

    /// A field that code can use here, with its type.
    pub(crate) fn field(&self, ty: &Ty, name: Name) -> Option<FieldRef> {
        let (mut object, is_reference) = self.object(ty);
        let is_var = is_reference || matches!(ty, Ty::Var(_));
        let as_part = |ty: Ty| match is_var {
            true => ty.var(),
            false => ty,
        };
        if let Ty::Tuple(parts) = &object {
            if !self.budget().spend(parts.len() / 8) {
                return None;
            }
            let part = parts.iter().find(|part| part.name == Some(name))?;
            return Some(FieldRef {
                id: part.id,
                ty: as_part(part.ty.clone()),
                is_library: false,
                is_maybe: false,
            });
        }
        for _ in 0..MAX_STEPS {
            let Ty::Named { id, arguments } = &object else {
                return None;
            };
            if let Some(member) = self.member(*id, name)
                && !matches!(self.type_decl(*id)?.meaning, Meaning::Type(Nominal::Enum))
                && (member.is_exported || self.is_home(member.home))
            {
                let ty = member.ty.with(arguments, self.budget());
                return Some(FieldRef {
                    id: Some(member.id),
                    ty: as_part(ty),
                    is_library: member.is_library,
                    is_maybe: member.is_maybe,
                });
            }
            object = self.parent(&object)?;
            // The parent can be another name for a reference to the object.
            if let Ty::Ref(inner) | Ty::Ptr(inner) = &object {
                object = self.expanded(inner);
            }
        }
        None
    }

    /// A value of an enumeration.
    pub(crate) fn enum_value(&self, ty: &Ty, name: Name) -> Option<(Id, Ty, bool)> {
        let ty = self.expanded(ty.plain());
        let Ty::Named { id, .. } = &ty else {
            return None;
        };
        let Meaning::Type(Nominal::Enum) = self.type_decl(*id)?.meaning else {
            return None;
        };
        let member = self.member(*id, name)?;
        Some((member.id, ty.clone(), member.is_library))
    }

    // ---- declarations ----

    /// Everything that an item says, with the types that its names lead to.
    pub(crate) fn declaration(
        &mut self,
        item: &Item,
        members: &mut Vec<((Id, Name), Member)>,
    ) -> Decl {
        let id = self
            .ids
            .get(&address(&item.name))
            .copied()
            .unwrap_or(Id::Local(u32::MAX));
        let home = self.home();
        let is_library = match id {
            Id::Key(key) => self
                .type_decl(Id::Key(key))
                .is_some_and(|decl| decl.is_library),
            Id::Local(_) => false,
        };
        let outer = std::mem::take(&mut self.generics);
        self.generics = item
            .generics
            .iter()
            .map(|generic| generic.name.name())
            .collect();
        let mut member = |engine: &mut Self, name: &Ident, ty: Ty, field: Option<&Field>| {
            if let Some(own) = engine.ids.get(&address(name)) {
                let member = Member {
                    id: *own,
                    ty,
                    home,
                    is_exported: field.is_none_or(|field| field.is_exported),
                    is_maybe: field.is_some_and(|field| field.is_maybe),
                    is_library,
                };
                members.push(((id, name.name()), member));
            }
        };
        let meaning = match &item.what {
            What::Variable { keyword, ty, .. } => Meaning::Value {
                ty: ty.as_ref().map_or(Ty::Unknown, |ty| self.ty(ty)),
                is_var: *keyword == Keyword::Var,
            },
            What::Routine(routine) => {
                let any = || Ty::basic(Basic::Auto);
                let constraints = item.generics.iter().map(|generic| {
                    let constraint = generic.constraint.as_ref();
                    constraint.map_or_else(any, |constraint| self.ty(constraint))
                });
                let mut constraints = constraints.collect::<Vec<_>>();
                let is_meta = matches!(routine.kind, RoutineKind::Template | RoutineKind::Macro);
                let parameters = routine.parameters.iter().map(|parameter| {
                    let ty = match parameter.says().map(|ty| (ty, ty.typedesc())) {
                        // In `T: typedesc[int]` the name is also one for the type that it gets.
                        Some((_, Some(wanted))) => {
                            let constraint = wanted.map_or_else(any, |wanted| self.ty(wanted));
                            match has_parameter(&constraint) {
                                true => Ty::Typedesc(constraint.into()),
                                false => {
                                    constraints.push(constraint);
                                    self.generics.push(parameter.name.name());
                                    Ty::Typedesc(Ty::Param(constraints.len() as u32 - 1).into())
                                }
                            }
                        }
                        Some((ty, None)) => self.ty(ty),
                        None if is_meta => Ty::basic(Basic::Untyped),
                        None => Ty::Unknown,
                    };
                    // A template puts the argument itself there, which can be a value.
                    let is_sink = !is_meta && parameter.says().is_some_and(|ty| self.is_sink(ty));
                    ParameterDecl {
                        is_sink,
                        name: parameter.name.name(),
                        id: self
                            .ids
                            .get(&address(&parameter.name))
                            .copied()
                            .unwrap_or(Id::Local(u32::MAX)),
                        ty,
                        has_default: parameter.default.is_some(),
                    }
                });
                let parameters = parameters.collect();
                // A damaged state can have more of them than are ever kept.
                let is_vast = routine.is_vast || routine.injects.len() > MAX_INJECTS;
                Meaning::Routine(Box::new(RoutineDecl {
                    kind: routine.kind,
                    parameters,
                    result: match &routine.result {
                        None if is_meta => Ty::Unknown,
                        result => self.result_of(result.as_ref(), &routine.macros),
                    },
                    injects: match is_vast {
                        true => Vec::new(),
                        false => routine.injects.clone(),
                    },
                    declares: routine.declares.clone(),
                    hides: routine.hides.clone(),
                    blind: routine.blind.clone(),
                    is_vast,
                    constraints,
                }))
            }
            What::Type(body) => Meaning::Type(match body {
                Body::Object {
                    parent,
                    fields,
                    pointer,
                } => {
                    for field in fields {
                        let ty = self.ty(&field.ty);
                        member(self, &field.name, ty, Some(field));
                    }
                    Nominal::Object {
                        parent: parent.as_ref().map(|parent| self.ty(parent)),
                        pointer: *pointer,
                    }
                }
                Body::Enum { values, .. } => {
                    for value in values {
                        let ty = Ty::Named {
                            id,
                            arguments: Arc::default(),
                        };
                        member(self, value, ty, None);
                    }
                    Nominal::Enum
                }
                Body::Distinct(ty) => Nominal::Distinct(self.ty(ty)),
                Body::Alias(ty) => Nominal::Alias(self.ty(ty)),
                Body::Concept => Nominal::Concept,
                Body::Magic | Body::Unknown => Nominal::Unknown,
            }),
        };
        // The compiler knows some types better than their declaration does.
        let meaning = match (
            &meaning,
            self.type_decl(id).map(|decl| decl.meaning.clone()),
        ) {
            (Meaning::Type(_), Some(known @ Meaning::Type(Nominal::Basic(_)))) => known,
            _ => meaning,
        };
        self.generics = outer;
        Decl {
            id,
            name: item.name.name(),
            home,
            is_exported: item.is_exported,
            is_library,
            is_maybe: !item.branches.is_empty(),
            is_generic: !item.generics.is_empty(),
            meaning,
        }
    }

    /// The type of what a routine returns, which its macros can change.
    fn result_of(&mut self, result: Option<&TypeCode>, macros: &[Name]) -> Ty {
        let Some(result) = result else {
            // The macro `async` makes a future of nothing.
            return if macros.is_empty() {
                Ty::Void
            } else {
                Ty::Unknown
            };
        };
        let ty = self.ty(result);
        self.changed(ty, macros)
    }

    /// What macros can make of the type that a routine returns.
    pub(crate) fn changed(&mut self, result: Ty, macros: &[Name]) -> Ty {
        match result {
            ty @ Ty::Named { .. } if macros.iter().any(|name| self.can_change(*name)) => {
                Ty::Below(ty.into())
            }
            ty => ty,
        }
    }

    /// Whether a pragma can be a macro that makes something else of a routine.
    fn can_change(&mut self, pragma: Name) -> bool {
        let found = self.candidates(pragma, true);
        let mut routines = found
            .all
            .iter()
            .filter(|(_, decl)| decl.routine().is_some())
            .peekable();
        match routines.peek() {
            None => found.is_open,
            // The macros of the standard library keep the type.
            Some(_) => routines.any(|(_, decl)| !decl.is_library),
        }
    }

    /// Keeps what only this file declares.
    pub(crate) fn add_local(&mut self, decl: Decl, members: Vec<((Id, Name), Member)>) -> Rc<Decl> {
        for (place, member) in members {
            self.members.entry(place).or_insert_with(|| Rc::new(member));
        }
        let decl = Rc::new(decl);
        if let (Id::Local(number), Meaning::Type(_)) = (decl.id, &decl.meaning) {
            self.local_types.insert(number, decl.clone());
        }
        decl
    }

    /// Finds out what a template of this file declares because it uses others.
    pub(crate) fn declare_through(&mut self, item: &Item, decl: &mut Decl) {
        let (What::Routine(routine), Meaning::Routine(known)) = (&item.what, &mut decl.meaning)
        else {
            return;
        };
        for (name, _) in &routine.uses {
            let mut others = self.candidates(*name, true).all;
            // If it sees nothing with the name then the code around its call has it.
            if others.is_empty()
                && let Some(Answer::Names(names)) = self.ask(Question::Routines(*name))
            {
                let decls = names.decls.iter().map(|decl| (0, DeclRef::Project(decl)));
                others.extend(decls);
            }
            for (_, other) in others {
                if let Some(other) = other.routine().filter(|_| !other.is_library)
                    && other.declares_any()
                {
                    known.declare_through(&routine.uses, other, self.budget());
                }
            }
        }
    }

    /// Reads the code of a value or a routine to find the type that it has.
    pub(crate) fn type_from_code(&mut self, item: &Item, decl: &'p Decl) -> Option<Ty> {
        let mut ty = match (&item.what, &decl.meaning) {
            (What::Variable { code, .. }, _) => {
                self.read_code("let x = ", code.as_ref()?, &[], &[])?
            }
            // The code there only says which names a template declares.
            (What::Routine(_), _) if decl.is_library => return None,
            (What::Routine(routine), Meaning::Routine(known)) => {
                let (code, parameters) = (routine.code.as_ref()?, &known.parameters);
                let again = self.again_in(known);
                let around = std::mem::replace(&mut self.again, again);
                let ty = self.read_code("", code, &item.generics, parameters);
                self.again = around;
                ty?
            }
            _ => return None,
        };
        if let What::Variable { path, .. } = &item.what {
            ty = path
                .iter()
                .fold(ty, |ty, position| self.part(&ty, *position));
        }
        let ty = self.as_found(&ty)?;
        self.inferred.insert(decl.id, ty.clone());
        Some(ty)
    }

    /// Reads the default value of a parameter to find the type that it has.
    pub(crate) fn type_from_default(
        &mut self,
        item: &Item,
        decl: &Decl,
        number: usize,
    ) -> Option<Ty> {
        let (What::Routine(routine), Meaning::Routine(known)) = (&item.what, &decl.meaning) else {
            return None;
        };
        let code = routine.parameters.get(number)?.code.as_ref()?;
        // The value can use the parameters before this one.
        let earlier = known.parameters.get(..number)?;
        let ty = self.read_code("let x = ", code, &item.generics, earlier)?;
        self.as_found(&ty)
    }

    /// The type of something that has this value, if it is known.
    fn as_found(&self, ty: &Ty) -> Option<Ty> {
        let ty = ty.of_variable().without_locals(self.budget());
        (ty != Ty::Unknown).then_some(ty)
    }

    fn read_code(
        &mut self,
        before: &str,
        code: &str,
        generics: &[Generic],
        parameters: &[ParameterDecl],
    ) -> Option<Ty> {
        // Reading it takes as long as declaring it did, and more for each name that it can use.
        let names = generics.len() + parameters.len();
        if code.len() > MAX_CODE || !self.budget().spend(code.len() + 16 * names) {
            return None;
        }
        let code = format!("{before}{code}");
        let tree = parse(&code)?;
        // Another text needs another engine, but what this one found stays known.
        let mut engine = Engine::outline(self.world, self.path, &code);
        engine.before = self.before;
        engine.again = self.again;
        std::mem::swap(&mut engine.inferred, &mut self.inferred);
        std::mem::swap(&mut engine.own, &mut self.own);
        let ty = engine.type_in(tree.root_node(), generics, parameters);
        std::mem::swap(&mut engine.inferred, &mut self.inferred);
        std::mem::swap(&mut engine.own, &mut self.own);
        (!engine.is_cut).then_some(ty)
    }

    /// What a routine does with the names in its code.
    pub(crate) fn again_in(&self, routine: &RoutineDecl) -> Again {
        let mut types = routine.parameters.iter().map(|parameter| &parameter.ty);
        match routine.kind {
            RoutineKind::Template => Again::Dotted,
            RoutineKind::Macro => Again::Never,
            _ if !routine.constraints.is_empty() || types.any(|ty| self.is_class(ty)) => {
                Again::Shared
            }
            _ => Again::Never,
        }
    }

    /// Whether a parameter of this type makes a routine generic.
    fn is_class(&self, ty: &Ty) -> bool {
        // A type can be a reference to itself.
        let is_class = self
            .budget()
            .deeper(|| match self.expanded(wanted(ty).plain()) {
                Ty::Or(_) | Ty::Not(_) | Ty::Typedesc(_) => true,
                Ty::Basic { kind, arguments } => arguments.is_empty() && kind.is_class(),
                Ty::Ref(inner) | Ty::Ptr(inner) => self.is_class(&inner),
                Ty::Named { id, arguments } => {
                    let decl = self.type_decl(id);
                    decl.is_some_and(|decl| match &decl.meaning {
                        Meaning::Type(Nominal::Concept) => true,
                        _ => decl.is_generic && arguments.is_empty(),
                    })
                }
                _ => false,
            });
        is_class.unwrap_or(true)
    }

    /// One part of a tuple.
    pub(crate) fn part(&self, ty: &Ty, position: u32) -> Ty {
        match self.expanded(ty.plain()) {
            Ty::Tuple(parts) => {
                let part = parts.get(position as usize);
                part.map_or(Ty::Unknown, |part| part.ty.clone())
            }
            _ => Ty::Unknown,
        }
    }

    /// The kind and the relations of everything that an item declares.
    pub(crate) fn define_item(&mut self, item: &Item, decl: &Decl) {
        if self.is_silent {
            return;
        }
        let mut defined = Vec::new();
        let mut parameters = match &decl.meaning {
            Meaning::Routine(routine) => routine.parameters.iter(),
            _ => [].iter(),
        };
        item.names(&mut |declared, name| {
            let Some(id) = self.ids.get(&address(name)).copied() else {
                return;
            };
            let ty = match (declared, &decl.meaning) {
                (Declared::Item(_), Meaning::Value { ty, .. }) => ty.clone(),
                (Declared::Item(_), Meaning::Type(Nominal::Object { parent, .. })) => {
                    parent.clone().unwrap_or(Ty::Unknown)
                }
                (Declared::Parameter, _) => parameters
                    .next()
                    .map_or(Ty::Unknown, |parameter| parameter.ty.clone()),
                (Declared::Field, _) => {
                    let member = self.member(decl.id, name.name());
                    member.map_or(Ty::Unknown, |member| member.ty.clone())
                }
                (Declared::EnumValue, _) => Ty::Named {
                    id: decl.id,
                    arguments: Arc::default(),
                },
                _ => Ty::Unknown,
            };
            let key = self.key_of(&ty);
            let is_type =
                matches!(declared, Declared::Item(_)) && matches!(item.what, What::Type(_));
            defined.push(Defined {
                at: (name.at.start, name.at.end),
                id,
                kind: symbol_kind(declared),
                of_type: key.filter(|_| !is_type),
                implements: key.filter(|_| is_type).into_iter().collect(),
            });
        });
        if let (Some(first), Meaning::Routine(routine)) = (defined.first_mut(), &decl.meaning)
            && routine.kind == RoutineKind::Method
        {
            first.implements = self.overridden(decl, routine);
        }
        self.defined.extend(defined);
    }

    /// The declared type behind references that belongs to the project.
    pub(crate) fn key_of(&self, ty: &Ty) -> Option<Key> {
        let mut ty = ty;
        while let Ty::Ref(inner) | Ty::Ptr(inner) | Ty::Var(inner) | Ty::Below(inner) = ty {
            ty = inner;
        }
        match ty {
            Ty::Named {
                id: id @ Id::Key(key),
                ..
            } if !self.type_decl(*id)?.is_library => Some(*key),
            _ => None,
        }
    }
}

/// A field of a value.
pub(crate) struct FieldRef {
    /// Tuples of the library have none.
    pub id: Option<Id>,
    pub ty: Ty,
    pub is_library: bool,
    pub is_maybe: bool,
}

/// A field or value, from the project or only of the file.
enum MemberRef<'p> {
    Project(&'p Member),
    Local(Rc<Member>),
}

impl Deref for MemberRef<'_> {
    type Target = Member;

    fn deref(&self) -> &Member {
        match self {
            Self::Project(member) => member,
            Self::Local(member) => member,
        }
    }
}

/// The type among the candidates, if only one can be meant.
pub(crate) fn only_type<'c, 'p>(candidates: &'c Candidates<'p>) -> Option<&'c DeclRef<'p>> {
    let is_type = |decl: &&(u32, DeclRef<'p>)| matches!(decl.1.meaning, Meaning::Type(_));
    let mut types = candidates.all.iter().filter(is_type);
    let (depth, first) = types.next()?;
    let is_maybe = candidates.maybe.contains(&first.id);
    let is_clear = match types.next() {
        Some((other, _)) => other != depth && !is_maybe,
        None => !(is_maybe && candidates.is_behind),
    };
    is_clear.then_some(first)
}

pub(crate) fn basic_type(basic: Basic, arguments: Vec<Ty>) -> Ty {
    let first = || arguments.first().cloned().unwrap_or(Ty::Unknown);
    match basic {
        Basic::Sink | Basic::Lent | Basic::Owned | Basic::Static => first(),
        Basic::Typedesc | Basic::Type => Ty::Typedesc(first().into()),
        Basic::Void => Ty::Void,
        Basic::Ref if !arguments.is_empty() => Ty::Ref(first().into()),
        Basic::Ptr if !arguments.is_empty() => Ty::Ptr(first().into()),
        basic => Ty::of(basic, arguments),
    }
}

fn symbol_kind(declared: Declared<'_>) -> SymbolKind {
    match declared {
        Declared::Generic => SymbolKind::TypeParameter,
        Declared::Parameter => SymbolKind::Parameter,
        Declared::Field | Declared::TupleField(..) => SymbolKind::Field,
        Declared::EnumValue => SymbolKind::EnumMember,
        Declared::Item(item) => match &item.what {
            What::Variable { keyword, .. } => match keyword {
                Keyword::Const => SymbolKind::Constant,
                Keyword::Let | Keyword::Var => SymbolKind::Variable,
            },
            What::Routine(routine) => match routine.kind {
                RoutineKind::Template | RoutineKind::Macro => SymbolKind::Macro,
                RoutineKind::Method => SymbolKind::Method,
                _ => SymbolKind::Function,
            },
            What::Type(body) => match body {
                Body::Object { pointer, .. } => match pointer {
                    Pointer::Ref => SymbolKind::Class,
                    _ => SymbolKind::Struct,
                },
                Body::Enum { .. } => SymbolKind::Enum,
                Body::Concept => SymbolKind::Interface,
                _ => SymbolKind::TypeAlias,
            },
        },
    }
}
