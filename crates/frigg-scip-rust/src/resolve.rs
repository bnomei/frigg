//! Merge Rust definitions and references from signatures, attributes, bodies and
//! macro expansions by source span. A fallback scan catches names that semantic
//! resolution missed, including identifiers in opaque macro arguments.

use frigg_syntax::Node;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ast::{
    Ast, Import, Intern, Item, ItemData, List, LocalNames, Path, PathId, Segment, Span, Visibility,
};
use crate::body::{Body, Links, Text};
use crate::cfg::Removal;
use crate::lower::Lower;
use crate::project::{DefId, FileId, ModuleId, Res, Space, is_std_derive};
use crate::syntax::{Field, Kind, NodeExt, parse, parse_file};
use crate::tokens::{Origin, TokenKind, inside, is_keyword, split_tokens, tokenize};
use crate::types::{DefTypes, NO_VARIANT, Signature, Target, Ty, View};

#[derive(Debug, Default)]
pub(crate) struct FileLinks {
    /// Sorted, deduplicated source definitions.
    pub definitions: Vec<(Span, Target)>,
    /// Sorted by span. Outside markers yield to other meanings at the same location.
    pub references: Vec<(Span, Target)>,
    pub incomplete_locals: FxHashSet<u32>,
}

struct FileResolver<'v, 'p> {
    view: &'v View<'p>,
    names: &'v mut LocalNames<'p>,
    out: Links,
    definitions: Vec<(Span, Target)>,
}

/// Resolve original and expanded units using a file-local extension of project names.
pub(crate) fn resolve_file<'p>(
    view: &View<'p>,
    names: &mut LocalNames<'p>,
    file: FileId,
    text: &str,
) -> FileLinks {
    let mut resolver = FileResolver {
        view,
        names,
        out: Links::default(),
        definitions: Vec::new(),
    };
    let project = view.unrecorded();
    let Some((tree, left_out)) = parse_file(project.dialect.grammar, text) else {
        return FileLinks::default();
    };
    let mut origin = Origin::Offset(0);
    for unit in project.units_in_file(file) {
        let snippet;
        let expanded_tree;
        let (tree, text) = match unit.call {
            None => (&tree, text),
            Some(call) => {
                let Some(expanded) = view.expand_call(call) else {
                    continue;
                };
                snippet = expanded;
                let Some(parsed) = parse(project.dialect.grammar, &snippet.text) else {
                    continue;
                };
                expanded_tree = parsed;
                origin = snippet.origin;
                (&expanded_tree, &*snippet.text)
            }
        };
        let s = Text {
            text,
            origin: &origin,
        };
        resolver.unit(s, tree.root_node(), unit.items);
        if let Some(module) = project.module_of_file[file as usize] {
            resolver.attributes(s, tree.root_node(), module);
        }
    }
    let mut links = resolver.finish(text, tree.root_node());
    if !left_out.is_empty() {
        let left_out = left_out.into_iter().map(|span| (span, Target::Open));
        links.references.extend(left_out);
        links.references.sort_unstable();
    }
    links
}

impl<'v, 'p> FileResolver<'v, 'p> {
    fn unit(&mut self, s: Text<'_>, root: Node<'_>, items: std::ops::Range<u32>) {
        let view = self.view;
        let is_block = |id: &DefId| matches!(view.item(*id).data, ItemData::Block);
        let blocks = items.clone().map(DefId).filter(is_block);
        let blocks = blocks.map(|id| (view.item(id).place.start, id));
        let blocks = blocks.collect::<FxHashMap<_, _>>();
        let places = items.clone().map(|id| view.item(DefId(id)).place);
        let mut nodes = places
            .map(|place| (place, root))
            .collect::<FxHashMap<_, _>>();
        for node in root.descendants().filter(|node| node.is_named()) {
            // For coincident spans the innermost node wins.
            if let Some(found) = nodes.get_mut(&node.place()) {
                *found = node;
            }
        }
        for id in items.map(DefId) {
            let item = view.item(id);
            view.set_removal(view.def(id).removal);
            self.item(s, nodes[&item.place], id, item, &blocks);
        }
        view.set_removal(Removal::KEPT);
    }

    /// Approximate attribute macro visibility with file scope, including nested attributes.
    fn attributes(&mut self, s: Text<'_>, node: Node<'_>, scope: ModuleId) {
        for part in node.parts() {
            match part.k() {
                Kind::AttributeItem => {
                    let Some(attribute) = part.part(Kind::Attribute) else {
                        continue;
                    };
                    let Some(path) = attribute.parts().first().copied() else {
                        continue;
                    };
                    let mut ast = Ast::default();
                    let mut lower = Lower {
                        text: s.text,
                        origin: s.origin,
                        ast: &mut ast,
                        names: self.names,
                    };
                    let Some(name) = lower.path(path) else {
                        continue;
                    };
                    if path.text(s.text) != "cfg_attr" {
                        self.attribute(&ast, name, scope);
                        continue;
                    }
                    let Some(arguments) = attribute.field(Field::Arguments) else {
                        continue;
                    };
                    let arguments = lower.snippet(arguments);
                    let tokens = tokenize(&arguments.text, &arguments.origin);
                    // The first `cfg_attr` argument is a predicate, not an attribute.
                    for part in split_tokens(inside(&tokens), ",").into_iter().skip(1) {
                        let mut ast = Ast::default();
                        let names = part.iter().step_by(2);
                        let names = names.take_while(|token| token.kind == TokenKind::Ident);
                        let segments = names.map(|token| Segment {
                            name: self
                                .names
                                .intern(token.text.strip_prefix("r#").unwrap_or(token.text)),
                            span: token.span,
                            arguments: List::default(),
                            has_arguments: false,
                        });
                        let segments = List::of(&mut ast.segments, segments);
                        let path = ast.add_path(Path {
                            segments,
                            ..Path::default()
                        });
                        self.attribute(&ast, path, scope);
                    }
                }
                Kind::ModItem
                | Kind::DeclarationList
                | Kind::ImplItem
                | Kind::TraitItem
                | Kind::Block
                | Kind::FunctionItem => self.attributes(s, part, scope),
                _ => {}
            }
        }
    }

    /// Emit attribute path segments only when the final name resolves to a macro definition.
    fn attribute(&mut self, ast: &Ast, path: PathId, scope: ModuleId) {
        let (found, _) = self.view.resolve_path(scope, ast, path, |_, _| ());
        if !matches!(found.get(Space::Macros), Some(Res::Def(_))) {
            return;
        }
        let segments = ast.segments(path);
        let out = &mut self.out;
        self.view.resolve_path(scope, ast, path, |index, meaning| {
            let is_last = index + 1 == segments.len();
            let space = if is_last { Space::Macros } else { Space::Types };
            if let Some(res) = meaning.get(space) {
                out.add(segments[index].span, Target::from(res));
            }
        });
    }

    fn define(&mut self, span: Span, target: Target) {
        if !span.is_none() {
            self.definitions.push((span, target));
        }
    }

    fn item(
        &mut self,
        s: Text<'_>,
        node: Node<'_>,
        id: DefId,
        item: &Item,
        blocks: &FxHashMap<u32, DefId>,
    ) {
        let ast = self.view.ast(id);
        let scope = self.view.scope_of(id);
        if let Visibility::In(path) = item.visibility {
            self.visibility(ast, scope, path);
        }
        match &item.data {
            ItemData::Block => return,
            ItemData::Module { .. } => {
                if let Some(module) = self.view.module_of(id) {
                    match self.view.is_file(module) {
                        true => self.out.add(item.span, Target::Module(module)),
                        false => self.define(item.span, Target::Module(module)),
                    }
                }
                return;
            }
            ItemData::Use(imports) => {
                for import in imports {
                    self.import(ast, id, import);
                }
                return;
            }
            ItemData::ExternCrate { name } => {
                let found = self.view.lookup(scope, *name).get(Space::Types);
                self.out
                    .add(item.span, found.map_or(Target::Open, Target::from));
                return;
            }
            ItemData::MacroCall { path, .. } => {
                self.body(id, blocks).find_macro(ast, *path);
                return;
            }
            _ => {}
        }
        self.define(item.span, Target::Def(id));
        for (index, parameter) in (0..).zip(&item.generics.parameters) {
            self.define(parameter.span, Target::Parameter(id, index));
        }
        let out = &mut self.out;
        let types = DefTypes::read(self.view, id, &mut |span, target| out.add(span, target));
        if !matches!(item.data, ItemData::Function { .. }) {
            self.body(id, blocks).lengths(s, signature_part(node));
        }
        match &item.data {
            ItemData::Struct {
                fields, derives, ..
            } => {
                for (index, field) in (0..NO_VARIANT).zip(fields) {
                    self.define(field.span, Target::Field(id, NO_VARIANT, index));
                }
                self.derives(ast, id, derives);
                let fields = node.field(Field::Body).map(|body| body.parts());
                for field in fields.unwrap_or_default() {
                    let mut ast = Ast::default();
                    let mut lower = Lower {
                        text: s.text,
                        origin: s.origin,
                        ast: &mut ast,
                        names: self.names,
                    };
                    if let Visibility::In(path) = lower.visibility(field) {
                        self.visibility(&ast, scope, path);
                    }
                }
            }
            ItemData::Enum { variants, derives } => {
                for (number, variant) in (0..NO_VARIANT).zip(variants) {
                    self.define(variant.span, Target::Variant(id, number));
                    for (index, field) in (0..NO_VARIANT).zip(&variant.fields) {
                        self.define(field.span, Target::Field(id, number, index));
                    }
                }
                self.derives(ast, id, derives);
                let variants = node.field(Field::Body).map(|body| body.parts());
                for variant in variants.unwrap_or_default() {
                    if let Some(value) = variant.field(Field::Value) {
                        self.body(id, blocks).value(s, value, &Ty::Unknown);
                    }
                }
            }
            ItemData::Function { .. } => self.body(id, blocks).function(s, node, id),
            ItemData::Const(_) | ItemData::Static(_) => {
                if let Some(value) = node.field(Field::Value)
                    && let Signature::Value(ty) = &types.signature
                {
                    self.body(id, blocks).value(s, value, ty);
                }
            }
            _ => {}
        }
    }

    fn visibility(&mut self, ast: &Ast, scope: ModuleId, path: PathId) {
        let out = &mut self.out;
        self.view.resolve_path(scope, ast, path, |index, meaning| {
            let found = meaning.get(Space::Types);
            out.add(
                ast.segments(path)[index].span,
                found.map_or(Target::Open, Target::from),
            );
        });
    }

    fn body<'b>(&'b mut self, id: DefId, blocks: &'b FxHashMap<u32, DefId>) -> Body<'b, 'p> {
        let scope = self.view.scope_of(id);
        Body::new(self.view, self.names, &mut self.out, id, scope, blocks)
    }

    fn import(&mut self, ast: &Ast, id: DefId, import: &Import) {
        let (view, scope) = (self.view, self.view.scope_of(id));
        let place = (id, view.item(id).place.start);
        self.out.add_import(ast, import, |visit| {
            view.resolve_import(scope, ast, import, place, visit)
        });
    }

    /// Prefer resolved macro paths over fallback classification of standard derives.
    fn derives(&mut self, ast: &Ast, id: DefId, derives: &[u32]) {
        for path in derives {
            let segments = ast.segments(*path);
            let mut found = vec![None; segments.len()];
            self.view
                .resolve_path(self.view.scope_of(id), ast, *path, |index, meaning| {
                    let is_last = index + 1 == segments.len();
                    found[index] = meaning.get(if is_last { Space::Macros } else { Space::Types });
                });
            for (segment, found) in segments.iter().zip(found) {
                let target = match found {
                    Some(found) => Target::from(found),
                    None if is_std_derive(self.view.names.text(segment.name)) => Target::Outside,
                    None => self.view.undeclared(segment.name),
                };
                self.out.add(segment.span, target);
            }
        }
    }

    /// Merge targets by source span and classify identifiers missed by semantic resolution.
    fn finish(mut self, text: &str, root: Node<'_>) -> FileLinks {
        let view = self.view;
        let is_spent = view.unrecorded().is_spent;
        let mut definitions = std::mem::take(&mut self.definitions);
        definitions.sort_unstable();
        definitions.dedup();
        let mut links = std::mem::take(&mut self.out.links);
        // Expansion can reuse the same argument as both code and text.
        links.sort_unstable();
        links.dedup();
        let mut references = Vec::<(Span, Target)>::with_capacity(links.len());
        let mut seen = FxHashSet::with_capacity_and_hasher(
            definitions.len() + links.len(),
            Default::default(),
        );
        seen.extend(definitions.iter().map(|(span, _)| *span));
        let mut targets = Vec::new();
        for group in links.chunk_by(|one, other| one.0 == other.0) {
            let span = group[0].0;
            let is_new = seen.insert(span);
            targets.clear();
            for (_, target) in group {
                let target = if is_spent { Target::Open } else { *target };
                if !view.is_outside(target) {
                    targets.push(target);
                }
            }
            targets.dedup();
            if targets.is_empty() && is_new {
                let target = match group {
                    [(_, only)] => *only,
                    _ => Target::Outside,
                };
                references.push((span, target));
            }
            let has_open = targets.contains(&Target::Open);
            let is_only = targets.len() == 1;
            for &target in &targets {
                match target {
                    Target::Local(number) if self.out.locals[number as usize] == span => {
                        definitions.push((span, target));
                    }
                    Target::Open => {
                        let written = &text[span.start as usize..span.end as usize];
                        let is_asked = is_only || self.is_declared(written);
                        if is_new && is_asked && can_be_asked(written) {
                            references.push((span, self.not_understood(text, span)));
                        }
                    }
                    // In shorthand `S { x }`, the field and local share a span.
                    // One can stay resolved even when the other is open.
                    _ if has_open && !matches!(target, Target::Field(..) | Target::Local(_)) => {}
                    _ => references.push((span, target)),
                }
            }
        }
        self.add_unseen(text, root, &seen, &mut references);
        // A dot ending a proof binder is not Rust member access. In particular,
        // `not_understood` must not turn a possible local after it into `Outside`.
        references.extend(self.out.contract_reads);
        definitions.sort_unstable();
        references.sort_unstable();
        FileLinks {
            definitions,
            references,
            incomplete_locals: self.out.incomplete_locals,
        }
    }

    fn not_understood(&mut self, text: &str, span: Span) -> Target {
        let (before, written) = text[..span.end as usize].split_at(span.start as usize);
        let before = before.trim_end();
        // An incomplete build rule can hide the owner of an entire `::` path.
        // Do not upgrade its unresolved segments to external by spelling alone.
        let is_rust_path =
            before.ends_with("::") && self.view.unrecorded().workspace.implicit_rust_deps;
        let is_member = before.ends_with('.') && !before.ends_with("..");
        match (is_rust_path || is_member) && !self.is_declared(written) {
            true => Target::Outside,
            false => Target::Open,
        }
    }

    fn is_declared(&mut self, name: &str) -> bool {
        // Anonymous `const _` items cannot be referenced.
        name != "_" && {
            let name = self.names.intern(name.strip_prefix("r#").unwrap_or(name));
            self.view.declares(name)
        }
    }

    fn add_unseen(
        &mut self,
        text: &str,
        node: Node<'_>,
        seen: &FxHashSet<Span>,
        references: &mut Vec<(Span, Target)>,
    ) {
        // The name of a Rattle clause is a proof label, not a program reference.
        if node.k() == Kind::ContractClause {
            return;
        }
        if node.k().is_name() {
            let span = node.place();
            let is_lifetime = text[..span.start as usize].ends_with('\'');
            if !is_lifetime && !seen.contains(&span) && can_be_asked(node.text(text)) {
                references.push((span, Target::Open));
            }
            return;
        }
        if matches!(node.k(), Kind::AttributeItem | Kind::InnerAttribute)
            && is_plain_attribute(node, text)
        {
            return;
        }
        for part in node.iter_parts() {
            self.add_unseen(text, part, seen, references);
        }
        if node.k() == Kind::TokenTree {
            // The grammar may classify the identifier `default` as a keyword.
            for token in node.children().filter(|token| token.kind() == "default") {
                if !seen.contains(&token.place()) {
                    references.push((token.place(), Target::Open));
                }
            }
        }
    }
}

/// Restrict signature lookup to the type of impls, constants and statics or the trait name.
fn signature_part(node: Node<'_>) -> Node<'_> {
    match node.k() {
        Kind::ImplItem | Kind::ConstItem | Kind::StaticItem => {
            node.field(Field::Type).unwrap_or(node)
        }
        Kind::TraitItem => node.field(Field::Name).unwrap_or(node),
        _ => node,
    }
}

/// Skip built-in attributes and bare markers during fallback identifier scanning.
fn is_plain_attribute(node: Node<'_>, text: &str) -> bool {
    let attribute = node.part(Kind::Attribute);
    let name = attribute.and_then(|attribute| attribute.iter_parts().next());
    let Some(name) = name else {
        return true;
    };
    let has_arguments = attribute.is_some_and(|attribute| {
        attribute.field(Field::Arguments).is_some() || attribute.field(Field::Value).is_some()
    });
    !has_arguments && name.k() == Kind::Identifier
        || crate::lower::is_plain_attribute(name.text(text))
}

/// Only independently named declarations can have open references.
fn can_be_asked(name: &str) -> bool {
    !matches!(name, "_" | "Self") && !is_keyword(name)
}
