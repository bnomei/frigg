//! What annotations of Lombok add to a class of Java. Which types it has is not known here, only
//! what it can be called.

use frigg_scip::Name;
use frigg_syntax::Node;
use rustc_hash::FxHashSet;

use crate::java::{Kind, kind, part, parts};
use crate::project::CONSTRUCTOR;

/// Those after which a class can have more than its names say.
const GENERATORS: &[&str] = &[
    "AllArgsConstructor",
    "Builder",
    "Data",
    "Delegate",
    "Getter",
    "NoArgsConstructor",
    "RequiredArgsConstructor",
    "Setter",
    "StandardException",
    "SuperBuilder",
    "UtilityClass",
    "Value",
    "With",
    "WithBy",
];

/// Those that add a field called `log`.
const LOGS: &[&str] = &[
    "CommonsLog",
    "CustomLog",
    "Flogger",
    "JBossLog",
    "Log",
    "Log4j",
    "Log4j2",
    "Slf4j",
    "XSlf4j",
];

/// Leaves out a long name that would be repeated for every field or annotation.
fn short(name: Option<&str>) -> Option<&str> {
    name.map(|name| name.trim_matches('"'))
        .filter(|name| name.len() <= 200)
}

/// How a file uses Lombok.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lombok {
    is_there: bool,
    pub is_imported: bool,
    /// Whether methods can have the name of their field.
    has_accessors: bool,
}

impl Lombok {
    pub(crate) fn new(text: &str) -> Self {
        let is_there = text.contains("lombok");
        Self {
            is_there,
            is_imported: false,
            has_accessors: is_there && text.contains("Accessors"),
        }
    }

    /// The name of an annotation, if it is one of Lombok.
    fn own<'t>(&self, name: &'t str) -> Option<&'t str> {
        match name.rsplit_once('.') {
            Some((place, name)) => place.starts_with("lombok").then_some(name),
            None => self.is_imported.then_some(name),
        }
    }

    pub(crate) fn is_generator(&self, name: &str) -> bool {
        let own = self.own(name);
        own.is_some_and(|name| GENERATORS.contains(&name))
    }

    /// The annotations of a declaration, by their names.
    fn on<'t>(&self, node: Node<'t>, text: &'t str) -> Vec<(&'t str, Node<'t>)> {
        let modifiers = part(node, Kind::Modifiers).into_iter().flat_map(parts);
        let all = modifiers.filter_map(|part| match kind(part) {
            Kind::Annotation | Kind::MarkerAnnotation => {
                let name = part.child_by_field_name("name")?;
                Some((self.own(text.get(name.byte_range())?)?, part))
            }
            _ => None,
        });
        all.collect()
    }

    /// The names of the members that a class can have without declaring them. `false` is for those
    /// of its builder.
    pub(crate) fn members<'t>(&self, class: Node<'t>, text: &'t str) -> Vec<(Name, bool)> {
        if !self.is_there {
            return Vec::new();
        }
        let mut made = Made::default();
        let on_class = self.on(class, text);
        let name_of = |node: Node<'t>, field: &str| {
            let name = node.child_by_field_name(field);
            let name = name.and_then(|name| text.get(name.byte_range()));
            // `List<A>` is `List`.
            name.map(|name| name.split('<').next().unwrap_or(name).trim())
        };
        let own = short(name_of(class, "name")).unwrap_or_default();
        for (name, annotation) in &on_class {
            made.add_for(name, *annotation, own, text);
        }
        let for_class = Methods::new(&on_class);
        let builder = Builder::new(&on_class, text);
        let components = class.child_by_field_name("parameters");
        let components = components.into_iter().flat_map(parts);
        let body = class.child_by_field_name("body");
        let body = body.into_iter().flat_map(parts);
        let body = body.flat_map(|node| match kind(node) {
            Kind::EnumBodyDeclarations => parts(node).collect(),
            _ => vec![node],
        });
        for node in components.chain(body) {
            let on_node = match kind(node) {
                Kind::MethodDeclaration
                | Kind::Constructor
                | Kind::FieldDeclaration
                | Kind::FormalParameter => self.on(node, text),
                _ => continue,
            };
            let methods = Methods::new(&on_node).or(for_class);
            let one = Singular::new(&on_node, text);
            let name = node.child_by_field_name("name");
            let name = name.and_then(|name| text.get(name.byte_range()));
            match (kind(node), name) {
                (Kind::MethodDeclaration | Kind::Constructor, Some(name)) => {
                    let list = node.child_by_field_name("parameters");
                    let list = list.into_iter().flat_map(parts).collect::<Vec<_>>();
                    if kind(node) == Kind::MethodDeclaration {
                        made.written.insert((Name::of(name), list.len()));
                    }
                    let Some(builder) = Builder::new(&on_node, text) else {
                        continue;
                    };
                    for parameter in list {
                        if let Some(name) = name_of(parameter, "name") {
                            let one = Singular::new(&self.on(parameter, text), text);
                            made.add_built(name, self.has_accessors, builder, one);
                        }
                    }
                }
                (Kind::FieldDeclaration, _) => {
                    let names = parts(node).filter_map(|part| {
                        let name = part.child_by_field_name("name")?;
                        let is_name = kind(part) == Kind::VariableDeclarator;
                        text.get(name.byte_range()).filter(|_| is_name)
                    });
                    for name in names {
                        made.add_methods(name, self.has_accessors, methods);
                        if let Some(builder) = builder {
                            made.add_built(name, self.has_accessors, builder, one);
                        }
                    }
                }
                (Kind::FormalParameter, Some(name)) => {
                    made.add_methods(name, self.has_accessors, methods);
                    if let Some(builder) = builder {
                        made.add_built(name, self.has_accessors, builder, one);
                    }
                }
                _ => {}
            }
            for (name, annotation) in on_node {
                if name.ends_with("Builder") {
                    let built = short(name_of(node, "type")).unwrap_or(own);
                    made.add_for(name, annotation, built, text);
                }
            }
        }
        let Made {
            names,
            behind,
            written,
        } = made;
        // It leaves out what is written.
        let names = names.into_iter().filter(|made| !written.contains(made));
        let names = names.map(|(name, _)| (name, true));
        names
            .chain(behind.into_iter().map(|name| (name, false)))
            .collect()
    }
}

/// Which methods the fields of a class get.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Methods {
    is_read: bool,
    is_set: bool,
    is_copied: bool,
}

impl Methods {
    fn new(annotations: &[(&str, Node<'_>)]) -> Self {
        let has = |names: &[&str]| annotations.iter().any(|(name, _)| names.contains(name));
        Self {
            is_read: has(&["Getter", "Data", "Value"]),
            is_set: has(&["Setter", "Data"]),
            is_copied: has(&["With", "WithBy", "Wither"]),
        }
    }

    fn or(self, other: Self) -> Self {
        Self {
            is_read: self.is_read || other.is_read,
            is_set: self.is_set || other.is_set,
            is_copied: self.is_copied || other.is_copied,
        }
    }
}

/// What `@Builder` says about the methods for fields.
#[derive(Debug, Clone, Copy)]
struct Builder<'t> {
    prefix: &'t str,
}

impl<'t> Builder<'t> {
    fn new(annotations: &[(&str, Node<'_>)], text: &'t str) -> Option<Self> {
        let mut annotations = annotations.iter();
        let (_, own) = annotations.find(|(name, _)| name.ends_with("Builder"))?;
        let of = |node: Node<'_>, field: &str| {
            let part = node.child_by_field_name(field)?;
            text.get(part.byte_range())
        };
        let mut parts = own.descendants();
        let prefix = parts.find(|part| of(*part, "key") == Some("setterPrefix"));
        let prefix = prefix.and_then(|part| of(part, "value"));
        Some(Self {
            prefix: short(prefix).unwrap_or_default(),
        })
    }
}

/// `@Singular`, with the word that it has for one of several things.
#[derive(Debug, Clone, Copy)]
struct Singular<'t>(Option<&'t str>);

impl<'t> Singular<'t> {
    fn new(annotations: &[(&str, Node<'_>)], text: &'t str) -> Option<Self> {
        let mut annotations = annotations.iter();
        let (_, own) = annotations.find(|(name, _)| *name == "Singular")?;
        let mut parts = own.descendants();
        let word = parts.find(|part| kind(*part) == Kind::String);
        let word = word.and_then(|word| text.get(word.byte_range()));
        Some(Self(short(word)))
    }
}

/// The ends of words that stand for several things, and for one of them.
const PLURALS: &[(&str, &str)] = &[
    ("s", ""),
    ("es", ""),
    ("ies", "y"),
    ("ves", "f"),
    ("ves", "fe"),
    ("ices", "ex"),
    ("ices", "ix"),
    ("zzes", "z"),
    ("podes", "pus"),
    ("i", "us"),
    ("a", "um"),
    ("a", "on"),
    ("children", "child"),
    ("feet", "foot"),
    ("geese", "goose"),
    ("men", "man"),
    ("mice", "mouse"),
    ("oxen", "ox"),
    ("people", "person"),
    ("teeth", "tooth"),
];

/// What one of many `names` can be called. Lombok takes one of these, or it asks for the word.
fn singulars(many: &str) -> impl Iterator<Item = String> {
    PLURALS.iter().filter_map(move |(end, one)| {
        let at = many.len().checked_sub(end.len())?;
        let (stem, word) = many.split_at_checked(at)?;
        if !word.eq_ignore_ascii_case(end) {
            return None;
        }
        // `dangerMice` is made of two words.
        let is_capital = word.starts_with(|char: char| char.is_ascii_uppercase());
        Some(match is_capital {
            true => format!("{stem}{}", capital(one)),
            false => format!("{stem}{one}"),
        })
    })
}

fn capital(name: &str) -> String {
    let mut chars = name.chars();
    let first = chars.next().into_iter();
    first.flat_map(char::to_uppercase).chain(chars).collect()
}

fn small(name: &str) -> String {
    let mut chars = name.chars();
    let first = chars.next().into_iter();
    first.flat_map(char::to_lowercase).chain(chars).collect()
}

/// What the methods for a field can be called after.
fn stems(field: &str, has_accessors: bool) -> Vec<&str> {
    let mut stems = vec![field];
    if has_accessors {
        // `prefix = "m"` makes `getName` for `mName`, and `fluent = true` makes `name`.
        let stem = field.trim_start_matches(|char: char| char.is_lowercase() || char == '_');
        stems.extend([stem, field.trim_start_matches('_')]);
    }
    stems
}

/// Names of members with the number of their parameters.
#[derive(Default)]
struct Made {
    names: FxHashSet<(Name, usize)>,
    /// Those of the builder.
    behind: FxHashSet<Name>,
    written: FxHashSet<(Name, usize)>,
}

impl Made {
    fn add(&mut self, name: &str, count: usize) {
        self.names.insert((Name::of(name), count));
    }

    fn add_behind(&mut self, name: &str) {
        self.behind.insert(Name::of(name));
    }

    /// Adds what an annotation of a class, or `@Builder` of a method, stands for. `built` is the
    /// class whose objects are made.
    fn add_for(&mut self, name: &str, annotation: Node<'_>, built: &str, text: &str) {
        let is_data = matches!(name, "Data" | "Value");
        let is_builder = name.ends_with("Builder");
        if is_data || is_builder || name.ends_with("Constructor") || name == "StandardException" {
            self.add(CONSTRUCTOR, usize::MAX);
        }
        if is_data || name == "EqualsAndHashCode" {
            self.add("equals", 1);
            self.add("canEqual", 1);
            self.add("hashCode", 0);
        }
        if is_data || name == "ToString" {
            self.add("toString", 0);
        }
        if is_builder {
            self.add("builder", 0);
            self.add("toBuilder", 0);
            self.add_behind("build");
            self.add(&format!("{}Builder", capital(built)), usize::MAX);
        }
        if name == "SuperBuilder" {
            self.add_behind("self");
            self.add(&format!("{built}BuilderImpl"), usize::MAX);
        }
        if name == "FieldNameConstants" {
            self.add("Fields", usize::MAX);
        }
        if LOGS.contains(&name) {
            self.add("log", usize::MAX);
        }
        // Such as `staticName = "of"`, or `builderClassName = "My*Maker"`.
        let strings = annotation
            .descendants()
            .filter(|node| kind(*node) == Kind::String);
        for string in strings {
            let string = text.get(string.byte_range()).unwrap_or_default();
            let string = string.trim_matches('"');
            self.add(&string.replacen('*', &capital(built), 1), usize::MAX);
        }
    }

    /// Adds the methods that a builder has for a field.
    fn add_built(
        &mut self,
        field: &str,
        has_accessors: bool,
        Builder { prefix }: Builder<'_>,
        singular: Option<Singular<'_>>,
    ) {
        for stem in stems(field, has_accessors) {
            let mut names = vec![small(stem)];
            if let Some(Singular(word)) = singular {
                self.add_behind(&format!("clear{stem}"));
                self.add_behind(&format!("clear{}", capital(stem)));
                match word {
                    Some(word) => names.push(word.to_owned()),
                    None => names.extend(singulars(&names[0]).collect::<Vec<_>>()),
                }
            }
            for name in names {
                if !prefix.is_empty() {
                    self.add_behind(&format!("{prefix}{name}"));
                    self.add_behind(&format!("{prefix}{}", capital(&name)));
                }
                self.add_behind(&name);
            }
        }
    }

    /// Adds the methods for a field.
    fn add_methods(&mut self, field: &str, has_accessors: bool, methods: Methods) {
        if methods == Methods::default() {
            return;
        }
        let Methods {
            is_read,
            is_set,
            is_copied,
        } = methods;
        let mut stems = stems(field, has_accessors);
        if let Some(stem) = field.strip_prefix("is").filter(|_| !has_accessors) {
            stems.push(stem);
        }
        for stem in stems {
            let capital = capital(stem);
            // Those who ask for the names of beans get `getaName`.
            for name in [&*capital, stem] {
                if is_read {
                    self.add(&format!("get{name}"), 0);
                    self.add(&format!("is{name}"), 0);
                }
                if is_set {
                    self.add(&format!("set{name}"), 1);
                }
                if is_copied {
                    self.add(&format!("with{name}"), 1);
                    self.add(&format!("with{name}By"), 1);
                }
            }
            if has_accessors {
                self.add(&small(stem), usize::MAX);
            }
        }
    }
}
