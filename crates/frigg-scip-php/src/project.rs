//! Everything that the files of a repository declare, and the answers about it.

use frigg_scip::{Budget, Key, Name, Source, Suffix, Symbols, stored, written};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::composer::Autoload;
use crate::facts::{
    Class, Code, Constant, Declares, Facts, Function, Header, Member, Space, constant_name,
};
use crate::is_manifest;
use crate::templates::{SetupKind, Templates};
use crate::types::{Ty, class_name};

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
        /// What the class with a key itself says about one of its members.
        Member { of: Key, space: Space, name: Name, is_doc: bool },
        /// Whether any class has a member with this name.
        Declared((Space, Name)),
        /// The classes that use a trait.
        Users(Name),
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
        /// Traits are among them if they use the trait themselves.
        Users(&'p Vec<Name>),
        /// The class is another name for this one.
        Alias(Name),
        Template(Key),
        Text(&'p str),
        /// Several files declare it.
        Several,
        /// Nothing says what is meant.
        Unclear,
        Yes,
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
        /// Whether PHP itself declares it.
        pub is_php: bool,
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
        pub is_php: bool,
        /// Whether the file declares it several times, under different conditions.
        pub is_repeated: bool,
        pub facts: Function,
    }

    #[derive(Debug)]
    pub struct ConstantEntry {
        pub key: Key,
        pub is_php: bool,
        /// Whether the file declares it several times.
        pub is_repeated: bool,
        pub facts: Constant,
    }
}

/// A class of a file.
struct Declared {
    entry: ClassEntry,
    /// The full name.
    text: Box<str>,
    /// Sorted by what a question about them says.
    members: Vec<MemberEntry>,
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
    /// What only code declares that never runs. Something else has to have it, because the code is
    /// there for tools that do not find it.
    never: FxHashSet<(Global, Name)>,
    by_key: FxHashMap<Key, u32>,
    /// Second names of classes.
    aliases: FxHashMap<Name, SmallVec<[Name; 1]>>,
    declared: FxHashSet<(Space, Name)>,
    /// The classes that use a trait, by its name.
    users: FxHashMap<Name, Vec<Name>>,
    autoload: Autoload,
    templates: Templates,
    /// The names of the files of which nobody knows what they declare, without the ending. A class
    /// often has the name of its file.
    unknown: FxHashSet<Name>,
}

/// The number of the file with what PHP itself declares.
const PHP: u32 = 0;

fn member_order(member: &MemberEntry) -> (Space, Name, bool) {
    (member.facts.space, member.name, member.facts.is_doc)
}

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
        for source in sources {
            let file = project.paths.len() as u32;
            let Source { path, facts } = source;
            let code = match facts {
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
                    project.unknown.insert(class_name(name));
                    None
                }
            };
            if let Some(mut code) = code {
                let own = std::mem::take(&mut code.setups).into_iter();
                setups.extend(own.map(|setup| (file, setup)));
                let package = packages[usize::from(file != PHP)];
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
            self.never.insert((of, name));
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
        let is_php = file == PHP;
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
                self.declared.insert((member.space, name));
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
            for used in &header.traits {
                if let Ty::Class((used, _)) = used {
                    let users = self.users.entry(*used).or_default();
                    // A file can declare a class several times.
                    if users.last() != Some(&header.name) {
                        users.push(header.name);
                    }
                }
            }
            self.classes.push(Declared {
                entry: ClassEntry {
                    key,
                    is_php,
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
                is_php,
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
                is_php,
                is_repeated: false,
                facts: constant,
            });
        }
        for (alias, class) in code.aliases {
            if !budget.spend(1) {
                break;
            }
            let classes = self.aliases.entry(alias).or_default();
            if !classes.contains(&class) && classes.len() < 2 {
                classes.push(class);
            }
        }
        keys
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
                None if self.never.contains(&(of, name)) => Some(Answer::Unclear),
                None => (!self.unknown.is_empty()).then_some(Answer::Unclear),
            },
        }
    }

    /// Chooses the declaration that the code of a file gets.
    fn choose(&self, of: Global, name: Name, from: Name, budget: &Budget) -> Option<Answer<'_>> {
        let candidates = self.globals.get(&(of, name))?;
        let from = self.files.get(&from).map(|(file, _)| *file)?;
        if !budget.spend(candidates.len()) {
            return None;
        }
        let own = candidates.iter().find(|candidate| candidate.file == from);
        if let Some(own) = own.filter(|own| !own.is_conditional) {
            return self.entry(of, *own);
        }
        let others = candidates.iter().filter(|candidate| candidate.file != PHP);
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
        match self.autoload.choose(class, path(from), &paths, budget) {
            Some(at) => self.entry(of, others[at]),
            None => Some(Answer::Unclear),
        }
    }

    pub(crate) fn answer(&self, question: Question, budget: &Budget) -> Option<Answer<'_>> {
        match question {
            Question::File(path) => self.files.get(&path).map(|(_, keys)| Answer::File(keys)),
            Question::Global((of, name)) => self.global(of, name),
            Question::Choice { of, name, from } => self.choose(of, name, from, budget),
            Question::Class(key) => {
                let number = *self.by_key.get(&key)?;
                Some(Answer::Class(&self.classes[number as usize].entry))
            }
            Question::Member {
                of,
                space,
                name,
                is_doc,
            } => {
                let number = *self.by_key.get(&of)?;
                let members = &self.classes[number as usize].members;
                let wanted = (space, name, is_doc);
                let at = members.partition_point(|member| member_order(member) < wanted);
                let member = members.get(at)?;
                (member_order(member) == wanted).then_some(Answer::Member(member))
            }
            Question::Users(name) => self.users.get(&name).map(Answer::Users),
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
                self.templates.setup(kind, name, path, budget)
            }
            Question::Declared(member) => {
                let is_declared = self.declared.contains(&member) || !self.unknown.is_empty();
                is_declared.then_some(Answer::Yes)
            }
        }
    }
}
