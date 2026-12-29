//! Where Laravel finds templates and components by their names.
//!
//! `layouts.app` is `layouts/app.blade.php` in a directory for views. That is `resources/views`,
//! or a directory that some code adds. `pagination::simple` is in the directory for `pagination`,
//! which only code can say.

use std::sync::Arc;

use frigg_scip::{Budget, Key, Name, Suffix, Symbols, stored};
use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::composer::{Autoload, follow, join};
use crate::lower::literal;
use crate::names::Context;
use crate::project::Answer;
use crate::syntax::{Kind, NodeExt};
use crate::types::Ty;

stored! {
    /// What some code says about the names of templates and components.
    #[derive(Debug, PartialEq, Eq)]
    pub struct Setup {
        pub kind: SetupKind,
        /// The namespace of views, what a tag has in front of `::`, or a whole tag without `x-`.
        /// Directories for components have `<` and `>` around it.
        pub name: Box<str>,
        pub to: Box<str>,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum SetupKind {
        /// A directory with templates, as the way there from the directory of the file.
        Views,
        /// The same from the directory of the application, which `base_path()` returns.
        OwnViews,
        /// The namespace of the classes for components.
        Classes,
        /// The name in front of the names of templates for components.
        Parts,
        /// The class or the template for a component. It is empty if nobody knows it.
        Component,
        /// The class for a component of Livewire. It is empty if nobody knows it.
        Livewire,
        /// The namespace of the classes for Livewire. It is empty if nobody knows it.
        LivewireClasses,
        /// The model for who is logged in. It is empty if nobody knows it.
        User,
        /// Code finds the names of factories and their models in a way that nobody knows.
        FactoryNames,
    }
}

impl Setup {
    /// The model for who is logged in. No name says that it is not known.
    pub(crate) fn user(class: &str) -> Self {
        Self {
            kind: SetupKind::User,
            name: "".into(),
            to: class.into(),
        }
    }

    /// The namespace of the classes for Livewire. No name says that it is not known.
    pub(crate) fn livewire(namespace: &str) -> Self {
        Self {
            kind: SetupKind::LivewireClasses,
            name: "".into(),
            to: namespace.trim_matches('\\').into(),
        }
    }
}

/// The file in which Laravel gives classes second names.
pub(crate) const ALIASES: &str = "config/app.php";

/// The file that says in which directories Laravel looks for templates.
pub(crate) const VIEW_PATHS: &str = "config/view.php";

/// The file that says which model is for who is logged in.
pub(crate) const USERS: &str = "config/auth.php";

/// The file that says where the classes for Livewire are.
pub(crate) const LIVEWIRE: &str = "config/livewire.php";

/// Whether a path is this file of some application.
pub(crate) fn is_file(path: &str, name: &str) -> bool {
    let start = path.len().checked_sub(name.len());
    let end = start.and_then(|start| path.get(start..));
    end.is_some_and(|end| end.eq_ignore_ascii_case(name))
}

/// The directory where Laravel looks if nobody says something else.
const VIEWS: &str = "resources/views";

/// The longest path that a symbol has completely. With only a part of it, two files could have the
/// same.
const MAX_PATH: usize = 200;

/// What the names of a template take, in steps of the budget. Every directory for views can have a
/// name of its own for all that is in it.
const NAME: usize = 64;

/// The directory of the tests that a file belongs to, with a `/` at the end. What they say about
/// names is only there while they run.
fn of_tests(path: &str) -> Option<&str> {
    let mut ends = path.match_indices('/').map(|(end, _)| end);
    ends.find(|end| is_of_tests(&path[..=*end]))
        .map(|end| &path[..=end])
}

fn is_of_tests(directory: &str) -> bool {
    let name = directory.trim_end_matches('/').rsplit('/').next();
    name.is_some_and(|name| matches!(&*name.to_ascii_lowercase(), "test" | "tests"))
}

/// A directory with templates.
struct Root {
    namespace: Box<str>,
    /// The directory of the application, the package or the tests, with a `/` at the end.
    base: Arc<str>,
    /// The file with the code that says it. `None` if the application has it from the start.
    by: Option<u32>,
}

/// A file that a name can mean.
struct Template {
    root: u32,
    /// The lowest one in a directory comes first.
    rank: u8,
    /// An application can have its own version of what a package has.
    is_of_package: bool,
    /// `None` if its path is too long.
    key: Option<Key>,
}

/// What names of templates and components mean.
#[derive(Default)]
pub(crate) struct Templates {
    roots: Vec<Root>,
    files: FxHashMap<Name, SmallVec<[Template; 1]>>,
    setups: FxHashMap<(SetupKind, Name), SmallVec<[Said; 1]>>,
}

/// What some code says, behind the directory of its application, package or tests.
type Said = (Arc<str>, Box<str>);

impl Templates {
    /// `paths` are the files of the project by their numbers, and `setups` has the numbers of the
    /// files that say it.
    pub(crate) fn new(
        paths: &[Box<str>],
        setups: Vec<(u32, Setup)>,
        autoload: &Autoload,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Self {
        let mut templates = Self::default();
        let mut by_directory = FxHashMap::<Name, SmallVec<[u32; 1]>>::default();
        // The views of a package are only there with their namespace.
        let mut packages = FxHashSet::default();
        let mut last: Option<(u32, Arc<str>, Arc<str>)> = None;
        for (file, Setup { kind, name, to }) in setups {
            let path = paths.get(file as usize).map_or("", |path| path);
            if !budget.spend(4 + (name.len() + to.len() + path.len()) / 4) {
                break;
            }
            // Setups of one file come one after the other.
            let (_, application, base) = match last.take() {
                Some(known @ (of, ..)) if of == file => known,
                _ => {
                    let application = autoload.directory(path, budget);
                    let base = of_tests(path).map_or(application.clone(), Arc::from);
                    (file, application, base)
                }
            };
            last = Some((file, application.clone(), base.clone()));
            let from = match kind {
                SetupKind::Views => &path[..path.rfind('/').unwrap_or(0)],
                SetupKind::OwnViews => &application,
                _ => {
                    let all = templates.setups.entry((kind, Name::of(&name))).or_default();
                    all.push((base, to));
                    continue;
                }
            };
            let Some(directory) = join(from, &to) else {
                continue;
            };
            let directory = Name::of(&directory);
            if kind == SetupKind::Views && !name.is_empty() {
                packages.insert(directory);
            }
            let number = templates.roots.len() as u32;
            by_directory.entry(directory).or_default().push(number);
            templates.roots.push(Root {
                namespace: name,
                base,
                by: (!is_file(path, VIEW_PATHS)).then_some(file),
            });
        }
        let package = symbols.package("");
        for path in paths {
            let Some(name) = path.strip_suffix(".php") else {
                continue;
            };
            if by_directory.is_empty() && !path.contains(VIEWS) {
                continue;
            }
            let (name, rank) = match name.strip_suffix(".blade") {
                Some(name) => (name, 0),
                None => (name, 1),
            };
            // `.` stands for `/` in a name.
            let file = name.rfind('/').map_or(0, |at| at + 1);
            if name[file..].contains('.') {
                continue;
            }
            let ends = name.bytes().enumerate().filter(|(_, byte)| *byte == b'/');
            let ends = std::iter::once(None).chain(ends.map(|(at, _)| Some(at)));
            for end in ends {
                if !budget.spend(1 + path.len() / 16) {
                    return templates;
                }
                let (directory, rest) = match end {
                    Some(end) => (&name[..end], &name[end + 1..]),
                    None => ("", name),
                };
                let base = directory.strip_suffix(VIEWS);
                let directory = Name::of(directory);
                let base = base.filter(|base| base.is_empty() || base.ends_with('/'));
                if let Some(base) = base.filter(|_| !packages.contains(&directory)) {
                    let roots = by_directory.entry(directory).or_default();
                    let is_own = |root: &u32| templates.roots[*root as usize].namespace.is_empty();
                    if !roots.iter().any(is_own) {
                        roots.push(templates.roots.len() as u32);
                        templates.roots.push(Root {
                            namespace: "".into(),
                            base: base.into(),
                            by: None,
                        });
                    }
                }
                let Some(roots) = by_directory.get(&directory) else {
                    continue;
                };
                if rest.contains('.') {
                    continue;
                }
                let key = (path.len() <= MAX_PATH)
                    .then(|| symbols.share(package, Suffix::Namespace, path));
                let rest = rest.replace('/', ".");
                for root in roots.iter().copied() {
                    let namespace = &templates.roots[root as usize].namespace;
                    if !budget.spend(NAME + (namespace.len() + rest.len()) / 4) {
                        return templates;
                    }
                    let is_of_package = !namespace.is_empty();
                    let mut add = |name: &str| {
                        let files = templates.files.entry(Name::of(name)).or_default();
                        files.push(Template {
                            root,
                            rank,
                            is_of_package,
                            key,
                        });
                    };
                    if is_of_package {
                        add(&format!("{namespace}::{rest}"));
                        continue;
                    }
                    add(&rest);
                    if let Some(rest) = rest.strip_prefix("errors.") {
                        add(&format!("errors::{rest}"));
                    }
                    if let Some((package, rest)) = rest
                        .strip_prefix("vendor.")
                        .and_then(|rest| rest.split_once('.'))
                    {
                        add(&format!("{package}::{rest}"));
                    }
                }
            }
        }
        templates
    }

    /// The template with a name for the file `from`, which has a number and a path.
    pub(crate) fn template(
        &self,
        name: Name,
        (number, from): (u32, &str),
        budget: &Budget,
    ) -> Option<Answer<'_>> {
        let files = self.files.get(&name)?;
        let work = 1 + from.len() / 16;
        if !budget.spend(files.len().saturating_mul(work * 4)) {
            return None;
        }
        let root = |file: &Template| &self.roots[file.root as usize];
        let is_own = |root: &Root| root.by == Some(number);
        let is_around = |root: &Root| from.starts_with(&*root.base);
        // What the file says itself counts most, and then the application around it. What an
        // application has from the start is only for itself.
        let has_own = files.iter().any(|file| is_own(root(file)));
        let has_around = files.iter().any(|file| is_around(root(file)));
        let fits = |root: &Root| match (has_own, has_around) {
            (true, _) => is_own(root) || root.by.is_none() && is_around(root),
            (false, true) => is_around(root),
            (false, false) => root.by.is_some() && !is_of_tests(&root.base),
        };
        let mut found = FxHashMap::<u32, &Template>::default();
        for file in files.iter().filter(|file| fits(root(file))) {
            let first = found.entry(file.root).or_insert(file);
            if file.rank < first.rank {
                *first = file;
            }
        }
        let is_replaced = found.values().any(|file| !file.is_of_package);
        let mut keys = found
            .values()
            .filter(|file| !(is_replaced && file.is_of_package))
            .map(|file| file.key);
        // Several directories can have one with this name, and settings decide between them.
        let first = keys.next()?;
        let is_only = keys.all(|key| key == first);
        Some(match first.filter(|_| is_only) {
            Some(key) => Answer::Template(key),
            None => Answer::Unclear,
        })
    }

    /// What some code says about a name, for the file at `from`.
    pub(crate) fn setup(
        &self,
        kind: SetupKind,
        name: Name,
        from: &str,
        budget: &Budget,
    ) -> Option<Answer<'_>> {
        let all = self.setups.get(&(kind, name))?;
        if !budget.spend(all.len().saturating_mul(4 + from.len() / 16)) {
            return None;
        }
        let around = all.iter().filter(|(base, _)| from.starts_with(&**base));
        let mut fitting = match around.clone().next() {
            Some(_) => around.collect::<Vec<_>>(),
            None => all.iter().filter(|(base, _)| !is_of_tests(base)).collect(),
        };
        let (_, one) = fitting.pop()?;
        let is_known = !one.is_empty() && fitting.iter().all(|(_, other)| other == one);
        Some(match is_known {
            true => Answer::Text(one),
            false => Answer::Unclear,
        })
    }
}

/// The name of the component for a class if nothing else gives it one.
fn component_name(class: &str) -> String {
    let around = "\\View\\Components\\";
    let class = class.trim_start_matches('\\');
    let parts = match class.split_once(around) {
        Some((_, class)) => class,
        None => class.rsplit(['\\', '/']).next().unwrap_or(class),
    };
    let mut name = String::new();
    for letter in parts.chars() {
        match letter {
            '\\' => name.push(':'),
            letter if letter.is_ascii_uppercase() => {
                if !name.is_empty() && !name.ends_with(':') {
                    name.push('-');
                }
                name.push(letter.to_ascii_lowercase());
            }
            letter => name.push(letter),
        }
    }
    name
}

/// Reads calls such as `$this->loadViewsFrom(__DIR__.'/../views', 'shop')`.
pub(crate) struct SetupReader<'c> {
    pub path: &'c str,
    pub source: &'c str,
    pub context: &'c Context<'c>,
    pub budget: &'c Budget,
}

/// The values of the arguments of a call.
pub(crate) fn values<'t>(arguments: Option<Node<'t>>) -> impl Iterator<Item = Node<'t>> {
    let arguments = arguments.into_iter().flat_map(NodeExt::parts);
    arguments.filter_map(|argument| argument.parts().into_iter().last())
}

impl SetupReader<'_> {
    /// What a call of a method says. It is empty if the call has nothing to do with templates.
    pub(crate) fn read(&self, node: Node<'_>) -> Vec<Setup> {
        let name = node.field("name").filter(|name| name.k() == Kind::Name);
        let Some(name) = name.map(|name| name.text(self.source)) else {
            return Vec::new();
        };
        // Most calls are of something else.
        if !matches!(name.len(), 9..=27) {
            return Vec::new();
        }
        let name = name.to_ascii_lowercase();
        // Blade and Livewire have a method for components.
        let is_of = |name: &str| {
            let object = node.field("object").or_else(|| node.field("scope"));
            let object = object.map_or("", |object| object.text(self.source));
            object.len() <= 64 && object.to_ascii_lowercase().contains(name)
        };
        let is_of_livewire = name == "component" && is_of("livewire");
        if name.starts_with("component") && !is_of_livewire && !is_of("blade") {
            return Vec::new();
        }
        let values = values(node.field("arguments")).take(3).collect::<Vec<_>>();
        let value = |at: usize| values.get(at).copied();
        let text = |at: usize| literal(value(at)?, self.source);
        let found = match &*name {
            "component" if is_of_livewire => text(0).map(|name| {
                let class = value(1).and_then(|class| self.class(class));
                let (name, to) = (name.into(), class.unwrap_or_default().into());
                let kind = SetupKind::Livewire;
                vec![Setup { kind, name, to }]
            }),
            "loadviewsfrom" => text(1).map(|name| self.views(&name, value(0))),
            "addnamespace" | "prependnamespace" | "replacenamespace" => {
                text(0).map(|name| self.views(&name, value(1)))
            }
            "addlocation" | "prependlocation" => Some(self.views("", value(0))),
            "anonymouscomponentpath" => {
                // Tags without a prefix find what is there too.
                let mut found = self.views("<>", value(0));
                if value(1).is_some() {
                    let prefix = text(1).unwrap_or_default();
                    found.extend(self.views(&format!("<{prefix}>"), value(0)));
                }
                Some(found)
            }
            "anonymouscomponentnamespace" => text(0).map(|directory| {
                let to = directory.replace('/', ".");
                let to = to.trim_matches(['.', ' ']).into();
                let name = text(1).unwrap_or(directory).into();
                let kind = SetupKind::Parts;
                vec![Setup { kind, name, to }]
            }),
            "componentnamespace" => text(0).zip(text(1)).map(|(namespace, prefix)| {
                let (name, to) = (prefix.into(), namespace.into());
                let kind = SetupKind::Classes;
                vec![Setup { kind, name, to }]
            }),
            "component" => {
                let setup = self.component(value(0), value(1), value(2));
                setup.map(|setup| vec![setup])
            }
            "components" => Some(self.components(value(0), value(1))),
            "guessfactorynamesusing" | "guessmodelnamesusing" | "usenamespace" => {
                let (name, to) = ("".into(), "".into());
                let kind = SetupKind::FactoryNames;
                Some(vec![Setup { kind, name, to }])
            }
            "loadviewcomponentsas" => Some(self.components(value(1), value(0))),
            _ => None,
        };
        found.unwrap_or_default()
    }

    /// `Name::class`, or `env('AUTH_MODEL', Name::class)`.
    pub(crate) fn user(&self, value: Node<'_>) -> Setup {
        let otherwise = values(value.field("arguments")).nth(1);
        let class = self.class(otherwise.unwrap_or(value)).unwrap_or_default();
        Setup::user(class.trim_start_matches('\\'))
    }

    /// The directories in a value, with one namespace for all of them.
    pub(crate) fn views(&self, name: &str, value: Option<Node<'_>>) -> Vec<Setup> {
        let all = match value {
            Some(list) if list.k() == Kind::ArrayCreation => {
                let parts = list.parts().into_iter();
                parts.filter_map(|part| part.parts().pop()).collect()
            }
            value => Vec::from_iter(value),
        };
        let all = all.into_iter().take_while(|_| self.budget.spend(4));
        let all = all.filter_map(|value| self.directory(value));
        let all = all.map(|(kind, to)| Setup {
            kind,
            name: name.into(),
            to,
        });
        all.collect()
    }

    /// `['panels.alert' => 'alert', Card::class]`
    fn components(&self, list: Option<Node<'_>>, prefix: Option<Node<'_>>) -> Vec<Setup> {
        let list = list.filter(|list| list.k() == Kind::ArrayCreation);
        let parts = list.into_iter().flat_map(NodeExt::parts);
        let parts = parts.take_while(|_| self.budget.spend(16));
        let setups = parts.filter_map(|part| match part.parts()[..] {
            [one] => self.component(Some(one), None, prefix),
            [one, other] => self.component(Some(one), Some(other), prefix),
            _ => None,
        });
        setups.collect()
    }

    /// `Blade::component('panels.alert', 'alert')`. A class can stand in place of the template, and
    /// then it can also come second, or its name says the one of the component.
    fn component(
        &self,
        first: Option<Node<'_>>,
        second: Option<Node<'_>>,
        prefix: Option<Node<'_>>,
    ) -> Option<Setup> {
        let text = |node: Node<'_>| self.class(node).or_else(|| literal(node, self.source));
        let is_given = |node: &Node<'_>| !node.text(self.source).eq_ignore_ascii_case("null");
        let mut to = text(first?);
        let name = match second.filter(is_given).map(text) {
            None => component_name(to.as_deref()?),
            Some(Some(class)) if class.contains('\\') => to.replace(class)?,
            Some(Some(name)) => name,
            // It is a class that nobody knows, or another name.
            Some(None) => to.take()?,
        };
        let name = match prefix.map(|prefix| literal(prefix, self.source)) {
            Some(prefix) => match prefix? {
                prefix if prefix.is_empty() => name,
                prefix => format!("{prefix}-{name}"),
            },
            None => name,
        };
        Some(Setup {
            kind: SetupKind::Component,
            name: name.into(),
            to: to.unwrap_or_default().into(),
        })
    }

    /// The full name of the class in `Some::class`, or in a text with `\`.
    fn class(&self, node: Node<'_>) -> Option<String> {
        if let Some(text) = literal(node, self.source) {
            return text.contains('\\').then_some(text);
        }
        let parts = node.parts();
        let ([class, name], Kind::ClassConstant) = (&parts[..], node.k()) else {
            return None;
        };
        let is_class = name.text(self.source).eq_ignore_ascii_case("class");
        let is_named = matches!(self.context.native_type(*class, self.source), Ty::Class(_));
        let class = class.text(self.source);
        let class = self.context.imports.full_class(class);
        class.filter(|_| is_class && is_named)
    }

    /// The way to the directory that an expression says.
    fn directory(&self, mut node: Node<'_>) -> Option<(SetupKind, Box<str>)> {
        // What happens to the path, beginning with the last.
        let mut steps = Vec::new();
        let own = self.path.rfind('/').map_or("", |at| &self.path[..at]);
        let (kind, start) = loop {
            if !self.budget.spend(4) {
                return None;
            }
            match node.k() {
                Kind::Name => match node.text(self.source) {
                    "__DIR__" => break (SetupKind::Views, own),
                    "__FILE__" => break (SetupKind::Views, self.path),
                    _ => return None,
                },
                Kind::Parenthesized => node = node.parts().pop()?,
                Kind::Binary if node.has_token(".") => {
                    let part = literal(node.field("right")?, self.source)?;
                    // `__DIR__.'views'` is a name next to the directory.
                    if !part.is_empty() && !part.starts_with('/') {
                        return None;
                    }
                    steps.push(Step::Into(part));
                    node = node.field("left")?;
                }
                Kind::FunctionCall => {
                    let function = node.field("function")?.text(self.source);
                    let function = function.trim_start_matches('\\').to_ascii_lowercase();
                    let mut values = values(node.field("arguments"));
                    let first = values.next();
                    let directory = match &*function {
                        "resource_path" => Some("resources"),
                        "base_path" => Some(""),
                        "app_path" => Some("app"),
                        "realpath" => None,
                        "dirname" => {
                            let levels = values.next().map_or("1", |node| node.text(self.source));
                            steps.push(Step::Up(levels.parse().ok()?));
                            None
                        }
                        "join_paths" => {
                            let parts = values.map(|value| literal(value, self.source));
                            let parts = parts.collect::<Option<Vec<_>>>()?;
                            steps.extend(parts.into_iter().rev().map(Step::Into));
                            None
                        }
                        _ => return None,
                    };
                    match (directory, first) {
                        (Some(directory), Some(first)) => {
                            steps.push(Step::Into(literal(first, self.source)?));
                            break (SetupKind::OwnViews, directory);
                        }
                        (Some(directory), None) => break (SetupKind::OwnViews, directory),
                        (None, first) => node = first?,
                    }
                }
                _ => return None,
            }
        };
        if !self.budget.spend(self.path.len() / 4) {
            return None;
        }
        let mut path = Vec::new();
        follow(&mut path, start)?;
        for step in steps.iter().rev() {
            match step {
                Step::Into(part) => follow(&mut path, part)?,
                // Nobody knows what is around the repository.
                Step::Up(levels) => path.truncate(path.len().checked_sub(*levels)?),
            }
        }
        if kind == SetupKind::OwnViews {
            return Some((kind, path.join("/").into()));
        }
        let own = own.split('/').filter(|name| !name.is_empty());
        let same = own
            .clone()
            .zip(&path)
            .take_while(|(one, other)| one == *other);
        let same = same.count();
        let mut way = vec![".."; own.count() - same];
        way.extend(&path[same..]);
        Some((kind, way.join("/").into()))
    }
}

/// What code does with a path.
enum Step {
    Into(String),
    /// Goes to what is around it, as often as the number says.
    Up(usize),
}
