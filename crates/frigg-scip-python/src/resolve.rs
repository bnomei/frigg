//! Emits Python definitions, base relationships and references from full scope programs.
//! An open occurrence may refer to the project but has no reliable target. An outside
//! occurrence rules out project definitions without identifying an external symbol.

use std::ops::Range;

use frigg_scip::{Definition, SymbolKind, Writer};
use rustc_hash::FxHashMap;

use crate::Python;
use crate::code::{At, FileCode, Flags, NONE, Scope, ScopeKind, Variable, VariableKind};
use crate::infer::Infer;
use crate::lower::lower;
use crate::machine::{Link, Machine};
use crate::names::Name;
use crate::project::Project;
use crate::slice::outline;
use crate::syntax::{Kind, NodeExt, parse};
use crate::types::{Atom, Form, ModuleId, ScopeId, Target, Ty, VariableId};
use crate::view::{Answer, Ask, Content, Question, View};

pub(crate) fn resolve(
    path: &str,
    text: &str,
    view: &frigg_scip::View<'_, Python>,
    out: &mut Writer<'_, Python>,
) {
    let Some(tree) = parse(text) else {
        return;
    };
    let mut mentioned = FxHashMap::default();
    if let Some(Answer {
        project,
        content: Content::File(module),
    }) = Ask::ask(view, Question::File(Name::of(path)))
    {
        if let Some(key) = project.key(Target::Module(module)) {
            // Package symbols use the directory name instead of `__init__`.
            let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
            let stem = stem.strip_suffix("/__init__").unwrap_or(stem);
            let name = stem.rsplit('/').next().unwrap_or(stem);
            out.define(0..0, key, Definition::new(name, SymbolKind::Module));
        }
        if project.values.cut.contains(&module) {
            // Exhaustion marks the file unfinished and leaves all its names open.
            _ = view.budget().spend(usize::MAX);
        }
        let lowered = lower(path, text, &tree, view.budget());
        // Stored project facts must match the current outline before reusing scope indices.
        if !lowered.is_cut && outline(&lowered) == project.files[module.0 as usize].code {
            let mut resolver = Resolver {
                text,
                project,
                module,
                view: View::for_file(project, view, text.len()),
                code: &lowered.code,
                names: lowered
                    .code
                    .names
                    .iter()
                    .map(|name| Name::of(name))
                    .collect(),
                locals: FxHashMap::default(),
                mentioned,
                out,
            };
            resolver.run();
            mentioned = resolver.mentioned;
        }
    }
    // Emit open occurrences for identifiers skipped during parsing or lowering.
    for node in tree.root_node().descendants() {
        if node.k() == Kind::Identifier && !mentioned.contains_key(&(node.start_byte() as u32)) {
            out.open(node.byte_range());
        }
    }
}

struct Resolver<'a, 'p, 'w> {
    text: &'a str,
    project: &'p Project,
    module: ModuleId,
    view: View<'p>,
    code: &'a FileCode,
    names: Vec<Name>,
    /// Document-local symbol numbers.
    locals: FxHashMap<VariableId, u32>,
    /// Byte offsets already emitted, with a flag for definitions.
    mentioned: FxHashMap<u32, bool>,
    out: &'a mut Writer<'w, Python>,
}

/// Recover the original byte range before identifier normalization changes the spelling.
fn range_of(text: &str, at: At) -> Range<usize> {
    let start = at.0 as usize;
    let rest = text.as_bytes().get(start..).unwrap_or(&[]);
    let is_part = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_' || !byte.is_ascii();
    let length = rest.iter().position(|byte| !is_part(byte));
    start..start + length.unwrap_or(rest.len())
}

impl Resolver<'_, '_, '_> {
    fn run(&mut self) {
        let mut links = Vec::new();
        let mut bases = Vec::with_capacity(self.code.scopes.len());
        let mut implementations = FxHashMap::default();
        for (scope, number) in self.code.scopes.iter().zip(0..) {
            // Keep the head for symbol identity and inference. Only an overload
            // implementation, not a property accessor, moves the definition.
            if scope.head != number
                && scope.kind == ScopeKind::Function
                && !scope.flags.has(Flags::OVERLOAD)
                && !scope.flags.has(Flags::ACCESSOR)
            {
                implementations.insert(scope.head, number);
            }
            let id = self.scope_id(number);
            for is_header in [true, false] {
                let file = &self.project.files[self.module.0 as usize];
                let code = (self.code, &self.names[..]);
                let machine = Machine::for_code(&self.view, file, code, id, scope);
                let found = machine.links(is_header, links);
                links = found.links;
                if is_header {
                    bases.push(found.bases);
                }
            }
        }
        // Use the value immediately after the defining assignment.
        let held = links.iter().map(|link| (link.at, link.ty));
        let held = held.collect::<FxHashMap<_, _>>();
        for ((scope, number), bases) in self.code.scopes.iter().zip(0..).zip(&bases) {
            let primary = implementations.get(&scope.head).unwrap_or(&scope.head);
            self.define_scope(scope, number, bases, number == *primary);
            for (variable, place) in scope.variables.iter().zip(0..) {
                self.define_variable(scope, number, variable, place, &held);
            }
        }
        for link in links {
            self.link(link);
        }
    }

    fn scope_id(&self, number: u32) -> ScopeId {
        ScopeId(self.project.files[self.module.0 as usize].first + number)
    }

    fn name(&self, number: u32) -> &str {
        let name = self.code.names.get(number as usize);
        name.map_or("", |name| name)
    }

    /// Unique project class after excluding `None` from the inferred type.
    fn class_of(&self, ty: Ty) -> Option<frigg_scip::Key> {
        let atoms = self.project.types.atoms(ty).iter();
        let mut atoms = atoms.filter(|atom| **atom != Atom::None);
        match (atoms.next()?, atoms.next()) {
            (Atom::Instance(class, _) | Atom::Own(class, Form::Instance), None) => {
                self.project.key(Target::Scope(*class))
            }
            _ => None,
        }
    }

    fn define_scope(&mut self, scope: &Scope, number: u32, bases: &[Ty], is_primary: bool) {
        let id = self.scope_id(number);
        let head = self.project.head(id);
        let (Some(key), false) = (self.project.key(Target::Scope(head)), scope.at.is_none()) else {
            return;
        };
        let range = range_of(self.text, scope.at);
        let is_known = self.mentioned.insert(scope.at.0, true).is_some();
        if is_known {
            return;
        }
        if !is_primary {
            return self.out.refer(range, key);
        }
        let parent = &self.code.scopes[scope.parent as usize];
        let is_method = parent.kind == ScopeKind::Class;
        let mut implements = Vec::new();
        let kind = if scope.kind == ScopeKind::Class {
            let atoms = bases.iter().flat_map(|ty| self.project.types.atoms(*ty));
            for atom in atoms {
                if let Atom::Class(base, _) = atom {
                    implements.extend(self.project.key(Target::Scope(*base)));
                }
            }
            let info = self.view.class(id);
            let known = &self.project.known;
            let is_protocol = |ty: &Ty| {
                let mut atoms = self.project.types.atoms(*ty).iter();
                atoms.any(|atom| matches!(atom, Atom::Class(base, _) if *base == known.protocol))
            };
            match info {
                Some(info) if info.is_enum => SymbolKind::Enum,
                _ if bases.iter().any(is_protocol) => SymbolKind::Interface,
                _ => SymbolKind::Class,
            }
        } else {
            if is_method {
                let class = self.scope_id(scope.parent);
                let name = Name::of(self.name(scope.name));
                if let Some(member) = self.view.member(class, name, true) {
                    let targets = self.project.types.targets(member.binding.sources).iter();
                    implements.extend(targets.filter_map(|target| self.project.key(*target)));
                }
            }
            let flags = scope.flags;
            match is_method {
                false => SymbolKind::Function,
                true if self.name(scope.name) == "__init__" => SymbolKind::Constructor,
                true if flags.has(Flags::PROPERTY) => SymbolKind::Property,
                true if flags.has(Flags::STATIC) || flags.has(Flags::CLASS_METHOD) => {
                    SymbolKind::StaticMethod
                }
                true => SymbolKind::Method,
            }
        };
        implements.retain(|base| *base != key);
        let definition = Definition {
            implements: &implements,
            ..Definition::new(&self.text[range.clone()], kind)
        };
        self.out.define(range, key, definition);
    }

    fn define_variable(
        &mut self,
        scope: &Scope,
        number: u32,
        variable: &Variable,
        place: u32,
        held: &FxHashMap<At, Ty>,
    ) {
        let is_type = variable.kind == VariableKind::TypeParameter;
        if variable.at.is_none() || variable.name == NONE || !(variable.is_assigned || is_type) {
            return;
        }
        let id = VariableId {
            scope: self.scope_id(number),
            number: place,
        };
        let infer = Infer { view: &self.view };
        if infer.inherited(id).is_some() || self.mentioned.contains_key(&variable.at.0) {
            return;
        }
        self.mentioned.insert(variable.at.0, true);
        let kind = match (variable.kind, scope.kind) {
            (VariableKind::TypeParameter, _) => SymbolKind::TypeParameter,
            (VariableKind::Parameter, _) => SymbolKind::Parameter,
            (VariableKind::Member, _) => SymbolKind::Field,
            (VariableKind::Plain, ScopeKind::Class) => {
                let info = self.view.class(id.scope);
                match info.is_some_and(|info| info.is_enum) {
                    true => SymbolKind::EnumMember,
                    false => SymbolKind::Field,
                }
            }
            _ => SymbolKind::Variable,
        };
        let ty = match variable.kind {
            VariableKind::Parameter => Some(infer.parameter(id.scope, place).ty),
            _ => held.get(&variable.at).copied(),
        };
        let range = range_of(self.text, variable.at);
        let definition = Definition {
            of_type: ty.and_then(|ty| self.class_of(ty)),
            ..Definition::new(&self.text[range.clone()], kind)
        };
        match self.project.key(Target::Variable(id)) {
            Some(key) => self.out.define(range, key, definition),
            None => {
                let number = self.locals.len() as u32;
                let number = *self.locals.entry(id).or_insert(number);
                let target = frigg_scip::Target::Local(number);
                self.out.define(range, target, definition);
            }
        }
    }

    fn link(&mut self, link: Link) {
        let range = range_of(self.text, link.at);
        let is_defined = self.mentioned.get(&link.at.0).copied().unwrap_or(false);
        if is_defined || range.is_empty() {
            return;
        }
        self.mentioned.insert(link.at.0, false);
        let mut is_linked = false;
        let mut is_ours = false;
        for target in self.project.types.targets(link.sources) {
            is_ours |= self.project.is_ours(*target);
            if let Some(key) = self.project.key(*target) {
                self.out.refer(range.clone(), key);
                is_linked = true;
            } else if let Target::Variable(id) = target
                && let Some(number) = self.locals.get(id)
            {
                let target = frigg_scip::Target::Local(*number);
                self.out.refer(range.clone(), target);
                is_linked = true;
            }
        }
        if is_linked {
            return;
        }
        let text = &self.text[range.clone()];
        // A project namespace package has no defining file and thus no symbol key.
        // The declaration index can rule out names unless class mangling hides the spelling.
        let is_private = text.starts_with("__") && !text.ends_with("__");
        let is_declared = || is_private || self.view.declares(Name::of(text), link.is_keyword);
        match (link.is_open || is_ours) && is_declared() {
            true => self.out.open(range),
            false => self.out.outside(range),
        }
    }
}
