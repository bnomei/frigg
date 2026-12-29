//! Everything that the files of a repository declare, and the answers about it.

use std::rc::Rc;
use std::sync::OnceLock;

use frigg_scip::{Budget, Key, Name, Source, Suffix, Symbols, stored, written};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::composer::Autoload;
use crate::facts::{
    Class, Code, Constant, Declares, Facts, Function, Header, Member, Space, constant_name,
};
use crate::inherit::{Bindings, Found, Inherited, MadeFrom};
use crate::is_manifest;
use crate::laravel::other_name;
use crate::templates::{ALIASES, LIVEWIRE, Setup, SetupKind, Templates, USERS, is_file};
use crate::types::{Scope, Ty, class_name};

stored! {
    /// What a file can want to know about the project.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Question {
        /// The keys of what the file at a path declares.
        File(Name),
        /// What several names together mean in the whole project.
        Global((Global, Name)),
        /// Which of several declarations the code of the file at a path gets.
        Choice { of: Global, name: Name, from: Name },
        /// What the class with a key says about itself.
        Class(Key),
        /// What the class with a key itself says about one of its members, in its code.
        Member { of: Key, space: Space, name: Name },
        /// What it has for a name, with everything that it is made from.
        Inherited { of: Key, space: Space, name: Name },
        /// The same member of the classes that it is made from.
        Replaced { of: Key, space: Space, name: Name },
        /// The classes and interfaces of the project that it is made from.
        Implements(Key),
        /// What its comments and theirs name with `@mixin`.
        Mixins(Key),
        /// Whether it is another class or has it as a parent.
        IsA { of: Key, class: Name },
        /// What the type parameters of a parent stand for in it.
        Parent { of: Key, class: Name },
        /// Whether a class that is made from it has a member of its own with this name.
        ReplacedBelow { of: Key, space: Space, name: Name },
        /// Whether any class has a member with this name, or one that Laravel gives this name to.
        Declared((Space, Name)),
        /// Whether any code gives a class a method with this name while it runs.
        Macro(Name),
        /// The classes that use the trait with a key. Traits are among them if they use it
        /// themselves.
        Users(Key),
        /// The factory that a model has by its name, or the model of a factory.
        Counterpart(Key),
        /// The template that a name means in the file at a path.
        Template { name: Name, from: Name },
        /// What code says about a name for components, for the file at a path. Asked for the classes
        /// behind an empty prefix, it is the namespace of the application.
        Setup { kind: SetupKind, name: Name, from: Name },
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Global { Class, Function, Constant }
}

written! {
    #[derive(Debug, Clone)]
    pub enum Answer<'p> {
        File(&'p Keys),
        Class(&'p ClassEntry),
        Function(&'p FunctionEntry),
        Constant(&'p ConstantEntry),
        Member(&'p MemberEntry),
        Inherited(Rc<Inherited<'p>>),
        Replaced(Rc<Vec<Found<'p>>>),
        Classes(Rc<Vec<Key>>),
        /// Each with the name of the class that has the comment. Those further down come first.
        Mixins(Rc<Vec<(Name, Ty)>>),
        Bindings(Rc<Bindings>),
        /// The class is another name for this one.
        Alias(Name),
        Template(Key),
        Text(&'p str),
        /// Several files declare it.
        Several,
        /// Nothing says what is meant.
        Unclear,
        Yes,
        No,
    }

    /// Who declares something.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Origin {
        Project,
        Php,
        /// It is written in `std/laravel.php`, where only a part of it is.
        Laravel,
    }

    /// The keys of what a file declares, in the order of the text.
    #[derive(Debug, Default)]
    pub struct Keys {
        /// Classes with their members.
        pub classes: Vec<(Key, Vec<Key>)>,
        pub functions: Vec<Key>,
        pub constants: Vec<Key>,
    }

    #[derive(Debug)]
    pub struct ClassEntry {
        pub key: Key,
        pub origin: Origin,
        /// Other declarations with the same name in the same file.
        pub others: Vec<Key>,
        pub header: Header,
    }

    #[derive(Debug)]
    pub struct MemberEntry {
        pub key: Key,
        pub name: Name,
        /// Whether the class declares it several times.
        pub is_repeated: bool,
        pub facts: Member,
    }

    #[derive(Debug)]
    pub struct FunctionEntry {
        pub key: Key,
        pub origin: Origin,
        /// Whether the file declares it several times, under different conditions.
        pub is_repeated: bool,
        pub facts: Function,
    }

    #[derive(Debug)]
    pub struct ConstantEntry {
        pub key: Key,
        pub origin: Origin,
        /// Whether the file declares it several times.
        pub is_repeated: bool,
        pub facts: Constant,
    }
}

/// A class of a file.
pub(crate) struct Declared {
    pub entry: ClassEntry,
    pub file: u32,
    /// The full name.
    text: Box<str>,
    /// Sorted by what a question about them says.
    pub(crate) members: Vec<MemberEntry>,
    /// Whether it answers to every method, and to every property.
    magic: [bool; 2],
    pub made_from: OnceLock<MadeFrom>,
}

impl Declared {
    /// Whether it has a method that PHP calls for a name that nothing declares.
    pub(crate) fn answers_to(&self, space: Space) -> bool {
        match space {
            Space::Method => self.magic[0],
            Space::Property => self.magic[1],
            Space::Constant => false,
        }
    }
}

/// The place of a declaration in the lists of the project.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    file: u32,
    number: u32,
    is_conditional: bool,
}

/// The declarations with a name, one for each file.
type Candidates = SmallVec<[Candidate; 1]>;

/// The files put together.
#[derive(Default)]
pub struct Project {
    /// What PHP itself declares is in the first file.
    paths: Vec<Box<str>>,
    files: FxHashMap<Name, (u32, Keys)>,
    classes: Vec<Declared>,
    functions: Vec<FunctionEntry>,
    constants: Vec<ConstantEntry>,
    globals: FxHashMap<(Global, Name), Candidates>,
    /// What nobody knows if no other code declares it. Either the code that does never runs, and is
    /// there for tools that do not find the real one, or it is a `class_alias` that may not run.
    uncertain: FxHashSet<(Global, Name)>,
    /// What a file declares that nobody can read completely.
    broken: FxHashSet<(Global, Name)>,
    by_key: FxHashMap<Key, u32>,
    /// Second names of classes.
    aliases: FxHashMap<Name, SmallVec<[Name; 1]>>,
    /// The members that classes of the project have.
    declared: FxHashSet<(Space, Name)>,
    /// The methods that code gives to classes while it runs.
    macros: FxHashSet<Name>,
    /// The numbers of the classes that name a class as their parent, interface or trait.
    below: FxHashMap<Name, Vec<u32>>,
    autoload: Autoload,
    templates: Templates,
    /// The names of the files of which nobody knows what they declare, without the ending. A class
    /// often has the name of its file.
    unknown: FxHashSet<Name>,
    /// Whether one of these files is a service provider, which can give any name to a component.
    has_unknown_provider: bool,
}

/// The numbers of the files with what PHP itself and what Laravel declares. Those of the project
/// come after them.
const PHP: u32 = 0;
const LARAVEL: u32 = 1;

/// The class of Laravel that all models extend.
pub(crate) const MODEL: &str = "Illuminate\\Database\\Eloquent\\Model";

/// Whether the project uses Laravel without containing it. Nobody else has names like those of
/// Laravel, so a manifest that cannot be read counts as one that asks for it.
fn uses_laravel(sources: &[Source<Facts>]) -> bool {
    let model = class_name(MODEL);
    let mut has_laravel = false;
    for source in sources.iter().skip(LARAVEL as usize + 1) {
        match &source.facts {
            Some(Facts::Manifest(manifest)) => has_laravel |= manifest.has_laravel,
            None if is_manifest(&source.path) => has_laravel = true,
            Some(Facts::Code(code))
                if code.classes.iter().any(|class| class.header.name == model) =>
            {
                return false;
            }
            _ => {}
        }
    }
    has_laravel
}

fn member_order(member: &MemberEntry) -> (Space, Name, bool) {
    (member.facts.space, member.name, member.facts.is_doc)
}

/// An alias of an alias is rare, and they can go round in circles.
pub(crate) const MAX_ALIASES: usize = 4;

/// The last part of a full name.
fn short(name: &str) -> &str {
    name.rsplit('\\').next().unwrap_or(name)
}

impl Project {
    pub(crate) fn new(sources: Vec<Source<Facts>>, symbols: &mut Symbols, budget: &Budget) -> Self {
        let mut project = Self::default();
        let mut manifests = Vec::new();
        let mut setups = Vec::new();
        // PHP does not take names away from the classes of the project that stand in for its own.
        let packages = [symbols.package("php"), symbols.package("")];
        let mut namespaces = FxHashMap::default();
        let uses_laravel = uses_laravel(&sources);
        let mut names_of_laravel = Vec::new();
        let mut knows_aliases = true;
        for source in sources {
            let file = project.paths.len() as u32;
            let Source { path, facts } = source;
            let code = match facts {
                Some(Facts::Code(mut code)) if file == LARAVEL => {
                    names_of_laravel = std::mem::take(&mut code.aliases);
                    uses_laravel.then_some(code)
                }
                Some(Facts::Code(code)) => Some(code),
                Some(Facts::Manifest(manifest)) => {
                    manifests.push((path, Some(manifest)));
                    continue;
                }
                None if is_manifest(&path) => {
                    manifests.push((path, None));
                    continue;
                }
                None => {
                    let name = path.rsplit('/').next().unwrap_or(&path);
                    let name = name.split('.').next().unwrap_or(name);
                    project.has_unknown_provider |= name.to_ascii_lowercase().ends_with("provider");
                    project.unknown.insert(class_name(name));
                    knows_aliases &= !is_file(&path, ALIASES);
                    if is_file(&path, USERS) {
                        setups.push((file, Setup::user("")));
                    }
                    if is_file(&path, LIVEWIRE) {
                        setups.push((file, Setup::livewire("")));
                    }
                    None
                }
            };
            if let Some(mut code) = code {
                let own = std::mem::take(&mut code.setups).into_iter();
                setups.extend(own.map(|setup| (file, setup)));
                let package = packages[usize::from(file > LARAVEL)];
                let mut namespace = |symbols: &mut Symbols, name: &str| {
                    let Some(end) = name.rfind('\\') else {
                        return package;
                    };
                    let name = &name[..end];
                    if let Some(known) = namespaces.get(&(package, Name::of(name))) {
                        return *known;
                    }
                    let parts = name.split('\\');
                    let key = parts.fold(package, |around, part| {
                        symbols.share(around, Suffix::Namespace, part)
                    });
                    namespaces.insert((package, Name::of(name)), key);
                    key
                };
                let keys = project.add(file, &path, code, symbols, &mut namespace, budget);
                project.files.insert(Name::of(&path), (file, keys));
            }
            project.paths.push(path.into());
            if budget.is_spent() {
                break;
            }
        }
        if uses_laravel {
            project.name_type_parameters(budget);
        }
        // A project can give these names to other classes. Laravel itself declares what they mean.
        for (alias, class) in names_of_laravel {
            let is_class = |name| project.globals.contains_key(&(Global::Class, name));
            let is_taken = is_class(alias) || project.uncertain.contains(&(Global::Class, alias));
            let Some(class) = class.filter(|class| uses_laravel || is_class(*class)) else {
                continue;
            };
            if !is_taken && knows_aliases {
                let classes = project.aliases.entry(alias);
                classes.or_insert_with(|| SmallVec::from([class]));
            } else if !is_taken {
                project.uncertain.insert((Global::Class, alias));
            }
        }
        project.autoload = Autoload::new(manifests.into_iter());
        project.templates =
            Templates::new(&project.paths, setups, &project.autoload, symbols, budget);
        project
    }

    /// Adds a declaration that others can find by its name. Returns the number of an earlier one
    /// with the same name in the same file.
    fn add_global(
        &mut self,
        of: Global,
        name: Name,
        (candidate, declares): (Candidate, Declares),
    ) -> Option<u32> {
        if declares == Declares::Never {
            self.uncertain.insert((of, name));
            return None;
        }
        let candidates = self.globals.entry((of, name)).or_default();
        match candidates
            .last_mut()
            .filter(|last| last.file == candidate.file)
        {
            Some(last) => {
                last.is_conditional &= candidate.is_conditional;
                Some(last.number)
            }
            None => {
                candidates.push(candidate);
                None
            }
        }
    }

    fn add(
        &mut self,
        file: u32,
        path: &str,
        mut code: Code,
        symbols: &mut Symbols,
        namespace: &mut impl FnMut(&mut Symbols, &str) -> Key,
        budget: &Budget,
    ) -> Keys {
        code.limit_types();
        let origin = match file {
            PHP => Origin::Php,
            LARAVEL => Origin::Laravel,
            _ => Origin::Project,
        };
        let candidate = |number: usize, declares| {
            let candidate = Candidate {
                file,
                number: number as u32,
                is_conditional: declares != Declares::Always,
            };
            (candidate, declares)
        };
        let mut keys = Keys::default();
        for class in code.classes {
            // Every symbol has its name, and a namespace has parts.
            let count = class.members.len() * 2 + class.header.traits.len();
            let count = count + class.header.rules.len();
            if !budget.spend(4 + class.text.len() / 4 + count) {
                break;
            }
            let Class {
                text,
                declares,
                header,
                members,
            } = class;
            let key = match text.is_empty() {
                true => {
                    let around = symbols.package("");
                    let around = symbols.share(around, Suffix::Namespace, path);
                    symbols.add(around, Suffix::Type, "class@anonymous")
                }
                false => {
                    let around = namespace(symbols, &text);
                    symbols.add(around, Suffix::Type, short(&text))
                }
            };
            let entry = |member: Member| {
                let name = member.space.name(&member.text);
                if origin == Origin::Project {
                    self.declared.insert((member.space, name));
                    self.declared.extend(other_name(&member));
                }
                let text = &*member.text;
                let key = match member.space {
                    Space::Method => symbols.add(key, Suffix::Method, text),
                    Space::Property => symbols.add(key, Suffix::Term, &format!("${text}")),
                    Space::Constant => symbols.add(key, Suffix::Term, text),
                };
                MemberEntry {
                    key,
                    name,
                    is_repeated: false,
                    facts: member,
                }
            };
            let mut members = members.into_iter().map(entry).collect::<Vec<_>>();
            keys.classes
                .push((key, members.iter().map(|member| member.key).collect()));
            members.sort_by_key(member_order);
            for at in 1..members.len() {
                if member_order(&members[at - 1]) == member_order(&members[at]) {
                    members[at - 1].is_repeated = true;
                    members[at].is_repeated = true;
                }
            }
            let number = self.classes.len();
            let first = self.add_global(Global::Class, header.name, candidate(number, declares));
            if let Some(first) = first {
                self.classes[first as usize].entry.others.push(key);
            }
            self.by_key.insert(key, number as u32);
            let aliases = header.rules.iter().filter_map(|rule| rule.alias);
            let aliases = aliases.map(|alias| (Space::Method, alias));
            self.declared.extend(aliases);
            let above = [&header.parents, &header.interfaces, &header.traits];
            for above in above.into_iter().flatten() {
                if let Ty::Class((above, _)) = above {
                    self.below.entry(*above).or_default().push(number as u32);
                }
            }
            let has_one = |names: [&str; 2]| {
                let names = names.map(class_name);
                let mut rules = header.rules.iter().filter_map(|rule| rule.alias);
                let mut methods = members
                    .iter()
                    .filter(|member| member.facts.space == Space::Method && !member.facts.is_doc);
                methods.any(|member| names.contains(&member.name))
                    || rules.any(|name| names.contains(&name))
            };
            self.classes.push(Declared {
                magic: [
                    has_one(["__call", "__callStatic"]),
                    has_one(["__get", "__set"]),
                ],
                file,
                made_from: OnceLock::new(),
                entry: ClassEntry {
                    key,
                    origin,
                    others: Vec::new(),
                    header,
                },
                text,
                members,
            });
        }
        for function in code.functions {
            if !budget.spend(4 + function.text.len() / 4) {
                break;
            }
            let around = namespace(symbols, &function.text);
            let key = symbols.add(around, Suffix::Method, short(&function.text));
            keys.functions.push(key);
            let name = class_name(&function.text);
            let number = candidate(self.functions.len(), function.declares);
            let first = self.add_global(Global::Function, name, number);
            if let Some(first) = first {
                self.functions[first as usize].is_repeated = true;
            }
            self.functions.push(FunctionEntry {
                key,
                origin,
                is_repeated: false,
                facts: function,
            });
        }
        for constant in code.constants {
            if !budget.spend(4 + constant.text.len() / 4) {
                break;
            }
            let around = namespace(symbols, &constant.text);
            let key = symbols.add(around, Suffix::Term, short(&constant.text));
            keys.constants.push(key);
            let name = constant_name(&constant.text);
            let number = candidate(self.constants.len(), constant.declares);
            let first = self.add_global(Global::Constant, name, number);
            if let Some(first) = first {
                self.constants[first as usize].is_repeated = true;
            }
            self.constants.push(ConstantEntry {
                key,
                origin,
                is_repeated: false,
                facts: constant,
            });
        }
        self.broken.extend(code.broken);
        self.macros.extend(code.macros);
        for (alias, class) in code.aliases {
            if !budget.spend(1) {
                break;
            }
            let Some(class) = class else {
                self.uncertain.insert((Global::Class, alias));
                continue;
            };
            let classes = self.aliases.entry(alias).or_default();
            if !classes.contains(&class) && classes.len() < 2 {
                classes.push(class);
            }
        }
        keys
    }

    /// A class that extends a collection, a builder or a factory of Laravel without saying for which
    /// model can be for any. It gets the type parameters of its parent, so that a type can say it.
    fn name_type_parameters(&mut self, budget: &Budget) {
        let named = [
            "Database\\Eloquent\\Builder",
            "Database\\Eloquent\\Collection",
            "Database\\Eloquent\\Factories\\Factory",
            "Support\\Collection",
        ];
        let named = named.map(|name| class_name(&format!("Illuminate\\{name}")));
        let mut waiting = named.to_vec();
        while let Some(parent) = waiting.pop() {
            let above = self.globals.get(&(Global::Class, parent));
            let above = above.and_then(|above| above.first());
            let Some(above) = above.map(|above| above.number as usize) else {
                continue;
            };
            let templates = self.classes[above].entry.header.templates.clone();
            for number in self.below.get(&parent).into_iter().flatten() {
                if !budget.spend(8) {
                    return;
                }
                let header = &mut self.classes[*number as usize].entry.header;
                let is_wanted = |parents: &[Ty]| parents == [Ty::class(parent)];
                if header.templates.is_empty() && is_wanted(&header.parents) {
                    let names = templates
                        .iter()
                        .map(|template| (Scope::Class, template.name));
                    header.parents = vec![Ty::Class((parent, names.map(Ty::Parameter).collect()))];
                    header.templates.clone_from(&templates);
                    waiting.push(header.name);
                }
            }
        }
    }

    /// Whether only the project declares a class with this name.
    pub(crate) fn is_of_project(&self, class: Name) -> bool {
        let declared = self.globals.get(&(Global::Class, class));
        declared.is_some_and(|declared| declared.iter().all(|one| one.file > LARAVEL))
    }

    /// The factory that Laravel looks for if a model names none, or the model of such a factory.
    fn counterpart(&self, class: Key, budget: &Budget) -> Option<Answer<'_>> {
        const FACTORIES: &str = "database\\factories\\";
        let class = self.class(self.number(class)?);
        let path = self.paths.get(class.file as usize)?;
        let text = class.text.to_ascii_lowercase();
        let Ok(namespace) = self.autoload.own_namespace(path, budget) else {
            return Some(Answer::Unclear);
        };
        let namespace = namespace.unwrap_or("app\\");
        let models = format!("{namespace}models\\");
        let Some(name) = text.strip_suffix("factory") else {
            let name = text.strip_prefix(&models);
            let name = name.or_else(|| text.strip_prefix(namespace));
            let name = format!("{FACTORIES}{}factory", name.unwrap_or(&text));
            return Some(Answer::Alias(class_name(&name)));
        };
        let name = name.strip_prefix(FACTORIES).unwrap_or(name);
        let model = class_name(&(models + name));
        Some(Answer::Alias(
            match self.globals.contains_key(&(Global::Class, model)) {
                true => model,
                false => class_name(&(namespace.to_owned() + short(name))),
            },
        ))
    }

    fn entry(&self, of: Global, candidate: Candidate) -> Option<Answer<'_>> {
        let number = candidate.number as usize;
        Some(match of {
            Global::Class => Answer::Class(&self.classes.get(number)?.entry),
            Global::Function => Answer::Function(self.functions.get(number)?),
            Global::Constant => Answer::Constant(self.constants.get(number)?),
        })
    }

    fn global(&self, of: Global, name: Name) -> Option<Answer<'_>> {
        let candidates = self.globals.get(&(of, name)).map_or(&[][..], |all| all);
        let aliases = self.aliases.get(&name).filter(|_| of == Global::Class);
        if self.broken.contains(&(of, name)) {
            return Some(Answer::Unclear);
        }
        match *candidates {
            // What PHP has is there before any `class_alias`.
            [first, ..] if aliases.is_some() && first.file != PHP => Some(Answer::Unclear),
            [only] => {
                // A file that nobody could read can declare the class as well.
                let could_be_unknown = !self.unknown.is_empty() && of == Global::Class && {
                    let text = self
                        .classes
                        .get(only.number as usize)
                        .map(|class| &*class.text);
                    text.is_some_and(|text| self.unknown.contains(&class_name(short(text))))
                };
                match could_be_unknown {
                    true => Some(Answer::Unclear),
                    false => self.entry(of, only),
                }
            }
            [_, ..] => Some(Answer::Several),
            [] => match aliases.map(|aliases| &aliases[..]) {
                Some([class]) => Some(Answer::Alias(*class)),
                Some(_) => Some(Answer::Unclear),
                None if self.uncertain.contains(&(of, name)) => Some(Answer::Unclear),
                None => (!self.unknown.is_empty()).then_some(Answer::Unclear),
            },
        }
    }

    /// Chooses the declaration that the code of a file gets.
    fn choose(
        &self,
        of: Global,
        name: Name,
        from: u32,
        spend: &dyn Fn(usize) -> bool,
    ) -> Option<Answer<'_>> {
        let candidates = self.globals.get(&(of, name))?;
        if !spend(candidates.len()) {
            return None;
        }
        let own = candidates.iter().find(|candidate| candidate.file == from);
        if let Some(own) = own.filter(|own| !own.is_conditional) {
            return self.entry(of, *own);
        }
        // What a project declares itself is there in place of what a package has.
        let others = candidates.iter().filter(|other| other.file > LARAVEL);
        if let Some(of_php) = candidates.iter().find(|candidate| candidate.file == PHP) {
            // What PHP has is there first. A class of a file is loaded only if it is missing, and
            // functions check for it, unless they come from a time before PHP had them.
            let is_first = of == Global::Class || others.clone().all(|other| other.is_conditional);
            if is_first {
                return self.entry(of, *of_php);
            }
        }
        let others = others.copied().collect::<Vec<_>>();
        if let [only] = others[..] {
            return self.entry(of, only);
        }
        let path = |file: u32| self.paths.get(file as usize).map_or("", |path| path);
        let paths = others
            .iter()
            .map(|other| path(other.file))
            .collect::<Vec<_>>();
        let class = match of {
            Global::Class => self.classes.get(others.first()?.number as usize),
            _ => None,
        };
        let class = class.map(|class| &*class.text);
        match self.autoload.choose(class, path(from), &paths, spend) {
            Some(at) => self.entry(of, others[at]),
            None => Some(Answer::Unclear),
        }
    }

    pub(crate) fn class(&self, number: u32) -> &Declared {
        &self.classes[number as usize]
    }

    /// The number of the class with a key.
    pub(crate) fn number(&self, class: Key) -> Option<u32> {
        self.by_key.get(&class).copied()
    }

    /// Finds the class that a name means in a file.
    pub(crate) fn find_class(
        &self,
        name: Name,
        from: u32,
        spend: &dyn Fn(usize) -> bool,
    ) -> Option<u32> {
        let mut name = name;
        for _ in 0..MAX_ALIASES {
            let mut answer = self.global(Global::Class, name)?;
            if matches!(answer, Answer::Several) {
                answer = self.choose(Global::Class, name, from, spend)?;
            }
            match answer {
                Answer::Class(class) => return self.number(class.key),
                Answer::Alias(class) => name = class,
                _ => return None,
            }
        }
        None
    }

    /// The classes that name one like a class as their parent, interface or trait.
    pub(crate) fn below(&self, class: u32) -> &[u32] {
        let name = self.class(class).entry.header.name;
        self.below.get(&name).map_or(&[], Vec::as_slice)
    }

    /// What the class with a number itself says about a member.
    pub(crate) fn member(
        &self,
        class: u32,
        space: Space,
        name: Name,
        is_doc: bool,
    ) -> Option<&MemberEntry> {
        let members = &self.class(class).members;
        let wanted = (space, name, is_doc);
        let at = members.partition_point(|member| member_order(member) < wanted);
        let member = members.get(at)?;
        (member_order(member) == wanted).then_some(member)
    }

    pub(crate) fn answer(&self, question: Question, budget: &Budget) -> Option<Answer<'_>> {
        match question {
            Question::File(path) => self.files.get(&path).map(|(_, keys)| Answer::File(keys)),
            Question::Global((of, name)) => self.global(of, name),
            Question::Choice { of, name, from } => {
                let (file, _) = self.files.get(&from)?;
                self.choose(of, name, *file, &|steps| budget.spend(steps))
            }
            Question::Class(key) => Some(Answer::Class(&self.class(self.number(key)?).entry)),
            Question::Member { of, space, name } => {
                let member = self.member(self.number(of)?, space, name, false);
                member.map(Answer::Member)
            }
            Question::Inherited { of, space, name } => {
                let found = self.inherited(of, space, name, budget)?;
                Some(Answer::Inherited(Rc::new(found)))
            }
            Question::Replaced { of, space, name } => {
                let found = self.replaced(of, space, name, budget)?;
                Some(Answer::Replaced(Rc::new(found)))
            }
            Question::Implements(of) => {
                let found = self.implements(of, budget)?;
                Some(Answer::Classes(Rc::new(found)))
            }
            Question::Mixins(of) => Some(Answer::Mixins(Rc::new(self.mixins(of, budget)?))),
            Question::IsA { of, class } => match self.is_a(of, class, budget)? {
                true => Some(Answer::Yes),
                false => Some(Answer::No),
            },
            Question::Parent { of, class } => {
                let found = self.as_parent(of, class, budget)?;
                Some(Answer::Bindings(Rc::new(found)))
            }
            Question::Users(of) => {
                let named = self.below(self.number(of)?);
                let users = self.users(of, named, budget)?;
                (!named.is_empty()).then(|| Answer::Classes(Rc::new(users)))
            }
            Question::ReplacedBelow { of, space, name } => {
                match self.is_replaced_below(of, space, name, budget)? {
                    true => Some(Answer::Yes),
                    false => Some(Answer::No),
                }
            }
            Question::Counterpart(of) => self.counterpart(of, budget),
            Question::Template { name, from } => {
                let (number, _) = self.files.get(&from)?;
                let path = self.paths.get(*number as usize)?;
                self.templates.template(name, (*number, path), budget)
            }
            Question::Setup { kind, name, from } => {
                let (number, _) = self.files.get(&from)?;
                let path = self.paths.get(*number as usize)?;
                if kind == SetupKind::Classes && name == Name::of("") {
                    return match self.autoload.own_namespace(path, budget) {
                        Ok(namespace) => namespace.map(Answer::Text),
                        Err(()) => Some(Answer::Unclear),
                    };
                }
                match self.has_unknown_provider {
                    true => Some(Answer::Unclear),
                    false => self.templates.setup(kind, name, path, budget),
                }
            }
            Question::Declared(member) => {
                let is_declared = self.declared.contains(&member) || !self.unknown.is_empty();
                is_declared.then_some(Answer::Yes)
            }
            Question::Macro(name) => self.macros.contains(&name).then_some(Answer::Yes),
        }
    }
}
