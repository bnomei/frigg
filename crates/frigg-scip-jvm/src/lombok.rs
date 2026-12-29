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

    /// The names of the members that a class can have without declaring them.
    pub(crate) fn members(&self, class: Node<'_>, text: &str) -> Vec<Name> {
        if !self.is_there {
            return Vec::new();
        }
        let mut made = Made::default();
        let on_class = self.on(class, text);
        for (name, annotation) in &on_class {
            made.add_for(name, *annotation, text);
        }
        let for_class = Methods::new(&on_class);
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
            let name = node.child_by_field_name("name");
            let name = name.and_then(|name| text.get(name.byte_range()));
            match (kind(node), name) {
                (Kind::MethodDeclaration, Some(name)) => {
                    let list = node.child_by_field_name("parameters");
                    let count = list.into_iter().flat_map(parts).count();
                    made.written.insert((Name::of(name), count));
                }
                (Kind::FieldDeclaration, _) => {
                    let names = parts(node).filter_map(|part| {
                        let name = part.child_by_field_name("name")?;
                        let is_name = kind(part) == Kind::VariableDeclarator;
                        text.get(name.byte_range()).filter(|_| is_name)
                    });
                    for name in names {
                        made.add_methods(name, self.has_accessors, methods);
                    }
                }
                (Kind::FormalParameter, Some(name)) => {
                    made.add_methods(name, self.has_accessors, methods);
                }
                _ => {}
            }
            for (name, annotation) in on_node {
                if name.ends_with("Builder") {
                    made.add_for(name, annotation, text);
                }
            }
        }
        let Made { names, written } = made;
        // It leaves out what is written.
        let names = names.into_iter().filter(|made| !written.contains(made));
        names.map(|(name, _)| name).collect()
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

/// Names of members with the number of their parameters.
#[derive(Default)]
struct Made {
    names: Vec<(Name, usize)>,
    written: FxHashSet<(Name, usize)>,
}

impl Made {
    fn add(&mut self, name: &str, count: usize) {
        self.names.push((Name::of(name), count));
    }

    /// Adds what an annotation of a class, or `@Builder` of a method, stands for.
    fn add_for(&mut self, name: &str, annotation: Node<'_>, text: &str) {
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
        }
        if LOGS.contains(&name) {
            self.add("log", usize::MAX);
        }
        // Such as `staticName = "of"`.
        let strings = annotation
            .descendants()
            .filter(|node| kind(*node) == Kind::String);
        for string in strings {
            let string = text.get(string.byte_range()).unwrap_or_default();
            self.add(string.trim_matches('"'), usize::MAX);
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
        let mut stems = vec![field];
        if has_accessors {
            // `prefix = "m"` makes `getName` for `mName`, and `fluent = true` makes `name`.
            let stem = field.trim_start_matches(|char: char| char.is_lowercase() || char == '_');
            stems.extend([stem, field.trim_start_matches('_')]);
        } else if let Some(stem) = field.strip_prefix("is") {
            stems.push(stem);
        }
        for stem in stems {
            let mut chars = stem.chars();
            let first = chars.next().into_iter();
            let capital = first
                .clone()
                .flat_map(char::to_uppercase)
                .chain(chars.clone());
            let capital = capital.collect::<String>();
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
                let small = first.flat_map(char::to_lowercase).chain(chars);
                self.add(&small.collect::<String>(), usize::MAX);
            }
        }
    }
}
