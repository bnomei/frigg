//! Index PHP declarations for project queries, including Composer and framework data.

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
use crate::templates::{ALIASES, LIVEWIRE, Setup, SetupKind, Templates, USERS, is_file, of_tests};
use crate::types::{Scope, Ty, class_name};

stored! {
    /// Project queries tracked as dependencies of a file's index.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Question {
        File(Name),
        /// File-independent candidates before Composer disambiguation.
        Global((Global, Name)),
        /// Resolve competing declarations in the context of `from`.
        Choice { of: Global, name: Name, from: Name },
        Class(Key),
        /// Direct declaration only, without inheritance or PHPDoc fallbacks.
        Member { of: Key, space: Space, name: Name },
        /// Include traits, parent classes and interfaces.
        Inherited { of: Key, space: Space, name: Name },
        /// Ancestor declarations overridden by a member.
        Replaced { of: Key, space: Space, name: Name },
        Implements(Key),
        Mixins(Key),
        IsA { of: Key, class: Name },
        ExtendsFilament(Key),
        /// Parent type parameters expressed in the subclass's context.
        Parent { of: Key, class: Name },
        /// Possible override in a descendant or one of its traits.
        ReplacedBelow { of: Key, space: Space, name: Name },
        /// Includes names exposed by Laravel conventions as well as explicit declarations.
        Declared((Space, Name)),
        Macro(Name),
        /// Direct consumers include other traits, not just classes.
        Users(Key),
        /// Model or factory paired by naming convention.
        Counterpart(Key),
        Template { name: Name, from: Name },
        /// Components returning this physical Blade file, not merely sharing its basename.
        LivewireOwners(Name),
        /// Potential targets of a dynamically computed action name.
        ActionNames(Key),
        Directive { name: Name, from: Name },
        /// Registration visible from `from`. An empty class prefix requests the app namespace.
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
        /// Declaring class and mixin type, most derived first.
        Mixins(Rc<Vec<(Name, Ty)>>),
        Bindings(Rc<Bindings>),
        Alias(Name),
        Template(Key),
        Owners(&'p [Key]),
        ActionNames(Rc<Vec<&'p str>>),
        Directive(Key),
        Text(&'p str),
        /// Multiple files declare the name; selection needs the requesting file.
        Several,
        /// Incomplete or conflicting evidence prevents a definitive answer.
        Unclear,
        Yes,
        No,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Origin {
        Project,
        Php,
        /// Partial framework declarations from `std/laravel.php`.
        Laravel,
    }

    /// Per-file symbol keys parallel the lowered declaration lists.
    #[derive(Debug, Default)]
    pub struct Keys {
        pub classes: Vec<(Key, Vec<Key>)>,
        pub functions: Vec<Key>,
        pub constants: Vec<Key>,
        pub directives: Vec<Key>,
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
        pub is_repeated: bool,
        pub facts: Member,
    }

    #[derive(Debug)]
    pub struct FunctionEntry {
        pub key: Key,
        pub origin: Origin,
        /// Includes alternative declarations under different conditions in the same file.
        pub is_repeated: bool,
        pub facts: Function,
    }

    #[derive(Debug)]
    pub struct ConstantEntry {
        pub key: Key,
        pub origin: Origin,
        pub is_repeated: bool,
        pub facts: Constant,
    }
}

pub(crate) struct Declared {
    pub entry: ClassEntry,
    pub file: u32,
    text: Box<str>,
    /// Sorted by member space, normalized name and docblock status for binary search.
    pub(crate) members: Vec<MemberEntry>,
    /// Magic dispatch availability for methods and properties, respectively.
    magic: [bool; 2],
    pub made_from: OnceLock<MadeFrom>,
}

impl Declared {
    pub(crate) fn answers_to(&self, space: Space) -> bool {
        match space {
            Space::Method => self.magic[0],
            Space::Property => self.magic[1],
            Space::Constant => false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    file: u32,
    number: u32,
    is_conditional: bool,
}

/// One candidate per declaring file, even with repeated conditional declarations.
type Candidates = SmallVec<[Candidate; 1]>;

/// Shared declaration and lookup tables, including Composer and framework registrations.
#[derive(Default)]
pub struct Project {
    paths: Vec<Box<str>>,
    files: FxHashMap<Name, (u32, Keys)>,
    classes: Vec<Declared>,
    functions: Vec<FunctionEntry>,
    constants: Vec<ConstantEntry>,
    globals: FxHashMap<(Global, Name), Candidates>,
    /// Tool-only declarations and conditional aliases prevent a definitive negative lookup.
    uncertain: FxHashSet<(Global, Name)>,
    /// Partial declarations recovered from syntax errors.
    broken: FxHashSet<(Global, Name)>,
    by_key: FxHashMap<Key, u32>,
    aliases: FxHashMap<Name, SmallVec<[Name; 1]>>,
    declared: FxHashSet<(Space, Name)>,
    /// Method names registered dynamically via `macro`.
    macros: FxHashSet<Name>,
    /// Blade directive registrations by exact name, with the registering file and symbol.
    directives: FxHashMap<Name, SmallVec<[(u32, Key); 1]>>,
    /// Reverse edges for parent, interface and trait names.
    below: FxHashMap<Name, Vec<u32>>,
    autoload: Autoload,
    templates: Templates,
    livewire_owners: FxHashMap<u32, SmallVec<[Key; 1]>>,
    /// Basenames of unreadable files are potential class names under PSR autoloading.
    unknown: FxHashSet<Name>,
    /// An unreadable provider could register arbitrary component names.
    has_unknown_provider: bool,
}

/// Reserve the first two file indices for library declarations before project sources.
const PHP: u32 = 0;
const LARAVEL: u32 = 1;

pub(crate) const MODEL: &str = "Illuminate\\Database\\Eloquent\\Model";

/// Enable Laravel stubs on manifest evidence or an unreadable manifest, unless the project
/// already supplies Eloquent's base model.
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

/// Bound alias traversal even when `class_alias` forms a cycle.
pub(crate) const MAX_ALIASES: usize = 4;

fn short(name: &str) -> &str {
    name.rsplit('\\').next().unwrap_or(name)
}

impl Project {
    pub(crate) fn new(sources: Vec<Source<Facts>>, symbols: &mut Symbols, budget: &Budget) -> Self {
        let mut project = Self::default();
        let mut manifests = Vec::new();
        let mut setups = Vec::new();
        let mut renders = Vec::new();
        // Keep built-ins and project polyfills in distinct SCIP packages.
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
                    // Even without stubs, a default facade alias can name a class
                    // supplied by the project itself.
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
                renders.extend(code.renders.drain(..).map(|pair| (file, pair)));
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
        // Project aliases and class declarations override framework defaults.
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
        // Resolve from the renderer's scope, including configured roots and package overrides.
        let component = class_name("Livewire\\Component");
        for (file, (class, view)) in renders {
            let path = &project.paths[file as usize];
            if !budget.spend(8 + path.len() / 16) {
                break;
            }
            let Some(Ok((_, target))) = project.templates.template(view, (file, path), budget)
            else {
                continue;
            };
            if of_tests(path).is_some_and(|base| !project.paths[target as usize].starts_with(base))
            {
                continue;
            }
            let Some(Answer::Class(owner)) = project.global(Global::Class, class) else {
                continue;
            };
            let key = owner.key;
            if !owner.others.is_empty() || project.is_a(key, component, budget) != Some(true) {
                continue;
            }
            let owners = project.livewire_owners.entry(target).or_default();
            if owners.last() != Some(&key) {
                owners.push(key);
            }
        }
        project
    }

    /// Return the prior index on a same-file redeclaration so it can be flagged as repeated.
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
        for name in code.directives {
            if !budget.spend(4 + (path.len() + name.len()) / 4) {
                break;
            }
            let package = symbols.package("");
            let provider = symbols.share(package, Suffix::Namespace, path);
            let key = symbols.add(provider, Suffix::Macro, &name);
            keys.directives.push(key);
            self.directives
                .entry(Name::of(&name))
                .or_default()
                .push((file, key));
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

    /// Inherit missing type parameters from Laravel collection, builder and factory classes.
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

    pub(crate) fn is_of_project(&self, class: Name) -> bool {
        let declared = self.globals.get(&(Global::Class, class));
        declared.is_some_and(|declared| declared.iter().all(|one| one.file > LARAVEL))
    }

    /// Match models and factories by Laravel convention when no override is available.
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
            // Built-in classes exist before runtime aliases are registered.
            [first, ..] if aliases.is_some() && first.file != PHP => Some(Answer::Unclear),
            [only] => {
                // An unreadable file with a matching basename may declare a competing class.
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

    /// Disambiguate a global name using the calling file and Composer autoload rules.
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
        // Project declarations take precedence over bundled Laravel stubs.
        let others = candidates.iter().filter(|other| other.file > LARAVEL);
        if let Some(of_php) = candidates.iter().find(|candidate| candidate.file == PHP) {
            // Built-ins precede autoloaded classes and conditional polyfills.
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

    pub(crate) fn number(&self, class: Key) -> Option<u32> {
        self.by_key.get(&class).copied()
    }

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

    /// Reverse name matches are candidates; aliases and duplicate declarations can affect identity.
    pub(crate) fn below(&self, class: u32) -> &[u32] {
        let name = self.class(class).entry.header.name;
        self.below.get(&name).map_or(&[], Vec::as_slice)
    }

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
            Question::ExtendsFilament(of) => match self.extends_filament(of, budget)? {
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
                Some(
                    match self.templates.template(name, (*number, path), budget)? {
                        Ok((key, _)) => Answer::Template(key),
                        Err(()) => Answer::Unclear,
                    },
                )
            }
            Question::LivewireOwners(path) => {
                let (number, _) = self.files.get(&path)?;
                Some(Answer::Owners(self.livewire_owners.get(number)?))
            }
            Question::ActionNames(of) => {
                let names = self.action_names(of, budget)?;
                Some(Answer::ActionNames(Rc::new(names)))
            }
            Question::Directive { name, from } => {
                let candidates = self.directives.get(&name)?;
                let (file, _) = self.files.get(&from)?;
                let path = self.paths.get(*file as usize)?;
                let app = self.autoload.directory(path, budget);
                let mut found = None;
                for &(file, key) in candidates {
                    let provider = self.paths.get(file as usize)?;
                    if !budget.spend(4 + provider.len() / 16) || self.has_unknown_provider {
                        return Some(Answer::Unclear);
                    }
                    if self.autoload.directory(provider, budget) != app
                        || of_tests(provider).is_some_and(|base| !path.starts_with(base))
                    {
                        continue;
                    }
                    if found.replace(key).is_some() {
                        return Some(Answer::Unclear);
                    }
                }
                found.map(Answer::Directive)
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
