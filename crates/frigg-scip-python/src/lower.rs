//! Lower Python syntax into scope programs. Resolve references only after collecting
//! all bindings, since assignments affect name lookup throughout their scope.

use frigg_scip::Budget;
use frigg_syntax::{Node, Tree};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::{SmallVec, smallvec};

use std::borrow::Cow;
use std::collections::BTreeSet;

use crate::code::{
    Argument, ArgumentKind, At, Chain, Const, DisplayKind, FileCode, Flags, ImportPath, NONE,
    OPERATORS, Op, Parameter, ParameterKind, Patch, Place, Scope, ScopeKind, Test, Variable,
    VariableKind,
};
use crate::names::normalized;
use crate::syntax::{Kind, NodeExt, parse};

/// Bound tracked attribute paths per root and by depth. Writes beyond either
/// limit share an unknown slot.
const MAX_CHAINS: usize = 100;
const MAX_CHAIN: usize = 3;

/// Limits on narrowing facts per condition and synthetic work per file.
/// Truncation at either limit marks the entire file incomplete.
const MAX_FACTS: usize = 64;
const MAX_ADDED: usize = 4_000_000;

/// Skip narrowing for larger class-test expressions.
const MAX_TESTED: usize = 200;

/// Collection methods that can introduce new element types.
const ADDING: &[&str] = &[
    "add",
    "append",
    "appendleft",
    "extend",
    "extendleft",
    "insert",
    "setdefault",
    "update",
];

/// Syntactic property decorators, including framework-specific variants.
const PROPERTIES: &[&str] = &[
    "abstractproperty",
    "cached_property",
    "classproperty",
    "hybrid_property",
    "lazy_property",
    "lazyproperty",
    "locked_cached_property",
    "property",
    "reify",
    "threaded_cached_property",
];

/// Marker arguments consumed by pytest rather than project code.
const MARKERS_OF_PYTEST: &[&str] = &[
    "filterwarnings",
    "parametrize",
    "skip",
    "skipif",
    "usefixtures",
    "xfail",
];

/// Byte limit for the class prefix used in private-name mangling.
const MAX_CLASS_NAME: usize = 200;

/// Only the first iterable of a comprehension sees the enclosing class namespace.
const NOT_IN_CLASS: u32 = NONE - 1;
/// Header reference before the enclosing class binds the name.
const NOT_YET_IN_CLASS: u32 = NONE - 2;

/// Scope programs and statement boundaries for extracting the cross-file outline.
pub(crate) struct Lowered {
    pub code: FileCode,
    /// Statement instruction ranges by scope, excluding control-flow scaffolding.
    pub statements: Vec<Vec<(u32, u32)>>,
    /// Lowering exceeded a depth or expansion limit.
    pub is_cut: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct Bindings {
    is_defined: bool,
    is_imported: bool,
    /// Rebound by more than decoration of the original definition.
    is_replaced: bool,
    is_only_none: bool,
    /// Lower ranks take precedence as attribute definition sites.
    rank: u8,
    /// Explicit binding count; parameter initialization is counted separately.
    count: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Decorators and defaults run in the enclosing context.
    Early,
    /// Annotations and class bases can see the definition's type parameters.
    Types,
    Body,
}

/// Binding override for a name whose lexical context would otherwise be lost.
struct Hint {
    /// Scope and variable indices.
    owner: (u32, u32),
    /// Binding count at the reference, used to detect later rebinding.
    count: u32,
}

struct Building {
    scope: Scope,
    /// Position of this definition within its parent.
    part: Part,
    /// Prefix of the header evaluated before type parameters enter scope.
    early_steps: u32,
    bindings: Vec<Bindings>,
    named: FxHashMap<u32, u32>,
    type_parameters: FxHashMap<u32, u32>,
    /// Includes attributes bound only by methods.
    members: FxHashMap<u32, u32>,
    /// `true` for `global`, `false` for `nonlocal`.
    redirected: FxHashMap<u32, bool>,
    chains: FxHashMap<(Place, u32), u32>,
    /// Tracked descendants invalidated by writes to each root.
    below: FxHashMap<Place, Vec<u32>>,
    /// Shared unknown slot for untracked attributes.
    rest: Option<u32>,
    statements: Vec<(u32, u32)>,
    loops: u32,
    early: BTreeSet<(u32, u32)>,
    writes: BTreeSet<u32>,
    calls: BTreeSet<u32>,
    /// Last definition by name and class/function kind.
    definitions: FxHashMap<(u32, bool), u32>,
}

struct Lower<'t, 'b> {
    text: &'t str,
    budget: &'b Budget,
    /// Byte offset of the current tree within the file.
    base: usize,
    names: FxHashMap<Cow<'t, str>, u32>,
    /// Enclosing class name stripped of leading underscores for private-name mangling.
    class: &'t str,
    out: FileCode,
    scopes: Vec<Building>,
    current: u32,
    ops: Vec<Op>,
    part: Part,
    /// Comprehension body outside the enclosing class namespace.
    is_comprehended: bool,
    /// Parse string literals as forward references.
    is_annotation: bool,
    /// Suppress duplicate links when replaying expressions for type information.
    is_quiet: bool,
    is_cut: bool,
    added: usize,
    /// Total and statically resolved `__all__` mentions.
    mentions: (u32, u32),
    /// Deferred reads of `__all__` entries at module exit.
    listed: Vec<Op>,
    blocks: u32,
    /// Nested comprehension bindings by name.
    hidden: FxHashMap<u32, Vec<(u32, u32)>>,
    hints: Vec<Hint>,
    /// Active exception aliases by name.
    caught: FxHashMap<u32, Vec<(u32, u32)>>,
    /// Terminal names of potentially mutated containers.
    growing: FxHashSet<&'t str>,
    /// Import origins, including the selected member for `from` imports.
    imported: FxHashMap<u32, Vec<(u32, Option<u32>, bool)>>,
    is_test_file: bool,
    /// Targets of paired test writes that do not escape to the project outline.
    restored: FxHashSet<usize>,
    set_names: BTreeSet<u32>,
    paths: Vec<(Place, Vec<u32>)>,
}

/// Branch-local type narrowing constraint.
struct Fact<'n> {
    subject: Node<'n>,
    class: Node<'n>,
    test: Test,
}

/// Parameter index, annotation and default expression.
type Typed<'n> = (u32, Option<Node<'n>>, Option<Node<'n>>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    Assigned,
    AssignedNone,
    /// Rebinding through a call that receives the previous value.
    Decorated,
    /// Read-modify-write operations do not define attributes.
    Updated,
    Imported,
    Defined,
}

pub(crate) fn lower(path: &str, text: &str, tree: &Tree, budget: &Budget) -> Lowered {
    let file = path.rsplit('/').next().unwrap_or(path);
    let mut lower = Lower {
        text,
        budget,
        base: 0,
        names: FxHashMap::default(),
        class: "",
        out: FileCode::default(),
        scopes: Vec::new(),
        current: 0,
        ops: Vec::new(),
        part: Part::Body,
        is_comprehended: false,
        is_annotation: false,
        is_quiet: false,
        is_cut: tree.parser_gave_up(),
        added: 0,
        mentions: (0, 0),
        listed: Vec::new(),
        blocks: 0,
        hidden: FxHashMap::default(),
        hints: Vec::new(),
        caught: FxHashMap::default(),
        growing: FxHashSet::default(),
        imported: FxHashMap::default(),
        is_test_file: file.starts_with("test_") || file.ends_with("_test.py"),
        restored: FxHashSet::default(),
        set_names: BTreeSet::new(),
        paths: Vec::new(),
    };
    lower.find_growing(tree.root_node());
    lower.add_scope(ScopeKind::Module, NONE, At::NONE);
    lower.block(tree.root_node());
    let listed = std::mem::take(&mut lower.listed);
    lower.statement(|this| this.ops.extend(listed));
    lower.scopes[0].scope.body = std::mem::take(&mut lower.ops);
    lower.finish()
}

fn is_name(text: &str) -> bool {
    let mut bytes = text.bytes();
    !text.starts_with(|first: char| first.is_ascii_digit())
        && !text.is_empty()
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

impl<'t> Lower<'t, '_> {
    fn deeper(&mut self, inner: impl FnOnce(&mut Self), otherwise: impl FnOnce(&mut Self)) {
        let budget = self.budget;
        if budget.deeper(|| inner(&mut *self)).is_none() {
            self.is_cut = true;
            otherwise(self);
        }
    }

    /// Identify containers whose contents can change after initialization.
    fn find_growing(&mut self, root: Node<'_>) {
        for node in root.descendants() {
            let grown = match node.k() {
                Kind::Call => {
                    let function = node.field("function");
                    let method = function.filter(|function| function.k() == Kind::Attribute);
                    method.filter(|method| ADDING.contains(&self.last_name(*method)))
                }
                Kind::Assignment => {
                    let left = node.field("left");
                    left.filter(|left| left.k() == Kind::Subscript)
                }
                Kind::AugmentedAssignment => {
                    let left = node.field("left");
                    left.map(|left| self.last_name(left))
                        .map(|name| self.growing.insert(name));
                    None
                }
                _ => None,
            };
            let object = grown.and_then(|grown| grown.field("object").or(grown.field("value")));
            if let Some(object) = object {
                let name = self.last_name(object);
                self.growing.insert(name);
            }
        }
    }

    fn text_of(&self, node: Node<'_>) -> &'t str {
        let range = node.byte_range();
        let range = self.base + range.start..self.base + range.end;
        self.text.get(range).unwrap_or("")
    }

    fn at(&self, node: Node<'_>) -> At {
        match self.is_quiet {
            true => At::NONE,
            false => At((self.base + node.start_byte()) as u32),
        }
    }

    fn intern(&mut self, text: impl Into<Cow<'t, str>>) -> u32 {
        let names = &mut self.out.names;
        *self
            .names
            .entry(normalized(text.into()))
            .or_insert_with_key(|text| {
                names.push((**text).into());
                names.len() as u32 - 1
            })
    }

    /// Mangle class-private names starting with `__` unless they also end with `__`.
    fn name_of(&mut self, node: Node<'_>) -> u32 {
        let text = self.text_of(node);
        self.mentions.0 += u32::from(text == "__all__" && !self.is_quiet);
        if self.class.is_empty() || !text.starts_with("__") || text.ends_with("__") {
            return self.intern(text);
        }
        if self.class.len() > MAX_CLASS_NAME {
            self.is_cut = true;
            return self.intern(text);
        }
        self.intern(format!("_{}{text}", self.class))
    }

    fn here(&mut self) -> &mut Building {
        &mut self.scopes[self.current as usize]
    }

    fn add_scope(&mut self, kind: ScopeKind, name: u32, at: At) -> u32 {
        let number = self.scopes.len() as u32;
        let parent = if number == 0 { NONE } else { self.current };
        self.scopes.push(Building {
            part: self.part,
            early_steps: 0,
            scope: Scope {
                kind,
                flags: Flags::default(),
                parent,
                name,
                at,
                head: number,
                variables: Vec::new(),
                parameters: Vec::new(),
                early: Vec::new(),
                chains: Vec::new(),
                writes: Vec::new(),
                calls: Vec::new(),
                header: Vec::new(),
                body: Vec::new(),
            },
            bindings: Vec::new(),
            named: FxHashMap::default(),
            type_parameters: FxHashMap::default(),
            members: FxHashMap::default(),
            redirected: FxHashMap::default(),
            chains: FxHashMap::default(),
            below: FxHashMap::default(),
            rest: None,
            statements: Vec::new(),
            early: BTreeSet::new(),
            writes: BTreeSet::new(),
            calls: BTreeSet::new(),
            loops: 0,
            definitions: FxHashMap::default(),
        });
        number
    }

    fn add_variable(&mut self, scope: u32, name: u32, kind: VariableKind, at: At) -> u32 {
        let building = &mut self.scopes[scope as usize];
        building.scope.variables.push(Variable {
            name,
            kind,
            is_assigned: false,
            is_shared: false,
            is_rebound: false,
            is_declared: false,
            at,
        });
        building.bindings.push(Bindings {
            is_only_none: true,
            rank: u8::MAX,
            ..Bindings::default()
        });
        building.scope.variables.len() as u32 - 1
    }

    fn add_hidden(&mut self) -> u32 {
        self.add_variable(self.current, NONE, VariableKind::Hidden, At::NONE)
    }

    fn named_variable(&mut self, scope: u32, name: u32) -> u32 {
        let building = &self.scopes[scope as usize];
        if let Some(variable) = building.named.get(&name) {
            return *variable;
        }
        let kind = match building.scope.kind {
            ScopeKind::Module | ScopeKind::Class => VariableKind::Plain,
            ScopeKind::Function | ScopeKind::Lambda => VariableKind::Private,
        };
        // A preceding method may already have registered the instance attribute.
        let member = building.members.get(&name).copied();
        let variable = member.unwrap_or_else(|| self.add_variable(scope, name, kind, At::NONE));
        let building = &mut self.scopes[scope as usize];
        building.scope.variables[variable as usize].kind = kind;
        building.named.insert(name, variable);
        if building.scope.kind == ScopeKind::Class {
            building.members.insert(name, variable);
        }
        variable
    }

    fn note_binding(&mut self, scope: u32, variable: u32, at: At, how: How, rank: u8) {
        let building = &mut self.scopes[scope as usize];
        let bindings = &mut building.bindings[variable as usize];
        bindings.count += 1;
        match how {
            How::Imported => bindings.is_imported = true,
            How::Defined => bindings.is_defined = true,
            How::Updated => {}
            How::Assigned | How::AssignedNone | How::Decorated => {
                bindings.is_replaced |= how != How::Decorated;
                bindings.is_only_none &= how == How::AssignedNone;
                let variable = &mut building.scope.variables[variable as usize];
                variable.is_assigned |= !at.is_none();
                if !at.is_none() && rank < bindings.rank {
                    bindings.rank = rank;
                    variable.at = at;
                }
            }
        }
    }

    fn store(&mut self, node: Node<'_>, how: How) {
        let name = self.name_of(node);
        let at = self.at(node);
        if let Some(op) = self.redirected(name, at, how) {
            self.ops.push(op);
            return;
        }
        let variable = self.named_variable(self.current, name);
        self.note_binding(self.current, variable, at, how, 0);
        self.forget(Place::Name(name));
        self.ops.push(Op::Store { variable, at });
    }

    fn redirected(&mut self, name: u32, at: At, how: How) -> Option<Op> {
        let is_global = *self.here().redirected.get(&name)?;
        let mut scope = 0;
        if !is_global {
            scope = self.scopes[self.current as usize].scope.parent;
            while let Some(building) = self.scopes.get(scope as usize)
                && self.budget.spend(1)
            {
                let is_function =
                    matches!(building.scope.kind, ScopeKind::Function | ScopeKind::Lambda);
                if is_function && building.named.contains_key(&name) {
                    break;
                }
                scope = building.scope.parent;
            }
            if scope == NONE || self.budget.is_spent() {
                return Some(Op::Pop);
            }
        }
        let variable = self.named_variable(scope, name);
        self.note_binding(scope, variable, at, how, 1);
        let shared = &mut self.scopes[scope as usize].scope.variables[variable as usize];
        shared.is_shared = true;
        shared.is_rebound = true;
        Some(Op::StoreOuter {
            scope,
            variable,
            at,
        })
    }

    /// Charge generated operations and capture metadata against the per-file limit.
    fn add(&mut self, count: usize) -> bool {
        self.added += count;
        self.is_cut |= self.added > MAX_ADDED;
        !self.is_cut
    }

    /// Invalidate tracked descendants after rebinding their root.
    fn forget(&mut self, place: Place) {
        let below = &self.scopes[self.current as usize].below;
        let count = below.get(&place).map_or(0, Vec::len);
        if count == 0 || !self.add(count) {
            return;
        }
        let below = &self.scopes[self.current as usize].below[&place];
        let below = below.iter().map(|variable| Op::Forget {
            variable: *variable,
        });
        self.ops.extend(below);
    }

    fn unknown(&mut self) {
        self.ops.push(Op::Const(Const::Unknown));
    }

    /// Record a statement range with no net stack effect.
    fn statement(&mut self, write: impl FnOnce(&mut Self)) {
        let start = self.ops.len() as u32;
        write(self);
        let end = self.ops.len() as u32;
        if end > start && self.part == Part::Body {
            self.here().statements.push((start, end));
        }
    }

    fn evaluate(&mut self, node: Node<'_>) {
        self.expression(node);
        self.ops.push(Op::Pop);
    }

    fn block(&mut self, node: Node<'_>) {
        self.blocks += 1;
        let scope = &self.scopes[self.current as usize].scope;
        let in_test = self.is_test_file
            && scope.kind == ScopeKind::Function
            && self.out.names[scope.name as usize].starts_with("test_");
        let mut previous = None;
        let mut parts = node.parts().peekable();
        while let Some(child) = parts.next() {
            if in_test
                && let Some(before) = previous
                && let Some(&guard) = parts.peek().filter(|next| next.k() == Kind::Try)
                && let Some(pair) = self.restored_patch(before, child, guard)
            {
                self.restored.extend(pair);
            }
            self.any_statement(child);
            previous = Some(child);
        }
        self.blocks -= 1;
    }

    fn any_statement(&mut self, node: Node<'_>) {
        self.deeper(|this| this.statement_inside(node), |_| {});
    }

    fn statement_inside(&mut self, node: Node<'_>) {
        match node.k() {
            Kind::ExpressionStatement => {
                for part in node.parts() {
                    self.expression_statement(part);
                }
            }
            Kind::If => self.if_statement(node),
            Kind::For => self.for_statement(node),
            Kind::While => self.while_statement(node),
            Kind::Try => self.try_statement(node),
            Kind::With => self.with_statement(node),
            Kind::Match => self.match_statement(node),
            Kind::FunctionDefinition => self.function(node, &[]),
            Kind::ClassDefinition => self.class(node, &[]),
            Kind::DecoratedDefinition => {
                let decorators = node.parts().filter(|part| part.k() == Kind::Decorator);
                let decorators = decorators.filter_map(|decorator| decorator.parts().next());
                let decorators = decorators.collect::<Vec<_>>();
                match node.field("definition") {
                    Some(node) if node.k() == Kind::ClassDefinition => {
                        self.class(node, &decorators);
                    }
                    Some(node) => self.function(node, &decorators),
                    None => {}
                }
            }
            Kind::Return => {
                let value = node.parts().next();
                if let Some(value) = value {
                    self.statement(|this| this.expression(value));
                }
                self.ops.push(Op::Return {
                    has_value: value.is_some(),
                });
            }
            Kind::Raise => {
                let mut is_abstract = false;
                self.statement(|this| {
                    for part in node.parts() {
                        is_abstract |= this.text_of(part).starts_with("NotImplementedError");
                        this.evaluate(part);
                    }
                });
                self.ops.push(Op::Raise { is_abstract });
            }
            Kind::Break => self.ops.push(Op::Break),
            Kind::Continue => self.ops.push(Op::Continue),
            Kind::Assert => {
                let mut parts = node.parts();
                let Some(condition) = parts.next() else {
                    return;
                };
                self.statement(|this| {
                    this.evaluate(condition);
                    if let Some(message) = parts.next() {
                        this.evaluate(message);
                    }
                });
                self.facts(condition, true);
            }
            Kind::Import | Kind::FutureImport => self.import(node),
            Kind::ImportFrom => self.import_from(node),
            Kind::Global | Kind::Nonlocal => {
                let is_global = node.k() == Kind::Global;
                for part in node.parts() {
                    let name = self.name_of(part);
                    self.here().redirected.insert(name, is_global);
                    self.statement(|this| this.evaluate(part));
                }
            }
            Kind::TypeAlias => self.type_alias(node),
            Kind::Delete => {
                for part in node.parts() {
                    self.statement(|this| this.delete(part));
                }
            }
            Kind::Print | Kind::Exec | Kind::Error => {
                for part in node.parts() {
                    if self.is_statement(part) {
                        self.any_statement(part);
                    } else {
                        self.statement(|this| this.evaluate(part));
                    }
                }
            }
            Kind::Block => self.block(node),
            _ if self.is_statement(node) => {}
            _ => self.statement(|this| this.evaluate(node)),
        }
    }

    fn delete(&mut self, node: Node<'_>) {
        if matches!(
            node.k(),
            Kind::Tuple | Kind::List | Kind::ExpressionList | Kind::Parenthesized
        ) {
            for part in node.parts() {
                self.deeper(|this| this.delete(part), |_| {});
            }
            return;
        }
        self.evaluate(node);
        if node.k() == Kind::Identifier {
            self.unbind(node);
        } else if let Some(name) = node.field("attribute")
            && let Some(place) = self.make_place(node)
        {
            // Deleting an instance attribute can reveal a class binding.
            let name = self.name_of(name);
            self.here().writes.insert(name);
            self.forget(place);
            match place {
                Place::Variable(variable) if !self.is_rest(Some(place)) => {
                    self.ops.push(Op::Forget { variable });
                }
                _ => self.set_rest(place),
            }
        }
    }

    /// `del` alone makes a name local unless redirected by `global` or `nonlocal`.
    fn unbind(&mut self, node: Node<'_>) {
        let name = self.name_of(node);
        if self.here().redirected.contains_key(&name) {
            return;
        }
        let variable = self.named_variable(self.current, name);
        self.here().bindings[variable as usize].count += 1;
        self.forget(Place::Name(name));
        self.ops.push(Op::Forget { variable });
    }

    /// Recover statements nested in parser error nodes.
    fn is_statement(&self, node: Node<'_>) -> bool {
        let kind = node.kind();
        kind.ends_with("_statement")
            || kind.ends_with("_definition")
            || kind.ends_with("_clause")
            || matches!(node.k(), Kind::Block | Kind::Error)
    }

    fn expression_statement(&mut self, node: Node<'_>) {
        match node.k() {
            Kind::Assignment => self.assignment(node),
            Kind::AugmentedAssignment => self.statement(|this| {
                let (Some(left), Some(right)) = (node.field("left"), node.field("right")) else {
                    return;
                };
                this.expression(left);
                this.expression(right);
                let operator = node.field("operator").map_or("", |node| this.text_of(node));
                this.binary(operator.trim_end_matches('='), true);
                let is_quiet = std::mem::replace(&mut this.is_quiet, true);
                match left.k() {
                    Kind::Identifier => this.assign(left, How::Assigned),
                    Kind::Attribute => this.assign(left, How::Updated),
                    _ => this.ops.push(Op::Pop),
                }
                this.is_quiet = is_quiet;
                this.extend_exports(left, right);
            }),
            _ => self.statement(|this| {
                this.evaluate(node);
                if let (0, Some(function)) = (this.current, node.field("function"))
                    && function.k() == Kind::Attribute
                    && let (Some(object), Some(arguments)) =
                        (function.field("object"), node.field("arguments"))
                    && let Some(argument) = arguments.parts().next()
                {
                    this.extend_exports(object, argument);
                }
            }),
        }
    }

    /// Nonliteral additions invalidate the static `__all__` list.
    fn extend_exports(&mut self, target: Node<'_>, value: Node<'_>) {
        if self.current != 0 || target.k() != Kind::Identifier || self.text_of(target) != "__all__"
        {
            return;
        }
        let Some(mut names) = self.out.exports.take() else {
            return;
        };
        if self.add_exports(value, &mut names) {
            self.out.exports = Some(names);
            self.mentions.1 += u32::from(self.blocks == 1);
        }
    }

    fn add_exports(&mut self, value: Node<'_>, names: &mut Vec<u32>) -> bool {
        if !matches!(
            value.k(),
            Kind::List | Kind::Tuple | Kind::Set | Kind::ExpressionList
        ) {
            return false;
        }
        value.parts().all(|part| {
            let content = part.part(Kind::StringContent);
            let (Kind::String, Some(content)) = (part.k(), content) else {
                return false;
            };
            let name = self.name_of(content);
            names.push(name);
            if is_name(self.text_of(content)) {
                let at = self.at(content);
                let hint = NONE;
                self.listed.extend([Op::Name { name, at, hint }, Op::Pop]);
            }
            true
        })
    }

    fn assignment(&mut self, node: Node<'_>) {
        let mut targets = Vec::new();
        let mut annotation = None;
        let mut value = Some(node);
        // The parser nests chained assignments on the right.
        while let Some(node) = value.filter(|node| node.k() == Kind::Assignment) {
            targets.extend(node.field("left"));
            annotation = annotation.or(node.field("type"));
            value = node.field("right");
        }
        self.statement(|this| {
            if let (Some(annotation), Some(target)) = (annotation, targets.first().copied()) {
                this.annotated_assignment(target, annotation, value);
                return;
            }
            let Some(value) = value else {
                return;
            };
            this.expression(value);
            if targets
                .iter()
                .any(|target| this.growing.contains(this.last_name(*target)))
            {
                this.ops.push(Op::Grow);
            }
            let how = match value.k() {
                Kind::None => How::AssignedNone,
                Kind::Call if this.is_decorated(value, &targets) => How::Decorated,
                _ if this.is_updated(value, &targets) => How::Updated,
                _ => How::Assigned,
            };
            for (index, target) in targets.iter().enumerate() {
                if index + 1 < targets.len() {
                    this.ops.push(Op::Dup);
                }
                this.assign(*target, how);
            }
        });
        if let (0, Some(value), [target]) = (self.current, value, &targets[..])
            && target.k() == Kind::Identifier
            && self.text_of(*target) == "__all__"
        {
            let mut names = Vec::new();
            let is_known = self.add_exports(value, &mut names);
            self.out.exports = is_known.then_some(names);
            self.mentions.1 += u32::from(is_known && self.blocks == 1);
        }
    }

    fn is_decorated(&mut self, call: Node<'_>, targets: &[Node<'_>]) -> bool {
        let ([target], Some(list)) = (targets, call.field("arguments")) else {
            return false;
        };
        let name = self.text_of(*target);
        let is_name = |node: Node<'_>| node.k() == Kind::Identifier && self.text_of(node) == name;
        let mut arguments = list.parts();
        is_name(*target) && arguments.any(|argument| self.budget.spend(1) && is_name(argument))
    }

    /// A read-modify-write requires an existing attribute, not a new definition.
    fn is_updated(&self, value: Node<'_>, targets: &[Node<'_>]) -> bool {
        let [target] = targets else {
            return false;
        };
        let name = self.text_of(*target);
        let is_name = |node: Node<'_>| node.k() == Kind::Attribute && self.text_of(node) == name;
        target.k() == Kind::Attribute && value.descendants().any(is_name)
    }

    fn annotated_assignment(
        &mut self,
        target: Node<'_>,
        annotation: Node<'_>,
        value: Option<Node<'_>>,
    ) {
        let last = self.text_of(annotation);
        let last = last.rsplit_once('.').map_or(last, |(_, last)| last);
        // Bare `Final` infers the type from the initializer.
        if let ("TypeAlias" | "Final" | "ClassVar", Some(value)) = (last, value) {
            self.annotation(annotation);
            self.ops.push(Op::Pop);
            match last {
                "TypeAlias" => self.annotation(value),
                _ => self.expression(value),
            }
            self.assign(target, How::Assigned);
            return;
        }
        self.annotation(annotation);
        self.ops.push(Op::Instantiate);
        if let Some(value) = value {
            self.expression(value);
        }
        let has_value = value.is_some();
        let target = self.without_parentheses(target);
        match target.k() {
            Kind::Identifier => {
                let name = self.name_of(target);
                let at = self.at(target);
                if self.here().redirected.contains_key(&name) {
                    self.ops.extend(has_value.then_some(Op::Pop));
                    self.ops.push(Op::Pop);
                    return;
                }
                let variable = self.named_variable(self.current, name);
                self.note_binding(self.current, variable, at, How::Assigned, 0);
                self.here().scope.variables[variable as usize].is_declared = true;
                self.forget(Place::Name(name));
                self.ops.push(Op::Declare {
                    variable,
                    at,
                    has_value,
                });
            }
            Kind::Attribute => {
                if let Some((variable, at)) = self.own_attribute(target, How::Assigned) {
                    let class = self.class_of_receiver(target).unwrap_or(0) as usize;
                    self.scopes[class].scope.variables[variable as usize].is_declared = true;
                    self.expression_of_object(target);
                    self.ops.push(Op::DeclareSelf {
                        variable,
                        at,
                        has_value,
                    });
                } else {
                    self.ops.extend(has_value.then_some(Op::Pop));
                    self.ops.push(Op::Pop);
                    self.evaluate(target);
                }
            }
            _ => {
                self.ops.extend(has_value.then_some(Op::Pop));
                self.ops.push(Op::Pop);
                self.evaluate(target);
            }
        }
    }

    fn without_parentheses<'n>(&self, mut node: Node<'n>) -> Node<'n> {
        while node.k() == Kind::Parenthesized
            && let Some(inner) = node.parts().next()
        {
            node = inner;
        }
        node
    }

    fn expression_of_object(&mut self, attribute: Node<'_>) {
        match attribute.field("object") {
            Some(object) => self.expression(object),
            None => self.unknown(),
        }
    }

    fn assign(&mut self, target: Node<'_>, how: How) {
        self.deeper(
            |this| this.assign_inside(target, how),
            |this| this.ops.push(Op::Pop),
        );
    }

    fn assign_inside(&mut self, target: Node<'_>, how: How) {
        match target.k() {
            Kind::Identifier => self.store(target, how),
            Kind::Attribute => {
                let place = self.make_place(target);
                let chain = match place {
                    Some(Place::Variable(variable)) if !self.is_rest(place) => Some(variable),
                    _ => None,
                };
                if let Some((variable, at)) = self.own_attribute(target, how) {
                    self.expression_of_object(target);
                    self.ops.push(Op::StoreSelf {
                        variable,
                        at,
                        chain,
                    });
                } else {
                    self.expression_of_object(target);
                    let name = target.field("attribute");
                    let at = name.map_or(At::NONE, |name| self.at(name));
                    let name = name.map_or(NONE, |name| self.name_of(name));
                    self.ops.push(Op::StoreAttr { name, at, chain });
                    if name != NONE {
                        self.here().writes.insert(name);
                        self.set_names.insert(name);
                        self.patch(target, name);
                    }
                }
                if let Some(place) = place {
                    self.forget(place);
                    self.set_rest(place);
                }
            }
            Kind::Subscript => {
                self.ops.push(Op::Pop);
                self.evaluate(target);
            }
            Kind::Tuple
            | Kind::List
            | Kind::PatternList
            | Kind::ListPattern
            | Kind::TuplePattern
            | Kind::ExpressionList => {
                let targets = target.parts().collect::<Vec<_>>();
                let is_star =
                    |node: &Node<'_>| matches!(node.k(), Kind::ListSplatPattern | Kind::ListSplat);
                let star = targets.iter().position(is_star);
                self.ops.push(Op::Unpack {
                    count: targets.len() as u32,
                    star: star.map(|star| star as u32),
                });
                for target in targets {
                    self.assign(target, How::Assigned);
                }
            }
            Kind::ListSplatPattern
            | Kind::ListSplat
            | Kind::Parenthesized
            | Kind::AsPatternTarget => match target.parts().next() {
                Some(inner) => self.assign(inner, how),
                None => self.ops.push(Op::Pop),
            },
            _ => {
                self.ops.push(Op::Pop);
                self.evaluate(target);
            }
        }
    }

    /// Recognize `old = m.f; m.f = fake; try: ... finally: m.f = old` in a test.
    /// Keep both local stores, but don't invalidate `m.f` throughout the project.
    fn restored_patch(
        &self,
        save: Node<'_>,
        write: Node<'_>,
        guard: Node<'_>,
    ) -> Option<[usize; 2]> {
        fn assignment(statement: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
            if statement.k() != Kind::ExpressionStatement || statement.has_error() {
                return None;
            }
            let assignment = statement.part(Kind::Assignment)?;
            if assignment.field("type").is_some() {
                return None;
            }
            Some((assignment.field("left")?, assignment.field("right")?))
        }
        let (backup, original) = assignment(save)?;
        let (target, replacement) = assignment(write)?;
        let object = target.field("object")?;
        let mut clauses = guard.parts();
        let body = clauses.next()?;
        let end = clauses.next()?;
        if guard.has_error() || end.k() != Kind::FinallyClause {
            return None;
        }
        let mut cleanup = end.part(Kind::Block)?.parts();
        let (restore, value) = assignment(cleanup.next()?)?;
        if cleanup.next().is_some()
            || target.k() != Kind::Attribute
            || object.k() != Kind::Identifier
            || replacement.k() != Kind::Identifier
            || backup.k() != Kind::Identifier
            || value.k() != Kind::Identifier
            || self.text_of(value) != self.text_of(backup)
            || self.text_of(original) != self.text_of(target)
            || self.text_of(restore) != self.text_of(target)
        {
            return None;
        }
        // Reject possible rebinding of either name or a direct read of the override.
        let name = |node| normalized(self.text_of(node).into());
        let saved = name(backup);
        let root = name(object);
        let member = name(target.field("attribute")?);
        let here = &self.scopes[self.current as usize];
        let nodes = body.descendants();
        if root == saved
            || !here.named.contains_key(self.names.get(&saved)?)
            || !self.imported.contains_key(self.names.get(&root)?)
            || !self.budget.spend(nodes.len())
            || nodes
                .filter(|node| node.k() == Kind::Identifier)
                .any(|node| {
                    let read = name(node);
                    read == saved
                        || read == member
                        || read == root
                            && node
                                .parent()
                                .is_none_or(|parent| parent.k() != Kind::Attribute)
                })
        {
            return None;
        }
        Some([target.start_byte(), restore.start_byte()])
    }

    /// Track cross-module attribute writes rooted at imported names.
    fn patch(&mut self, target: Node<'_>, name: u32) {
        if self.restored.contains(&target.start_byte()) {
            return;
        }
        let mut path = Vec::new();
        let mut first = target.field("object");
        while let Some(node) = first.filter(|node| node.k() == Kind::Attribute) {
            path.extend(node.field("attribute").map(|name| self.name_of(name)));
            first = node.field("object").filter(|_| self.budget.spend(1));
        }
        let Some(first) = first.filter(|first| first.k() == Kind::Identifier) else {
            return;
        };
        let first = self.name_of(first);
        // A local binding in an enclosing function can shadow the import.
        let mut scope = self.current;
        while let Some(building) = self
            .scopes
            .get(scope as usize)
            .filter(|_| self.budget.spend(1))
        {
            if let Some(variable) = building.named.get(&first) {
                if !building.bindings[*variable as usize].is_imported {
                    return;
                }
                break;
            }
            scope = building.scope.parent;
        }
        path.reverse();
        for (import, inner, is_first) in self.imported.get(&first).into_iter().flatten() {
            let patch = Patch {
                import: *import,
                is_first: *is_first,
                path: inner.iter().chain(&path).copied().collect(),
                name,
            };
            if self.budget.spend(1 + self.out.patches.len() / 16)
                && !self.out.patches.contains(&patch)
            {
                self.out.patches.push(patch);
            }
        }
    }

    fn class_of_receiver(&mut self, attribute: Node<'_>) -> Option<u32> {
        let object = attribute.field("object")?;
        if object.k() != Kind::Identifier {
            return None;
        }
        let name = self.name_of(object);
        if self.hidden.get(&name).is_some_and(|all| !all.is_empty()) || self.part != Part::Body {
            return None;
        }
        let mut scope = self.current;
        while self.budget.spend(1) {
            let building = self.scopes.get(scope as usize)?;
            if !matches!(building.scope.kind, ScopeKind::Function | ScopeKind::Lambda) {
                return None;
            }
            if let Some(variable) = building.named.get(&name) {
                let class = building.scope.parent;
                let is_method = *variable == 0
                    && building.scope.kind == ScopeKind::Function
                    && !building.scope.parameters.is_empty()
                    && !building.scope.flags.has(Flags::STATIC)
                    && self.scopes[class as usize].scope.kind == ScopeKind::Class;
                return is_method.then_some(class);
            }
            scope = building.scope.parent;
        }
        None
    }

    fn own_attribute(&mut self, attribute: Node<'_>, how: How) -> Option<(u32, At)> {
        let class = self.class_of_receiver(attribute)?;
        let node = attribute.field("attribute")?;
        let name = self.name_of(node);
        self.here().writes.insert(name);
        let at = self.at(node);
        let known = self.scopes[class as usize].members.get(&name).copied();
        let variable = known.unwrap_or_else(|| {
            let variable = self.add_variable(class, name, VariableKind::Member, At::NONE);
            let members = &mut self.scopes[class as usize].members;
            members.insert(name, variable);
            variable
        });
        let own = self.here().scope.name;
        let is_init = self
            .out
            .names
            .get(own as usize)
            .is_some_and(|name| &**name == "__init__");
        let rank = if is_init { 1 } else { 2 };
        self.note_binding(class, variable, at, how, rank);
        self.scopes[class as usize].scope.variables[variable as usize].is_rebound = true;
        Some((variable, at))
    }

    fn type_alias(&mut self, node: Node<'_>) {
        let (Some(left), Some(right)) = (node.field("left"), node.field("right")) else {
            return;
        };
        let Some(mut target) = left.parts().next() else {
            return;
        };
        let mut parameters = Vec::new();
        if target.k() == Kind::GenericType {
            let list = target.part(Kind::TypeParameter);
            parameters.extend(list.into_iter().flat_map(|list| list.parts()));
            let Some(name) = target.parts().next() else {
                return;
            };
            target = name;
        }
        self.statement(|this| {
            let mut names = Vec::new();
            for parameter in parameters {
                let node = innermost_type(parameter);
                if node.k() == Kind::Identifier {
                    let name = this.name_of(node);
                    let variable = this.add_hidden();
                    let entry = (this.current, variable);
                    this.hidden.entry(name).or_default().push(entry);
                    names.push(name);
                    this.unknown();
                    this.ops.push(Op::Store {
                        variable,
                        at: At::NONE,
                    });
                }
            }
            this.annotation(right);
            this.assign(target, How::Assigned);
            this.reveal(&names);
        });
    }

    fn reveal(&mut self, names: &[u32]) {
        for name in names {
            if let Some(entries) = self.hidden.get_mut(name) {
                entries.pop();
            }
        }
    }

    fn if_statement(&mut self, node: Node<'_>) {
        let (Some(condition), Some(consequence)) =
            (node.field("condition"), node.field("consequence"))
        else {
            return;
        };
        self.statement(|this| this.evaluate(condition));
        self.ops.push(Op::Split);
        self.ops.push(Op::Then);
        self.facts(condition, true);
        self.block(consequence);
        self.ops.push(Op::Branch);
        self.facts(condition, false);
        let mut falls_through = true;
        for clause in node.parts() {
            match clause.k() {
                Kind::ElifClause => {
                    if let Some(condition) = clause.field("condition") {
                        self.statement(|this| this.evaluate(condition));
                        self.ops.push(Op::Then);
                        self.facts(condition, true);
                        if let Some(consequence) = clause.field("consequence") {
                            self.block(consequence);
                        }
                        self.ops.push(Op::Branch);
                        self.facts(condition, false);
                    }
                }
                Kind::ElseClause => {
                    // Keep explicit writes in the final arm distinct from an untouched path.
                    self.ops.push(Op::Then);
                    self.clause(clause);
                    self.ops.push(Op::Branch);
                    falls_through = false;
                }
                _ => {}
            }
        }
        self.ops.push(Op::Merge { falls_through });
    }

    fn clause(&mut self, clause: Node<'_>) {
        if let Some(block) = clause.part(Kind::Block) {
            self.block(block);
        }
    }

    fn start_loop(&mut self, is_endless: bool) {
        let here = self.here();
        let number = here.loops;
        here.loops += 1;
        self.ops.push(Op::Loop { number, is_endless });
    }

    /// `break` bypasses the loop's `else` block.
    fn end_loop(&mut self, node: Node<'_>) {
        self.ops.push(Op::EndLoop);
        if let Some(alternative) = node.field("alternative") {
            self.ops.push(Op::Split);
            self.ops.push(Op::Then);
            self.clause(alternative);
            self.ops.push(Op::Branch);
            self.ops.push(Op::Merge {
                falls_through: true,
            });
        }
    }

    fn for_statement(&mut self, node: Node<'_>) {
        let (Some(left), Some(right)) = (node.field("left"), node.field("right")) else {
            return;
        };
        let element = self.add_hidden();
        let is_async = node.has_token("async");
        self.statement(|this| {
            this.expression(right);
            this.ops.push(Op::Iterate { is_async });
            this.ops.push(Op::Store {
                variable: element,
                at: At::NONE,
            });
        });
        self.start_loop(false);
        self.statement(|this| {
            this.ops.push(Op::Local {
                variable: element,
                at: At::NONE,
            });
            this.assign(left, How::Assigned);
        });
        if let Some(body) = node.field("body") {
            self.block(body);
        }
        self.end_loop(node);
    }

    fn while_statement(&mut self, node: Node<'_>) {
        let Some(condition) = node.field("condition") else {
            return;
        };
        self.start_loop(matches!(self.text_of(condition), "True" | "1"));
        self.statement(|this| this.evaluate(condition));
        self.facts(condition, true);
        if let Some(body) = node.field("body") {
            self.block(body);
        }
        self.end_loop(node);
    }

    fn try_statement(&mut self, node: Node<'_>) {
        let handlers = node.parts().filter(|part| part.k() == Kind::ExceptClause);
        let handlers = handlers.collect::<Vec<_>>();
        let end = node.part(Kind::FinallyClause);
        if end.is_some() {
            self.ops.push(Op::Try);
        }
        if !handlers.is_empty() {
            self.ops.push(Op::Try);
        }
        if let Some(body) = node.field("body") {
            self.block(body);
        }
        for clause in node.parts().filter(|part| part.k() == Kind::ElseClause) {
            self.clause(clause);
        }
        if !handlers.is_empty() {
            self.ops.push(Op::Except);
            for handler in handlers {
                self.ops.push(Op::Then);
                self.handler(handler);
                self.ops.push(Op::Branch);
            }
            self.ops.push(Op::Merge {
                falls_through: false,
            });
        }
        if let Some(clause) = end {
            self.ops.push(Op::Finally);
            self.clause(clause);
            self.ops.push(Op::EndFinally);
        }
    }

    fn handler(&mut self, node: Node<'_>) {
        let parts = node.parts().filter(|part| part.k() != Kind::Block);
        let mut parts = parts.collect::<Vec<_>>().into_iter();
        let mut alias = None;
        if let Some(mut value) = parts.next() {
            // Accept `as` and the Python 2 comma syntax.
            let mut target = parts.next();
            if value.k() == Kind::AsPattern {
                let mut inner = value.parts();
                if let (Some(first), Some(name)) = (inner.next(), inner.next()) {
                    (value, target) = (first, Some(name));
                    alias = Some(name);
                }
            }
            self.statement(|this| {
                this.expression(value);
                this.ops.push(Op::Caught);
                match target {
                    Some(target) => this.assign(target, How::Assigned),
                    None => this.ops.push(Op::Pop),
                }
            });
        }
        let name = alias.map(|alias| self.name_of(alias));
        let variable = name.and_then(|name| self.here().named.get(&name).copied());
        if let (Some(name), Some(variable)) = (name, variable) {
            let caught = (self.current, variable);
            self.caught.entry(name).or_default().push(caught);
            let first = self.hints.len();
            self.clause(node);
            if let Some(entries) = self.caught.get_mut(&name) {
                entries.pop();
            }
            // Rebinding the exception alias invalidates earlier closure hints.
            let count = self.here().bindings[variable as usize].count;
            _ = self.budget.spend(self.hints.len() - first);
            self.hints[first..]
                .iter_mut()
                .filter(|hint| hint.owner == caught && hint.count != count)
                .for_each(|hint| hint.owner = (NONE, NONE));
        } else {
            self.clause(node);
        }
        // Python deletes the exception alias at the end of the handler.
        if let Some(alias) = alias {
            self.statement(|this| this.unbind(alias));
        }
    }

    fn with_statement(&mut self, node: Node<'_>) {
        let is_async = node.has_token("async");
        let clause = node.part(Kind::WithClause);
        let items = clause.into_iter().flat_map(|clause| clause.parts());
        let items = items.filter_map(|item| item.field("value"));
        let values = items.flat_map(|value| {
            let is_list = matches!(value.k(), Kind::Tuple | Kind::Parenthesized)
                && value.part(Kind::AsPattern).is_some();
            let inner = is_list.then(|| value.parts());
            inner
                .into_iter()
                .flatten()
                .chain((!is_list).then_some(value))
        });
        for mut value in values {
            let mut target = None;
            if value.k() == Kind::AsPattern {
                let mut inner = value.parts();
                if let (Some(first), alias) = (inner.next(), inner.next()) {
                    (value, target) = (first, alias);
                }
            }
            self.statement(|this| {
                this.expression(value);
                this.ops.push(Op::Enter { is_async });
                match target {
                    Some(target) => this.assign(target, How::Assigned),
                    None => this.ops.push(Op::Pop),
                }
            });
        }
        // `__exit__` can suppress an exception.
        self.ops.push(Op::Try);
        if let Some(body) = node.field("body") {
            self.block(body);
        }
        self.end_try();
    }

    /// Merge normal completion with exceptions from any point in the `try` block.
    fn end_try(&mut self) {
        self.ops.extend([
            Op::Except,
            Op::Then,
            Op::Branch,
            Op::Merge {
                falls_through: false,
            },
        ]);
    }

    fn match_statement(&mut self, node: Node<'_>) {
        let mut subjects = node.children_by_field_name("subject");
        let (Some(subject), None) = (subjects.next(), subjects.next()) else {
            return self.match_many(node);
        };
        let hidden = self.add_hidden();
        self.statement(|this| {
            this.expression(subject);
            this.ops.push(Op::Store {
                variable: hidden,
                at: At::NONE,
            });
        });
        self.cases(node, hidden, Some(subject));
    }

    fn match_many(&mut self, node: Node<'_>) {
        let hidden = self.add_hidden();
        self.statement(|this| {
            let subjects = node.children_by_field_name("subject").collect::<Vec<_>>();
            for subject in &subjects {
                this.expression(*subject);
            }
            this.ops.push(Op::Display {
                kind: DisplayKind::Tuple,
                count: subjects.len() as u32,
            });
            this.ops.push(Op::Store {
                variable: hidden,
                at: At::NONE,
            });
        });
        self.cases(node, hidden, None);
    }

    fn cases(&mut self, node: Node<'_>, hidden: u32, subject: Option<Node<'_>>) {
        self.ops.push(Op::Split);
        let mut falls_through = true;
        let body = node.field("body");
        for case in body.into_iter().flat_map(|body| body.parts()) {
            if case.k() != Kind::CaseClause {
                continue;
            }
            self.ops.push(Op::Then);
            let patterns = case.parts().filter(|part| part.k() == Kind::CasePattern);
            let patterns = patterns.collect::<Vec<_>>();
            self.statement(|this| {
                this.ops.push(Op::Local {
                    variable: hidden,
                    at: At::NONE,
                });
                match patterns[..] {
                    [pattern] => this.pattern(pattern, subject),
                    _ => this.patterns(&patterns),
                }
            });
            if let Some(guard) = case.field("guard") {
                if let Some(condition) = guard.parts().next() {
                    self.statement(|this| this.evaluate(condition));
                    self.facts(condition, true);
                }
            } else if let [pattern] = patterns[..]
                && self.text_of(pattern) == "_"
            {
                falls_through = false;
            }
            self.clause(case);
            self.ops.push(Op::Branch);
        }
        self.ops.push(Op::Merge { falls_through });
    }

    fn patterns(&mut self, patterns: &[Node<'_>]) {
        let is_star = |node: &Node<'_>| {
            node.k() == Kind::SplatPattern
                || node.k() == Kind::CasePattern
                    && node.parts().next().is_some_and(|inner| {
                        matches!(inner.k(), Kind::SplatPattern | Kind::ListSplatPattern)
                    })
        };
        let star = patterns.iter().position(is_star);
        self.ops.push(Op::Unpack {
            count: patterns.len() as u32,
            star: star.map(|star| star as u32),
        });
        for pattern in patterns {
            self.pattern(*pattern, None);
        }
    }

    /// Match the stack value while retaining the subject expression for narrowing.
    fn pattern(&mut self, node: Node<'_>, subject: Option<Node<'_>>) {
        self.deeper(
            |this| this.pattern_inside(node, subject),
            |this| this.ops.push(Op::Pop),
        );
    }

    fn pattern_inside(&mut self, node: Node<'_>, subject: Option<Node<'_>>) {
        match node.k() {
            Kind::CasePattern => match node.parts().next() {
                Some(inner) => self.pattern(inner, subject),
                None => self.ops.push(Op::Pop),
            },
            Kind::DottedName => {
                let parts = node.parts().collect::<Vec<_>>();
                if let [name] = parts[..] {
                    self.store(name, How::Assigned);
                } else {
                    self.ops.push(Op::Pop);
                    self.dotted(&parts);
                    self.ops.push(Op::Pop);
                }
            }
            Kind::AsPattern => {
                let parts = node.parts().collect::<Vec<_>>();
                if let [inner, name] = parts[..] {
                    self.ops.push(Op::Dup);
                    let class = innermost_class(inner);
                    if let Some(class) = class {
                        self.ops.push(Op::Pop);
                        let is_quiet = std::mem::replace(&mut self.is_quiet, true);
                        let parts = class.parts().next();
                        let parts = parts.into_iter().flat_map(|name| name.parts());
                        self.dotted(&parts.collect::<Vec<_>>());
                        self.ops.push(Op::Instantiate);
                        self.is_quiet = is_quiet;
                    }
                    self.store(name, How::Assigned);
                    self.pattern(inner, subject);
                } else {
                    self.ops.push(Op::Pop);
                }
            }
            Kind::UnionPattern => {
                for part in node.parts() {
                    self.ops.push(Op::Dup);
                    self.pattern(part, None);
                }
                self.ops.push(Op::Pop);
            }
            Kind::ListPattern | Kind::TuplePattern => {
                let parts = node.parts().collect::<Vec<_>>();
                self.patterns(&parts);
            }
            Kind::SplatPattern | Kind::ListSplatPattern => match node.parts().next() {
                Some(name) if name.k() == Kind::Identifier => self.store(name, How::Assigned),
                _ => self.ops.push(Op::Pop),
            },
            Kind::DictPattern => {
                self.ops.push(Op::Const(Const::Unknown));
                self.ops.push(Op::Index { count: 1 });
                for part in node.parts() {
                    self.ops.push(Op::Dup);
                    self.pattern(part, None);
                }
                self.ops.push(Op::Pop);
            }
            Kind::ClassPattern => self.class_pattern(node, subject),
            Kind::Identifier => self.store(node, How::Assigned),
            _ => {
                self.ops.push(Op::Pop);
                self.evaluate(node);
            }
        }
    }

    fn class_pattern(&mut self, node: Node<'_>, subject: Option<Node<'_>>) {
        let mut parts = node.parts();
        self.ops.push(Op::Pop);
        if let Some(class) = parts.next() {
            let names = class.parts().collect::<Vec<_>>();
            self.dotted(&names);
            self.ops.push(Op::Instantiate);
            // Narrow the subject inside a matching class pattern.
            if let Some(subject) = subject.filter(|node| node.k() == Kind::Identifier) {
                let is_quiet = std::mem::replace(&mut self.is_quiet, true);
                self.expression(subject);
                self.dotted(&names);
                let name = self.name_of(subject);
                self.ops.push(Op::NarrowName {
                    name,
                    test: Test::Instance,
                });
                self.is_quiet = is_quiet;
            }
        } else {
            self.unknown();
        }
        for part in parts {
            let inner = match part.k() {
                Kind::CasePattern => part.parts().next().unwrap_or(part),
                _ => part,
            };
            self.ops.push(Op::Dup);
            if inner.k() == Kind::KeywordPattern {
                let mut inner = inner.parts();
                if let (Some(name), Some(pattern)) = (inner.next(), inner.next()) {
                    let at = self.at(name);
                    let name = self.name_of(name);
                    self.ops.push(Op::Attr {
                        name,
                        at,
                        chain: None,
                    });
                    self.pattern(pattern, None);
                } else {
                    self.ops.push(Op::Pop);
                }
            } else {
                // `__match_args__` maps positional patterns to attributes.
                self.ops.push(Op::Pop);
                self.unknown();
                self.pattern(inner, None);
            }
        }
        self.ops.push(Op::Pop);
    }

    fn dotted(&mut self, parts: &[Node<'_>]) {
        let Some((first, rest)) = parts.split_first() else {
            return self.unknown();
        };
        self.name(*first);
        for part in rest {
            let at = self.at(*part);
            let name = self.name_of(*part);
            self.ops.push(Op::Attr {
                name,
                at,
                chain: None,
            });
        }
    }

    fn import_path(&mut self, level: u32, node: Option<Node<'_>>) -> u32 {
        let mut parts = Vec::new();
        for part in node.into_iter().flat_map(|node| node.parts()) {
            if part.k() == Kind::Identifier {
                let at = self.at(part);
                parts.push((self.name_of(part), at));
            }
        }
        self.out.imports.push(ImportPath { level, parts });
        self.out.imports.len() as u32 - 1
    }

    fn import_as(&mut self, name: u32, at: At) -> u32 {
        let is_global = self.here().redirected.get(&name) == Some(&true);
        if is_global {
            // Register the module binding even though the import runs in this scope.
            let variable = self.named_variable(0, name);
            self.note_binding(0, variable, at, How::Imported, 1);
        }
        self.forget(Place::Name(name));
        let variable = self.named_variable(self.current, name);
        self.note_binding(self.current, variable, at, How::Imported, 0);
        variable
    }

    fn import(&mut self, node: Node<'_>) {
        if node.k() == Kind::FutureImport {
            return;
        }
        for item in node.parts() {
            let (path, alias) = match item.k() {
                Kind::AliasedImport => (item.field("name"), item.field("alias")),
                _ => (Some(item), None),
            };
            let import = self.import_path(0, path);
            let first = self.out.imports[import as usize].parts.first().copied();
            let Some((first, first_at)) = first else {
                continue;
            };
            self.statement(|this| {
                this.ops.push(Op::ImportPath { import });
                let (name, at) = match alias {
                    Some(alias) => (this.name_of(alias), this.at(alias)),
                    None => (first, first_at),
                };
                let entry = (import, None, alias.is_none());
                this.imported.entry(name).or_default().push(entry);
                let variable = this.import_as(name, at);
                this.ops.push(Op::Import {
                    import,
                    variable,
                    at: if alias.is_some() { at } else { At::NONE },
                    is_first: alias.is_none(),
                });
            });
        }
    }

    fn import_from(&mut self, node: Node<'_>) {
        let Some(module) = node.field("module_name") else {
            return;
        };
        let import = if module.k() == Kind::RelativeImport {
            let prefix = module.part(Kind::ImportPrefix);
            let prefix = prefix.map_or("", |prefix| self.text_of(prefix));
            let level = prefix.bytes().filter(|byte| *byte == b'.').count();
            self.import_path(level as u32, module.part(Kind::DottedName))
        } else {
            self.import_path(0, Some(module))
        };
        self.statement(|this| this.ops.push(Op::ImportPath { import }));
        if node.part(Kind::WildcardImport).is_some() {
            self.out.stars.push((import, self.blocks == 1));
            // A star import may shadow any existing module binding.
            if self.budget.spend(self.scopes[0].bindings.len()) {
                let bindings = self.scopes[0].bindings.iter_mut();
                bindings.for_each(|bindings| bindings.count += 1);
            }
            return self.statement(|this| this.ops.push(Op::Star { import }));
        }
        for item in node.children_by_field_name("name") {
            let (path, alias) = match item.k() {
                Kind::AliasedImport => (item.field("name"), item.field("alias")),
                _ => (Some(item), None),
            };
            let Some(path) = path.and_then(|path| path.parts().next()) else {
                continue;
            };
            self.statement(|this| {
                let (name, name_at) = (this.name_of(path), this.at(path));
                let (own, at) = match alias {
                    Some(alias) => (this.name_of(alias), this.at(alias)),
                    None => (name, At::NONE),
                };
                let entry = (import, Some(name), false);
                this.imported.entry(own).or_default().push(entry);
                let variable = this.import_as(own, at);
                this.ops.push(Op::FromImport {
                    import,
                    name,
                    name_at,
                    variable,
                    at,
                });
            });
        }
    }

    /// Isolate a nested program from the enclosing scope and annotation context.
    fn within(&mut self, scope: u32, part: Part, write: impl FnOnce(&mut Self)) -> Vec<Op> {
        let current = std::mem::replace(&mut self.current, scope);
        let ops = std::mem::take(&mut self.ops);
        let part = std::mem::replace(&mut self.part, part);
        let was_annotation = std::mem::replace(&mut self.is_annotation, false);
        write(self);
        self.is_annotation = was_annotation;
        self.part = part;
        self.current = current;
        std::mem::replace(&mut self.ops, ops)
    }

    /// Recognize decorator roles syntactically, before import resolution.
    fn decorator_flags(&self, decorators: &[Node<'_>], own: &str) -> Flags {
        let mut flags = Flags::default();
        for decorator in decorators {
            let function = match decorator.k() {
                Kind::Call => decorator.field("function").unwrap_or(*decorator),
                _ => *decorator,
            };
            let text = self.text_of(function);
            let (object, last) = text.rsplit_once('.').unwrap_or(("", text));
            flags.add(match last {
                "staticmethod" => Flags::STATIC,
                "classmethod" => Flags::CLASS_METHOD,
                "overload" => Flags::OVERLOAD,
                "abstractmethod" => Flags::ABSTRACT,
                "setter" | "getter" | "deleter" if object == own => Flags::ACCESSOR,
                "setter" | "getter" | "deleter" => Flags::PROPERTY,
                _ if PROPERTIES.contains(&last) => Flags::PROPERTY,
                _ => Flags::DECORATED,
            });
        }
        flags
    }

    /// Overloads and property accessors share a definition head.
    fn join_definition(&mut self, scope: u32) -> Option<u32> {
        let own = &self.scopes[scope as usize].scope;
        let (name, flags) = (own.name, own.flags);
        let key = (name, own.kind == ScopeKind::Class);
        let last = self.here().definitions.insert(key, scope);
        let joined = last.filter(|last| {
            let last = self.scopes[*last as usize].scope.flags;
            let is_property = last.has(Flags::PROPERTY) || last.has(Flags::ACCESSOR);
            last.has(Flags::OVERLOAD) || flags.has(Flags::ACCESSOR) && is_property
        });
        if let Some(last) = joined {
            self.scopes[scope as usize].scope.head = self.scopes[last as usize].scope.head;
        }
        joined
    }

    fn type_parameters(&mut self, scope: u32, node: Node<'_>) {
        let Some(list) = node.field("type_parameters") else {
            return;
        };
        for parameter in list.parts() {
            let mut inner = parameter;
            while inner.k() == Kind::Type
                && let Some(next) = inner.parts().next()
            {
                inner = next;
            }
            let bound = match inner.k() {
                Kind::ConstrainedType => inner.parts().nth(1),
                _ => None,
            };
            let name = innermost_type(inner);
            if name.k() != Kind::Identifier {
                continue;
            }
            let at = self.at(name);
            let name = self.name_of(name);
            let variable = self.add_variable(scope, name, VariableKind::TypeParameter, at);
            let building = &mut self.scopes[scope as usize];
            building.scope.variables[variable as usize].is_shared = true;
            building.type_parameters.insert(name, variable);
            match bound {
                Some(bound) => {
                    self.annotation(bound);
                    self.ops.push(Op::Instantiate);
                }
                None => self.unknown(),
            }
            self.ops.push(Op::TypeParameter { variable });
        }
    }

    fn decorators(&mut self, decorators: &[Node<'_>], own: &str, previous: Option<u32>) {
        // Apply decorators from innermost to outermost.
        for decorator in decorators.iter().rev() {
            let accessor = decorator.field("object").filter(|object| {
                decorator.k() == Kind::Attribute
                    && object.k() == Kind::Identifier
                    && self.text_of(*object) == own
            });
            match (accessor, previous) {
                (Some(object), Some(scope)) => {
                    let at = self.at(object);
                    self.ops.push(Op::Previous { scope, at });
                }
                _ => self.expression(*decorator),
            }
            self.ops.push(Op::Decorate);
        }
    }

    /// Apply class decorators here; function decorators run in the header program.
    fn define(&mut self, scope: u32, name: u32, at: At, decorators: &[Node<'_>]) {
        self.statement(|this| {
            for decorator in decorators {
                this.expression(*decorator);
            }
            if let Some(op) = this.redirected(name, at, How::Defined) {
                this.ops.extend(decorators.iter().map(|_| Op::Pop));
                this.ops.push(Op::Lambda { scope });
                this.ops.push(op);
                return;
            }
            let variable = this.named_variable(this.current, name);
            this.note_binding(this.current, variable, at, How::Defined, 0);
            this.forget(Place::Name(name));
            this.ops.push(Op::Define {
                scope,
                variable,
                at,
                decorators: decorators.len() as u32,
            });
        });
    }

    fn class(&mut self, node: Node<'_>, decorators: &[Node<'_>]) {
        let Some(name_node) = node.field("name") else {
            return;
        };
        let own = self.text_of(name_node);
        let (name, at) = (self.name_of(name_node), self.at(name_node));
        let scope = self.add_scope(ScopeKind::Class, name, at);
        let flags = self.decorator_flags(decorators, own);
        self.scopes[scope as usize].scope.flags = flags;
        self.join_definition(scope);
        let header = self.within(scope, Part::Types, |this| {
            this.type_parameters(scope, node);
            let bases = node.field("superclasses");
            for base in bases.into_iter().flat_map(|bases| bases.parts()) {
                this.note_call(match base.k() {
                    Kind::Subscript => base.field("value"),
                    _ => Some(base),
                });
                match base.k() {
                    Kind::KeywordArgument => {
                        if let (Some(name), Some(value)) = (base.field("name"), base.field("value"))
                        {
                            this.expression(value);
                            let at = this.at(name);
                            let name = this.name_of(name);
                            this.ops.push(Op::ClassKeyword { name, at });
                        }
                    }
                    Kind::ListSplat | Kind::DictionarySplat => {
                        if let Some(inner) = base.parts().next() {
                            this.evaluate(inner);
                        }
                        this.unknown();
                        this.ops.push(Op::Base);
                    }
                    _ => {
                        this.base(base);
                        this.ops.push(Op::Base);
                    }
                }
            }
        });
        let class = std::mem::replace(&mut self.class, own.trim_start_matches('_'));
        let body = self.within(scope, Part::Body, |this| {
            if let Some(body) = node.field("body") {
                this.block(body);
            }
        });
        self.class = class;
        let building = &mut self.scopes[scope as usize].scope;
        (building.header, building.body) = (header, body);
        self.define(scope, name, at, decorators);
        self.statement(|this| this.header_walruses(&[node.field("superclasses")]));
    }

    /// Header assignment expressions bind in the enclosing scope.
    fn header_walruses(&mut self, parts: &[Option<Node<'_>>]) {
        for part in parts.iter().flatten() {
            let text = self.text_of(*part);
            if !self.budget.spend(text.len() / 64) || !text.contains(":=") {
                continue;
            }
            let mut waiting = vec![*part];
            while let Some(node) = waiting.pop().filter(|_| self.budget.spend(1)) {
                match node.k() {
                    // Lambda defaults run now; the body runs on invocation.
                    Kind::Lambda => waiting.extend(node.field("parameters")),
                    Kind::NamedExpression => {
                        if self.part != Part::Body {
                            // The enclosing header traversal handles nested assignments.
                            continue;
                        }
                        let (Some(name), Some(value)) = (node.field("name"), node.field("value"))
                        else {
                            continue;
                        };
                        let is_quiet = std::mem::replace(&mut self.is_quiet, true);
                        self.expression(value);
                        self.is_quiet = is_quiet;
                        self.store(name, How::Assigned);
                        waiting.push(value);
                    }
                    _ => waiting.extend(node.parts()),
                }
            }
        }
    }

    /// Generic bases can contain string forward references.
    fn base(&mut self, node: Node<'_>) {
        match node.k() {
            Kind::Subscript => self.annotation(node),
            _ => self.expression(node),
        }
    }

    fn function(&mut self, node: Node<'_>, decorators: &[Node<'_>]) {
        let Some(name_node) = node.field("name") else {
            return;
        };
        let own = self.text_of(name_node);
        let (name, at) = (self.name_of(name_node), self.at(name_node));
        let scope = self.add_scope(ScopeKind::Function, name, at);
        let mut flags = self.decorator_flags(decorators, own);
        let is_method = self.here().scope.kind == ScopeKind::Class;
        if is_method {
            match own {
                "__new__" => flags.add(Flags::STATIC),
                "__init_subclass__" | "__class_getitem__" => flags.add(Flags::CLASS_METHOD),
                _ => {}
            }
        }
        if node.has_token("async") {
            flags.add(Flags::ASYNC);
        }
        let result = node.field("return_type");
        if result.is_some() {
            flags.add(Flags::TYPED_RESULT);
        }
        let body_node = node.field("body");
        if body_node.is_some_and(|body| self.is_stub(body)) {
            flags.add(Flags::ABSTRACT);
        }
        self.scopes[scope as usize].scope.flags = flags;
        let previous = self.join_definition(scope);
        let mut patterns = Vec::new();
        let parameters = self.parameters(scope, node.field("parameters"), &mut patterns);
        let mut header = self.within(scope, Part::Early, |this| {
            this.decorators(decorators, own, previous);
            this.defaults(&parameters);
        });
        self.scopes[scope as usize].early_steps = header.len() as u32;
        header.extend(self.within(scope, Part::Types, |this| {
            this.type_parameters(scope, node);
            this.parameter_types(&parameters);
            if let Some(result) = result {
                this.annotation(result);
                this.ops.push(Op::Instantiate);
                this.ops.push(Op::Returns);
            }
        }));
        let body = self.within(scope, Part::Body, |this| {
            this.old_patterns(&patterns);
            if let Some(body) = body_node {
                this.block(body);
            }
        });
        let building = &mut self.scopes[scope as usize].scope;
        (building.header, building.body) = (header, body);
        self.define(scope, name, at, &[]);
        self.statement(|this| this.header_walruses(&[node.field("parameters")]));
    }

    /// Recognize a stub body with an optional docstring.
    fn is_stub(&self, body: Node<'_>) -> bool {
        let mut has_ellipsis = false;
        body.parts().all(|statement| {
            let inner = statement.parts().next();
            let kind = inner.map_or(Kind::Other, NodeExt::k);
            has_ellipsis |= kind == Kind::Ellipsis;
            statement.k() == Kind::ExpressionStatement
                && matches!(kind, Kind::Ellipsis | Kind::String)
        }) && has_ellipsis
    }

    /// Python 2 permits tuple-unpacking parameters.
    fn old_patterns(&mut self, patterns: &[Node<'_>]) {
        for pattern in patterns {
            self.statement(|this| {
                this.unknown();
                this.assign(*pattern, How::Assigned);
            });
        }
    }

    /// Register all parameters, retaining annotations and defaults for header evaluation.
    fn parameters<'n>(
        &mut self,
        scope: u32,
        list: Option<Node<'n>>,
        patterns: &mut Vec<Node<'n>>,
    ) -> Vec<Typed<'n>> {
        let mut out = Vec::new();
        let mut kind = ParameterKind::Plain;
        let mut positional = 0;
        for node in list.into_iter().flat_map(|list| list.parts()) {
            let mut name = Some(node);
            let (mut ty, mut default) = (None, None);
            match node.k() {
                Kind::KeywordSeparator => {
                    kind = ParameterKind::KeywordOnly;
                    continue;
                }
                Kind::PositionalSeparator => {
                    let all = &mut self.scopes[scope as usize].scope.parameters;
                    for parameter in &mut all[positional..] {
                        parameter.kind = ParameterKind::Positional;
                    }
                    positional = all.len();
                    continue;
                }
                Kind::DefaultParameter => {
                    name = node.field("name");
                    default = node.field("value");
                }
                Kind::TypedParameter => {
                    name = node.parts().next();
                    ty = node.field("type");
                }
                Kind::TypedDefaultParameter => {
                    name = node.field("name");
                    ty = node.field("type");
                    default = node.field("value");
                }
                Kind::Error => continue,
                _ => {}
            }
            let Some(mut name) = name else {
                continue;
            };
            let mut own = kind;
            match name.k() {
                Kind::ListSplatPattern | Kind::ListSplat => {
                    own = ParameterKind::Star;
                    kind = ParameterKind::KeywordOnly;
                }
                Kind::DictionarySplatPattern | Kind::DictionarySplat => {
                    own = ParameterKind::DoubleStar;
                }
                Kind::TuplePattern => patterns.push(name),
                _ => {}
            }
            if matches!(own, ParameterKind::Star | ParameterKind::DoubleStar)
                && let Some(inner) = name.parts().next()
            {
                name = inner;
            }
            let (text, at) = match name.k() {
                Kind::Identifier => (self.name_of(name), self.at(name)),
                _ => (NONE, At::NONE),
            };
            let number = self.add_variable(scope, text, VariableKind::Parameter, at);
            let building = &mut self.scopes[scope as usize];
            building.scope.variables[number as usize].is_assigned = true;
            // A later definition or import must not erase the parameter symbol.
            building.bindings[number as usize] = Bindings {
                is_replaced: true,
                ..Bindings::default()
            };
            building.named.insert(text, number);
            building.scope.parameters.push(Parameter {
                kind: own,
                has_type: ty.is_some(),
                has_default: default.is_some(),
            });
            if ty.is_some() || default.is_some() {
                out.push((number, ty, default));
            }
        }
        out
    }

    fn defaults(&mut self, parameters: &[Typed<'_>]) {
        for (number, _, default) in parameters {
            if let Some(default) = default {
                self.expression(*default);
                self.ops.push(Op::Default { number: *number });
            }
        }
    }

    fn parameter_types(&mut self, parameters: &[Typed<'_>]) {
        for (number, ty, _) in parameters {
            if let Some(ty) = ty {
                self.annotation(*ty);
                self.ops.push(Op::Instantiate);
                self.ops.push(Op::Parameter { number: *number });
            }
        }
    }

    fn lambda(&mut self, node: Node<'_>) {
        let scope = self.add_scope(ScopeKind::Lambda, NONE, At::NONE);
        let mut patterns = Vec::new();
        let parameters = self.parameters(scope, node.field("parameters"), &mut patterns);
        let header = self.within(scope, Part::Early, |this| this.defaults(&parameters));
        self.scopes[scope as usize].early_steps = header.len() as u32;
        let body = self.within(scope, Part::Body, |this| {
            this.old_patterns(&patterns);
            if let Some(body) = node.field("body") {
                this.statement(|this| this.expression(body));
                this.ops.push(Op::Return { has_value: true });
            }
        });
        let building = &mut self.scopes[scope as usize].scope;
        (building.header, building.body) = (header, body);
        self.ops.push(Op::Lambda { scope });
        self.header_walruses(&[node.field("parameters")]);
    }

    /// Treat strings as forward references in annotation context.
    fn annotation(&mut self, node: Node<'_>) {
        let was = std::mem::replace(&mut self.is_annotation, true);
        self.expression(node);
        self.is_annotation = was;
    }

    fn plain(&mut self, node: Node<'_>) {
        let was = std::mem::replace(&mut self.is_annotation, false);
        self.expression(node);
        self.is_annotation = was;
    }

    /// Leave one expression result on the stack.
    fn expression(&mut self, node: Node<'_>) {
        self.deeper(|this| this.expression_inside(node), Self::unknown);
    }

    fn expression_inside(&mut self, node: Node<'_>) {
        // Traverse unbounded chains of calls and attributes iteratively.
        let mut around = SmallVec::<[_; 4]>::new();
        let mut first = node;
        loop {
            let left = match first.k() {
                Kind::Attribute => first.field("object"),
                Kind::Call => first.field("function"),
                Kind::Subscript => first.field("value"),
                Kind::BinaryOperator => first.field("left"),
                _ => break,
            };
            let Some(left) = left.filter(|_| self.budget.spend(1)) else {
                break;
            };
            if first.k() == Kind::Call && self.is_plain_super(first, left) {
                break;
            }
            around.push(first);
            first = left;
        }
        let mut place = None;
        if around.is_empty() || first != node {
            place = self.innermost(first);
        } else {
            self.unknown();
        }
        for node in around.into_iter().rev() {
            place = self.step(node, place);
        }
    }

    fn is_plain_super(&self, call: Node<'_>, function: Node<'_>) -> bool {
        function.k() == Kind::Identifier
            && self.text_of(function) == "super"
            && call
                .field("arguments")
                .is_some_and(|arguments| arguments.parts().next().is_none())
    }

    fn step(&mut self, node: Node<'_>, place: Option<Place>) -> Option<Place> {
        match node.k() {
            Kind::Attribute => {
                let name = node.field("attribute")?;
                let at = self.at(name);
                let name = self.name_of(name);
                let chain = place.and_then(|place| self.here().chains.get(&(place, name)).copied());
                self.ops.push(Op::Attr { name, at, chain });
                return chain.map(Place::Variable);
            }
            Kind::Call => self.call(node),
            Kind::Subscript => self.subscript(node),
            _ => {
                match node.field("right") {
                    Some(right) => self.expression(right),
                    None => self.unknown(),
                }
                let operator = node.field("operator");
                let operator = operator.map_or("", |node| self.text_of(node));
                self.binary(operator, false);
            }
        }
        None
    }

    fn binary(&mut self, operator: &str, is_update: bool) {
        let found = OPERATORS.iter().position(|(text, ..)| *text == operator);
        self.ops.push(Op::Binary {
            operator: found.map_or(NONE, |found| found as u32),
            is_update,
        });
    }

    fn last_name(&self, node: Node<'_>) -> &'t str {
        let name = match node.k() {
            Kind::Identifier => Some(node),
            Kind::Attribute => node.field("attribute"),
            _ => None,
        };
        name.map_or("", |name| self.text_of(name))
    }

    fn callee(&self, call: Node<'_>) -> &'t str {
        let function = call.field("function");
        function.map_or("", |function| self.last_name(function))
    }

    /// Detect same-method `super()` forwarding of the variadic keyword parameter.
    fn is_forwarding(&mut self, call: Node<'_>) -> bool {
        let Some(function) = call
            .field("function")
            .filter(|node| node.k() == Kind::Attribute)
        else {
            return false;
        };
        let object = function.field("object");
        if object.is_none_or(|object| object.k() != Kind::Call || self.callee(object) != "super") {
            return false;
        }
        let list = call.field("arguments");
        let mut others = list.into_iter().flat_map(|list| list.parts());
        let Some(others) = others.find(|part| part.k() == Kind::DictionarySplat) else {
            return false;
        };
        let given = others.parts().next().map(|others| self.text_of(others));
        let name = self.last_name(function);
        let scope = &self.scopes[self.current as usize].scope;
        let text = |name: u32| self.out.names.get(name as usize).map(|name| &**name);
        let last = scope.parameters.len().checked_sub(1);
        text(scope.name) == Some(name)
            && last.is_some_and(|last| {
                scope.parameters[last].kind == ParameterKind::DoubleStar
                    && text(scope.variables[last].name) == given
            })
    }

    fn note_call(&mut self, callee: Option<Node<'_>>) {
        let name = callee.and_then(|callee| match callee.k() {
            Kind::Identifier => Some(callee),
            Kind::Attribute => callee.field("attribute"),
            _ => None,
        });
        if let Some(name) = name
            && self.current != 0
        {
            let name = self.name_of(name);
            self.here().calls.insert(name);
        }
    }

    /// Recover the root and attribute path of a simple receiver.
    fn path(&mut self, node: Option<Node<'_>>) -> Option<Place> {
        let mut first = node.filter(|_| self.part == Part::Body)?;
        let mut path = Vec::new();
        while first.k() == Kind::Attribute && path.len() <= MAX_CHAIN {
            let name = self.name_of(first.field("attribute")?);
            path.push(name);
            first = first.field("object")?;
        }
        if first.k() != Kind::Identifier {
            return None;
        }
        path.reverse();
        let place = self.place_of(first);
        self.paths.push((place, path));
        Some(Place::Path(self.paths.len() as u32 - 1))
    }

    fn place_of(&mut self, node: Node<'_>) -> Place {
        let name = self.name_of(node);
        match self.hidden.get(&name).and_then(|all| all.last()).copied() {
            Some((scope, variable)) if scope == self.current => Place::Variable(variable),
            _ => Place::Name(name),
        }
    }

    /// Resolve a deferred path only if tracked attributes depend on it.
    fn followed(&self, scope: u32, place: Option<Place>) -> Option<Place> {
        let building = &self.scopes[scope as usize];
        let Some(Place::Path(number)) = place.filter(|_| !building.chains.is_empty()) else {
            return None;
        };
        let &(mut place, ref path) = self.paths.get(number as usize)?;
        for name in path {
            place = Place::Variable(*building.chains.get(&(place, *name))?);
        }
        building.below.contains_key(&place).then_some(place)
    }

    fn call(&mut self, node: Node<'_>) {
        let function = node.field("function");
        self.note_call(function);
        let object = function.filter(|function| function.k() == Kind::Attribute);
        let place = self.path(object.and_then(|function| function.field("object")));
        if self.is_forwarding(node) {
            self.here().scope.flags.add(Flags::FORWARDS);
        }
        let was_annotation = std::mem::replace(&mut self.is_annotation, false);
        let callee = self.callee(node);
        if callee == "staticmethod" {
            self.loosen(node);
        }
        let owner = object.and_then(|function| function.field("object"));
        if owner.is_some_and(|owner| self.last_name(owner) == "mark")
            && !MARKERS_OF_PYTEST.contains(&callee)
        {
            self.ops.push(Op::Marker);
        }
        // Only selected argument positions accept string annotations.
        let types = match callee {
            "cast" => 0..1,
            "NewType" => 1..2,
            "TypeVar" => 1..usize::MAX,
            _ => 0..0,
        };
        let mut arguments = SmallVec::<[_; 4]>::new();
        if let Some(list) = node.field("arguments") {
            if list.k() == Kind::GeneratorExpression {
                self.expression(list);
                arguments.push(Argument {
                    kind: ArgumentKind::Plain,
                    name: None,
                    at: At::NONE,
                    place: None,
                });
            } else {
                for (index, part) in list.parts().enumerate() {
                    self.is_annotation = types.contains(&index);
                    arguments.push(self.argument(part));
                    self.is_annotation = false;
                }
            }
        }
        self.is_annotation = was_annotation;
        let first = self.out.arguments.len() as u32;
        let count = arguments.len() as u32;
        self.out.arguments.extend(arguments);
        self.ops.push(Op::Call {
            first,
            count,
            place,
        });
    }

    /// `staticmethod` suppresses receiver binding.
    fn loosen(&mut self, call: Node<'_>) {
        let first = call.field("arguments").and_then(|list| list.parts().next());
        let Some(first) = first.filter(|first| first.k() == Kind::Identifier) else {
            return;
        };
        let name = self.name_of(first);
        let function = self.here().definitions.get(&(name, false)).copied();
        if let Some(function) = function {
            self.scopes[function as usize].scope.flags.add(Flags::LOOSE);
        }
    }

    fn argument(&mut self, node: Node<'_>) -> Argument {
        let (kind, value) = match node.k() {
            Kind::KeywordArgument => {
                let name = node.field("name");
                match node.field("value") {
                    Some(value) => self.expression(value),
                    None => self.unknown(),
                }
                return Argument {
                    place: self.path(node.field("value")),
                    kind: ArgumentKind::Keyword,
                    name: name.map(|name| self.intern(self.text_of(name))),
                    at: name.map_or(At::NONE, |name| self.at(name)),
                };
            }
            Kind::ListSplat | Kind::ParenthesizedListSplat => {
                (ArgumentKind::Star, node.parts().next())
            }
            Kind::DictionarySplat => (ArgumentKind::DoubleStar, node.parts().next()),
            _ => (ArgumentKind::Plain, Some(node)),
        };
        match value {
            Some(value) => self.expression(value),
            None => self.unknown(),
        }
        Argument {
            kind,
            name: None,
            at: At::NONE,
            place: self.path(value),
        }
    }

    fn subscript(&mut self, node: Node<'_>) {
        let base = node
            .field("value")
            .map_or("", |value| self.last_name(value));
        let parts = node.children_by_field_name("subscript");
        self.index(base, parts.collect());
    }

    fn index(&mut self, base: &str, mut parts: Vec<Node<'_>>) {
        let was_annotation = self.is_annotation;
        // Flatten the parameter list in `Callable[[A, B], C]`.
        if let ("Callable", [first, _]) = (base, &parts[..]) {
            let first = match first.k() {
                Kind::Type => first.parts().next().unwrap_or(*first),
                _ => *first,
            };
            if first.k() == Kind::List {
                parts.splice(..1, first.parts());
            }
        }
        match base {
            "Literal" => self.is_annotation = false,
            "Optional" | "Union" | "List" | "Dict" | "Set" | "FrozenSet" | "Tuple" | "Type"
            | "Callable" | "Iterable" | "Iterator" | "Sequence" | "Mapping" | "Generator"
            | "Awaitable" | "ClassVar" | "Annotated" => self.is_annotation = true,
            _ => {}
        }
        if let ([part], false) = (&parts[..], self.is_annotation)
            && let Ok(number) = self.text_of(*part).parse::<i32>()
        {
            self.ops.push(Op::Element { number });
            return;
        }
        for (index, part) in parts.iter().enumerate() {
            if base == "Annotated" && index > 0 {
                self.is_annotation = false;
            }
            if part.k() == Kind::Slice {
                for part in part.parts() {
                    self.plain(part);
                    self.ops.push(Op::Pop);
                }
                self.ops.push(Op::Const(Const::Slice));
            } else {
                self.expression(*part);
            }
        }
        self.is_annotation = was_annotation;
        self.ops.push(Op::Index {
            count: parts.len() as u32,
        });
    }

    /// Attach a binding hint for deferred [`Self::look_up`].
    fn hint(&mut self, owner: (u32, u32)) -> u32 {
        let (scope, variable) = owner;
        let count = self.scopes[scope as usize].bindings[variable as usize].count;
        self.hints.push(Hint { owner, count });
        self.hints.len() as u32 - 1
    }

    fn name(&mut self, node: Node<'_>) -> Option<Place> {
        let name = self.name_of(node);
        let at = self.at(node);
        if let Some((scope, variable)) = self.hidden.get(&name).and_then(|all| all.last()).copied()
        {
            if scope == self.current {
                self.ops.push(Op::Local { variable, at });
                return Some(Place::Variable(variable));
            }
            let hint = self.hint((scope, variable));
            self.ops.push(Op::Name { name, at, hint });
            return Some(Place::Name(name));
        }
        let mut hint = match self.is_comprehended {
            true => NOT_IN_CLASS,
            false => NONE,
        };
        let (mut part, mut around) = (self.part, self.current);
        while part != Part::Body && self.budget.spend(1) {
            let inner = &self.scopes[around as usize];
            (part, around) = (inner.part, inner.scope.parent);
            let around = &self.scopes[around as usize];
            if part == Part::Body
                && around.scope.kind == ScopeKind::Class
                && !around.named.contains_key(&name)
                && hint == NONE
            {
                hint = NOT_YET_IN_CLASS;
            }
        }
        let caught = self.caught.get(&name).and_then(|all| all.last()).copied();
        if let Some(caught) = caught.filter(|(scope, _)| hint == NONE && *scope != self.current) {
            hint = self.hint(caught);
        }
        self.ops.push(Op::Name { name, at, hint });
        Some(Place::Name(name))
    }

    fn innermost(&mut self, node: Node<'_>) -> Option<Place> {
        match node.k() {
            Kind::Identifier => return self.name(node),
            Kind::Parenthesized | Kind::Type | Kind::ParenthesizedListSplat => {
                match node.parts().next() {
                    Some(inner) => self.expression(inner),
                    None => self.unknown(),
                }
            }
            Kind::String | Kind::ConcatenatedString => self.string(node),
            Kind::Integer => {
                let is_complex = self.text_of(node).ends_with(['j', 'J']);
                self.ops.push(Op::Const(match is_complex {
                    true => Const::Complex,
                    false => Const::Int,
                }));
            }
            Kind::Float => {
                let is_complex = self.text_of(node).ends_with(['j', 'J']);
                self.ops.push(Op::Const(match is_complex {
                    true => Const::Complex,
                    false => Const::Float,
                }));
            }
            Kind::True | Kind::False => self.ops.push(Op::Const(Const::Bool)),
            Kind::None => self.ops.push(Op::Const(Const::None)),
            Kind::Ellipsis => self.ops.push(Op::Const(Const::Ellipsis)),
            Kind::Call => {
                let at = node.field("function").map(|function| self.at(function));
                self.ops.push(Op::Super {
                    at: at.unwrap_or(At::NONE),
                });
            }
            Kind::List => self.display(node, DisplayKind::List),
            Kind::Set => self.display(node, DisplayKind::Set),
            Kind::Tuple | Kind::ExpressionList | Kind::PatternList | Kind::TuplePattern => {
                self.display(node, DisplayKind::Tuple);
            }
            Kind::Dictionary => self.dictionary(node),
            Kind::ListComprehension => self.comprehension(node, DisplayKind::List),
            Kind::SetComprehension => self.comprehension(node, DisplayKind::Set),
            Kind::DictionaryComprehension => self.comprehension(node, DisplayKind::Dict),
            Kind::GeneratorExpression => self.comprehension(node, DisplayKind::Generator),
            Kind::ConditionalExpression => self.conditional(node),
            Kind::BooleanOperator => self.boolean(node),
            Kind::NotOperator => {
                match node.field("argument") {
                    Some(argument) => self.expression(argument),
                    None => self.unknown(),
                }
                self.ops.push(Op::Not);
            }
            Kind::UnaryOperator => {
                match node.field("argument") {
                    Some(argument) => self.expression(argument),
                    None => self.unknown(),
                }
                self.ops.push(Op::Unary);
            }
            Kind::ComparisonOperator => {
                // Chained comparisons short-circuit on the first false result.
                let has_walrus = self.has_walrus(node);
                let mut count = 0;
                for part in node.parts() {
                    if has_walrus && count == 2 {
                        self.ops.push(Op::Try);
                    }
                    self.expression(part);
                    count += 1;
                }
                if has_walrus && count > 2 {
                    self.end_try();
                }
                self.ops.push(Op::Compare { count });
            }
            Kind::Lambda => self.lambda(node),
            Kind::Await => {
                match node.parts().next() {
                    Some(inner) => self.expression(inner),
                    None => self.unknown(),
                }
                self.ops.push(Op::Await);
            }
            Kind::Yield => self.yielded(node),
            Kind::NamedExpression => {
                match node.field("value") {
                    Some(value) => self.expression(value),
                    None => self.unknown(),
                }
                if let Some(name) = node.field("name").filter(|_| self.part == Part::Body) {
                    self.ops.push(Op::Dup);
                    self.store(name, How::Assigned);
                }
            }
            Kind::ListSplat | Kind::SplatType | Kind::ListSplatPattern | Kind::DictionarySplat => {
                match node.parts().next() {
                    Some(inner) => self.expression(inner),
                    None => self.unknown(),
                }
                self.ops.push(Op::Iterate { is_async: false });
            }
            Kind::GenericType => {
                let mut parts = node.parts();
                let base = parts.next();
                match base {
                    Some(base) => self.expression(base),
                    None => self.unknown(),
                }
                let base = base.map_or("", |base| self.last_name(base));
                let list = node.part(Kind::TypeParameter);
                let list = list.into_iter().flat_map(|list| list.parts());
                self.index(base, list.collect());
            }
            Kind::UnionType => {
                let mut parts = node.parts();
                match parts.next() {
                    Some(first) => self.expression(first),
                    None => self.unknown(),
                }
                for part in parts {
                    self.expression(part);
                    self.binary("|", false);
                }
            }
            Kind::MemberType => {
                let mut parts = node.parts();
                match parts.next() {
                    Some(first) => self.expression(first),
                    None => self.unknown(),
                }
                for part in parts {
                    let at = self.at(part);
                    let name = self.name_of(part);
                    self.ops.push(Op::Attr {
                        name,
                        at,
                        chain: None,
                    });
                }
            }
            _ => {
                for part in node.parts() {
                    if !self.is_statement(part) {
                        self.evaluate(part);
                    }
                }
                self.unknown();
            }
        }
        None
    }

    fn has_walrus(&self, node: Node<'_>) -> bool {
        let text = self.text_of(node);
        self.budget.spend(text.len() / 64) && text.contains(":=")
    }

    fn yielded(&mut self, node: Node<'_>) {
        let scope = &mut self.here().scope;
        if matches!(scope.kind, ScopeKind::Function | ScopeKind::Lambda) {
            scope.flags.add(Flags::GENERATOR);
        }
        match node.parts().next() {
            Some(value) => self.expression(value),
            None => self.ops.push(Op::Const(Const::None)),
        }
        self.ops.push(match node.has_token("from") {
            true => Op::YieldFrom,
            false => Op::Yield,
        });
    }

    fn string(&mut self, node: Node<'_>) {
        if self.is_annotation && node.k() == Kind::String && self.forward_reference(node) {
            return;
        }
        let mut is_bytes = false;
        let mut nodes = vec![node];
        while let Some(node) = nodes.pop() {
            for part in node.parts() {
                match part.k() {
                    Kind::String | Kind::FormatSpecifier => nodes.push(part),
                    Kind::StringStart => {
                        is_bytes |= self.text_of(part).contains(['b', 'B']);
                    }
                    Kind::Interpolation => {
                        for part in part.parts() {
                            match part.k() {
                                Kind::FormatSpecifier => nodes.push(part),
                                Kind::Other if part.kind() == "type_conversion" => {}
                                _ => {
                                    self.plain(part);
                                    self.ops.push(Op::Pop);
                                }
                            }
                        }
                    }
                    // Format specifiers may contain nested expressions.
                    Kind::Other if part.kind() == "format_expression" => {
                        if let Some(inner) = part.field("expression") {
                            self.plain(inner);
                            self.ops.push(Op::Pop);
                        }
                    }
                    _ => {}
                }
            }
        }
        self.ops.push(Op::Const(match is_bytes {
            true => Const::Bytes,
            false => Const::Str,
        }));
    }

    /// Parse a string annotation as an expression with file-relative offsets.
    fn forward_reference(&mut self, node: Node<'_>) -> bool {
        let mut parts = node.parts();
        let (Some(start), Some(content), Some(_), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        let prefix = self.text_of(start);
        if content.k() != Kind::StringContent || !prefix.starts_with(['"', '\'']) {
            return false;
        }
        let whole = self.text_of(content);
        // Decoding escapes would break the byte offsets used to link names in the source.
        if whole.contains('\\') {
            return false;
        }
        let text = whole.trim_start();
        let start = self.base + content.start_byte() + (whole.len() - text.len());
        if text.split('.').all(is_name) {
            if text == "None" {
                self.ops.push(Op::Const(Const::None));
                return true;
            }
            let mut place = start;
            for (index, part) in text.split('.').enumerate() {
                let at = match self.is_quiet {
                    true => At::NONE,
                    false => At(place as u32),
                };
                let name = self.intern(part);
                self.ops.push(match index {
                    0 => Op::Name {
                        name,
                        at,
                        hint: NONE,
                    },
                    _ => Op::Attr {
                        name,
                        at,
                        chain: None,
                    },
                });
                place += part.len() + 1;
            }
            return true;
        }
        let Some(tree) = parse(text) else {
            return false;
        };
        let root = tree.root_node();
        let Some(statement) = root.parts().next().filter(|_| !root.has_error()) else {
            return false;
        };
        let Some(inner) = statement.parts().next() else {
            return false;
        };
        if statement.k() != Kind::ExpressionStatement || statement.parts().nth(1).is_some() {
            return false;
        }
        let base = std::mem::replace(&mut self.base, start);
        self.expression(inner);
        self.base = base;
        true
    }

    /// Collapse adjacent identical element programs. Source positions distinguish
    /// name occurrences that need separate links.
    fn element(&mut self, last: &mut usize, write: impl FnOnce(&mut Self)) -> bool {
        let start = self.ops.len();
        write(self);
        let length = self.ops.len() - start;
        if length == *last
            && (1..=64).contains(&length)
            && self.ops[start..] == self.ops[start - length..start]
        {
            self.ops.truncate(start);
            return false;
        }
        *last = length;
        true
    }

    fn display(&mut self, node: Node<'_>, mut kind: DisplayKind) {
        let mut count = 0;
        let mut last = 0;
        for part in node.parts() {
            if kind == DisplayKind::Tuple {
                if matches!(
                    part.k(),
                    Kind::ListSplat | Kind::ParenthesizedListSplat | Kind::ListSplatPattern
                ) {
                    kind = DisplayKind::LongTuple;
                }
                // Preserve positional types only for short tuples.
                if count < 16 {
                    self.expression(part);
                    count += 1;
                    continue;
                }
                kind = DisplayKind::LongTuple;
            }
            count += u32::from(self.element(&mut last, |this| this.expression(part)));
        }
        self.ops.push(Op::Display { kind, count });
    }

    fn dictionary(&mut self, node: Node<'_>) {
        let mut count = 0;
        let mut last = 0;
        for part in node.parts() {
            let is_new = self.element(&mut last, |this| {
                if part.k() == Kind::Pair {
                    this.pair(part);
                } else {
                    // Mapping unpacking contributes both keys and values.
                    this.unknown();
                    match part.parts().next() {
                        Some(other) => this.expression(other),
                        None => this.unknown(),
                    }
                    this.unknown();
                    this.ops.push(Op::Index { count: 1 });
                }
            });
            count += u32::from(is_new);
        }
        self.ops.push(Op::Display {
            kind: DisplayKind::Dict,
            count,
        });
    }

    fn pair(&mut self, node: Node<'_>) {
        for field in ["key", "value"] {
            match node.field(field) {
                Some(part) => self.expression(part),
                None => self.unknown(),
            }
        }
    }

    fn comprehension(&mut self, node: Node<'_>, mut kind: DisplayKind) {
        let mut names = Vec::new();
        let was_comprehended = self.is_comprehended;
        self.ops.push(Op::Split);
        self.ops.push(Op::Then);
        for clause in node.parts() {
            match clause.k() {
                Kind::ForInClause => {
                    let (Some(left), Some(right)) = (clause.field("left"), clause.field("right"))
                    else {
                        continue;
                    };
                    let is_async = clause.has_token("async");
                    if is_async && kind == DisplayKind::Generator {
                        kind = DisplayKind::AsyncGenerator;
                    }
                    self.expression(right);
                    self.is_comprehended = true;
                    self.ops.push(Op::Iterate { is_async });
                    self.assign_hidden(left, &mut names);
                }
                Kind::IfClause => {
                    if let Some(condition) = clause.parts().next() {
                        self.evaluate(condition);
                        self.write_facts(condition, true);
                    }
                }
                _ => {}
            }
        }
        match node.field("body") {
            Some(body) if body.k() == Kind::Pair => self.pair(body),
            Some(body) => self.expression(body),
            None => self.unknown(),
        }
        self.is_comprehended = was_comprehended;
        self.reveal(&names);
        self.ops.push(Op::Branch);
        self.ops.push(Op::Merge {
            falls_through: true,
        });
        self.ops.push(Op::Display { kind, count: 1 });
    }

    /// Comprehension targets shadow outer bindings without leaking into the parent.
    fn assign_hidden(&mut self, target: Node<'_>, names: &mut Vec<u32>) {
        self.deeper(
            |this| this.assign_hidden_inside(target, names),
            |this| this.ops.push(Op::Pop),
        );
    }

    fn assign_hidden_inside(&mut self, target: Node<'_>, names: &mut Vec<u32>) {
        match target.k() {
            Kind::Identifier => {
                let (name, at) = (self.name_of(target), self.at(target));
                let variable = self.add_variable(self.current, name, VariableKind::Private, at);
                let here = &mut self.here().scope;
                here.variables[variable as usize].is_assigned = true;
                let entry = (self.current, variable);
                self.hidden.entry(name).or_default().push(entry);
                names.push(name);
                self.ops.push(Op::Store { variable, at });
            }
            Kind::Attribute | Kind::Subscript => {
                self.ops.push(Op::Pop);
                self.evaluate(target);
            }
            Kind::ListSplatPattern
            | Kind::ListSplat
            | Kind::Parenthesized
            | Kind::ParenthesizedListSplat => match target.parts().next() {
                Some(inner) => self.assign_hidden(inner, names),
                None => self.ops.push(Op::Pop),
            },
            _ => {
                let targets = target.parts().collect::<Vec<_>>();
                let is_star =
                    |node: &Node<'_>| matches!(node.k(), Kind::ListSplatPattern | Kind::ListSplat);
                let star = targets.iter().position(is_star);
                self.ops.push(Op::Unpack {
                    count: targets.len() as u32,
                    star: star.map(|star| star as u32),
                });
                for target in targets {
                    self.assign_hidden(target, names);
                }
            }
        }
    }

    fn conditional(&mut self, node: Node<'_>) {
        let parts = node.parts().collect::<Vec<_>>();
        let [value, condition, other] = parts[..] else {
            for part in parts {
                self.evaluate(part);
            }
            return self.unknown();
        };
        self.plain(condition);
        self.ops.push(Op::Pop);
        self.ops.push(Op::Split);
        self.ops.push(Op::Then);
        self.write_facts(condition, true);
        self.expression(value);
        self.ops.push(Op::Branch);
        self.write_facts(condition, false);
        self.expression(other);
        self.ops.push(Op::Merge {
            falls_through: true,
        });
        self.ops.push(Op::Either);
    }

    fn boolean(&mut self, node: Node<'_>) {
        let is_and = |node: Node<'_>| node.has_token("and");
        let own = is_and(node);
        let mut operands = Vec::new();
        let mut first = node;
        while first.k() == Kind::BooleanOperator
            && is_and(first) == own
            && let Some(left) = first.field("left")
        {
            operands.extend(first.field("right"));
            first = left;
        }
        self.expression(first);
        // Short-circuiting can stop after any operand, including a named assignment.
        let has_walrus = self.has_walrus(node);
        match has_walrus {
            true => self.ops.push(Op::Try),
            false => self.ops.extend([Op::Split, Op::Then]),
        }
        operands.push(first);
        operands.reverse();
        for pair in operands.windows(2) {
            self.write_facts(pair[0], own);
            self.expression(pair[1]);
        }
        match has_walrus {
            true => self.end_try(),
            false => self.ops.extend([
                Op::Branch,
                Op::Merge {
                    falls_through: true,
                },
            ]),
        }
        let count = operands.len() as u32;
        self.ops.push(match own {
            true => Op::And { count },
            false => Op::Or { count },
        });
    }

    /// Emit narrowing facts for the branch where the condition has the given truth value.
    fn facts(&mut self, condition: Node<'_>, holds: bool) {
        let mut facts = Vec::new();
        self.collect_facts(condition, holds, &mut facts);
        self.is_cut |= facts.len() >= MAX_FACTS;
        for fact in facts {
            self.statement(|this| this.write_fact(&fact));
        }
    }

    fn write_facts(&mut self, condition: Node<'_>, holds: bool) {
        let mut facts = Vec::new();
        self.collect_facts(condition, holds, &mut facts);
        self.is_cut |= facts.len() >= MAX_FACTS;
        for fact in facts {
            self.write_fact(&fact);
        }
    }

    fn write_fact(&mut self, fact: &Fact<'_>) {
        let Some(place) = self.make_place(fact.subject) else {
            return;
        };
        if self.is_rest(Some(place)) {
            return self.set_rest(place);
        }
        let was_quiet = std::mem::replace(&mut self.is_quiet, true);
        self.plain(fact.subject);
        self.plain(fact.class);
        let test = fact.test;
        self.ops.push(match place {
            Place::Variable(variable) => Op::Narrow { variable, test },
            Place::Name(name) | Place::Path(name) => Op::NarrowName { name, test },
        });
        self.is_quiet = was_quiet;
    }

    fn collect_facts<'n>(&self, mut condition: Node<'n>, mut holds: bool, out: &mut Vec<Fact<'n>>) {
        while out.len() < MAX_FACTS && self.budget.spend(1) {
            match condition.k() {
                Kind::Parenthesized => match condition.parts().next() {
                    Some(inner) => condition = inner,
                    None => return,
                },
                Kind::NotOperator => match condition.field("argument") {
                    Some(inner) => {
                        condition = inner;
                        holds = !holds;
                    }
                    None => return,
                },
                Kind::BooleanOperator => {
                    if condition.has_token("and") != holds {
                        return;
                    }
                    if let Some(right) = condition.field("right") {
                        _ = self.budget.deeper(|| self.collect_facts(right, holds, out));
                    }
                    match condition.field("left") {
                        Some(left) => condition = left,
                        None => return,
                    }
                }
                Kind::Call => {
                    let function = condition.field("function");
                    let function = function.map_or("", |function| self.text_of(function));
                    let test = match (function, holds) {
                        ("isinstance", true) => Test::Instance,
                        ("isinstance", false) => Test::NotInstance,
                        ("issubclass", true) => Test::Subclass,
                        _ => return,
                    };
                    let Some(arguments) = condition.field("arguments") else {
                        return;
                    };
                    let mut arguments = arguments.parts();
                    if let (Some(subject), Some(class)) = (arguments.next(), arguments.next())
                        && self.is_class_list(class)
                    {
                        let subject = self.without_parentheses(subject);
                        let subject = match subject.k() {
                            Kind::NamedExpression => subject.field("name").unwrap_or(subject),
                            _ => subject,
                        };
                        out.push(Fact {
                            subject,
                            class,
                            test,
                        });
                    }
                    return;
                }
                Kind::ComparisonOperator => {
                    let parts = condition.parts().collect::<Vec<_>>();
                    let [left, right] = &parts[..] else {
                        return;
                    };
                    let tokens = if holds {
                        ["is", "=="]
                    } else {
                        ["is not", "!="]
                    };
                    if !tokens.iter().any(|token| condition.has_token(token)) {
                        return;
                    }
                    // Class identity tests can compare two `type` results.
                    for (one, other) in [(*left, *right), (*right, *left)] {
                        if let Some(subject) = self.with_class(one)
                            && self.is_class_list(other)
                        {
                            out.push(Fact {
                                subject,
                                class: other,
                                test: Test::Instance,
                            });
                        }
                    }
                    return;
                }
                _ => return,
            }
        }
    }

    /// Extract the subject of `type(value)` or `value.__class__`.
    fn with_class<'n>(&self, node: Node<'n>) -> Option<Node<'n>> {
        match node.k() {
            Kind::Call if self.callee(node) == "type" => {
                let mut arguments = node.field("arguments")?.parts();
                arguments.next().filter(|_| arguments.next().is_none())
            }
            Kind::Attribute => {
                let name = node.field("attribute")?;
                let object = node.field("object")?;
                (self.text_of(name) == "__class__").then_some(object)
            }
            _ => None,
        }
    }

    /// Restrict repeated class-test evaluation to bounded expressions that cannot
    /// recursively introduce more conditions.
    fn is_class_list(&self, node: Node<'_>) -> bool {
        let mut waiting = vec![node];
        let mut count = 0;
        while let Some(node) = waiting.pop() {
            count += 1;
            match node.k() {
                _ if count > MAX_TESTED || !self.budget.spend(1) => return false,
                Kind::Identifier | Kind::None => {}
                Kind::Attribute => waiting.extend(node.field("object")),
                Kind::Call => match self.with_class(node) {
                    Some(value) => waiting.push(value),
                    None => return false,
                },
                Kind::Tuple | Kind::Parenthesized | Kind::BinaryOperator => {
                    waiting.extend(node.parts());
                }
                _ => return false,
            }
        }
        true
    }

    fn is_rest(&mut self, place: Option<Place>) -> bool {
        let rest = self.here().rest.map(Place::Variable);
        rest.is_some() && rest == place
    }

    fn set_rest(&mut self, place: Place) {
        if let Place::Variable(variable) = place
            && self.is_rest(Some(place))
        {
            let at = At::NONE;
            self.unknown();
            self.ops.push(Op::Store { variable, at });
        }
    }

    /// Track only body expressions rooted at a name and reached by attribute access.
    fn make_place(&mut self, node: Node<'_>) -> Option<Place> {
        if self.part != Part::Body {
            return None;
        }
        let mut attributes = SmallVec::<[_; 4]>::new();
        let mut first = node;
        while first.k() == Kind::Attribute && self.budget.spend(1) {
            attributes.push(first.field("attribute")?);
            first = first.field("object")?;
        }
        if first.k() != Kind::Identifier {
            return None;
        }
        let mut place = self.place_of(first);
        let mut above: SmallVec<[_; 4]> = smallvec![place];
        let mut names = SmallVec::<[_; 4]>::new();
        for attribute in attributes.into_iter().rev() {
            let attribute = self.name_of(attribute);
            names.push(attribute);
            let known = self.here().chains.get(&(place, attribute)).copied();
            let variable = match known {
                Some(variable) => variable,
                None => {
                    let count = self.here().below.get(&above[0]).map_or(0, Vec::len);
                    let is_rest = count >= MAX_CHAINS || above.len() > MAX_CHAIN;
                    let variable = match self.here().rest.filter(|_| is_rest) {
                        Some(rest) => rest,
                        None => self.add_hidden(),
                    };
                    if is_rest {
                        self.here().rest = Some(variable);
                    }
                    let here = self.here();
                    here.chains.insert((place, attribute), variable);
                    for place in &above {
                        let below = here.below.entry(*place).or_default();
                        if !is_rest || !below.contains(&variable) {
                            below.push(variable);
                        }
                    }
                    if !is_rest {
                        let parts = above.iter().zip(&names).map(|(place, name)| Chain {
                            variable,
                            place: *place,
                            name: *name,
                        });
                        here.scope.chains.extend(parts);
                    }
                    variable
                }
            };
            place = Place::Variable(variable);
            if self.is_rest(Some(place)) {
                break;
            }
            above.push(place);
        }
        Some(place)
    }

    fn finish(mut self) -> Lowered {
        for number in 0..self.scopes.len() {
            for is_header in [true, false] {
                let early_steps = self.scopes[number].early_steps;
                let scope = &mut self.scopes[number].scope;
                let mut ops = std::mem::take(match is_header {
                    true => &mut scope.header,
                    false => &mut scope.body,
                });
                for (op, step) in ops.iter_mut().zip(0..) {
                    let part = match is_header {
                        true if step < early_steps => Part::Early,
                        true => Part::Types,
                        false => Part::Body,
                    };
                    match *op {
                        Op::Name { name, at, hint } => {
                            *op = self.look_up(number as u32, part, name, at, hint);
                        }
                        Op::NarrowName { name, test } => {
                            let found = self.look_up(number as u32, part, name, At::NONE, NONE);
                            let variable = match found {
                                Op::Local { variable, .. } => variable,
                                _ => NONE,
                            };
                            *op = Op::Narrow { variable, test };
                        }
                        Op::Call {
                            first,
                            count,
                            ref mut place,
                        } => {
                            *place = self.followed(number as u32, *place);
                            for argument in first..first + count {
                                let place = self.out.arguments[argument as usize].place;
                                let place = self.followed(number as u32, place);
                                self.out.arguments[argument as usize].place = place;
                            }
                        }
                        _ => {}
                    }
                }
                let scope = &mut self.scopes[number].scope;
                *match is_header {
                    true => &mut scope.header,
                    false => &mut scope.body,
                } = ops;
            }
        }
        self.out.set_names = self.set_names.into_iter().collect();
        self.out.has_open_exports = self.mentions.0 != self.mentions.1;
        self.out.scopes.reserve(self.scopes.len());
        let mut statements = Vec::with_capacity(self.scopes.len());
        for building in self.scopes {
            let mut scope = building.scope;
            scope.early = building.early.into_iter().collect();
            scope.writes = building.writes.into_iter().collect();
            scope.calls = building.calls.into_iter().collect();
            for (variable, bindings) in scope.variables.iter_mut().zip(&building.bindings) {
                // Decoration preserves the definition; a `None` import fallback adds no symbol.
                if bindings.is_defined && !bindings.is_replaced
                    || bindings.is_imported && bindings.is_only_none
                {
                    variable.is_assigned = false;
                }
            }
            self.out.scopes.push(scope);
            statements.push(building.statements);
        }
        Lowered {
            code: self.out,
            statements,
            is_cut: self.is_cut,
        }
    }

    fn share(&mut self, scope: u32, variable: u32) {
        let scope = &mut self.scopes[scope as usize].scope;
        scope.variables[variable as usize].is_shared = true;
    }

    /// Capture the definition-time value through intervening eager scopes.
    /// Except for caught exceptions, deferred functions read later bindings.
    fn note_early(&mut self, start: u32, owner: u32, variable: u32, is_caught: bool) -> bool {
        let building = &self.scopes[owner as usize];
        let is_parameter = (variable as usize) < building.scope.parameters.len();
        let count = building.bindings[variable as usize].count + u32::from(is_parameter);
        // Even a single class binding can be absent, exposing a module binding.
        if count < 2 && building.scope.kind != ScopeKind::Class {
            return false;
        }
        // Headers and class bodies execute immediately; function bodies are deferred.
        let mut inner = vec![start];
        let Building { part, scope, .. } = &self.scopes[start as usize];
        let (mut part, mut parent) = (*part, scope.parent);
        while parent != owner {
            let runs_now = |around: &Building| {
                is_caught || part != Part::Body || around.scope.kind == ScopeKind::Class
            };
            let around = self.scopes.get(parent as usize);
            let Some(around) = around.filter(|around| runs_now(around)) else {
                return false;
            };
            if !self.budget.spend(1) {
                return false;
            }
            inner.push(parent);
            (part, parent) = (around.part, around.scope.parent);
        }
        // Charge capture metadata against the generated instruction budget.
        if !self.add(4 * inner.len()) {
            return false;
        }
        for scope in inner {
            self.scopes[scope as usize].early.insert((owner, variable));
        }
        true
    }

    fn look_up(&mut self, start: u32, part: Part, name: u32, at: At, hint: u32) -> Op {
        let found = |scope: u32, variable: u32| Op::Outer {
            scope,
            variable,
            at,
        };
        let own = &self.scopes[start as usize];
        let is_header = part != Part::Body;
        let is_hidden = own.scope.kind == ScopeKind::Class && hint == NOT_IN_CLASS;
        let sees_types = match part {
            Part::Early => false,
            Part::Types => true,
            Part::Body if is_hidden => true,
            // Body bindings shadow type parameters.
            Part::Body => !(own.named.contains_key(&name) || own.redirected.contains_key(&name)),
        };
        if let Some(variable) = own.type_parameters.get(&name).filter(|_| sees_types) {
            return found(start, *variable);
        }
        let mut scope = own.scope.parent;
        if !is_header {
            match own.redirected.get(&name) {
                _ if is_hidden => {}
                Some(true) => scope = 0,
                Some(false) => {}
                None => {
                    if let Some(variable) = own.named.get(&name).copied() {
                        // Before the class binds a name, the module binding is visible.
                        let module = self.scopes[0].named.get(&name).copied();
                        if let Some(outer) = module.filter(|_| start != 0)
                            && self.scopes[start as usize].scope.kind == ScopeKind::Class
                        {
                            self.note_early(start, 0, outer, false);
                        }
                        return Op::Local { variable, at };
                    }
                }
            }
            if start == 0 {
                return Op::Global { name, at };
            }
        }
        let hinted = match hint {
            NONE | NOT_IN_CLASS | NOT_YET_IN_CLASS => None,
            hint => self.hints.get(hint as usize).map(|hint| hint.owner),
        };
        let mut is_first = is_header;
        // Visibility depends on which part of the parent contains this scope.
        let mut part = self.scopes[start as usize].part;
        while let Some(building) = self.scopes.get(scope as usize)
            && self.budget.spend(1)
        {
            let is_visible = match building.scope.kind {
                _ if part != Part::Body => false,
                ScopeKind::Class => is_first && hint != NOT_IN_CLASS,
                _ => true,
            };
            let named = building.named.get(&name).copied();
            let hinted = hinted.filter(|(owner, _)| *owner == scope);
            let is_caught = hinted.is_some_and(|(_, variable)| named == Some(variable));
            if let Some((_, variable)) = hinted.filter(|_| !is_caught) {
                self.share(scope, variable);
                return found(scope, variable);
            }
            let variable = named.filter(|_| is_visible);
            let is_later = variable.is_some() && hint == NOT_YET_IN_CLASS && is_first;
            // A `global` declaration redirects nested lookups too.
            let is_global = is_visible && building.redirected.get(&name) == Some(&true);
            if scope != 0 && (is_later || is_global) {
                // Class lookups before a local binding fall back to the module.
                (part, scope, is_first) = (Part::Body, 0, false);
                continue;
            }
            if let Some(variable) = variable {
                self.share(scope, variable);
                let is_class = self.scopes[start as usize].scope.kind == ScopeKind::Class;
                if (is_header || is_class || is_caught)
                    && self.note_early(start, scope, variable, is_caught)
                {
                    return Op::Early {
                        scope,
                        variable,
                        at,
                    };
                }
                return found(scope, variable);
            }
            let variable = building.type_parameters.get(&name);
            if let Some(variable) = variable.filter(|_| part != Part::Early) {
                return found(scope, *variable);
            }
            is_first &= part != Part::Body;
            (part, scope) = (building.part, building.scope.parent);
        }
        Op::Global { name, at }
    }
}

/// Type parameter name independent of bounds and variadic markers.
fn innermost_type(mut node: Node<'_>) -> Node<'_> {
    for _ in 0..8 {
        let is_around = matches!(
            node.k(),
            Kind::Type | Kind::ConstrainedType | Kind::SplatType | Kind::ListSplat
        );
        match node.parts().next().filter(|_| is_around) {
            Some(inner) => node = inner,
            None => break,
        }
    }
    node
}

fn innermost_class(mut node: Node<'_>) -> Option<Node<'_>> {
    while node.k() == Kind::CasePattern {
        node = node.parts().next()?;
    }
    (node.k() == Kind::ClassPattern).then_some(node)
}
