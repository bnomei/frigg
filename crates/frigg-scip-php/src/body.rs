//! Resolve PHP references in execution order using flow-sensitive types and lexical scopes.

use std::ops::Range;
use std::rc::Rc;

use frigg_scip::{Budget, Definition, Key, Name, SymbolKind, Target};
use frigg_syntax::{Node, Tree};
use rustc_hash::FxHashMap;

use crate::doc::{Doc, is_doc_comment};
use crate::facts::{Header, Space};
use crate::flow::{Flow, VARIABLE, is_path};
use crate::infer::{Bounds, Infer, Wanted, has_object};
use crate::inherit::{Found, Meaning};
use crate::lower::{ClassInfo, Lowered, is_by_reference, parameter_name, variable};
use crate::names::{
    Context, ImportKind, Imports, builtin_type, is_relative_class, last_part, name_text,
};
use crate::out::Out;
use crate::project::{Answer, ClassEntry, Keys, Origin, Question};
use crate::shared::Shared;
use crate::syntax::{Kind, NodeExt, Span, is_declaration};
use crate::types::{Scope, Ty, class_name};
use crate::view::{Choice, Instance, ProjectView};

#[derive(Default)]
pub(crate) struct Variables {
    numbers: FxHashMap<Box<str>, u32>,
    /// Arrow functions implicitly capture outer variables.
    is_arrow: bool,
}

/// PHP locals temporarily hidden by the targets of one Blade loop.
pub(crate) type Rebindings = Vec<(Box<str>, u32)>;

/// Flow snapshots at `break` and `continue` exits.
#[derive(Default)]
struct Loop {
    ends: Vec<Flow>,
    repeats: Vec<Flow>,
}

#[derive(Default)]
struct Tried {
    assigned: FxHashMap<Rc<str>, Ty>,
    /// Unknown code may also have written untracked variables.
    has_unknown: bool,
}

#[derive(Default)]
pub(crate) struct Frame {
    pub this: Option<Ty>,
    /// Override the lexical class for a rebound closure.
    bound_to: Option<Name>,
    pub bounds: Bounds,
    templates: Vec<(Scope, Name)>,
    /// Additional type parameters exceeded the tracking limit.
    has_more: bool,
    pub variables: Vec<Variables>,
    pub returns: Vec<Ty>,
    pub is_generator: bool,
    loops: Vec<Loop>,
    /// One assignment log per enclosing `try` or loop.
    tries: Vec<Tried>,
    pub shared: Shared,
    /// Writes through by-reference closure captures.
    pub captured: FxHashMap<Box<str>, Ty>,
    /// Function-level `@global` annotations.
    globals: Vec<(Box<str>, Ty)>,
    /// Statement-local `@var` hints.
    pub hints: Vec<(Box<str>, Ty)>,
}

#[derive(Clone)]
pub(crate) struct Inside<'v> {
    pub class: &'v ClassEntry,
    pub info: ClassInfo,
}

#[derive(Clone, Copy, Default)]
struct Local {
    /// Source byte offset of the earliest write.
    first: Option<u32>,
    /// Class inferred at the first write.
    of_type: Option<Key>,
    /// Referenced by code that could not be analyzed.
    is_unclear: bool,
    /// Top-level bindings can originate in an including file or a template caller.
    is_global: bool,
}

pub(crate) struct Body<'v, 'c, 'o> {
    pub infer: Infer<'v, 'c>,
    pub view: ProjectView<'v, 'c>,
    pub source: &'c str,
    pub lowered: &'c Lowered,
    pub imports: Rc<Imports>,
    keys: &'v Keys,
    pub out: Out<'c, 'o>,
    locals: Vec<Local>,
    /// Deferred until the enclosing function's definitions are known.
    uses: Vec<(Span, u32)>,
    pub nesting: usize,
    /// Nonzero during inference passes that must not emit links.
    pub dry: usize,
    /// Loop depth includes loops surrounding the current function.
    loops: usize,
    pub flow: Flow,
    pub frame: Frame,
    pub inside: Option<Inside<'v>>,
}

/// Resolve the file using declaration keys in `lowered` order.
pub(crate) fn resolve_file<'v>(
    view: ProjectView<'v, '_>,
    keys: &'v Keys,
    tree: &Tree,
    source: &str,
    lowered: &Lowered,
    out: Out<'_, '_>,
) {
    let mut body = Body {
        infer: Infer::new(view),
        view,
        source,
        lowered,
        imports: Rc::default(),
        keys,
        out,
        locals: Vec::new(),
        uses: Vec::new(),
        nesting: 0,
        dry: 0,
        loops: 0,
        flow: Flow::default(),
        frame: Frame::default(),
        inside: None,
    };
    for &id in &lowered.view_returns {
        // A getter's name suggests a view but doesn't warrant opening a missing name.
        body.link_views(Some(tree.node(id)), false);
    }
    body.frame.variables.push(Variables::default());
    body.statements(tree.root_node());
    body.link_variables(0);
    body.open_broken(tree.root_node());
}

/// Keywords that can resemble references during error recovery.
const RESERVED: [&str; 70] = [
    "abstract",
    "and",
    "array",
    "as",
    "break",
    "callable",
    "case",
    "catch",
    "clone",
    "const",
    "continue",
    "declare",
    "default",
    "die",
    "do",
    "echo",
    "else",
    "elseif",
    "empty",
    "enddeclare",
    "endfor",
    "endforeach",
    "endif",
    "endswitch",
    "endwhile",
    "eval",
    "exit",
    "extends",
    "false",
    "final",
    "finally",
    "fn",
    "for",
    "foreach",
    "function",
    "global",
    "goto",
    "if",
    "implements",
    "include",
    "include_once",
    "instanceof",
    "insteadof",
    "interface",
    "isset",
    "list",
    "match",
    "namespace",
    "new",
    "null",
    "or",
    "print",
    "private",
    "protected",
    "public",
    "readonly",
    "require",
    "require_once",
    "return",
    "switch",
    "throw",
    "trait",
    "true",
    "try",
    "unset",
    "use",
    "var",
    "while",
    "xor",
    "yield",
];

/// Mark references in unparsed code open, excluding known declaration sites.
pub(crate) fn open_names(
    node: Node<'_>,
    source: &str,
    lowered: &Lowered,
    budget: &Budget,
    out: &mut Out<'_, '_>,
) {
    let mut last = 0;
    let imports = Imports::default();
    let context = Context::new(budget, &imports);
    for part in node.descendants() {
        let name = match part.k() {
            Kind::Comment => {
                let doc = Doc::parse(part.text(source), part.start_byte(), &context);
                for mention in doc.mentions {
                    out.open(mention.last_part(source));
                }
                continue;
            }
            Kind::VariableName => part,
            Kind::Name => match part.parent().filter(|_| part.start_byte() >= last) {
                Some(around) if last_part(around) == part || !is_name_part(around) => part,
                _ => continue,
            },
            _ => continue,
        };
        // The identifier inside `$name` is not a separate reference.
        last = name.end_byte();
        let text = name.text(source).to_ascii_lowercase();
        let is_keyword = matches!(&*text, "$this" | "class" | "self" | "static" | "parent");
        let before = source.get(..name.start_byte()).unwrap_or("").trim_end();
        // Keywords can also be member names.
        let is_reserved =
            RESERVED.contains(&&*text) && !before.ends_with("->") && !before.ends_with("::");
        if !is_keyword && !is_reserved && !lowered.declares(name.place()) {
            out.open(name.place());
        }
    }
}

fn is_of_php(name: &str) -> bool {
    let of_php = ["GLOBALS", "argc", "argv", "http_response_header"];
    let is_super = matches!(
        name,
        "_COOKIE" | "_ENV" | "_FILES" | "_GET" | "_POST" | "_REQUEST" | "_SERVER" | "_SESSION"
    );
    is_super || of_php.contains(&name)
}

fn is_name_part(node: Node<'_>) -> bool {
    matches!(
        node.k(),
        Kind::QualifiedName | Kind::RelativeName | Kind::NamespaceName
    )
}

impl<'v, 'c> Body<'v, 'c, '_> {
    pub(crate) fn is_dry(&self) -> bool {
        self.dry > 0
    }

    pub(crate) fn is_useless(&self) -> bool {
        self.is_dry() && self.view.budget.is_spent()
    }

    /// Treat skipped code as an unknown write and return, not as unreachable code.
    pub(crate) fn skip(&mut self, node: Node<'_>) {
        self.forget_variables();
        self.flow.is_dead = false;
        self.frame.returns.push(Ty::Unknown);
        if self.is_dry() {
            return;
        }
        self.lose_variables(node);
        open_names(
            node,
            self.source,
            self.lowered,
            self.view.budget,
            &mut self.out,
        );
    }

    fn lose_variables(&mut self, node: Node<'_>) {
        let parts = node.descendants();
        for part in parts.filter(|part| part.k() == Kind::VariableName) {
            if let Some(name) = variable(part, self.source).filter(|name| *name != "this") {
                let number = self.number(name, false);
                self.locals[number as usize].is_unclear = true;
            }
        }
    }

    /// Process each outermost error span once to avoid relinking nested errors.
    fn open_broken(&mut self, root: Node<'_>) {
        if !root.has_error() {
            return;
        }
        let mut end = 0;
        for node in root.descendants().skip(1) {
            if node.start_byte() < end || node.k() != Kind::Error {
                continue;
            }
            end = node.end_byte();
            let budget = self.view.budget;
            open_names(node, self.source, self.lowered, budget, &mut self.out);
        }
    }

    /// Invalidate flow for malformed statements. Nested blocks handle their own errors.
    fn leave_broken(&mut self, statement: Node<'_>) {
        let mut is_broken = false;
        let mut waiting = vec![statement];
        while let Some(node) = waiting.pop().filter(|_| self.view.budget.spend(1)) {
            if node.is_error() && !self.is_dry() {
                self.lose_variables(node);
            }
            is_broken |= node.is_error() || node.is_missing();
            let is_block = matches!(
                node.k(),
                Kind::Compound | Kind::ColonBlock | Kind::Statements | Kind::DeclarationList
            );
            if !node.is_error() && !is_block {
                waiting.extend(node.children().filter(|child| child.has_error()));
            }
        }
        if is_broken {
            self.forget_variables();
            self.flow.is_dead = false;
        }
    }

    /// Invalidate possible writes without losing the current `$this` binding.
    pub(crate) fn forget_variables(&mut self) {
        if let Some(tried) = self.frame.tries.last_mut() {
            tried.has_unknown = true;
        }
        for ty in self.frame.captured.values_mut() {
            *ty = Ty::Unknown;
        }
        let this = self.flow.get("this").cloned();
        self.flow.forget_all();
        if let Some(this) = this {
            self.flow.set("this", this, self.view.budget);
        }
        // Retain explicit `@global` types even after an unknown write.
        let globals = self.frame.globals.iter();
        for (name, ty) in globals.take_while(|_| self.view.budget.spend(VARIABLE)) {
            if self.frame.shared.contains(name) {
                self.flow.set(name, ty.clone(), self.view.budget);
            }
        }
    }

    pub(crate) fn link(&mut self, place: Span, key: Key) {
        if !self.is_dry() {
            self.out.refer(place, key);
        }
    }

    pub(crate) fn link_open(&mut self, place: Span) {
        if !self.is_dry() {
            self.out.open(place);
        }
    }

    pub(crate) fn link_outside(&mut self, place: Span) {
        if !self.is_dry() {
            self.out.outside(place);
        }
    }

    pub(crate) fn link_choice(&mut self, place: Span, choice: Choice<(Key, Origin)>) {
        match choice {
            Choice::One((key, Origin::Project)) => self.link(place, key),
            Choice::One(_) | Choice::Nothing => self.link_outside(place),
            Choice::Unclear => self.link_open(place),
        }
    }

    pub(crate) fn link_class(&mut self, place: Span, name: Name) {
        if !self.is_dry() {
            let choice = match self.view.class(name) {
                Choice::One(class) if !class.others.is_empty() => Choice::Unclear,
                choice => choice.map(|class| (class.key, class.origin)),
            };
            self.link_choice(place, choice);
        }
    }

    pub(crate) fn link_function(&mut self, place: Span, name: Name) {
        let choice = match self.view.function(name) {
            Choice::One(function) if function.is_repeated => Choice::Unclear,
            choice => choice.map(|function| (function.key, function.origin)),
        };
        self.link_choice(place, choice);
    }

    pub(crate) fn link_constant(&mut self, place: Span, name: Name) {
        let choice = match self.view.constant(name) {
            Choice::One(constant) if constant.is_repeated => Choice::Unclear,
            choice => choice.map(|constant| (constant.key, constant.origin)),
        };
        self.link_choice(place, choice);
    }

    pub(crate) fn link_member(&mut self, place: Span, found: &Found<'v>) {
        match found.origin {
            Origin::Project => self.link(place, found.member.key),
            _ => self.link_outside(place),
        }
    }

    /// Resolve uses from `start` once all writes in the function are known.
    fn link_variables(&mut self, start: usize) {
        for (place, number) in self.uses.drain(start..) {
            let local = self.locals[number as usize];
            let target = Target::Local(number);
            let is_from_elsewhere =
                local.is_global && local.first.is_none_or(|first| place.start < first);
            if local.is_unclear || is_from_elsewhere {
                // Template inputs need no local declaration.
                match self.out.is_template() && !local.is_unclear {
                    true => self.out.outside(place),
                    false => self.out.open(place),
                }
            } else if local.first == Some(place.start) {
                let text = self
                    .source
                    .get(place.start as usize..place.end as usize)
                    .unwrap_or_default();
                let name = text.strip_prefix('$').unwrap_or(text);
                let definition = Definition {
                    of_type: local.of_type,
                    ..Definition::new(name, SymbolKind::Variable)
                };
                self.out.define(place, target, definition);
            } else if local.first.is_some() {
                self.out.refer(place, target);
            } else {
                self.out.outside(place);
            }
        }
    }

    /// Accept both `$`-prefixed variable nodes and bare names inside strings.
    pub(crate) fn link_variable(&mut self, place: Span, name: &str, is_written: bool) {
        if self.is_dry() || name == "this" {
            return;
        }
        let number = self.number(name, is_written);
        if is_written {
            let first = &mut self.locals[number as usize].first;
            *first = Some(first.map_or(place.start, |first| first.min(place.start)));
        }
        self.uses.push((place, number));
    }

    fn known_number(&self, name: &str) -> Option<u32> {
        for scope in self.frame.variables.iter().rev() {
            let known = scope.numbers.get(name).copied();
            if known.is_some() || !scope.is_arrow {
                return known;
            }
        }
        None
    }

    fn number(&mut self, name: &str, is_written: bool) -> u32 {
        // Arrow functions capture reads by value; writes target their own locals.
        let scope = self.frame.variables.last();
        let own = scope.filter(|scope| is_written && scope.is_arrow);
        let known = match own {
            Some(scope) => scope.numbers.get(name).copied(),
            None => self.known_number(name),
        };
        if let Some(known) = known {
            return known;
        }
        let mut inner = self.frame.variables.iter().skip(1);
        self.locals.push(Local {
            is_global: self.nesting == 0
                && own.is_none()
                && !is_of_php(name)
                && inner.all(|scope| scope.is_arrow),
            ..Local::default()
        });
        let number = self.locals.len() as u32 - 1;
        if let Some(scope) = self.frame.variables.last_mut() {
            scope.numbers.insert(name.into(), number);
        }
        number
    }

    pub(crate) fn is_unclear(&self, name: &str) -> bool {
        let number = self.known_number(name);
        number.is_some_and(|number| self.locals[number as usize].is_unclear)
    }

    pub(crate) fn define_variable(&mut self, place: Span, name: &str, ty: &Ty) {
        self.link_variable(place, name, true);
        if let Some((last, number)) = self.uses.last().copied().filter(|_| !self.is_dry())
            && last == place
            && self.locals[number as usize].first == Some(place.start)
        {
            self.locals[number as usize].of_type = self.view.class_of(ty);
        }
    }

    pub(crate) fn has_variable(&self, name: &str) -> bool {
        let scopes = &self.frame.variables;
        scopes
            .last()
            .is_some_and(|scope| scope.numbers.contains_key(name))
    }

    pub(crate) fn is_written(&self, name: &str) -> bool {
        let scope = self.frame.variables.last();
        let number = scope.and_then(|scope| scope.numbers.get(name));
        number.is_some_and(|number| self.locals[*number as usize].first.is_some())
    }

    /// Give a repeated Blade target its own definition. A first write still introduces
    /// the ordinary PHP local, which remains visible after the loop.
    pub(crate) fn rebind(&mut self, name: &str, previous: &mut Rebindings) {
        if self.is_written(name)
            && !self.is_unclear(name)
            && let Some(scope) = self.frame.variables.last_mut()
            && let Some(old) = scope.numbers.remove_entry(name)
        {
            previous.push(old);
        }
    }

    pub(crate) fn context(&self) -> Context<'_> {
        let mut context = Context::new(self.view.budget, &self.imports);
        if let Some(inside) = &self.inside {
            context.class = Some(inside.info.around);
            context.templates.clone_from(&inside.info.templates);
            context.aliases.clone_from(&inside.info.aliases);
            context.has_more = inside.info.has_more;
        }
        context.templates.extend(&self.frame.templates);
        context.has_more |= self.frame.has_more;
        context
    }

    pub(crate) fn from(&self) -> Option<Name> {
        let around = self.inside.as_ref().map(|inside| inside.info.around.name);
        self.frame.bound_to.or(around)
    }

    fn own_instance(inside: &Inside<'v>) -> Instance<'v> {
        let templates = inside.class.header.templates.iter();
        Instance {
            class: inside.class,
            meaning: Meaning {
                own: inside.info.around.name,
                bindings: templates
                    .map(|template| (template.name, Ty::Parameter((Scope::Class, template.name))))
                    .collect(),
            },
        }
    }

    pub(crate) fn own_type(&self) -> Option<Ty> {
        let inside = self.inside.as_ref()?;
        let bindings = Self::own_instance(inside).meaning.bindings.into_iter();
        let arguments = bindings.map(|(_, ty)| ty).collect();
        Some(Ty::Class((inside.info.around.name, arguments)))
    }

    fn read_comment(&mut self, at: Range<usize>, scope: Scope) -> Doc<'c> {
        let source = self.source;
        let comment = source.get(at.clone()).unwrap_or("");
        if !Doc::is_doc(comment) {
            return Doc::default();
        }
        let mut context = self.context();
        Doc::declare_templates(comment, scope, &mut context);
        let doc = Doc::parse(comment, at.start, &context);
        self.frame.has_more = context.has_more;
        if !self.is_dry() {
            for mention in &doc.mentions {
                let place = mention.last_part(source);
                match mention.class {
                    Some(class) => self.link_class(place, class),
                    None => self.link_open(place),
                }
            }
        }
        doc
    }

    pub(crate) fn statements(&mut self, node: Node<'_>) {
        let mut comment = None;
        for child in node.children() {
            if child.k() == Kind::Comment {
                if is_doc_comment(child.text(self.source)) {
                    comment = Some(child.byte_range());
                }
                continue;
            }
            if !child.is_named() {
                continue;
            }
            self.enter_imports(child);
            if node.k() == Kind::Error && !is_statement(child.k()) {
                self.skip(child);
                continue;
            }
            if let Some(comment) = comment.take()
                && !is_declaration(child.k())
            {
                let doc = self.read_comment(comment, Scope::Function);
                for (name, ty) in &doc.variables {
                    if !name.is_empty() && *name != "this" {
                        self.frame.shared.declare(name, ty);
                        self.put(name, ty.clone());
                    } else if *name == "this" {
                        let ty = self.with_own_types(ty);
                        self.flow.set("this", ty, self.view.budget);
                    }
                }
                let hints = doc.variables.into_iter().chain(doc.globals);
                let hints = hints.map(|(name, ty)| (name.into(), self.with_own_types(&ty)));
                self.frame.hints = hints.collect();
            }
            self.statement(child);
            self.frame.hints.clear();
        }
    }

    pub(crate) fn with_own_types(&self, ty: &Ty) -> Ty {
        let own = self.own_type();
        let this = self.frame.this.clone().or_else(|| own.clone());
        ty.map(&mut |part| match part {
            Ty::Static(parts) => {
                let parts = parts.iter().map(|part| self.with_own_types(part)).collect();
                Some(
                    this.as_ref()
                        .map_or(Ty::Unknown, |this| self.infer.as_static(this, parts)),
                )
            }
            Ty::Own => Some(own.clone().unwrap_or(Ty::Unknown)),
            Ty::Parent => Some(Ty::Unknown),
            _ => None,
        })
        .limited()
    }

    pub(crate) fn join(&mut self, other: Flow) {
        let own = std::mem::take(&mut self.flow);
        self.flow = own.join(other, self.view.budget);
    }

    fn statement(&mut self, node: Node<'_>) {
        if self.is_useless() {
            return;
        }
        if self
            .view
            .budget
            .deeper(|| self.statement_inside(node))
            .is_none()
        {
            self.skip(node);
        } else if node.has_error() {
            self.leave_broken(node);
        }
    }

    fn statement_inside(&mut self, node: Node<'_>) {
        match node.k() {
            Kind::NamespaceDefinition => {
                if let Some(body) = node.field("body") {
                    self.statements(body);
                }
            }
            Kind::NamespaceUse => self.imports(node),
            kind if is_declaration(kind) => self.declaration(node),
            Kind::ConstDeclaration => {
                for element in node
                    .children()
                    .filter(|child| child.k() == Kind::ConstElement)
                {
                    for value in element.parts().into_iter().skip(1) {
                        self.expr(value);
                    }
                }
            }
            Kind::Compound | Kind::ColonBlock | Kind::Statements => self.statements(node),
            Kind::ExpressionStatement | Kind::Sequence => {
                for part in node.parts() {
                    self.expr(part);
                }
            }
            Kind::If => self.if_statement(node),
            Kind::While => {
                let condition = node.field("condition");
                let body = node.field("body");
                self.repeat(&mut |this| {
                    let otherwise = this.enter_condition(condition);
                    this.leave_loop(otherwise);
                    this.block(body);
                });
            }
            Kind::Do => {
                let condition = node.field("condition");
                let body = node.field("body");
                self.repeat(&mut |this| {
                    this.block(body);
                    this.continue_here();
                    let otherwise = this.enter_condition(condition);
                    this.leave_loop(otherwise);
                });
            }
            Kind::For => {
                if let Some(start) = node.field("initialize") {
                    self.statement(start);
                }
                let condition = node.field("condition");
                let update = node.field("update");
                let bodies = node.children_by_field_name("body").collect::<Vec<_>>();
                self.repeat(&mut |this| {
                    let otherwise = this.enter_condition(condition);
                    this.leave_loop(otherwise);
                    bodies.iter().for_each(|body| this.block(Some(*body)));
                    this.continue_here();
                    if let Some(update) = update {
                        this.statement(update);
                    }
                });
            }
            Kind::Foreach => self.foreach(node),
            // `declare(ticks=1) { ... }`
            Kind::Declare => self.statements(node),
            Kind::DeclareDirective => {}
            Kind::Switch => self.switch(node),
            Kind::Try => self.try_statement(node),
            Kind::Return => {
                let value = node.parts().into_iter().next();
                let ty = value.map_or(Ty::Scalar, |value| self.expr(value));
                self.frame.returns.push(ty);
                self.flow.is_dead = true;
            }
            Kind::Break | Kind::Continue => {
                let level = node.parts().into_iter().next();
                let level = level.and_then(|level| level.text(self.source).parse::<usize>().ok());
                let flow = self.flow.clone();
                let depth = self.frame.loops.len();
                if let Some(at) = depth.checked_sub(level.unwrap_or(1).max(1)) {
                    match node.k() {
                        Kind::Break => self.frame.loops[at].ends.push(flow),
                        _ => self.frame.loops[at].repeats.push(flow),
                    }
                }
                self.flow.is_dead = true;
            }
            Kind::Exit => {
                node.parts().into_iter().for_each(|part| {
                    self.expr(part);
                });
                self.flow.is_dead = true;
            }
            Kind::Unset => {
                for part in node.parts() {
                    self.expr(part);
                    if let Some(name) = variable(part, self.source) {
                        self.put(name, Ty::Unknown);
                    }
                }
            }
            Kind::Global => {
                for part in node.parts() {
                    let work = self.frame.globals.len();
                    if let Some(name) =
                        variable(part, self.source).filter(|_| self.view.budget.spend(work))
                    {
                        let is_same = |(known, _): &&(Box<str>, Ty)| **known == *name;
                        if let Some(hint) = self.frame.hints.iter().find(is_same) {
                            self.frame.globals.insert(0, hint.clone());
                        }
                        let declared = self.frame.globals.iter().find(is_same);
                        let ty = declared.map_or(Ty::Unknown, |(_, ty)| ty.clone());
                        self.define_variable(part.place(), name, &ty);
                        self.share(name, &ty);
                        self.put(name, ty);
                    }
                }
            }
            Kind::FunctionStatic => {
                for part in node.parts() {
                    if let Some(value) = part.field("value") {
                        self.expr(value);
                    }
                    if let Some(node) = part.field("name")
                        && let Some(name) = variable(node, self.source)
                    {
                        // Static locals retain writes across calls.
                        let ty = self.write(node, name, Ty::Unknown);
                        self.share(name, &ty);
                    }
                }
            }
            Kind::NamedLabel => self.forget_variables(),
            Kind::Goto | Kind::Comment | Kind::Error => {}
            _ => {
                self.expr(node);
            }
        }
    }

    fn enter_imports(&mut self, node: Node<'_>) {
        if let Some(imports) = self.lowered.imports_at(node)
            && !Rc::ptr_eq(imports, &self.imports)
        {
            self.imports = imports.clone();
        }
    }

    pub(crate) fn block(&mut self, body: Option<Node<'_>>) {
        let Some(body) = body else { return };
        match body.k() {
            Kind::Compound | Kind::ColonBlock => self.statements(body),
            _ => self.statement(body),
        }
    }

    fn imports(&mut self, node: Node<'_>) {
        if self.is_dry() {
            return;
        }
        let mut found = Vec::new();
        Imports::default().add(node, self.source, |import| found.push(import));
        for import in found {
            let places = [Some(import.place), import.alias].into_iter().flatten();
            for place in places {
                match (import.full, import.kind) {
                    (None, _) => self.link_open(place),
                    (Some(full), ImportKind::Class) => self.link_class(place, full),
                    (Some(full), ImportKind::Function) => self.link_function(place, full),
                    (Some(full), ImportKind::Constant) => self.link_constant(place, full),
                }
            }
        }
    }

    /// Keep the true branch in the current flow and return the false branch.
    fn enter_condition(&mut self, condition: Option<Node<'_>>) -> Flow {
        let Some(condition) = condition else {
            // `for (;;)` ends only with `break`.
            return Flow::dead();
        };
        let (holds, otherwise) = self.condition(condition);
        self.flow = holds;
        otherwise
    }

    fn leave_loop(&mut self, flow: Flow) {
        if let Some(around) = self.frame.loops.last_mut() {
            around.ends.push(flow);
        }
    }

    fn continue_here(&mut self) {
        let repeats = match self.frame.loops.last_mut() {
            Some(around) => std::mem::take(&mut around.repeats),
            None => return,
        };
        for flow in repeats {
            self.join(flow);
        }
    }

    /// Infer loop-carried types before emitting links for the body.
    fn repeat(&mut self, round: &mut dyn FnMut(&mut Self)) {
        let mut run = |this: &mut Self, start: Flow| {
            this.frame.loops.push(Loop::default());
            this.loops += 1;
            this.flow = start;
            round(this);
            this.loops -= 1;
            this.continue_here();
            this.frame.loops.pop().unwrap_or_default().ends
        };
        let mut learn = |this: &mut Self, start: Flow| {
            this.dry += 1;
            let returns = this.frame.returns.len();
            run(this, start);
            this.frame.returns.truncate(returns);
            this.dry -= 1;
            std::mem::take(&mut this.flow)
        };
        let mut head = self.flow.clone();
        // Nested learning passes multiply the cost at each level.
        let is_deep = self.dry.max(self.loops) >= 3 || head.is_dead;
        let mut is_settled = false;
        for _ in 0..if is_deep { 0 } else { 3 } {
            let changes = self.frame.shared.changes;
            let end = learn(self, head.clone());
            let joined = head.clone().join(end, self.view.budget);
            is_settled = !joined.has_changed(&head) && changes == self.frame.shared.changes;
            head = joined;
            if is_settled {
                break;
            }
        }
        if !is_settled {
            // Without convergence, widen every loop assignment to unknown.
            self.frame.tries.push(Tried::default());
            learn(self, head.clone());
            let tried = self.leave_tried();
            self.flow = head;
            if tried.has_unknown {
                self.forget_variables();
            }
            for name in tried.assigned.keys() {
                self.flow.set(name, Ty::Unknown, self.view.budget);
            }
            if is_deep && self.is_dry() {
                return;
            }
            head = std::mem::take(&mut self.flow);
        }
        let ends = run(self, head);
        self.flow.is_dead = true;
        for end in ends {
            self.join(end);
        }
    }

    fn leave_tried(&mut self) -> Tried {
        let mut tried = self.frame.tries.pop().unwrap_or_default();
        // Charge for propagation to enclosing scopes and the caller's second pass.
        if !self.view.budget.spend(tried.assigned.len() * VARIABLE * 8) {
            tried = Tried {
                has_unknown: true,
                ..Tried::default()
            };
        }
        if let Some(around) = self.frame.tries.last_mut() {
            around.has_unknown |= tried.has_unknown;
            for (name, ty) in &tried.assigned {
                let known = around.assigned.entry(name.clone()).or_insert(Ty::Never);
                *known = std::mem::replace(known, Ty::Never).or(ty.clone());
            }
        }
        tried
    }

    fn foreach(&mut self, node: Node<'_>) {
        let parts = node.parts();
        let body = node.field("body");
        let mut parts = parts.into_iter().filter(|part| Some(*part) != body);
        let (Some(subject), Some(target)) = (parts.next(), parts.next()) else {
            return;
        };
        let ty = self.expr(subject);
        self.refer_parts(target, subject);
        let (key, value) = self.infer.iterated(&ty);
        let (key, value) = (self.settled(&key), self.settled(&value));
        let hints = std::mem::take(&mut self.frame.hints);
        // The `foreach (` prefix is synthetic for @foreach and @forelse, but
        // maps back to the template for an ordinary foreach inside @php.
        let prefix = node.start_byte()..subject.start_byte();
        let blade = self.out.map.is_some_and(|map| map.place(&prefix).is_none());
        self.repeat(&mut |this| {
            let before = this.flow.clone();
            this.leave_loop(before);
            this.frame.hints.clone_from(&hints);
            let mut previous = (blade && !this.is_dry()).then(Vec::new);
            let mut assign = |node, ty| this.assign_place(node, ty, false, previous.as_mut());
            match target.k() {
                Kind::Pair => {
                    let pair = target.parts();
                    if let [key_node, value_node] = pair[..] {
                        assign(key_node, key.clone());
                        assign(value_node, value.clone());
                    }
                }
                _ => assign(target, value.clone()),
            }
            this.frame.hints.clear();
            this.block(body);
            // Restore navigation identities, not PHP values or other writes in the body.
            if let Some(previous) = previous
                && let Some(scope) = this.frame.variables.last_mut()
            {
                scope.numbers.extend(previous.into_iter().rev());
            }
        });
    }

    fn if_statement(&mut self, node: Node<'_>) {
        let condition = node.field("condition");
        let mut otherwise = self.enter_condition(condition);
        for body in node.children_by_field_name("body") {
            self.block(Some(body));
        }
        let mut done = vec![std::mem::replace(&mut self.flow, otherwise)];
        for clause in node.children() {
            match clause.k() {
                Kind::ElseIf => {
                    otherwise = self.enter_condition(clause.field("condition"));
                    self.block(clause.field("body"));
                    done.push(std::mem::replace(&mut self.flow, otherwise));
                }
                Kind::Else => self.block(clause.field("body")),
                _ => {}
            }
        }
        for flow in done {
            self.join(flow);
        }
    }

    fn switch(&mut self, node: Node<'_>) {
        if let Some(subject) = node.field("condition") {
            self.expr(subject);
        }
        let before = self.flow.clone();
        self.flow.is_dead = true;
        self.frame.loops.push(Loop::default());
        let mut has_default = false;
        for case in node
            .field("body")
            .into_iter()
            .flat_map(|body| body.children())
        {
            if !matches!(case.k(), Kind::Case | Kind::Default) {
                continue;
            }
            self.join(before.clone());
            has_default |= case.k() == Kind::Default;
            let value = case.field("value");
            if let Some(value) = value {
                self.expr(value);
            }
            for child in case.children() {
                if child.is_named() && Some(child) != value && !child.is_extra() {
                    self.statement(child);
                }
            }
        }
        if !has_default {
            self.join(before);
        }
        let around = self.frame.loops.pop().unwrap_or_default();
        for flow in around.ends.into_iter().chain(around.repeats) {
            self.join(flow);
        }
    }

    fn try_statement(&mut self, node: Node<'_>) {
        let before = self.flow.clone();
        let loops = self.frame.loops.iter();
        let left = loops.map(|around| (around.ends.len(), around.repeats.len()));
        let left = left.collect::<Vec<_>>();
        self.frame.tries.push(Tried::default());
        self.block(node.field("body"));
        let tried = self.leave_tried();
        let mut done = std::mem::replace(&mut self.flow, before);
        if tried.has_unknown {
            self.forget_variables();
        }
        // Exceptions can expose any intermediate assignment to a catch block.
        let mut failed = std::mem::take(&mut self.flow);
        for (name, ty) in tried.assigned {
            let ty = match failed.get(&name).cloned() {
                Some(known) => known.or(ty),
                None if tried.has_unknown || is_path(&name) => Ty::Unknown,
                None => ty,
            };
            failed.set(&name, ty, self.view.budget);
        }
        for clause in node.children().filter(|child| child.k() == Kind::Catch) {
            self.flow = failed.clone();
            let mut ty = Ty::Unknown;
            if let Some(types) = clause.field("type") {
                ty = self.type_node(types);
            }
            if let Some(name) = clause.field("name") {
                self.assign(name, ty);
            }
            self.block(clause.field("body"));
            done = done.join(std::mem::take(&mut self.flow), self.view.budget);
        }
        self.flow = done;
        if let Some(finally) = node.part(Kind::Finally) {
            let is_dead = self.flow.is_dead;
            self.join(failed);
            self.frame.tries.push(Tried::default());
            self.block(finally.field("body"));
            self.flow.is_dead |= is_dead;
            let tried = self.leave_tried();
            self.finish_leaving(&left, &tried);
        }
    }

    /// Apply `finally` to exits recorded since entering `try`. `left` holds prior exit counts.
    fn finish_leaving(&mut self, left: &[(usize, usize)], tried: &Tried) {
        let budget = self.view.budget;
        for (around, (ends, repeats)) in self.frame.loops.iter_mut().zip(left) {
            let ends = around.ends.iter_mut().skip(*ends);
            for flow in ends.chain(around.repeats.iter_mut().skip(*repeats)) {
                if tried.has_unknown || !budget.spend(tried.assigned.len() * VARIABLE) {
                    flow.forget_all();
                }
                for (name, ty) in &tried.assigned {
                    let known = flow.get(name).cloned();
                    flow.set(name, known.unwrap_or(Ty::Unknown).or(ty.clone()), budget);
                }
            }
        }
    }

    fn note_assignment(&mut self, name: &str, ty: &Ty) {
        if let Some(tried) = self.frame.tries.last_mut() {
            match tried.assigned.get_mut(name) {
                Some(known) => *known = std::mem::replace(known, Ty::Never).or(ty.clone()),
                None => {
                    tried.assigned.insert(name.into(), ty.clone());
                }
            }
        }
    }

    pub(crate) fn notice(&mut self, name: &str, ty: Ty) {
        self.note_assignment(name, &ty);
        self.flow.set(name, ty, self.view.budget);
    }

    pub(crate) fn type_node(&mut self, node: Node<'_>) -> Ty {
        if !self.is_dry() {
            let names = node.descendants().filter(|part| {
                let around = part.parent().map(NodeExt::k);
                match part.k() {
                    Kind::QualifiedName | Kind::RelativeName => true,
                    Kind::Name => !matches!(
                        around,
                        Some(Kind::QualifiedName | Kind::RelativeName | Kind::NamespaceName)
                    ),
                    _ => false,
                }
            });
            for name in names {
                let text = name_text(name, self.source);
                if is_relative_class(&text) || builtin_type(&text.to_ascii_lowercase()).is_some() {
                    continue;
                }
                let place = last_part(name).place();
                match self.imports.class(&text) {
                    Some(class) => self.link_class(place, class),
                    None => self.link_open(place),
                }
            }
        }
        let ty = self.context().native_type(node, self.source);
        self.with_own_types(&ty)
    }

    /// Discard call-dependent types that cannot be resolved in this frame.
    pub(crate) fn settled(&self, ty: &Ty) -> Ty {
        let bounds = &self.frame.bounds;
        ty.map(&mut |part| match part {
            Ty::Parameter((scope, name)) => {
                let key = (*scope, *name);
                let is_known = bounds.iter().any(|(known, _)| *known == key);
                Some(if is_known { part.clone() } else { Ty::Unknown })
            }
            Ty::Static(parts) => {
                let parts = parts.iter().map(|part| self.settled(part)).collect();
                let this = self.frame.this.as_ref();
                Some(this.map_or(Ty::Unknown, |this| self.infer.as_static(this, parts)))
            }
            Ty::Conditional(conditional) => Some(
                self.settled(&conditional.yes)
                    .or(self.settled(&conditional.no)),
            ),
            _ => None,
        })
        .limited()
    }

    pub(crate) fn declaration(&mut self, node: Node<'_>) {
        if self.is_dry() {
            return;
        }
        let flow = std::mem::take(&mut self.flow);
        let frame = std::mem::take(&mut self.frame);
        let start = self.uses.len();
        self.nesting += 1;
        match node.k() {
            Kind::FunctionDefinition => {
                let inside = self.inside.take();
                self.function(node);
                self.inside = inside;
            }
            _ => self.class(node),
        }
        self.nesting -= 1;
        if self.nesting == 0 {
            self.link_variables(start);
        }
        self.frame = frame;
        self.flow = flow;
    }

    pub(crate) fn attributes(&mut self, node: Node<'_>) {
        let lists = node
            .children()
            .filter(|child| child.k() == Kind::AttributeList);
        let groups = lists.flat_map(|list| list.children());
        for attribute in groups.flat_map(|group| group.children()) {
            if attribute.k() == Kind::Attribute {
                let class = attribute.parts().into_iter().next();
                self.new_object(class, attribute.field("parameters"));
            }
        }
    }

    fn function(&mut self, node: Node<'_>) {
        let number = self.lowered.functions.get(&node.id());
        if let Some(name) = node.field("name").filter(|_| number.is_none()) {
            // Lowering can omit a declaration on name length or budget limits.
            self.link_open(name.place());
        }
        let function = number.and_then(|number| self.lowered.code.functions.get(*number as usize));
        let types = function.map(|function| self.infer.parameters(&function.signature.parameters));
        self.function_body(node, types.unwrap_or_default(), Vec::new());
    }

    fn function_body(&mut self, node: Node<'_>, types: Vec<Ty>, bounds: Bounds) {
        self.attributes(node);
        self.frame.bounds = bounds;
        self.frame.variables = vec![Variables::default()];
        let mut globals = Vec::new();
        if let Some(comment) = self.lowered.docs.get(&node.id()).cloned() {
            let doc = self.read_comment(comment, Scope::Function);
            for template in doc.templates {
                self.frame.templates.push((Scope::Function, template.name));
                let key = (Scope::Function, template.name);
                self.frame.bounds.push((key, template.bound));
            }
            globals = doc.globals;
        }
        self.parameters(node, types);
        for (name, ty) in globals {
            let ty = self.with_own_types(&ty);
            self.frame.globals.push((name.into(), ty));
        }
        if let Some(result) = node.field("return_type") {
            self.type_node(result);
        }
        self.block(node.field("body"));
    }

    pub(crate) fn parameters(&mut self, node: Node<'_>, types: Vec<Ty>) {
        let mut types = types.into_iter();
        let mut comment = None;
        for node in node
            .field("parameters")
            .into_iter()
            .flat_map(|all| all.children())
        {
            match node.k() {
                Kind::Comment => comment = Some(node.byte_range()),
                Kind::SimpleParameter | Kind::VariadicParameter | Kind::PropertyPromotion => {
                    self.attributes(node);
                    if let Some(comment) = comment.take() {
                        self.read_comment(comment, Scope::Function);
                    }
                    let mut native = Ty::Unknown;
                    if let Some(ty) = node.field("type") {
                        native = self.type_node(ty);
                    }
                    if let Some(value) = node.field("default_value") {
                        self.expr(value);
                    }
                    let Some(name_node) = parameter_name(node) else {
                        continue;
                    };
                    let Some(name) = variable(name_node, self.source) else {
                        continue;
                    };
                    let mut ty = self.with_own_types(&types.next().unwrap_or(native));
                    if node.k() == Kind::VariadicParameter {
                        ty = Ty::array(Ty::Unknown, ty);
                    }
                    if node.k() == Kind::PropertyPromotion
                        && let Some(hooks) = node.part(Kind::PropertyHookList)
                    {
                        // Property hooks can themselves contain parameters with hooks.
                        let walked = self.view.budget.deeper(|| self.hooks(hooks, &ty));
                        if walked.is_none() {
                            self.skip(hooks);
                        }
                    }
                    self.define_variable(name_node.place(), name, &ty);
                    if is_by_reference(node) {
                        self.share(name, &ty);
                    }
                    self.flow.set(name, ty, self.view.budget);
                }
                _ => {}
            }
        }
    }

    pub(crate) fn class(&mut self, node: Node<'_>) {
        if self.is_dry() {
            return;
        }
        let number = self.lowered.classes.get(&node.id());
        let class = number.and_then(|number| {
            let number = *number as usize;
            let (key, _) = self.keys.classes.get(number)?;
            Some((self.lowered.infos.get(number)?, self.view.class_at(*key)?))
        });
        let Some((info, class)) = class else {
            return self.skip(node);
        };
        self.attributes(node);
        for clause in [
            node.part(Kind::BaseClause),
            node.part(Kind::InterfaceClause),
        ] {
            for name in clause.into_iter().flat_map(NodeExt::parts) {
                self.type_node(name);
            }
        }
        let around = self.inside.replace(Inside {
            class,
            info: info.clone(),
        });
        if let Some(comment) = self.lowered.docs.get(&node.id()).cloned() {
            self.read_comment(comment, Scope::Class);
        }
        let body = node
            .field("body")
            .or_else(|| node.part(Kind::DeclarationList));
        for member in body.into_iter().flat_map(|body| body.children()) {
            if !self.view.budget.spend(1) {
                self.skip(member);
                continue;
            }
            self.flow = Flow::default();
            self.frame = Frame {
                this: self.own_type(),
                variables: vec![Variables::default()],
                ..Frame::default()
            };
            let start = self.uses.len();
            self.member(member);
            if self.nesting == 1 {
                self.link_variables(start);
            }
        }
        self.inside = around;
    }

    fn class_bounds(class: &Header) -> Bounds {
        let templates = class.templates.iter();
        templates
            .map(|template| ((Scope::Class, template.name), template.bound.clone()))
            .collect()
    }

    fn member(&mut self, node: Node<'_>) {
        let Some(inside) = self.inside.clone() else {
            return;
        };
        let templates = inside.class.header.templates.iter();
        let bounds = templates.filter_map(|template| template.bound.as_ref());
        if !self.view.budget.spend(bounds.map(Ty::work).sum()) {
            return self.skip(node);
        }
        self.frame.bounds = Self::class_bounds(&inside.class.header);
        match node.k() {
            Kind::MethodDeclaration => self.method(node, &inside),
            Kind::PropertyDeclaration => {
                self.attributes(node);
                if let Some(comment) = self.lowered.docs.get(&node.id()).cloned() {
                    self.read_comment(comment, Scope::Function);
                }
                let mut ty = Ty::Unknown;
                if let Some(native) = node.field("type") {
                    ty = self.type_node(native);
                }
                for element in node
                    .children()
                    .filter(|child| child.k() == Kind::PropertyElement)
                {
                    if let Some(value) = element.field("default_value") {
                        self.expr(value);
                        // Filament renders the view named by a component's `$view` default.
                        if element.field("name").and_then(|n| variable(n, self.source))
                            == Some("view")
                            && matches!(
                                self.view.ask(Question::ExtendsFilament(inside.class.key)),
                                Some(Answer::Yes)
                            )
                        {
                            self.link_views(Some(value), true);
                        }
                    }
                    if let Some(hooks) = element.part(Kind::PropertyHookList) {
                        self.hooks(hooks, &ty);
                    }
                }
                if let Some(hooks) = node.part(Kind::PropertyHookList) {
                    self.hooks(hooks, &ty);
                }
            }
            Kind::ConstDeclaration => {
                self.attributes(node);
                if let Some(comment) = self.lowered.docs.get(&node.id()).cloned() {
                    self.read_comment(comment, Scope::Function);
                }
                if let Some(native) = node.field("type") {
                    self.type_node(native);
                }
                for element in node
                    .children()
                    .filter(|child| child.k() == Kind::ConstElement)
                {
                    for value in element.parts().into_iter().skip(1) {
                        self.expr(value);
                    }
                }
            }
            Kind::EnumCase => {
                self.attributes(node);
                if let Some(value) = node.field("value") {
                    self.expr(value);
                }
            }
            Kind::UseDeclaration => {
                if let Some(comment) = self.lowered.docs.get(&node.id()).cloned() {
                    self.read_comment(comment, Scope::Function);
                }
                self.trait_use(node);
            }
            _ => {}
        }
    }

    fn method(&mut self, node: Node<'_>, inside: &Inside<'v>) {
        let Some(name) = node.field("name") else {
            return;
        };
        let own = Self::own_instance(inside);
        let name = class_name(name.text(self.source));
        let member = self.view.own_member(&own, Space::Method, name);
        let types = member.map(|found| {
            let mut types = self.infer.method_parameters(&found);
            if let Some(first) = types.first_mut()
                && let Some(query) = self.infer.scoped_query(&found, first)
            {
                *first = query;
            }
            types
        });
        if node.part(Kind::StaticModifier).is_some() {
            // `static` remains class-relative.
            self.flow.set("this", Ty::Unknown, self.view.budget);
        }
        let bounds = std::mem::take(&mut self.frame.bounds);
        self.function_body(node, types.unwrap_or_default(), bounds);
    }

    fn hooks(&mut self, node: Node<'_>, ty: &Ty) {
        for hook in node
            .children()
            .filter(|child| child.k() == Kind::PropertyHook)
        {
            let flow = std::mem::take(&mut self.flow);
            self.frame.variables.push(Variables::default());
            self.attributes(hook);
            match hook.field("parameters") {
                Some(_) => self.parameters(hook, Vec::new()),
                None => self.flow.set("value", ty.clone(), self.view.budget),
            }
            if let Some(body) = hook.field("body") {
                match body.k() {
                    Kind::Compound => self.statements(body),
                    _ => {
                        self.expr(body);
                    }
                }
            }
            self.frame.variables.pop();
            self.flow = flow;
        }
    }

    fn trait_use(&mut self, node: Node<'_>) {
        let source = self.source;
        let mut used = Vec::new();
        for part in node.parts() {
            if part.k() != Kind::UseList {
                used.push(self.type_node(part));
                continue;
            }
            for rule in part.parts() {
                let is_instead = rule.k() == Kind::UseInsteadOf;
                if !is_instead && rule.k() != Kind::UseAs {
                    continue;
                }
                for (number, part) in rule.parts().into_iter().enumerate() {
                    let (of, method) = match part.k() {
                        Kind::ClassConstant => match part.parts()[..] {
                            [class, method] => (vec![self.type_node(class)], method),
                            _ => continue,
                        },
                        Kind::Name if number == 0 => (used.clone(), part),
                        _ if is_instead => {
                            self.type_node(part);
                            continue;
                        }
                        // A trait alias has no separate method body to define.
                        _ => continue,
                    };
                    let wanted = Wanted::new(Space::Method, method.text(source), None);
                    let targets = self.infer.members(&Ty::union(of), wanted, &Vec::new());
                    let same = |(found, _): &(Found<'v>, Ty)| {
                        found.member.key == targets.found[0].0.member.key
                    };
                    match targets.found.first() {
                        Some((found, _)) if targets.found.iter().all(same) => {
                            self.link_member(method.place(), found);
                        }
                        _ => self.link_open(method.place()),
                    }
                }
            }
        }
    }

    /// `expected` supplies callback parameter types inferred at the call site.
    pub(crate) fn closure(&mut self, node: Node<'_>, expected: &[Ty], this: Option<Ty>) -> Ty {
        let is_arrow = node.k() == Kind::ArrowFunction;
        let outer = self.flow.clone();
        let mut inner = Flow::default();
        let mut variables = Variables {
            is_arrow,
            ..Variables::default()
        };
        let mut shared = Shared::default();
        let mut captured = FxHashMap::default();
        if is_arrow {
            inner = outer.clone();
            inner.is_dead = false;
        } else if let Some(uses) = node.part(Kind::AnonymousFunctionUse) {
            for part in uses.parts() {
                let is_shared = part.k() == Kind::ByRef;
                let name_node = match is_shared {
                    true => part.part(Kind::VariableName),
                    false => Some(part),
                };
                let Some(name_node) = name_node else { continue };
                let Some(name) = variable(name_node, self.source) else {
                    continue;
                };
                self.link_variable(
                    name_node.place(),
                    name,
                    is_shared && !self.has_variable(name),
                );
                if let Some(number) = self.known_number(name) {
                    variables.numbers.insert(name.into(), number);
                }
                let mut ty = outer.get(name).cloned().unwrap_or(Ty::Unknown);
                if is_shared {
                    // A deferred invocation can observe later writes.
                    ty = Ty::Unknown;
                    shared.add_outside(name, &ty);
                    captured.insert(name.into(), Ty::Never);
                }
                inner.set(name, ty, self.view.budget);
            }
        }
        let outer = std::mem::replace(&mut self.flow, inner);

        let is_static = node.field("static_modifier").is_some();
        let old_this = self.frame.this.clone();
        let old_bound_to = self.frame.bound_to;
        if let Some(this) = this {
            if let Ty::Class((name, _)) = &this {
                self.frame.bound_to = Some(*name);
            }
            self.frame.this = Some(this.clone());
            self.flow.set("this", this, self.view.budget);
        } else if is_static {
            self.flow.set("this", Ty::Unknown, self.view.budget);
        } else if let Some(this) = outer.get("this") {
            self.flow.set("this", this.clone(), self.view.budget);
        }
        let returns = std::mem::take(&mut self.frame.returns);
        let was_generator = std::mem::take(&mut self.frame.is_generator);
        let loops = std::mem::take(&mut self.frame.loops);
        let tries = std::mem::take(&mut self.frame.tries);
        let old_shared = std::mem::replace(&mut self.frame.shared, shared);
        let old_captured = std::mem::replace(&mut self.frame.captured, captured);
        let hints = std::mem::take(&mut self.frame.hints);
        self.frame.variables.push(variables);

        self.attributes(node);
        let types = self.closure_parameters(node, expected);
        self.parameters(node, types.clone());
        let declared = node.field("return_type").map(|ty| self.type_node(ty));
        let mut result = Ty::Scalar;
        if let Some(body) = node.field("body") {
            match is_arrow {
                true => result = self.expr(body),
                false => {
                    self.statements(body);
                    if !self.frame.returns.is_empty() {
                        result = Ty::union(std::mem::take(&mut self.frame.returns));
                    }
                }
            }
        }
        if self.frame.is_generator {
            result = Ty::of_php("generator");
        }
        self.frame.variables.pop();
        self.frame.returns = returns;
        self.frame.is_generator = was_generator;
        self.frame.loops = loops;
        self.frame.tries = tries;
        self.frame.shared = old_shared;
        let captured = std::mem::replace(&mut self.frame.captured, old_captured);
        self.frame.hints = hints;
        self.frame.this = old_this;
        self.frame.bound_to = old_bound_to;
        self.flow = outer;
        // By-reference captures can expose closure writes to the outer scope.
        for (name, ty) in captured {
            self.share(&name, &ty);
            let known = self.flow.get(&name).cloned();
            self.put(&name, known.unwrap_or(Ty::Scalar).or(ty));
        }
        // A closure body can refine a native `array` return to known keys and values.
        let result = match declared {
            Some(declared) if result.is_unknown() || !matches!(declared, Ty::Array(_)) => declared,
            _ => result,
        };
        Ty::Callable((types, Box::new(result))).limited()
    }

    fn closure_parameters(&mut self, node: Node<'_>, expected: &[Ty]) -> Vec<Ty> {
        let parameters = node
            .field("parameters")
            .into_iter()
            .flat_map(NodeExt::parts);
        let parameters = parameters
            .filter(|node| matches!(node.k(), Kind::SimpleParameter | Kind::VariadicParameter));
        let context = self.context();
        let types = parameters.enumerate().map(|(number, node)| {
            let native = node.field("type");
            let native = native.map(|ty| context.native_type(ty, self.source));
            let native = native.map(|ty| self.with_own_types(&ty));
            let expected = expected.get(number).filter(|ty| !ty.is_unknown());
            match (&native, expected) {
                // Preserve the native object constraint alongside an outer type parameter.
                (Some(native), Some(expected @ Ty::Parameter(_))) if has_object(native) => {
                    Ty::intersection([native.clone(), expected.clone()])
                }
                (native, expected) => {
                    let declared = self.infer.declared(native.as_ref(), expected);
                    declared.unwrap_or(Ty::Unknown)
                }
            }
        });
        types.collect()
    }
}

/// Recover standalone statements, not fragments of malformed expressions.
fn is_statement(kind: Kind) -> bool {
    is_declaration(kind)
        || matches!(
            kind,
            Kind::Break
                | Kind::Compound
                | Kind::ConstDeclaration
                | Kind::Continue
                | Kind::Declare
                | Kind::Do
                | Kind::Exit
                | Kind::ExpressionStatement
                | Kind::For
                | Kind::Foreach
                | Kind::FunctionStatic
                | Kind::Global
                | Kind::Goto
                | Kind::If
                | Kind::NamedLabel
                | Kind::NamespaceDefinition
                | Kind::NamespaceUse
                | Kind::Return
                | Kind::Switch
                | Kind::Try
                | Kind::Unset
                | Kind::While
        )
}
