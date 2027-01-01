//! File-local scopes and links for Roc declarations, annotations, imports and headers.
//! [`crate::code`] resolves expressions using the same scope and inference table.

use std::rc::Rc;

use frigg_scip::{Budget, Key, Name, SymbolKind, View};
use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::Roc;
use crate::facts::{
    Annotation, Facts, HeaderKind, Ident, Import, Item, Root, TypeCode, TypeItem, TypeKind, Value,
    WhereCode,
};
use crate::lower::{Lower, Unpack, cuts, declarations, is_lambda, single_name, tag_name};
use crate::project::{Answer, Question, Space as ProjectSpace, TypeAnswer, ValueAnswer};
use crate::solve::{Mark, Table};
use crate::syntax::{Kind, NodeExt, words};
use crate::types::{Definition, Id, PART, Required, Scheme, Scope, Ty, WhereSet};

/// Half-open byte range in the source file.
pub(crate) type At = (u32, u32);

/// Distinguishes external names from references that remain unresolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mention {
    Refer(Id),
    Outside,
    Open,
    /// Implicit dependencies can share punctuation but not their unresolved names.
    OpenAs(&'static str),
}

pub(crate) fn local_mention(id: Option<u32>) -> Mention {
    id.map_or(Mention::Open, |id| Mention::Refer(Id::Local(id)))
}

#[derive(Debug)]
pub(crate) struct Defined {
    pub at: At,
    pub id: Id,
    pub kind: SymbolKind,
    pub ty: Option<Ty>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Named {
    Key {
        key: Key,
        is_builtin: bool,
        is_alias: bool,
    },
    /// Function-local symbol number.
    Local(u32),
    /// `Thing : thing` pairs a rigid type variable with a local symbol.
    Rigid {
        number: u32,
        symbol: u32,
    },
    Outside,
    Unknown,
}

#[derive(Debug)]
pub(crate) struct LocalType {
    pub definition: Definition,
    /// Duplicate names have no unique symbol number.
    pub members: FxHashMap<Name, (Option<u32>, Scheme)>,
}

/// An annotation variable and its method constraints inside the annotated body.
#[derive(Debug, Default)]
pub(crate) struct Rigid {
    symbol: u32,
    pub methods: Vec<Required>,
}

#[derive(Debug, Clone)]
pub(crate) struct Local {
    /// `None` for a possible binding in unreadable code.
    pub id: Option<u32>,
    /// Declaration byte offset.
    pub at: u32,
    pub scheme: Rc<Scheme>,
    /// Function nesting depth, used to restrict `$` variable capture.
    pub functions: u32,
    pub pattern: u32,
}

/// Lexical bindings and undo log for nested scopes.
#[derive(Debug, Default)]
pub(crate) struct Place {
    /// Enclosing type blocks.
    around: Rc<[Key]>,
    pub names: FxHashMap<Name, Vec<Local>>,
    types: FxHashMap<Name, Vec<Named>>,
    /// Annotation variable IDs by name, innermost last.
    variables: FxHashMap<Name, Vec<u32>>,
    undo: Vec<(Space, Name)>,
    /// Return types of enclosing functions.
    pub returns: Vec<Ty>,
    /// Skip the current alias when its target has the same name.
    besides: Option<Key>,
}

#[derive(Debug, Clone, Copy)]
enum Space {
    Value,
    Type,
    Variable,
}

/// `Reading` exposes an in-progress type to recursive references.
#[derive(Debug, Clone)]
enum State {
    Waiting,
    Reading(Ty),
    Read(Scheme),
}

/// A value at the top of the file or in a type.
#[derive(Debug, Clone)]
struct Own<'t> {
    annotation: Option<Node<'t>>,
    value: Option<Node<'t>>,
    around: Rc<[Key]>,
    state: State,
}

struct Step<'t> {
    node: Node<'t>,
    around: Rc<[Key]>,
}

pub(crate) struct Reader<'v, 'p, 't> {
    pub view: &'v View<'p, Roc>,
    pub budget: &'v Budget,
    pub file: Name,
    /// Importable module type.
    pub module: Option<Name>,
    pub text: &'t str,
    is_app: bool,
    pub is_legacy: bool,
    /// A whole-file error required masking tuple backpass prefixes.
    pub retried_backpasses: bool,
    /// App-defined types keyed by their platform names.
    required: FxHashMap<Name, Ty>,
    pub table: Table,
    pub place: Place,
    pub said: Vec<(At, Mention)>,
    pub defined: Vec<Defined>,
    /// Method sites whose receiver types remain unknown.
    pub unclear: Vec<u32>,
    /// Source ranges skipped at the nesting limit.
    pub cut: Vec<At>,
    /// Parse-error cutoffs from [`cuts`].
    broken: Vec<(u32, u32)>,
    /// Bare value spans keyed by the surviving `then` or assignment body.
    pub legacy_calls: FxHashMap<usize, Vec<At>>,
    /// Spans reserved by legacy recovery, including names with no syntax node.
    /// Ordinary lookup must not give these sites a second target.
    pub legacy_locals: FxHashSet<At>,
    /// File values affected by a wildcard arm merged with the next declaration.
    wildcard_keys: FxHashSet<Key>,
    /// Symbol by declaration byte offset.
    pub idents: FxHashMap<u32, Id>,
    pub local_types: FxHashMap<u32, LocalType>,
    pub rigids: Vec<Rigid>,
    own: FxHashMap<Key, Own<'t>>,
    /// Recovered indented bodies keyed by the lambda that owns their locals.
    pub unpacks: FxHashMap<usize, Unpack<'t>>,
    symbols: u32,
    pub patterns: u32,
    /// Implicit leading arguments supplied by `|>`, keyed by the receiving expression.
    pub piped: FxHashMap<usize, Ty>,
    /// Receivers supplied by `->` select a method rather than a free function.
    pub sent: FxHashMap<usize, Ty>,
}

pub(crate) fn at(node: Node<'_>) -> At {
    (node.start_byte() as u32, node.end_byte() as u32)
}

/// The first dot of `.Type` or `.Module.Type` stands for `map2` only when
/// the record has at least two fields to combine.
pub(crate) fn builder_dot(suffix: Node<'_>) -> Option<At> {
    if suffix.k() != Kind::RecordBuilder || suffix.start_byte() == suffix.end_byte() {
        return None;
    }
    suffix
        .parent()?
        .parts()
        .filter(|part| part.k() == Kind::RecordField)
        .nth(1)?;
    let start = at(suffix).0;
    Some((start, start + 1))
}

impl<'v, 'p, 't> Reader<'v, 'p, 't> {
    pub(crate) fn new(view: &'v View<'p, Roc>, file: Name, text: &'t str) -> Self {
        Self {
            view,
            budget: view.budget(),
            file,
            module: None,
            text,
            is_app: false,
            is_legacy: false,
            retried_backpasses: false,
            required: FxHashMap::default(),
            table: Table::default(),
            place: Place::default(),
            said: Vec::new(),
            defined: Vec::new(),
            unclear: Vec::new(),
            cut: Vec::new(),
            broken: Vec::new(),
            legacy_calls: FxHashMap::default(),
            legacy_locals: FxHashSet::default(),
            wildcard_keys: FxHashSet::default(),
            idents: FxHashMap::default(),
            local_types: FxHashMap::default(),
            rigids: Vec::new(),
            own: FxHashMap::default(),
            unpacks: FxHashMap::default(),
            symbols: 0,
            patterns: 0,
            piped: FxHashMap::default(),
            sent: FxHashMap::default(),
        }
    }

    pub(crate) fn is_builtin(&self, key: Key) -> bool {
        self.definition(Id::Key(key))
            .is_none_or(|definition| definition.is_builtin)
    }

    pub(crate) fn symbol(&mut self) -> u32 {
        self.symbols += 1;
        self.symbols - 1
    }

    pub(crate) fn say(&mut self, at: At, mention: Mention) {
        let mention = match mention {
            Mention::Refer(Id::Outside) => Mention::Outside,
            mention => mention,
        };
        self.said.push((at, mention));
    }

    pub(crate) fn name(&self, node: Node<'_>) -> Name {
        let text = node.text(self.text);
        let _ = self.budget.spend(1 + text.len() / 16);
        Name::of(text)
    }

    pub(crate) fn words(&self, node: Node<'_>) -> Vec<(Name, At)> {
        let text = node.text(self.text);
        if !self.budget.spend(1 + text.len() / 8) {
            return Vec::new();
        }
        let start = node.start_byte();
        let words = words(text).map(|(at, word)| {
            let at = start + at;
            (Name::of(word), (at as u32, (at + word.len()) as u32))
        });
        words.collect()
    }

    /// Stop at parse errors: in `Type., name`, `name` is not a member of `Type`.
    pub(crate) fn path(&self, node: Node<'_>) -> Vec<(Name, At)> {
        let mut words = self.words(node);
        if node.has_error()
            && let Some(error) = node.children().find(|part| part.is_error())
        {
            words.retain(|(_, at)| at.0 < error.start_byte() as u32);
        }
        words
    }

    /// The retry keeps the RHS and continuation but loses the binding. Until
    /// the next file declaration, a possible local must not link to a namesake.
    fn protect_backpasses(&mut self, root: Node<'t>) {
        if !self
            .budget
            .spend(root.descendants().len() + self.text.len())
        {
            return;
        }
        let mut lines = self.text.lines().enumerate().peekable();
        let mut shadowed = FxHashSet::default();
        for node in root.descendants() {
            if !matches!(node.k(), Kind::Variable | Kind::MultilineString) {
                continue;
            }
            let row = node.start_position().row;
            while let Some((_, line)) = lines.next_if(|(i, _)| *i <= row) {
                if line.is_empty() || line.trim_start().starts_with('#') {
                    continue;
                }
                if !line.starts_with([' ', '\t']) {
                    shadowed = FxHashSet::default();
                } else if let Some((left, right)) =
                    line.split_once("<-").or_else(|| line.split_once('='))
                    && !right.starts_with('=')
                    && !left.contains(['#', '"', '\''])
                {
                    shadowed.extend(words(left).map(|(_, name)| name));
                }
            }
            if node.k() == Kind::MultilineString {
                let last = node.end_position().row;
                while lines.next_if(|(i, _)| *i <= last).is_some() {}
                continue;
            }
            if shadowed.contains(node.text(self.text)) && self.legacy_locals.insert(at(node)) {
                self.say(at(node), Mention::Open);
            }
        }
    }

    pub(crate) fn read(
        &mut self,
        root: Node<'t>,
        facts: &Facts,
        mut legacy: Option<crate::lower::Legacy>,
    ) {
        let header = facts.header.as_ref();
        self.is_app = header.is_some_and(|header| header.kind == HeaderKind::App);
        for package in header.iter().flat_map(|header| &header.packages) {
            self.define(&package.name, SymbolKind::Package);
        }
        self.define_items(&facts.items, false);
        let mut branch_callees = Vec::new();
        self.broken = cuts(
            self.text,
            root,
            self.budget,
            &mut self.legacy_calls,
            legacy
                .as_mut()
                .map(|legacy| (&mut branch_callees, &mut legacy.locals)),
        );
        let mut steps = Vec::new();
        let mut block_uses = Vec::new();
        let mut escaped = Vec::new();
        self.is_legacy = legacy.is_some();
        self.collect(root, [].into(), &mut steps);
        if root.has_error()
            && self.text.contains("implements")
            && (self.is_legacy || header.is_some_and(|h| h.kind == HeaderKind::Module))
            && self.budget.spend(steps.len())
        {
            for group in steps.chunk_by(|_, next| next.node.start_position().column != 0) {
                // In modules, only attach an inline list to its nominal declaration.
                if !self.is_legacy
                    && !matches!(group, [ty, _, list]
                    if ty.node.end_position().row == list.node.end_position().row)
                {
                    continue;
                }
                let nodes = group.iter().map(|step| step.node);
                if let Some(values) =
                    crate::lower::legacy_registrations(self.text, root, nodes, self.budget)
                {
                    for name in values {
                        self.legacy_file_value(root, at(name));
                    }
                }
            }
        }
        if let Some(mut legacy) = legacy
            && root.has_error()
            && self.budget.spend(
                steps.len() + legacy.annotations.len() + legacy.wildcards.len() + legacy.open.len(),
            )
        {
            for (_, start) in &legacy.wildcards {
                if let Some(&Id::Key(key)) = self.idents.get(start) {
                    self.wildcard_keys.insert(key);
                }
            }
            for (site, _) in legacy.wildcards {
                let name = Name::of(&self.text[crate::range(site)]);
                // The result has no identifier for the ordinary walk to visit.
                // Keep an open occurrence unless this file has a unique target.
                if let Some(Answer::Value(ValueAnswer::Declared { key, .. })) =
                    self.value_answer(name)
                    && (self.wildcard_keys.contains(&key)
                        || self
                            .own
                            .get(&key)
                            .and_then(|own| own.value)
                            .is_some_and(|value| value.start_position().column == 0))
                {
                    self.wildcard_keys.insert(key);
                    if !self.legacy_shadowed(key, name, site) {
                        self.say(site, Mention::Refer(Id::Key(key)));
                        continue;
                    }
                }
                self.say(site, Mention::Open);
            }
            for (annotation, start) in legacy.annotations {
                if let Some(&id @ Id::Key(_)) = self.idents.get(&start) {
                    self.say(annotation, Mention::Refer(id));
                }
            }
            for name in branch_callees {
                let Some(module) = name.parent().and_then(|path| path.part(Kind::Module)) else {
                    let target = self
                        .recovered_callee(name)
                        .map_or(Mention::Open, Mention::Refer);
                    self.say(at(name), target);
                    continue;
                };
                // An explicit module export is independent of the missing lexical scope.
                let question = Question::DottedValue {
                    file: self.file,
                    path: vec![self.name(module), self.name(name)],
                };
                if let Some(Answer::Value(ValueAnswer::Declared { key, .. })) =
                    self.view.ask(question)
                {
                    self.say(at(name), Mention::Refer(Id::Key(key)));
                }
            }
            block_uses =
                crate::lower::block_results(self.text, root, self.budget, &mut legacy.locals);
            for local in legacy.locals {
                let id = Id::Local(self.symbol());
                self.define_at(local.name, id, local.kind, None);
                self.legacy_locals.insert(local.name);
                for site in local.uses {
                    self.say(site, Mention::Refer(id));
                    self.legacy_locals.insert(site);
                }
            }
            for group in steps.chunk_by(|_, next| next.node.start_position().column != 0) {
                let nodes = group.iter().map(|step| step.node);
                let local = if let Some(pipe) =
                    crate::lower::split_pipeline(self.text, root, nodes.clone(), self.budget)
                {
                    // A collapsed root cuts off ordinary lookup even for intact
                    // expressions. Only the stage needs to be a lambda.
                    if root.is_error() {
                        for site in pipe.arguments {
                            self.legacy_file_value(root, site);
                        }
                        if let Some(stage) = pipe.stage
                            && let Some(id) = self.recovered_callee(stage)
                            && self.legacy_locals.insert(at(stage))
                        {
                            self.say(at(stage), Mention::Refer(id));
                        }
                    }
                    pipe.local
                } else if self.retried_backpasses
                    && let Some(bindings) =
                        crate::lower::split_backpasses(self.text, root, nodes.clone(), self.budget)
                {
                    bindings
                } else if let Some(local) =
                    crate::lower::split_lambda(self.text, nodes, self.budget, &mut legacy.open)
                {
                    local
                } else {
                    continue;
                };
                // Bind only the proven sites. A missing or ambiguous name must
                // not fall through to a file-level value of the same spelling.
                let mut ids = FxHashMap::default();
                for (site, kind) in local.bindings {
                    let id = Id::Local(self.symbol());
                    self.define_at(site, id, kind, None);
                    self.legacy_locals.insert(site);
                    // The legacy lexer can consume `\n` in `\next ->` as an
                    // escape. The remaining `ext` belongs to the same binding.
                    if kind == SymbolKind::Parameter
                        && site.0 + 1 < site.1
                        && self.text[..site.0 as usize].ends_with('\\')
                    {
                        self.legacy_locals.insert((site.0 + 1, site.1));
                    }
                    ids.insert(&self.text[crate::range(site)], id);
                }
                for site in local.uses {
                    let id = ids.get(&self.text[crate::range(site)]).copied();
                    self.say(site, id.map_or(Mention::Open, Mention::Refer));
                    self.legacy_locals.insert(site);
                }
            }
            // A split `when` has file-level subject and arm nodes. Reserve
            // proven uses before a module namesake can claim them, but keep
            // the lexical reader's ID for the binding inside the block.
            if self.budget.spend(2 * legacy.escaped.len()) {
                escaped = legacy.escaped;
                escaped.retain(|(site, _)| self.legacy_locals.insert(*site));
            }
            for site in legacy.open {
                if self.legacy_locals.insert(site) {
                    self.say(site, Mention::Open);
                }
            }
        }
        // Do not add a second, open occurrence to a proven split binding or call.
        if self.retried_backpasses {
            self.protect_backpasses(root);
        }
        // Let recovered locals and masked backpasses win first.
        if self.is_legacy && root.has_error() && self.budget.spend(steps.len()) {
            for pair in steps.windows(2) {
                // Recovery can drop the first item of `f [a, b, c]`. The list
                // classifier checks the entire RHS and requires bare values.
                let (decl, tail) = (pair[0].node, pair[1].node);
                if decl.k() == Kind::Value
                    && tail.k() == Kind::Body
                    && tail.has_error()
                    && tail.text(self.text).starts_with('[')
                    && decl.end_byte() < tail.start_byte()
                    && self.budget.spend(tail.end_byte() - decl.start_byte())
                    && crate::legacy_list_callees(tail, Some(decl), self.text).is_some()
                {
                    for (_, site) in self.words(tail) {
                        self.legacy_file_value(root, site);
                    }
                }
                if let Some((branch, name)) = crate::lower::split_else_callee(self.text, decl, tail)
                    && let Some(id) = self.split_else_target(branch, name)
                {
                    self.legacy_locals.insert(at(name));
                    self.say(at(name), Mention::Refer(id));
                }
            }
        }
        let mut imports = 0;
        let mut steps = steps.into_iter().peekable();
        while let Some(Step { node, around }) = steps.next() {
            if !self.budget.spend(1) {
                break;
            }
            self.place.around = around;
            match node.k() {
                Kind::AppHeader
                | Kind::PackageHeader
                | Kind::PlatformHeader
                | Kind::ModuleHeader => self.header(node),
                Kind::Import => {
                    // Only successfully lowered imports receive indices.
                    if let Some(import) = Lower::new(self.text, self.budget).import(node) {
                        self.import(node, imports, &import);
                        imports += 1;
                    }
                }
                Kind::ImportFile => {
                    let ty = node.part(Kind::ConcreteType);
                    self.type_names(ty);
                }
                Kind::Annotation | Kind::DerivedMethod | Kind::Value | Kind::Var => {
                    // A lifted test local has no project scheme to consume its annotation.
                    if node.k() == Kind::Annotation
                        && let Some(value) = steps.peek().map(|step| step.node)
                        && value.k() == Kind::Value
                        && let Some(binding) = single_name(value)
                        && let Some(&id @ Id::Local(_)) = self.idents.get(&at(binding).0)
                        && let Some(label) = node.part(Kind::AnnotatedName)
                        && label.start_position().column == binding.start_position().column
                        && label.text(self.text) == binding.text(self.text)
                    {
                        self.say(at(label), Mention::Refer(id));
                        self.scoped(|reader| {
                            reader.type_names(node.parts().find(|part| part.is_type()))
                        });
                    } else {
                        self.top_value(node);
                    }
                }
                Kind::Alias | Kind::Nominal | Kind::Opaque => {
                    let name = node.part(Kind::ApplyType);
                    let name = name.and_then(|head| head.part(Kind::ConcreteType));
                    let id = name.and_then(|name| self.idents.get(&at(name).0)).copied();
                    // Types see their members; aliases exclude their own name from lookup.
                    if let Some(Id::Key(key)) = id {
                        if node.k() == Kind::Alias {
                            self.place.besides = Some(key);
                        } else if self.budget.spend(self.place.around.len()) {
                            let around = self.place.around.iter().copied();
                            self.place.around = around.chain([key]).collect();
                        }
                    }
                    self.scoped(|reader| reader.type_head(node));
                    self.place.besides = None;
                }
                Kind::WhereAlias => self.scoped(|reader| reader.where_alias(node)),
                Kind::Error => {
                    self.alone(node);
                    if let Some((bindings, values)) =
                        crate::lower::lost_branch(self.text, node, self.budget)
                    {
                        // The first binding is visible in the second initializer.
                        // Neither binding belongs at file scope.
                        let local = bindings.map(|[at, _]| {
                            let id = Id::Local(self.symbol());
                            self.define_at(at, id, SymbolKind::Variable, None);
                            (&self.text[crate::range(at)], id)
                        });
                        for at in values {
                            let word = &self.text[crate::range(at)];
                            let target = local.filter(|(name, _)| *name == word);
                            self.say(
                                at,
                                target.map_or(Mention::Open, |(_, id)| Mention::Refer(id)),
                            );
                        }
                        if let Some([_, name]) = bindings
                            && let Some(next) = steps.peek()
                            && next.node.k() == Kind::Body
                            && let Some(result) = next.node.part(Kind::If)
                        {
                            self.tuple_result(name, node.end_byte(), result, None);
                        }
                    }
                }
                _ => self.alone(node),
            }
        }
        if self.is_legacy
            && (self.text.contains('!')
                || self.text.contains("|>")
                || self.retried_backpasses
                || root.has_error() && self.text.contains(['(', '{', '|', '&']))
        {
            self.legacy_calls(root, &facts.imports);
        }
        for (site, name) in escaped {
            let target = match self.idents.get(&name.0) {
                Some(&id @ Id::Local(_)) => Mention::Refer(id),
                _ => Mention::Open,
            };
            self.say(site, target);
        }
        // The lexical reader has now assigned IDs even to bindings whose
        // uses escaped the parsed block. Never replace a resolved reference.
        if !block_uses.is_empty() && self.budget.spend(block_uses.len() + self.said.len()) {
            let mut missing = FxHashMap::default();
            for (site, name) in block_uses {
                if let Some(&id @ Id::Local(_)) = self.idents.get(&name.0)
                    && !self.idents.contains_key(&site.0)
                    && !self.legacy_locals.contains(&site)
                {
                    missing.insert(site, Mention::Refer(id));
                }
            }
            for (site, mention) in &mut self.said {
                if let Some(found) = missing.remove(site)
                    && matches!(mention, Mention::Open | Mention::Outside)
                {
                    *mention = found;
                }
            }
            self.said.extend(missing);
        }
    }

    /// Reuse the lexical binding when the block survived. A disjunction
    /// can instead leave the assignment inside a file-level error.
    pub(crate) fn tuple_result(&mut self, name: At, end: usize, node: Node<'t>, id: Option<Id>) {
        let Some(uses) = crate::lower::tuple_result(self.text, name, end, node, self.budget) else {
            return;
        };
        let id = id.unwrap_or_else(|| {
            let id = Id::Local(self.symbol());
            self.define_at(name, id, SymbolKind::Variable, None);
            id
        });
        for site in uses {
            if self.legacy_locals.insert(site) {
                self.say(site, Mention::Refer(id));
            }
        }
    }

    /// Resolve just the recovered callee. Errors in earlier `then` arms
    /// cannot bind a sibling `else if`, but keep the cutoff before the chain.
    pub(crate) fn nested_target(&self, mut node: Node<'t>, site: At) -> Option<Id> {
        while let Some(otherwise) = node.parent().filter(|part| part.k() == Kind::Else) {
            if !self.budget.spend(1) || otherwise.parts().next()?.id() != node.id() {
                return None;
            }
            node = otherwise.parent().filter(|parent| parent.k() == Kind::If)?;
            if node.field("guard")?.has_error() {
                return None;
            }
        }
        let written = self.text.get(crate::range(site))?;
        let name = Name::of(written);
        let before = self.broken_before(at(node));
        if let Some(local) = self.place.names.get(&name).and_then(|all| all.last()) {
            return local.id.filter(|_| local.at >= before).map(Id::Local);
        }
        if before != 0 {
            return None;
        }
        let Answer::Value(ValueAnswer::Declared { key, .. }) = self.value_answer(name)? else {
            return None;
        };
        if let Some(own) = self.own.get(&key) {
            let value = own.value?;
            if is_lambda(value) && value.byte_range().contains(&(site.0 as usize)) {
                return Some(Id::Key(key));
            }
        }
        // The callee can be a later sibling, not a recursive call. Require
        // a real function in this file and check the *caller's* split head
        // and preceding statements for bindings lost during recovery.
        if !self.is_legacy || !self.budget.spend(self.defined.len()) {
            return None;
        }
        let prefix = self.split_prefix(node.start_byte())?;
        (self
            .defined
            .iter()
            .any(|d| d.id == Id::Key(key) && d.kind == SymbolKind::Function)
            && !words(prefix).any(|(_, word)| word == written))
        .then_some(Id::Key(key))
    }

    fn split_else_target(&self, branch: Node<'t>, name: Node<'t>) -> Option<Id> {
        let site = at(name);
        if self.broken_before(at(branch)) != 0
            || self.broken_before(site) == 0
            || self.legacy_locals.contains(&site)
        {
            return None;
        }
        // A lifted assignment lost its enclosing scope. A prior occurrence
        // might be a split parameter or pattern, unless it starts a backpass RHS.
        let prefix = self.value_prefix(branch.start_byte())?;
        if words(prefix).any(|(offset, word)| {
            word == name.text(self.text)
                && !prefix[..offset]
                    .trim_end_matches([' ', '\t'])
                    .ends_with("<-")
        }) {
            return None;
        }
        self.recovered_callee(name)
    }

    /// Registrations and arguments pass values, not just lambdas. Require a
    /// unique file assignment, not an import, annotation or lifted local.
    fn legacy_file_value(&mut self, root: Node<'t>, site: At) {
        let name = Name::of(&self.text[crate::range(site)]);
        if let Some(Answer::Value(ValueAnswer::Declared { key, .. })) = self.value_answer(name)
            && let Some(value) = self.own.get(&key).and_then(|own| own.value)
            && value.parent() == Some(root)
            && let Some(target) = single_name(value)
            && target.start_position().column == 0
            && self.legacy_locals.insert(site)
        {
            self.say(site, Mention::Refer(Id::Key(key)));
        }
    }

    /// A recovered call can escape its enclosing declaration. Check the caller's
    /// source for dropped parameters, locals and patterns before linking it.
    fn recovered_callee(&self, name: Node<'t>) -> Option<Id> {
        let prefix = self.value_prefix(name.start_byte())?;
        let written = name.text(self.text);
        if words(prefix).any(|(_, word)| word == written)
            && (name.k() == Kind::TypeVariable || self.legacy_binding_before(at(name)))
        {
            return None;
        }
        let Answer::Value(ValueAnswer::Declared { key, .. }) =
            self.value_answer(self.name(name))?
        else {
            return None;
        };
        // The target too may start at another arm's field. Only its actual
        // declaration name must be at column zero, not the enclosing node.
        let target = single_name(self.own.get(&key)?.value?)?;
        let rest = self.text.get(target.end_byte()..)?;
        (target.start_position().column == 0
            && self.budget.spend(1 + rest.find('\n').unwrap_or(rest.len()))
            && crate::legacy_lambda(rest))
        .then_some(Id::Key(key))
    }

    fn split_prefix(&self, end: usize) -> Option<&str> {
        self.value_prefix(end)?.trim_start().strip_prefix('\\')
    }

    /// Source from the enclosing file assignment to this expression. A
    /// dedent ends the scope even inside a malformed block.
    fn value_prefix(&self, end: usize) -> Option<&str> {
        let mut start = end;
        for line in self.text[..end].split_inclusive('\n').rev() {
            if !self.budget.spend(1 + line.len() / 8) {
                return None;
            }
            start -= line.len();
            if line.starts_with([' ', '\t', '\n', '\r']) {
                continue;
            }
            if !matches!(self.idents.get(&(start as u32)), Some(Id::Key(_))) {
                return None;
            }
            let (_, rhs) = self.text[start..end].split_once('=')?;
            return Some(rhs);
        }
        None
    }

    /// Recover file-local names in result records, broken pipelines and `f! arg` awaits.
    /// Only the latter require a `Task` result when the lambda is annotated.
    fn legacy_calls(&mut self, root: Node<'t>, imports: &[Import]) {
        if !self
            .budget
            .spend(self.own.len() + self.defined.len() + self.said.len())
        {
            return;
        }
        // Callees require a same-file lambda. Its recovered value node may end at the
        // first parameter, before the comma or arrow on the declaration line.
        let mut lambdas = FxHashMap::default();
        for (&key, own) in &self.own {
            let Some(value) = own.value.filter(|value| value.start_position().column == 0) else {
                continue;
            };
            let awaitable = own.annotation.is_none_or(|annotation| {
                let result = annotation
                    .part(Kind::FunctionType)
                    .and_then(|ty| ty.parts().last())
                    .and_then(|ty| ty.part(Kind::ConcreteType));
                result.is_some_and(|ty| matches!(ty.text(self.text), "Task" | "Task.Task"))
            });
            let line = self.text[value.start_byte()..]
                .lines()
                .next()
                .unwrap_or_default();
            if let Some((_, body)) = line.split_once('=')
                && body.trim_start().starts_with('\\')
                && body.contains("->")
            {
                lambdas.insert(key, awaitable);
            }
        }
        if lambdas.is_empty()
            && (!root.has_error() || !self.text.contains("|>") && imports.is_empty())
        {
            return;
        }
        let literal: FxHashSet<_> = self
            .defined
            .iter()
            .filter_map(|defined| self.text.get(crate::range(defined.at)))
            .filter(|name| name.ends_with('!'))
            .collect();
        let mut calls = FxHashMap::default();
        if root.has_error()
            && (self.text.contains("||") || self.text.contains("&&"))
            && self.budget.spend(root.descendants().len())
        {
            for name in crate::legacy_predicate_callees(root, self.text) {
                if !self.legacy_locals.contains(&at(name))
                    && let Some(id) = self.recovered_callee(name)
                {
                    calls.insert(at(name), Mention::Refer(id));
                }
            }
        }
        let mut pipes = FxHashSet::default();
        let mut last_pipe = None;
        let mut owner = None;
        let mut file_heads = None;
        // A later error can swallow a duplicate or shadowing declaration.
        // Count column-zero assignments once, only as a veto.
        let mut assignments = |name: &str| {
            if file_heads.is_none() && !self.budget.spend(self.text.len()) {
                return None;
            }
            let heads = file_heads.get_or_insert_with(|| {
                let mut counts = FxHashMap::default();
                for line in self.text.lines() {
                    if line.starts_with(char::is_lowercase)
                        && let Some((left, _)) = line.split_once('=')
                    {
                        *counts.entry(left.trim_end()).or_insert(0usize) += 1;
                    }
                }
                counts
            });
            Some(heads.get(name).copied().unwrap_or_default())
        };
        let mut start = 0;
        let mut seen = FxHashSet::default();
        let mut fields = (self.retried_backpasses
            && self
                .budget
                .spend(root.descendants().len() + self.text.len()))
        .then(|| crate::legacy_record_callees(root, self.text).peekable());
        let mut backpass = false;
        for node in root.descendants() {
            if !self.budget.spend(1) {
                return;
            }
            if node.k() == Kind::Value && node.start_position().column == 0 {
                start = node.start_byte();
                owner = (node.parent() == Some(root) && root.k() == Kind::File).then_some(node);
                seen = FxHashSet::default();
                backpass = false;
            }
            // A parse error hides ordinary lookup of the application head. An
            // explicit import still names the module whose export we must check.
            if node.k() == Kind::Record
                && !imports.is_empty()
                && let Some(span) = crate::legacy_record_argument(node, self.text)
                && let Some(prefix) = self.value_prefix(span.start)
                && let written = &self.text[span.clone()]
                && !words(prefix).any(|(_, word)| word == written)
                && assignments(written) == Some(0)
                && self.budget.spend(imports.len())
            {
                let name = Name::of(written);
                let mut exposing = imports.iter().filter(|import| {
                    self.budget.spend(import.exposing.len()) && import.exposing.contains(&name)
                });
                let site = (span.start as u32, span.end as u32);
                if let Some(import) = exposing.next()
                    && exposing.next().is_none()
                    && !self.legacy_locals.contains(&site)
                    && let Some(path) = import.dotted_path(self.budget)
                    && let Some(Answer::Value(ValueAnswer::Declared { key, .. })) =
                        self.view.ask(Question::DottedValue {
                            file: self.file,
                            path: path.chain([name]).collect(),
                        })
                {
                    calls.insert(site, Mention::Refer(Id::Key(key)));
                }
            }
            let split_list = node.k() == Kind::Body
                && node.parent() == Some(root)
                && node.text(self.text).starts_with('[')
                && owner.is_some_and(|decl| {
                    decl.has_error()
                        && decl.end_position().row == node.start_position().row
                        && self.budget.spend(node.start_byte() - decl.start_byte())
                });
            if (node.k() == Kind::OperatorFunction && node.has_error()
                || split_list
                || node.is_error()
                    && node.parent() == Some(root)
                    && node.text(self.text).starts_with('['))
                && self
                    .budget
                    .spend(node.descendants().len() + node.byte_range().len())
                && let Some(names) = crate::legacy_list_callees(node, owner, self.text)
                && let Some(prefix) = self.value_prefix(names[0].start_byte())
            {
                if split_list && assignments(names[0].text(self.text)) != Some(1) {
                    continue;
                }
                // The list escaped its scope. Earlier `(f "...")`
                // calls are not binders, but keep other possible shadows open.
                let mut shadowed = FxHashSet::default();
                for (offset, word) in words(prefix) {
                    let rest = &prefix[offset + word.len()..];
                    if !prefix[..offset].ends_with('(')
                        || !rest.trim_start_matches([' ', '\t']).starts_with('"')
                    {
                        shadowed.insert(word);
                    }
                }
                for name in names {
                    // Only a broken lambda cuts off lookup of a head in the declaration.
                    if (split_list || name.start_byte() >= node.start_byte())
                        && !shadowed.contains(name.text(self.text))
                        && !self.legacy_locals.contains(&at(name))
                        && let Some(id) = self.recovered_callee(name)
                    {
                        calls.insert(at(name), Mention::Refer(id));
                    }
                }
            }
            if node.k() == Kind::BinaryOperators && node.has_error() {
                // Qualified calls need module lookup, never a same-file namesake.
                pipes.extend(
                    crate::legacy_pipe_callees(node, self.text)
                        .filter(|name| {
                            name.parent()
                                .is_some_and(|v| v.byte_range() == name.byte_range())
                        })
                        .map(at),
                );
            }
            if node.k() == Kind::Operator && node.text(self.text) == "|>" {
                last_pipe = Some(node);
            }
            if node.k() == Kind::Record && node.has_error() {
                for name in crate::legacy_field_callees(node, self.text) {
                    if name
                        .parent()
                        .is_some_and(|v| v.byte_range() == name.byte_range())
                        && !self.legacy_locals.contains(&at(name))
                        && let Some(id) = self.recovered_callee(name)
                    {
                        calls.insert(at(name), Mention::Refer(id));
                    }
                }
            }
            // A surviving head may already have a lexical resolution. Fill only
            // open sites, and treat any earlier mention in the RHS as a possible
            // lost binding. The declaration's own name is outside that prefix.
            let head = match node.k() {
                Kind::Variable => crate::legacy_grouped_callee(node, self.text),
                Kind::BinaryOperators | Kind::MatchBranch if node.has_error() => {
                    crate::legacy_callback_callee(node, self.text)
                        .filter(|name| assignments(name.text(self.text)) == Some(1))
                }
                _ => None,
            };
            if let Some(name) = head
                && !self.legacy_locals.contains(&at(name))
                && let Some(prefix) = self.value_prefix(name.start_byte())
                && !words(prefix).any(|(_, word)| word == name.text(self.text))
                && let Some(id) = self.recovered_callee(name)
            {
                calls.insert(at(name), Mention::Refer(id));
            }
            let field = fields
                .as_mut()
                .and_then(|fields| fields.next_if(|(colon, _)| *colon == node));
            let site = match &field {
                Some((_, span)) => (span.start as u32, span.end as u32),
                None if node.k() == Kind::Identifier => at(node),
                None if node.is_error() => {
                    let Some(args) = last_pipe.take().and_then(|pipe| {
                        crate::lower::legacy_pipe_arguments(pipe, node, self.text, self.budget)
                    }) else {
                        continue;
                    };
                    // Keep uncertain sites visible even though `names` has no
                    // nodes to visit. A trailing `!` can be outside the error.
                    calls.extend(args.iter().map(|&site| (site, Mention::Open)));
                    let [site] = args.as_slice() else {
                        continue;
                    };
                    if owner.is_none_or(|decl| node.end_byte() > decl.end_byte())
                        || self.legacy_locals.contains(site)
                        || !self.text[site.1 as usize..].starts_with([' ', '\t'])
                    {
                        continue;
                    }
                    *site
                }
                None => continue,
            };
            let written = &self.text[crate::range(site)];
            let awaited = written.strip_suffix('!');
            let name = match awaited {
                None if node.is_error() => written,
                Some(_) if node.is_error() => continue,
                Some(name) if !literal.contains(written) && legacy_application(node, self.text) => {
                    name
                }
                None if field.is_some() || pipes.remove(&site) => written,
                _ => continue,
            };
            // An earlier occurrence in this declaration could be a parameter or
            // local binding lost during recovery. Do not bypass that shadow.
            let Some(prefix) = self.text.get(start..site.0 as usize) else {
                continue;
            };
            if !self.budget.spend(1 + prefix.len() / 8) {
                return;
            }
            backpass |= fields.is_some()
                && prefix.lines().any(|line| {
                    line.trim_start().starts_with('(')
                        && line
                            .split_once("<-")
                            .is_some_and(|(left, _)| left.trim_end().ends_with(')'))
                });
            seen.extend(words(prefix).map(|(_, word)| word));
            start = site.1 as usize;
            let question = Question::Value {
                file: self.file,
                around: None,
                name: Name::of(name),
            };
            let valid_target = |key| {
                if node.is_error() {
                    // A dropped argument can refer to a constant too. Require
                    // an intact declaration in this file, never a lifted local.
                    self.own
                        .get(&key)
                        .and_then(|own| own.value)
                        .is_some_and(|value| {
                            value.parent() == Some(root)
                                && value.start_position().column == 0
                                && !value.has_error()
                        })
                } else {
                    lambdas
                        .get(&key)
                        .is_some_and(|&awaitable| awaited.is_none() || awaitable)
                }
            };
            if (field.is_none() || backpass && !self.legacy_locals.contains(&site))
                && !seen.contains(name)
                && let Some(Answer::Value(ValueAnswer::Declared { key, .. })) =
                    self.view.ask(question)
                && valid_target(key)
            {
                calls.insert(site, Mention::Refer(Id::Key(key)));
            } else if field.is_some() {
                calls.insert(site, Mention::Open);
            }
        }
        // Preserve every existing resolution, including a literal `f!` binding.
        for (at, mention) in &mut self.said {
            if let Some(call) = calls.remove(at)
                && *mention == Mention::Open
            {
                *mention = call;
            }
        }
        self.said.extend(calls);
    }

    /// Collect top-level and nested declarations in source order.
    fn collect(&mut self, around: Node<'t>, keys: Rc<[Key]>, steps: &mut Vec<Step<'t>>) {
        let mut before: Option<(Name, Node<'t>)> = None;
        for (node, unpack, in_annotation) in
            declarations(around, self.text, self.budget, self.is_legacy)
        {
            if !self.budget.spend(1) {
                return;
            }
            if let Some(unpack) = unpack {
                self.unpacks.insert(unpack.lambda, unpack);
            }
            steps.push(Step {
                node,
                around: keys.clone(),
            });
            if in_annotation {
                continue;
            }
            let annotated = before.take();
            match node.k() {
                Kind::Annotation | Kind::DerivedMethod => {
                    let name = node.part(Kind::AnnotatedName);
                    let Some(name) = name.and_then(|name| name.part(Kind::Identifier)) else {
                        continue;
                    };
                    before = Some((self.name(name), node));
                    if let Some(Id::Key(key)) = self.idents.get(&at(name).0) {
                        self.own.insert(
                            *key,
                            Own {
                                annotation: Some(node),
                                value: None,
                                around: keys.clone(),
                                state: State::Waiting,
                            },
                        );
                    }
                }
                Kind::Value => {
                    let Some(name) = single_name(node) else {
                        continue;
                    };
                    let Some(Id::Key(key)) = self.idents.get(&at(name).0).copied() else {
                        continue;
                    };
                    let word = self.name(name);
                    let annotation = annotated.filter(|(name, _)| *name == word);
                    if let Some((_, annotation)) = annotation
                        && let Some(name) = annotation.part(Kind::AnnotatedName)
                    {
                        self.say(at(name), Mention::Refer(Id::Key(key)));
                    }
                    self.own.insert(
                        key,
                        Own {
                            annotation: annotation.map(|(_, node)| node),
                            value: Some(node),
                            around: keys.clone(),
                            state: State::Waiting,
                        },
                    );
                }
                Kind::Alias | Kind::Nominal | Kind::Opaque => {
                    let name = node.part(Kind::ApplyType);
                    let name = name.and_then(|head| head.part(Kind::ConcreteType));
                    let id = name.and_then(|name| self.idents.get(&at(name).0)).copied();
                    let Some(members) = node.part(Kind::Members) else {
                        continue;
                    };
                    let Some(Id::Key(key)) = id.filter(|_| self.budget.spend(keys.len())) else {
                        self.cut.push(at(members));
                        continue;
                    };
                    let inner = keys.iter().copied().chain([key]).collect();
                    let budget = self.budget;
                    let read = budget.deeper(|| self.collect(members, inner, steps));
                    if read.is_none() {
                        self.cut.push(at(members));
                    }
                }
                _ => {}
            }
        }
    }

    // ---- declarations ----

    pub(crate) fn define(&mut self, ident: &Ident, kind: SymbolKind) {
        let id = match ident.mark.key {
            Some(key) => Id::Key(key),
            None => Id::Local(self.symbol()),
        };
        self.define_at((ident.mark.start, ident.mark.end), id, kind, None);
    }

    pub(crate) fn define_at(&mut self, at: At, id: Id, kind: SymbolKind, ty: Option<Ty>) {
        self.idents.insert(at.0, id);
        self.defined.push(Defined { at, id, kind, ty });
    }

    fn define_items(&mut self, items: &[Item], is_member: bool) {
        for item in items {
            if !self.budget.spend(1) {
                return;
            }
            match item {
                Item::Value(value) => {
                    self.define(&value.name, value_kind(value, is_member));
                    if let Some(annotation) = &value.annotation {
                        self.define_annotation(annotation);
                    }
                }
                Item::Type(ty) => self.define_type(ty),
                Item::Where(alias) => {
                    self.define(&alias.name, SymbolKind::Trait);
                    self.define_required(&alias.wheres);
                }
            }
        }
    }

    fn define_type(&mut self, ty: &TypeItem) {
        let kind = match (ty.kind, &ty.backing) {
            (TypeKind::Alias, _) => SymbolKind::TypeAlias,
            (_, TypeCode::Tags { .. }) => SymbolKind::Enum,
            _ => SymbolKind::Struct,
        };
        self.define(&ty.name, kind);
        self.define_parts(&ty.backing);
        let budget = self.budget;
        budget.deeper(|| self.define_items(&ty.items, true));
    }

    pub(crate) fn define_annotation(&mut self, annotation: &Annotation) {
        self.define_parts(&annotation.ty);
        self.define_required(&annotation.wheres);
    }

    fn define_required(&mut self, wheres: &[WhereCode]) {
        for required in wheres {
            if let WhereCode::Method { name, ty, .. } = required {
                self.define(name, SymbolKind::Method);
                self.define_parts(ty);
            }
        }
    }

    pub(crate) fn define_parts(&mut self, code: &TypeCode) {
        let mut waiting = vec![code];
        while let Some(code) = waiting.pop() {
            if !self.budget.spend(1) {
                return;
            }
            match code {
                TypeCode::Any | TypeCode::Variable(_) => {}
                TypeCode::Named { arguments, .. } | TypeCode::Tuple(arguments) => {
                    waiting.extend(arguments);
                }
                TypeCode::Record { fields, .. } => {
                    for field in fields {
                        self.define(&field.name, SymbolKind::Field);
                        waiting.push(&field.ty);
                    }
                }
                TypeCode::Tags { tags, .. } => {
                    for tag in tags {
                        self.define(&tag.name, SymbolKind::EnumMember);
                        waiting.extend(&tag.values);
                    }
                }
                TypeCode::Function { parameters, result } => {
                    waiting.extend(parameters);
                    waiting.push(result);
                }
            }
        }
    }

    // ---- scopes ----

    /// Restore shadowed bindings when leaving a nested scope.
    pub(crate) fn scoped<T>(&mut self, inner: impl FnOnce(&mut Self) -> T) -> T {
        let mark = self.place.undo.len();
        let result = inner(self);
        while self.place.undo.len() > mark {
            let Some((space, name)) = self.place.undo.pop() else {
                break;
            };
            match space {
                Space::Value => drop(self.place.names.get_mut(&name).and_then(Vec::pop)),
                Space::Type => drop(self.place.types.get_mut(&name).and_then(Vec::pop)),
                Space::Variable => drop(self.place.variables.get_mut(&name).and_then(Vec::pop)),
            }
        }
        result
    }

    pub(crate) fn add_name(&mut self, name: Name, local: Local) {
        self.place.names.entry(name).or_default().push(local);
        self.place.undo.push((Space::Value, name));
    }

    pub(crate) fn add_type(&mut self, name: Name, ty: Named) {
        self.place.types.entry(name).or_default().push(ty);
        self.place.undo.push((Space::Type, name));
    }

    pub(crate) fn variable(&self, name: Name) -> Option<u32> {
        self.place.variables.get(&name)?.last().copied()
    }

    /// The first occurrence of a type variable declares it.
    fn type_variable(&mut self, node: Node<'_>) {
        if node.text(self.text).starts_with('_') {
            return self.say(at(node), Mention::Outside);
        }
        let name = self.name(node);
        if let Some(number) = self.variable(name) {
            if self.broken_before(at(node)) > 0 {
                return self.say(at(node), Mention::Open);
            }
            let symbol = self.rigids[number as usize].symbol;
            return self.say(at(node), Mention::Refer(Id::Local(symbol)));
        }
        let symbol = self.symbol();
        self.define_at(at(node), Id::Local(symbol), SymbolKind::TypeParameter, None);
        let number = self.rigids.len() as u32;
        self.rigids.push(Rigid {
            symbol,
            methods: Vec::new(),
        });
        self.place.variables.entry(name).or_default().push(number);
        self.place.undo.push((Space::Variable, name));
    }

    /// Fix annotation variables while checking the annotated body.
    pub(crate) fn fixed(&mut self, ty: &Ty) -> Ty {
        let (budget, table) = (self.budget, &mut self.table);
        let variables = &self.place.variables;
        ty.map(budget, &mut |ty| match ty {
            Ty::Variable(name) => {
                let known = variables.get(name).and_then(|all| all.last());
                Some(match known {
                    Some(number) => Ty::Rigid(*number),
                    None => {
                        let _ = budget.spend(PART);
                        table.fresh()
                    }
                })
            }
            _ => None,
        })
    }

    /// Fix outer annotation variables without capturing the declaration's own parameters.
    pub(crate) fn outer(&self, ty: &Ty, parameters: &[Name]) -> Ty {
        let parameters: FxHashSet<_> = parameters.iter().collect();
        ty.map(self.budget, &mut |ty| match ty {
            Ty::Variable(name) if !parameters.contains(name) => self.variable(*name).map(Ty::Rigid),
            _ => None,
        })
    }

    // ---- types ----

    fn found(answer: Option<Answer<'p>>) -> Named {
        match answer {
            Some(Answer::Type(TypeAnswer::Declared {
                key,
                is_builtin,
                is_alias,
            })) => Named::Key {
                key,
                is_builtin,
                is_alias,
            },
            Some(Answer::Type(TypeAnswer::Outside)) => Named::Outside,
            _ => Named::Unknown,
        }
    }

    /// Search enclosing scopes from the inside out, excluding self-shadowing aliases.
    fn ask_around(
        &self,
        make: impl Fn(Option<Key>) -> Question,
        key_of: impl Fn(&Answer<'p>) -> Option<Key>,
    ) -> Option<Answer<'p>> {
        let around = &self.place.around;
        let answer = self.view.ask(make(around.last().copied()))?;
        if self.place.besides.is_none() || key_of(&answer) != self.place.besides {
            return Some(answer);
        }
        let next = around.len().checked_sub(1)?;
        let next = next.checked_sub(1).map(|next| around[next]);
        let answer = self.view.ask(make(next))?;
        (key_of(&answer) != self.place.besides).then_some(answer)
    }

    pub(crate) fn find_type(&self, name: Name) -> Named {
        if let Some(found) = self.place.types.get(&name).and_then(|all| all.last()) {
            return *found;
        }
        let file = self.file;
        let answer = self.ask_around(
            |around| Question::Type { file, around, name },
            |answer| match answer {
                Answer::Type(TypeAnswer::Declared { key, .. }) => Some(*key),
                _ => None,
            },
        );
        // A module alias such as `Str : Str` can shadow the built-in throughout the file.
        let is_itself = answer.is_none() && self.place.besides.is_some();
        let builtin = || self.view.ask(Question::Builtin(name));
        Self::found(answer.or_else(|| is_itself.then(builtin)?))
    }

    pub(crate) fn builtin(&self, name: &str, arguments: Vec<Ty>) -> Ty {
        let named = Self::found(self.view.ask(Question::Builtin(Name::of(name))));
        self.type_of(named, arguments)
    }

    fn inner_type(&self, around: Named, name: Name, module: Option<Name>) -> Named {
        match around {
            Named::Key { key, .. } => Self::found(self.view.ask(Question::InnerType {
                of: key,
                name,
                module: module.map(|prefix| (self.file, prefix)),
            })),
            Named::Outside => Named::Outside,
            Named::Local(_) | Named::Rigid { .. } | Named::Unknown => Named::Unknown,
        }
    }

    /// A module prefix takes precedence over a local type in a qualified type path.
    fn first_type(&self, name: Name, is_alone: bool) -> Named {
        if is_alone || self.module != Some(name) {
            return self.find_type(name);
        }
        Self::found(self.view.ask(Question::Type {
            file: self.file,
            around: None,
            name,
        }))
    }

    /// Resolve each path segment, including type prefixes of qualified value references.
    pub(crate) fn type_path(&mut self, path: &[(Name, At)], is_code: bool) -> Named {
        let mut found = Named::Unknown;
        let module = (!is_code && path.len() == 2).then(|| path[0].0);
        for (position, (name, at)) in path.iter().enumerate() {
            found = match position {
                0 => self.first_type(*name, is_code || path.len() == 1),
                _ => self.inner_type(found, *name, module),
            };
            // A dotted import can be a module file rather than nested types.
            // Link only its exported declaration, not the directory segments.
            if position == 0 && matches!(found, Named::Unknown) && path.len() >= 3 && !is_code {
                let question = Question::DottedType {
                    file: self.file,
                    path: path.iter().map(|(name, _)| *name).collect(),
                };
                if let Some(Answer::Type(ty)) = self.view.ask(question)
                    && let Some((_, at)) = path.last()
                {
                    self.say_type(ty, *at);
                    return Self::found(Some(Answer::Type(ty)));
                }
            }
            match found {
                Named::Key {
                    is_builtin: true, ..
                }
                | Named::Outside => self.say(*at, Mention::Outside),
                Named::Key { key, .. } => self.say(*at, Mention::Refer(Id::Key(key))),
                Named::Local(symbol) | Named::Rigid { symbol, .. } => {
                    self.say(*at, Mention::Refer(Id::Local(symbol)));
                }
                Named::Unknown => {}
            }
        }
        found
    }

    pub(crate) fn type_of(&self, named: Named, mut arguments: Vec<Ty>) -> Ty {
        let (id, is_alias) = match named {
            Named::Outside => return Ty::Outside,
            Named::Unknown => return Ty::Unknown,
            Named::Rigid { number, .. } => return Ty::Rigid(number),
            Named::Key { key, is_alias, .. } => (Id::Key(key), is_alias),
            Named::Local(number) => {
                let local = self.local_types.get(&number);
                let is_alias = local.is_none_or(|local| local.definition.kind == TypeKind::Alias);
                (Id::Local(number), is_alias)
            }
        };
        if is_alias {
            let definition = self.definition(id);
            return definition.map_or(Ty::Unknown, |definition| {
                definition.backing(&arguments, self.budget)
            });
        }
        if arguments.is_empty()
            && let Some(definition) = self.definition(id)
            && self.budget.spend(PART * definition.parameters.len())
        {
            arguments.resize(definition.parameters.len(), Ty::Unknown);
        }
        Ty::Named {
            id,
            arguments: arguments.into(),
        }
    }

    pub(crate) fn any_of(&mut self, named: Named) -> Ty {
        let id = match named {
            Named::Key { key, .. } => Some(Id::Key(key)),
            Named::Local(number) => Some(Id::Local(number)),
            _ => None,
        };
        let definition = id.and_then(|id| self.definition(id));
        let count = definition.map_or(0, |definition| definition.parameters.len());
        let arguments = match self.budget.spend(PART * count) {
            true => (0..count).map(|_| self.fresh()).collect(),
            false => Vec::new(),
        };
        self.type_of(named, arguments)
    }

    pub(crate) fn type_names(&mut self, node: Option<Node<'t>>) {
        let Some(node) = node else {
            return;
        };
        // Defer embedded expressions until all type variables are bound.
        let mut code = Vec::new();
        let mut end = 0;
        for part in node.descendants() {
            if part.start_byte() < end {
                continue;
            }
            if !self.budget.spend(1) {
                return;
            }
            match part.k() {
                Kind::ConcreteType => {
                    end = part.end_byte();
                    let path = self.path(part);
                    let around = part.parent().and_then(|around| around.parent());
                    match around.is_some_and(|around| around.k() == Kind::WhereMethod)
                        && part
                            .parent()
                            .is_some_and(|around| around.k() == Kind::ApplyType)
                    {
                        true => self.where_path(&path),
                        false => drop(self.type_path(&path, false)),
                    }
                }
                Kind::TypeVariable => self.type_variable(part),
                Kind::Body => {
                    end = part.end_byte();
                    code.push(part);
                }
                _ => {}
            }
        }
        for body in code {
            let ty = body.parent().and_then(|field| {
                let ty = field.parts().find(|part| part.is_type())?;
                Some(Lower::new(self.text, self.budget).annotation(ty).ty)
            });
            let ty = ty.map_or(Ty::Unknown, |ty| self.ty(&ty));
            let mark = self.start();
            let ty = self.fixed(&ty);
            self.expression(body, &ty);
            self.finish(&ty, mark, false);
        }
    }

    /// `Module.Showable` in a `where`
    fn where_path(&mut self, path: &[(Name, At)]) {
        let Some(((_, at), types)) = path.split_last() else {
            return;
        };
        self.type_path(types, false);
        let names: Vec<_> = path.iter().map(|(name, _)| *name).collect();
        if let Some(set) = self.where_set(&names) {
            self.say(*at, Mention::Refer(Id::Key(set.key)));
        }
    }

    /// The declaration of a type, without its members.
    pub(crate) fn type_head(&mut self, node: Node<'t>) {
        let mut parts = node.parts().filter(|part| part.is_type());
        let head = parts.next();
        let parameters = head.into_iter().flat_map(|head| head.parts());
        for parameter in parameters.filter(|part| part.k() == Kind::TypeArgument) {
            if let Some(variable) = parameter.part(Kind::TypeVariable) {
                self.type_variable(variable);
            }
        }
        self.type_names(parts.next());
    }

    fn where_alias(&mut self, node: Node<'t>) {
        let variable = node.part(Kind::Variable);
        if let Some(variable) = variable.and_then(|variable| variable.part(Kind::Identifier)) {
            self.type_variable(variable);
        }
        let head = node.part(Kind::ApplyType);
        let parameters = head.into_iter().flat_map(|head| head.parts());
        for parameter in parameters.filter(|part| part.k() == Kind::TypeArgument) {
            if let Some(variable) = parameter.part(Kind::TypeVariable) {
                self.type_variable(variable);
            }
        }
        self.type_names(node.part(Kind::WhereList));
    }

    // ---- values ----

    /// Declarations before this byte offset are unreliable at `at` due to parse errors.
    pub(crate) fn broken_before(&self, at: At) -> u32 {
        let next = self.broken.partition_point(|(from, _)| *from <= at.0);
        let last = next.checked_sub(1).map(|last| self.broken[last]);
        last.map_or(0, |(_, before)| before)
    }

    /// Opens an inference level for later generalization by [`Self::finish`].
    pub(crate) fn start(&mut self) -> Mark {
        self.table.level += 1;
        self.table.mark()
    }

    fn top_value(&mut self, node: Node<'t>) {
        let name = match node.k() {
            Kind::Value => single_name(node),
            Kind::Var => node.part(Kind::Identifier),
            _ => {
                let name = node.part(Kind::AnnotatedName);
                name.and_then(|name| name.part(Kind::Identifier))
            }
        };
        let id = name.and_then(|name| self.idents.get(&at(name).0)).copied();
        match id {
            Some(Id::Key(key)) if self.own.contains_key(&key) => drop(self.own_scheme(key)),
            // A lifted branch binding already has a local symbol. Read only
            // its surviving initializer; don't define the name a second time.
            Some(Id::Local(_))
                if name.is_some_and(|name| self.legacy_locals.contains(&at(name))) =>
            {
                if let Some(body) = node.field("body") {
                    self.alone(body);
                }
            }
            // The following value consumes its annotation.
            _ if matches!(node.k(), Kind::Annotation | Kind::DerivedMethod) => {}
            _ => self.alone(node),
        }
    }

    fn alone(&mut self, node: Node<'t>) {
        let mark = self.start();
        self.scoped(|reader| reader.statement(node));
        self.finish(&Ty::Unknown, mark, false);
    }

    /// Infer a file-local value's type on first use.
    fn own_scheme(&mut self, key: Key) -> Option<Scheme> {
        let own = self.own.get(&key)?.clone();
        match own.state {
            State::Read(scheme) => return Some(scheme),
            State::Reading(ty) => {
                return Some(Scheme::of(ty));
            }
            State::Waiting => {}
        }
        let budget = self.budget;
        budget.deeper(|| self.read_own(key, &own))
    }

    fn read_own(&mut self, key: Key, own: &Own<'t>) -> Scheme {
        let mark = self.start();
        let is_function = own.value.is_some_and(is_lambda);
        let place = Place {
            around: own.around.clone(),
            besides: (!is_function).then_some(key),
            ..Place::default()
        };
        let place = std::mem::replace(&mut self.place, place);
        let (ty, scheme) = match own.annotation {
            Some(node) => self.annotation(node),
            None => (self.fresh(), None),
        };
        let state = match &scheme {
            Some(scheme) => State::Read(scheme.clone()),
            None => State::Reading(ty.clone()),
        };
        self.set_state(key, state);
        let required = self.required(own);
        if let (Some(required), false) = (&required, is_function) {
            self.unify(&ty, required);
        }
        if let Some(body) = own.value.and_then(|value| value.field("body")) {
            self.expression(body, &ty);
        }
        let is_shared = scheme.is_none() && self.module.is_some() && !own.around.is_empty();
        let (scheme, is_open) = self.finish_value(&ty, mark, scheme);
        self.place = place;
        if is_shared {
            self.share(&scheme);
        }
        // Other files may instantiate the function at different types.
        if let (Some(required), true) = (&required, is_function) {
            let used = self.instance(&scheme);
            self.unify(&used, required);
        }
        self.set_scheme(key, scheme.clone());
        if is_open {
            self.table.values.push((key, is_shared));
        }
        scheme
    }

    pub(crate) fn read_scheme(&self, key: Key) -> Option<Scheme> {
        match &self.own.get(&key)?.state {
            State::Read(scheme) => Some(scheme.clone()),
            _ => None,
        }
    }

    pub(crate) fn set_scheme(&mut self, key: Key, scheme: Scheme) {
        self.set_state(key, State::Read(scheme));
    }

    /// Platform requirements apply only to top-level app values.
    fn required(&mut self, own: &Own<'t>) -> Option<Ty> {
        if !self.is_app || !own.around.is_empty() {
            return None;
        }
        let name = self.name(single_name(own.value?)?);
        let file = self.file;
        let Some(Answer::Required(ty)) = self.view.ask(Question::Required { file, name }) else {
            return None;
        };
        let (table, types) = (&mut self.table, &mut self.required);
        Some(ty.map(self.budget, &mut |ty| match ty {
            Ty::Variable(name) => {
                let ty = types.entry(*name).or_insert_with(|| table.fresh_outside());
                Some(ty.clone())
            }
            _ => None,
        }))
    }

    fn set_state(&mut self, key: Key, state: State) {
        if let Some(own) = self.own.get_mut(&key) {
            own.state = state;
        }
    }

    /// Record the inferred type of a top-level pattern binding.
    pub(crate) fn set_own_type(&mut self, key: Key, ty: Ty) {
        self.own.insert(
            key,
            Own {
                annotation: None,
                value: None,
                around: [].into(),
                state: State::Read(Scheme::of(ty)),
            },
        );
    }

    /// Returns the body's fixed type and the scheme visible to callers, unless derived.
    pub(crate) fn annotation(&mut self, node: Node<'t>) -> (Ty, Option<Scheme>) {
        let ty = node.parts().find(|part| part.is_type());
        let annotation = Lower::new(self.text, self.budget).annotation_of(node);
        let Some(annotation) = annotation else {
            return (self.fresh(), None);
        };
        // Top-level fields and tags already have project symbols.
        let is_known = self.is_defined(&annotation);
        if !is_known {
            self.define_annotation(&annotation);
        }
        // Preserve the identity of rigid variables from outer scopes.
        let first = self.rigids.len() as u32;
        self.type_names(ty);
        let scheme = self.scheme(&annotation);
        let outer = scheme.ty.map(self.budget, &mut |ty| match ty {
            Ty::Variable(name) => {
                let number = self.variable(*name)?;
                (number < first).then_some(Ty::Rigid(number))
            }
            _ => None,
        });
        for required in scheme.required.iter() {
            let number = self.variable(required.variable);
            let Some(number) = number.filter(|_| self.budget.spend(PART)) else {
                continue;
            };
            let required = Required {
                ty: self.fixed(&required.ty),
                ..required.clone()
            };
            self.rigids[number as usize].methods.push(required);
        }
        let ty = self.fixed(&scheme.ty);
        if annotation.ty == TypeCode::Any {
            return (self.fresh(), None);
        }
        let scheme = Scheme {
            ty: outer,
            required: scheme.required,
        };
        (ty, Some(scheme))
    }

    fn is_defined(&self, annotation: &Annotation) -> bool {
        fn first(code: &TypeCode) -> Option<&Ident> {
            match code {
                TypeCode::Record { fields, .. } => fields.first().map(|field| &field.name),
                TypeCode::Tags { tags, .. } => tags.first().map(|tag| &tag.name),
                TypeCode::Named { arguments, .. } | TypeCode::Tuple(arguments) => {
                    arguments.iter().find_map(first)
                }
                TypeCode::Function { parameters, result } => {
                    parameters.iter().find_map(first).or_else(|| first(result))
                }
                _ => None,
            }
        }
        let required = annotation
            .wheres
            .iter()
            .find_map(|required| match required {
                WhereCode::Method { name, .. } => Some(name),
                WhereCode::Alias { .. } => None,
            });
        let ident = first(&annotation.ty).or(required);
        ident.is_none_or(|ident| self.idents.contains_key(&ident.mark.start))
    }

    fn legacy_shadowed(&self, key: Key, name: Name, site: At) -> bool {
        // In `main =` followed by `local = ...`, the parser may take `local`
        // as the entire result of main and leave the assignment in an error.
        if let Some(rhs) = self.text[site.1 as usize..]
            .trim_start_matches([' ', '\t'])
            .strip_prefix('=')
            && !rhs.starts_with(['=', '>'])
            && let Some((_, indent)) = self.text[..site.0 as usize].rsplit_once('\n')
            && !indent.is_empty()
            && indent.trim().is_empty()
        {
            return true;
        }
        // The last parameter may parse as a bare variable before `->`.
        // Neither it nor its uses may fall through to a file declaration.
        if let Some(prefix) = self.split_prefix(site.1 as usize)
            && words(prefix.split_once("->").map_or(prefix, |(args, _)| args))
                .any(|(_, word)| Name::of(word) == name)
        {
            return true;
        }
        self.wildcard_keys.contains(&key) && self.legacy_binding_before(site)
    }

    fn legacy_binding_before(&self, site: At) -> bool {
        // Split arms look like file expressions. Check enclosing bindings up to
        // the file declaration, skipping deeper blocks and earlier sibling arms.
        let name = &self.text[crate::range(site)];
        let end = site.1 as usize;
        let rest = self.text[end..].split('\n').next().unwrap_or_default();
        let mut indent = usize::MAX;
        for line in self.text[..end + rest.len()].lines().rev() {
            if !self.budget.spend(1 + line.len() / 8) {
                return true;
            }
            let code = line.trim_start();
            let depth = line.len() - code.len();
            if depth > indent || code.is_empty() || code.starts_with('#') {
                continue;
            }
            let binds = |head: &str| {
                // Ignore literal patterns, but don't guess across a split
                // destructuring or a delimiter inside a quoted string.
                head.starts_with([')', ']', '}'])
                    || head.contains("\\\"")
                    || !head.matches('"').count().is_multiple_of(2)
                    || head
                        .split('"')
                        .step_by(2)
                        .any(|part| words(part).any(|(_, word)| word == name))
            };
            if let Some((head, _)) = code.split_once("->") {
                if let Some((_, args)) = head
                    .split_once('\\')
                    .filter(|(before, _)| !before.contains('"'))
                {
                    if binds(args) {
                        return true;
                    }
                } else if depth < indent && binds(head) {
                    return true;
                }
            }
            if depth == 0 {
                break;
            }
            if let Some((left, _)) = code.split_once('=').or_else(|| code.split_once("<-"))
                && binds(left)
            {
                return true;
            }
            indent = depth;
        }
        false
    }

    pub(crate) fn find_value(&mut self, name: Name, at: At) -> Option<Ty> {
        let answer = self.value_answer(name);
        if self.is_legacy
            && let Some(Answer::Value(ValueAnswer::Declared { key, .. })) = answer
            && self.legacy_shadowed(key, name, at)
        {
            self.say(at, Mention::Open);
            return None;
        }
        self.answered_at(answer, at)
    }

    fn value_answer(&self, name: Name) -> Option<Answer<'p>> {
        let file = self.file;
        self.ask_around(
            |around| Question::Value { file, around, name },
            |answer| match answer {
                Answer::Value(ValueAnswer::Declared { key, .. }) => Some(*key),
                _ => None,
            },
        )
    }

    /// Link the reference and instantiate the value's type for this use.
    pub(crate) fn answered_at(&mut self, answer: Option<Answer<'p>>, at: At) -> Option<Ty> {
        let (mention, scheme) = self.answered(answer);
        self.said.extend(mention.map(|mention| (at, mention)));
        scheme.map(|scheme| self.instance(&scheme))
    }

    pub(crate) fn answered(
        &mut self,
        answer: Option<Answer<'p>>,
    ) -> (Option<Mention>, Option<Scheme>) {
        let Some(Answer::Value(answer)) = answer else {
            return (None, None);
        };
        match answer {
            ValueAnswer::Outside => (Some(Mention::Outside), Some(Scheme::unknown())),
            ValueAnswer::Unknown => (Some(Mention::Open), None),
            ValueAnswer::Declared {
                key,
                is_builtin,
                scheme,
                ..
            } => {
                let scheme = scheme.or_else(|| self.own_scheme(key));
                let mention = match is_builtin {
                    true => Mention::Outside,
                    false => Mention::Refer(Id::Key(key)),
                };
                (Some(mention), Some(scheme.unwrap_or_else(Scheme::unknown)))
            }
        }
    }

    // ---- headers and imports ----

    fn header(&mut self, node: Node<'t>) {
        let kind = node.k();
        let mut end = 0;
        for part in node.descendants() {
            if part.start_byte() < end {
                continue;
            }
            if !self.budget.spend(1) {
                return;
            }
            match part.k() {
                Kind::TypedName | Kind::RequiresFor => {
                    end = part.end_byte();
                    self.scoped(|reader| {
                        for variable in part.parts() {
                            if variable.k() == Kind::TypeVariable && part.k() == Kind::RequiresFor {
                                reader.type_variable(variable);
                            }
                        }
                        reader.type_names(part.parts().filter(|part| part.is_type()).last());
                    });
                }
                // Names of files and systems.
                Kind::Targets => {
                    end = part.end_byte();
                }
                Kind::ExposedName if kind == Kind::ModuleHeader => {
                    end = part.end_byte();
                    let space = match part.part(Kind::Module) {
                        Some(_) => ProjectSpace::Type,
                        None => ProjectSpace::Value,
                    };
                    let question = Question::Export {
                        file: self.file,
                        space,
                        name: self.name(part),
                    };
                    let mention = match self.view.ask(question) {
                        Some(Answer::Export(key)) => Mention::Refer(Id::Key(key)),
                        _ => Mention::Open,
                    };
                    self.say(at(part), mention);
                }
                Kind::ProvidedNames | Kind::PlatformExposed if kind != Kind::AppHeader => {
                    end = part.end_byte();
                    for (name, at) in self.words(part) {
                        let question = Question::Exposed {
                            file: self.file,
                            name,
                        };
                        match Self::found(self.view.ask(question)) {
                            Named::Key { key, .. } => self.say(at, Mention::Refer(Id::Key(key))),
                            Named::Outside => self.say(at, Mention::Outside),
                            _ => self.say(at, Mention::Open),
                        }
                    }
                }
                Kind::ProvidedNames => {
                    end = part.end_byte();
                    for (name, at) in self.words(part) {
                        let word = self.text.get(at.0 as usize..at.1 as usize);
                        match word.is_some_and(|word| word.starts_with(char::is_uppercase)) {
                            true => drop(self.type_path(&[(name, at)], false)),
                            false => {
                                let answer = self.value_answer(name);
                                let (mention, _) = self.answered(answer);
                                self.said.extend(mention.map(|mention| (at, mention)));
                            }
                        }
                    }
                }
                Kind::Variable => {
                    end = part.end_byte();
                    self.path_value(part);
                }
                _ => {}
            }
        }
    }

    fn import(&mut self, node: Node<'t>, number: u32, import: &Import) {
        let question = Question::Import {
            file: self.file,
            number,
        };
        let Some(Answer::Import(answer)) = self.view.ask(question) else {
            return;
        };
        let path = node.parts().find(|part| {
            let kind = part.k();
            matches!(kind, Kind::ImportName | Kind::ImportPath)
        });
        let Some(path) = path else {
            return;
        };
        let words = self.path(path);
        let mut types = answer.types.iter().rev();
        let last = types.clone().next().copied();
        // The path ends with the module and the types in it.
        for (position, (_, at)) in words.iter().enumerate().rev() {
            let ty = types.next().copied();
            match (ty, position, &import.root) {
                (Some(ty), ..) => self.say_type(ty, *at),
                (None, 0, Root::Shorthand(_)) => match answer.shorthand {
                    Some(key) => self.say(*at, Mention::Refer(Id::Key(key))),
                    None => self.say(*at, Mention::Open),
                },
                // A directory.
                _ => self.say(*at, Mention::Outside),
            }
        }
        let alias = node.parts().find(|part| part.k() == Kind::Module);
        if let (Some(alias), Some(last)) = (alias, last) {
            self.say_type(last, at(alias));
        }
        let Some(exposing) = node.part(Kind::Exposing) else {
            return;
        };
        for name in exposing.parts() {
            if !self.budget.spend(1) {
                return;
            }
            let (word, at) = (self.name(name), at(name));
            let is_type = name.part(Kind::Module).is_some();
            let question = match (last, is_type) {
                (Some(TypeAnswer::Declared { key, .. }), true) => Question::InnerType {
                    of: key,
                    name: word,
                    module: (import.dotted.is_some() && import.nested.is_empty())
                        .then_some((self.file, import.name)),
                },
                (Some(TypeAnswer::Declared { key, .. }), false) => Question::Member {
                    of: key,
                    name: word,
                },
                (Some(TypeAnswer::Unknown), _) => {
                    let Some(path) = import.dotted_path(self.budget) else {
                        self.say(at, Mention::Open);
                        continue;
                    };
                    let file = self.file;
                    let path = path.chain([word]).collect();
                    match is_type {
                        true => Question::DottedType { file, path },
                        false => Question::DottedValue { file, path },
                    }
                }
                (Some(TypeAnswer::Outside), _) => {
                    self.say(at, Mention::Outside);
                    continue;
                }
                _ => {
                    self.say(at, Mention::Open);
                    continue;
                }
            };
            match self.view.ask(question) {
                Some(Answer::Type(ty)) => self.say_type(ty, at),
                Some(Answer::Value(ValueAnswer::Declared {
                    key,
                    is_builtin: false,
                    ..
                })) => self.say(at, Mention::Refer(Id::Key(key))),
                Some(Answer::Value(ValueAnswer::Unknown)) | None => self.say(at, Mention::Open),
                _ => self.say(at, Mention::Outside),
            }
        }
    }

    fn say_type(&mut self, ty: TypeAnswer, at: At) {
        self.say(
            at,
            match ty {
                TypeAnswer::Declared {
                    key,
                    is_builtin: false,
                    ..
                } => Mention::Refer(Id::Key(key)),
                TypeAnswer::Declared { .. } | TypeAnswer::Outside => Mention::Outside,
                TypeAnswer::Unknown => Mention::Open,
            },
        );
    }
}

impl Scope for Reader<'_, '_, '_> {
    fn budget(&self) -> &Budget {
        self.budget
    }

    fn id(&self, ident: &Ident) -> Option<Id> {
        self.idents.get(&ident.mark.start).copied()
    }

    fn named(&self, path: &[Name], arguments: Vec<Ty>) -> Ty {
        let Some((first, others)) = path.split_first() else {
            return Ty::Unknown;
        };
        let mut found = self.first_type(*first, others.is_empty());
        let module = (others.len() == 1).then_some(*first);
        for name in others {
            found = self.inner_type(found, *name, module);
        }
        self.type_of(found, arguments)
    }

    fn where_set(&self, path: &[Name]) -> Option<WhereSet> {
        let question = Question::Where {
            file: self.file,
            around: self.place.around.last().copied(),
            path: path.into(),
        };
        match self.view.ask(question)? {
            Answer::Where(set) => Some(set),
            _ => None,
        }
    }
}

fn legacy_application(node: Node<'_>, text: &str) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let before = text[..node.start_byte()].trim_end();
    let variable = parent.k() == Kind::Variable && parent.byte_range() == node.byte_range();
    if before.ends_with("|>") {
        return variable;
    }
    let assigned = before
        .strip_suffix('=')
        .is_some_and(|left| !left.ends_with(['=', '!', '<', '>', ':']));
    if !(assigned || variable && before.ends_with("->")) {
        return false;
    }
    if !variable {
        let branch = parent
            .parent()
            .filter(|branch| branch.k() == Kind::MatchBranch);
        let error = branch.and_then(|branch| branch.part(Kind::Error));
        if parent.k() != Kind::NamePattern
            || !error.is_some_and(|error| error.text(text).contains('\\'))
        {
            return false;
        }
    }
    let after = &text[node.end_byte()..];
    let arg = after.trim_start_matches([' ', '\t']);
    if !after.starts_with([' ', '\t'])
        || matches!(arg.split_whitespace().next(), Some("is" | "then" | "else"))
    {
        return false;
    }
    arg.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '(' | '[' | '{' | '"' | '\\'))
}

fn value_kind(value: &Value, is_member: bool) -> SymbolKind {
    let parameters = value
        .annotation
        .as_ref()
        .map(|annotation| &annotation.ty)
        .and_then(|ty| match ty {
            TypeCode::Function { parameters, .. } => Some(parameters.len()),
            _ => None,
        });
    match (is_member, value.is_function, parameters) {
        (_, false, _) => SymbolKind::Constant,
        (false, true, _) => SymbolKind::Function,
        (true, true, Some(0)) => SymbolKind::StaticMethod,
        (true, true, _) => SymbolKind::Method,
    }
}

pub(crate) fn tag_at(node: Node<'_>, text: &str) -> At {
    let range = tag_name(node, text);
    (range.start as u32, range.end as u32)
}
