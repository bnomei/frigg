//! Lower TypeScript syntax into [`FileIr`], resolving unit-local bindings and recording
//! control-flow facts for later narrowing without consulting other files.

use std::ops::Range;

use frigg_scip::Name;
use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::config::{module_name, template_name};
use crate::gaps::Gaps;
use crate::ir::{
    Binding, Context, Decl, DeclKind, Export, Expr, Fact, FileIr, Flow, Imported, Jsx, Keyword,
    Local, Meaning, Mention, Mentioned, Module, ModuleKind, NONE, Names, Own, Part, Span, Type,
    Unit, WORDS, flags, name_bit, some,
};
use crate::syntax::{Dialect, Kind, Parsed, has_token, parse, text_of, words};

/// Return `None` if the parser cannot recover a usable tree.
pub(crate) fn read_file<'a>(path: &'a str, text: &'a str) -> Option<FileIr<'a>> {
    let dialect = Dialect::of(path);
    let is_declaration =
        path.ends_with(".d.ts") || path.ends_with(".d.mts") || path.ends_with(".d.cts");
    let Parsed { tree, deep, gaps } = parse(dialect, text)?;
    let left_out = deep.iter().flat_map(|part| words(text, part.clone()));
    let left_out = left_out.collect::<Vec<_>>();
    let mut hidden = left_out.iter().map(|word| Name::of(&text[word.clone()]));
    let mut hidden = hidden.by_ref().collect::<FxHashSet<_>>();
    hidden.extend(gaps.places.iter().flat_map(|gap| lost_names(text, gap)));
    let mut lowerer = Lowerer {
        path,
        text,
        kinds: dialect.kinds(),
        is_declaration,
        modules: Vec::new(),
        specifiers: Vec::new(),
        mentions: Vec::new(),
        declared: FxHashSet::default(),
        imported: FxHashMap::default(),
        functions: FxHashMap::default(),
        given: Vec::new(),
        function_assignments: Vec::new(),
        module_calls: Vec::new(),
        awaited_assignments: Vec::new(),
        module_writes: FxHashSet::default(),
        constants: FxHashMap::default(),
        module: 0,
        unit: Unit::default(),
        texts: vec![""],
        inferred: Vec::new(),
        scopes: Vec::new(),
        names: FxHashMap::default(),
        pending: Vec::new(),
        results: Vec::new(),
        yields: Vec::new(),
        walk: Walk::default(),
        assigned: Vec::new(),
        jumps: Vec::new(),
        last_subject: (NONE, 0),
        last_call: NONE,
        is_in_decorator: false,
        left_out: deep.iter().map(|part| part.start).collect(),
        gaps,
        privates: FxHashMap::default(),
        hidden,
    };
    lowerer.add_module(ModuleKind::Script, "");
    lowerer.module_statements(tree.root_node());
    let gaps = lowerer.gaps.places.iter();
    let broken = gaps.flat_map(|gap| words(text, gap.clone()));
    let unread = left_out.into_iter().chain(broken);
    let unread = unread.collect::<Vec<_>>();
    for word in unread {
        lowerer.mention(span(word.start, word.end), Mention::Unknown);
    }
    lowerer.mention_rest(tree.root_node());
    // `Menu.Item = Item` gives a function another member.
    for (object, member) in &lowerer.given {
        if lowerer.functions.contains_key(object) {
            lowerer.declared.insert(*member);
        }
    }
    let sorted = |names: &FxHashSet<Name>| {
        let mut names = names.iter().copied().collect::<Vec<_>>();
        names.sort_unstable();
        names
    };
    let declared = sorted(&lowerer.declared);
    let lost = sorted(&lowerer.hidden);
    let modules = &mut lowerer.modules;
    let is_module = modules[0].names.kind == ModuleKind::Module;
    // A gap may contain another declaration that merges with a visible one.
    let units = modules.iter_mut().flat_map(|module| &mut module.units);
    for decl in units.flat_map(|unit| &mut unit.decls) {
        let can_go_on = matches!(
            decl.kind,
            DeclKind::Class | DeclKind::Interface | DeclKind::Enum | DeclKind::Namespace
        );
        if can_go_on && lowerer.hidden.contains(&decl.name) {
            decl.flags |= flags::BROKEN;
        }
        // A module function is writable from any unit. Script globals and
        // namespace members can also be replaced outside this file.
        if decl.kind == DeclKind::Function && !decl.has(flags::LOCAL | flags::EXPRESSION) {
            if !is_module || decl.parent != NONE {
                decl.flags |= flags::DYNAMIC_FUNCTION;
            }
            if lowerer.module_writes.contains(&decl.name) || lowerer.hidden.contains(&decl.name) {
                decl.flags |= flags::REASSIGNED;
            }
        }
    }
    read_pragmas(text, &mut modules[0].names);
    for (number, module) in (0..).zip(modules) {
        module.names.locals.sort_by_key(|(name, _)| *name);
        // A later import or export can make the whole file a module. Restrict
        // script globals to `.d.ts`: moduleDetection can force `.ts` into a module.
        if (module.names.kind == ModuleKind::Script && path.ends_with(".d.ts"))
            || (module.names.kind == ModuleKind::Global && is_module)
        {
            module.names.ambient_vars.sort_unstable();
        } else {
            module.names.ambient_vars.clear();
        }
        module.names.exports.sort_by_key(|(name, _)| *name);
        // Imported aliases affect other files only when re-exported.
        for (_, export) in &module.names.exports {
            if let Export::Local(name) = export
                && let Some(own) = lowerer.imported.get(&(number, *name))
            {
                module.names.renamed.push((*name, own.clone()));
            }
        }
    }
    if is_module && lowerer.gaps.places.is_empty() && lowerer.left_out.is_empty() {
        if !lowerer.function_assignments.is_empty() {
            lowerer.function_properties();
        }
    } else {
        // A script global or omitted code can expose or mutate the receiver.
        lowerer.module_calls.clear();
        lowerer.awaited_assignments.clear();
    }
    let mut mentions = lowerer.mentions;
    mentions.sort_by_key(|mention| mention.span);
    Some(FileIr {
        modules: lowerer.modules,
        mentions,
        module_calls: lowerer.module_calls,
        awaited_assignments: lowerer.awaited_assignments,
        declared,
        lost,
    })
}

/// Use an empty case list to signal omitted values rather than copying a large list per case.
fn case_of(subject: u32, values: &[u32], is_one: bool) -> Fact {
    let most = if is_one { 64 } else { 256 };
    let values = if values.len() > most { &[] } else { values };
    Fact::Case {
        subject,
        values: values.into(),
        is_one,
    }
}

/// Names that a gap could declare or set.
fn lost_names(text: &str, gap: &Range<usize>) -> impl Iterator<Item = Name> {
    let bytes = text.as_bytes();
    let words = words(text, gap.clone()).into_iter().filter(|word| {
        // Neither side of `a.b` declares a binding.
        let before = &bytes[..word.start];
        bytes.get(word.end) != Some(&b'.') && (!before.ends_with(b".") || before.ends_with(b"..."))
    });
    words.map(|word| Name::of(&text[word]))
}

fn read_pragmas(text: &str, names: &mut Names) {
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    loop {
        let line_end = rest.find('\n').unwrap_or(rest.len());
        if rest.starts_with("//") || rest.starts_with("#!") {
            rest = rest[line_end..].trim_start();
            continue;
        }
        let Some((comment, after)) = rest
            .strip_prefix("/*")
            .and_then(|rest| rest.split_once("*/"))
        else {
            return;
        };
        let mut words = comment.split_whitespace();
        while let Some(word) = words.next() {
            match word {
                "@jsxImportSource" => {
                    if let Some(source) = words.next() {
                        names.jsx = Jsx::Module(names.specifiers.len() as u32);
                        names.specifiers.push(jsx_module(source).into());
                    }
                }
                "@jsx" if names.jsx == Jsx::Settings => {
                    if let Some(factory) = words.next() {
                        names.jsx = Jsx::Factory(factory_name(factory));
                    }
                }
                _ => {}
            }
        }
        rest = after.trim_start();
    }
}

/// JSX runtime module for a `jsxImportSource` pragma.
pub(crate) fn jsx_module(source: &str) -> String {
    format!("{}/jsx-runtime", source.trim_end_matches('/'))
}

/// Root binding of a JSX factory such as `React.createElement`.
pub(crate) fn factory_name(factory: &str) -> Name {
    Name::of(factory.split('.').next().unwrap_or(factory))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    /// The top of a module. Its names are in [`Names::locals`].
    Module,
    Function,
    /// Function body, the hoisting scope for `var`.
    Body,
    Block,
    Namespace,
}

#[derive(Debug)]
struct Scope {
    parent: u32,
    kind: ScopeKind,
    /// Enclosing namespace declaration.
    decl: u32,
    members: Vec<u32>,
    /// A parse gap may hide declarations in this scope.
    is_broken: bool,
}

/// First binding per meaning (value, type, namespace) and endpoints of the declaration chain.
#[derive(Debug, Clone, Copy)]
struct Slot {
    by_meaning: [u32; 3],
    first: u32,
    last: u32,
    /// A `const` conflicts with another value binding in this scope.
    is_double: bool,
}

#[derive(Debug, Clone, Copy)]
enum Pending {
    Expr(u32),
    Type(u32),
    Mention(u32),
}

/// Lexical and control-flow context while lowering a node.
#[derive(Debug, Clone, Copy)]
struct Walk {
    scope: u32,
    parent: u32,
    flow: u32,
    /// Owner of `this`: a class member, function or class for static blocks.
    this: u32,
    /// The class or interface whose `this` type it is.
    this_type: u32,
    /// Function collecting returns and yields.
    function: u32,
    is_local: bool,
    is_const: bool,
    is_ambient: bool,
    /// Scope and enclosing declaration for `infer X` in a conditional type.
    infers: (u32, u32),
}

impl Default for Walk {
    fn default() -> Self {
        Self {
            scope: 0,
            parent: NONE,
            flow: NONE,
            this: NONE,
            this_type: NONE,
            function: NONE,
            is_local: false,
            is_const: false,
            is_ambient: false,
            infers: (0, NONE),
        }
    }
}

/// Bound the assignments retained for inference of unannotated variables.
const MAX_ASSIGNED: usize = 16;

/// A `break` or `continue`.
#[derive(Debug, Clone, Copy)]
struct Jump {
    is_continue: bool,
    /// Index of the written label mention, left open until its statement catches it.
    label: Option<usize>,
    flow: u32,
}

/// Binding mode for destructuring patterns.
#[derive(Debug, Clone, Copy)]
enum Target {
    /// Declare bindings with the given flags and scope.
    Declare(u32, u32),
    /// Assign to existing bindings.
    Assign,
}

struct Lowerer<'a> {
    path: &'a str,
    text: &'a str,
    kinds: &'static [Kind],
    is_declaration: bool,
    modules: Vec<Module<'a>>,
    /// Numbers of module specifiers for each module.
    specifiers: Vec<FxHashMap<&'a str, u32>>,
    mentions: Vec<Mentioned>,
    declared: FxHashSet<Name>,
    /// Original names keyed by module and local import alias.
    imported: FxHashMap<(u32, Name), Own>,
    /// Match possible functions with `given`. For a direct module `const f = () => ...`,
    /// also keep its exact unit and declaration; a name alone cannot prove ownership.
    functions: FxHashMap<Name, Option<(u32, u32)>>,
    given: Vec<(Name, Name)>,
    /// Receiver mention, owner and property of a standalone `f.key = function ...`.
    function_assignments: Vec<(usize, Name, Name)>,
    module_calls: Vec<(u32, u32)>,
    awaited_assignments: Vec<(u32, u32, u32)>,
    module_writes: FxHashSet<Name>,
    /// Name mask per constant initializer, used for aliased conditions.
    constants: FxHashMap<Name, u64>,
    module: u32,
    unit: Unit,
    /// Source spellings indexed by declaration number.
    texts: Vec<&'a str>,
    /// `infer` bindings in the current conditional type.
    inferred: Vec<u32>,
    scopes: Vec<Scope>,
    names: FxHashMap<(u32, Name), Slot>,
    /// References awaiting declarations later in the same unit.
    pending: Vec<(Pending, u32, Meaning)>,
    results: Vec<(u32, u32)>,
    yields: Vec<(u32, u32)>,
    walk: Walk,
    /// Name mask per assignment, in traversal order.
    assigned: Vec<u64>,
    /// Pending `break` and `continue` edges.
    jumps: Vec<Jump>,
    /// Most recent switch subject and its name mask.
    last_subject: (u32, u64),
    /// Call ending the preceding statement, if any.
    last_call: u32,
    is_in_decorator: bool,
    /// Start offsets of subtrees omitted at the depth limit.
    left_out: FxHashSet<usize>,
    /// Parse gaps in source order.
    gaps: Gaps,
    /// Class-specific bindings for `#name` in enclosing classes.
    privates: FxHashMap<Name, Name>,
    /// Names that skipped regions may declare or assign, invalidating other lookups.
    hidden: FxHashSet<Name>,
}

fn span(start: usize, end: usize) -> Span {
    Span {
        start: start as u32,
        end: end as u32,
    }
}

fn span_of(node: Node<'_>) -> Span {
    span(node.start_byte(), node.end_byte())
}

impl<'a> Lowerer<'a> {
    fn k(&self, node: Node<'_>) -> Kind {
        let kind = self.kinds.get(usize::from(node.kind_id()));
        let kind = kind.copied().unwrap_or(Kind::Other);
        if kind == Kind::Number && self.left_out.contains(&node.start_byte()) {
            return Kind::Other;
        }
        kind
    }

    fn text(&self, node: Node<'_>) -> &'a str {
        text_of(node, self.text)
    }

    fn is_hidden(&self, name: &str) -> bool {
        !self.hidden.is_empty() && self.hidden.contains(&Name::of(name))
    }

    /// Preserve unclassified names as unresolved mentions.
    fn mention_rest(&mut self, root: Node<'_>) {
        let known = self.mentions.iter().map(|mention| mention.span.start);
        let known = known.collect::<FxHashSet<_>>();
        let mut around = vec![root.children()];
        while let Some(children) = around.last_mut() {
            let Some(node) = children.next() else {
                around.pop();
                continue;
            };
            let kind = self.k(node);
            let is_name = matches!(
                kind,
                Kind::Identifier
                    | Kind::PropertyIdentifier
                    | Kind::PrivateIdentifier
                    | Kind::TypeIdentifier
                    | Kind::ShorthandProperty
                    | Kind::ShorthandPattern
            );
            if is_name && !known.contains(&span_of(node).start) && !self.text(node).ends_with(')') {
                self.mention(span_of(node), Mention::Unknown);
            }
            around.push(node.children());
        }
    }

    fn parts<'t>(&self, node: Node<'t>) -> impl Iterator<Item = Node<'t>> + use<'t> {
        node.named_children().filter(|child| !child.is_extra())
    }

    fn part<'t>(&self, node: Node<'t>, kind: Kind) -> Option<Node<'t>> {
        node.children().find(|child| self.k(*child) == kind)
    }

    // Gaps.

    fn gaps_in(&self, node: Node<'_>) -> &[Range<usize>] {
        // The root begins with the first statement.
        let place = match self.k(node) {
            Kind::Program => 0..self.text.len(),
            _ => node.byte_range(),
        };
        let gaps = &self.gaps.places[..];
        let start = gaps.partition_point(|gap| gap.start < place.start);
        let count = gaps[start..].partition_point(|gap| gap.end <= place.end);
        &gaps[start..start + count]
    }

    /// Check for gaps in the node itself, excluding those inside its children.
    fn has_gap(&self, node: Node<'_>) -> bool {
        let gaps = self.gaps_in(node);
        let (Some(first), Some(last)) = (gaps.first(), gaps.last()) else {
            return false;
        };
        let open = self.gaps.open.partition_point(|start| *start < first.start);
        if self
            .gaps
            .open
            .get(open)
            .is_some_and(|start| *start <= last.start)
        {
            return true;
        }
        let mut inside = 0;
        for part in self.parts(node) {
            if gaps[inside..]
                .first()
                .is_some_and(|gap| gap.start < part.start_byte())
            {
                return true;
            }
            inside += gaps[inside..].partition_point(|gap| gap.start < part.end_byte());
        }
        inside < gaps.len()
    }

    /// Mark declarations whose body may contain unparsed members.
    fn check_members(&mut self, decl: u32, body: Node<'_>) {
        if self.has_gap(body) {
            self.decl(decl).flags |= flags::BROKEN;
        }
    }

    // Modules and units.

    fn add_module(&mut self, kind: ModuleKind, name: &'a str) -> u32 {
        let mut names = Names::new(kind, name);
        names.is_declaration = self.is_declaration || kind != ModuleKind::Script;
        self.modules.push(Module {
            names,
            units: Vec::new(),
            texts: Vec::new(),
        });
        self.specifiers.push(FxHashMap::default());
        self.modules.len() as u32 - 1
    }

    fn names(&mut self) -> &mut Names {
        &mut self.modules[self.module as usize].names
    }

    fn specifier(&mut self, text: &'a str) -> u32 {
        let all = &mut self.specifiers[self.module as usize];
        if let Some(number) = all.get(text) {
            return *number;
        }
        let number = all.len() as u32;
        all.insert(text, number);
        self.names().specifiers.push(text.into());
        number
    }

    fn specifier_name(&self, number: u32) -> Name {
        let names = &self.modules[self.module as usize].names;
        Name::of(&names.specifiers[number as usize])
    }

    /// Intern the module specifier and record a reference at its source span.
    fn module_specifier(&mut self, node: Node<'_>) -> Option<u32> {
        let (text, span) = self.string(node)?;
        let number = self.specifier(text);
        self.mention(span, Mention::Module(number));
        Some(number)
    }

    fn unit_number(&self) -> u32 {
        self.modules[self.module as usize].units.len() as u32
    }

    /// Assignment and sequence expressions can lower to the same value as their
    /// last operand. Accept only a directly written function, not a possible alias.
    fn direct_function(&self, node: Option<Node<'_>>, value: u32) -> bool {
        let Expr::Declared(index) = self.unit.exprs[value as usize] else {
            return false;
        };
        node.is_some_and(|node| {
            matches!(self.k(node), Kind::FunctionExpression | Kind::ArrowFunction)
        }) && !self.unit.decls[index as usize].has(flags::DYNAMIC_FUNCTION | flags::GENERATOR)
    }

    /// Attach only names to the owner's unit. The function expression keeps its
    /// own scope and body in the assignment unit, not in the owner's signature.
    fn function_properties(&mut self) {
        let module = &mut self.modules[0];
        let mut receivers = FxHashSet::default();
        let mut unique = FxHashMap::default();
        for &(index, owner, name) in &self.function_assignments {
            receivers.insert(index);
            unique
                .entry((owner, name))
                .and_modify(|once| *once = false)
                .or_insert(true);
        }
        // Bare calls and read-only receivers are distinct mentions. Any other
        // use may alias the object, write through it, or delete a property.
        for (index, mention) in self.mentions.iter().enumerate() {
            if mention.module != 0 || receivers.contains(&index) {
                continue;
            }
            let expr = match mention.what {
                Mention::Value(expr) | Mention::Callee { expr, .. } => expr,
                _ => continue,
            };
            if let Expr::Name { binding, .. } =
                module.units[mention.unit as usize].exprs[expr as usize]
                && binding.local == NONE
            {
                if binding.name == WORDS.eval {
                    return;
                }
                if matches!(mention.what, Mention::Value(_)) {
                    self.module_writes.insert(binding.name);
                }
            }
        }
        let mut properties = FxHashMap::<u32, Vec<u32>>::default();
        for &(index, owner, name) in &self.function_assignments {
            let [(_, Local::Decl { unit, decl })] = *module.names.locals_of(owner) else {
                continue;
            };
            let key = &mut self.mentions[index + 1];
            if !unique[&(owner, name)] || self.module_writes.contains(&owner) || unit >= key.unit {
                continue;
            }
            let source = &mut module.units[unit as usize];
            let function = &source.decls[decl as usize];
            if !function.is_stable_function()
                && self.functions.get(&owner) != Some(&Some((unit, decl)))
            {
                continue;
            }
            let number = source.decls.len() as u32;
            source.decls.push(Decl::new(
                DeclKind::Function,
                flags::NAMED | flags::STATIC,
                name,
                decl,
            ));
            module.texts[unit as usize].push(&self.text[key.span.range()]);
            properties.entry(unit).or_default().push(number);
            key.unit = unit;
            key.what = Mention::Declaration(number);
        }
        for (unit, numbers) in properties {
            module.units[unit as usize].function_properties = numbers.into();
        }
    }

    fn module_statements(&mut self, body: Node<'_>) {
        self.names().is_broken = self.has_gap(body);
        for statement in body.children() {
            if !statement.is_named() || statement.is_extra() {
                continue;
            }
            if self.scopes.is_empty() {
                self.scopes.push(Scope {
                    parent: NONE,
                    kind: ScopeKind::Module,
                    decl: NONE,
                    members: Vec::new(),
                    is_broken: false,
                });
            }
            self.walk = Walk {
                is_ambient: self.modules[self.module as usize].names.is_declaration,
                ..Walk::default()
            };
            self.statement(statement);
            // Group statements without declarations to avoid allocating a unit per statement.
            if self.unit.decls.len() > 1 || self.unit.exprs.len() > 1_000 {
                self.finish_unit();
            }
        }
        self.finish_unit();
    }

    fn finish_unit(&mut self) {
        let mut uses = FxHashMap::<u32, usize>::default();
        let mut has_eval = false;
        for &(what, scope, meaning) in &self.pending {
            let name = match what {
                Pending::Expr(number) => match &self.unit.exprs[number as usize] {
                    Expr::Name { binding, .. } => {
                        has_eval |= binding.name == WORDS.eval;
                        binding.name
                    }
                    _ => continue,
                },
                Pending::Type(number) => match &self.unit.types[number as usize] {
                    Type::Name(binding) => binding.name,
                    _ => continue,
                },
                Pending::Mention(number) => match &self.mentions[number as usize].what {
                    Mention::Binding(binding) => binding.name,
                    _ => continue,
                },
            };
            let Some((local, within)) = self.look_up(name, scope, meaning) else {
                match what {
                    Pending::Expr(number) => self.unit.exprs[number as usize] = Expr::Lost,
                    Pending::Type(number) => self.unit.types[number as usize] = Type::Lost,
                    Pending::Mention(number) => {
                        self.mentions[number as usize].what = Mention::Unknown;
                    }
                }
                continue;
            };
            let found = Binding {
                name,
                local,
                within,
            };
            match what {
                Pending::Expr(number) => {
                    if self.unit.decls[local as usize].has(flags::DIRECT_INIT) {
                        *uses.entry(local).or_default() += 1;
                    }
                    if let Expr::Name { binding, .. } = &mut self.unit.exprs[number as usize] {
                        *binding = found;
                    }
                }
                Pending::Type(number) => {
                    if let Type::Name(binding) = &mut self.unit.types[number as usize] {
                        *binding = found;
                    }
                }
                Pending::Mention(number) => {
                    self.mentions[number as usize].what = Mention::Binding(found);
                }
            }
        }
        self.pending.clear();
        // Direct eval can replace a `let` without a visible assignment in this unit.
        if has_eval {
            for &local in uses.keys() {
                let decl = self.decl(local);
                if !decl.has(flags::CONST) {
                    decl.flags |= flags::REASSIGNED;
                }
            }
        }
        // A write can precede a hoisted function declaration or capture a `let`
        // declared after the writing closure. Check again after binding.
        for flow in &self.unit.flows {
            if let Fact::Assigned { target, .. } = flow.fact
                && let Expr::Name { binding, .. } = self.unit.exprs[target as usize]
            {
                if binding.local == NONE {
                    self.module_writes.insert(binding.name);
                } else if let decl = &mut self.unit.decls[binding.local as usize]
                    && (decl.kind == DeclKind::Function || decl.has(flags::DIRECT_INIT))
                {
                    decl.flags |= flags::REASSIGNED;
                }
            }
        }
        for (mut all, is_yield) in [
            (std::mem::take(&mut self.results), false),
            (std::mem::take(&mut self.yields), true),
        ] {
            all.sort_by_key(|(function, _)| *function);
            for own in all.chunk_by(|(one, _), (other, _)| one == other) {
                let values = own.iter().map(|(_, value)| *value).collect();
                let decl = self.decl(own[0].0);
                *(if is_yield {
                    &mut decl.yields
                } else {
                    &mut decl.results
                }) = values;
            }
        }
        // Only these local values can be named by calls in a different file. Check
        // after binding so a shadowed or conflicting name cannot supply the target.
        for index in 1..self.unit.decls.len() {
            // `return convert` can expose the function itself, without an object
            // property. Keep its identity even if the factory has a return type.
            let factory = &self.unit.decls[index];
            if !has_eval
                && factory.is_stable_function()
                && !factory.has(flags::ASYNC | flags::ENDS)
                && let [result] = *factory.results
                && let Expr::Name { binding, .. } = self.unit.exprs[result as usize]
                && let callback = &self.unit.decls[binding.local as usize]
                && callback.parent == index as u32
                && callback.is_stable_function()
            {
                self.decl(binding.local).flags |= flags::RETURNED_FUNCTION;
                self.decl(index as u32).flags |= flags::RETURNS_CALLBACK;
                continue;
            }
            let property = &self.unit.decls[index];
            if property.has(flags::BINDING_PROPERTY)
                && self.unit.decls[property.parent as usize].has(flags::RETURNED)
                && let Expr::Name { binding, .. } = self.unit.exprs[property.value as usize]
                && let Some(local) = some(binding.local)
                && let value = &self.unit.decls[local as usize]
                && let factory = self.unit.decls[property.parent as usize].parent
                && value.parent == factory
                && (value.is_stable_function()
                    || (value.kind == DeclKind::Variable
                        && value.has(flags::CONST)
                        && !value.has(flags::REASSIGNED)
                        && value.first == NONE
                        && value.next == NONE))
            {
                let (candidate, flag) = if value.has(flags::DIRECT_INIT)
                    && let Expr::Call {
                        callee, arguments, ..
                    } = &self.unit.exprs[value.value as usize]
                    && let Expr::Name { binding, .. } = self.unit.exprs[*callee as usize]
                    && binding.local == NONE
                    && let [first, _] = arguments[..]
                {
                    (first, flags::RETURNED_WRAPPER)
                } else {
                    (value.value, flags::RETURNED_FUNCTION)
                };
                if value.kind == DeclKind::Function
                    || matches!(self.unit.exprs[candidate as usize], Expr::Declared(function)
                        if self.unit.decls[function as usize].has(flags::ARROW))
                {
                    self.decl(local).flags |= flag;
                } else if value.has(flags::DIRECT_INIT)
                    && let Expr::Picked {
                        source,
                        default: NONE,
                        ..
                    } = self.unit.exprs[value.value as usize]
                    && matches!(self.unit.exprs[source as usize], Expr::Call { .. })
                {
                    self.decl(local).flags |= flags::RETURNED_PICK;
                } else if uses.get(&local) == Some(&1)
                    && matches!(self.unit.exprs[value.value as usize], Expr::Call { .. })
                {
                    // `const inner = make(); return { inner }` has no other alias.
                    self.decl(local).flags |= flags::RETURNED;
                } else {
                    continue;
                }
                let owner = &self.unit.decls[factory as usize];
                if owner.ty != NONE
                    && owner.results.len() == 1
                    && (owner.is_stable_function()
                        || self.unit.decls[owner.parent as usize].has(flags::CONST))
                    && !owner.has(flags::BROKEN | flags::ENDS | flags::ASYNC | flags::GENERATOR)
                {
                    self.decl(factory).flags |= flags::RETURNS_CALLBACK;
                }
            }
        }
        self.scopes.clear();
        self.names.clear();
        self.constants.clear();
        self.last_subject = (NONE, 0);
        let mut unit = std::mem::take(&mut self.unit);
        unit.decls.shrink_to_fit();
        unit.types.shrink_to_fit();
        unit.exprs.shrink_to_fit();
        unit.contexts.shrink_to_fit();
        unit.flows.shrink_to_fit();
        let mut texts = std::mem::replace(&mut self.texts, vec![""]);
        texts.shrink_to_fit();
        let module = &mut self.modules[self.module as usize];
        module.units.push(unit);
        module.texts.push(texts);
    }

    /// Defer namespace lookup because declarations may merge across units.
    /// `None` indicates a possible hidden declaration or conflicting value bindings.
    fn look_up(&self, name: Name, mut scope: u32, meaning: Meaning) -> Option<(u32, u32)> {
        let mut steps = 0;
        while let Some(at) = some(scope) {
            let around = &self.scopes[at as usize];
            match around.kind {
                ScopeKind::Module => break,
                ScopeKind::Namespace => return Some((NONE, around.decl)),
                ScopeKind::Function | ScopeKind::Body | ScopeKind::Block => {}
            }
            if let Some(slot) = self.names.get(&(at, name)) {
                if slot.is_double && meaning.overlaps(Meaning::VALUE) {
                    return None;
                }
                for (bit, decl) in slot.by_meaning.iter().enumerate() {
                    if meaning.overlaps(Meaning(1 << bit))
                        && let Some(decl) = some(*decl)
                    {
                        return Some((decl, NONE));
                    }
                }
            }
            if around.is_broken {
                return None;
            }
            scope = around.parent;
            steps += 1;
            debug_assert!(steps < 100_000, "scopes have no cycles");
        }
        Some((NONE, NONE))
    }

    // Unit tables and flow facts.

    fn mention(&mut self, span: Span, what: Mention) {
        let (module, unit) = (self.module, self.unit_number());
        self.mentions.push(Mentioned {
            span,
            module,
            unit,
            what,
        });
    }

    fn add_expr(&mut self, expr: Expr) -> u32 {
        self.unit.exprs.push(expr);
        self.unit.exprs.len() as u32 - 1
    }

    fn add_type(&mut self, ty: Type) -> u32 {
        self.unit.types.push(ty);
        self.unit.types.len() as u32 - 1
    }

    fn add_context(&mut self, context: Context) -> u32 {
        self.unit.contexts.push(context);
        self.unit.contexts.len() as u32 - 1
    }

    fn object_context(&mut self, context: u32, object: u32) -> u32 {
        let context = match some(context) {
            Some(context) => self.add_context(Context::Object { context, object }),
            None => NONE,
        };
        self.decl(object).context = context;
        context
    }

    fn typed_context(&mut self, ty: u32) -> u32 {
        match some(ty) {
            Some(ty) => self.add_context(Context::Type(ty)),
            None => NONE,
        }
    }

    fn add_flow(&mut self, fact: Fact) {
        let names = match &fact {
            Fact::Condition { condition, .. } => self.names_in(*condition, 0),
            Fact::Asserted { call } => self.names_in(*call, 0),
            Fact::Case {
                subject, values, ..
            } => match &self.unit.exprs[*subject as usize] {
                // In `switch (true)`, case expressions act as conditions.
                Expr::Keyword(Keyword::True) => {
                    let names = values.iter().map(|value| self.names_in(*value, 0));
                    names.fold(0, |all, names| all | names)
                }
                _ => match self.last_subject {
                    (last, names) if last == *subject => names,
                    _ => self.names_in(*subject, 0),
                },
            },
            Fact::Assigned { target, .. } => self.names_in(*target, 0),
            Fact::Ended { other, .. } => self.unit.flows[*other as usize].names,
            Fact::Join { .. } | Fact::Function => 0,
        };
        if let Fact::Case { subject, .. } = &fact {
            self.last_subject = (*subject, names);
        }
        let before = self.walk.flow;
        let earlier = some(before).map_or(0, |before| self.unit.flows[before as usize].names);
        // A join or function boundary matters only if it invalidates earlier facts.
        let forgotten = match fact {
            Fact::Join { names } => names & earlier,
            Fact::Function => earlier,
            _ => 0,
        };
        if names == 0 && forgotten == 0 {
            return;
        }
        self.unit.flows.push(Flow {
            before,
            fact,
            names: names | earlier,
        });
        self.walk.flow = self.unit.flows.len() as u32 - 1;
    }

    /// Bitmask of names the condition can narrow.
    fn names_in(&self, expr: u32, depth: u32) -> u64 {
        if depth > 40 {
            // A missing bit would make narrowing skip a potentially relevant fact.
            return u64::MAX;
        }
        let Some(expr) = self.unit.exprs.get(expr as usize) else {
            return 0;
        };
        let inside = |expr: u32| self.names_in(expr, depth + 1);
        match expr {
            Expr::Name { binding, .. } => {
                let own = self.constants.get(&binding.name);
                name_bit(binding.name) | own.copied().unwrap_or(0)
            }
            Expr::This { .. } => name_bit(WORDS.this),
            Expr::Member { object, .. } => inside(*object),
            Expr::Picked { source, .. } => inside(*source),
            Expr::Element { object, index, .. } => inside(*object) | inside(*index),
            Expr::Call {
                callee, arguments, ..
            } => arguments
                .iter()
                .fold(inside(*callee), |bits, argument| bits | inside(*argument)),
            Expr::Same(inner)
            | Expr::NonNull(inner)
            | Expr::Await(inner)
            | Expr::Not(inner)
            | Expr::TypeOf(inner) => inside(*inner),
            Expr::And { left, right }
            | Expr::Or { left, right }
            | Expr::Equals { left, right, .. }
            | Expr::InstanceOf { left, right }
            | Expr::In { left, right }
            | Expr::Plus { left, right } => inside(*left) | inside(*right),
            Expr::Choice { condition, yes, no } => inside(*condition) | inside(*yes) | inside(*no),
            _ => 0,
        }
    }

    fn add_decl(&mut self, kind: DeclKind, name: &'a str, mut flags: u32) -> u32 {
        let number = self.unit.decls.len() as u32;
        if self.walk.is_local {
            flags |= flags::LOCAL;
        }
        if self.walk.is_ambient {
            flags |= flags::AMBIENT;
        }
        let mut own = WORDS.empty;
        if !name.is_empty() {
            flags |= flags::NAMED;
            own = Name::of(name);
        }
        let decl = Decl::new(kind, flags, own, self.walk.parent);
        self.unit.decls.push(decl);
        self.texts.push(name);
        number
    }

    fn decl(&mut self, number: u32) -> &mut Decl {
        &mut self.unit.decls[number as usize]
    }

    fn bind(&mut self, number: u32, scope: u32) {
        let Decl {
            kind, name, flags, ..
        } = self.unit.decls[number as usize];
        if flags & flags::NAMED == 0 {
            return;
        }
        // `var a` in the body shares the parameter binding `a`. Other body declarations
        // are not visible in parameter defaults.
        let around = &self.scopes[scope as usize];
        let is_parameter =
            around.kind == ScopeKind::Body && self.names.contains_key(&(around.parent, name));
        let scope = if is_parameter { around.parent } else { scope };
        let at = &mut self.scopes[scope as usize];
        match at.kind {
            ScopeKind::Module => {
                let unit = self.unit_number();
                self.declared.insert(name);
                self.names()
                    .locals
                    .push((name, Local::Decl { unit, decl: number }));
                return;
            }
            ScopeKind::Namespace => {
                at.members.push(number);
                if flags & flags::LOCAL == 0 {
                    self.declared.insert(name);
                }
            }
            ScopeKind::Function | ScopeKind::Body | ScopeKind::Block => {
                self.decl(number).flags |= flags::LOCAL;
            }
        }
        let mut slot = self.names.get(&(scope, name)).copied();
        let is_constant = kind == DeclKind::Variable && flags & flags::CONST != 0;
        if let Some(slot) = &mut slot
            && is_constant
            && slot.by_meaning[0] != NONE
        {
            slot.is_double = true;
        } else if let Some(slot) = &mut slot {
            let last = std::mem::replace(&mut slot.last, number);
            let first = slot.first;
            self.decl(last).next = number;
            self.decl(number).first = first;
        }
        let mut slot = slot.unwrap_or(Slot {
            by_meaning: [NONE; 3],
            first: number,
            last: number,
            is_double: false,
        });
        for (bit, first) in slot.by_meaning.iter_mut().enumerate() {
            if *first == NONE && kind.meaning().overlaps(Meaning(1 << bit)) {
                *first = number;
            }
        }
        self.names.insert((scope, name), slot);
    }

    fn place(&mut self, node: Node<'_>, decl: u32) {
        let span = match self.k(node) {
            Kind::StringLiteral => self.string(node).map_or(span_of(node), |(_, span)| span),
            Kind::ComputedName => match self.parts(node).next() {
                Some(inner) if self.k(inner) == Kind::StringLiteral => {
                    self.string(inner).map_or(span_of(inner), |(_, span)| span)
                }
                _ => span_of(node),
            },
            _ => span_of(node),
        };
        self.mention(span, Mention::Declaration(decl));
    }

    fn add_scope(&mut self, kind: ScopeKind, decl: u32) -> u32 {
        self.scopes.push(Scope {
            parent: self.walk.scope,
            kind,
            decl,
            members: Vec::new(),
            is_broken: false,
        });
        self.scopes.len() as u32 - 1
    }

    /// Hoisting target for `var` declarations.
    fn function_scope(&self) -> u32 {
        let mut at = self.walk.scope;
        while self.scopes[at as usize].kind == ScopeKind::Block {
            at = self.scopes[at as usize].parent;
        }
        at
    }

    /// The text of a string without escapes, and its place without the quotes.
    fn string(&self, node: Node<'_>) -> Option<(&'a str, Span)> {
        if self.k(node) != Kind::StringLiteral {
            return None;
        }
        let mut span = span_of(node);
        if span.end < span.start + 2 {
            return None;
        }
        span.start += 1;
        span.end -= 1;
        let text = self.text.get(span.start as usize..span.end as usize)?;
        (!text.contains('\\')).then_some((text, span))
    }

    /// The name of a property. `None` if it is computed, except for `["a"]` and
    /// `[Symbol.iterator]`.
    fn property_name(&self, node: Node<'_>) -> Option<&'a str> {
        match self.k(node) {
            Kind::StringLiteral => self.string(node).map(|(text, _)| text),
            Kind::ComputedName => {
                let inner = self.parts(node).next()?;
                match self.k(inner) {
                    Kind::StringLiteral => self.string(inner).map(|(text, _)| text),
                    Kind::Number => Some(self.text(inner)),
                    Kind::Member if self.text(inner).starts_with("Symbol.") => {
                        Some(self.text(node))
                    }
                    _ => None,
                }
            }
            _ => Some(self.text(node)),
        }
    }

    /// A lookup spelling like `[Symbol.iterator]` cannot rule out overwriting
    /// another returned property: `Symbol` may be local.
    fn uncertain_return_key(&self, key: Node<'_>) -> bool {
        self.unit.decls[self.walk.parent as usize].has(flags::RETURNED)
            && (self.k(key) == Kind::ComputedName || self.text(key).contains('\\'))
    }

    fn computed_name(&mut self, node: Node<'_>) {
        if self.k(node) == Kind::ComputedName
            && let Some(inner) = self.parts(node).next()
            && self.k(inner) != Kind::StringLiteral
        {
            self.expr(inner, NONE);
        }
    }

    // Statement visitors return whether control can reach the next statement.

    fn statements(&mut self, body: Node<'_>) -> bool {
        let mut goes_on = true;
        let mut gaps = self.gaps_in(body).to_vec().into_iter().peekable();
        if self.has_gap(body) {
            self.scopes[self.walk.scope as usize].is_broken = true;
        }
        for statement in self.parts(body) {
            if gaps
                .next_if(|gap| gap.start < statement.start_byte())
                .is_some()
            {
                self.forget();
            }
            goes_on &= self.statement(statement);
            while gaps
                .next_if(|gap| gap.start < statement.end_byte())
                .is_some()
            {}
        }
        if gaps.next().is_some() {
            self.forget();
        }
        goes_on
    }

    /// A parse gap can hide assignments to any name.
    fn forget(&mut self) {
        self.assigned.push(u64::MAX);
        self.add_flow(Fact::Join { names: u64::MAX });
    }

    fn block(&mut self, body: Node<'_>) -> bool {
        if self.k(body) != Kind::StatementBlock {
            return self.statement(body);
        }
        let scope = self.walk.scope;
        self.walk.scope = self.add_scope(ScopeKind::Block, NONE);
        let goes_on = self.statements(body);
        self.walk.scope = scope;
        goes_on
    }

    /// Merge branches that diverged at `flow`.
    fn join(&mut self, flow: u32, assignments: usize) {
        self.walk.flow = flow;
        self.forget_assigned(assignments);
    }

    /// Invalidate narrowing for names that may have changed since `assignments`.
    fn forget_assigned(&mut self, assignments: usize) {
        let since = self.assigned[assignments..].iter();
        let names = since.fold(0, |all, names| all | names);
        self.add_flow(Fact::Join { names });
    }

    /// Preserve narrowing for a single incoming path; otherwise merge at `flow`.
    fn join_ways(&mut self, ways: &[u32], flow: u32, assignments: usize) -> bool {
        match ways {
            [only] => self.walk.flow = *only,
            _ => self.join(flow, assignments),
        }
        !ways.is_empty()
    }

    /// Extract matching `break` and `continue` edges since `jumps`.
    fn caught(&mut self, jumps: usize, is_caught: impl Fn(&Jump) -> bool) -> Vec<u32> {
        let mut ways = Vec::new();
        for jump in self.jumps.split_off(jumps) {
            if is_caught(&jump) {
                ways.push(jump.flow);
            } else {
                self.jumps.push(jump);
            }
        }
        ways
    }

    /// Reserve a join for loop writes discovered later by [`Self::end_loop`].
    fn start_loop(&mut self) -> u32 {
        let before = self.walk.flow;
        if let Some(earlier) = some(before) {
            self.unit.flows.push(Flow {
                before,
                fact: Fact::Join { names: 0 },
                names: self.unit.flows[earlier as usize].names,
            });
            self.walk.flow = self.unit.flows.len() as u32 - 1;
        }
        self.walk.flow
    }

    fn end_loop(&mut self, start: u32, assignments: usize) {
        let since = self.assigned[assignments..].iter();
        let all = since.fold(0, |all, names| all | names);
        if let Some(start) = some(start)
            && let Fact::Join { names } = &mut self.unit.flows[start as usize].fact
        {
            *names = all;
        }
    }

    /// Flow on a false loop condition, or `None` for an unconditional loop.
    fn loop_condition(&mut self, condition: Option<Node<'_>>) -> Option<u32> {
        let condition = condition.map(|condition| self.expr(condition, NONE))?;
        if matches!(
            self.unit.exprs.get(condition as usize),
            Some(Expr::Keyword(Keyword::True))
        ) {
            return None;
        }
        let flow = self.walk.flow;
        self.add_flow(Fact::Condition {
            condition,
            is_true: false,
        });
        let way = std::mem::replace(&mut self.walk.flow, flow);
        self.add_flow(Fact::Condition {
            condition,
            is_true: true,
        });
        Some(way)
    }

    /// Merge loop exits from a false condition and matching `break` statements.
    fn leave_loop(&mut self, end: Option<u32>, start: (u32, usize, usize)) -> bool {
        let (flow, assignments, jumps) = start;
        let mut ways = self.caught(jumps, |jump| jump.label.is_none() && !jump.is_continue);
        self.caught(jumps, |jump| jump.label.is_none());
        ways.extend(end);
        self.end_loop(flow, assignments);
        self.join_ways(&ways, flow, assignments)
    }

    fn statement(&mut self, node: Node<'_>) -> bool {
        self.last_call = NONE;
        let goes_on = self.any_statement(node);
        if !matches!(
            self.k(node),
            Kind::ExpressionStatement | Kind::StatementBlock
        ) {
            self.last_call = NONE;
        }
        goes_on
    }

    fn any_statement(&mut self, node: Node<'_>) -> bool {
        match self.k(node) {
            Kind::ImportStatement => self.import(node),
            Kind::ImportAlias => self.import_alias(node, 0),
            Kind::ExportStatement => self.export(node),
            Kind::AmbientDeclaration => self.ambient(node, 0),
            Kind::ExpressionStatement => {
                for part in self.parts(node) {
                    match self.k(part) {
                        Kind::InternalModule => self.namespace(part, 0),
                        Kind::Call => {
                            let call = self.expr(part, NONE);
                            self.asserted(call);
                            self.last_call = call;
                        }
                        _ => {
                            self.expr(part, NONE);
                        }
                    }
                }
            }
            Kind::StatementBlock => return self.block(node),
            Kind::IfStatement => return self.if_statement(node),
            Kind::ForStatement => return self.for_statement(node),
            Kind::ForInStatement => self.for_in_statement(node),
            Kind::WhileStatement => {
                let start = (self.start_loop(), self.assigned.len(), self.jumps.len());
                let end = self.loop_condition(node.child_by_field_name("condition"));
                if let Some(body) = node.child_by_field_name("body") {
                    self.block(body);
                }
                return self.leave_loop(end, start);
            }
            Kind::DoStatement => {
                let start = (self.start_loop(), self.assigned.len(), self.jumps.len());
                let (flow, assignments, jumps) = start;
                let body = node.child_by_field_name("body");
                let goes_on = body.is_none_or(|body| self.block(body));
                let mut ways = match goes_on {
                    true => vec![self.walk.flow],
                    false => Vec::new(),
                };
                ways.extend(self.caught(jumps, |jump| jump.label.is_none() && jump.is_continue));
                if self.jumps[jumps..].iter().any(|jump| jump.is_continue) {
                    // A labeled `continue` may also target this loop.
                    ways.push(flow);
                }
                self.join_ways(&ways, flow, assignments);
                let end = self.loop_condition(node.child_by_field_name("condition"));
                return self.leave_loop(end.filter(|_| !ways.is_empty()), start);
            }
            Kind::SwitchStatement => return self.switch(node),
            Kind::TryStatement => return self.try_statement(node),
            Kind::Return => {
                let function = self.walk.function;
                let context = match some(function) {
                    Some(function) => self.result_context(function),
                    None => NONE,
                };
                let value = self.parts(node).next();
                let value = value.map(|value| self.expr(value, context));
                match (value, some(function)) {
                    (Some(value), Some(function)) => self.results.push((function, value)),
                    (None, Some(function)) => self.decl(function).flags |= flags::ENDS,
                    _ => {}
                }
                return false;
            }
            Kind::Throw => {
                for part in self.parts(node) {
                    self.expr(part, NONE);
                }
                return false;
            }
            Kind::Break | Kind::Continue => {
                let label = node.child_by_field_name("label").map(|label| {
                    let index = self.mentions.len();
                    self.mention(span_of(label), Mention::Unknown);
                    index
                });
                self.jumps.push(Jump {
                    is_continue: self.k(node) == Kind::Continue,
                    label,
                    flow: self.walk.flow,
                });
                return false;
            }
            Kind::LabeledStatement => return self.labeled_statement(node),
            Kind::WithStatement => {
                // `with` can redirect any name to an object property.
            }
            _ => {
                self.declaration(node, 0);
            }
        }
        true
    }

    /// Only jumps leaving this body can name its label. Inner statements catch
    /// their own jumps first, and each function has its own pending jump list.
    fn labeled_statement(&mut self, node: Node<'_>) -> bool {
        let Some(body) = node.child_by_field_name("body") else {
            return true;
        };
        let Some(label) = node
            .child_by_field_name("label")
            .filter(|label| !self.text(*label).is_empty())
        else {
            return self.statement(body);
        };
        let name = self.text(label);
        // A label has a local identity but never participates in lexical `bind`.
        let decl = self.add_decl(DeclKind::Label, name, flags::LOCAL);
        self.place(label, decl);
        let (flow, assignments, jumps) = (self.walk.flow, self.assigned.len(), self.jumps.len());
        let goes_on = self.statement(body);
        let mut target = body;
        let mut ways = Vec::new();
        for jump in self.jumps.split_off(jumps) {
            if let Some(index) = jump.label
                && &self.text[self.mentions[index].span.range()] == name
            {
                if jump.is_continue {
                    // Both labels in `a: b: for (...)` target the loop, unlike
                    // a labeled block that merely contains a loop.
                    while self.k(target) == Kind::LabeledStatement
                        && let Some(inner) = target.child_by_field_name("body")
                    {
                        target = inner;
                    }
                    if !matches!(
                        self.k(target),
                        Kind::ForStatement
                            | Kind::ForInStatement
                            | Kind::WhileStatement
                            | Kind::DoStatement
                    ) {
                        continue;
                    }
                } else {
                    ways.push(jump.flow);
                }
                self.mentions[index].what = Mention::Jump(decl);
            } else {
                self.jumps.push(jump);
            }
        }
        if goes_on {
            ways.push(self.walk.flow);
        }
        self.join_ways(&ways, flow, assignments)
    }

    /// Record calls whose first argument may be narrowed by an assertion signature.
    fn asserted(&mut self, call: u32) {
        let Expr::Call {
            callee, arguments, ..
        } = &self.unit.exprs[call as usize]
        else {
            return;
        };
        let is_name = |expr: &u32| self.is_dotted_name(*expr);
        let is_test = |expr: &u32| match &self.unit.exprs[*expr as usize] {
            Expr::Not(_)
            | Expr::Equals { .. }
            | Expr::InstanceOf { .. }
            | Expr::In { .. }
            | Expr::And { .. }
            | Expr::Or { .. } => true,
            // Recognize `assert(test(x))` but not arbitrary method calls.
            Expr::Call { arguments, .. } => {
                matches!(self.unit.exprs[*callee as usize], Expr::Name { .. })
                    && matches!(&arguments[..], [only] if is_name(only))
            }
            _ => false,
        };
        let mut first = arguments.first().into_iter();
        if is_name(callee) && first.any(|first| is_name(first) || is_test(first)) {
            self.add_flow(Fact::Asserted { call });
        }
    }

    /// A bounded chain of property accesses rooted at a name or `this`.
    fn is_dotted_name(&self, expr: u32) -> bool {
        let mut expr = &self.unit.exprs[expr as usize];
        for _ in 0..4 {
            match expr {
                Expr::Name { .. } | Expr::This { .. } => return true,
                Expr::Member { object, .. } => match self.unit.exprs.get(*object as usize) {
                    Some(object) => expr = object,
                    None => return false,
                },
                _ => return false,
            }
        }
        false
    }

    /// Trailing call that may prevent control from reaching the next statement.
    fn ending_call(&mut self) -> Option<u32> {
        let call = some(std::mem::replace(&mut self.last_call, NONE))?;
        match self.unit.exprs[call as usize] {
            Expr::Call { callee, .. } => self.is_dotted_name(callee).then_some(call),
            _ => None,
        }
    }

    fn if_statement(&mut self, node: Node<'_>) -> bool {
        let Some(condition) = node.child_by_field_name("condition") else {
            return true;
        };
        let condition = self.expr(condition, NONE);
        let (flow, assignments) = (self.walk.flow, self.assigned.len());
        self.add_flow(Fact::Condition {
            condition,
            is_true: true,
        });
        let consequence = node.child_by_field_name("consequence");
        self.last_call = NONE;
        let first = consequence.is_none_or(|body| self.block(body));
        let after_first = self.walk.flow;
        let first_call = self.ending_call();
        self.walk.flow = flow;
        self.add_flow(Fact::Condition {
            condition,
            is_true: false,
        });
        let alternative = node.child_by_field_name("alternative");
        let second = alternative.is_none_or(|clause| {
            let body = self.parts(clause).next();
            body.is_none_or(|body| self.block(body))
        });
        let second_call = self.ending_call();
        match (first, second) {
            (true, false) => self.walk.flow = after_first,
            (false, true) => {}
            _ => {
                let after_second = self.walk.flow;
                self.join(flow, assignments);
                for (call, other) in [(second_call, after_first), (first_call, after_second)] {
                    if let Some(call) = call.filter(|_| other != self.walk.flow) {
                        self.add_flow(Fact::Ended { call, other });
                    }
                }
            }
        }
        first || second
    }

    fn try_statement(&mut self, node: Node<'_>) -> bool {
        let (flow, assignments) = (self.walk.flow, self.assigned.len());
        let jumps = self.jumps.len();
        let mut ways = Vec::new();
        let body = node.child_by_field_name("body");
        if body.is_none_or(|body| self.block(body)) {
            ways.push(self.walk.flow);
        }
        if let Some(handler) = node.child_by_field_name("handler") {
            // An exception can occur after any prefix of the `try` block.
            self.join(flow, assignments);
            if self.catch_clause(handler) {
                ways.push(self.walk.flow);
            }
        }
        let mut goes_on = self.join_ways(&ways, flow, assignments);
        if let Some(finalizer) = node.child_by_field_name("finalizer")
            && let Some(body) = finalizer.child_by_field_name("body")
        {
            // `finally` also runs on early exits.
            let (after, all) = (self.walk.flow, self.assigned.len());
            let own_jumps = self.jumps.len();
            self.join(flow, assignments);
            let start = self.walk.flow;
            goes_on &= self.block(body);
            let end = self.walk.flow;
            if own_jumps > jumps && self.assigned.len() > all {
                // A `break` must pass through `finally` first.
                self.join(flow, assignments);
                for jump in &mut self.jumps[jumps..own_jumps] {
                    jump.flow = self.walk.flow;
                }
            }
            match after == start {
                true => self.walk.flow = end,
                false => self.join(after, all),
            }
        }
        goes_on
    }

    fn for_statement(&mut self, node: Node<'_>) -> bool {
        let scope = self.walk.scope;
        self.walk.scope = self.add_scope(ScopeKind::Block, NONE);
        if let Some(initializer) = node.child_by_field_name("initializer") {
            match self.k(initializer) {
                Kind::LexicalDeclaration | Kind::VariableDeclaration => {
                    self.variables(initializer, 0);
                }
                _ => {
                    self.statement(initializer);
                }
            }
        }
        let start = (self.start_loop(), self.assigned.len(), self.jumps.len());
        // The grammar gives the semicolon the same field.
        let mut conditions = node.children_by_field_name("condition");
        let condition = conditions.find(|condition| condition.is_named());
        let condition = condition.and_then(|condition| match self.k(condition) {
            Kind::ExpressionStatement => self.parts(condition).next(),
            _ => Some(condition).filter(|condition| self.text(*condition) != ";"),
        });
        let end = self.loop_condition(condition);
        if let Some(increment) = node.child_by_field_name("increment") {
            self.expr(increment, NONE);
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.block(body);
        }
        self.walk.scope = scope;
        self.leave_loop(end, start)
    }

    fn for_in_statement(&mut self, node: Node<'_>) {
        let scope = self.walk.scope;
        let over = node.child_by_field_name("right");
        let over = over.map_or(NONE, |over| self.expr(over, NONE));
        self.walk.scope = self.add_scope(ScopeKind::Block, NONE);
        let is_of = node
            .child_by_field_name("operator")
            .is_some_and(|operator| self.text(operator) == "of");
        let each = if is_of {
            self.add_expr(Expr::Iterated {
                over,
                // `for (await using x of y)` awaits disposal, not iteration.
                is_async: node
                    .children()
                    .nth(1)
                    .is_some_and(|part| part.kind() == "await"),
            })
        } else {
            self.add_expr(Expr::Keyword(Keyword::String))
        };
        let start = (self.start_loop(), self.assigned.len(), self.jumps.len());
        if let Some(left) = node.child_by_field_name("left") {
            let target = match node.child_by_field_name("kind") {
                Some(kind) => {
                    let kind = self.text(kind);
                    let flag = if kind == "let" || kind == "var" {
                        0
                    } else {
                        flags::CONST
                    };
                    let scope = if kind == "var" {
                        self.function_scope()
                    } else {
                        self.walk.scope
                    };
                    Target::Declare(flag, scope)
                }
                None => Target::Assign,
            };
            self.pattern(left, each, target);
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.block(body);
        }
        // The iterable may be empty.
        self.leave_loop(Some(start.0), start);
        self.walk.scope = scope;
    }

    fn switch(&mut self, node: Node<'_>) -> bool {
        let subject = node.child_by_field_name("value");
        let subject = subject.map_or(NONE, |value| self.expr(value, NONE));
        let Some(body) = node.child_by_field_name("body") else {
            return true;
        };
        let scope = self.walk.scope;
        self.walk.scope = self.add_scope(ScopeKind::Block, NONE);
        let (flow, assignments) = (self.walk.flow, self.assigned.len());
        let jumps = self.jumps.len();
        // Case values reaching the current statement, including fallthrough.
        let mut values = Vec::new();
        let mut all_values = Vec::new();
        for case in self.parts(body) {
            if self.k(case) == Kind::SwitchCase
                && let Some(value) = case.child_by_field_name("value")
            {
                self.walk.flow = flow;
                all_values.push(self.expr(value, NONE));
            }
        }
        let mut next = 0;
        let mut falls_through = false;
        let mut has_default = false;
        let mut is_complete = false;
        // Accumulate writes along fallthrough paths.
        let (mut names, mut read) = (0, assignments);
        for case in self.parts(body) {
            let is_default = self.k(case) == Kind::SwitchDefault;
            if !is_default && case.child_by_field_name("value").is_some() {
                values.push(all_values[next]);
                next += 1;
            }
            self.walk.flow = flow;
            if falls_through {
                let since = self.assigned[read..].iter();
                names = since.fold(names, |all, names| all | names);
                read = self.assigned.len();
                self.add_flow(Fact::Join { names });
            }
            let is_other = is_default || has_default;
            if is_other && !values.is_empty() && !is_default {
                // Fallthrough from `default` admits any value.
            } else if is_default {
                if values.is_empty() && !all_values.is_empty() {
                    self.add_flow(case_of(subject, &all_values, false));
                }
                has_default = true;
                is_complete = true;
            } else {
                self.add_flow(case_of(subject, &values, true));
            }
            let mut goes_on = true;
            for statement in case.children_by_field_name("body") {
                if statement.is_named() && !statement.is_extra() {
                    goes_on &= self.statement(statement);
                }
            }
            falls_through = goes_on;
            if !goes_on {
                values.clear();
                has_default = false;
            }
        }
        let mut ways = self.caught(jumps, |jump| jump.label.is_none() && !jump.is_continue);
        if falls_through {
            ways.push(self.walk.flow);
        }
        if !is_complete {
            // Without a matching case, execution can bypass the switch.
            self.walk.flow = flow;
            if !all_values.is_empty() {
                self.add_flow(case_of(subject, &all_values, false));
            }
            ways.push(self.walk.flow);
        }
        self.walk.scope = scope;
        self.join_ways(&ways, flow, assignments)
    }

    fn catch_clause(&mut self, node: Node<'_>) -> bool {
        let scope = self.walk.scope;
        self.walk.scope = self.add_scope(ScopeKind::Block, NONE);
        if let Some(parameter) = node.child_by_field_name("parameter") {
            let ty = node.child_by_field_name("type");
            let caught = match ty {
                Some(ty) => {
                    let ty = self.annotation(ty);
                    self.add_expr(Expr::Typed(ty))
                }
                None => self.add_expr(Expr::Unknown),
            };
            let target = Target::Declare(0, self.walk.scope);
            self.pattern(parameter, caught, target);
        }
        let goes_on = node
            .child_by_field_name("body")
            .is_none_or(|body| self.block(body));
        self.walk.scope = scope;
        goes_on
    }

    // Imports and exports.

    fn make_module(&mut self) {
        let names = self.names();
        if names.kind == ModuleKind::Script {
            names.kind = ModuleKind::Module;
        }
    }

    fn import(&mut self, node: Node<'_>) {
        self.make_module();
        if let Some(clause) = self.part(node, Kind::ImportRequireClause) {
            let source = clause.child_by_field_name("source");
            let Some(module) = source.and_then(|source| self.module_specifier(source)) else {
                return;
            };
            if let Some(name) = self.part(clause, Kind::Identifier) {
                self.import_name(name, name, module, Imported::Equals);
                if has_token(node, "export") {
                    let name = Name::of(self.text(name));
                    self.names().exports.push((name, Export::Local(name)));
                }
            }
            return;
        }
        let source = node.child_by_field_name("source");
        let Some(module) = source.and_then(|source| self.module_specifier(source)) else {
            return;
        };
        let Some(clause) = self.part(node, Kind::ImportClause) else {
            return;
        };
        for part in self.parts(clause) {
            match self.k(part) {
                Kind::Identifier => {
                    self.import_name(part, part, module, Imported::Name(WORDS.default));
                }
                Kind::NamespaceImport => {
                    if let Some(name) = self.part(part, Kind::Identifier) {
                        self.import_name(name, name, module, Imported::All);
                    }
                }
                Kind::NamedImports => {
                    for specifier in self.parts(part) {
                        let Some(name) = specifier.child_by_field_name("name") else {
                            continue;
                        };
                        let local = specifier.child_by_field_name("alias").unwrap_or(name);
                        let text = match self.k(name) {
                            Kind::StringLiteral => self.string(name).map(|(text, _)| text),
                            _ => Some(self.text(name)),
                        };
                        if let Some(text) = text {
                            self.import_name(name, local, module, Imported::Name(Name::of(text)));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn import_name(&mut self, name: Node<'_>, local: Node<'_>, module: u32, imported: Imported) {
        self.mention(span_of(name), Mention::Imported(module, imported));
        if local.start_byte() != name.start_byte() {
            self.mention(span_of(local), Mention::Imported(module, imported));
        }
        let own = match imported {
            Imported::All => None,
            Imported::Name(own) if own != WORDS.default => {
                let own = self.exported_name(name);
                own.filter(|_| local.start_byte() != name.start_byte())
                    .map(|own| Own::Name(own.into()))
            }
            _ => Some(Own::Default(module)),
        };
        let local = Name::of(self.text(local));
        if let Some(own) = own {
            self.imported.insert((self.module, local), own);
        }
        let entry = Local::Import {
            module,
            name: imported,
        };
        self.names().locals.push((local, entry));
    }

    /// `import a = b.c`.
    fn import_alias(&mut self, node: Node<'_>, flags: u32) {
        let mut parts = self.parts(node);
        let (Some(name), Some(meant)) = (parts.next(), parts.next()) else {
            return;
        };
        let decl = self.add_decl(DeclKind::ImportAlias, self.text(name), flags);
        self.place(name, decl);
        self.bind(decl, self.walk.scope);
        self.decl(decl).ty = self.entity(meant, Meaning::ANY);
        if flags & flags::EXPORTED != 0 {
            self.export_local(decl);
        }
    }

    fn export_local(&mut self, decl: u32) {
        let name = self.decl(decl).name;
        if self.walk.scope == 0
            && self.decl(decl).has(flags::NAMED)
            && self
                .names()
                .exports
                .last()
                .is_none_or(|(last, _)| *last != name)
        {
            self.names().exports.push((name, Export::Local(name)));
        }
    }

    fn export(&mut self, node: Node<'_>) {
        let is_top = self.walk.scope == 0;
        if is_top {
            self.make_module();
        }
        for decorator in node.children_by_field_name("decorator") {
            self.decorator(decorator);
        }
        if let Some(declaration) = node.child_by_field_name("declaration") {
            let is_default = has_token(node, "default");
            let first = self.unit.decls.len() as u32;
            let flags = if is_default { 0 } else { flags::EXPORTED };
            match self.k(declaration) {
                Kind::ImportAlias => self.import_alias(declaration, flags),
                Kind::AmbientDeclaration => self.ambient(declaration, flags),
                _ => self.declaration(declaration, flags),
            }
            // Decorators come before the class and can contain functions.
            let is_exported = |decl: &u32| {
                let decl = &self.unit.decls[*decl as usize];
                decl.parent == NONE && !decl.has(flags::EXPRESSION)
            };
            let decl = (first..self.unit.decls.len() as u32).find(is_exported);
            if let Some(decl) = decl.filter(|_| is_default && is_top) {
                let name = self.decl(decl).name;
                let export = if self.decl(decl).has(flags::NAMED) {
                    self.export_default(Own::Name(self.texts[decl as usize].into()));
                    Export::Local(name)
                } else {
                    self.export_default(Own::Name("default".into()));
                    self.declared.insert(WORDS.default);
                    self.place_at_token(node, "default", decl);
                    let unit = self.unit_number();
                    Export::Value { unit, decl }
                };
                self.names().exports.push((WORDS.default, export));
            }
            return;
        }
        let source = node.child_by_field_name("source");
        let module = source.and_then(|source| self.module_specifier(source));
        if source.is_some() && module.is_none() {
            return;
        }
        if let Some(clause) = self.part(node, Kind::ExportClause) {
            for specifier in self.parts(clause) {
                self.export_specifier(specifier, module);
            }
            return;
        }
        if let Some(module) = module {
            match self.part(node, Kind::NamespaceExport) {
                Some(part) => {
                    if let Some(name) = self.parts(part).next()
                        && let Some(text) = self.exported_name(name).map(Name::of)
                    {
                        self.mention(span_of(name), Mention::Imported(module, Imported::All));
                        let name = Imported::All;
                        self.names()
                            .exports
                            .push((text, Export::From { module, name }));
                        self.declared.insert(text);
                    }
                }
                None => {
                    if !self.names().stars.contains(&module) || self.names().stars.len() > 1_000 {
                        self.names().stars.push(module);
                    }
                }
            }
            return;
        }
        let mut parts = self.parts(node);
        let value = node.child_by_field_name("value").or_else(|| parts.next());
        let Some(value) = value else {
            return;
        };
        if has_token(node, "namespace") {
            self.names().global_name = Some(Name::of(self.text(value)));
            return;
        }
        let (name, text) = if has_token(node, "=") {
            (WORDS.export_equals, "export=")
        } else {
            (WORDS.default, "default")
        };
        if self.k(value) == Kind::Identifier {
            self.export_default(Own::Name(self.text(value).into()));
            let own = Name::of(self.text(value));
            self.mention(span_of(value), Mention::Exported(own));
            self.names().exports.push((name, Export::Local(own)));
            return;
        }
        self.export_default(Own::Name(text.into()));
        self.declared.insert(name);
        let decl = self.add_decl(DeclKind::ExportedValue, text, 0);
        let token = if has_token(node, "=") {
            "export"
        } else {
            "default"
        };
        self.place_at_token(node, token, decl);
        self.within(decl, |this| {
            let value = this.expr(value, NONE);
            this.decl(decl).value = value;
        });
        let unit = self.unit_number();
        self.names()
            .exports
            .push((name, Export::Value { unit, decl }));
    }

    /// Record an export alias only when it differs from the original name.
    fn rename(&mut self, to: Name, own: Own) {
        if !matches!(&own, Own::Name(own) if Name::of(own) == to) {
            self.names().renamed.push((to, own));
        }
    }

    /// Associate `export default` and `export =` values with the module name.
    fn export_default(&mut self, own: Own) {
        let path = self.path;
        let names = self.names();
        let module = match names.kind {
            ModuleKind::Ambient => Name::of(&names.name),
            _ => Name::of(&module_name(path)),
        };
        self.rename(module, own);
    }

    /// Anchor anonymous declarations at their keyword.
    fn place_at_token(&mut self, node: Node<'_>, token: &str, decl: u32) {
        let mut tokens = node.children();
        if let Some(token) = tokens.find(|child| !child.is_named() && child.kind() == token) {
            self.mention(span_of(token), Mention::Declaration(decl));
        }
    }

    fn exported_name(&self, node: Node<'_>) -> Option<&'a str> {
        match self.k(node) {
            Kind::StringLiteral => self.string(node).map(|(text, _)| text),
            _ => Some(self.text(node)),
        }
    }

    fn export_specifier(&mut self, node: Node<'_>, module: Option<u32>) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let alias = node.child_by_field_name("alias").unwrap_or(name);
        let (Some(from), Some(to)) = (self.exported_name(name), self.exported_name(alias)) else {
            return;
        };
        let own = match module {
            Some(module) if from == "default" => Own::Default(module),
            _ => Own::Name(from.into()),
        };
        match to {
            "default" => self.export_default(own),
            _ => self.rename(Name::of(to), own),
        }
        let (from, to) = (Name::of(from), Name::of(to));
        let (mention, export) = match module {
            Some(module) => {
                let name = Imported::Name(from);
                (
                    Mention::Imported(module, name),
                    Export::From { module, name },
                )
            }
            None => (Mention::Exported(from), Export::Local(from)),
        };
        self.mention(span_of(name), mention);
        if alias.start_byte() != name.start_byte() {
            self.mention(span_of(alias), mention);
        }
        self.declared.insert(to);
        // Namespace exports are not top-level module exports.
        if self.walk.scope == 0 {
            self.names().exports.push((to, export));
        }
    }

    // Declarations.

    fn within<T>(&mut self, decl: u32, read: impl FnOnce(&mut Self) -> T) -> T {
        let walk = self.walk;
        self.walk.parent = decl;
        self.walk.is_const = false;
        let result = read(self);
        let flow = self.walk.flow;
        self.walk = Walk { flow, ..walk };
        result
    }

    fn ambient(&mut self, node: Node<'_>, flags: u32) {
        let was_ambient = std::mem::replace(&mut self.walk.is_ambient, true);
        let is_global = has_token(node, "global");
        for part in self.parts(node) {
            let part = match self.k(part) {
                Kind::ExpressionStatement => match self.parts(part).next() {
                    Some(inner) => inner,
                    None => continue,
                },
                _ => part,
            };
            match self.k(part) {
                Kind::StatementBlock if is_global => {
                    self.nested_module(ModuleKind::Global, "", part);
                }
                Kind::Module | Kind::InternalModule => {
                    let name = part.child_by_field_name("name");
                    match name.and_then(|name| self.string(name)) {
                        Some((name, span)) => {
                            self.mention(span, Mention::Block(self.modules.len() as u32));
                            if let Some(body) = part.child_by_field_name("body") {
                                self.nested_module(ModuleKind::Ambient, name, body);
                            } else {
                                // A shorthand `declare module "x";` permits any export.
                                self.add_module(ModuleKind::Ambient, name);
                            }
                        }
                        None => self.namespace(part, flags),
                    }
                }
                _ => self.declaration(part, flags),
            }
        }
        self.walk.is_ambient = was_ambient;
    }

    fn nested_module(&mut self, kind: ModuleKind, name: &'a str, body: Node<'_>) {
        // Only top-level ambient blocks become separate modules.
        if self.walk.scope != 0 || self.module != 0 {
            self.mentions
                .pop_if(|mention| matches!(mention.what, Mention::Block(_)));
            return;
        }
        let number = self.add_module(kind, name);
        let unit = std::mem::take(&mut self.unit);
        let texts = std::mem::replace(&mut self.texts, vec![""]);
        let scopes = std::mem::take(&mut self.scopes);
        let names = std::mem::take(&mut self.names);
        let pending = std::mem::take(&mut self.pending);
        let results = std::mem::take(&mut self.results);
        let yields = std::mem::take(&mut self.yields);
        let walk = self.walk;
        let module = std::mem::replace(&mut self.module, number);
        self.module_statements(body);
        self.module = module;
        self.walk = walk;
        self.results = results;
        self.yields = yields;
        self.pending = pending;
        self.names = names;
        self.scopes = scopes;
        self.texts = texts;
        self.unit = unit;
    }

    fn declaration(&mut self, node: Node<'_>, flags: u32) {
        match self.k(node) {
            Kind::LexicalDeclaration | Kind::VariableDeclaration => self.variables(node, flags),
            Kind::FunctionDeclaration | Kind::GeneratorDeclaration | Kind::FunctionSignature => {
                let name = node.child_by_field_name("name");
                let text = name.map_or("", |name| self.text(name));
                let decl = self.add_decl(DeclKind::Function, text, flags);
                self.functions.entry(Name::of(text)).or_default();
                if let Some(name) = name {
                    self.place(name, decl);
                    self.bind(decl, self.walk.scope);
                }
                if flags & flags::EXPORTED != 0 {
                    self.export_local(decl);
                }
                self.function(decl, node, NONE);
            }
            Kind::ClassDeclaration | Kind::AbstractClass | Kind::Class => {
                self.class(node, flags, false);
            }
            Kind::InterfaceDeclaration => self.interface(node, flags),
            Kind::TypeAlias => {
                let Some(name) = node.child_by_field_name("name") else {
                    return;
                };
                let decl = self.add_decl(DeclKind::Alias, self.text(name), flags);
                self.place(name, decl);
                self.bind(decl, self.walk.scope);
                if flags & flags::EXPORTED != 0 {
                    self.export_local(decl);
                }
                self.within(decl, |this| {
                    this.type_parameters(decl, node);
                    let ty = node.child_by_field_name("value");
                    this.decl(decl).ty = ty.map_or(NONE, |ty| this.ty(ty));
                });
            }
            Kind::EnumDeclaration => self.enumeration(node, flags),
            Kind::Module | Kind::InternalModule => self.namespace(node, flags),
            Kind::AmbientDeclaration => self.ambient(node, 0),
            Kind::ImportAlias => self.import_alias(node, flags),
            Kind::ExportStatement => self.export(node),
            Kind::ExpressionStatement => {
                self.statement(node);
            }
            Kind::Comment | Kind::Other => {}
            _ => {
                self.expr(node, NONE);
            }
        }
    }

    fn variables(&mut self, node: Node<'_>, flags: u32) {
        let kind = node.children().next().map_or("", |kind| self.text(kind));
        let mut flags = flags;
        if !matches!(kind, "let" | "var") {
            flags |= flags::CONST;
        }
        let scope = if kind == "var" {
            self.function_scope()
        } else {
            self.walk.scope
        };
        for declarator in self.parts(node) {
            if self.k(declarator) != Kind::VariableDeclarator {
                continue;
            }
            let Some(name) = declarator.child_by_field_name("name") else {
                continue;
            };
            let ty = declarator.child_by_field_name("type");
            let value = declarator.child_by_field_name("value");
            let mut flags = flags;
            if self.walk.is_local
                && matches!(kind, "const" | "let")
                && ty.is_none()
                && value.is_some_and(|value| {
                    self.k(value) == Kind::Call
                        || self.k(value) == Kind::Identifier && self.k(name) == Kind::Identifier
                })
            {
                flags |= flags::DIRECT_INIT;
            }
            if self.k(name) != Kind::Identifier {
                let ty = ty.map_or(NONE, |ty| self.annotation(ty));
                let context = self.typed_context(ty);
                let value = value.map_or(NONE, |value| self.expr(value, context));
                let source = match some(ty) {
                    Some(ty) => self.add_expr(Expr::Typed(ty)),
                    None if value != NONE => value,
                    None => self.add_expr(Expr::Unknown),
                };
                self.pattern(name, source, Target::Declare(flags, scope));
                continue;
            }
            let decl = self.add_decl(DeclKind::Variable, self.text(name), flags);
            self.place(name, decl);
            self.bind(decl, scope);
            if kind == "var" && self.walk.scope == 0 && self.walk.is_ambient {
                let name = self.decl(decl).name;
                self.names().ambient_vars.push(name);
            }
            if flags & flags::EXPORTED != 0 {
                self.export_local(decl);
            }
            self.within(decl, |this| {
                let ty = ty.map_or(NONE, |ty| this.annotation(ty));
                this.decl(decl).ty = ty;
                let context = this.typed_context(ty);
                if let Some(value) = value {
                    let value = this.expr(value, context);
                    this.decl(decl).value = value;
                    this.decl(decl).flags |= flags::HAS_BODY;
                }
            });
            let initializer = value;
            let (ty, value) = (self.decl(decl).ty, self.decl(decl).value);
            self.constant(decl);
            // An assignment or sequence can lower to the same call but leak its result.
            if self.module == 0
                && scope == 0
                && kind == "const"
                && ty == NONE
                && !self.decl(decl).has(flags::EXPORTED | flags::AMBIENT)
                && let Some(call) = initializer
                && self.k(call) == Kind::Call
                && let Some(callee) = call.child_by_field_name("function")
                && self.k(callee) == Kind::Identifier
            {
                self.module_calls.push((self.unit_number(), decl));
            }
            if let Expr::Declared(inner) = self.unit.exprs[value as usize]
                && self.decl(inner).kind == DeclKind::Function
            {
                let name = Name::of(self.text(name));
                if self.module == 0
                    && scope == 0
                    && kind == "const"
                    && ty == NONE
                    && self.direct_function(initializer, value)
                    && !self.decl(inner).has(flags::NAMED)
                {
                    self.functions
                        .insert(name, Some((self.unit_number(), decl)));
                } else {
                    self.functions.entry(name).or_default();
                }
            }
            if ty != NONE && value != NONE {
                let target = self.name(self.text(name));
                self.add_flow(Fact::Assigned { target, value });
            }
        }
    }

    /// Synthesize a value reference without a source span.
    fn name(&mut self, name: &'a str) -> u32 {
        if name == "eval" {
            // A direct eval can access the receiver without a visible `this`.
            self.dynamic_receiver();
        }
        if self.is_hidden(name) {
            return self.add_expr(Expr::Lost);
        }
        let binding = Binding {
            name: Name::of(name),
            local: NONE,
            within: NONE,
        };
        let number = self.add_expr(Expr::Name {
            binding,
            flow: self.walk.flow,
        });
        let entry = (Pending::Expr(number), self.walk.scope, Meaning::VALUE);
        self.pending.push(entry);
        number
    }

    fn enumeration(&mut self, node: Node<'_>, flags: u32) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let decl = self.add_decl(DeclKind::Enum, self.text(name), flags);
        self.place(name, decl);
        self.bind(decl, self.walk.scope);
        if flags & flags::EXPORTED != 0 {
            self.export_local(decl);
        }
        let Some(body) = node.child_by_field_name("body") else {
            return;
        };
        self.within(decl, |this| {
            // Enum initializers can refer to other members by name.
            this.walk.scope = this.add_scope(ScopeKind::Namespace, decl);
            this.check_members(decl, body);
            let mut members = Vec::new();
            for part in this.parts(body) {
                let (name, value) = match this.k(part) {
                    Kind::EnumAssignment => (
                        part.child_by_field_name("name"),
                        part.child_by_field_name("value"),
                    ),
                    _ => (Some(part), None),
                };
                let Some(name) = name else {
                    continue;
                };
                let Some(text) = this.property_name(name) else {
                    continue;
                };
                let member = this.add_decl(DeclKind::EnumMember, text, 0);
                this.declared.insert(Name::of(text));
                this.place(name, member);
                members.push(member);
                if let Some(value) = value {
                    let value = this.within(member, |this| this.expr(value, NONE));
                    this.decl(member).value = value;
                }
            }
            this.decl(decl).members = members.into();
        });
    }

    fn namespace(&mut self, node: Node<'_>, flags: u32) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        if self.k(name) == Kind::StringLiteral {
            return;
        }
        // `namespace a.b` declares `b` in `a`.
        let mut names = Vec::new();
        let mut at = name;
        while matches!(self.k(at), Kind::NestedIdentifier | Kind::Member) {
            let (Some(left), Some(right)) = (
                at.child_by_field_name("object"),
                at.child_by_field_name("property"),
            ) else {
                return;
            };
            names.push(right);
            at = left;
        }
        names.push(at);
        names.reverse();
        let walk = self.walk;
        let mut decls = Vec::new();
        for (index, name) in names.iter().enumerate() {
            let flags = if index == 0 { flags } else { flags::EXPORTED };
            let decl = self.add_decl(DeclKind::Namespace, self.text(*name), flags);
            self.place(*name, decl);
            self.bind(decl, self.walk.scope);
            if index == 0 && flags & flags::EXPORTED != 0 {
                self.export_local(decl);
            }
            self.walk.parent = decl;
            self.walk.scope = self.add_scope(ScopeKind::Namespace, decl);
            self.walk.this = NONE;
            decls.push((decl, self.walk.scope));
        }
        if let Some(body) = node.child_by_field_name("body") {
            if let Some((decl, _)) = decls.last() {
                self.check_members(*decl, body);
            }
            self.statements(body);
        }
        for (decl, scope) in decls {
            let members = std::mem::take(&mut self.scopes[scope as usize].members);
            self.decl(decl).members = members.into();
        }
        self.walk = walk;
    }

    fn type_parameters(&mut self, decl: u32, node: Node<'_>) {
        let Some(list) = node.child_by_field_name("type_parameters") else {
            return;
        };
        let scope = self.add_scope(ScopeKind::Block, NONE);
        self.walk.scope = scope;
        let nodes = self
            .parts(list)
            .filter(|node| self.k(*node) == Kind::TypeParameter);
        let nodes = nodes.collect::<Vec<_>>();
        let mut all = Vec::with_capacity(nodes.len());
        for node in &nodes {
            let Some(name) = node.child_by_field_name("name") else {
                continue;
            };
            let flags = if has_token(*node, "const") {
                flags::CONST
            } else {
                0
            };
            let parameter = self.add_decl(DeclKind::TypeParameter, self.text(name), flags);
            self.place(name, parameter);
            self.bind(parameter, scope);
            all.push((parameter, *node));
        }
        for (parameter, node) in &all {
            if let Some(constraint) = node.child_by_field_name("constraint") {
                let ty = self.parts(constraint).next();
                self.decl(*parameter).ty = ty.map_or(NONE, |ty| self.ty(ty));
            }
            if let Some(default) = node.child_by_field_name("value") {
                let ty = self.parts(default).next();
                self.decl(*parameter).default_type = ty.map_or(NONE, |ty| self.ty(ty));
            }
        }
        self.decl(decl).type_parameters = all.iter().map(|(parameter, _)| *parameter).collect();
    }

    fn decorator(&mut self, node: Node<'_>) {
        let was_inside = std::mem::replace(&mut self.is_in_decorator, true);
        for part in self.parts(node) {
            self.expr(part, NONE);
        }
        self.is_in_decorator = was_inside;
    }

    /// Track embedded references to class members, including component templates.
    fn template(&mut self, name: &str, value: Node<'_>) {
        let has_parts = match name {
            "template" => false,
            // `host: { "(click)": "save()" }` and `inputs: ["name"]` of Angular.
            "host" | "inputs" | "outputs" if self.is_in_decorator => true,
            "templateUrl" => {
                let written = match self.k(value) {
                    Kind::TemplateString => self.text(value).trim_matches('`'),
                    _ => self.string(value).map_or("", |(written, _)| written),
                };
                let named = template_name(self.path, written);
                return self.names().templates.extend(named);
            }
            _ => return,
        };
        let mut waiting = match self.k(value) {
            Kind::Array | Kind::Object if has_parts => self.parts(value).collect(),
            _ => vec![value],
        };
        while let Some(node) = waiting.pop() {
            let mut span = span_of(node);
            // A malformed string may lack a closing quote.
            span.start = span.end.min(span.start + 1);
            match self.k(node) {
                Kind::StringLiteral => self.mention(span, Mention::Template),
                Kind::TemplateString => {
                    for part in self.parts(node) {
                        if self.k(part) == Kind::TemplateSubstitution {
                            let part = span_of(part);
                            let end = part.start;
                            self.mention(Span { end, ..span }, Mention::Template);
                            span.start = part.end;
                        }
                    }
                    self.mention(span, Mention::Template);
                }
                Kind::Binary | Kind::Parenthesized => waiting.extend(self.parts(node)),
                Kind::Pair => waiting.extend(node.child_by_field_name("value")),
                _ => {}
            }
        }
    }

    fn class(&mut self, node: Node<'_>, flags: u32, is_expression: bool) -> u32 {
        for decorator in self.parts(node) {
            if self.k(decorator) == Kind::Decorator {
                self.decorator(decorator);
            }
        }
        let name = node.child_by_field_name("name");
        let mut flags = flags;
        if has_token(node, "abstract") {
            flags |= flags::ABSTRACT;
        }
        if is_expression {
            flags |= flags::EXPRESSION;
        }
        let text = name.map_or("", |name| self.text(name));
        let decl = self.add_decl(DeclKind::Class, text, flags);
        let walk = self.walk;
        if let Some(name) = name {
            self.place(name, decl);
            if is_expression {
                self.walk.scope = self.add_scope(ScopeKind::Block, NONE);
                self.bind(decl, self.walk.scope);
            } else {
                self.bind(decl, self.walk.scope);
            }
        }
        if flags & flags::EXPORTED != 0 {
            self.export_local(decl);
        }
        self.within(decl, |this| {
            this.walk.this_type = decl;
            this.type_parameters(decl, node);
            if let Some(heritage) = this.part(node, Kind::ClassHeritage) {
                this.heritage(decl, heritage);
            }
            if let Some(body) = node.child_by_field_name("body") {
                this.class_body(decl, body);
            }
        });
        self.walk = walk;
        decl
    }

    fn heritage(&mut self, decl: u32, node: Node<'_>) {
        for clause in self.parts(node) {
            match self.k(clause) {
                Kind::ExtendsClause => {
                    if let Some(value) = clause.child_by_field_name("value") {
                        let value = self.expr(value, NONE);
                        self.decl(decl).value = value;
                    }
                    if let Some(arguments) = clause.child_by_field_name("type_arguments") {
                        self.decl(decl).base_arguments = self.types(arguments);
                    }
                }
                Kind::ImplementsClause => {
                    self.decl(decl).bases = self.types(clause);
                }
                _ => {}
            }
        }
    }

    /// Bind `#name` to the nearest enclosing class that declares it.
    fn member_name(&self, node: Node<'_>) -> Name {
        let name = Name::of(self.property_name(node).unwrap_or(""));
        match self.k(node) {
            Kind::PrivateIdentifier => self.privates.get(&name).copied().unwrap_or(name),
            _ => name,
        }
    }

    /// Assign class-specific identities to private names.
    fn private_names(&mut self, class: u32, body: Node<'_>) -> Vec<(Name, Option<Name>)> {
        let class = self.texts[class as usize];
        let depth = self.walk.scope;
        let mut around = Vec::new();
        for part in self.parts(body) {
            let Some(name) = part.child_by_field_name("name") else {
                continue;
            };
            if self.k(name) == Kind::PrivateIdentifier {
                let text = self.text(name);
                let own = Name::of(&format!("{text} {class} {depth} {}", self.path));
                around.push((Name::of(text), self.privates.insert(Name::of(text), own)));
            }
        }
        around
    }

    fn class_body(&mut self, class: u32, body: Node<'_>) {
        self.check_members(class, body);
        let around = self.private_names(class, body);
        let mut members = Vec::new();
        let is_expression = self.unit.decls[class as usize].has(flags::EXPRESSION);
        for part in self.parts(body) {
            match self.k(part) {
                Kind::Decorator => self.decorator(part),
                Kind::ClassStaticBlock => {
                    if let Some(body) = part.child_by_field_name("body") {
                        let walk = self.walk;
                        self.walk.this = class;
                        self.walk.function = NONE;
                        self.walk.is_local = true;
                        self.walk.scope = self.add_scope(ScopeKind::Function, NONE);
                        let jumps = self.jumps.len();
                        self.statements(body);
                        self.jumps.truncate(jumps);
                        self.walk = walk;
                    }
                }
                _ => {
                    let (flow, assignments) = (self.walk.flow, self.assigned.len());
                    if !is_expression {
                        self.walk.flow = NONE;
                    }
                    self.member(part, &mut members);
                    self.join(flow, assignments);
                }
            }
        }
        self.decl(class).members = members.into();
        for (name, own) in around.into_iter().rev() {
            match own {
                Some(own) => self.privates.insert(name, own),
                None => self.privates.remove(&name),
            };
        }
    }

    fn member(&mut self, node: Node<'_>, members: &mut Vec<u32>) {
        let kind = self.k(node);
        let mut flags = 0;
        for token in node.children() {
            if token.is_named() {
                if node.child_by_field_name("name").map(|name| name.id()) == Some(token.id()) {
                    break;
                }
                if self.k(token) == Kind::AccessibilityModifier && self.text(token) != "public" {
                    flags |= flags::PRIVATE;
                }
                continue;
            }
            match token.kind() {
                "static" => flags |= flags::STATIC,
                "abstract" => flags |= flags::ABSTRACT,
                "async" => flags |= flags::ASYNC,
                "*" => flags |= flags::GENERATOR,
                "readonly" => flags |= flags::CONST,
                _ => {}
            }
        }
        if has_token(node, "?") {
            flags |= flags::OPTIONAL;
        }
        for decorator in node.children_by_field_name("decorator") {
            self.decorator(decorator);
        }
        match kind {
            Kind::IndexSignature => {
                let decl = self.add_decl(DeclKind::IndexSignature, "", flags);
                members.push(decl);
                self.within(decl, |this| {
                    this.walk.is_local = true;
                    let scope = this.add_scope(ScopeKind::Block, NONE);
                    this.walk.scope = scope;
                    if let Some(index) = node.child_by_field_name("index_type") {
                        let ty = this.ty(index);
                        this.decl(decl).default_type = ty;
                    }
                    if let Some(name) = node.child_by_field_name("name") {
                        let key = this.add_decl(DeclKind::Parameter, this.text(name), 0);
                        this.place(name, key);
                    }
                    if let Some(ty) = node.child_by_field_name("type") {
                        let ty = this.annotation(ty);
                        this.decl(decl).ty = ty;
                    }
                });
            }
            Kind::CallSignature | Kind::ConstructSignature => {
                let own = if kind == Kind::CallSignature {
                    DeclKind::CallSignature
                } else {
                    DeclKind::ConstructSignature
                };
                let decl = self.add_decl(own, "", flags);
                members.push(decl);
                self.function(decl, node, NONE);
            }
            Kind::FieldDefinition | Kind::PropertySignature => {
                let Some(name) = node.child_by_field_name("name") else {
                    return;
                };
                self.computed_name(name);
                let text = self.property_name(name);
                if text.is_none() {
                    flags |= flags::COMPUTED;
                }
                let text = text.unwrap_or("");
                let decl = self.add_decl(DeclKind::Property, text, flags);
                members.push(decl);
                if !text.is_empty() {
                    let own = self.member_name(name);
                    self.decl(decl).name = own;
                    self.declared.insert(own);
                    self.place(name, decl);
                }
                self.within(decl, |this| {
                    this.walk.this = decl;
                    let ty = node.child_by_field_name("type");
                    let ty = ty.map_or(NONE, |ty| this.annotation(ty));
                    this.decl(decl).ty = ty;
                    if let Some(value) = node.child_by_field_name("value") {
                        let context = this.typed_context(ty);
                        this.walk.flow = NONE;
                        let value = this.expr(value, context);
                        this.decl(decl).value = value;
                        this.decl(decl).flags |= flags::HAS_BODY;
                    }
                });
            }
            Kind::MethodDefinition | Kind::MethodSignature | Kind::AbstractMethod => {
                let Some(name) = node.child_by_field_name("name") else {
                    return;
                };
                self.computed_name(name);
                let text = self.property_name(name);
                if text.is_none() || self.uncertain_return_key(name) {
                    flags |= flags::COMPUTED;
                }
                let text = text.unwrap_or("");
                let is_class = self
                    .unit
                    .decls
                    .get(self.walk.parent as usize)
                    .is_some_and(|around| around.kind == DeclKind::Class);
                let own = if has_token(node, "get") {
                    DeclKind::Getter
                } else if has_token(node, "set") {
                    DeclKind::Setter
                } else if text == "constructor" && is_class && flags & flags::STATIC == 0 {
                    DeclKind::Constructor
                } else {
                    DeclKind::Method
                };
                let decl = self.add_decl(own, text, flags);
                members.push(decl);
                if !text.is_empty() {
                    if own != DeclKind::Constructor {
                        let own = self.member_name(name);
                        self.decl(decl).name = own;
                        self.declared.insert(own);
                    }
                    self.place(name, decl);
                }
                let first = self.unit.decls.len();
                self.function(decl, node, NONE);
                if own == DeclKind::Constructor {
                    let end = self.unit.decls.len();
                    for number in first..end {
                        let parameter = &self.unit.decls[number];
                        if parameter.has(flags::PARAMETER_PROPERTY) && parameter.parent == decl {
                            let around = self.walk.parent;
                            let parameter = &mut self.unit.decls[number];
                            parameter.parent = around;
                            parameter.flags &= !flags::LOCAL;
                            let name = parameter.name;
                            self.declared.insert(name);
                            members.push(number as u32);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn interface(&mut self, node: Node<'_>, flags: u32) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let decl = self.add_decl(DeclKind::Interface, self.text(name), flags);
        self.place(name, decl);
        self.bind(decl, self.walk.scope);
        if flags & flags::EXPORTED != 0 {
            self.export_local(decl);
        }
        self.within(decl, |this| {
            this.walk.this_type = decl;
            this.type_parameters(decl, node);
            if let Some(clause) = this.part(node, Kind::ExtendsTypeClause) {
                this.decl(decl).bases = this.types(clause);
            }
            if let Some(body) = node.child_by_field_name("body") {
                this.check_members(decl, body);
                let mut members = Vec::new();
                for part in this.parts(body) {
                    this.member(part, &mut members);
                }
                this.decl(decl).members = members.into();
            }
        });
    }

    /// Contextual type source for the function's return expressions.
    fn result_context(&mut self, function: u32) -> u32 {
        let decl = &self.unit.decls[function as usize];
        let object = &self.unit.decls[decl.parent as usize];
        let is_told = decl.ty != NONE
            || decl.context != NONE
            || (object.kind == DeclKind::Object && object.context != NONE);
        match is_told {
            true => self.add_context(Context::Result(function)),
            false => NONE,
        }
    }

    /// Whether a function is called where it is written, as in `(() => {})()`.
    fn runs_at_once(&self, function: Node<'_>) -> bool {
        let mut at = function;
        while let Some(around) = at.parent() {
            match self.k(around) {
                Kind::Parenthesized => at = around,
                Kind::Call => {
                    let called = around.child_by_field_name("function");
                    return called.is_some_and(|called| called.start_byte() == at.start_byte());
                }
                _ => return false,
            }
        }
        false
    }

    fn function(&mut self, decl: u32, node: Node<'_>, context: u32) {
        let walk = self.walk;
        let assignments = self.assigned.len();
        let jumps = std::mem::take(&mut self.jumps);
        self.decl(decl).context = context;
        self.walk.parent = decl;
        self.walk.is_const = false;
        let is_arrow = self.k(node) == Kind::ArrowFunction;
        if !is_arrow {
            self.walk.this = decl;
        }
        let mut own = 0;
        for token in node.children().filter(|token| !token.is_named()) {
            match token.kind() {
                "async" => own |= flags::ASYNC,
                "*" => own |= flags::GENERATOR,
                "=>" | "(" => break,
                _ => {}
            }
        }
        if is_arrow {
            own |= flags::ARROW;
        }
        self.decl(decl).flags |= own;
        self.type_parameters(decl, node);
        self.walk.is_local = true;
        self.walk.scope = self.add_scope(ScopeKind::Function, NONE);
        if matches!(
            self.k(node),
            Kind::FunctionDeclaration | Kind::GeneratorDeclaration
        ) {
            // Hoisted declarations can run before the enclosing conditions are tested.
            self.walk.flow = NONE;
        }
        // Captured names retain narrowing only if their values cannot change.
        self.add_flow(Fact::Function);
        let mut parameters = Vec::new();
        if let Some(parameter) = node.child_by_field_name("parameter") {
            let number = self.add_decl(DeclKind::Parameter, self.text(parameter), flags::UNTYPED);
            self.place(parameter, number);
            self.bind(number, self.walk.scope);
            parameters.push(number);
        }
        if let Some(list) = node.child_by_field_name("parameters") {
            for parameter in self.parts(list) {
                if matches!(
                    self.k(parameter),
                    Kind::RequiredParameter | Kind::OptionalParameter
                ) {
                    parameters.push(self.parameter(parameter));
                }
            }
        }
        self.decl(decl).members = parameters.into();
        let result = node
            .child_by_field_name("return_type")
            .or_else(|| node.child_by_field_name("type"));
        if let Some(result) = result {
            let ty = self.annotation(result);
            self.decl(decl).ty = ty;
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.decl(decl).flags |= flags::HAS_BODY;
            self.walk.function = decl;
            if self.k(body) == Kind::StatementBlock {
                if !self.gaps_in(body).is_empty() {
                    self.decl(decl).flags |= flags::BROKEN;
                }
                self.walk.scope = self.add_scope(ScopeKind::Body, NONE);
                if self.statements(body) {
                    self.decl(decl).flags |= flags::ENDS;
                }
            } else {
                let context = self.result_context(decl);
                let result = self.expr(body, context);
                self.decl(decl).results = Box::new([result]);
            }
        }
        self.walk = walk;
        self.jumps = jumps;
        if self.runs_at_once(node) {
            self.forget_assigned(assignments);
        } else {
            // Deferred function bodies do not invalidate the caller's current flow facts.
            self.assigned.truncate(assignments);
        }
    }

    fn parameter(&mut self, node: Node<'_>) -> u32 {
        for decorator in node.children_by_field_name("decorator") {
            self.decorator(decorator);
        }
        let mut flags = 0;
        let access = self.part(node, Kind::AccessibilityModifier);
        let is_property =
            access.is_some() || has_token(node, "readonly") || has_token(node, "override");
        if self.k(node) == Kind::OptionalParameter {
            flags |= flags::OPTIONAL;
        }
        let mut pattern = node.child_by_field_name("pattern");
        if let Some(rest) = pattern
            && self.k(rest) == Kind::RestPattern
        {
            flags |= flags::REST;
            pattern = self.parts(rest).next();
        }
        let ty = node.child_by_field_name("type");
        if ty.is_none() {
            flags |= flags::UNTYPED;
        }
        if has_token(node, "readonly") {
            flags |= flags::CONST;
        }
        let name = pattern.filter(|pattern| matches!(self.k(*pattern), Kind::Identifier));
        let is_this = pattern.is_some_and(|pattern| self.k(pattern) == Kind::This);
        if is_this {
            self.decl(self.walk.parent).flags |= flags::DYNAMIC_FUNCTION;
        }
        if is_property && name.is_some() {
            flags |= flags::PARAMETER_PROPERTY;
            if access.is_some_and(|access| self.text(access) != "public") {
                flags |= flags::PRIVATE;
            }
        }
        if name.is_none() && !is_this {
            flags |= flags::PATTERN;
        }
        let text = match name {
            Some(name) => self.text(name),
            None if is_this => "this",
            None => "",
        };
        let decl = self.add_decl(DeclKind::Parameter, text, flags);
        if let Some(name) = name {
            self.place(name, decl);
            self.bind(decl, self.walk.scope);
        }
        self.within(decl, |this| {
            let ty = ty.map_or(NONE, |ty| this.annotation(ty));
            this.decl(decl).ty = ty;
            let context = this.typed_context(ty);
            if let Some(value) = node.child_by_field_name("value") {
                let value = this.expr(value, context);
                this.decl(decl).value = value;
            }
        });
        if let Some(pattern) = pattern
            && name.is_none()
            && !is_this
        {
            let source = self.add_expr(Expr::Parameter(decl));
            let scope = self.walk.scope;
            self.pattern(pattern, source, Target::Declare(0, scope));
        }
        decl
    }

    // Patterns.

    /// Lower destructuring for both declarations and assignments.
    fn pattern(&mut self, node: Node<'_>, source: u32, target: Target) {
        match self.k(node) {
            Kind::ObjectPattern => {
                let mut taken = Vec::new();
                for part in self.parts(node) {
                    self.object_pattern_part(part, source, target, &mut taken);
                }
            }
            Kind::ArrayPattern => {
                let mut index = 0;
                for part in node.children() {
                    if part.is_extra() {
                        continue;
                    }
                    if !part.is_named() {
                        index += u32::from(part.kind() == ",");
                        continue;
                    }
                    match self.k(part) {
                        Kind::RestPattern => {
                            let rest = self.add_expr(Expr::RestElements(source));
                            if let Some(inner) = self.parts(part).next() {
                                self.pattern(inner, rest, target);
                            }
                        }
                        Kind::AssignmentPattern | Kind::Assignment => {
                            let (left, default) = self.with_default(part);
                            let value = self.add_expr(Expr::Indexed {
                                source,
                                index,
                                default,
                            });
                            if let Some(left) = left {
                                self.pattern(left, value, target);
                            }
                        }
                        _ => {
                            let value = self.add_expr(Expr::Indexed {
                                source,
                                index,
                                default: NONE,
                            });
                            self.pattern(part, value, target);
                        }
                    }
                }
            }
            Kind::Identifier | Kind::ShorthandPattern | Kind::Undefined => match target {
                Target::Declare(flags, scope) => {
                    let decl = self.add_decl(DeclKind::Variable, self.text(node), flags);
                    self.decl(decl).value = source;
                    self.decl(decl).flags |= flags::HAS_BODY;
                    self.constant(decl);
                    self.place(node, decl);
                    self.bind(decl, scope);
                    if flags & flags::EXPORTED != 0 {
                        self.export_local(decl);
                    }
                }
                Target::Assign => {
                    let name = self.name(self.text(node));
                    self.mention(span_of(node), Mention::Value(name));
                    self.assigned(node, name, source);
                }
            },
            Kind::RestPattern => {
                if let Some(inner) = self.parts(node).next() {
                    self.pattern(inner, source, target);
                }
            }
            // Assignment patterns can initially parse as object or array literals.
            Kind::Object | Kind::Array => {}
            _ => {
                let place = self.expr(node, NONE);
                self.assigned(node, place, source);
            }
        }
    }

    /// `left = default` in a pattern.
    fn with_default<'t>(&mut self, node: Node<'t>) -> (Option<Node<'t>>, u32) {
        let left = node.child_by_field_name("left");
        let right = node.child_by_field_name("right");
        let (flow, assignments) = (self.walk.flow, self.assigned.len());
        let right = right.map_or(NONE, |right| self.expr(right, NONE));
        self.join(flow, assignments);
        (left, right)
    }

    /// Check for `?.` before a call's arguments or an element's index.
    fn is_optional(&self, node: Node<'_>) -> bool {
        let mut at = node;
        // Treat chains beyond the traversal limit as potentially optional.
        for _ in 0..200 {
            if self.has_chain(at) {
                return true;
            }
            let inner = at.child_by_field_name("function");
            let inner = inner.or_else(|| at.child_by_field_name("object"));
            match inner {
                Some(inner) => at = inner,
                None if self.k(at) == Kind::NonNull => match self.parts(at).next() {
                    Some(inner) => at = inner,
                    None => return false,
                },
                None => return false,
            }
        }
        true
    }

    fn object_pattern_part(
        &mut self,
        node: Node<'_>,
        source: u32,
        target: Target,
        taken: &mut Vec<Name>,
    ) {
        match self.k(node) {
            Kind::ShorthandPattern | Kind::ObjectAssignmentPattern => {
                let (name, default) = if self.k(node) == Kind::ShorthandPattern {
                    (Some(node), NONE)
                } else {
                    self.with_default(node)
                };
                let Some(name) = name else {
                    return;
                };
                let text = Name::of(self.text(name));
                taken.push(text);
                let value = self.add_expr(Expr::Picked {
                    source,
                    name: text,
                    default,
                });
                self.pattern(name, value, target);
                self.mention(span_of(name), Mention::Value(value));
            }
            Kind::PairPattern => {
                let (Some(key), Some(value)) = (
                    node.child_by_field_name("key"),
                    node.child_by_field_name("value"),
                ) else {
                    return;
                };
                let (inner, default) = match self.k(value) {
                    Kind::AssignmentPattern => self.with_default(value),
                    _ => (Some(value), NONE),
                };
                self.computed_name(key);
                let picked = match self.property_name(key) {
                    Some(name) => {
                        let name = Name::of(name);
                        taken.push(name);
                        let picked = self.add_expr(Expr::Picked {
                            source,
                            name,
                            default,
                        });
                        let span = match self.string(key) {
                            Some((_, span)) => span,
                            None => span_of(key),
                        };
                        self.mention(span, Mention::Value(picked));
                        picked
                    }
                    None => self.add_expr(Expr::Unknown),
                };
                if let Some(inner) = inner {
                    let target = match target {
                        Target::Declare(flags, scope) if self.k(key) == Kind::ComputedName => {
                            Target::Declare(flags & !flags::DIRECT_INIT, scope)
                        }
                        _ => target,
                    };
                    self.pattern(inner, picked, target);
                }
            }
            Kind::RestPattern => {
                // Bound the copied list of keys excluded from `...rest`.
                taken.truncate(64);
                let rest = self.add_expr(Expr::Rest {
                    source,
                    names: taken.clone().into(),
                });
                if let Some(inner) = self.parts(node).next() {
                    self.pattern(inner, rest, target);
                }
            }
            _ => {}
        }
    }

    /// Record assignments that invalidate earlier narrowing.
    fn assigned(&mut self, mut left: Node<'_>, mut target: u32, value: u32) {
        // The asserted type supplies context to the RHS, but `(alias as T) = ...`
        // still writes the underlying name, even inside an earlier closure.
        if matches!(
            self.unit.exprs[target as usize],
            Expr::Typed(_) | Expr::NonNull(_) | Expr::Same(_)
        ) {
            while let Some(inner) = match self.k(left) {
                Kind::Parenthesized | Kind::AsExpression | Kind::NonNull | Kind::Satisfies => {
                    self.parts(left).next()
                }
                Kind::TypeAssertion => self.parts(left).last(),
                _ => None,
            } {
                left = inner;
            }
            if self.k(left) == Kind::Identifier {
                target = self.name(self.text(left));
            }
        }
        let names = match &self.unit.exprs[target as usize] {
            Expr::Name { binding, .. } => name_bit(binding.name),
            _ => self.names_in(target, 0),
        };
        self.assigned.push(names);
        match self.unit.exprs[target as usize] {
            Expr::Name { binding, .. } => {
                let found = self.look_up(binding.name, self.walk.scope, Meaning::VALUE);
                if let Some(local) = found.and_then(|(local, _)| some(local)) {
                    self.decl(local).flags |= flags::REASSIGNED;
                    let value = match self.is_empty_list(local) {
                        true => self.elements_of(value),
                        false => value,
                    };
                    self.gets_value(local, value);
                }
            }
            Expr::Element { object, .. } => {
                if let Some(list) = self.list_in(object) {
                    self.gets_value(list, value);
                }
            }
            Expr::Member { object, name, .. } => {
                if let Expr::Name { binding, .. } = &self.unit.exprs[object as usize] {
                    self.given.push((binding.name, name));
                }
            }
            _ => {}
        }
        self.add_flow(Fact::Assigned { target, value });
    }

    /// Track names narrowed through a constant such as `const isA = x.type === "a"`.
    fn constant(&mut self, number: u32) {
        let decl = &self.unit.decls[number as usize];
        let name = decl.name;
        if decl.has(flags::CONST) && decl.ty == NONE && decl.value != NONE {
            let names = self.names_in(decl.value, 0);
            if names != 0 {
                *self.constants.entry(name).or_default() |= names;
            }
        }
    }

    /// Record writes used to infer an untyped variable or initially empty array.
    fn gets_value(&mut self, local: u32, value: u32) {
        let is_list = self.is_empty_list(local);
        let is_same_function = is_list
            || self.nearest_function(self.unit.decls[local as usize].parent)
                == self.nearest_function(self.walk.parent);
        let is_seen_elsewhere = self.is_seen_elsewhere(local);
        let decl = self.decl(local);
        if decl.kind == DeclKind::Variable
            && decl.ty == NONE
            && (decl.value == NONE || is_list)
            && is_same_function
            && !is_seen_elsewhere
            && decl.results[..] != [NONE]
        {
            let mut results = std::mem::take(&mut decl.results).into_vec();
            results.push(value);
            if results.len() > MAX_ASSIGNED {
                // `[NONE]` disables further inference instead of retaining an incomplete list.
                results = vec![NONE];
            }
            decl.results = results.into();
        }
    }

    /// Whether other statements of the module can also set a variable.
    fn is_seen_elsewhere(&self, local: u32) -> bool {
        let decl = &self.unit.decls[local as usize];
        !decl.has(flags::LOCAL) && (decl.parent != NONE || self.names.contains_key(&(0, decl.name)))
    }

    /// An unannotated `const list = []` or `let list = []` with unit-local writes.
    fn is_empty_list(&self, local: u32) -> bool {
        let decl = &self.unit.decls[local as usize];
        let value = self.unit.exprs.get(decl.value as usize);
        decl.kind == DeclKind::Variable
            && decl.ty == NONE
            && !self.is_seen_elsewhere(local)
            && matches!(value, Some(Expr::Array { elements, .. }) if elements.is_empty())
    }

    /// Resolve an expression to a local array eligible for element inference.
    fn list_in(&self, expr: u32) -> Option<u32> {
        let Some(Expr::Name { binding, .. }) = self.unit.exprs.get(expr as usize) else {
            return None;
        };
        let (local, _) = self.look_up(binding.name, self.walk.scope, Meaning::VALUE)?;
        some(local).filter(|local| self.is_empty_list(*local))
    }

    fn elements_of(&mut self, list: u32) -> u32 {
        self.add_expr(Expr::Iterated {
            over: list,
            is_async: false,
        })
    }

    /// The function around a declaration, or [`NONE`].
    fn nearest_function(&self, mut at: u32) -> u32 {
        while at != NONE {
            let decl = &self.unit.decls[at as usize];
            if decl.kind.is_function() {
                return at;
            }
            at = decl.parent;
        }
        NONE
    }

    // Types.

    fn annotation(&mut self, node: Node<'_>) -> u32 {
        match self.k(node) {
            Kind::TypeAnnotation
            | Kind::OptingTypeAnnotation
            | Kind::OmittingTypeAnnotation
            | Kind::AddingTypeAnnotation
            | Kind::TypePredicateAnnotation
            | Kind::AssertsAnnotation
            | Kind::Other => match self.parts(node).next() {
                Some(inner) => self.ty(inner),
                None => NONE,
            },
            _ => self.ty(node),
        }
    }

    fn types(&mut self, node: Node<'_>) -> Box<[u32]> {
        self.parts(node).map(|part| self.ty(part)).collect()
    }

    /// Only direct literal keys count, not strings inside other type expressions.
    fn pick_keys(&mut self, keys: Node<'_>, pick: u32, object: u32) {
        let mut pending = vec![keys];
        while let Some(node) = pending.pop() {
            if matches!(
                self.k(node),
                Kind::UnionType | Kind::ParenthesizedType | Kind::LiteralType
            ) {
                pending.extend(self.parts(node));
            } else if let Some((text, span)) = self.string(node) {
                let name = Name::of(text);
                self.mention(span, Mention::PickKey { pick, object, name });
            }
        }
    }

    /// Lower a possibly qualified name.
    fn entity(&mut self, node: Node<'_>, meaning: Meaning) -> u32 {
        match self.k(node) {
            Kind::NestedTypeIdentifier | Kind::NestedIdentifier | Kind::Member => {
                let left = node
                    .child_by_field_name("module")
                    .or_else(|| node.child_by_field_name("object"));
                let right = node
                    .child_by_field_name("name")
                    .or_else(|| node.child_by_field_name("property"));
                let (Some(left), Some(right)) = (left, right) else {
                    return NONE;
                };
                let left = self.entity(left, Meaning::NAMESPACE);
                let name = Name::of(self.text(right));
                let number = self.add_type(Type::Qualified { left, name });
                self.mention(span_of(right), Mention::Type(number, meaning));
                number
            }
            Kind::Call => {
                // The grammar parses `import("x")` as a call even in a type.
                let arguments = node.child_by_field_name("arguments");
                let source = arguments.and_then(|arguments| self.parts(arguments).next());
                match source.and_then(|source| self.module_specifier(source)) {
                    Some(module) => {
                        let name = self.specifier_name(module);
                        self.add_type(Type::Import(name))
                    }
                    None => self.add_type(Type::Keyword(Keyword::Any)),
                }
            }
            _ => {
                // Split a single parser token containing a qualified name.
                let start = node.start_byte();
                let mut parts = self.text(node).split('.');
                let first = parts.next().unwrap_or("");
                let mut end = start + first.len();
                let mut rest = parts.peekable();
                let own = if rest.peek().is_some() {
                    Meaning::NAMESPACE
                } else {
                    meaning
                };
                let mut number = self.plain_entity(first, span(start, end), own);
                while let Some(part) = rest.next() {
                    let place = span(end + 1, end + 1 + part.len());
                    end += 1 + part.len();
                    let own = if rest.peek().is_some() {
                        Meaning::NAMESPACE
                    } else {
                        meaning
                    };
                    let name = Name::of(part);
                    number = self.add_type(Type::Qualified { left: number, name });
                    self.mention(place, Mention::Type(number, own));
                }
                number
            }
        }
    }

    fn plain_entity(&mut self, text: &str, span: Span, meaning: Meaning) -> u32 {
        if self.is_hidden(text) {
            self.mention(span, Mention::Unknown);
            return self.add_type(Type::Lost);
        }
        let binding = Binding {
            name: Name::of(text),
            local: NONE,
            within: NONE,
        };
        let number = self.add_type(Type::Name(binding));
        let entry = (Pending::Type(number), self.walk.scope, meaning);
        self.pending.push(entry);
        self.mention(span, Mention::Type(number, meaning));
        number
    }

    fn ty(&mut self, node: Node<'_>) -> u32 {
        let ty = match self.k(node) {
            Kind::PredefinedType => Type::Keyword(match self.text(node) {
                "any" => Keyword::Any,
                "unknown" => Keyword::Unknown,
                "never" => Keyword::Never,
                "void" => Keyword::Void,
                "string" => Keyword::String,
                "number" => Keyword::Number,
                "boolean" => Keyword::Boolean,
                "object" => Keyword::Object,
                "bigint" => Keyword::BigInt,
                "undefined" => Keyword::Undefined,
                "symbol" => Keyword::Symbol,
                _ => Keyword::UniqueSymbol,
            }),
            Kind::TypeIdentifier if self.text(node) == "bigint" => Type::Keyword(Keyword::BigInt),
            Kind::TypeIdentifier
            | Kind::Identifier
            | Kind::NestedTypeIdentifier
            | Kind::NestedIdentifier
            | Kind::Member => return self.entity(node, Meaning::TYPE),
            Kind::Call => return self.entity(node, Meaning::TYPE),
            Kind::GenericType => {
                let name = node.child_by_field_name("name");
                let entity = name.map_or(NONE, |name| self.entity(name, Meaning::TYPE));
                let list = node.child_by_field_name("type_arguments");
                let arguments = list.map_or(Box::default(), |list| self.types(list));
                if let Type::Name(binding) = &self.unit.types[entity as usize]
                    && binding.name == WORDS.pick
                    && let [object, _] = arguments.as_ref()
                    && let Some(keys) = list.and_then(|list| self.parts(list).nth(1))
                {
                    self.pick_keys(keys, entity, *object);
                }
                Type::Reference {
                    name: entity,
                    arguments,
                }
            }
            Kind::LiteralType => match self.parts(node).next() {
                Some(literal) => match self.k(literal) {
                    Kind::StringLiteral => match self.string(literal) {
                        Some((text, _)) => Type::Text(Name::of(text)),
                        None => Type::Keyword(Keyword::String),
                    },
                    Kind::Number => Type::Number(Name::of(self.text(literal))),
                    Kind::True => Type::Keyword(Keyword::True),
                    Kind::False => Type::Keyword(Keyword::False),
                    Kind::Null => Type::Keyword(Keyword::Null),
                    Kind::Undefined => Type::Keyword(Keyword::Undefined),
                    _ => Type::Number(Name::of(self.text(literal))),
                },
                None => return NONE,
            },
            Kind::ReadonlyType
                if self
                    .parts(node)
                    .next()
                    .is_some_and(|inner| self.k(inner) == Kind::ArrayType) =>
            {
                let list = self.parts(node).next();
                let element = list.and_then(|list| self.parts(list).next());
                Type::ReadonlyArray(element.map_or(NONE, |element| self.ty(element)))
            }
            Kind::ParenthesizedType | Kind::ReadonlyType | Kind::OptionalType => {
                return match self.parts(node).next() {
                    Some(inner) => self.ty(inner),
                    None => NONE,
                };
            }
            Kind::ArrayType => {
                let element = self.parts(node).next();
                let element = element.map_or(NONE, |element| self.ty(element));
                Type::Array(element)
            }
            Kind::TupleType => {
                let mut all = Vec::new();
                for part in self.parts(node) {
                    all.push(self.tuple_part(part));
                }
                Type::Tuple(all.into())
            }
            kind @ (Kind::UnionType | Kind::IntersectionType) => {
                // `a | b | c` is nested to the left.
                let mut nodes = Vec::new();
                let mut left = Some(node);
                while let Some(at) = left {
                    let mut parts = self.parts(at).collect::<Vec<_>>();
                    parts.reverse();
                    left = parts.pop_if(|part| self.k(*part) == kind);
                    nodes.append(&mut parts);
                }
                nodes.reverse();
                let all = nodes.into_iter().map(|node| self.ty(node)).collect();
                if kind == Kind::UnionType {
                    Type::Union(all)
                } else {
                    Type::Intersection(all)
                }
            }
            Kind::KeyofType => {
                let inner = self.parts(node).next();
                Type::KeyOf(inner.map_or(NONE, |inner| self.ty(inner)))
            }
            Kind::LookupType => {
                let mut parts = self.parts(node);
                let object = parts.next().map_or(NONE, |object| self.ty(object));
                let index = parts.next();
                let key = index.map_or(NONE, |index| self.ty(index));
                let number = self.add_type(Type::Access { object, index: key });
                if let Some(literal) = index.and_then(|index| self.parts(index).next())
                    && let Some((_, span)) = self.string(literal)
                {
                    self.mention(span, Mention::Key(number));
                }
                return number;
            }
            Kind::TypeQuery => {
                let Some(inner) = self.parts(node).next() else {
                    return NONE;
                };
                if self.k(inner) == Kind::Call || self.text(inner).starts_with("import(") {
                    let value = self.entity(inner, Meaning::VALUE);
                    return self.add_type(Type::ValueOf(value));
                }
                if self.k(inner) == Kind::Identifier {
                    // A type query reads the binding but cannot pass its value to an alias.
                    let value = self.name(self.text(inner));
                    self.mention(span_of(inner), Mention::Receiver(value));
                    return self.add_type(Type::Query(value));
                }
                Type::Query(self.expr(inner, NONE))
            }
            Kind::ObjectType => return self.object_type(node),
            kind @ (Kind::FunctionType | Kind::ConstructorType) => {
                let own = if kind == Kind::FunctionType {
                    DeclKind::FunctionType
                } else {
                    DeclKind::ConstructorType
                };
                let decl = self.add_decl(own, "", 0);
                self.function(decl, node, NONE);
                Type::Declared(decl)
            }
            Kind::ConditionalType => return self.conditional_type(node),
            Kind::InferType => {
                let mut parts = self.parts(node);
                let Some(name) = parts.next() else {
                    return NONE;
                };
                let bound = parts.next();
                // Repeated `infer X` binds one type parameter.
                let (scope, parent) = self.walk.infers;
                let known = self.names.get(&(scope, Name::of(self.text(name))));
                if let Some(Slot { first, .. }) = known.copied() {
                    self.mention(span_of(name), Mention::Declaration(first));
                    return self.add_type(Type::Infer(first));
                }
                let decl = self.add_decl(DeclKind::TypeParameter, self.text(name), 0);
                // Nest `infer` declarations so the conditional branch can see all of them.
                self.decl(decl).parent = self.inferred.last().copied().unwrap_or(parent);
                self.place(name, decl);
                if scope != 0 {
                    self.inferred.push(decl);
                    self.bind(decl, scope);
                }
                if let Some(bound) = bound {
                    let ty = self.ty(bound);
                    self.decl(decl).ty = ty;
                }
                Type::Infer(decl)
            }
            Kind::TypePredicate => {
                let name = node.child_by_field_name("name");
                let text = name.map_or("", |name| self.text(name));
                if let Some(name) = name
                    && text != "this"
                {
                    self.parameter_name(name);
                }
                let ty = node.child_by_field_name("type");
                let ty = ty.map_or(NONE, |ty| self.ty(ty));
                Type::Predicate {
                    name: Name::of(if text == "this" { "" } else { text }),
                    ty,
                    asserts: false,
                }
            }
            Kind::Asserts => {
                return match self.parts(node).next() {
                    Some(inner) if self.k(inner) == Kind::TypePredicate => {
                        let number = self.ty(inner);
                        if let Type::Predicate { asserts, .. } =
                            &mut self.unit.types[number as usize]
                        {
                            *asserts = true;
                        }
                        number
                    }
                    Some(inner) => {
                        let mut text = "";
                        if self.k(inner) == Kind::Identifier {
                            self.parameter_name(inner);
                            text = self.text(inner);
                        }
                        self.add_type(Type::Predicate {
                            name: Name::of(text),
                            ty: NONE,
                            asserts: true,
                        })
                    }
                    None => self.add_type(Type::Keyword(Keyword::Void)),
                };
            }
            Kind::ThisType | Kind::This => match some(self.walk.this_type) {
                Some(around) => Type::This(around),
                None => return NONE,
            },
            Kind::TemplateLiteralType => {
                for part in self.parts(node) {
                    if self.k(part) == Kind::TemplateType
                        && let Some(inner) = self.parts(part).next()
                    {
                        self.ty(inner);
                    }
                }
                Type::Template
            }
            Kind::RestType => {
                return match self.parts(node).next() {
                    Some(inner) => self.ty(inner),
                    None => NONE,
                };
            }
            Kind::StringLiteral => match self.string(node) {
                Some((text, _)) => Type::Text(Name::of(text)),
                None => Type::Keyword(Keyword::String),
            },
            Kind::Number => Type::Number(Name::of(self.text(node))),
            _ => return NONE,
        };
        self.add_type(ty)
    }

    /// The parameter in `x is T`.
    fn parameter_name(&mut self, name: Node<'_>) {
        let binding = Binding {
            name: Name::of(self.text(name)),
            local: NONE,
            within: NONE,
        };
        self.mention(span_of(name), Mention::Binding(binding));
        let number = self.mentions.len() as u32 - 1;
        let entry = (Pending::Mention(number), self.walk.scope, Meaning::VALUE);
        self.pending.push(entry);
    }

    fn tuple_part(&mut self, node: Node<'_>) -> Part {
        match self.k(node) {
            Kind::RequiredParameter | Kind::OptionalParameter => {
                let is_rest = node
                    .child_by_field_name("name")
                    .is_some_and(|name| self.k(name) == Kind::RestPattern);
                let ty = node.child_by_field_name("type");
                Part {
                    ty: ty.map_or(NONE, |ty| self.annotation(ty)),
                    is_rest,
                }
            }
            Kind::OptionalType => {
                let ty = self.ty(node);
                let missing = self.add_type(Type::Keyword(Keyword::Undefined));
                Part {
                    ty: self.add_type(Type::Union(Box::new([ty, missing]))),
                    is_rest: false,
                }
            }
            kind => Part {
                ty: self.ty(node),
                is_rest: kind == Kind::RestType,
            },
        }
    }

    fn conditional_type(&mut self, node: Node<'_>) -> u32 {
        let part = |this: &mut Self, name: &str| {
            let node = node.child_by_field_name(name);
            node.map_or(NONE, |node| this.ty(node))
        };
        let check = part(self, "left");
        let walk = self.walk;
        let outer = std::mem::take(&mut self.inferred);
        let scope = self.add_scope(ScopeKind::Block, NONE);
        self.walk.scope = scope;
        self.walk.infers = (scope, walk.parent);
        let extends = part(self, "right");
        let inferred = std::mem::replace(&mut self.inferred, outer);
        self.walk.infers = walk.infers;
        self.walk.parent = inferred.last().copied().unwrap_or(walk.parent);
        let yes = part(self, "consequence");
        self.walk.scope = walk.scope;
        self.walk.parent = walk.parent;
        let no = part(self, "alternative");
        let inferred = inferred.into();
        self.add_type(Type::Conditional {
            check,
            extends,
            yes,
            no,
            inferred,
        })
    }

    fn object_type(&mut self, node: Node<'_>) -> u32 {
        let mut parts = self.parts(node);
        if let Some(only) = parts.next()
            && let Some(clause) = self.part(only, Kind::MappedTypeClause)
        {
            return self.mapped_type(only, clause);
        }
        let decl = self.add_decl(DeclKind::ObjectType, "", 0);
        self.check_members(decl, node);
        self.within(decl, |this| {
            let mut members = Vec::new();
            for part in this.parts(node) {
                this.member(part, &mut members);
            }
            this.decl(decl).members = members.into();
        });
        self.add_type(Type::Declared(decl))
    }

    fn mapped_type(&mut self, node: Node<'_>, clause: Node<'_>) -> u32 {
        let scope = self.walk.scope;
        self.walk.scope = self.add_scope(ScopeKind::Block, NONE);
        let over = clause.child_by_field_name("type");
        let over = over.map_or(NONE, |over| self.ty(over));
        let name = clause.child_by_field_name("name");
        let text = name.map_or("", |name| self.text(name));
        let parameter = self.add_decl(DeclKind::TypeParameter, text, 0);
        self.decl(parameter).ty = over;
        if let Some(name) = name {
            self.place(name, parameter);
            self.bind(parameter, self.walk.scope);
        }
        let parent = std::mem::replace(&mut self.walk.parent, parameter);
        let renamed = clause.child_by_field_name("alias");
        let renamed = renamed.map_or(NONE, |renamed| self.ty(renamed));
        let template = node.child_by_field_name("type");
        let optional = template.and_then(|template| match self.k(template) {
            Kind::OptingTypeAnnotation | Kind::AddingTypeAnnotation => Some(true),
            Kind::OmittingTypeAnnotation => Some(false),
            _ => None,
        });
        let template = template.map_or(NONE, |template| match self.parts(template).next() {
            Some(inner) => self.ty(inner),
            None => NONE,
        });
        self.walk.scope = scope;
        self.walk.parent = parent;
        self.add_type(Type::Mapped {
            parameter,
            over,
            renamed,
            template,
            optional,
        })
    }

    // Expressions.

    /// An arrow captures its enclosing receiver. A `super` call also passes it.
    fn dynamic_receiver(&mut self) -> u32 {
        let owner = self.walk.this;
        let decl = &self.unit.decls[owner as usize];
        if decl.kind == DeclKind::Function
            || decl.kind == DeclKind::Method
                && self.unit.decls[decl.parent as usize].kind == DeclKind::Object
        {
            self.decl(owner).flags |= flags::DYNAMIC_FUNCTION;
        }
        owner
    }

    fn expr(&mut self, node: Node<'_>, context: u32) -> u32 {
        let expr = match self.k(node) {
            Kind::Identifier => {
                let number = self.name(self.text(node));
                self.mention(span_of(node), Mention::Value(number));
                return number;
            }
            Kind::Parenthesized => {
                return match self.parts(node).next() {
                    Some(inner) => self.expr(inner, context),
                    None => self.add_expr(Expr::Unknown),
                };
            }
            Kind::Sequence => {
                let mut last = NONE;
                for part in self.parts(node) {
                    last = self.expr(part, NONE);
                }
                if last != NONE {
                    return last;
                }
                Expr::Unknown
            }
            Kind::This => Expr::This {
                owner: self.dynamic_receiver(),
                flow: self.walk.flow,
            },
            Kind::Super => Expr::Super(self.dynamic_receiver()),
            Kind::StringLiteral => match self.string(node) {
                Some((text, _)) => Expr::Text(Name::of(text)),
                None => Expr::Keyword(Keyword::String),
            },
            Kind::Number => Expr::Number(Name::of(self.text(node))),
            Kind::True => Expr::Keyword(Keyword::True),
            Kind::False => Expr::Keyword(Keyword::False),
            Kind::Null => Expr::Keyword(Keyword::Null),
            Kind::Undefined => Expr::Keyword(Keyword::Undefined),
            Kind::TemplateString => {
                for part in self.parts(node) {
                    if self.k(part) == Kind::TemplateSubstitution {
                        for inner in self.parts(part) {
                            self.expr(inner, NONE);
                        }
                    }
                }
                Expr::Keyword(Keyword::String)
            }
            Kind::Member => return self.member_expression(node),
            Kind::Subscript => return self.subscript(node),
            Kind::Call => return self.call(node, context),
            Kind::New => {
                let first = self.mentions.len();
                let callee = node.child_by_field_name("constructor");
                let callee = callee.map_or(NONE, |callee| self.expr(callee, NONE));
                let types = node.child_by_field_name("type_arguments");
                let types = types.map_or(Box::default(), |types| self.types(types));
                let number = self.add_expr(Expr::Unknown);
                let arguments =
                    self.arguments(node.child_by_field_name("arguments"), number, false);
                self.unit.exprs[number as usize] = Expr::New {
                    callee,
                    arguments,
                    type_arguments: types,
                    context,
                };
                let is_name = |mention: &&Mentioned| mention.what == Mention::Value(callee);
                if let Some(name) = self.mentions[first..].iter().find(is_name) {
                    self.mention(name.span, Mention::Constructed(callee));
                }
                return number;
            }
            Kind::Object => return self.object(node, context),
            Kind::Array => {
                let mut elements = Vec::new();
                for part in self.parts(node) {
                    let inner = match some(context) {
                        Some(context) => {
                            let index = elements.len() as u32;
                            self.add_context(Context::Element {
                                array: context,
                                index,
                            })
                        }
                        None => NONE,
                    };
                    elements.push(self.expr(part, inner));
                }
                Expr::Array {
                    elements: elements.into(),
                    is_const: self.walk.is_const,
                }
            }
            Kind::Spread => {
                let inner = self.parts(node).next();
                Expr::Spread(inner.map_or(NONE, |inner| self.expr(inner, NONE)))
            }
            Kind::ArrowFunction | Kind::FunctionExpression | Kind::GeneratorFunction => {
                let name = node.child_by_field_name("name");
                let text = name.map_or("", |name| self.text(name));
                let decl = self.add_decl(DeclKind::Function, text, flags::EXPRESSION);
                let scope = self.walk.scope;
                if let Some(name) = name {
                    if self.k(node) == Kind::FunctionExpression
                        && self.walk.function != NONE
                        && node
                            .parent()
                            .is_some_and(|part| self.k(part) == Kind::Return)
                    {
                        self.decl(decl).flags |= flags::RETURNED;
                    }
                    self.walk.scope = self.add_scope(ScopeKind::Block, NONE);
                    self.place(name, decl);
                    self.bind(decl, self.walk.scope);
                }
                self.function(decl, node, context);
                self.walk.scope = scope;
                Expr::Declared(decl)
            }
            Kind::Class => {
                let decl = self.class(node, 0, true);
                Expr::Declared(decl)
            }
            Kind::AsExpression => {
                let mut parts = self.parts(node);
                let value = parts.next();
                match parts.next() {
                    Some(ty) => {
                        // The asserted type supplies context for the expression.
                        let ty = self.ty(ty);
                        let context = self.typed_context(ty);
                        value.map(|value| self.expr(value, context));
                        Expr::Typed(ty)
                    }
                    None => {
                        let was_const = std::mem::replace(&mut self.walk.is_const, true);
                        let value = value.map_or(NONE, |value| self.expr(value, context));
                        self.walk.is_const = was_const;
                        Expr::Same(value)
                    }
                }
            }
            Kind::TypeAssertion => {
                let mut parts = self.parts(node);
                let ty = parts.next().and_then(|list| self.parts(list).next());
                let ty = ty.map_or(NONE, |ty| self.ty(ty));
                let context = self.typed_context(ty);
                parts.next().map(|value| self.expr(value, context));
                Expr::Typed(ty)
            }
            Kind::Satisfies => {
                let mut parts = self.parts(node);
                let value = parts.next();
                let ty = parts.next().map_or(NONE, |ty| self.ty(ty));
                let context = self.typed_context(ty);
                Expr::Same(value.map_or(NONE, |value| self.expr(value, context)))
            }
            Kind::NonNull => match self.parts(node).next() {
                Some(inner) => Expr::NonNull(self.expr(inner, context)),
                None => Expr::Unknown,
            },
            Kind::Instantiation => {
                let mut parts = self.parts(node);
                let function = parts.next();
                let function = function.map_or(NONE, |function| self.expr(function, NONE));
                let types = node.child_by_field_name("type_arguments");
                let types = types.map_or(Box::default(), |types| self.types(types));
                Expr::Instantiated {
                    function,
                    arguments: types,
                }
            }
            Kind::Await => match self.parts(node).next() {
                Some(inner) => Expr::Await(self.expr(inner, NONE)),
                None => Expr::Unknown,
            },
            Kind::Yield => {
                let value = self.parts(node).next();
                let value = value.map(|value| self.expr(value, NONE));
                if let (Some(value), Some(function)) = (value, some(self.walk.function)) {
                    let value = if has_token(node, "*") {
                        self.add_expr(Expr::Iterated {
                            over: value,
                            is_async: false,
                        })
                    } else {
                        value
                    };
                    self.yields.push((function, value));
                }
                Expr::Unknown
            }
            Kind::Unary => {
                let operator = node.child_by_field_name("operator");
                let operator = operator.map_or("", |operator| self.text(operator));
                let inner = node.child_by_field_name("argument");
                let inner = inner.map_or(NONE, |inner| self.expr(inner, NONE));
                match operator {
                    "!" => Expr::Not(inner),
                    "typeof" => Expr::TypeOf(inner),
                    "void" => Expr::Keyword(Keyword::Undefined),
                    "delete" => Expr::Keyword(Keyword::Boolean),
                    _ => Expr::Keyword(Keyword::Number),
                }
            }
            Kind::Update => {
                if let Some(inner) = node.child_by_field_name("argument") {
                    let target = self.expr(inner, NONE);
                    let value = self.add_expr(Expr::Keyword(Keyword::Number));
                    self.assigned(inner, target, value);
                }
                Expr::Keyword(Keyword::Number)
            }
            Kind::Binary => return self.binary(node, context),
            Kind::Assignment => {
                let right = node.child_by_field_name("right");
                let left = node.child_by_field_name("left");
                return match left {
                    Some(left)
                        if matches!(self.k(left), Kind::ObjectPattern | Kind::ArrayPattern) =>
                    {
                        let value = right.map_or(NONE, |right| self.expr(right, NONE));
                        self.pattern(left, value, Target::Assign);
                        value
                    }
                    Some(left) => {
                        let first = self.mentions.len();
                        let target = self.expr(left, NONE);
                        let context = self.add_context(Context::Target(target));
                        let value = right.map_or(NONE, |right| self.expr(right, context));
                        // A nested assignment can leak either the promise or its result.
                        if self.module == 0
                            && self.k(left) == Kind::Identifier
                            && let Some(rhs) = right
                            && self.k(rhs) == Kind::Await
                            && self
                                .parts(rhs)
                                .next()
                                .is_some_and(|call| self.k(call) == Kind::Call)
                            && node
                                .parent()
                                .is_some_and(|p| self.k(p) == Kind::ExpressionStatement)
                        {
                            self.awaited_assignments
                                .push((self.unit_number(), target, value));
                        }
                        if self.module == 0
                            && self.direct_function(right, value)
                            && self.k(left) == Kind::Member
                            && let Expr::Member {
                                object,
                                name,
                                is_chain: false,
                                ..
                            } = self.unit.exprs[target as usize]
                            && let Expr::Name { binding, .. } = self.unit.exprs[object as usize]
                            && left
                                .child_by_field_name("object")
                                .is_some_and(|node| self.k(node) == Kind::Identifier)
                            && let Some(key) = left.child_by_field_name("property")
                            && self.k(key) == Kind::PropertyIdentifier
                            && !matches!(
                                self.text(key),
                                "__proto__" | "name" | "length" | "arguments" | "caller"
                            )
                            && let Some(statement) = node.parent()
                            && self.k(statement) == Kind::ExpressionStatement
                            && statement
                                .parent()
                                .is_some_and(|node| self.k(node) == Kind::Program)
                        {
                            self.function_assignments.push((first, binding.name, name));
                        }
                        self.assigned(left, target, value);
                        value
                    }
                    None => self.add_expr(Expr::Unknown),
                };
            }
            Kind::AugmentedAssignment => {
                let operator = node.child_by_field_name("operator");
                let operator = operator.map_or("", |operator| self.text(operator));
                let place = node.child_by_field_name("left");
                let left = place.map_or(NONE, |left| self.expr(left, NONE));
                let context = self.add_context(Context::Target(left));
                let (flow, assignments) = (self.walk.flow, self.assigned.len());
                let right = node.child_by_field_name("right");
                let right = right.map_or(NONE, |right| self.expr(right, context));
                self.join(flow, assignments);
                let value = match operator {
                    "||=" | "??=" => self.add_expr(Expr::Or { left, right }),
                    "&&=" => self.add_expr(Expr::And { left, right }),
                    "+=" => self.add_expr(Expr::Plus { left, right }),
                    _ => self.add_expr(Expr::Keyword(Keyword::Number)),
                };
                if let Some(place) = place {
                    self.assigned(place, left, value);
                }
                return value;
            }
            Kind::Ternary => {
                let part = |this: &mut Self, name: &str, context: u32| {
                    let node = node.child_by_field_name(name);
                    node.map_or(NONE, |node| this.expr(node, context))
                };
                let condition = part(self, "condition", NONE);
                let (flow, assignments) = (self.walk.flow, self.assigned.len());
                self.add_flow(Fact::Condition {
                    condition,
                    is_true: true,
                });
                let yes = part(self, "consequence", context);
                self.walk.flow = flow;
                self.add_flow(Fact::Condition {
                    condition,
                    is_true: false,
                });
                let no = part(self, "alternative", context);
                self.join(flow, assignments);
                Expr::Choice { condition, yes, no }
            }
            Kind::JsxElement | Kind::JsxSelfClosing => return self.element(node),
            Kind::JsxExpression => {
                return match self.parts(node).next() {
                    Some(inner) => self.expr(inner, context),
                    None => self.add_expr(Expr::Unknown),
                };
            }
            Kind::Regex => {
                let binding = Binding {
                    name: WORDS.regexp,
                    local: NONE,
                    within: NONE,
                };
                let ty = self.add_type(Type::Name(binding));
                Expr::Typed(ty)
            }
            Kind::ObjectPattern | Kind::ArrayPattern => {
                self.pattern(node, NONE, Target::Assign);
                Expr::Unknown
            }
            Kind::TypeIdentifier | Kind::NestedIdentifier => {
                let ty = self.entity(node, Meaning::VALUE);
                Expr::Typed(ty)
            }
            Kind::InternalModule => {
                self.namespace(node, 0);
                Expr::Unknown
            }
            _ => Expr::Unknown,
        };
        self.add_expr(expr)
    }

    fn member_expression(&mut self, node: Node<'_>) -> u32 {
        let (Some(object), Some(property)) = (
            node.child_by_field_name("object"),
            node.child_by_field_name("property"),
        ) else {
            return self.add_expr(Expr::Unknown);
        };
        // A const binding does not freeze the object. Only mark uses that cannot
        // write a property or pass the receiver itself to another binding.
        let parent = node.parent().map(|parent| self.k(parent));
        let call = parent == Some(Kind::Call) && node.field_name() == Some("function");
        let read = matches!(
            parent,
            Some(
                Kind::Member
                    | Kind::Subscript
                    | Kind::Binary
                    | Kind::JsxExpression
                    | Kind::Return
                    | Kind::Arguments
                    | Kind::ExpressionStatement
                    | Kind::VariableDeclarator
            )
        ) || parent == Some(Kind::Parenthesized)
            && node
                .parent()
                .and_then(|part| part.parent())
                .is_some_and(|part| self.k(part) == Kind::IfStatement);
        let on_call = self.k(object) == Kind::Call;
        let object = if (call || read) && self.k(object) == Kind::Identifier {
            let receiver = self.name(self.text(object));
            self.mention(span_of(object), Mention::Receiver(receiver));
            receiver
        } else {
            self.expr(object, NONE)
        };
        let number = self.add_expr(Expr::Member {
            object,
            name: self.member_name(property),
            flow: self.walk.flow,
            is_chain: self.is_chain(node, object),
        });
        let mention = if call {
            Mention::Callee {
                expr: number,
                on_call,
                is_stored: false,
            }
        } else if parent == Some(Kind::Member)
            && node.parent().is_some_and(|member| {
                member.field_name() == Some("function")
                    && member
                        .parent()
                        .is_some_and(|part| self.k(part) == Kind::Call)
            })
        {
            // `r.inner.run()` uses `r.inner` only as a receiver.
            Mention::Receiver(number)
        } else {
            Mention::Value(number)
        };
        self.mention(span_of(property), mention);
        number
    }

    fn has_chain(&self, node: Node<'_>) -> bool {
        self.part(node, Kind::OptionalChain).is_some() || has_token(node, "?.")
    }

    /// Whether this member access continues an optional chain.
    fn is_chain(&self, node: Node<'_>, object: u32) -> bool {
        let inner = match self.unit.exprs[object as usize] {
            Expr::Call { callee, .. } => callee,
            _ => object,
        };
        self.has_chain(node)
            || matches!(
                self.unit.exprs[inner as usize],
                Expr::Member { is_chain: true, .. }
            )
    }

    fn subscript(&mut self, node: Node<'_>) -> u32 {
        let object = node.child_by_field_name("object");
        let object = object.map_or(NONE, |object| self.expr(object, NONE));
        let index = node.child_by_field_name("index");
        if let Some((text, span)) = index.and_then(|index| self.string(index)) {
            let number = self.add_expr(Expr::Member {
                object,
                name: Name::of(text),
                flow: self.walk.flow,
                is_chain: self.is_chain(node, object),
            });
            self.mention(span, Mention::Value(number));
            return number;
        }
        let (flow, assignments) = (self.walk.flow, self.assigned.len());
        let index = index.map_or(NONE, |index| self.expr(index, NONE));
        if self.assigned.len() != assignments && self.is_optional(node) {
            self.join(flow, assignments);
        }
        self.add_expr(Expr::Element {
            object,
            index,
            flow: self.walk.flow,
        })
    }

    fn arguments(
        &mut self,
        list: Option<Node<'_>>,
        call: u32,
        mut may_be_keys: bool,
    ) -> Box<[u32]> {
        let mut arguments = SmallVec::<[u32; 4]>::new();
        let list = list.map(|list| self.parts(list));
        for argument in list.into_iter().flatten() {
            let index = arguments.len() as u32;
            let context = self.add_context(Context::Argument { call, index });
            // A spread breaks the correspondence with subsequent parameters.
            if self.k(argument) == Kind::Spread {
                may_be_keys = false;
            } else if may_be_keys
                && let Some((text, span)) = self.string(argument)
                && !text.is_empty()
            {
                self.mention(span, Mention::ArgumentKey(context));
            }
            arguments.push(self.expr(argument, context));
        }
        if arguments.spilled() {
            arguments.into_boxed_slice()
        } else {
            Box::from(arguments.as_slice())
        }
    }

    fn call(&mut self, node: Node<'_>, context: u32) -> u32 {
        let Some(function) = node.child_by_field_name("function") else {
            return self.add_expr(Expr::Unknown);
        };
        let list = node.child_by_field_name("arguments");
        if self.k(function) == Kind::Import {
            let source = list.and_then(|list| self.parts(list).next());
            if let Some(source) = source {
                if let Some(module) = self.module_specifier(source) {
                    let name = self.specifier_name(module);
                    return self.add_expr(Expr::Import(name));
                }
                self.expr(source, NONE);
            }
            return self.add_expr(Expr::Unknown);
        }
        let callee = if self.k(function) == Kind::Identifier {
            let name = self.name(self.text(function));
            // Only direct writes that preserve the RHS can store the function.
            // Assignment context alone also reaches e.g. `cache[k] += make()`.
            let is_stored = matches!(self.unit.contexts[context as usize], Context::Target(place)
                if matches!(self.unit.exprs[place as usize], Expr::Element { .. } | Expr::Member { .. }))
                && node.parent().is_some_and(|parent| match self.k(parent) {
                    Kind::Assignment => true,
                    Kind::AugmentedAssignment => parent
                        .child_by_field_name("operator")
                        .is_some_and(|op| matches!(self.text(op), "??=" | "||=" | "&&=")),
                    _ => false,
                });
            self.mention(
                span_of(function),
                Mention::Callee {
                    expr: name,
                    on_call: false,
                    is_stored,
                },
            );
            name
        } else {
            self.expr(function, NONE)
        };
        let types = node.child_by_field_name("type_arguments");
        let type_arguments = types.map_or(Box::default(), |types| self.types(types));
        let number = self.add_expr(Expr::Unknown);
        let (flow, assignments) = (self.walk.flow, self.assigned.len());
        let arguments = match list {
            Some(list) if self.k(list) == Kind::TemplateString => {
                let mut all = vec![self.add_expr(Expr::Unknown)];
                for part in self.parts(list) {
                    if self.k(part) == Kind::TemplateSubstitution
                        && let Some(inner) = self.parts(part).next()
                    {
                        let index = all.len() as u32;
                        let inner_context = self.add_context(Context::Argument {
                            call: number,
                            index,
                        });
                        all.push(self.expr(inner, inner_context));
                    }
                }
                all.into()
            }
            _ => {
                let may_be_keys = type_arguments.is_empty()
                    && matches!(self.unit.exprs[callee as usize], Expr::Member { .. });
                self.arguments(list, number, may_be_keys)
            }
        };
        if self.assigned.len() != assignments && self.is_optional(node) {
            self.join(flow, assignments);
        }
        if let Expr::Member { object, name, .. } = self.unit.exprs[callee as usize]
            && matches!(name, name if name == WORDS.push || name == WORDS.unshift)
            && let Some(list) = self.list_in(object)
        {
            for argument in &arguments {
                let value = match self.unit.exprs[*argument as usize] {
                    Expr::Spread(inner) => self.elements_of(inner),
                    _ => *argument,
                };
                self.gets_value(list, value);
            }
        }
        self.unit.exprs[number as usize] = Expr::Call {
            callee,
            arguments,
            type_arguments,
            context,
            is_chain: self.has_chain(node),
            is_loading: list.is_some_and(|list| self.is_loading(function, list)),
        };
        number
    }

    /// Recognize `require("./a")` and test-runner equivalents.
    fn is_loading(&self, function: Node<'_>, list: Node<'_>) -> bool {
        let name = match self.k(function) {
            Kind::Member => function.child_by_field_name("property"),
            _ => Some(function),
        };
        let is_loader = |name: Node<'_>| {
            matches!(self.k(name), Kind::Identifier | Kind::PropertyIdentifier)
                && matches!(
                    self.text(name),
                    "require" | "requireActual" | "importActual"
                )
        };
        let starts = ["./", "../", "@/", "~/", "#"];
        name.is_some_and(is_loader)
            && self
                .parts(list)
                .next()
                .and_then(|first| self.string(first))
                .is_some_and(|(path, _)| starts.iter().any(|start| path.starts_with(start)))
    }

    fn binary(&mut self, node: Node<'_>, context: u32) -> u32 {
        // Traverse the left spine of `a + b + c` iteratively to bound stack use.
        let mut spine = Vec::new();
        let mut at = node;
        while self.k(at) == Kind::Binary {
            spine.push(at);
            match at.child_by_field_name("left") {
                Some(left) => at = left,
                None => return self.add_expr(Expr::Unknown),
            }
        }
        let is_choice = |node: &Node<'_>| {
            let operator = node.child_by_field_name("operator");
            operator.is_some_and(|operator| matches!(self.text(operator), "&&" | "||" | "??"))
        };
        let first = if spine.iter().all(is_choice) {
            context
        } else {
            NONE
        };
        let mut left = self.expr(at, first);
        while let Some(node) = spine.pop() {
            let operator = node.child_by_field_name("operator");
            let operator = operator.map_or("", |operator| self.text(operator));
            let right = node.child_by_field_name("right");
            let (flow, assignments) = (self.walk.flow, self.assigned.len());
            match operator {
                "&&" => self.add_flow(Fact::Condition {
                    condition: left,
                    is_true: true,
                }),
                "||" => self.add_flow(Fact::Condition {
                    condition: left,
                    is_true: false,
                }),
                _ => {}
            }
            let inner = match operator {
                "&&" | "||" | "??" => context,
                _ => NONE,
            };
            let right = right.map_or(NONE, |right| self.expr(right, inner));
            if matches!(operator, "&&" | "||" | "??") {
                self.join(flow, assignments);
            }
            left = self.add_expr(match operator {
                "&&" => Expr::And { left, right },
                "||" | "??" => Expr::Or { left, right },
                "===" | "==" => Expr::Equals {
                    left,
                    right,
                    is_not: false,
                },
                "!==" | "!=" => Expr::Equals {
                    left,
                    right,
                    is_not: true,
                },
                "instanceof" => Expr::InstanceOf { left, right },
                "in" => Expr::In { left, right },
                "+" => Expr::Plus { left, right },
                "<" | ">" | "<=" | ">=" => Expr::Keyword(Keyword::Boolean),
                _ => Expr::Keyword(Keyword::Number),
            });
        }
        left
    }

    fn object(&mut self, node: Node<'_>, context: u32) -> u32 {
        let is_const = self.walk.is_const;
        let decl = self.add_decl(
            DeclKind::Object,
            "",
            if is_const { flags::AS_CONST } else { 0 },
        );
        if (context == NONE || self.unit.decls[self.walk.function as usize].ty != NONE)
            && node
                .parent()
                .is_some_and(|part| self.k(part) == Kind::Return)
        {
            self.decl(decl).flags |= flags::RETURNED;
        }
        let context = self.object_context(context, decl);
        self.check_members(decl, node);
        let was = self.walk;
        self.walk.parent = decl;
        let mut members = Vec::new();
        for part in self.parts(node) {
            match self.k(part) {
                Kind::Pair => {
                    let (Some(key), Some(value)) = (
                        part.child_by_field_name("key"),
                        part.child_by_field_name("value"),
                    ) else {
                        continue;
                    };
                    self.object_property(key, Some(value), context, &mut members);
                }
                Kind::ShorthandProperty => {
                    let name = self.text(part);
                    let member = self.add_decl(DeclKind::Property, name, flags::BINDING_PROPERTY);
                    members.push(member);
                    self.declared.insert(Name::of(name));
                    let value = self.name(name);
                    self.decl(member).value = value;
                    self.mention(span_of(part), Mention::Value(value));
                    self.mention(span_of(part), Mention::ObjectKey(member));
                }
                Kind::MethodDefinition => {
                    let name = part.child_by_field_name("name");
                    let first = self.mentions.len();
                    self.member(part, &mut members);
                    // A method key can also refer to a member of the contextual type.
                    if let (Some(name), Some(member)) = (name, members.last())
                        && let Some(mention) = self.mentions[first..]
                            .iter_mut()
                            .find(|mention| mention.what == Mention::Declaration(*member))
                    {
                        mention.what = Mention::ObjectKey(*member);
                        let text = self.property_name(name).unwrap_or("");
                        if let Some(context) = some(context) {
                            let member = *member;
                            let inner = self.add_context(Context::Property {
                                object: context,
                                name: Name::of(text),
                            });
                            self.decl(member).context = inner;
                        }
                    }
                }
                Kind::Spread => {
                    let spread = self.add_decl(DeclKind::Spread, "", 0);
                    members.push(spread);
                    let inner = self.parts(part).next();
                    let value = inner.map_or(NONE, |inner| self.expr(inner, NONE));
                    self.decl(spread).value = value;
                }
                _ => {}
            }
        }
        let flow = self.walk.flow;
        self.walk = Walk { flow, ..was };
        self.decl(decl).members = members.into();
        self.add_expr(Expr::Declared(decl))
    }

    fn object_property(
        &mut self,
        key: Node<'_>,
        value: Option<Node<'_>>,
        context: u32,
        members: &mut Vec<u32>,
    ) {
        self.computed_name(key);
        let name = self.property_name(key);
        let flags = match name {
            None => flags::COMPUTED,
            Some(_) if self.uncertain_return_key(key) => flags::COMPUTED,
            // `__proto__: value` sets the prototype instead of defining an own property.
            Some("__proto__" | "") => 0,
            Some(_)
                if self.k(key) != Kind::ComputedName
                    && value.is_some_and(|value| self.k(value) == Kind::Identifier) =>
            {
                flags::BINDING_PROPERTY
            }
            Some(_) => 0,
        };
        let text = name.unwrap_or("");
        let member = self.add_decl(DeclKind::Property, text, flags);
        members.push(member);
        if !text.is_empty() {
            // JSX attributes reference props rather than declaring new names.
            if !self.unit.decls[self.walk.parent as usize].has(flags::ATTRIBUTES) {
                self.declared.insert(Name::of(text));
            }
            let span = match self.k(key) {
                Kind::ComputedName => self
                    .parts(key)
                    .next()
                    .and_then(|inner| self.string(inner))
                    .map_or(span_of(key), |(_, span)| span),
                _ => self.string(key).map_or(span_of(key), |(_, span)| span),
            };
            self.mention(span, Mention::ObjectKey(member));
        }
        let inner = match some(context) {
            Some(context) => self.add_context(Context::Property {
                object: context,
                name: Name::of(text),
            }),
            None => NONE,
        };
        if let Some(value) = value {
            self.template(text, value);
        }
        let is_const = self.walk.is_const;
        let value = self.within(member, |this| {
            this.walk.is_const = is_const;
            value.map_or(NONE, |value| this.expr(value, inner))
        });
        self.decl(member).value = value;
        self.decl(member).flags |= flags::HAS_BODY;
    }

    /// `<Tag a={b}>...</Tag>` works like `Tag({ a: b })`.
    fn element(&mut self, node: Node<'_>) -> u32 {
        let opening = match self.k(node) {
            Kind::JsxElement => node.child_by_field_name("open_tag"),
            _ => Some(node),
        };
        let Some(opening) = opening else {
            return self.add_expr(Expr::Unknown);
        };
        let number = self.add_expr(Expr::Unknown);
        let name = opening.child_by_field_name("name");
        let is_intrinsic = |text: &str| {
            text.starts_with(|first: char| first.is_ascii_lowercase()) || text.contains(['-', ':'])
        };
        let tag = match name {
            Some(name) if self.k(name) == Kind::Identifier && is_intrinsic(self.text(name)) => {
                let text = Name::of(self.text(name));
                self.mention(span_of(name), Mention::Tag(text));
                self.add_expr(Expr::Text(text))
            }
            Some(name) if self.k(name) == Kind::JsxNamespaceName => self.add_expr(Expr::Unknown),
            Some(name) => self.expr(name, NONE),
            None => self.add_expr(Expr::Text(WORDS.empty)),
        };
        let types = opening.child_by_field_name("type_arguments");
        let types = types.map_or(Box::default(), |types| self.types(types));
        let context = self.add_context(Context::Argument {
            call: number,
            index: 0,
        });
        let attributes = self.add_decl(DeclKind::Object, "", flags::ATTRIBUTES);
        let context = self.object_context(context, attributes);
        let walk = self.walk;
        self.walk.parent = attributes;
        self.walk.is_const = false;
        let mut members = Vec::new();
        for attribute in opening.children_by_field_name("attribute") {
            match self.k(attribute) {
                Kind::JsxAttribute => {
                    let mut parts = self.parts(attribute);
                    let Some(key) = parts.next() else {
                        continue;
                    };
                    let value = parts.next();
                    self.object_property(key, value, context, &mut members);
                    if value.is_none()
                        && let Some(member) = members.last()
                    {
                        let value = self.add_expr(Expr::Keyword(Keyword::True));
                        let member = *member;
                        self.decl(member).value = value;
                    }
                }
                Kind::JsxExpression => {
                    let spread = self.add_decl(DeclKind::Spread, "", 0);
                    members.push(spread);
                    let inner = self.parts(attribute).next();
                    let inner = inner.and_then(|inner| self.parts(inner).next());
                    let value = inner.map_or(NONE, |inner| self.expr(inner, NONE));
                    self.decl(spread).value = value;
                }
                _ => {}
            }
        }
        if self.k(node) == Kind::JsxElement {
            let inner = self.add_context(Context::Property {
                object: context,
                name: WORDS.children,
            });
            for child in self.parts(node) {
                match self.k(child) {
                    Kind::JsxElement | Kind::JsxSelfClosing | Kind::JsxExpression => {
                        self.expr(child, inner);
                    }
                    Kind::JsxClosing => {
                        if let Some(name) = child.child_by_field_name("name") {
                            self.closing_tag(name, tag);
                        }
                    }
                    _ => {}
                }
            }
        }
        let flow = self.walk.flow;
        self.walk = Walk { flow, ..walk };
        self.decl(attributes).members = members.into();
        self.unit.exprs[number as usize] = Expr::Jsx {
            tag,
            attributes,
            type_arguments: types,
        };
        number
    }

    /// The names in `</a.b>` mean the same as those in `<a.b>`.
    fn closing_tag(&mut self, name: Node<'_>, tag: u32) {
        match (self.k(name), &self.unit.exprs[tag as usize]) {
            (Kind::Identifier, Expr::Name { .. }) => {
                self.mention(span_of(name), Mention::Value(tag));
            }
            (Kind::Identifier, Expr::Text(text)) => {
                let text = *text;
                self.mention(span_of(name), Mention::Tag(text));
            }
            (Kind::Member | Kind::NestedIdentifier, Expr::Member { object, .. }) => {
                let object = *object;
                if let Some(property) = name.child_by_field_name("property") {
                    self.mention(span_of(property), Mention::Value(tag));
                }
                if let Some(left) = name.child_by_field_name("object") {
                    self.closing_tag(left, object);
                }
            }
            _ => {}
        }
    }
}
