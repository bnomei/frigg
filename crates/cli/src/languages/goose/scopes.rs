//! The names that a Goose file declares, and where each can be seen.
//!
//! One pass over the syntax tree collects them, so that looking up a name does not read the
//! statements around it again. A file can mention a name thousands of times.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::{Deref, Range};
use std::rc::Rc;

use frigg_syntax::Node;

/// What tells the type of a variable or parameter.
#[derive(Debug, Clone, Copy)]
pub(super) enum TypeSource<'a> {
    Written(Node<'a>),
    /// `let a = value`
    Value(Node<'a>),
    /// `for a in array`
    ElementOf(Node<'a>),
    /// `for a in 0..9`
    Number,
    Unknown,
}

/// A list that many mentions have in common. Only a list and its clones are equal, so comparing
/// takes the same time for every length.
#[derive(Debug)]
pub(super) struct Shared<T>(Rc<[T]>);

impl<T> From<Vec<T>> for Shared<T> {
    fn from(list: Vec<T>) -> Self {
        Self(list.into())
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> Deref for Shared<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> Eq for Shared<T> {}

impl<T> Hash for Shared<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Rc::as_ptr(&self.0).cast::<T>().hash(state);
    }
}

/// Names, and the ranges in which each has a meaning. Outer scopes come before inner ones.
struct Declared<'a, T>(HashMap<&'a str, Vec<(Range<usize>, T)>>);

impl<'a, T: Clone> Declared<'a, T> {
    fn add(&mut self, names: impl Iterator<Item = &'a str>, visible: Range<usize>, meaning: T) {
        for name in names {
            let ranges = self.0.entry(name).or_default();
            ranges.push((visible.clone(), meaning.clone()));
        }
    }

    /// The ranges of a name are apart or inside each other, and an inner one hides the outer.
    fn visible(self) -> Visible<'a, T> {
        let changes = |mut ranges: Vec<(Range<usize>, T)>| {
            ranges.sort_by_key(|(range, _)| range.start);
            let mut changes = Vec::with_capacity(2 * ranges.len());
            let mut open: Vec<(usize, T)> = Vec::new();
            for (range, meaning) in ranges {
                close(&mut open, range.start, &mut changes);
                changes.push((range.start, Some(meaning.clone())));
                open.push((range.end, meaning));
            }
            close(&mut open, usize::MAX, &mut changes);
            changes
        };
        Visible(
            self.0
                .into_iter()
                .map(|(name, ranges)| (name, changes(ranges)))
                .collect(),
        )
    }
}

/// Ends the ranges in `open` that do not go beyond `offset`.
fn close<T: Clone>(
    open: &mut Vec<(usize, T)>,
    offset: usize,
    changes: &mut Vec<(usize, Option<T>)>,
) {
    while let Some((end, _)) = open.pop_if(|(end, _)| *end <= offset) {
        changes.push((end, open.last().map(|(_, outer)| outer.clone())));
    }
}

/// Names, and what each means from an offset to the next one.
struct Visible<'a, T>(HashMap<&'a str, Vec<(usize, Option<T>)>>);

impl<T: Clone> Visible<'_, T> {
    fn at(&self, name: &str, offset: usize) -> Option<T> {
        let changes = self.0.get(name)?;
        let next = changes.partition_point(|(start, _)| *start <= offset);
        changes[next.checked_sub(1)?].1.clone()
    }
}

pub(super) struct Scopes<'a> {
    /// Parameters, variables and type parameters.
    locals: Visible<'a, TypeSource<'a>>,
    type_parameters: Visible<'a, ()>,
    /// Functions inside functions.
    functions: Visible<'a, Shared<usize>>,
    /// Variables outside of functions.
    globals: HashMap<&'a str, TypeSource<'a>>,
    /// Name and target of `namespace g = image;`
    aliases: HashMap<&'a str, &'a str>,
    file_namespace: &'a str,
    /// Declarations that write a namespace themselves, as in `fn image::blur`.
    written_namespaces: Vec<(Range<usize>, &'a str)>,
}

impl<'a> Scopes<'a> {
    pub(super) fn new(source: &'a str, root: Node<'a>) -> Self {
        let text = |node: Node<'a>| node.utf8_text(source.as_bytes()).unwrap_or_default();
        let field_text = |node: Node<'a>, field| node.child_by_field_name(field).map_or("", text);
        let names = |node: Node<'a>| node.children_by_field_name("name").map(text);

        let mut locals = Declared(HashMap::new());
        let mut type_parameters = Declared(HashMap::new());
        let mut functions = Declared(HashMap::new());
        for scope in root.descendants() {
            let range = scope.byte_range();
            match scope.kind() {
                "block" | "function_value" => {
                    for parameter in parts(scope, "parameters") {
                        locals.add(names(parameter), range.clone(), type_source(parameter));
                    }
                    let mut starts_by_name: HashMap<&str, Vec<usize>> = HashMap::new();
                    for statement in scope.children() {
                        match statement.kind() {
                            "variable_declaration" => locals.add(
                                names(statement),
                                statement.end_byte()..range.end,
                                type_source(statement),
                            ),
                            "function_declaration" => starts_by_name
                                .entry(field_text(statement, "name"))
                                .or_default()
                                .push(statement.start_byte()),
                            _ => {}
                        }
                    }
                    for (name, starts) in starts_by_name {
                        functions.add([name].into_iter(), range.clone(), starts.into());
                    }
                }
                "function_declaration" => {
                    for parameter in parts(scope, "parameters") {
                        locals.add(names(parameter), range.clone(), type_source(parameter));
                    }
                    for parameter in parts(scope, "type_parameters") {
                        locals.add(names(parameter), range.clone(), type_source(parameter));
                        type_parameters.add(names(parameter), range.clone(), ());
                    }
                }
                "extern_member" | "struct_declaration" | "enum_declaration" => {
                    for parameter in parts(scope, "type_parameters") {
                        type_parameters.add(names(parameter), range.clone(), ());
                    }
                }
                "for_expression" => {
                    let index = scope.children_by_field_name("index").map(text);
                    if let Some(body) = scope.child_by_field_name("body") {
                        locals.add(names(scope), body.byte_range(), type_source(scope));
                        locals.add(index, body.byte_range(), TypeSource::Unknown);
                    }
                }
                "match_arm" => {
                    let binding = scope
                        .child_by_field_name("pattern")
                        .and_then(|pattern| pattern.child_by_field_name("binding"))
                        .map(text);
                    if let Some(value) = scope.child_by_field_name("value") {
                        locals.add(binding.into_iter(), value.byte_range(), TypeSource::Unknown);
                    }
                }
                "const_for_statement" | "const_for_arms" | "const_for_initializer" => {
                    locals.add(names(scope), range.clone(), TypeSource::Unknown);
                    type_parameters.add(names(scope), range, ());
                }
                _ => {}
            }
        }

        let mut scopes = Self {
            locals: locals.visible(),
            type_parameters: type_parameters.visible(),
            functions: functions.visible(),
            globals: HashMap::new(),
            aliases: HashMap::new(),
            file_namespace: "",
            written_namespaces: Vec::new(),
        };
        for declaration in root.children() {
            match declaration.kind() {
                "namespace_declaration" => scopes.file_namespace = field_text(declaration, "name"),
                "namespace_alias" => {
                    scopes
                        .aliases
                        .entry(field_text(declaration, "name"))
                        .or_insert(field_text(declaration, "target"));
                }
                "variable_declaration" => {
                    let source = type_source(declaration);
                    for name in names(declaration) {
                        scopes.globals.entry(name).or_insert(source);
                    }
                }
                _ => {}
            }
            if let Some(name) = declaration.child_by_field_name("name")
                && name.kind() == "scoped_identifier"
            {
                let namespace = field_text(name, "namespace");
                scopes
                    .written_namespaces
                    .push((declaration.byte_range(), namespace));
            }
        }
        scopes
    }

    /// The parameter, variable or type parameter inside a function that `name` means at `offset`.
    /// The last one hides the others, and a variable is only seen after its declaration.
    pub(super) fn local(&self, name: &str, offset: usize) -> Option<TypeSource<'a>> {
        self.locals.at(name, offset)
    }

    pub(super) fn is_type_parameter(&self, name: &str, offset: usize) -> bool {
        self.type_parameters.at(name, offset).is_some()
    }

    /// Starts of the functions with this name in the innermost block around `offset` that declares
    /// any, in ascending order.
    pub(super) fn functions(&self, name: &str, offset: usize) -> Option<Shared<usize>> {
        self.functions.at(name, offset)
    }

    /// The first variable outside of functions that this file declares with the name.
    pub(super) fn global(&self, name: &str) -> Option<TypeSource<'a>> {
        self.globals.get(name).copied()
    }

    /// The namespace of the declaration around `offset`.
    pub(super) fn namespace_at(&self, offset: usize) -> &'a str {
        let next = self
            .written_namespaces
            .partition_point(|(declaration, _)| declaration.start <= offset);
        self.written_namespaces[..next]
            .last()
            .filter(|(declaration, _)| offset < declaration.end)
            .map_or(self.file_namespace, |(_, namespace)| namespace)
    }

    pub(super) fn without_alias(&self, namespace: &'a str) -> &'a str {
        self.aliases.get(namespace).copied().unwrap_or(namespace)
    }
}

/// The children of the child that has the field `list`.
pub(super) fn parts<'a>(
    declaration: Node<'a>,
    list: &str,
) -> impl Iterator<Item = Node<'a>> + use<'a> {
    declaration
        .child_by_field_name(list)
        .into_iter()
        .flat_map(|list| list.children())
}

fn type_source(declaration: Node<'_>) -> TypeSource<'_> {
    if let Some(written) = declaration.child_by_field_name("type") {
        return TypeSource::Written(written);
    }
    let mut values = declaration.children_by_field_name("value");
    match (declaration.kind(), values.next(), values.next()) {
        ("variable_declaration", Some(value), None) => TypeSource::Value(value),
        ("for_expression", ..) => match declaration.child_by_field_name("iterable") {
            Some(range) if range.kind() == "range_expression" => TypeSource::Number,
            Some(array) => TypeSource::ElementOf(array),
            None => TypeSource::Unknown,
        },
        _ => TypeSource::Unknown,
    }
}
