//! Extracts Roc headers, imports and declarations without resolving names.
//! Legacy syntax recovery also supplies declaration and call spans when the
//! grammar splits a binding across nodes or drops an identifier entirely.

use frigg_scip::{Budget, Name, SymbolKind};
use frigg_syntax::{Node, Tree};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::facts::{
    Annotation, Facts, FieldCode, Header, HeaderKind, Ident, Import, Item, Mark, Package,
    Requirement, Rest, Root, TagCode, TypeCode, TypeItem, TypeKind, Value, WhereCode, WhereItem,
};
use crate::read::{At, at};
use crate::syntax::{Kind, NodeExt, parse, words};

/// Returns `None` if parsing fails or extraction exhausts the work budget.
pub(crate) fn declare(module: &str, text: &str, budget: &Budget) -> Option<Facts> {
    let mut tree = parse(text)?;
    declare_tree(module, text, &mut tree, budget).map(|(facts, _)| facts)
}

/// Restores declaration boundaries lost to legacy wildcard arms or backpasses.
///
/// Pass the original tree and matching source after identifying a legacy file.
/// The retry preserves byte offsets but can still contain errors. Keep the
/// original tree for diagnostics and use it for lookup if this returns `None`.
pub fn recover_legacy_tree(tree: &Tree, text: &str) -> Option<Tree> {
    let root = tree.root_node();
    if tree.parser_gave_up() || !root.has_error() {
        return None;
    }
    if root.k() == Kind::File && text.contains('_') {
        let mut masked = None;
        for node in root.parts() {
            let Some(split) = wildcard_boundary(node, text) else {
                continue;
            };
            // `_ -> f x` can absorb the next lambda. Parse the wildcard as a
            // literal pattern so neither the call nor the lambda loses its name.
            let result = &text[crate::range(split.result)];
            if split.is_function
                && result.contains([' ', '\t'])
                && !result.contains(['\r', '\n'])
                && result.split_whitespace().all(simple_name)
            {
                masked.get_or_insert_with(|| text.as_bytes().to_vec())[node.start_byte()] = b'0';
            }
        }
        if let Some(bytes) = masked
            && let Some(retry) = parse(std::str::from_utf8(&bytes).ok()?)
            && !retry.parser_gave_up()
            && retry.root_node().k() == Kind::File
        {
            return Some(retry);
        }
    }
    recover_legacy_backpasses(tree, text)
}

/// Retry a legacy backpass or its explicit continuation when recovery swallowed
/// file declarations. Keep all source coordinates and never retry a parser cutoff.
pub fn recover_legacy_backpasses(tree: &Tree, text: &str) -> Option<Tree> {
    let root = tree.root_node();
    if tree.parser_gave_up() {
        return None;
    }
    if root.k() == Kind::File && root.has_error() && text.contains(") \\") {
        return recover_explicit_backpass(root, text);
    }
    // A wildcard in `(name, _) <- f arg` can collapse the whole module.
    // Mask just the indented binding prefix, keeping the argument expressions.
    if !root.is_error() || !text.contains("<-") {
        return None;
    }
    let mut masked = None;
    let mut literal_end = 0;
    let mut last_line = None;
    for node in root.descendants() {
        if node.start_byte() < literal_end {
            continue;
        }
        if matches!(
            node.k(),
            Kind::String | Kind::MultilineString | Kind::LineComment | Kind::DocComment
        ) {
            literal_end = node.end_byte();
            continue;
        }
        if node.kind() != "<" || node.is_missing() || !node.parent().is_some_and(|p| p.is_error()) {
            continue;
        }
        let pos = node.start_position();
        if last_line.replace(pos.row) == Some(pos.row) {
            continue;
        }
        let start = node.start_byte() - pos.column;
        let prefix = text.get(start..node.start_byte())?;
        let Some(rest) = text.get(node.start_byte()..)?.strip_prefix("<-") else {
            continue;
        };
        let rhs = rest.trim_start_matches([' ', '\t', '\r']);
        if backpass_name(prefix).is_some()
            && rest.starts_with([' ', '\t', '\r', '\n'])
            && !rhs.is_empty()
            && !rhs.starts_with('#')
            && rhs
                .strip_prefix('\n')
                .is_none_or(|next| next.starts_with([' ', '\t']))
        {
            let bytes = masked.get_or_insert_with(|| text.as_bytes().to_vec());
            bytes[start..node.start_byte() + 2].fill(b' ');
        }
    }
    let retry = parse(std::str::from_utf8(&masked?).ok()?)?;
    (retry.root_node().k() == Kind::File).then_some(retry)
}

fn backpass_name(prefix: &str) -> Option<&str> {
    let (name, wildcard) = prefix
        .trim()
        .strip_prefix('(')?
        .strip_suffix(')')?
        .split_once(',')?;
    let name = name.trim();
    (prefix.starts_with([' ', '\t']) && wildcard.trim() == "_" && simple_name(name)).then_some(name)
}

/// In `bind (task x) \arg ->`, the parser can put the real `)` and `\` in
/// one error, then consume the rest of the file looking for a closing `)`.
/// Retry as `|arg | ` so the parameter stays a binding at its original offset.
fn recover_explicit_backpass(root: Node<'_>, text: &str) -> Option<Tree> {
    let tail = root.parts().last()?;
    let start = tail.start_byte();
    let pos = tail.start_position();
    let bind = text.get(start - pos.column..start)?;
    if !matches!(tail.k(), Kind::Body | Kind::Error)
        || !tail.has_error()
        || !tail.text(text).starts_with('(')
        || !bind.starts_with(' ')
        || !bind.ends_with(' ')
    {
        return None;
    }
    let mut nodes = tail.descendants();
    let close = nodes.find(|node| node.kind() == ")")?;
    let slash = nodes.next()?;
    let error = close.parent().filter(Node::is_error)?;
    let arrow = nodes.find(|node| node.kind() == "->")?;
    let param = text
        .get(slash.end_byte()..arrow.start_byte())?
        .strip_suffix(' ')?;
    if close.is_missing()
        || slash.parent() != Some(error)
        || slash.text(text) != "\\"
        || text.get(close.end_byte()..slash.start_byte())? != " "
        || arrow.start_position().row != pos.row
        || arrow.text(text) != "->"
        || !param.starts_with(char::is_lowercase)
        || !param
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || !flat_arguments(bind, 0, Kind::Variable)?.is_empty()
        || flat_arguments(text.get(start + 1..close.start_byte())?, 0, Kind::Variable)?.is_empty()
    {
        return None;
    }
    // Require an actual assignment lost inside the error. The retry must
    // restore its column-zero name without promoting any indented bindings.
    let equal = nodes.find(|node| node.kind() == "=")?;
    let dedent = equal.start_byte() - equal.start_position().column;
    let mut lines = text.get(arrow.end_byte()..dedent)?.trim_end().lines();
    if equal.is_missing()
        || !equal.parent()?.is_error()
        || !lines.next()?.trim().is_empty()
        || !lines.next()?.starts_with(' ')
        || lines.next().is_some()
    {
        return None;
    }
    let mut masked = text.to_owned();
    masked.replace_range(slash.byte_range(), "|");
    masked.replace_range(arrow.byte_range(), "| ");
    let retry = parse(&masked)?;
    let file = retry.root_node();
    let restored = {
        let mut values = file
            .parts()
            .filter(|node| node.k() == Kind::Value && node.start_byte() > start);
        let name = single_name(values.next()?)?;
        file.k() == Kind::File
            && name.start_byte() == dedent
            && name.text(text) == text.get(dedent..equal.start_byte())?.trim_end()
            && values.all(|node| node.start_position().column == 0)
    };
    restored.then_some(retry)
}

/// Sites without a usable syntax node. Only the file declarations go into facts.
pub(crate) struct Legacy {
    pub locals: Vec<BranchLocal>,
    pub escaped: Vec<(At, At)>,
    pub open: Vec<At>,
    pub annotations: Vec<(At, u32)>,
    pub wildcards: Vec<(At, u32)>,
}

/// A recovered header enables legacy module syntax and may have split locals.
pub(crate) fn declare_tree(
    module: &str,
    text: &str,
    tree: &mut Tree,
    budget: &Budget,
) -> Option<(Facts, Option<Legacy>)> {
    let mut lower = Lower::new(text, budget);
    let root = tree.root_node();
    let mut facts = Facts {
        header: None,
        imports: Vec::new(),
        items: Vec::new(),
        broken: Vec::new(),
        inner: inner_values(text, root, budget),
        is_cut: false,
    };
    for part in root.parts() {
        match part.k() {
            Kind::AppHeader | Kind::PackageHeader | Kind::PlatformHeader | Kind::ModuleHeader => {
                facts.header = Some(lower.header(part, &mut facts.items));
            }
            Kind::Import => facts.imports.extend(lower.import(part)),
            _ => {}
        }
    }
    let mut recovered = 0;
    if facts.header.is_none()
        && facts.imports.is_empty()
        && let Some((header, imports, end)) = lower.legacy_header(module, root)
    {
        facts.header = Some(header);
        facts.imports = imports;
        recovered = end;
        lower.legacy = true;
    }
    // Keep the original uncertainty for project-wide lookups: a retry can
    // recover known declarations without ruling out other possible bindings.
    facts.broken = broken_words(text, root, recovered, budget);
    let collapsed = root.is_error();
    if lower.legacy
        && (collapsed || text.contains(") \\") || text.contains('_'))
        && budget.spend(root.descendants().len() + text.len())
        && let Some(retry) = recover_legacy_tree(tree, text)
    {
        // A collapsed root marks even intact exports as broken. Require the
        // same signature and lambda in both trees, not just the masked one.
        if collapsed
            && let Some(header) = &facts.header
            && header.kind == HeaderKind::Module
            && budget.spend(text.len() + retry.root_node().descendants().len())
        {
            let mut exposed: FxHashSet<_> = header.exposes.iter().map(|s| Name::of(s)).collect();
            for name in facts.imports.iter().flat_map(|import| &import.exposing) {
                exposed.remove(name);
            }
            let mut safe = annotated_exports(root, text, &exposed);
            let restored = annotated_exports(retry.root_node(), text, &exposed);
            safe.retain(|name, sites| restored.get(name) == Some(sites));
            for name in broken_words(text, retry.root_node(), recovered, budget) {
                safe.remove(&name);
            }
            // Check the original source too: the retry deliberately masks
            // bindings. Only allow other occurrences as `local = f ...`.
            let mut start = recovered;
            for line in text[recovered..].split_inclusive('\n') {
                if safe.is_empty() {
                    break;
                }
                let rhs = line.split_once('=').and_then(|(left, right)| {
                    legacy_operand(left.trim()).then(|| line.len() - right.trim_start().len())
                });
                for (col, word) in words(line) {
                    let name = Name::of(word);
                    if let Some(sites) = safe.get(&name)
                        && !sites.contains(&(start + col))
                        && (rhs != Some(col)
                            || line[col + word.len()..]
                                .trim_start()
                                .starts_with(['=', ':', '<', '-']))
                    {
                        safe.remove(&name);
                    }
                }
                start += line.len();
            }
            facts.broken.retain(|name| !safe.contains_key(name));
        }
        *tree = retry;
    }
    let root = tree.root_node();
    let items = lower.items(root);
    facts.items.extend(items);
    facts.is_cut = lower.is_cut;
    if collapsed && !root.is_error() && budget.spend(facts.items.len()) {
        // Recovery can also lift a nested binding or a record field into the file.
        facts.items.retain(|item| {
            let start = item.ident().mark.start as usize;
            start == 0 || text.as_bytes()[start - 1] == b'\n'
        });
    }
    let mut open = Vec::new();
    let mut escaped = Vec::new();
    let legacy =
        (recovered != 0).then(|| branch_locals(text, root, budget, &mut open, &mut escaped));
    if let Some(locals) = &legacy
        && !locals.is_empty()
        && budget.spend(facts.items.len() + locals.len())
    {
        // Recovery can promote a local to a file declaration. Remove only
        // that span, not a real module value with the same name.
        let starts: FxHashSet<_> = locals.iter().map(|local| local.name.0).collect();
        facts
            .items
            .retain(|item| !starts.contains(&item.ident().mark.start));
    }
    let legacy = legacy.map(|locals| {
        let mut annotations = Vec::new();
        let mut wildcards = Vec::new();
        if root.has_error() && budget.spend(root.descendants().len() + text.len()) {
            for (colon, equal, name) in legacy_error_declarations(root, text) {
                let item = recovered_value(equal, name, true);
                let start = (colon.start_byte() - colon.start_position().column) as u32;
                annotations.push(((start, start + name.len() as u32), item.ident().mark.start));
                facts.items.push(item);
            }
            for node in root.parts() {
                if let Some(split) = legacy_wildcard_declaration(node, text) {
                    let item = recovered_value(split.equal, split.name, split.is_function);
                    wildcards.push((split.result, item.ident().mark.start));
                    facts.items.push(item);
                }
            }
        }
        Legacy {
            locals,
            escaped,
            open,
            annotations,
            wildcards,
        }
    });
    (!budget.is_spent()).then_some((facts, legacy))
}

/// Function-local members can rule out a unique project-wide method match.
fn inner_values(text: &str, root: Node<'_>, budget: &Budget) -> Vec<Name> {
    let mut found = Vec::new();
    // The end of the last such type.
    let mut end = 0;
    for node in root.descendants() {
        if node.k() == Kind::Members {
            let around = node.parent().and_then(|ty| ty.parent());
            let around = around.map_or(Kind::File, NodeExt::k);
            if !matches!(around, Kind::File | Kind::Members) {
                end = end.max(node.end_byte());
            }
        }
        if node.start_byte() >= end {
            continue;
        }
        if !budget.spend(1) {
            break;
        }
        let name = match node.k() {
            Kind::Value => single_name(node),
            Kind::Annotation | Kind::DerivedMethod => node
                .part(Kind::AnnotatedName)
                .and_then(|name| name.part(Kind::Identifier)),
            _ => None,
        };
        let is_member = |node: Node<'_>| node.parent().is_some_and(|it| it.k() == Kind::Members);
        found.extend(
            name.filter(|_| is_member(node))
                .map(|name| Name::of(name.text(text))),
        );
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// Words in parse errors outside a recovered header are potential declarations.
fn broken_words(text: &str, root: Node<'_>, recovered: usize, budget: &Budget) -> Vec<Name> {
    let mut found = Vec::new();
    if !root.has_error() {
        return found;
    }
    let mut waiting = vec![root];
    while let Some(node) = waiting.pop() {
        if !budget.spend(1) {
            break;
        }
        if node.end_byte() <= recovered {
            continue;
        }
        if node.is_error() {
            let code = node.text(text);
            if budget.spend(code.len() / 4) {
                found.extend(words(code).map(|(_, word)| Name::of(word)));
            }
        } else if node.has_error() {
            waiting.extend(node.children());
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

fn annotated_exports(
    root: Node<'_>,
    text: &str,
    exposed: &FxHashSet<Name>,
) -> FxHashMap<Name, [usize; 2]> {
    root.children()
        .zip(root.children().skip(1))
        .filter_map(|(sig, value)| {
            if sig.k() != Kind::Annotation
                || sig.has_error()
                || sig.part(Kind::FunctionType).is_none()
                || sig.start_position().column != 0
                || value.k() != Kind::Value
                || sig.end_position().row + 1 != value.start_position().row
            {
                return None;
            }
            let name = single_name(value)?;
            let key = Name::of(name.text(text));
            (exposed.contains(&key)
                && name.start_position().column == 0
                && sig.part(Kind::AnnotatedName)?.text(text) == name.text(text)
                && legacy_lambda(&text[name.end_byte()..]))
            .then_some((key, [sig.start_byte(), name.start_byte()]))
        })
        .collect()
}

/// `pf.Http.{ Request, Response }` can span several error nodes in a list.
/// Consume the entire list or none of it: a skipped import could conflict with
/// a sibling, and a comma inside braces does not start another module.
fn legacy_imports(list: &str) -> Option<Vec<Import>> {
    fn skip(mut text: &str) -> &str {
        while let Some(comment) = text.trim_start().strip_prefix('#') {
            text = comment.split_once('\n').map_or("", |(_, rest)| rest);
        }
        text.trim_start()
    }
    fn word<'a>(text: &mut &'a str) -> Option<&'a str> {
        let end = text.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        let (word, rest) = text.split_at(end.unwrap_or(text.len()));
        *text = rest;
        word.starts_with(char::is_alphabetic).then_some(word)
    }

    let mut text = skip(list.strip_prefix('[')?.strip_suffix(']')?);
    let mut imports = Vec::new();
    let mut exposed = FxHashSet::default();
    while !text.is_empty() {
        let first = word(&mut text)?;
        let (root, module) = if first.starts_with(char::is_lowercase) {
            text = text.strip_prefix('.')?;
            (Root::Shorthand(first.into()), word(&mut text)?)
        } else {
            (Root::Up(0), first)
        };
        if !module.starts_with(char::is_uppercase) {
            return None;
        }
        let mut exposing = Vec::new();
        if let Some(names) = text.strip_prefix(".{") {
            text = skip(names);
            while !text.starts_with('}') {
                let name = word(&mut text)?;
                if name != module {
                    exposed.insert(Name::of(name));
                }
                exposing.push(Name::of(name));
                text = skip(text);
                let Some(rest) = text.strip_prefix(',') else {
                    break;
                };
                text = skip(rest);
            }
            text = text.strip_prefix('}')?;
        }
        imports.push(Import {
            root,
            directories: Vec::new(),
            module: module.into(),
            nested: Vec::new(),
            dotted: Some(module.into()),
            name: Name::of(module),
            exposing,
        });
        text = skip(text);
        if !text.is_empty() {
            text = skip(text.strip_prefix(',')?);
        }
    }
    // `A.{ B }, B` has two possible qualifiers for `B.value`, unlike `B.{ B }`.
    for import in &mut imports {
        if exposed.contains(&import.name) {
            import.dotted = None;
        }
    }
    Some(imports)
}

pub(crate) struct Lower<'a> {
    text: &'a str,
    budget: &'a Budget,
    legacy: bool,
    /// Constraints from the current type annotation.
    wheres: Vec<WhereCode>,
    /// Wildcard counter scoped to one annotation.
    unnamed: Option<u32>,
    /// A nested type exceeded the depth limit.
    pub is_cut: bool,
}

impl<'a> Lower<'a> {
    pub(crate) fn new(text: &'a str, budget: &'a Budget) -> Self {
        Self {
            text,
            budget,
            legacy: false,
            wheres: Vec::new(),
            unnamed: None,
            is_cut: false,
        }
    }

    fn copy(&self, node: Node<'_>) -> Box<str> {
        let text = node.text(self.text);
        match self.budget.spend(1 + text.len() / 16) {
            true => text.into(),
            false => Box::default(),
        }
    }

    fn name(&self, node: Node<'_>) -> Name {
        let text = node.text(self.text);
        let _ = self.budget.spend(1 + text.len() / 16);
        Name::of(text)
    }

    pub(crate) fn ident(&self, node: Node<'_>) -> Ident {
        Ident {
            text: self.copy(node),
            mark: Mark {
                start: node.start_byte() as u32,
                end: node.end_byte() as u32,
                key: None,
            },
        }
    }

    // ---- headers and imports ----

    /// The grammar reads pre-`module` headers as a sequence of expressions.
    /// Match the file prefix, never a list in an arbitrary expression or string.
    fn legacy_header(&self, module: &str, root: Node<'_>) -> Option<(Header, Vec<Import>, usize)> {
        let mut parts = root.parts();
        let first = parts.next()?.text(self.text);
        if !matches!(first, "app" | "interface") {
            return None;
        }
        let name = parts.next()?;
        let keyword = parts.next()?.text(self.text);
        let entries = parts.next()?;
        if entries.has_error() || parts.next()?.text(self.text) != "imports" {
            return None;
        }
        // Depending on the recovery the whole bracketed list may be an error.
        let list = parts.next()?;
        if !self.budget.spend(1 + list.end_byte()) {
            return None;
        }
        let mut packages = Vec::new();
        let mut exposes = Vec::new();
        let kind = match (first, keyword) {
            ("app", "packages") => {
                name.part(Kind::Const)?.part(Kind::String)?;
                if parts.next()?.text(self.text) != "provides" {
                    return None;
                }
                parts.next()?.part(Kind::List)?;
                for field in entries.part(Kind::Record)?.parts() {
                    let path = field
                        .part(Kind::Body)?
                        .part(Kind::Const)?
                        .part(Kind::String)?;
                    packages.push(Package {
                        name: self.ident(field.part(Kind::FieldName)?),
                        path: self.path_text(path),
                    });
                }
                HeaderKind::App
            }
            ("interface", "exposes") if name.part(Kind::TagValue)?.text(self.text) == module => {
                for entry in entries.part(Kind::List)?.parts() {
                    if !matches!(entry.k(), Kind::TagValue | Kind::Variable) {
                        return None;
                    }
                    exposes.push(self.copy(entry));
                }
                HeaderKind::Module
            }
            _ => return None,
        };
        let header = Header {
            kind,
            packages,
            exposes,
            requires: Vec::new(),
        };
        Some((
            header,
            legacy_imports(list.text(self.text))?,
            list.end_byte(),
        ))
    }

    /// Platform requirements introduce names in the platform's own scope.
    fn header(&mut self, node: Node<'_>, items: &mut Vec<Item>) -> Header {
        let mut header = Header {
            kind: match node.k() {
                Kind::AppHeader => HeaderKind::App,
                Kind::PackageHeader => HeaderKind::Package,
                Kind::PlatformHeader => HeaderKind::Platform,
                _ => HeaderKind::Module,
            },
            packages: Vec::new(),
            exposes: Vec::new(),
            requires: Vec::new(),
        };
        for part in node.descendants() {
            if !self.budget.spend(1) {
                break;
            }
            let is_word = matches!(part.k(), Kind::Identifier | Kind::Module);
            match part.k() {
                Kind::PackageRef | Kind::PlatformRef => {
                    header.packages.extend(self.package(part));
                }
                // The packages of a platform are written like a pattern.
                Kind::RecordFieldPattern => {
                    if let (Some(name), Some(path)) =
                        (part.part(Kind::FieldName), part.parts().last())
                    {
                        header.packages.push(Package {
                            name: self.ident(name),
                            path: self.path_text(path),
                        });
                    }
                }
                Kind::PlatformExposed => header.exposes.push(self.copy(part)),
                Kind::ExposedName if node.k() == Kind::ModuleHeader => {
                    header.exposes.push(self.copy(part));
                }
                Kind::TypedName | Kind::RequiresFor => {
                    let names = part.parts().filter(|part| part.k() == Kind::Module);
                    let names: Vec<_> = names.collect();
                    let variables = part.parts().filter(|part| part.k() == Kind::TypeVariable);
                    let types: Vec<_> = variables
                        .map(|variable| self.name(variable))
                        .zip(names.iter().map(|name| self.name(*name)))
                        .collect();
                    // The type aliases a variable scoped to this requirement.
                    items.extend(names.into_iter().map(|name| {
                        Item::Type(TypeItem {
                            name: self.ident(name),
                            parameters: Vec::new(),
                            kind: TypeKind::Alias,
                            backing: TypeCode::Variable(self.name(name)),
                            items: Vec::new(),
                        })
                    }));
                    if let Some(value) = self.typed_name(part) {
                        header.requires.push(Requirement {
                            name: value.ident().name(),
                            types,
                        });
                        items.push(value);
                    }
                }
                _ if is_word
                    && part.parent().is_some_and(|around| {
                        around.k() == Kind::ProvidedNames && node.k() == Kind::PackageHeader
                    }) =>
                {
                    header.exposes.push(self.copy(part));
                }
                _ => {}
            }
        }
        header
    }

    fn package(&self, node: Node<'_>) -> Option<Package> {
        Some(Package {
            name: self.ident(node.part(Kind::Identifier)?),
            path: self.path_text(node.parts().last()?),
        })
    }

    fn path_text(&self, node: Node<'_>) -> Box<str> {
        self.copy(node).trim_matches('"').into()
    }

    /// `main! : List(Str) => Try({}, _)`
    fn typed_name(&mut self, node: Node<'_>) -> Option<Item> {
        let name = self.ident(node.part(Kind::Identifier)?);
        let annotation = self.annotation(node.parts().filter(|part| part.is_type()).last()?);
        Some(Item::Value(Value {
            name,
            is_function: matches!(annotation.ty, TypeCode::Function { .. }),
            annotation: Some(annotation),
            is_derived: false,
        }))
    }

    pub(crate) fn import(&self, node: Node<'_>) -> Option<Import> {
        let path = node.parts().find(|part| {
            let kind = part.k();
            matches!(kind, Kind::ImportName | Kind::ImportPath)
        })?;
        let text = path.text(self.text);
        let mut root = match text.starts_with('/') {
            true => Root::Package,
            false => Root::Up(text.split('/').take_while(|part| *part == "..").count() as u32),
        };
        if let Root::Up(up) = root
            && text.split('/').skip(up as usize).any(|part| part == "..")
        {
            root = Root::Nowhere;
        }
        let mut directories = Vec::new();
        let mut modules = Vec::new();
        for part in path.children() {
            if !self.budget.spend(1) {
                return None;
            }
            match (path.k(), part.k()) {
                (Kind::ImportName, Kind::Identifier) => root = Root::Shorthand(self.copy(part)),
                (_, Kind::Module) => modules.push(part),
                (_, Kind::Identifier) => directories.push(self.copy(part)),
                // A following slash reclassifies the preceding module name as a directory.
                (Kind::ImportPath, _) if part.text(self.text) == "/" => {
                    directories.extend(modules.pop().map(|module| self.copy(module)));
                }
                _ => {}
            }
        }
        let nested = modules.split_off(1.min(modules.len()));
        let module = *modules.first()?;
        let alias = node.parts().find(|part| part.k() == Kind::Module);
        let last = alias.or(nested.last().copied()).unwrap_or(module);
        let exposing = node.part(Kind::Exposing);
        let exposing = exposing.into_iter().flat_map(|names| names.parts());
        let dotted = self
            .text
            .get(module.start_byte()..path.end_byte())
            .filter(|_| path.k() == Kind::ImportName && alias.is_none() && !path.has_error())
            .filter(|path| self.budget.spend(1 + path.len() / 16))
            .map(Box::from);
        Some(Import {
            root,
            directories,
            module: self.copy(module),
            nested: nested.iter().map(|part| self.name(*part)).collect(),
            dotted,
            name: self.name(last),
            exposing: exposing.map(|name| self.name(name)).collect(),
        })
    }

    // ---- declarations ----

    /// The declarations at the top of a file, or in the `.{ }` of a type.
    pub(crate) fn items(&mut self, around: Node<'_>) -> Vec<Item> {
        let mut items = Vec::new();
        // An annotation belongs to the value that follows it.
        let mut annotated: Option<Value> = None;
        for (part, _, in_annotation) in declarations(around, self.text, self.budget, self.legacy) {
            if !self.budget.spend(1) {
                break;
            }
            if in_annotation {
                continue;
            }
            let mut value = None;
            if part.k() == Kind::Value {
                value = self.single_value(part);
                if let (Some(value), Some(before)) = (&mut value, &annotated)
                    && value.name == before.name
                {
                    value.is_function |= before.is_function;
                    value.annotation = annotated.take().and_then(|before| before.annotation);
                }
            }
            items.extend(annotated.take().map(Item::Value));
            if let Some(value) = value {
                items.push(Item::Value(value));
                continue;
            }
            match part.k() {
                Kind::Annotation | Kind::DerivedMethod => annotated = self.annotated(part),
                Kind::Value | Kind::Var => self.pattern_values(part, &mut items),
                Kind::Alias | Kind::Nominal | Kind::Opaque => {
                    let budget = self.budget;
                    match budget.deeper(|| self.type_item(part)) {
                        Some(item) => items.extend(item),
                        None => self.is_cut = true,
                    }
                }
                Kind::WhereAlias => items.extend(self.where_alias(part)),
                Kind::ImportFile => items.extend(self.imported_file(part)),
                Kind::Body if self.legacy && around.k() == Kind::File && part.has_error() => {
                    self.after_record_update(part, &mut items);
                }
                _ => {}
            }
        }
        items.extend(annotated.map(Item::Value));
        items
    }

    /// Keep competing definitions too, so a duplicate cannot win by accident.
    fn after_record_update(&mut self, body: Node<'_>, items: &mut Vec<Item>) {
        if !self
            .budget
            .spend(body.descendants().len() + body.byte_range().len())
        {
            return;
        }
        for (node, name) in legacy_record_declarations(body, self.text) {
            if node.k() == Kind::Value {
                if let Some(value) = self.single_value(node) {
                    items.push(Item::Value(value));
                }
            } else {
                items.push(recovered_value(node, name, true));
            }
        }
    }

    fn annotated(&mut self, node: Node<'_>) -> Option<Value> {
        let name = node.part(Kind::AnnotatedName)?.part(Kind::Identifier)?;
        let name = self.ident(name);
        let annotation = self.annotation_of(node);
        let ty = annotation.as_ref().map(|annotation| &annotation.ty);
        // Only a literal `_` is a derive candidate, not a missing or unrecognized type.
        let is_derived = !node.has_error()
            && (node.k() == Kind::DerivedMethod || node.part(Kind::AnyType).is_some());
        Some(Value {
            name,
            is_function: is_derived || matches!(ty, Some(TypeCode::Function { .. })),
            annotation: annotation.filter(|_| !is_derived),
            is_derived,
        })
    }

    /// The type in `name : Type`.
    pub(crate) fn annotation_of(&mut self, node: Node<'_>) -> Option<Annotation> {
        let ty = node.parts().find(|part| part.is_type())?;
        Some(self.annotation(ty))
    }

    /// `name = value`
    fn single_value(&mut self, node: Node<'_>) -> Option<Value> {
        let name = single_name(node)?;
        // Reassignment does not declare a new variable.
        if name.text(self.text).starts_with('$') {
            return None;
        }
        Some(Value {
            name: self.ident(name),
            annotation: None,
            is_function: is_lambda(node)
                || self.legacy && node.has_error() && name.start_position().column == 0 && {
                    let rest = &self.text[name.end_byte()..];
                    self.budget.spend(1 + rest.find('\n').unwrap_or(rest.len()))
                        && legacy_lambda(rest)
                },
            is_derived: false,
        })
    }

    /// `(a, { b }) = value`
    fn pattern_values(&mut self, node: Node<'_>, items: &mut Vec<Item>) {
        let Some(left) = node
            .part(Kind::DeclaredPattern)
            .or(node.part(Kind::Identifier))
        else {
            return;
        };
        for name in declared_names(left, self.budget) {
            // A variable of a function whose end is missing.
            if name.text(self.text).starts_with('$') {
                continue;
            }
            items.push(Item::Value(Value {
                name: self.ident(name),
                annotation: None,
                is_function: false,
                is_derived: false,
            }));
        }
    }

    fn imported_file(&mut self, node: Node<'_>) -> Option<Item> {
        let ty = node.part(Kind::ConcreteType)?;
        Some(Item::Value(Value {
            name: self.ident(node.part(Kind::Identifier)?),
            annotation: Some(Annotation {
                ty: TypeCode::Named {
                    path: self.path(ty),
                    arguments: Vec::new(),
                },
                wheres: Vec::new(),
            }),
            is_function: false,
            is_derived: false,
        }))
    }

    pub(crate) fn type_item(&mut self, node: Node<'_>) -> Option<Item> {
        let head = node.part(Kind::ApplyType)?;
        let name = head.part(Kind::ConcreteType)?;
        let kind = match node.k() {
            Kind::Nominal => TypeKind::Nominal,
            Kind::Opaque => TypeKind::Opaque,
            _ => TypeKind::Alias,
        };
        let backing = node.parts().filter(|part| part.is_type()).nth(1);
        let backing = backing.map_or(TypeCode::Any, |ty| self.annotation(ty).ty);
        let members = node.part(Kind::Members);
        Some(Item::Type(TypeItem {
            name: self.ident(name),
            parameters: self.parameters(head),
            kind,
            backing,
            items: members.map_or_else(Vec::new, |members| self.items(members)),
        }))
    }

    /// `a, b` of `Name(a, b)`
    fn parameters(&self, head: Node<'_>) -> Vec<Name> {
        let arguments = head.parts().filter(|part| part.k() == Kind::TypeArgument);
        arguments.map(|part| self.name(part)).collect()
    }

    fn where_alias(&mut self, node: Node<'_>) -> Option<Item> {
        let head = node.part(Kind::ApplyType)?;
        let list = node.part(Kind::WhereList)?;
        self.wheres.clear();
        self.where_list(list);
        Some(Item::Where(WhereItem {
            variable: self.name(node.part(Kind::Variable)?),
            name: self.ident(head.part(Kind::ConcreteType)?),
            parameters: self.parameters(head),
            wheres: std::mem::take(&mut self.wheres),
        }))
    }

    // ---- types ----

    pub(crate) fn annotation(&mut self, node: Node<'_>) -> Annotation {
        self.wheres.clear();
        self.unnamed = Some(0);
        let ty = match node.k() {
            Kind::AnyType => TypeCode::Any,
            _ => self.ty(node),
        };
        self.unnamed = None;
        Annotation {
            ty,
            wheres: std::mem::take(&mut self.wheres),
        }
    }

    pub(crate) fn path(&self, node: Node<'_>) -> Vec<Name> {
        let text = node.text(self.text);
        match self.budget.spend(1 + text.len() / 16) {
            true => words(text).map(|(_, word)| Name::of(word)).collect(),
            false => Vec::new(),
        }
    }

    fn ty(&mut self, node: Node<'_>) -> TypeCode {
        let budget = self.budget;
        budget
            .deeper(|| self.read_type(node))
            .unwrap_or(TypeCode::Any)
    }

    fn read_type(&mut self, node: Node<'_>) -> TypeCode {
        match node.k() {
            Kind::TypeVariable if !node.text(self.text).starts_with('_') => {
                TypeCode::Variable(self.name(node))
            }
            Kind::TypeVariable | Kind::AnyType => match &mut self.unnamed {
                Some(number) => {
                    *number += 1;
                    TypeCode::Variable(Name::of(&format!("_{number}")))
                }
                None => TypeCode::Any,
            },
            Kind::ApplyType => {
                let arguments = node.parts().filter(|part| part.k() == Kind::TypeArgument);
                let arguments = arguments.map(|part| self.inner(part)).collect();
                let path = node.part(Kind::ConcreteType);
                TypeCode::Named {
                    path: path.map_or_else(Vec::new, |path| self.path(path)),
                    arguments,
                }
            }
            Kind::ParenthesizedType | Kind::TypeArgument => self.inner(node),
            Kind::WhereType => {
                if let Some(list) = node.part(Kind::WhereList) {
                    self.where_list(list);
                }
                node.field("type")
                    .map_or(TypeCode::Any, |inner| self.ty(inner))
            }
            Kind::TupleType => {
                let mut parts: Vec<_> = node.parts().map(|part| self.ty(part)).collect();
                // `(state, item -> state)` is a two-argument function, not a tuple.
                let last = node
                    .parts()
                    .last()
                    .filter(|last| last.k() == Kind::FunctionType);
                match last.and_then(|_| parts.pop()) {
                    Some(TypeCode::Function { parameters, result }) => {
                        parts.extend(parameters);
                        TypeCode::Function {
                            parameters: parts,
                            result,
                        }
                    }
                    last => {
                        parts.extend(last);
                        TypeCode::Tuple(parts)
                    }
                }
            }
            Kind::FunctionType => {
                let result = node.parts().filter(|part| part.is_type()).last();
                let parameters = node.fields("param").map(|part| self.ty(part)).collect();
                TypeCode::Function {
                    parameters,
                    result: result.map_or(TypeCode::Any, |ty| self.ty(ty)).into(),
                }
            }
            Kind::RecordType => {
                let fields = node
                    .parts()
                    .filter(|part| part.k() == Kind::RecordFieldType);
                TypeCode::Record {
                    fields: fields.filter_map(|field| self.field(field)).collect(),
                    rest: self.rest(node),
                }
            }
            Kind::TagsType => {
                let tags = node.parts().filter(|part| part.k() == Kind::TagType);
                TypeCode::Tags {
                    tags: tags.map(|tag| self.tag(tag)).collect(),
                    rest: self.rest(node),
                }
            }
            _ => TypeCode::Any,
        }
    }

    fn inner(&mut self, node: Node<'_>) -> TypeCode {
        node.parts()
            .next()
            .map_or(TypeCode::Any, |inner| self.ty(inner))
    }

    fn field(&mut self, node: Node<'_>) -> Option<FieldCode> {
        let name = self.ident(node.part(Kind::FieldName)?);
        let ty = node.parts().find(|part| part.is_type());
        Some(FieldCode {
            name,
            is_optional: node.part(Kind::OptionalField).is_some(),
            ty: ty.map_or(TypeCode::Any, |ty| self.ty(ty)),
        })
    }

    fn tag(&mut self, node: Node<'_>) -> TagCode {
        let range = tag_name(node, self.text);
        let text = self.text.get(range.clone()).unwrap_or("");
        let _ = self.budget.spend(1 + text.len() / 16);
        let values = node.parts().filter(|part| part.k() == Kind::TypeArgument);
        TagCode {
            name: Ident {
                text: text.into(),
                mark: Mark {
                    start: range.start as u32,
                    end: range.end as u32,
                    key: None,
                },
            },
            values: values.map(|value| self.inner(value)).collect(),
        }
    }

    fn rest(&self, node: Node<'_>) -> Rest {
        let variable = match node.part(Kind::SpreadType) {
            Some(spread) => spread.parts().next(),
            None => match node.part(Kind::TypeVariable) {
                Some(row) => Some(row),
                None => return Rest::Nothing,
            },
        };
        match variable {
            Some(name) if !name.text(self.text).starts_with('_') => Rest::Variable(self.name(name)),
            _ => Rest::Anything,
        }
    }

    fn where_list(&mut self, list: Node<'_>) {
        for part in list.parts() {
            if !self.budget.spend(1) {
                return;
            }
            let found = match (part.part(Kind::WhereTarget), part.part(Kind::TypeVariable)) {
                (Some(target), _) => self.where_method(part, target),
                (None, Some(variable)) => part.part(Kind::ApplyType).map(|ty| {
                    let arguments = ty.parts().filter(|part| part.k() == Kind::TypeArgument);
                    WhereCode::Alias {
                        variable: self.name(variable),
                        path: ty
                            .part(Kind::ConcreteType)
                            .map_or_else(Vec::new, |path| self.path(path)),
                        arguments: arguments.map(|part| self.inner(part)).collect(),
                    }
                }),
                _ => None,
            };
            self.wheres.extend(found);
        }
    }

    fn where_method(&mut self, node: Node<'_>, target: Node<'_>) -> Option<WhereCode> {
        let ty = node.parts().find(|part| part.is_type());
        Some(WhereCode::Method {
            variable: self.name(target.part(Kind::TypeVariable)?),
            name: self.ident(target.part(Kind::Identifier)?),
            ty: ty.map_or(TypeCode::Any, |ty| self.ty(ty)),
        })
    }
}

/// Returns the byte range of `Name` in a `Name(Str)` tag type, excluding its
/// payload. The range is empty at the node start if no word survives.
pub fn tag_name(node: Node<'_>, text: &str) -> std::ops::Range<usize> {
    let start = node.start_byte();
    let word = words(node.text(text))
        .next()
        .map_or(0, |(_, word)| word.len());
    start..start + word
}

pub(crate) fn is_lambda(declaration: Node<'_>) -> bool {
    let body = declaration.field("body");
    let value = body.and_then(|body| body.parts().next());
    value.is_some_and(|value| value.k() == Kind::Lambda)
}

fn recovered_value(equal: Node<'_>, name: &str, is_function: bool) -> Item {
    let start = equal.start_byte() - equal.start_position().column;
    Item::Value(Value {
        name: Ident {
            text: name.into(),
            mark: Mark {
                start: start as u32,
                end: (start + name.len()) as u32,
                key: None,
            },
        },
        annotation: None,
        is_function,
        is_derived: false,
    })
}

/// A file declaration merged with the preceding wildcard arm by parser recovery.
pub struct WildcardDeclaration<'t, 's> {
    /// The declaration starts at column zero on the line containing this `=`.
    pub equal: Node<'t>,
    pub name: &'s str,
    pub is_function: bool,
    result: At,
}

/// Recovers `items` when a split `when` merges `_ -> fallback` and `items = ...`
/// into a file-level `_ = ...`. Both names disappear into an error, so the
/// source gap must contain a bare arm result and a dedented declaration name.
pub fn legacy_wildcard_declaration<'t, 's>(
    node: Node<'t>,
    text: &'s str,
) -> Option<WildcardDeclaration<'t, 's>> {
    let split = wildcard_boundary(node, text)?;
    simple_name(&text[crate::range(split.result)]).then_some(split)
}

fn wildcard_boundary<'t, 's>(node: Node<'t>, text: &'s str) -> Option<WildcardDeclaration<'t, 's>> {
    if node.k() != Kind::Value || !node.has_error() || node.parent()?.k() != Kind::File {
        return None;
    }
    let mut parts = node.children();
    let (pattern, error, equal) = (parts.next()?, parts.next()?, parts.next()?);
    let mut tokens = error.children();
    let arrow = tokens.next()?;
    let body = node.field("body")?;
    let arm = pattern.start_position();
    let line = pattern.start_byte() - arm.column;
    let start = equal.start_byte() - equal.start_position().column;
    if arm.column == 0
        || !text.get(line..pattern.start_byte())?.trim().is_empty()
        || pattern.part(Kind::Wildcard)?.text(text) != "_"
        || pattern.text(text) != "_"
        || !error.is_error()
        || arrow.kind() != "->"
        || arrow.is_missing()
        || arrow.start_position().row != arm.row
        || !text
            .get(pattern.end_byte()..arrow.start_byte())?
            .trim()
            .is_empty()
        || equal.kind() != "="
        || equal.is_missing()
        || body.start_position().column == 0
        || body.byte_range().is_empty()
    {
        return None;
    }
    let end = match tokens.next() {
        Some(comment)
            if comment.k() == Kind::LineComment
                && text.get(comment.end_byte()..start)?.trim().is_empty() =>
        {
            comment.start_byte()
        }
        Some(_) => return None,
        None => start,
    };
    let gap = text.get(arrow.end_byte()..end)?;
    let result = gap.trim();
    let name = text.get(start..equal.start_byte())?.trim_end();
    if !simple_name(name)
        || gap
            .trim_start_matches([' ', '\t'])
            .starts_with(['\r', '\n'])
        || error.end_byte() != start + name.len()
    {
        return None;
    }
    // A wildcard in a lambda or an unfinished record is not a file boundary.
    legacy_when_subject(&text[..line], arm.column)?;
    let offset = end - gap.trim_start().len();
    Some(WildcardDeclaration {
        equal,
        name,
        is_function: is_lambda(node) || legacy_lambda(&text[equal.start_byte()..]),
        result: (offset as u32, (offset + result.len()) as u32),
    })
}

/// The closest less-indented line must introduce the split match arms.
/// Also report the first arm's indentation for callers relying on alignment.
fn legacy_when_subject(before: &str, indent: usize) -> Option<(&str, usize)> {
    let mut first = indent;
    for line in before.lines().rev() {
        let code = line.trim_start();
        if code.is_empty() || code.starts_with('#') {
            continue;
        }
        let depth = line.len() - code.len();
        if depth < indent {
            let subject = code.trim_end().strip_prefix("when ")?.strip_suffix(" is")?;
            return (!subject.trim().is_empty() && !subject.contains('#'))
                .then_some((subject, first));
        }
        first = depth;
    }
    None
}

/// A broken legacy arm can consume the next file declaration, losing both
/// names but keeping `:` and `=`. Pass the legacy file root once. Each
/// `(colon, equal, name)` anchors a column-zero signature and lambda.
pub fn legacy_error_declarations<'t, 's>(
    root: Node<'t>,
    text: &'s str,
) -> impl Iterator<Item = (Node<'t>, Node<'t>, &'s str)> {
    let mut found = Vec::new();
    for error in root.parts().filter(|part| {
        root.k() == Kind::File && part.is_error() && part.start_position().column > 0
    }) {
        // Stop even at a dropped quote or brace, not just parsed literals
        // and blocks. A pending pattern delimiter also precludes a dedent.
        let stop = error
            .text(text)
            .find(['"', '\'', '#', '{', '}'])
            .map_or(error.end_byte(), |i| error.start_byte() + i);
        let mut delimiters = Vec::new();
        let mut colon = None;
        for token in error.descendants() {
            if token.start_byte() >= stop || token.is_missing() {
                break;
            }
            match token.kind() {
                "(" => delimiters.push(")"),
                "[" => delimiters.push("]"),
                ")" | "]" if delimiters.pop() != Some(token.kind()) => break,
                ":" if delimiters.is_empty() => colon = Some(token),
                "=" if delimiters.is_empty() => {
                    if let Some(signature) = colon.take()
                        && signature.start_position().row + 1 == token.start_position().row
                        && let Some(name) = annotated_lambda(error, signature, token, text)
                    {
                        found.push((signature, token, name));
                    }
                }
                _ => {}
            }
        }
    }
    // The same recovery can lose a competing binding. Admit only names whose
    // other occurrences are in expression positions, not possible parameters,
    // assignments or patterns (including ones split across several lines).
    if !found.is_empty() {
        let mut safe: FxHashMap<_, _> = found
            .iter()
            .map(|&(colon, _, name)| (name, colon.start_position().row))
            .collect();
        for (row, line) in text.lines().enumerate() {
            let arrow = line.contains("->");
            for (start, name) in words(line) {
                let Some(&signature) = safe.get(name) else {
                    continue;
                };
                if start == 0 && (row == signature || row == signature + 1) {
                    continue;
                }
                let before = line[..start].trim_end();
                let after = line[start + name.len()..].trim_start();
                let call = before.is_empty() && !arrow && after.starts_with(char::is_alphanumeric);
                let qualified = before.ends_with('.') && !before.ends_with("..");
                if !call
                    && !qualified
                    && !before.ends_with('=')
                    && !before.ends_with("->")
                    && !before.ends_with("|>")
                {
                    safe.remove(name);
                }
            }
        }
        found.retain(|&(_, _, name)| safe.contains_key(name));
    }
    found.into_iter()
}

fn annotated_lambda<'s>(
    error: Node<'_>,
    colon: Node<'_>,
    equal: Node<'_>,
    text: &'s str,
) -> Option<&'s str> {
    // Only punctuation owned by the file error or a direct error fragment,
    // never a nested value, pattern, annotation or string interpolation.
    for token in [colon, equal] {
        let parent = token.parent().filter(Node::is_error)?;
        if parent != error && parent.parent() != Some(error) {
            return None;
        }
    }
    let start = colon.start_byte() - colon.start_position().column;
    let value = equal.start_byte() - equal.start_position().column;
    let name = text.get(start..colon.start_byte())?.trim_end();
    if start <= error.start_byte()
        || !name.starts_with(char::is_lowercase)
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || name != text.get(value..equal.start_byte())?.trim_end()
        || !legacy_lambda(text.get(equal.start_byte()..error.end_byte())?)
    {
        return None;
    }
    // Reparse only the adjacent signature, never the rest of the file.
    let line = text.get(start..value)?.trim_end();
    let tree = parse(line)?;
    let annotation = tree.root_node().part(Kind::Annotation)?;
    (!annotation.has_error()
        && annotation.byte_range() == (0..line.len())
        && annotation.part(Kind::FunctionType).is_some())
    .then_some(name)
}

/// A legacy `{ base & ... }` can parse as a block extending to EOF. Only
/// column-zero declarations after the matching recovered brace belong to the
/// file. Return the value node, or the `=` token when recovery lost its name.
pub fn legacy_record_declarations<'t, 's>(
    body: Node<'t>,
    text: &'s str,
) -> impl Iterator<Item = (Node<'t>, &'s str)> {
    let block = body.part(Kind::Block).filter(|block| {
        let mut parts = block.parts();
        parts.next().is_some_and(|part| part.k() == Kind::Variable)
            && parts
                .next()
                .is_some_and(|part| part.is_error() && part.text(text).starts_with('&'))
    });
    block.into_iter().flat_map(move |block| {
        let mut nodes = block.descendants();
        // Consume through the real brace, or exhaust the iterator if it is missing.
        nodes.find(|node| {
            node.k() == Kind::Token
                && node.text(text) == "}"
                && node.start_position().column == block.start_position().column
                && node.parent().is_some_and(|parent| parent.is_error())
        });
        let mut literal_end = 0;
        nodes.filter_map(move |node| {
            if node.start_byte() < literal_end {
                return None;
            }
            if matches!(node.k(), Kind::String | Kind::MultilineString) {
                literal_end = node.end_byte();
                return None;
            }
            if node.k() == Kind::Value
                && node.parent() == Some(block)
                && node.start_position().column == 0
            {
                let name = single_name(node)?;
                return (name.start_byte() == node.start_byte()).then(|| (node, name.text(text)));
            }
            // An annotation or infix expression may swallow an entire lambda
            // head. Require a real assignment in an error covering the name
            // and the backslash, never an `=` owned by a value declaration.
            if node.kind() != "=" || node.is_missing() {
                return None;
            }
            let error = node.parent().filter(Node::is_error)?;
            let start = node.start_byte() - node.start_position().column;
            let name = text.get(start..node.start_byte())?.trim_end();
            (start >= error.start_byte()
                && text
                    .get(node.end_byte()..error.end_byte())?
                    .trim_start_matches([' ', '\t'])
                    .starts_with('\\')
                && name.starts_with(char::is_lowercase)
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && legacy_lambda_head(text.get(node.start_byte()..)?, true))
            .then_some((node, name))
        })
    })
}

/// Recognizes a legacy lambda from the source following a binding name, including `=`.
/// `f = \a, b ->` and `f = \(a, b) ->` can parse only through `a`. Both forms
/// require distinct bare parameters and a body on the same or an indented line.
pub fn legacy_lambda(rest: &str) -> bool {
    legacy_lambda_head(rest, false)
}

fn legacy_lambda_head(rest: &str, allow_records: bool) -> bool {
    let mut lines = rest.lines();
    let head = lines.next().unwrap_or_default();
    let Some((args, body)) = head
        .trim_start()
        .strip_prefix('=')
        .and_then(|rhs| rhs.trim_start().strip_prefix('\\'))
        .and_then(|rhs| rhs.split_once("->"))
    else {
        return false;
    };
    let args = args.trim();
    let args = args
        .strip_prefix('(')
        .and_then(|args| args.strip_suffix(')'))
        .filter(|args| args.contains(','))
        .unwrap_or(args);
    let has_code = |line: &str| !line.trim().is_empty() && !line.trim_start().starts_with('#');
    let mut seen = FxHashSet::default();
    let mut record = false;
    (has_code(body)
        || lines
            .take_while(|line| line.starts_with([' ', '\t']))
            .any(has_code))
        && args.split(',').map(str::trim).all(|mut arg| {
            // Accept flat `{ a, b }` patterns, but not aliases or nested records.
            if allow_records
                && !record
                && let Some(first) = arg.strip_prefix('{')
            {
                record = true;
                arg = first.trim_start();
            }
            if record && let Some(last) = arg.strip_suffix('}') {
                record = false;
                arg = last.trim_end();
            }
            arg.starts_with(char::is_lowercase)
                && arg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && seen.insert(arg)
        })
        && !record
}

/// Only lambdas and aliases can be instantiated at different types per use.
pub(crate) fn is_general(declaration: Node<'_>) -> bool {
    let mut value = declaration.field("body");
    while let Some(around) = value
        && matches!(around.k(), Kind::Body | Kind::Parenthesized)
    {
        value = around.parts().next();
    }
    value.is_some_and(|value| matches!(value.k(), Kind::Lambda | Kind::Variable))
}

/// The name in `name = value`.
pub(crate) fn single_name(node: Node<'_>) -> Option<Node<'_>> {
    let pattern = node.part(Kind::DeclaredPattern)?.parts().next()?;
    match pattern.k() {
        Kind::NamePattern => pattern.part(Kind::Identifier),
        _ => None,
    }
}

/// The parser can read `{ name }` as a block containing a single variable.
pub(crate) fn record_in_braces(node: Node<'_>) -> Option<Node<'_>> {
    fn only(node: Node<'_>, kind: Kind) -> Option<Node<'_>> {
        let mut parts = node.parts();
        let first = parts.next().filter(|part| part.k() == kind)?;
        parts.next().is_none().then_some(first)
    }
    if node.has_error() {
        return None;
    }
    let block = match node.k() {
        Kind::Body => only(node, Kind::Block)?,
        Kind::Block => node,
        _ => return None,
    };
    only(only(block, Kind::Variable)?, Kind::Identifier)
}

pub(crate) struct Unpack<'t> {
    pub lambda: usize,
    pub tag: Node<'t>,
    pub name: Node<'t>,
    pub value: Node<'t>,
    pub rest: Vec<Node<'t>>,
}

/// A leading `@Wrapper({ field }) = value` is parsed as a lambda returning a
/// constructor, an erroneous `=`, and file-level statements. Keep the indented
/// continuation local in both declaration extraction and expression resolution.
pub(crate) fn declarations<'t>(
    around: Node<'t>,
    text: &str,
    budget: &Budget,
    legacy: bool,
) -> impl Iterator<Item = (Node<'t>, Option<Unpack<'t>>, bool)> {
    let mut parts = around.parts().peekable();
    let mut annotation_end = 0;
    std::iter::from_fn(move || {
        let part = parts.next()?;
        // A damaged tuple pattern can span a signature, the entire next
        // lambda head and several statements. Only its RHS is an expression.
        if legacy
            && part.k() == Kind::Value
            && part.has_error()
            && let Some(left) = part.part(Kind::DeclaredPattern)
            && left.has_error()
            && budget.spend(left.byte_range().len())
            && let Some(body) = part.field("body")
            && legacy_swallowed_lambda(left, text)
        {
            return Some((body, None, false));
        }
        // A legacy `where a implements Ability, ...` becomes an error and
        // several expressions. Visit those names, but don't let them detach
        // a file-level function annotation from the matching value below.
        if around.k() == Kind::File
            && part.k() == Kind::Annotation
            && part.start_position().column == 0
            && part.part(Kind::FunctionType).is_some()
            && parts
                .peek()
                .is_some_and(|next| next.is_error() && (legacy || next.text(text) == "where"))
            && let Some((tail, rest)) = text[part.end_byte()..].split_once('\n')
            && budget.spend(1 + tail.len())
            && tail.split_whitespace().next() == Some("where")
            && tail.split_whitespace().any(|word| word == "implements")
            && let Some(name) = part.part(Kind::AnnotatedName)
            && let Some(after_name) = rest.strip_prefix(name.text(text))
            && after_name.trim_start_matches([' ', '\t']).starts_with('=')
        {
            annotation_end = part.end_byte() + tail.len();
        }
        let in_annotation =
            part.end_byte() <= annotation_end && matches!(part.k(), Kind::Body | Kind::Error);
        let mut unpack = || {
            if around.k() != Kind::File || part.k() != Kind::Value || !part.has_error() {
                return None;
            }
            let lambda = part.field("body")?.part(Kind::Lambda)?;
            let call = lambda.field("body")?.part(Kind::Call)?;
            let marker = lambda.part(Kind::Error)?;
            let start = call.start_position();
            if marker.text(text).trim_start() != "@"
                || marker.end_byte() != call.start_byte()
                || start.row == lambda.start_position().row
                || start.column <= part.start_position().column + 1
                || call.has_error()
            {
                return None;
            }
            let tag = call.field("caller")?.part(Kind::Tag)?;
            let mut args = call.fields("args");
            let name = record_in_braces(args.next()?)?;
            if tag.parts().count() != 1 || args.next().is_some() {
                return None;
            }
            let line = call.end_position().row;
            parts.next_if(|node| {
                node.is_error() && node.text(text) == "=" && node.start_position().row == line
            })?;
            let value = parts.next_if(|node| {
                node.k() == Kind::Body && !node.has_error() && node.start_position().row == line
            })?;
            let mut rest = Vec::new();
            while let Some(next) = parts.next_if(|node| {
                matches!(node.k(), Kind::Value | Kind::Body)
                    && node.start_position().column + 1 == start.column
                    && budget.spend(1)
            }) {
                rest.push(next);
            }
            Some(Unpack {
                lambda: lambda.id(),
                tag,
                name,
                value,
                rest,
            })
        };
        Some((part, unpack(), in_annotation))
    })
}

pub(crate) struct SplitLambda {
    pub bindings: Vec<(At, SymbolKind)>,
    pub uses: Vec<At>,
}

pub(crate) struct SplitPipeline<'t> {
    pub local: SplitLambda,
    pub arguments: Vec<At>,
    pub stage: Option<Node<'t>>,
}

/// `f = \x -> M.g x |> stage` can end at `M.g`. A callback passed to
/// `M.make` can also leave its parameter and arguments as file siblings.
/// Require the application immediately after the arrow, with no inner scope.
pub(crate) fn split_pipeline<'t>(
    text: &str,
    root: Node<'t>,
    mut nodes: impl Iterator<Item = Node<'t>>,
    budget: &Budget,
) -> Option<SplitPipeline<'t>> {
    let outer = nodes.next()?;
    if outer.k() != Kind::Value
        || outer.parent() != Some(root)
        || outer.start_position().column != 0
    {
        return None;
    }
    let start = single_name(outer)?.end_byte();
    let mut lines = text.get(start..)?.split_inclusive('\n');
    let head = lines.next()?;
    let rhs = head.trim().strip_prefix('=')?.trim_start();
    let (param, indent, offset) = if let Some(lambda) = rhs.strip_prefix('\\') {
        if !root.is_error() {
            return None;
        }
        (lambda.strip_suffix("->")?.trim_end(), 0, start + head.len())
    } else {
        let call = outer.field("body")?.part(Kind::Variable)?;
        if call.has_error() || call.part(Kind::Module).is_none() || call.text(text) != rhs {
            return None;
        }
        let callback = lines.next()?;
        let indent = callback.len() - callback.trim_start().len();
        let lambda = callback.trim().strip_prefix('\\')?.strip_suffix("->")?;
        let (arg, tag) = lambda.split_once(", @")?;
        if indent == 0 || !capital_name(tag.trim_end().strip_suffix("{}")?.trim_end()) {
            return None;
        }
        (arg, indent, start + head.len() + callback.len())
    };
    let line = lines.next()?;
    if !budget.spend(offset - start + line.len())
        || !legacy_operand(param)
        || line.len() - line.trim_start().len() <= indent
    {
        return None;
    }
    let (call, _) = line.split_once("|>")?;
    let pipe = offset + call.len();
    let node = nodes.find(|part| part.byte_range().contains(&pipe))?;
    let expr = match node.k() {
        Kind::Body => node.part(Kind::BinaryOperators)?,
        Kind::BinaryOperators => node,
        _ => return None,
    };
    if node.parent() != Some(root)
        || expr.has_error()
        || expr.parts().count() != 3
        || expr.part(Kind::Operator)?.start_byte() != pipe
    {
        return None;
    }
    let name = legacy_pipe_callees(expr, text).next()?;
    let mut stage = (name.parent()?.byte_range() == name.byte_range()).then_some(name);
    let args = flat_arguments(call, offset, Kind::Variable)?;
    if args.is_empty() {
        return None;
    }
    let (mut uses, arguments): (Vec<_>, _) = args
        .into_iter()
        .partition(|&site| &text[crate::range(site)] == param);
    if let Some(local) = stage.take_if(|name| name.text(text) == param) {
        uses.push(at(local));
    }
    // The lexer can drop the first letter of `\num`; keep the source span.
    let begin = start + text[start..offset].rfind('\\')? + 1;
    let binding = (begin as u32, (begin + param.len()) as u32);
    Some(SplitPipeline {
        local: SplitLambda {
            bindings: vec![(binding, SymbolKind::Parameter)],
            uses,
        },
        arguments,
        stage,
    })
}

fn split_arrow<'t>(node: Node<'t>, text: &str) -> Option<(Node<'t>, Node<'t>)> {
    let mut parts = node.part(Kind::BinaryOperators)?.parts();
    let (left, op, right) = (parts.next()?, parts.next()?, parts.next()?);
    (node.k() == Kind::Body && !node.has_error() && op.text(text) == "->" && parts.next().is_none())
        .then_some((left, right))
}

/// Recovery turns the end of a legacy lambda head and its first local into
/// file siblings: `last -> local`, then `=` or `= \` for a nested helper.
/// The arrow is not a method call. Check the full head, including lost tokens.
fn split_head<'s, 't>(
    text: &'s str,
    outer: Node<'t>,
    parts: &mut impl Iterator<Item = Node<'t>>,
    spend: impl FnOnce(usize) -> bool,
) -> Option<(&'s str, Node<'t>, Node<'t>)> {
    if outer.k() != Kind::Value
        || outer.start_position().column != 0
        || outer.parent()?.k() != Kind::File
    {
        return None;
    }
    let row = outer.start_position().row;
    // With just one parameter, `arg -> local` is the outer value's body
    // rather than a separate file sibling after a comma.
    let embedded = outer.end_position().row > row;
    let body = if embedded {
        outer.field("body")?
    } else {
        parts.find(|node| node.end_position().row > row)?
    };
    let (_, function) = split_arrow(body, text)?;
    let marker = parts.next()?;
    let indent = function.start_position().column;
    if function.k() != Kind::Variable
        || !marker.is_error()
        || function.start_position().row != row + 1
        || indent == 0
    {
        return None;
    }
    let head = text.get(single_name(outer)?.end_byte()..function.start_byte())?;
    if !spend(1 + head.len()) {
        return None;
    }
    let args = head
        .trim()
        .strip_prefix('=')?
        .trim_start()
        .strip_prefix('\\')?
        .strip_suffix("->")?;
    // Do not extend the distinct continuation and wrapper recoveries.
    if embedded && (marker.text(text) == "=" || args.contains('@')) {
        return None;
    }
    Some((args, function, marker))
}

fn helper_heads<'t>(
    root: Node<'t>,
    text: &str,
) -> impl Iterator<Item = (Node<'t>, usize, frigg_syntax::Children<'t>)> {
    let mut parts = root.children();
    std::iter::from_fn(move || {
        while let Some(outer) = parts.next() {
            let mut tail = parts.clone();
            if let Some((args, name, marker)) = split_head(text, outer, &mut tail, |_| true)
                && let Some((depth, true)) = helper_head(text, args, name, marker, |_| true)
            {
                return Some((name, depth, tail));
            }
        }
        None
    })
}

/// Bare local function names recovered from a legacy file, for outline spans.
pub fn legacy_local_lambdas<'t>(root: Node<'t>, text: &str) -> impl Iterator<Item = Node<'t>> {
    helper_heads(root, text).map(|(name, _, _)| name)
}

/// Proven callee byte ranges for [`legacy_local_lambdas`], in source order.
/// Pass the same recovered legacy file root as for the outline.
pub fn legacy_local_calls(
    root: Node<'_>,
    text: &str,
) -> impl Iterator<Item = std::ops::Range<usize>> {
    helper_heads(root, text).flat_map(move |(name, depth, tail)| {
        let parts = tail
            .filter(|n| n.is_named() && !matches!(n.k(), Kind::LineComment | Kind::DocComment))
            .take_while(|n| n.start_position().column != 0);
        helper_calls(text, name, depth, parts, |_| true, &mut Vec::new())
            .unwrap_or_default()
            .into_iter()
            .map(crate::range)
    })
}

/// Return the body's indentation and whether both heads bind only distinct,
/// simple names. Ambiguous patterns can hide a file value but cannot prove a link.
fn helper_head(
    text: &str,
    args: &str,
    name: Node<'_>,
    marker: Node<'_>,
    spend: impl FnOnce(usize) -> bool,
) -> Option<(usize, bool)> {
    let rest = text.get(name.end_byte()..)?;
    let mut lines = rest.lines();
    let head = lines.next()?;
    let body = lines.next()?;
    if !spend(1 + head.len() + body.len())
        || marker.start_position().row != name.start_position().row
        || marker.text(text).strip_prefix('=')?.trim_start() != "\\"
        || !simple_name(name.text(text))
    {
        return None;
    }
    let depth = body.len() - body.trim_start_matches(' ').len();
    let (_, params) = head.trim_end().strip_suffix("->")?.split_once('\\')?;
    let mut seen = FxHashSet::default();
    let unique = args
        .split(',')
        .chain([name.text(text)])
        .chain(params.split(','))
        .map(str::trim)
        .all(|arg| simple_name(arg) && seen.insert(arg));
    (depth > name.start_position().column).then(|| (depth, unique && legacy_lambda(rest)))
}

fn simple_name(name: &str) -> bool {
    name.starts_with(char::is_lowercase)
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Require a bare callee at the start of an expression and arguments in
/// sibling nodes. Stop at the first enclosing statement, even if the parser
/// swallowed the dedent into a larger expression.
fn helper_calls<'t>(
    text: &str,
    function: Node<'t>,
    body_indent: usize,
    parts: impl Iterator<Item = Node<'t>>,
    spend: impl Fn(usize) -> bool,
    open: &mut Vec<At>,
) -> Option<Vec<At>> {
    let name = function.text(text);
    let indent = function.start_position().column;
    let mut parts = parts.peekable();
    let keyword = |word: &str| {
        matches!(
            word,
            "as" | "is" | "then" | "else" | "if" | "when" | "and" | "or"
        )
    };
    let mut call = |line: usize, code: &str, aligned: bool, arm: bool, open: &mut Vec<At>| {
        let stop = line + code.len();
        let rhs = code
            .split_once("->")
            .map_or(code, |(_, rhs)| rhs.trim_start());
        let start = stop - rhs.len();
        let rest = rhs.strip_prefix(name)?;
        if !rest.starts_with([' ', '\t'])
            || rest.contains(['=', '\\'])
            || rest.contains("->")
            || rest.contains("<-")
        {
            return None;
        }
        let end = start + name.len();
        let mut prefix = None;
        while let Some(part) = parts.next_if(|n| n.end_byte() < end) {
            prefix = Some(part);
        }
        if aligned
            && line == start
            && let Some(error) = parts.peek().filter(|n| n.is_error())
        {
            // A multiline tuple in the last match arm can swallow the aligned
            // result, leaving only its final empty list as punctuation.
            if error.end_byte() != stop || !spend(error.descendants().len()) {
                return None;
            }
            let mut tokens = error.children();
            if tokens.next()?.text(text) != "->" || tokens.next()?.text(text) != "(" {
                return None;
            }
            let (tuple, left, right) = (tokens.next()?, tokens.next()?, tokens.next()?);
            let application = code.strip_suffix("[]")?;
            if tuple.part(Kind::Tuple).is_none()
                || !tuple.text(text).ends_with(')')
                || !text.get(tuple.end_byte()..start)?.trim().is_empty()
                || left.text(text) != "["
                || right.text(text) != "]"
                || left.start_byte() != stop - 2
                || tokens.next().is_some()
                || !application.ends_with([' ', '\t'])
                || application.split_whitespace().any(keyword)
            {
                return None;
            }
            flat_arguments(application, start, Kind::Variable)?;
            return Some(((start as u32, end as u32), false));
        }
        // The head can be the final word of a recovered `if` or `arg -> ...`.
        // A surviving lexical block still owns its own variables.
        let head = parts.next_if(|n| n.k() == Kind::Body && n.end_byte() == end)?;
        if !spend(head.descendants().len()) {
            return None;
        }
        let var = head
            .descendants()
            .find(|v| v.k() == Kind::Variable && v.byte_range() == (start..end))?;
        if !matches!(
            var.parent()?.k(),
            Kind::Body | Kind::BinaryOperators | Kind::Then | Kind::Else
        ) {
            return None;
        }
        // The arrow belongs to either a one-payload tag arm or an aligned
        // returned lambda. Its binder can shadow the helper at this call.
        let mut ambiguous = false;
        if line != start {
            let prefix = prefix?;
            let (arg, callee) = split_arrow(head, text)?;
            let before = text.get(line..arg.start_byte())?;
            let valid = if aligned {
                before == "\\"
                    && prefix.is_error()
                    && prefix.end_byte() == arg.start_byte()
                    && prefix.text(text).trim() == "\\"
            } else {
                arm && prefix.start_byte() == line
                    && prefix.part(Kind::TagValue).is_some()
                    && !prefix.has_error()
                    && prefix.text(text) == before.trim_end()
            };
            if valid && arg.k() == Kind::Variable && arg.text(text) == name {
                // The payload or parameter itself is not a file reference either.
                open.push(at(arg));
            }
            ambiguous = !valid
                || callee != var
                || arg.k() != Kind::Variable
                || !simple_name(arg.text(text))
                || arg.text(text) == name;
        }
        let mut previous = end;
        while let Some(arg) = parts.next_if(|n| n.start_byte() < stop) {
            let gap = text.get(previous..arg.start_byte())?;
            if gap.is_empty()
                || !gap.trim().is_empty()
                || arg.k() != Kind::Body
                || !matches!(
                    arg.parts().next()?.k(),
                    Kind::Variable
                        | Kind::FieldAccess
                        | Kind::Const
                        | Kind::List
                        | Kind::Parenthesized
                        | Kind::TagValue
                )
                || keyword(arg.text(text))
            {
                return None;
            }
            previous = arg.end_byte();
        }
        (previous > end && previous == stop).then(|| (at(var), ambiguous))
    };
    let mut uses = Vec::new();
    let mut shadow = false;
    let mut parents = Vec::new();
    let (_, body) = text.get(function.end_byte()..)?.split_once('\n')?;
    let mut offset = text.len() - body.len();
    for line in body.split_inclusive('\n') {
        if !spend(1 + line.len()) {
            return None;
        }
        let code = line.trim_start_matches(' ');
        let depth = line.len() - code.len();
        let start = offset + depth;
        offset += line.len();
        // A `#` in a pattern literal must not hide a later binding.
        let code = match code.split_once('#') {
            Some((before, _)) if !before.contains(['"', '\'']) => before,
            _ => code,
        }
        .trim_end();
        if code.is_empty() {
            continue;
        }
        if depth != indent && depth < body_indent {
            break;
        }
        // Remember only the nearest less-indented statement, without
        // rescanning all earlier arms for each inline result.
        while parents.pop_if(|(level, _)| *level >= depth).is_some() {}
        let arm = parents.last().is_some_and(|&(_, matched)| matched);
        let matched = code
            .strip_prefix("when ")
            .and_then(|s| s.strip_suffix(" is"))
            .is_some_and(|s| !s.trim().is_empty());
        parents.push((depth, matched));
        if let Some((site, ambiguous)) = call(start, code, depth == indent, arm, open) {
            if ambiguous || shadow && depth > indent {
                open.push(site);
            } else {
                uses.push(site);
            }
        } else {
            // An earlier occurrence may be a lost binding or pattern. Its scope
            // cannot extend into the enclosing function's aligned result.
            shadow |= words(code).any(|(_, word)| word == name);
        }
        if depth == indent {
            break;
        }
    }
    Some(uses)
}

pub(crate) fn split_lambda<'t>(
    text: &str,
    mut parts: impl Iterator<Item = Node<'t>> + Clone,
    budget: &Budget,
    open: &mut Vec<At>,
) -> Option<SplitLambda> {
    let outer = parts.next()?;
    let tail = parts.clone();
    let Some((args, function, marker)) = split_head(text, outer, &mut parts, |n| budget.spend(n))
    else {
        return split_parameters(text, outer, tail.clone(), budget)
            .or_else(|| interpolated_parameters(text, outer, tail, budget));
    };
    let row = outer.start_position().row;
    let indent = function.start_position().column;
    if marker.start_position().row == row + 1 {
        match marker.text(text) {
            "=" => {
                if let Some(mut local) = split_continuation(text, args, function, budget) {
                    // The continuation parameter and the captured outer arguments
                    // are distinct. Don't reinterpret an unresolved continuation.
                    if matches!(local.bindings.as_slice(), [(_, SymbolKind::Parameter)])
                        && let Some(captured) = interpolated_parameters(text, outer, tail, budget)
                    {
                        local.bindings.extend(captured.bindings);
                        local.uses.extend(captured.uses);
                    }
                    return Some(local);
                }
                return split_guard_local(text, args, function, parts, budget)
                    .or_else(|| split_parameters(text, outer, tail, budget));
            }
            ":" => return split_parameters(text, outer, tail, budget),
            _ => {}
        }
    }
    if !args.contains('@') {
        let (depth, valid) = helper_head(text, args, function, marker, |n| budget.spend(n))?;
        let mut uses = helper_calls(text, function, depth, parts, |n| budget.spend(n), open)?;
        let mut bindings = Vec::new();
        if valid {
            bindings.push((at(function), SymbolKind::Function));
        } else {
            uses.push(at(function));
        }
        return Some(SplitLambda { bindings, uses });
    }
    let (parameter, body) = split_arrow(parts.next()?, text)?;
    let start = body.start_position();
    let word = |s: &str| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if parameter.k() != Kind::Variable
        || marker.text(text).strip_prefix('=')?.trim_start() != "\\"
        || marker.end_byte() != parameter.start_byte()
        || parameter.start_position().row != row + 1
        || start.row != row + 2
        || start.column <= indent
    {
        return None;
    }
    // The lexer can drop the first letter after `\`. Check the full source
    // of each pattern, rejecting duplicate or more complex bindings.
    let mut seen = FxHashSet::default();
    let locals = [function.text(text), parameter.text(text)];
    for arg in args.split(',').map(str::trim).chain(locals) {
        let mut name = arg;
        if let Some(wrapped) = arg.strip_prefix('@') {
            let (tag, pattern) = wrapped.split_once(' ')?;
            if !tag.starts_with(char::is_uppercase) || !word(tag) {
                return None;
            }
            name = pattern.trim();
            if let Some(record) = name.strip_prefix('{') {
                name = record.strip_suffix('}')?.trim();
            }
        }
        if !name.starts_with(char::is_lowercase) || !word(name) || !seen.insert(name) {
            return None;
        }
    }

    // The first line is either `when f x ... is` or `{ ... } = f x ...`.
    // Only accept a flat application before any possible inner shadow.
    let matched = body.text(text) == "when";
    let mut end = body.end_byte();
    if !matched {
        let equal = parts.next()?;
        if body.k() != Kind::Record
            || equal.text(text) != "="
            || equal.start_position().row != start.row
        {
            return None;
        }
        end = equal.end_byte();
    }
    let mut parts = parts.peekable();
    let mut uses = Vec::new();
    let mut count = 0;
    let mut last = "";
    while let Some(part) = parts.next_if(|node| node.start_position().row == start.row) {
        let gap = text.get(end..part.start_byte())?;
        if part.k() != Kind::Body
            || part.has_error()
            || part.end_position().row != start.row
            || gap.is_empty()
            || !gap.trim().is_empty()
        {
            return None;
        }
        end = part.end_byte();
        let variable = part.part(Kind::Variable)?;
        last = variable.text(text);
        if count > 0 && last == parameter.text(text) {
            uses.push(at(variable));
        }
        count += 1;
    }
    if count < 2 + usize::from(matched) || matched != (last == "is") {
        return None;
    }

    // Only the very next aligned binding can use the helper here. Check the
    // source too: an error spanning several lines can hide an earlier dedent.
    if let Some(next) = parts.find(|node| node.start_position().column <= indent)
        && next.start_position().column == indent
        && next.k() == Kind::Value
        && single_name(next).is_some_and(|name| name.text(text) != function.text(text))
        && let Some(record) = next.field("body").and_then(|rhs| rhs.part(Kind::Record))
        && let Some(between) = text.get(body.start_byte()..next.start_byte())
        && budget.spend(1 + between.len() + next.byte_range().len())
        && between.lines().skip(1).all(|line| {
            line.trim().is_empty() || line.bytes().take_while(|b| *b == b' ').count() >= start.column
        })
        // Earlier errors can turn a valid record's first field into an error.
        && (!next.has_error() || parse(next.text(text)).is_some_and(|tree| {
            let root = tree.root_node();
            !root.has_error() && root.children().count() == 1 && root.part(Kind::Value)
                .and_then(|value| value.field("body"))
                .is_some_and(|body| body.part(Kind::Record).is_some())
        }))
    {
        for field in record.parts().filter(|part| part.k() == Kind::RecordField) {
            if !field.has_error()
                && let Some(value) = field
                    .part(Kind::Body)
                    .and_then(|part| part.part(Kind::Variable))
                && value.text(text) == function.text(text)
            {
                uses.push(at(value));
            }
        }
    }
    Some(SplitLambda {
        bindings: vec![
            (at(function), SymbolKind::Function),
            (at(parameter), SymbolKind::Parameter),
        ],
        uses,
    })
}

/// `arg -> M.print` and its string argument can be separate file expressions.
/// With a record pattern the string itself can be the right operand of `->`.
fn interpolated_parameters<'t>(
    text: &str,
    outer: Node<'t>,
    parts: impl Iterator<Item = Node<'t>>,
    budget: &Budget,
) -> Option<SplitLambda> {
    let pos = outer.start_position();
    if outer.k() != Kind::Value || pos.column != 0 || outer.parent()?.k() != Kind::File {
        return None;
    }
    let mut parts = parts.take_while(|_| budget.spend(1));
    let arrow = if outer.end_position().row == pos.row {
        parts.find(|part| part.end_position().row > pos.row)?
    } else {
        outer.field("body")?
    };
    let (last, first) = split_arrow(arrow, text)?;
    let indent = first.start_position().column;
    if indent == 0
        || first.start_position().row != pos.row + 1
        || last.end_position().row != pos.row
        || !matches!(first.k(), Kind::Variable | Kind::Const)
    {
        return None;
    }
    let string = std::iter::once(first).chain(parts).find_map(|part| {
        if part.has_error() {
            return None;
        }
        let literal = match part.k() {
            Kind::Const => part,
            Kind::Body => part
                .part(Kind::Const)
                .or_else(|| part.part(Kind::Crash)?.part(Kind::Body)?.part(Kind::Const))?,
            _ => return None,
        };
        literal
            .part(Kind::String)
            .filter(|s| s.part(Kind::Interpolation).is_some())
    })?;
    let start = single_name(outer)?.end_byte();
    let args = text.get(start..last.end_byte())?;
    if !budget.spend(string.end_byte() - start)
        || args.contains("->")
        || !legacy_lambda_head(&text[start..first.end_byte()], true)
        || text.get(last.end_byte()..first.start_byte())?.trim() != "->"
    {
        return None;
    }
    let mut names = FxHashSet::default();
    let mut bindings = Vec::new();
    for (offset, name) in words(args) {
        if !legacy_operand(name) {
            return None;
        }
        let at = (start + offset) as u32;
        bindings.push(((at, at + name.len() as u32), SymbolKind::Parameter));
        names.insert(name);
    }
    // A flat `when` subject reads arguments. Other mentions before the
    // string could be binders, including payloads and nested parameters.
    let mut uses = Vec::new();
    let mut offset = first.start_byte() - indent;
    for line in text[offset..string.start_byte()].split_inclusive('\n') {
        let depth = line.len() - line.trim_start().len();
        if depth < indent {
            return None;
        }
        let code = line.trim();
        let start = offset + depth;
        offset += line.len();
        if let Some(subject) = code
            .strip_prefix("when ")
            .and_then(|s| s.strip_suffix(" is"))
            && let Some(args) = flat_arguments(subject, start + "when ".len(), Kind::Variable)
        {
            uses.extend(
                args.into_iter()
                    .filter(|site| names.contains(&text[crate::range(*site)])),
            );
            continue;
        }
        for (_, word) in words(code) {
            names.remove(word);
        }
    }
    for part in string.parts() {
        if part.k() == Kind::Interpolation
            && part.text(text).starts_with("$(")
            && part.parts().all(|arg| arg.k() == Kind::Variable)
        {
            for arg in part.parts() {
                if names.contains(arg.text(text)) {
                    uses.push(at(arg));
                }
            }
        }
    }
    (!uses.is_empty()).then_some(SplitLambda { bindings, uses })
}

/// `f = \a, b ->` can end at `a`, leaving `b -> ...` and the rest of the
/// function as file siblings. Stop at any unproven binding or dedent.
fn split_parameters<'t>(
    text: &str,
    outer: Node<'t>,
    mut parts: impl Iterator<Item = Node<'t>> + Clone,
    budget: &Budget,
) -> Option<SplitLambda> {
    let pos = outer.start_position();
    if outer.k() != Kind::Value || pos.column != 0 || outer.parent()?.k() != Kind::File {
        return None;
    }
    let first = outer.field("body")?.part(Kind::Variable)?;
    let arrow = parts.find(|node| node.end_position().row > pos.row)?;
    let (last, branch) = split_arrow(arrow, text)?;
    let indent = branch.start_position().column;
    let prefix = text.get(single_name(outer)?.end_byte()..first.start_byte())?;
    let local = branch.k() == Kind::Variable;
    if !(local
        || branch.k() == Kind::If
            && branch.field("guard")?.k() == Kind::Variable
            && branch.part(Kind::Then)?.part(Kind::Variable).is_some())
        || indent == 0
        || last.k() != Kind::Variable
        || last.start_position().row != pos.row
        || !budget.spend(branch.start_byte() - outer.start_byte())
        || prefix.trim_start().strip_prefix('=')?.trim() != "\\"
    {
        return None;
    }
    // Check the full source, including any letters swallowed by the lexer.
    let mut names = FxHashSet::default();
    let mut bindings = Vec::new();
    let mut offset = first.start_byte();
    for arg in text.get(offset..last.end_byte())?.split(',') {
        let name = arg.trim();
        if !legacy_operand(name) || !names.insert(name) {
            return None;
        }
        let start = (offset + arg.len() - arg.trim_start().len()) as u32;
        bindings.push(((start, start + name.len() as u32), SymbolKind::Parameter));
        offset += arg.len() + 1;
    }

    // Skip the helper's signature (type variables are not captures) and
    // remove any outer names bound again by the helper or its tuple pattern.
    let mut body = branch.start_byte() - indent;
    if local {
        let mut lines = text[body..].split_inclusive('\n');
        let first = lines.next()?;
        let name = branch.text(text);
        if !budget.spend(first.len()) || !legacy_operand(name) || names.contains(name) {
            return None;
        }
        let rhs = first.trim_start().strip_prefix(name)?.trim_start();
        if rhs.starts_with(':') && rhs.contains("->") {
            let head = lines.next()?;
            if !budget.spend(head.len()) || head.len() - head.trim_start().len() != indent {
                return None;
            }
            let params = head
                .trim()
                .strip_prefix(name)?
                .trim_start()
                .strip_prefix('=')?
                .trim_start()
                .strip_prefix('\\')?
                .strip_suffix("->")?;
            for param in params.split(',').map(str::trim) {
                if !legacy_operand(param) {
                    return None;
                }
                names.remove(param);
            }
            body += first.len() + head.len();
        } else if !rhs.starts_with('=')
            || parts.clone().nth(1)?.part(Kind::BinaryOperators).is_none()
        {
            return None;
        }
    }
    let mut nodes = std::iter::once(branch)
        .chain(parts)
        .flat_map(|part| part.descendants())
        .take_while(|_| budget.spend(1))
        .peekable();
    let mut uses = Vec::new();
    offset = body;
    while nodes.next_if(|n| n.start_byte() < body).is_some() {}
    let mut subject = None;
    let mut arm = None;
    for line in text[offset..].split_inclusive('\n') {
        if !budget.spend(line.len()) {
            return None;
        }
        offset += line.len();
        let code = line.trim_start();
        if code.is_empty() || code.starts_with('#') {
            continue;
        }
        let depth = line.len() - code.len();
        if depth < indent
            || arm.is_some_and(|col| depth <= col)
            || code.contains(['#', '\\', '"', '{', ':'])
            || code.contains("<-")
        {
            break;
        }
        if let Some(col) = subject.take() {
            let Some((pattern, guard)) = code.split_once(" if ") else {
                break;
            };
            if depth <= col
                || pattern.contains(['\'', '|', '='])
                || !guard.trim_end().ends_with("->")
                || guard.split("||").any(|part| part.contains('|'))
            {
                break;
            }
            // A payload can shadow an argument in both the guard and result.
            for (_, word) in words(pattern) {
                names.remove(word);
            }
            arm = Some(depth);
        } else if local && let Some((lhs, rhs)) = code.split_once(" = ") {
            if rhs.contains(['=', '|']) || rhs.contains("->") {
                break;
            }
            let pattern = lhs
                .strip_prefix('(')
                .and_then(|p| p.strip_suffix(')'))
                .unwrap_or(lhs);
            for bound in pattern.split(',').map(str::trim) {
                if !legacy_operand(bound) {
                    return None;
                }
                names.remove(bound);
            }
        } else if code.contains(['=', '|']) || code.contains("->") {
            break;
        } else if words(code).any(|(_, word)| word == "when") {
            if !code.starts_with("when ") || !code.trim_end().ends_with(" is") || arm.is_some() {
                break;
            }
            subject = Some(depth);
        }
        while let Some(node) = nodes.next_if(|node| node.start_byte() < offset) {
            if node.k() == Kind::Variable && !node.has_error() && names.contains(node.text(text)) {
                uses.push(at(node));
            } else if node.is_error()
                && node.parent()?.k() == Kind::Parenthesized
                && node.end_byte() <= offset
                && node.children().count() == 1
                && let Some(args) =
                    flat_arguments(node.text(text), node.start_byte(), Kind::Variable)
            {
                // `(Mod.drop xs 1)` can lose `xs` inside the `Mod.drop xs` error.
                uses.extend(
                    args.into_iter()
                        .filter(|&site| names.contains(&text[crate::range(site)])),
                );
            }
        }
        if arm.is_some_and(|col| depth > col) {
            break;
        }
    }
    (!uses.is_empty()).then_some(SplitLambda { bindings, uses })
}

/// After `lastArg -> local` the grammar can split both the assignment and
/// the following `when`. Only bind bare variables in unshadowed arm guards.
fn split_guard_local<'t>(
    text: &str,
    args: &str,
    local: Node<'t>,
    parts: impl Iterator<Item = Node<'t>>,
    budget: &Budget,
) -> Option<SplitLambda> {
    let name = local.text(text);
    let indent = local.start_position().column;
    let mut seen = FxHashSet::default();
    if !args
        .split(',')
        .map(str::trim)
        .chain([name])
        .all(|arg| legacy_operand(arg) && seen.insert(arg))
    {
        return None;
    }
    let mut offset = local.start_byte();
    let mut lines = text[offset..].split_inclusive('\n');
    let binding = lines.next()?;
    binding_call(text, offset, offset + binding.trim_end().len(), budget)?;
    offset += binding.len();
    for line in lines.by_ref() {
        if !budget.spend(line.len()) {
            return None;
        }
        offset += line.len();
        let code = line.trim_start();
        if code.is_empty() || code.starts_with('#') {
            continue;
        }
        let subject = code.trim_end().strip_prefix("when ")?.strip_suffix(" is")?;
        if line.len() - code.len() != indent || !legacy_operand(subject) || subject == name {
            return None;
        }
        break;
    }
    let mut sites = parts
        .flat_map(|node| node.descendants())
        .take_while(|_| budget.spend(1))
        .filter(|node| node.k() == Kind::Variable && !node.has_error() && node.text(text) == name)
        .peekable();
    let mut arm_depth = None;
    let mut uses = Vec::new();
    for line in lines {
        if !budget.spend(line.len()) {
            return None;
        }
        let start = offset;
        offset += line.len();
        let code = line.trim_start();
        if code.is_empty() || code.starts_with('#') {
            continue;
        }
        let depth = line.len() - code.len();
        if depth <= indent {
            break;
        }
        if depth != *arm_depth.get_or_insert(depth) {
            continue;
        }
        let (head, _) = line.split_once("->")?;
        let Some((pattern, guard)) = head.split_once(" if ") else {
            continue;
        };
        if head.contains(['#', '\\', '"']) || words(pattern).any(|(_, word)| word == name) {
            continue;
        }
        let end = start + head.len();
        while let Some(site) = sites.next_if(|site| site.start_byte() < end) {
            if site.start_byte() >= end - guard.len() {
                uses.push(at(site));
            }
        }
    }
    (!uses.is_empty()).then(|| SplitLambda {
        bindings: vec![(at(local), SymbolKind::Variable)],
        uses,
    })
}

/// `bind (task x) \arg ->` and `arg <- task x |> bind` introduce the same
/// continuation. The grammar can drop `arg` and the first arguments of a
/// parenthesized call, or swallow the next declaration. Reparse only the
/// immediately following application, with no intervening scope or pattern.
fn split_continuation(
    text: &str,
    args: &str,
    local: Node<'_>,
    budget: &Budget,
) -> Option<SplitLambda> {
    let start = local.start_byte();
    let mut lines = text.get(start..)?.split('\n');
    let (binding, next, body) = (lines.next()?, lines.next()?, lines.next()?);
    if !budget.spend(1 + binding.len() + next.len() + body.len()) {
        return None;
    }
    let next_start = start + binding.len() + 1;
    let body_start = next_start + next.len() + 1;
    let indent = local.start_position().column;
    let spaces = |line: &str| line.bytes().take_while(|b| *b == b' ').count();
    let line = next.trim_end();
    let (name, offset, task, bind, aligned) = if let Some((name, rhs)) = line.split_once(" <- ") {
        let (task, bind) = rhs.split_once(" |> ")?;
        let name = name.trim_start_matches(' ');
        (name, spaces(next), task, bind, spaces(body) == indent)
    } else {
        let (call, name) = line.strip_suffix(" ->")?.split_once(" \\")?;
        let (bind, task) = if let Some(group) = call.strip_suffix(')') {
            group.split_once(" (")?
        } else {
            let (bind, task) = call.trim_start().split_once(' ')?;
            if task.contains(char::is_whitespace) {
                return None;
            }
            (bind, task)
        };
        (name, call.len() + 2, task, bind, spaces(body) > indent)
    };
    if !legacy_operand(name)
        || !simple_name(local.text(text))
        || !flat_arguments(bind, 0, Kind::Variable)?.is_empty()
    {
        return None;
    }
    let position = next_start + offset;
    let parameter = (position as u32, (position + name.len()) as u32);
    let mut seen = FxHashSet::default();
    let unique = args
        .split(',')
        .map(str::trim)
        .chain([local.text(text), name])
        .all(|name| simple_name(name) && seen.insert(name));
    let aligned = aligned && spaces(next) == indent;
    if flat_arguments(task, 0, Kind::Variable)?.is_empty() {
        // `bind M.value \arg ->` binds only the continuation, never the
        // identical name on the task side. Require a complete first assignment.
        let (module, value) = task.split_once('.')?;
        let (result, _) = body.trim_start().split_once('=')?;
        if !unique
            || !aligned
            || !capital_name(module)
            || !legacy_operand(value)
            || !legacy_operand(result.trim_end())
            || result.trim_end() == name
        {
            return None;
        }
        let mut uses = binding_call(
            text,
            body_start + spaces(body),
            body_start + body.len(),
            budget,
        )?;
        uses.retain(|&site| &text[crate::range(site)] == name);
        return (!uses.is_empty()).then(|| SplitLambda {
            bindings: vec![(parameter, SymbolKind::Parameter)],
            uses,
        });
    }
    let (prefix, nested) = body.trim_end().strip_suffix(')')?.split_once(" (")?;
    // Validate the enclosing call before treating ` (` as syntax. It might
    // instead occur in a comment, a literal, or a different declaration.
    flat_arguments(prefix, body_start, Kind::Variable)?;
    let mut uses =
        flat_arguments(nested, body_start + prefix.len() + 2, Kind::Variable).unwrap_or_default();
    let mut bindings = Vec::new();
    if unique && aligned && binding_call(text, start, start + binding.len(), budget).is_some() {
        bindings.push((at(local), SymbolKind::Variable));
        bindings.push((parameter, SymbolKind::Parameter));
    } else {
        uses.extend([at(local), parameter]);
    }
    Some(SplitLambda { bindings, uses })
}

/// In `then outer (inner x (n - 1)) ...` recovery can drop `inner x`
/// entirely. Only reparse between sibling parentheses in the first argument;
/// neither a later error in this arm nor one in `else` can bind its callee.
/// Returns the opening delimiter and the same-line byte range of the callee,
/// or `None` if `spend` denies the scan or reparse.
pub fn legacy_nested_callee<'t>(
    text: &str,
    node: Node<'t>,
    mut spend: impl FnMut(usize) -> bool,
) -> Option<(Node<'t>, std::ops::Range<usize>)> {
    let mut parts = node.children();
    let guard = parts.nth(1)?;
    let keyword = parts.next()?;
    if guard.field_name() != Some("guard")
        || guard.has_error()
        || keyword.k() != Kind::Token
        || keyword.text(text) != "then"
    {
        return None;
    }
    // The outer variable may survive as `then` or as the first error child.
    let first = parts.next()?;
    let mut children = first.children();
    let outer = children.next()?;
    match first.k() {
        Kind::Then if !first.has_error() => {
            children = parts.next().filter(|part| part.is_error())?.children();
        }
        // `then Ok (inner a b)` can leave the tag alone in an error,
        // with the parentheses and the lost callee inside `then`.
        Kind::Error if outer.k() == Kind::Module && first.byte_range() == outer.byte_range() => {
            let then = parts.next().filter(|part| part.k() == Kind::Then)?;
            let wrapped = then.part(Kind::Parenthesized)?;
            wrapped.part(Kind::Error)?;
            children = wrapped.children();
        }
        Kind::Error => {}
        _ => return None,
    }
    let open = children.next()?;
    let gap = text.get(outer.end_byte()..open.start_byte())?;
    if !matches!(outer.k(), Kind::Variable | Kind::Module)
        || outer.has_error()
        || outer.start_byte() != first.start_byte()
        || open.k() != Kind::Token
        || open.text(text) != "("
        || gap.is_empty()
        || !gap.trim().is_empty()
    {
        return None;
    }
    let close = children
        .take_while(|_| spend(1))
        .find(|part| part.k() == Kind::Token && part.text(text) == ")")?;
    let start = open.end_byte();
    let call = text.get(start..close.start_byte())?;
    if outer.start_position().row != close.end_position().row || !spend(1 + call.len()) {
        return None;
    }
    let tree = parse(call)?;
    let root = tree.root_node();
    if root.has_error() || root.k() != Kind::File {
        return None;
    }
    let mut bodies = root.children();
    let callee = bodies
        .next()
        .filter(|body| body.k() == Kind::Body)?
        .part(Kind::Variable)?;
    if callee.part(Kind::Identifier)?.byte_range() != callee.byte_range()
        || callee.text(call).starts_with('$')
        || callee.text(call).ends_with('!')
    {
        return None;
    }
    let mut end = callee.end_byte();
    for body in bodies {
        if body.k() != Kind::Body
            || body.start_byte() <= end
            || !matches!(
                body.parts().next()?.k(),
                Kind::Variable | Kind::Parenthesized | Kind::Const | Kind::TagValue
            )
        {
            return None;
        }
        end = body.end_byte();
    }
    (end > callee.end_byte())
        .then_some((open, start + callee.start_byte()..start + callee.end_byte()))
}

/// In `T := ... implements [Ability { method: value }]` the grammar splits
/// off `implements` and reads each ability as an error before a record.
/// Only a bare identifier occupying the entire field body is a registration.
pub(crate) fn legacy_registrations<'t>(
    text: &str,
    root: Node<'t>,
    mut group: impl Iterator<Item = Node<'t>>,
    budget: &Budget,
) -> Option<Vec<Node<'t>>> {
    let ty = group.next()?;
    if ty.k() != Kind::Nominal
        || ty.has_error()
        || ty.start_position().column != 0
        || ty.parent() != Some(root)
        || group.next()?.text(text) != "implements"
    {
        return None;
    }
    let body = group.next()?;
    // With a derived ability first, `[Eq, Inspect { ... }]` can parse as a pattern.
    let (list, tag_kind, record_kind) = match body.k() {
        Kind::Body => (body.part(Kind::List)?, Kind::TagValue, Kind::Record),
        Kind::Error => (
            body.part(Kind::DeclaredPattern)?.part(Kind::ListPattern)?,
            Kind::TagPattern,
            Kind::RecordPattern,
        ),
        _ => return None,
    };
    if body.parent() != Some(root)
        || list.byte_range() != body.byte_range()
        || !budget.spend(body.end_byte() - ty.end_byte())
        || text.get(ty.end_byte()..list.start_byte())?.trim() != "implements"
    {
        return None;
    }
    let mut values = Vec::new();
    let mut parts = list.children().peekable();
    parts.next_if(|part| part.text(text) == "[")?;
    while parts.peek()?.text(text) != "]" {
        let ability = parts.next()?;
        if ability.is_error() {
            let record = parts.next()?;
            if ability.part(Kind::Module)?.byte_range() != ability.byte_range()
                || record.k() != record_kind
                || record.has_error()
                || record.field("builder").is_some()
            {
                return None;
            }
            for field in record.parts() {
                let value = match field.k() {
                    Kind::RecordField => field.part(Kind::Body).and_then(|rhs| {
                        rhs.part(Kind::Variable)
                            .filter(|var| var.byte_range() == rhs.byte_range())
                    }),
                    Kind::RecordFieldPattern => field.part(Kind::NamePattern),
                    _ => return None,
                };
                if let Some(value) = value
                    && let Some(name) = value.part(Kind::Identifier)
                    && name.byte_range() == value.byte_range()
                    && legacy_operand(name.text(text))
                {
                    values.push(name);
                }
            }
        } else if ability.k() != tag_kind
            || ability.has_error()
            || !capital_name(ability.text(text))
        {
            return None;
        }
        if parts.next_if(|part| part.text(text) == ",").is_none() {
            break;
        }
    }
    (parts.next()?.text(text) == "]" && parts.next().is_none()).then_some(values)
}

/// A damaged `then` can leave `else f` at the end of a lifted assignment
/// and the first argument of `f x` in the next file expression. Require both
/// bare variables and the original horizontal space between them.
pub(crate) fn split_else_callee<'t>(
    text: &str,
    binding: Node<'t>,
    arg: Node<'t>,
) -> Option<(Node<'t>, Node<'t>)> {
    if binding.k() != Kind::Value
        || !binding.has_error()
        || binding.start_position().column == 0
        || binding.parent()?.k() != Kind::File
        || arg.parent() != binding.parent()
        || arg.k() != Kind::Body
        || arg.has_error()
    {
        return None;
    }
    let branch = binding.field("body")?.part(Kind::If)?;
    let (first, _, otherwise) = split_then(text, branch)?;
    let callee = otherwise.part(Kind::Variable)?;
    let name = callee.part(Kind::Identifier)?;
    let gap = text.get(name.end_byte()..arg.start_byte())?;
    let word = arg.text(text);
    (first.is_error()
        && branch.start_position().column > binding.start_position().column
        && text
            .get(single_name(binding)?.end_byte()..branch.start_byte())?
            .trim()
            == "="
        && otherwise.start_position().column == branch.start_position().column
        && name.start_position().column > otherwise.start_position().column
        && name.start_position().row > otherwise.start_position().row
        && name.end_byte() == binding.end_byte()
        && name.byte_range() == callee.byte_range()
        && simple_name(name.text(text))
        && !gap.is_empty()
        && gap.trim_matches([' ', '\t']).is_empty()
        && arg.part(Kind::Variable)?.byte_range() == arg.byte_range()
        && simple_name(word)
        && !matches!(
            word,
            "as" | "is" | "then" | "else" | "if" | "when" | "and" | "or"
        ))
    .then_some((branch, name))
}

/// The two fragments of a damaged `then` between an intact guard and `else`.
fn split_then<'t>(text: &str, node: Node<'t>) -> Option<(Node<'t>, Node<'t>, Node<'t>)> {
    let mut parts = node.children();
    let guard = parts.nth(1)?;
    let keyword = parts.next()?;
    let (first, last) = (parts.next()?, parts.next()?);
    let otherwise = parts.next()?;
    let then = match (first.k(), last.k()) {
        (Kind::Then, Kind::Error) => first,
        (Kind::Error, Kind::Then) => last,
        _ => return None,
    };
    if guard.field_name() != Some("guard")
        || guard.has_error()
        || keyword.k() != Kind::Token
        || keyword.text(text) != "then"
        || then.has_error()
        || otherwise.k() != Kind::Else
        || otherwise.has_error()
        || parts.next().is_some()
    {
        return None;
    }
    Some((first, last, otherwise))
}

/// In `if flag then f Tag x else ...`, the grammar can keep either `f` or `x`
/// as the entire `then`, leaving the other words in a single sibling error.
/// Reparse the complete arm as a sequence of expressions. Only bare names and
/// tags can be recovered this way: no declarations, nested scopes or selectors.
fn then_call(text: &str, error: Node<'_>, budget: &Budget) -> Option<(usize, Vec<At>)> {
    let node = error.parent().filter(|node| node.k() == Kind::If)?;
    let (first, last, _) = split_then(text, node)?;
    if first.start_position().row != last.end_position().row {
        return None;
    }
    let then = if first.is_error() { last } else { first };
    let start = first.start_byte();
    let arm = text.get(start..last.end_byte())?;
    if !budget.spend(1 + arm.len()) {
        return None;
    }
    let tree = parse(arm)?;
    let root = tree.root_node();
    if root.has_error() || root.k() != Kind::File {
        return None;
    }
    let mut values = Vec::new();
    let mut end = 0;
    for body in root.children() {
        if body.k() != Kind::Body || (end != 0 && body.start_byte() == end) {
            return None;
        }
        end = body.end_byte();
        let value = body.parts().next()?;
        match value.k() {
            Kind::Variable if value.part(Kind::Identifier)?.byte_range() == value.byte_range() => {
                let from = start + value.start_byte();
                let to = start + value.end_byte();
                values.push((from as u32, to as u32));
            }
            Kind::TagValue if !values.is_empty() => {}
            _ => return None,
        }
    }
    // Require a callee and at least one value argument.
    (values.len() >= 2).then_some((then.id(), values))
}

/// The file grammar reads `result = List.append xs x` as a declaration
/// followed by expressions. Accept only a complete, single-line assignment
/// with a variable callee and bare arguments, never `obj.x` or a nested scope.
fn binding_call(text: &str, start: usize, end: usize, budget: &Budget) -> Option<Vec<At>> {
    let line = text.get(start..end)?;
    let rest = text.get(end..)?.trim_start_matches([' ', '\t', '\r']);
    if !budget.spend(1 + line.len())
        || line.contains('\n')
        || !(rest.is_empty() || rest.starts_with('\n'))
    {
        return None;
    }
    flat_arguments(line, start, Kind::Value)
}

/// Reparse a space-separated application as sibling expressions. In a binding
/// also return the bare callee; otherwise only the arguments are candidates.
fn flat_arguments(line: &str, start: usize, head: Kind) -> Option<Vec<At>> {
    let tree = parse(line)?;
    let root = tree.root_node();
    if root.has_error() || root.k() != Kind::File {
        return None;
    }
    let mut parts = root.children();
    let first = parts.next()?;
    let caller = match (head, first.k()) {
        (Kind::Value, Kind::Value) if !single_name(first)?.text(line).starts_with('$') => {
            first.field("body")?.part(Kind::Variable)?
        }
        (Kind::Variable | Kind::TagValue, Kind::Body)
            if line.get(..first.start_byte())?.trim().is_empty() =>
        {
            first.part(head)?
        }
        _ => return None,
    };
    let span = |node: Node<'_>| {
        (
            (start + node.start_byte()) as u32,
            (start + node.end_byte()) as u32,
        )
    };
    let mut values = Vec::new();
    let mut previous = caller.end_byte();
    for part in parts {
        let arg = part.part(Kind::Variable)?;
        if part.k() != Kind::Body
            || arg.start_byte() <= previous
            || !line.get(previous..arg.start_byte())?.trim().is_empty()
            || arg.part(Kind::Identifier)?.byte_range() != arg.byte_range()
        {
            return None;
        }
        values.push(span(arg));
        previous = arg.end_byte();
    }
    if !line.get(previous..)?.trim().is_empty() {
        return None;
    }
    if head == Kind::Value {
        if values.is_empty() {
            return None;
        }
        // A module-qualified callee is not a lexical reference to its last segment.
        if caller.part(Kind::Identifier)?.byte_range() == caller.byte_range() {
            values.push(span(caller));
        }
    }
    Some(values)
}

pub(crate) struct BranchLocal {
    pub name: At,
    pub kind: SymbolKind,
    pub uses: Vec<At>,
}

/// `x = f a` followed by `when g x ... is` can leave the block ending at
/// `when`, or split the first assignment of an arm into `arg -> x` and `=`.
/// Only the latter needs a new binding. The subject and arms are file siblings.
fn split_when_local<'t>(
    text: &str,
    part: Node<'t>,
    mut rest: frigg_syntax::Children<'t>,
    budget: &Budget,
    open: &mut Vec<At>,
    locals: &mut Vec<BranchLocal>,
) -> Option<(BranchLocal, bool)> {
    let (name, when, lost) = if let Some(branch) = part.part(Kind::If) {
        let arm = branch.part(Kind::Else)?;
        let mut block = arm.part(Kind::Block)?.parts();
        let binding = block.next()?;
        let when = block.next()?;
        if binding.k() != Kind::Value
            || binding.start_position().column <= arm.start_position().column
            || when.k() != Kind::Variable
            || when.end_byte() != part.end_byte()
            || block.next().is_some()
        {
            return None;
        }
        binding_call(text, binding.start_byte(), binding.end_byte(), budget)?;
        (single_name(binding)?, when, false)
    } else {
        let (arg, name) = split_arrow(part, text)?;
        let equal = rest.next()?;
        let pos = name.start_position();
        let head = text.get(arg.start_byte() - arg.start_position().column..name.start_byte())?;
        if arg.k() != Kind::Variable
            || name.k() != Kind::Variable
            || !budget.spend(head.len())
            || !head.trim_start().starts_with(char::is_uppercase)
            || head.contains('|')
            || words(head).any(|(_, word)| word == name.text(text))
            || pos.row != arg.end_position().row + 1
            || !equal.is_error()
            || equal.text(text) != "="
            || equal.start_position().row != pos.row
            || branch_local(text, equal, budget)?.name != at(name)
        {
            return None;
        }
        let when = rest.by_ref().take_while(|_| budget.spend(1)).find(|node| {
            node.start_position().row > pos.row
                && !matches!(node.k(), Kind::LineComment | Kind::DocComment)
        })?;
        (name, when.part(Kind::Variable)?, true)
    };
    let word = name.text(text);
    let pos = when.start_position();
    let gap = text.get(name.start_byte()..when.start_byte())?;
    if !budget.spend(gap.len())
        || !simple_name(word)
        || when.text(text) != "when"
        || pos.column != name.start_position().column
        || pos.row <= name.start_position().row
        || gap
            .lines()
            .skip(1)
            .any(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
    {
        return None;
    }
    let mut uses = Vec::new();
    let mut previous = when;
    let mut rest = rest
        .take_while(|_| budget.spend(1))
        .filter(|node| !matches!(node.k(), Kind::LineComment | Kind::DocComment))
        .peekable();
    while previous.text(text) != "is" {
        let item = rest.next()?;
        let gap = text.get(previous.end_byte()..item.start_byte())?;
        if !budget.spend(gap.len() + item.byte_range().len())
            || item.k() != Kind::Body
            || item.has_error()
            || item.end_position().row != pos.row
            || gap.is_empty()
            || !gap.trim().is_empty()
            || !matches!(item.parts().next()?.k(), Kind::Variable | Kind::Const)
        {
            return None;
        }
        if item.text(text) == word {
            uses.push(at(item));
        }
        previous = item;
    }
    let first = rest.peek()?.start_position();
    if uses.is_empty() || first.column <= pos.column || first.row <= pos.row {
        return None;
    }
    // Only the first expression of an aligned, unshadowed arm. Reparse
    // through the last argument before a callback, never its parameters.
    while let Some(tag) = rest.next() {
        if tag.start_position().column > first.column {
            continue;
        }
        if tag.start_position().column < first.column
            || tag.k() != Kind::Body
            || tag.part(Kind::TagValue).is_none()
        {
            break;
        }
        let mut lines = text[tag.start_byte()..].split_inclusive('\n');
        let (Some(head), Some(line)) = (lines.next(), lines.next()) else {
            break;
        };
        if !budget.spend(head.len() + line.len() + first.column)
            || !text[tag.start_byte() - first.column..tag.start_byte()]
                .trim()
                .is_empty()
            || !head.trim_end().ends_with(" ->")
            || head.contains(['#', '|', '\\', '"', '\''])
        {
            break;
        }
        let code = line.trim_start();
        let depth = line.len() - code.len();
        let call = code.split_once(" \\").map_or(code, |(before, _)| before);
        if depth <= first.column
            || call.contains(['|', '\\'])
            || call.contains("->")
            || call.contains("<-")
            || !call.contains('=') && !words(call).any(|(_, name)| name == word)
        {
            continue;
        }
        let Some(tree) = parse(call) else { continue };
        let root = tree.root_node();
        if root.k() != Kind::File || root.has_error() || !budget.spend(root.descendants().len()) {
            continue;
        }
        let start = tag.start_byte() + head.len() + depth;
        let span = |node: Node<'_>| {
            (
                (start + node.start_byte()) as u32,
                (start + node.end_byte()) as u32,
            )
        };
        let shadow = words(head).any(|(_, name)| name == word);
        let mut items = root.children().peekable();
        if let Some(binding) = items.next_if(|node| node.k() == Kind::Value) {
            if binding.field("body")?.part(Kind::Variable).is_none() {
                continue;
            }
            // In `Tag x ->` followed by `lhs = f x`, the split arrow owns
            // both `x` and `lhs`. Require the same LHS on reparse and a bare
            // first argument before any callback.
            if !tag.has_error()
                && let Some((arg, lhs)) = rest.peek().and_then(|&node| split_arrow(node, text))
                && arg.k() == Kind::Variable
                && matches!(lhs.k(), Kind::Variable | Kind::Tuple)
                && let Some(pattern) = binding.part(Kind::DeclaredPattern)
                && at(lhs) == span(pattern)
                && text[tag.end_byte()..arg.start_byte()].trim().is_empty()
                && simple_name(arg.text(text))
                && !words(lhs.text(text)).any(|(_, name)| name == arg.text(text))
                && let Some(&site) = items.peek()
                && site.k() == Kind::Body
                && site.part(Kind::Variable).is_some()
                && site.text(call) == arg.text(text)
            {
                locals.push(BranchLocal {
                    name: at(arg),
                    kind: SymbolKind::Variable,
                    uses: vec![span(site)],
                });
            }
        }
        for item in items.take_while(|node| node.k() == Kind::Body) {
            let value = item.parts().next()?;
            if !matches!(value.k(), Kind::Tuple | Kind::Variable | Kind::TagValue) {
                break;
            }
            for arg in std::iter::once(value).chain(value.fields("expr")) {
                if arg.k() == Kind::Variable && arg.text(call) == word {
                    if shadow {
                        open.push(span(arg));
                    } else {
                        uses.push(span(arg));
                    }
                }
            }
        }
    }
    Some((
        BranchLocal {
            name: at(name),
            kind: SymbolKind::Variable,
            uses,
        },
        lost,
    ))
}

/// A legacy `else` can end inside a record initializer or tuple callback.
/// Follow aligned statements, keeping the lexical reader's original bindings.
pub(crate) fn block_results(
    text: &str,
    root: Node<'_>,
    budget: &Budget,
    locals: &mut Vec<BranchLocal>,
) -> Vec<(At, At)> {
    let mut links = Vec::new();
    let mut statements = FxHashMap::default();
    let mut starts = Vec::new();
    let mut previous: Option<Node<'_>> = None;
    if !budget.spend(2 * root.descendants().len()) {
        return links;
    }
    for node in root.descendants() {
        // A record update can swallow field values as type annotations. Recover
        // a local only across two aligned statements in the same block.
        if matches!(node.k(), Kind::Block | Kind::Value)
            && node.has_error()
            && let Some(binding) = previous
            && !binding.has_error()
            && binding.parent() == node.parent()
            && node
                .parent()
                .is_some_and(|parent| parent.k() == Kind::Block)
            && node.start_position().column == binding.start_position().column
            && node.start_position().row == binding.start_position().row + 1
            && binding.end_position().row == binding.start_position().row
            && let Some(name) = single_name(binding)
            && let Some(update) = if node.k() == Kind::Block {
                Some(node)
            } else {
                node.field("body").and_then(|body| body.part(Kind::Block))
            }
            && update.start_position().row == update.end_position().row
            && update.text(text).starts_with('{')
        {
            update_values(text, update, None, budget, |site| {
                if &text[crate::range(site)] == name.text(text) {
                    links.push((site, at(name)));
                }
            });
        }
        if node.k() == Kind::Value {
            previous = Some(node);
        }
        if node.k() == Kind::Block
            && node.has_error()
            && let Some(arm) = node.parent().filter(|p| p.k() == Kind::Else)
            && let Some(first) = node.parts().next().filter(|part| part.k() == Kind::Value)
            && first.start_position().column > arm.start_position().column
            && first.start_position().row > arm.start_position().row
            && node.parts().any(|part| {
                part.k() == Kind::Value
                    && part.start_position().column == first.start_position().column
                    && part.part(Kind::DeclaredPattern).is_some_and(|left| {
                        !left.has_error()
                            && (left.part(Kind::RecordPattern).is_some()
                                || part.has_error() && left.part(Kind::TuplePattern).is_some())
                    })
            })
        {
            starts.push(first);
        }
        // A malformed tuple can still end in a valid indented record binding.
        if node.k() == Kind::DeclaredPattern
            && node.has_error()
            && budget.spend(node.byte_range().len())
            && legacy_swallowed_lambda(node, text)
            && let Some(record) = node
                .part(Kind::TuplePattern)
                .and_then(|tuple| tuple.parts().last())
            && record.k() == Kind::RecordPattern
            && !record.has_error()
            && record.end_byte() == node.end_byte()
            && record.start_position().column > 0
            && text[record.start_byte() - record.start_position().column..record.start_byte()]
                .trim()
                .is_empty()
        {
            locals.extend(
                declared_names(record, budget)
                    .into_iter()
                    .map(|name| BranchLocal {
                        name: at(name),
                        kind: SymbolKind::Variable,
                        uses: Vec::new(),
                    }),
            );
        }
        if matches!(node.k(), Kind::Value | Kind::Match | Kind::If)
            || node.k() == Kind::Body
                && node.parent() == Some(root)
                && !node.has_error()
                && node.part(Kind::Variable).is_some()
        {
            statements.insert(node.start_byte(), node);
        }
    }
    for first in starts {
        let indent = first.start_position().column;
        let mut offset = first.start_byte() - indent;
        let mut bindings = FxHashMap::default();
        let mut callback = None;
        for line in text[offset..].split_inclusive('\n') {
            if !budget.spend(1 + line.len()) {
                return links;
            }
            let start = offset + indent;
            offset += line.len();
            let code = line.trim_start_matches(' ');
            let depth = line.len() - code.len();
            if code.trim().is_empty() || code.starts_with('#') {
                continue;
            }
            if depth < indent {
                break;
            }
            if let Some(tuple) = callback {
                // Only the first aligned expression can return a tuple binding.
                if depth == indent {
                    if let Some(value) = statements.get(&start).and_then(|n| n.part(Kind::Variable))
                        && value.text(text) == code.trim_end()
                        && let Some((names, indices)) = pattern_bindings(text, tuple)
                        && let Some(&index) = indices.get(value.text(text))
                    {
                        links.push((at(value), names[index].name));
                    }
                    break;
                }
                // A split callback can lift entire guards out of the block.
                // Any other mention might rebind the name, even in a lost arm.
                let guard = statements
                    .get(&(offset - code.len()))
                    .and_then(|n| n.field("guard"))
                    .filter(|g| {
                        !g.has_error() && g.k() == Kind::BinaryOperators && g.end_byte() <= offset
                    });
                let mut operands = guard.into_iter().flat_map(|g| g.parts());
                for (pos, word) in words(line) {
                    let Some(&name) = bindings.get(word) else {
                        continue;
                    };
                    let site = offset - line.len() + pos;
                    if let Some(value) = operands.find(|v| v.start_byte() >= site)
                        && value.start_byte() == site
                        && value.k() == Kind::Variable
                        && value.text(text) == word
                    {
                        links.push((at(value), name));
                    } else {
                        bindings.remove(word);
                    }
                }
                continue;
            }
            if depth > indent {
                continue;
            }
            let Some(&node) = statements.get(&start) else {
                break;
            };
            let mut mention = |site: At| {
                let word = &text[crate::range(site)];
                if let Some(&name) = bindings.get(word) {
                    links.push((site, name));
                }
            };
            if node.k() == Kind::Match {
                if !code.starts_with("when ") || !code.trim_end().ends_with(" is") {
                    break;
                }
                if let Some(subject) = node.part(Kind::Variable)
                    && subject.end_byte() <= offset
                    && text[start..subject.start_byte()].trim_end() == "when"
                    && text[subject.end_byte()..offset].trim() == "is"
                    && subject
                        .part(Kind::Identifier)
                        .is_some_and(|name| name.byte_range() == subject.byte_range())
                {
                    mention(at(subject));
                }
                let mut row = node.start_position().row;
                let mut column = None;
                for branch in node.fields("branch") {
                    if !budget.spend(1) {
                        return links;
                    }
                    let Some(body) = branch.field("expr") else {
                        break;
                    };
                    let pos = branch.start_position();
                    let head = &text[branch.start_byte() - pos.column..body.start_byte()];
                    let depth = head.len() - head.trim_start().len();
                    if pos.row != row + 1
                        || pos.row != body.end_position().row
                        || !budget.spend(head.len() + body.byte_range().len())
                        || depth <= indent
                        || column
                            .replace(depth)
                            .is_some_and(|previous| previous != depth)
                    {
                        break;
                    }
                    row = pos.row;
                    if let Some((pattern, tag)) = head.split_once("->")
                        && !pattern.contains(['#', '\\', '"', '\''])
                        && tag.trim().chars().all(char::is_alphanumeric)
                    {
                        // The parser can leave a tag outside its tuple pattern. Only
                        // bind a complete payload, but let the whole head shadow names.
                        let mut tuple = branch.field("pattern").and_then(|tuple| {
                            if tuple.k() != Kind::TuplePattern || tuple.has_error() {
                                return None;
                            }
                            let prefix = pattern.trim_end().strip_suffix(tuple.text(text))?.trim();
                            if !prefix.is_empty()
                                && !(prefix.starts_with(char::is_uppercase)
                                    && prefix.chars().all(char::is_alphanumeric))
                            {
                                return None;
                            }
                            pattern_bindings(text, tuple)
                        });
                        let shadowed: FxHashSet<_> = words(pattern).map(|(_, name)| name).collect();
                        record_values(body, text, 0, budget, |site| {
                            let name = &text[crate::range(site)];
                            if let Some((arm, names)) = &mut tuple
                                && let Some(&index) = names.get(name)
                            {
                                arm[index].uses.push(site);
                            } else if !shadowed.contains(name) {
                                mention(site);
                            }
                        });
                        if let Some((arm, _)) = tuple {
                            locals.extend(arm);
                        }
                    }
                }
                break;
            }
            let Some(left) = node.part(Kind::DeclaredPattern) else {
                break;
            };
            if left.has_error()
                || left.start_byte() != start
                || left.end_byte() > offset
                || !node
                    .parent()
                    .is_some_and(|parent| parent.k() == Kind::Block)
            {
                break;
            }
            let Some(rhs) = text[left.end_byte()..offset].trim_start().strip_prefix('=') else {
                break;
            };
            if node.has_error()
                && let Some(tuple) = left.part(Kind::TuplePattern)
                && rhs.trim_end().ends_with("->")
                && rhs.contains('\\')
                && !rhs.contains(['#', '"', '\''])
            {
                for (_, word) in words(line) {
                    bindings.remove(word);
                }
                callback = Some(tuple);
                continue;
            }
            if left.part(Kind::RecordPattern).is_none() && left.part(Kind::NamePattern).is_none() {
                break;
            }
            if rhs.trim().is_empty() {
                if left.part(Kind::RecordPattern).is_some() {
                    locals.extend(record_helper(text, node, budget));
                }
                // A legacy match can lose the arguments of its subject to an error.
                // Only the header runs before the arms introduce new bindings.
                if let Some(nested) = node.field("body").and_then(|body| body.part(Kind::Match))
                    && nested.has_error()
                    && nested.start_position().column > indent
                    && nested.start_position().row == node.start_position().row + 1
                    && let Some(header) = nested.text(text).lines().next()
                    && budget.spend(header.len())
                    && let Some(subject) = header
                        .trim_end()
                        .strip_prefix("when ")
                        .and_then(|s| s.strip_suffix(" is"))
                    && let Some(args) =
                        flat_arguments(subject, nested.start_byte() + "when ".len(), Kind::Variable)
                {
                    for site in args {
                        mention(site);
                    }
                }
            } else if words(rhs).any(|(_, word)| bindings.contains_key(word))
                && let Some(tree) = parse(rhs)
            {
                // A split call may put the callee in an error or the argument
                // outside the declaration. Reparse the complete RHS alone.
                record_values(tree.root_node(), rhs, offset - rhs.len(), budget, mention);
            }
            for name in declared_names(left, budget) {
                let word = name.text(text);
                if word.starts_with(char::is_lowercase) {
                    bindings.insert(word, at(name));
                }
            }
        }
    }
    links
}

/// Only expressions without inner scopes. In `(Tag x)` the grammar sometimes
/// invents a missing dot; an actual `Tag.x` is never a lexical use of `x`.
fn record_values(
    node: Node<'_>,
    text: &str,
    base: usize,
    budget: &Budget,
    mut mention: impl FnMut(At),
) {
    if !budget.spend(2 * node.descendants().len())
        || node.text(text).contains(['\\', '#', '"', '\'', '=', '|'])
        || node.text(text).contains("->")
        || node.text(text).contains("<-")
        || node.descendants().any(|part| {
            matches!(
                part.k(),
                Kind::Lambda | Kind::Match | Kind::For | Kind::Value | Kind::Var
            )
        })
    {
        return;
    }
    // A broken sibling field does not invalidate a clean field expression.
    // Do not make this assumption about arbitrary fragments of an error.
    let mut clean_end = if node.has_error() { 0 } else { node.end_byte() };
    for part in node.descendants() {
        if part.k() == Kind::RecordField && !part.has_error() {
            clean_end = clean_end.max(part.end_byte());
        }
        let name = if part.end_byte() <= clean_end
            && !part.has_error()
            && (part.k() == Kind::Variable
                || part.k() == Kind::RecordField && part.parts().count() == 1)
        {
            part
        } else if part.k() == Kind::Parenthesized
            && part.has_error()
            && let Some(value) = part
                .part(Kind::Body)
                .and_then(|body| body.part(Kind::Variable))
            && let Some(tag) = value
                .part(Kind::Module)
                .or_else(|| part.part(Kind::Error)?.part(Kind::Module))
            && let Some(arg) = value.part(Kind::Identifier)
            && text[part.start_byte()..tag.start_byte()].trim() == "("
            && tag.end_byte() < arg.start_byte()
            && text[tag.end_byte()..arg.start_byte()].trim().is_empty()
            && text[arg.end_byte()..part.end_byte()].trim() == ")"
        {
            arg
        } else if part.k() == Kind::Annotation
            && !part.has_error()
            && let Some(error) = part.parent().filter(Node::is_error)
            && text[error.start_byte()..part.start_byte()].trim() == "&"
            && let Some(value) = part.part(Kind::TypeVariable)
            && value.end_byte() == error.end_byte()
            && let Some(block) = error.parent().filter(|parent| parent.k() == Kind::Block)
            && let Some(receiver) = block.part(Kind::Variable)
            && receiver.end_byte() <= error.start_byte()
            && text[receiver.end_byte()..error.start_byte()]
                .trim()
                .is_empty()
            && text[error.end_byte()..block.end_byte()].trim() == "}"
        {
            // `{ base & field: x }` recovers as a block and an annotation.
            value
        } else {
            continue;
        };
        mention((
            (base + name.start_byte()) as u32,
            (base + name.end_byte()) as u32,
        ));
    }
}

/// `helper = Module.make a b` followed immediately by `helper input` can
/// survive only as an error inside the enclosing record assignment.
fn record_helper(text: &str, binding: Node<'_>, budget: &Budget) -> Option<BranchLocal> {
    let error = binding.part(Kind::Error)?;
    let name = error.part(Kind::Variable)?;
    let pos = name.start_position();
    if name.start_byte() != error.start_byte()
        || pos.row != binding.start_position().row + 1
        || pos.column <= binding.start_position().column
        || !text[name.start_byte() - pos.column..name.start_byte()]
            .trim()
            .is_empty()
        || !name.text(text).starts_with(char::is_lowercase)
        || name.part(Kind::Identifier)?.byte_range() != name.byte_range()
        || !error.children().any(|token| token.text(text) == "=")
    {
        return None;
    }
    binding_call(text, name.start_byte(), binding.end_byte(), budget)?;
    let (_, rest) = text[binding.end_byte()..].split_once('\n')?;
    let start = text.len() - rest.len();
    let line = rest.lines().next()?;
    if !budget.spend(1 + line.len()) || line.len() - line.trim_start().len() != pos.column {
        return None;
    }
    let call = line.trim_start();
    if !call.strip_prefix(name.text(text))?.starts_with([' ', '\t'])
        || flat_arguments(call, start + pos.column, Kind::Variable)?.is_empty()
    {
        return None;
    }
    let site = (start + pos.column) as u32;
    Some(BranchLocal {
        name: at(name),
        kind: SymbolKind::Variable,
        uses: vec![(site, site + name.byte_range().len() as u32)],
    })
}

/// Detects a damaged `decl_left` that wraps a function signature and its
/// matching lambda. Its apparent tuple pattern must not declare file values.
pub fn legacy_swallowed_lambda(left: Node<'_>, text: &str) -> bool {
    if !left.has_error()
        || left.start_position().row == left.end_position().row
        || left.part(Kind::TuplePattern).is_none()
    {
        return false;
    }
    let start = left.start_byte() - left.start_position().column;
    let mut lines = text[start..left.end_byte()].lines();
    let Some((name, ty)) = lines.next().and_then(|line| line.split_once(':')) else {
        return false;
    };
    let name = name.trim_end();
    simple_name(name)
        && ty.contains("->")
        && lines
            .next()
            .and_then(|line| line.strip_prefix(name))
            .is_some_and(legacy_lambda)
}

fn capital_name(s: &str) -> bool {
    s.starts_with(char::is_uppercase) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// The inner argument in a piped application or `f = \x -> M.run \input, @Format {} ->`.
fn callback_parameter(head: &str) -> Option<(usize, &str)> {
    if let Some(stage) = head.trim_start().strip_prefix("|>") {
        let (callee, callback) = stage.split_once('\\')?;
        let (module, method) = callee.trim().split_once('.')?;
        let (param, body) = callback.split_once("->")?;
        let param = param.trim_end();
        // Only a single expression of names and groups. Another lambda or
        // pattern could shadow the argument before the end of the line.
        return (capital_name(module)
            && legacy_operand(method)
            && legacy_operand(param)
            && body.trim_end().ends_with(')')
            && body.trim_end().bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b' ' | b'\t' | b'.' | b'_' | b'(' | b')')
            }))
        .then_some((head.len() - callback.len(), param));
    }
    let (name, rhs) = head.split_once('=')?;
    let (args, call) = rhs.trim_start().strip_prefix('\\')?.split_once("->")?;
    let (callee, callback) = call.split_once('\\')?;
    let (module, method) = callee.trim().split_once('.')?;
    let (param, tag) = callback.trim_end().strip_suffix("->")?.split_once(", @")?;
    let tag = tag.trim().strip_suffix("{}")?.trim_end();
    (simple_name(name.trim_end())
        && args
            .split(',')
            .all(|arg| simple_name(arg.trim()) && arg.trim() != param)
        && capital_name(module)
        && simple_name(method)
        && simple_name(param)
        && capital_name(tag))
    .then_some((head.len() - callback.len(), param))
}

/// A callback can survive only as separate file expressions. Follow a bare
/// argument at the callback's indentation, never a nested helper's scope.
fn callback_locals(text: &str, root: Node<'_>, budget: &Budget, locals: &mut Vec<BranchLocal>) {
    if !root.has_error()
        || !(text.contains(", @") || text.contains("|>") && text.contains('\\'))
        || !budget.spend(root.descendants().len() + text.len())
    {
        return;
    }
    let mut tokens = root
        .descendants()
        .filter(|n| {
            (n.is_error() && n.text(text) == "\\")
                || matches!(n.k(), Kind::Variable | Kind::NamePattern) && !n.has_error()
        })
        .peekable();
    let mut lines = text.split_inclusive('\n').peekable();
    let mut offset = 0;
    while let Some(line) = lines.next() {
        offset += line.len();
        let Some((col, param)) = callback_parameter(line) else {
            continue;
        };
        let start = offset - line.len() + col;
        while tokens.next_if(|v| v.start_byte() < start - 1).is_some() {}
        if tokens
            .next_if(|v| v.end_byte() == start && v.is_error())
            .is_none()
        {
            continue;
        }
        let mut local = BranchLocal {
            name: (start as u32, (start + param.len()) as u32),
            kind: SymbolKind::Parameter,
            uses: Vec::new(),
        };
        if line.trim_start().starts_with("|>") {
            while let Some(node) = tokens.next_if(|n| n.start_byte() < offset) {
                if node.k() == Kind::Variable
                    && node.start_byte() > start
                    && node.text(text) == param
                    && !text[..node.start_byte()].ends_with('.')
                {
                    local.uses.push(at(node));
                }
            }
            if !local.uses.is_empty() {
                locals.push(local);
            }
            continue;
        }
        let mut indent = None;
        while let Some(line) = lines.next_if(|line| line.starts_with(' ') || line.trim().is_empty())
        {
            let begin = offset;
            offset += line.len();
            let code = line.trim();
            if code.is_empty() || code.starts_with('#') {
                continue;
            }
            let depth = line.len() - line.trim_start().len();
            let level = *indent.get_or_insert(depth);
            if depth < level {
                break;
            }
            if depth > level {
                continue;
            }
            let Some((pos, _)) = words(line).find(|(_, word)| *word == param) else {
                continue;
            };
            let site = begin + pos;
            let before = line[..pos].trim();
            let debug = before == "dbg" && line[pos..].trim_end() == param;
            if !(debug
                || before.split_once('=').is_some_and(|(lhs, callee)| {
                    let callee = callee.trim();
                    lhs.trim().starts_with('{')
                        && lhs.trim().ends_with('}')
                        && (simple_name(callee)
                            || callee.split_once('.').is_some_and(|(module, method)| {
                                capital_name(module) && simple_name(method)
                            }))
                }))
            {
                break;
            }
            while tokens.next_if(|v| v.start_byte() < site).is_some() {}
            let Some(value) = tokens.next_if(|v| {
                v.start_byte() == site
                    && v.text(text) == param
                    && (debug || v.k() == Kind::Variable)
            }) else {
                break;
            };
            local.uses.push(at(value));
        }
        locals.push(local);
    }
}

/// In a split initializer, lambda or `expect` the parser can lift a declaration
/// to file scope, or keep only its `=` in an error. Visit these shapes in source
/// order, never the blocks the reader can scope normally.
fn branch_locals(
    text: &str,
    root: Node<'_>,
    budget: &Budget,
    open: &mut Vec<At>,
    escaped: &mut Vec<(At, At)>,
) -> Vec<BranchLocal> {
    let mut locals = Vec::new();
    callback_locals(text, root, budget, &mut locals);
    let mut split = false;
    let mut parts = root.children();
    while let Some(part) = parts.next() {
        if !budget.spend(1) {
            break;
        }
        if !part.is_named() || matches!(part.k(), Kind::LineComment | Kind::DocComment) {
            continue;
        }
        if part.start_position().column == 0 {
            if part.k() == Kind::Expect
                && let Some(bindings) = expect_locals(text, part, parts.clone(), budget, open)
            {
                locals.extend(bindings);
            }
            if part.k() == Kind::Value
                && root.k() == Kind::File
                && !part.has_error()
                && part.start_position().row != part.end_position().row
                && let Some(bindings) = record_locals(text, part, parts.clone(), budget, open)
            {
                locals.extend(bindings);
            }
            let head = text[part.start_byte()..].lines().next().unwrap_or_default();
            split = part.k() == Kind::Value
                && part.has_error()
                && budget.spend(head.len())
                && head.split_once('=').is_some_and(|(_, rhs)| {
                    rhs.trim_start().starts_with('\\')
                        && rhs.trim_end().ends_with("->")
                        && !rhs.contains('#')
                });
            if split && let Some(bindings) = tuple_captures(text, part, parts.clone(), budget) {
                locals.extend(bindings);
            }
            continue;
        }
        if part.text(text).starts_with('{')
            && let Some(arm) = record_arm(text, part, budget)
        {
            locals.extend(arm);
            continue;
        }
        if !split {
            continue;
        }
        if part.k() == Kind::Value
            && single_name(part).is_some()
            && let Some(equal) = part.children().find(|token| token.text(text) == "=")
        {
            locals.extend(branch_local(text, equal, budget));
        } else if part.k() == Kind::Body && part.text(text) == "is" {
            if let Some(bindings) = tagged_arms(text, part, parts.clone(), budget) {
                locals.extend(bindings);
            }
        } else if part.k() == Kind::Body
            && let Some((local, lost)) =
                split_when_local(text, part, parts.clone(), budget, open, &mut locals)
        {
            if lost {
                locals.push(local);
            } else {
                escaped.extend(local.uses.into_iter().map(|site| (site, local.name)));
            }
        } else if let Some(bindings) = branch_tuple(text, part, parts.clone(), budget) {
            locals.extend(bindings);
        } else if let Some(matched) = part.part(Kind::Match)
            && matched.has_error()
            && matched
                .part(Kind::MatchWord)
                .is_some_and(|word| word.text(text) == "when")
        {
            for error in matched.parts().filter(|node| node.is_error()) {
                for token in error.descendants() {
                    if !budget.spend(1) {
                        return locals;
                    }
                    if token.k() == Kind::Token && token.text(text) == "=" {
                        locals.extend(branch_local(text, token, budget));
                    }
                }
            }
        }
    }
    locals
}

/// `result =` can take the first local name as its entire body, leaving
/// `=`, the RHS, subsequent bindings and the result record as file siblings.
fn record_locals(
    text: &str,
    outer: Node<'_>,
    mut rest: frigg_syntax::Children<'_>,
    budget: &Budget,
    open: &mut Vec<At>,
) -> Option<Vec<BranchLocal>> {
    let mut name = outer.field("body")?.part(Kind::Variable)?;
    let pos = name.start_position();
    let equal = rest.next()?;
    let rhs = rest.next()?;
    if pos.column == 0
        || text
            .get(single_name(outer)?.end_byte()..name.start_byte())?
            .trim()
            != "="
        || !equal.is_error()
        || equal.text(text) != "="
        || equal.start_position().row != pos.row
        || rhs.k() != Kind::Body
        || rhs.has_error()
        || rhs.part(Kind::Lambda).is_some()
        || rhs.end_position().row != pos.row
    {
        return None;
    }
    let mut locals = Vec::new();
    let mut names = FxHashMap::default();
    let mut ambiguous = Vec::new();
    for part in rest {
        if matches!(part.k(), Kind::LineComment | Kind::DocComment) {
            continue;
        }
        let here = part.start_position();
        if here.column != pos.column
            || here.row <= name.start_position().row
            || !budget.spend(1 + part.byte_range().len() + part.descendants().len())
            || !simple_name(name.text(text))
        {
            return None;
        }
        // Only the previous bindings are visible in this initializer. Keep
        // duplicate declarations local but leave ambiguous reads open.
        names
            .entry(name.text(text))
            .and_modify(|i| *i = None)
            .or_insert(Some(locals.len()));
        locals.push(BranchLocal {
            name: at(name),
            kind: SymbolKind::Variable,
            uses: Vec::new(),
        });
        let mut mention = |site: At| match names.get(&text[crate::range(site)]) {
            Some(Some(index)) => locals[*index].uses.push(site),
            Some(None) => ambiguous.push(site),
            None => (),
        };
        if part.k() == Kind::Value
            && !part.has_error()
            && !is_lambda(part)
            && part.end_position().row == here.row
        {
            name = single_name(part)?;
            record_values(part.field("body")?, text, 0, budget, mention);
            continue;
        }
        let record = part.part(Kind::Record)?;
        if part.k() != Kind::Body
            || record.byte_range() != part.byte_range()
            || record.field("builder").is_some()
            || record.children().last()?.text(text) != "}"
            || record.text(text).lines().skip(1).any(|line| {
                !line.trim().is_empty() && line.len() - line.trim_start().len() < pos.column
            })
            || text[record.end_byte()..]
                .trim_start_matches([' ', '\t'])
                .starts_with('=')
        {
            return None;
        }
        let mut fields = record.children().peekable();
        while let Some(field) = fields.next() {
            if field.k() != Kind::RecordField || field.has_error() {
                continue;
            }
            record_values(field, text, 0, budget, &mut mention);
            // `label: Module.make x` leaves `x` in an error *beside* the
            // field. Check the whole call up to the next field delimiter.
            if let Some(error) = fields.next_if(Node::is_error)
                && let Some(body) = field.part(Kind::Body)
                && body.start_position().row == error.end_position().row
                && fields
                    .peek()
                    .is_some_and(|next| matches!(next.text(text), "," | "}"))
                && let Some(call) = text.get(body.start_byte()..error.end_byte())
                && let Some(args) = flat_arguments(call, body.start_byte(), Kind::Variable)
            {
                args.into_iter().for_each(&mut mention);
            }
        }
        open.extend(ambiguous);
        return Some(locals);
    }
    None
}

/// `expect` takes the first pattern as its result and leaves `=` and the
/// remaining statements at file scope. Only the next aligned statement sees
/// a binding: trailing arguments and pipeline stages still belong to its RHS.
fn expect_locals(
    text: &str,
    expect: Node<'_>,
    mut rest: frigg_syntax::Children<'_>,
    budget: &Budget,
    open: &mut Vec<At>,
) -> Option<Vec<BranchLocal>> {
    let first = expect.field("body")?;
    let pos = first.start_position();
    let equal = rest.next()?;
    let rhs = rest.clone().next()?;
    if pos.column == 0
        || pos.row == expect.start_position().row
        || !equal.is_error()
        || equal.text(text) != "="
        || equal.start_position().row != pos.row
        || rhs.k() != Kind::Body
        || rhs.start_position().column <= pos.column
    {
        return None;
    }
    // Check the detached head as a declaration, not an expression containing
    // some names. This also distinguishes discards from named tuple elements.
    let head = text.get(first.start_byte()..rhs.end_byte())?;
    if !budget.spend(head.len()) {
        return None;
    }
    let tree = parse(head)?;
    let left = tree
        .root_node()
        .part(Kind::Value)?
        .part(Kind::DeclaredPattern)?;
    if left.has_error() || left.byte_range() != (0..first.byte_range().len()) {
        return None;
    }
    let mut locals: Vec<BranchLocal> = Vec::new();
    let mut names = FxHashMap::default();
    let mut nested: FxHashMap<&str, Option<usize>> = FxHashMap::default();
    let mut result = None;
    let mut visible = 0;
    let mut end = first.start_byte();
    let mut row = None;
    for part in std::iter::once(first).chain(rest) {
        let here = part.start_position();
        let span = text.get(end..part.end_byte())?;
        if !budget.spend(1 + span.len() + part.descendants().len())
            || span.lines().skip(1).any(|line| {
                let code = line.trim_start();
                !code.is_empty() && !code.starts_with('#') && line.len() - code.len() < pos.column
            })
        {
            break;
        }
        end = part.end_byte();
        if matches!(part.k(), Kind::LineComment | Kind::DocComment) {
            continue;
        }
        if here.column == pos.column {
            visible = locals.len();
            row = Some(here.row);
        }
        // A tuple inside a split lambda may feed its immediate record result.
        // Never make those names visible in the surrounding test or pipeline.
        if result == Some((here.row, here.column))
            && let Some(record) = part
                .descendants()
                .find(|node| node.start_byte() == part.start_byte() && node.k() == Kind::Record)
            && record.end_position().row == here.row
        {
            let mut mention = |site: At| {
                if let Some(&Some(index)) = nested.get(&text[crate::range(site)]) {
                    locals[index].uses.push(site);
                }
            };
            record_values(record, text, 0, budget, &mut mention);
            // A final space-separated application may leave its arguments in an error.
            if let Some(error) = record.parts().last().filter(Node::is_error)
                && let Some(field) = record.parts().filter(|n| n.k() == Kind::RecordField).last()
                && let Some(body) = field.part(Kind::Body)
                && let Some(call) = text.get(body.start_byte()..error.end_byte())
                && let Some(args) = flat_arguments(call, body.start_byte(), Kind::Variable)
            {
                args.into_iter().for_each(mention);
            }
            continue;
        }
        let pattern = if part == first {
            Some((left, first.start_byte()))
        } else {
            part.part(Kind::DeclaredPattern)
                .filter(|_| part.k() == Kind::Value)
                .map(|p| (p, 0))
        };
        if let Some((left, base)) = pattern {
            nested.clear();
            result = (here.column > pos.column && left.part(Kind::TuplePattern).is_some())
                .then_some((here.row + 1, here.column));
            // Even a nested or duplicate binding must not become a module value.
            for name in declared_names(left, budget) {
                let name = (
                    (base + name.start_byte()) as u32,
                    (base + name.end_byte()) as u32,
                );
                let word = &text[crate::range(name)];
                if word.starts_with('$') {
                    continue;
                }
                if !left.has_error() {
                    let scope = if here.column == pos.column {
                        &mut names
                    } else {
                        &mut nested
                    };
                    scope
                        .entry(word)
                        .and_modify(|i| *i = None)
                        .or_insert(Some(locals.len()));
                }
                locals.push(BranchLocal {
                    name,
                    kind: SymbolKind::Variable,
                    uses: Vec::new(),
                });
            }
        }
        if part == first {
            continue;
        }
        // A deeper statement or a split arrow may shadow the binding. Don't
        // let a bare variable there fall through to a namesake in the module.
        if !matches!(part.k(), Kind::Body | Kind::Value) {
            row = None;
            continue;
        }
        let mut skip = 0;
        for site in part.descendants() {
            if site.start_byte() < skip {
                continue;
            }
            let aligned = row == Some(site.start_position().row);
            let mut mention = |at: At| match names.get(&text[crate::range(at)]) {
                Some(Some(index)) if *index >= visible => (),
                Some(Some(index)) if aligned => locals[*index].uses.push(at),
                Some(_) => open.push(at),
                None => (),
            };
            match site.k() {
                Kind::Lambda | Kind::Block | Kind::Match | Kind::For | Kind::DeclaredPattern => {
                    skip = site.end_byte();
                }
                Kind::Parenthesized if site.has_error() => {
                    skip = site.end_byte();
                    if let Some(arg) = expect_argument(text, site, budget, mention) {
                        locals.push(arg);
                    }
                }
                Kind::Error => {
                    skip = site.end_byte();
                    row = None;
                }
                Kind::Operator if matches!(site.text(text), "->" | "<-") => row = None,
                Kind::Variable if !site.has_error() => mention(at(site)),
                _ => {}
            }
        }
    }
    Some(locals)
}

/// A broken `(f x y)` can lose `x` entirely. In `(\x -> ...)`, validate the
/// parameter and reparse just the body; the parameter shadows any test local.
fn expect_argument(
    text: &str,
    node: Node<'_>,
    budget: &Budget,
    mut mention: impl FnMut(At),
) -> Option<BranchLocal> {
    let inner = node.text(text).strip_prefix('(')?.strip_suffix(')')?;
    if inner.contains('\n') || !budget.spend(inner.len()) {
        return None;
    }
    let Some(lambda) = inner.strip_prefix('\\') else {
        for arg in flat_arguments(inner, node.start_byte() + 1, Kind::Variable)? {
            mention(arg);
        }
        return None;
    };
    let (arg, body) = lambda.split_once("->")?;
    let arg = arg.trim_end();
    if !arg.starts_with(char::is_lowercase)
        || !arg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || body.contains("->")
        || body.contains("<-")
    {
        return None;
    }
    let tree = parse(body)?;
    let root = tree.root_node();
    if root.has_error()
        || root.children().any(|part| part.k() != Kind::Body)
        || root.descendants().any(|part| {
            matches!(
                part.k(),
                Kind::Lambda | Kind::Block | Kind::Match | Kind::For
            )
        })
    {
        return None;
    }
    let start = (node.start_byte() + 2) as u32;
    let base = node.end_byte() - 1 - body.len();
    let mut uses = Vec::new();
    for value in root.descendants().filter(|part| part.k() == Kind::Variable) {
        let site = (
            (base + value.start_byte()) as u32,
            (base + value.end_byte()) as u32,
        );
        if value.text(body) == arg {
            uses.push(site);
        } else {
            mention(site);
        }
    }
    Some(BranchLocal {
        name: (start, start + arg.len() as u32),
        kind: SymbolKind::Parameter,
        uses,
    })
}

fn pattern_bindings<'s>(
    text: &'s str,
    pattern: Node<'_>,
) -> Option<(Vec<BranchLocal>, FxHashMap<&'s str, usize>)> {
    let mut locals = Vec::new();
    let mut names = FxHashMap::default();
    for item in pattern.parts().filter(|item| item.k() != Kind::Wildcard) {
        let name = match pattern.k() {
            Kind::Record => item.part(Kind::FieldName)?,
            _ => item.part(Kind::Identifier)?,
        };
        if name.byte_range() != item.byte_range()
            || !name.text(text).starts_with(char::is_lowercase)
            || names.insert(name.text(text), locals.len()).is_some()
        {
            return None;
        }
        locals.push(BranchLocal {
            name: at(name),
            kind: SymbolKind::Variable,
            uses: Vec::new(),
        });
    }
    Some((locals, names))
}

/// A split `when` can leave `{ a, b } -> { ... }` as an infix expression
/// beside the tag, without even an expression wrapper in a collapsed file.
fn record_arm(text: &str, part: Node<'_>, budget: &Budget) -> Option<Vec<BranchLocal>> {
    let expr = match part.k() {
        Kind::Body => part.part(Kind::BinaryOperators)?,
        Kind::BinaryOperators => part,
        _ => return None,
    };
    let mut parts = expr.parts();
    let (pattern, arrow, result) = (parts.next()?, parts.next()?, parts.next()?);
    let head = pattern.start_position();
    let pos = result.start_position();
    if pattern.k() != Kind::Record
        || pattern.has_error()
        || arrow.k() != Kind::Operator
        || arrow.start_position().row != head.row
        || result.k() != Kind::Record
        || pos.row != head.row + 1
        || result.end_position().row != pos.row
        || parts.next().is_some()
        || !budget.spend(head.column + expr.byte_range().len())
        || text[pattern.end_byte()..result.start_byte()].trim() != "->"
        || !result.text(text).ends_with('}')
        || text[result.end_byte()..]
            .trim_start()
            .starts_with(['=', '<'])
    {
        return None;
    }
    let start = pattern.start_byte() - head.column;
    let prefix = &text[start..pattern.start_byte()];
    let indent = prefix.len() - prefix.trim_start().len();
    if pos.column <= indent || !capital_name(prefix.trim()) || !prefix.ends_with([' ', '\t']) {
        return None;
    }
    // Only the arm immediately under the header; never scan back over siblings.
    legacy_when_subject(text[..start].lines().next_back()?, indent)?;
    let (mut locals, names) = pattern_bindings(text, pattern)?;
    let mut mention = |site| {
        if let Some(&index) = names.get(&text[crate::range(site)]) {
            locals[index].uses.push(site);
        }
    };
    for field in result.parts().filter(|f| f.k() == Kind::RecordField) {
        if !field.has_error() {
            record_values(field, text, 0, budget, &mut mention);
        } else if let Some((_, value)) = field.text(text).split_once(':')
            && let Some((call, _)) = value.split_once("|>")
            && let Some(args) = flat_arguments(call, field.end_byte() - value.len(), Kind::Variable)
        {
            // Only the initial call, never a callback in a later stage.
            args.into_iter().for_each(&mut mention);
        }
    }
    Some(locals)
}

/// A split `when f x is` leaves the tag and its payload as file expressions.
/// Require the header and aligned arms; an application alone isn't a pattern.
fn tagged_arms(
    text: &str,
    is: Node<'_>,
    rest: frigg_syntax::Children<'_>,
    budget: &Budget,
) -> Option<Vec<BranchLocal>> {
    let mut parts = rest.peekable();
    let first = parts.peek()?.start_position();
    let line = &text[is.start_byte() - is.start_position().column..is.end_byte()];
    if !budget.spend(line.len())
        || first.row != is.start_position().row + 1
        || first.column <= line.len() - line.trim_start().len()
    {
        return None;
    }
    let subject = line
        .trim_start()
        .strip_prefix("when ")?
        .strip_suffix(" is")?;
    flat_arguments(subject, 0, Kind::Variable)?;

    let mut locals = Vec::new();
    while let Some(tag) = parts.next_if(|node| node.start_position().column == first.column) {
        if tag.k() != Kind::Body || tag.part(Kind::TagValue).is_none() || tag.has_error() {
            break;
        }
        let Some(payload) = parts.next() else { break };
        let tuple = match payload.k() {
            Kind::Body => payload
                .part(Kind::Tuple)
                .or_else(|| payload.part(Kind::BinaryOperators)?.part(Kind::Tuple)),
            Kind::Error => payload
                .part(Kind::DeclaredPattern)
                .and_then(|p| p.part(Kind::TuplePattern)),
            _ => None,
        };
        // `Tag (a, b) -> local` followed by a stray `=` needs the update
        // owner too. Keep the ordinary tuple fallback if the body is unclear.
        if tuple.is_none()
            || parts
                .peek()
                .is_some_and(|part| part.is_error() && part.text(text) == "=")
        {
            let mut rest = parts.clone();
            if let Some(arm) = update_arm(text, tag, payload, &mut rest, budget) {
                locals.extend(arm);
                parts = rest;
                continue;
            }
        }
        let Some(tuple) = tuple else { break };
        let gap = &text[tag.end_byte()..tuple.start_byte()];
        let Some((tail, body)) = text[tuple.end_byte()..].split_once('\n') else {
            break;
        };
        if tuple.has_error()
            || tuple.end_position().row != tag.start_position().row
            || !budget.spend(gap.len() + tuple.byte_range().len() + tail.len())
            || gap.is_empty()
            || !gap.trim().is_empty()
        {
            break;
        }
        let Some(head) = tail.trim_end().strip_suffix("->") else {
            break;
        };
        let Some((mut arm, names)) = pattern_bindings(text, tuple) else {
            break;
        };
        let mut mention = |start: usize, word: &str| {
            if let Some(&index) = names.get(word) {
                arm[index]
                    .uses
                    .push((start as u32, (start + word.len()) as u32));
            }
        };

        // Start at a guarded arm. Reparse its predicate alone so the arrow
        // isn't mistaken for an operator and a nested scope can't bind a use.
        if !head.trim().is_empty() || tag.start_position().row == first.row {
            let Some(test) = head.trim_start().strip_prefix("if ") else {
                break;
            };
            let Some(tree) = parse(test) else {
                break;
            };
            let root = tree.root_node();
            if root.has_error()
                || test.trim().is_empty()
                || test.contains("->")
                || root.children().any(|node| node.k() != Kind::Body)
                || root.descendants().any(|node| {
                    matches!(
                        node.k(),
                        Kind::Lambda
                            | Kind::Block
                            | Kind::Match
                            | Kind::For
                            | Kind::LineComment
                            | Kind::DocComment
                    )
                })
            {
                break;
            }
            let start = tuple.end_byte() + head.len() - test.len();
            for site in root.descendants().filter(|node| node.k() == Kind::Variable) {
                mention(start + site.start_byte(), site.text(test));
            }
        }

        // The parsed `if` can swallow a sibling arm. Bound it by source
        // indentation and stop before a nested scope, selector or literal.
        // Only then can we include bare arguments dropped by the parser.
        let mut end = text.len() - body.len();
        for line in body.split_inclusive('\n') {
            if !budget.spend(line.len())
                || !line.trim().is_empty() && line.len() - line.trim_start().len() <= first.column
                || !line.bytes().all(|b| {
                    b.is_ascii_alphanumeric()
                        || b.is_ascii_whitespace()
                        || matches!(b, b'_' | b'(' | b')' | b',')
                })
                || words(line)
                    .any(|(_, word)| matches!(word, "when" | "match" | "for" | "var" | "as"))
            {
                break;
            }
            for (offset, word) in words(line) {
                mention(end + offset, word);
            }
            end += line.len();
        }
        while parts.next_if(|node| node.start_byte() < end).is_some() {
            if !budget.spend(1) {
                return None;
            }
        }
        locals.extend(arm);
    }
    Some(locals)
}

/// A split tagged arm can keep just the first binding as the arrow's right
/// operand. The update can be an argument to the initializer or the result.
/// Only follow the initializer and the immediately aligned result.
fn update_arm<'t>(
    text: &str,
    tag: Node<'t>,
    payload: Node<'t>,
    rest: &mut std::iter::Peekable<frigg_syntax::Children<'t>>,
    budget: &Budget,
) -> Option<Vec<BranchLocal>> {
    let mut operands = payload.part(Kind::BinaryOperators)?.parts();
    let (pattern, arrow, result) = (operands.next()?, operands.next()?, operands.next()?);
    let head = tag.start_position();
    let gap = &text[tag.end_byte()..pattern.start_byte()];
    if payload.k() != Kind::Body
        || arrow.start_position().row != head.row
        || !budget.spend(1 + gap.len() + payload.byte_range().len())
        || gap.is_empty()
        || !gap.trim().is_empty()
        || arrow.k() != Kind::Operator
        || arrow.text(text) != "->"
        || operands.next().is_some()
    {
        return None;
    }
    if result.end_position().row == head.row {
        // Walk past complete one-line arms. In `Tag (Other x) -> { r & f: x }`
        // both the missing dot and the field annotation have known shapes.
        let tail = text[result.end_byte()..].split('\n').next()?;
        if !budget.spend(tail.len()) || !tail.trim().is_empty() {
            return None;
        }
        if !payload.has_error() {
            return Some(Vec::new());
        }
        if pattern.k() != Kind::Parenthesized || !pattern.has_error() || result.k() != Kind::Block {
            return None;
        }
        let arg = pattern
            .part(Kind::Body)?
            .part(Kind::Variable)?
            .part(Kind::Identifier)?;
        let mut sites = Vec::new();
        record_values(pattern, text, 0, budget, |site| sites.push(site));
        if sites != [at(arg)] {
            return None;
        }
        let annotation = result.part(Kind::Error)?.part(Kind::Annotation)?;
        let mut uses = Vec::new();
        record_values(annotation, text, 0, budget, |site| {
            if &text[crate::range(site)] == arg.text(text) {
                uses.push(site);
            }
        });
        return Some(vec![BranchLocal {
            name: at(arg),
            kind: SymbolKind::Variable,
            uses,
        }]);
    }
    let pos = result.start_position();
    let equal = rest.next()?;
    if payload.has_error()
        || !matches!(pattern.k(), Kind::Record | Kind::Tuple)
        || result.k() != Kind::Variable
        || result.part(Kind::Identifier)?.byte_range() != result.byte_range()
        || !result.text(text).starts_with(char::is_lowercase)
        || pos.row != head.row + 1
        || pos.column <= head.column
        || text[pattern.end_byte()..result.start_byte()].trim() != "->"
        || !equal.is_error()
        || equal.text(text) != "="
        || equal.start_position().row != pos.row
        || !text[result.end_byte()..equal.start_byte()]
            .trim()
            .is_empty()
    {
        return None;
    }
    let (mut arm, mut names) = pattern_bindings(text, pattern)?;
    let mut previous = equal;
    let mut inline = false;
    while let Some(part) = rest.next_if(|part| part.start_position().row == pos.row) {
        let gap = &text[previous.end_byte()..part.start_byte()];
        if part.k() != Kind::Body
            || !budget.spend(1 + gap.len() + part.byte_range().len())
            || part.end_position().row != pos.row
            || previous != equal && gap.is_empty()
            || !gap.trim().is_empty()
        {
            return None;
        }
        let mention = |site| {
            if let Some(&index) = names.get(&text[crate::range(site)]) {
                arm[index].uses.push(site);
            }
        };
        if pattern.k() == Kind::Tuple
            && previous != equal
            && !inline
            && let Some(block) = part.part(Kind::Block)
        {
            update_values(text, block, None, budget, mention)?;
            inline = true;
        } else if !part.has_error()
            && matches!(part.parts().next()?.k(), Kind::Variable | Kind::FieldAccess)
        {
            record_values(part, text, 0, budget, mention);
        } else {
            return None;
        }
        previous = part;
    }
    if previous == equal || pattern.k() == Kind::Tuple && !inline {
        return None;
    }
    // A new binding shadows a pattern name only after the initializer.
    names.insert(result.text(text), arm.len());
    arm.push(BranchLocal {
        name: at(result),
        kind: SymbolKind::Variable,
        uses: Vec::new(),
    });
    let Some(next) = rest.next_if(|part| {
        let gap = &text[previous.end_byte()..part.start_byte()];
        part.k() == Kind::Body
            && part.start_position().row == pos.row + 1
            && part.start_position().column == pos.column
            && budget.spend(gap.len())
            && gap.trim().is_empty()
    }) else {
        // An inline update already proves the initializer on its own.
        return inline.then_some(arm);
    };
    let mut mention = |site| {
        if let Some(&index) = names.get(&text[crate::range(site)]) {
            arm[index].uses.push(site);
        }
    };
    if inline {
        let start = next.start_byte();
        let line = text[start..].lines().next()?;
        if !budget.spend(1 + line.len()) {
            return None;
        }
        let Some(args) = flat_arguments(line, start, Kind::Variable) else {
            return Some(arm);
        };
        for site in args {
            mention(site);
        }
        while rest
            .next_if(|node| node.start_byte() < start + line.len())
            .is_some()
        {
            if !budget.spend(1) {
                return None;
            }
        }
    } else {
        update_values(
            text,
            next.part(Kind::Block)?,
            Some(pos.column),
            budget,
            mention,
        )?;
    }
    Some(arm)
}

/// Reparse just the fields as a record. An inline update loses its fields
/// inside the `&` error; a multiline one can swallow subsequent functions.
fn update_values(
    text: &str,
    block: Node<'_>,
    indent: Option<usize>,
    budget: &Budget,
    mut mention: impl FnMut(At),
) -> Option<()> {
    let mut parts = block.parts();
    let (base, error) = (parts.next()?, parts.next()?);
    let amp = error.children().next()?;
    if base.k() != Kind::Variable
        || base.has_error()
        || !error.is_error()
        || amp.text(text) != "&"
        || !text[base.end_byte()..amp.start_byte()].trim().is_empty()
        || indent.is_some() && error.text(text) != "&"
    {
        return None;
    }
    let close = block
        .descendants()
        .take_while(|_| budget.spend(1))
        .find(|part| part.k() == Kind::Token && part.text(text) == "}")?;
    if indent.is_some_and(|col| close.start_position().column != col)
        || indent.is_none() && close.end_byte() != block.end_byte()
        || !budget.spend(close.end_byte() - block.start_byte())
    {
        return None;
    }
    let fields = format!("{{{}", text.get(amp.end_byte()..close.end_byte())?);
    let tree = parse(&fields)?;
    let record = tree.root_node().part(Kind::Body)?.part(Kind::Record)?;
    if record.has_error() || record.byte_range() != (0..fields.len()) {
        return None;
    }
    record_values(base, text, 0, budget, &mut mention);
    record_values(record, &fields, amp.start_byte(), budget, mention);
    Some(())
}

/// A split lambda can end at its first tuple, leaving `=` and subsequent
/// declarations at file scope. Collect expression sites, not arbitrary words:
/// a guarded arm can swallow a whole `Ok (Tag a b, tail)` into its `then`.
fn tuple_captures<'t>(
    text: &str,
    lambda: Node<'t>,
    mut rest: frigg_syntax::Children<'t>,
    budget: &Budget,
) -> Option<Vec<BranchLocal>> {
    let (_, first) = split_arrow(lambda.field("body")?, text)?;
    let equal = rest.next()?;
    let pos = first.start_position();
    if first.k() != Kind::Tuple
        || pos.column == 0
        || pos.row != lambda.start_position().row + 1
        || !equal.is_error()
        || equal.text(text) != "="
        || equal.start_position().row != pos.row
    {
        return None;
    }
    let mut patterns = FxHashMap::default();
    patterns.insert(first.start_byte(), first);
    let mut sites = Vec::new();
    let mut result = false;
    let mut end = equal.end_byte();
    for part in rest.take_while(|part| part.start_position().column != 0) {
        if !budget.spend(1 + part.descendants().len()) {
            return None;
        }
        end = part.end_byte();
        if !matches!(part.k(), Kind::Body | Kind::Value) {
            continue;
        }
        if let Some(left) = part.part(Kind::DeclaredPattern)
            && !left.has_error()
            && let Some(tuple) = left.part(Kind::TuplePattern)
        {
            patterns.insert(tuple.start_byte(), tuple);
        }
        let mut skip = 0;
        for node in part.descendants() {
            if node.start_byte() < skip {
                continue;
            }
            match node.k() {
                Kind::Lambda
                | Kind::Block
                | Kind::Match
                | Kind::For
                | Kind::DeclaredPattern
                | Kind::Error => skip = node.end_byte(),
                Kind::Variable if !node.has_error() => sites.push(at(node)),
                Kind::Tuple | Kind::Parenthesized if node.has_error() => {
                    let start = node.start_byte() - node.start_position().column;
                    let prefix = &text[start..node.start_byte()];
                    if matches!(node.parent()?.k(), Kind::Then | Kind::Body)
                        && let Some(header) = text[..start].lines().next_back()
                        && budget.spend(header.len() + prefix.len())
                        && header.len() - header.trim_start().len()
                            < prefix.len() - prefix.trim_start().len()
                        && !header.contains(['\\', '#', '|'])
                        && (header.trim() == "else"
                            || header.trim_end().ends_with(" then")
                            || header.trim_end().ends_with(" ->"))
                        && let Some(args) = tagged_result(text, node, budget)
                    {
                        sites.extend(args);
                        result |= node.k() == Kind::Tuple;
                    }
                    skip = node.end_byte();
                }
                _ => {}
            }
        }
    }
    let mut offset = first.start_byte() - pos.column;
    if !result || !budget.spend(end - offset) {
        return None;
    }

    // Undo a branch shadow at its next sibling. Ordinary assignments and
    // backpasses shadow only after their RHS, until the containing dedent.
    let mut locals: Vec<BranchLocal> = Vec::new();
    let mut visible: FxHashMap<&str, usize> = FxHashMap::default();
    let mut undo = Vec::new();
    let mut sites = sites.into_iter().peekable();
    let mut initializing = None;
    let mut previous = "";
    let mut lines = text[offset..end].split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let code = line.trim_start();
        let depth = line.len() - code.len();
        let start = offset + depth;
        offset += line.len();
        if code.is_empty() || code.starts_with('#') {
            continue;
        }
        if depth < pos.column {
            break;
        }
        // More deeply indented arguments still belong to the tuple's RHS.
        if initializing.is_some_and(|indent| depth > indent) {
            continue;
        }
        initializing = None;
        while let Some((_, word, old)) = undo.pop_if(|(indent, _, _)| *indent > depth) {
            if let Some(index) = old {
                visible.insert(word, index);
            } else {
                visible.remove(word);
            }
        }
        // A guard on the following line leaves the payload looking like
        // ordinary variables. It can hide captures, never supply uses.
        let arrow = code.split_once("->").map(|(head, _)| head).or_else(|| {
            let next = lines.peek()?.trim_start();
            (next.starts_with("if ") && next.contains("->") || code.trim_end().ends_with('|'))
                .then_some(code)
        });
        let guard = arrow.and_then(|head| head.split_once(" if "));
        let left = code
            .split_once('=')
            .filter(|(lhs, rhs)| !rhs.starts_with('=') && !lhs.ends_with(['!', '<', '>']))
            .or_else(|| code.split_once("<-"))
            .map(|(lhs, _)| lhs);
        let nested = code.contains('\\') || code.split('|').skip(1).any(|s| !s.starts_with('>'));
        if let Some(head) = arrow {
            for (_, word) in words(guard.map_or(head, |(pattern, _)| pattern)) {
                if let Some(index) = visible.remove(word) {
                    let binding = left.is_some_and(|lhs| lhs.trim() == word);
                    undo.push((depth + usize::from(!binding), word, Some(index)));
                }
            }
        }
        while let Some(site) = sites.next_if(|site| (site.0 as usize) < offset) {
            let from = site.0 as usize;
            if from >= start
                && !nested
                && arrow
                    .is_none_or(|_| guard.is_some_and(|(pattern, _)| from > start + pattern.len()))
                && left.is_none_or(|lhs| from > start + lhs.len())
                && let Some(&index) = visible.get(&text[crate::range(site)])
            {
                locals[index].uses.push(site);
            }
        }
        // An immediate arm binding is already owned by `branch_tuple`.
        if let Some(&tuple) = patterns.get(&start)
            && !previous.ends_with(" ->")
            && let Some((bindings, _)) = pattern_bindings(text, tuple)
        {
            initializing = Some(depth);
            for binding in bindings {
                let word = &text[crate::range(binding.name)];
                undo.push((depth, word, visible.insert(word, locals.len())));
                locals.push(binding);
            }
        } else if arrow.is_none()
            && let Some(lhs) = left
        {
            for (_, word) in words(lhs) {
                if let Some(index) = visible.remove(word) {
                    undo.push((depth, word, Some(index)));
                }
            }
        }
        previous = code.trim_end();
    }
    Some(locals)
}

/// In `Ok (Tag a b, tail)` the arguments can disappear into one error.
/// In `Err (Tag a b)` only `b` might survive. Reparse the complete tag
/// application, never a fragment of a selector, lambda or pattern.
fn tagged_result(text: &str, node: Node<'_>, budget: &Budget) -> Option<Vec<At>> {
    let start = node.start_byte() - node.start_position().column;
    let line = text[start..].lines().next()?;
    let prefix = &text[start..node.start_byte()];
    let outer = prefix.trim();
    if !budget.spend(line.len())
        || node.end_byte() != start + line.trim_end().len()
        || !prefix.ends_with([' ', '\t'])
        || !outer.starts_with(char::is_uppercase)
        || !outer
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    let inner = node.text(text).strip_prefix('(')?.strip_suffix(')')?;
    let (call, tail) = if node.k() == Kind::Tuple {
        let (call, rest) = inner.split_once(',')?;
        let tail = node.part(Kind::Variable)?;
        if tail.has_error()
            || tail.part(Kind::Identifier)?.byte_range() != tail.byte_range()
            || tail.text(text) != rest.trim()
            || tail.start_byte() < node.start_byte() + 2 + call.len()
        {
            return None;
        }
        (call, Some(at(tail)))
    } else {
        (inner, None)
    };
    let mut sites = flat_arguments(call, node.start_byte() + 1, Kind::TagValue)?;
    if sites.is_empty() {
        return None;
    }
    sites.extend(tail);
    Some(sites)
}

/// A branch's first `(a, b) = ...` can survive as a pattern or as the
/// right operand of `->` followed by a stray `=`. Both have the same scope.
fn branch_tuple<'t>(
    text: &str,
    part: Node<'t>,
    mut rest: frigg_syntax::Children<'t>,
    budget: &Budget,
) -> Option<Vec<BranchLocal>> {
    let tuple = match part.k() {
        Kind::Value => part.part(Kind::DeclaredPattern)?.part(Kind::TuplePattern)?,
        Kind::Body => {
            let (_, tuple) = split_arrow(part, text)?;
            let equal = rest.next()?;
            (tuple.k() == Kind::Tuple
                && equal.is_error()
                && equal.text(text) == "="
                && equal.start_position().row == tuple.end_position().row)
                .then_some(tuple)?
        }
        _ => return None,
    };
    let pos = tuple.start_position();
    let start = tuple.start_byte() - pos.column;
    let previous = text[..start].lines().next_back()?;
    if tuple.has_error()
        || !budget.spend(previous.len() + pos.column + tuple.byte_range().len())
        || !text[start..tuple.start_byte()].trim().is_empty()
        || previous.len() - previous.trim_start().len() >= pos.column
        || !previous.trim_end().ends_with(" ->")
        || previous.contains(['#', '\\'])
    {
        return None;
    }
    let (mut locals, mut names) = pattern_bindings(text, tuple)?;

    // Start only at an aligned expression following the initializer.
    let last = part.end_position().row;
    let mut initializing = true;
    while let Some(mut body) = rest.next() {
        let here = body.start_position();
        if !budget.spend(1) || here.column < pos.column {
            break;
        }
        if here.row <= last || initializing && here.column > pos.column {
            continue;
        }
        // `Ok (Tag arg, tail)` can split into a tag and a damaged tuple.
        // Only the first aligned result can use this recovery: the same
        // shape after a split `when` could instead be a new pattern.
        if initializing
            && body.k() == Kind::Body
            && !body.has_error()
            && body.part(Kind::TagValue).is_some()
            && let Some(next) = rest.clone().next()
            && next.k() == Kind::Body
            && next.has_error()
            && next.end_position().row == here.row
            && let Some(pair) = next.part(Kind::Tuple)
        {
            if let Some(sites) = tagged_result(text, pair, budget) {
                for site in sites {
                    if let Some(&index) = names.get(&text[crate::range(site)]) {
                        locals[index].uses.push(site);
                    }
                }
            }
            break;
        }
        initializing = false;
        // A split `\arg -> ...` can capture the tuple or shadow one of its names.
        // A following `=` makes the apparent result a pattern instead.
        let lambda = body.is_error() && body.text(text) == "\\";
        if lambda {
            let Some((arg, result)) = rest.next().and_then(|node| split_arrow(node, text)) else {
                break;
            };
            if arg.k() != Kind::Variable
                || arg.start_byte() != body.end_byte()
                || !simple_name(arg.text(text))
                || result.start_position().column <= pos.column
                || rest.next().is_some_and(|next| {
                    next.start_position().row == result.end_position().row && next.text(text) == "="
                })
            {
                break;
            }
            if result.k() == Kind::Tuple || names.contains_key(arg.text(text)) {
                names.insert(arg.text(text), locals.len());
                locals.push(BranchLocal {
                    name: at(arg),
                    kind: SymbolKind::Parameter,
                    uses: Vec::new(),
                });
            }
            body = result;
        } else if body.k() != Kind::Body {
            break;
        }
        if body.has_error()
            || !budget.spend(2 * body.descendants().len())
            || body.descendants().any(|site| {
                matches!(
                    site.k(),
                    Kind::Lambda | Kind::Block | Kind::Match | Kind::For
                ) || site.k() == Kind::Operator && site.text(text) == "->"
                    || site.start_position().column < pos.column
            })
        {
            break;
        }
        for site in body.descendants() {
            if site.k() == Kind::Variable
                && let Some(&index) = names.get(site.text(text))
            {
                locals[index].uses.push(at(site));
            }
        }
        if lambda {
            break;
        }
    }
    Some(locals)
}

/// Only an immediately following, aligned application or tuple can use the
/// binding here. Reparse whole lines: a selector, comment or lambda is not a
/// bare argument, even if an error dropped all the surrounding punctuation.
fn branch_local(text: &str, equal: Node<'_>, budget: &Budget) -> Option<BranchLocal> {
    let start = equal.start_byte() - equal.start_position().column;
    let mut lines = text.get(start..)?.split('\n');
    let (line, next) = (lines.next()?, lines.next()?);
    let previous = text.get(..start)?.lines().next_back()?;
    if !budget.spend(1 + previous.len() + line.len() + next.len()) {
        return None;
    }
    let spaces = |line: &str| line.bytes().take_while(|b| *b == b' ').count();
    let indent = spaces(line);
    let name = text.get(start + indent..equal.start_byte())?.trim_end();
    if indent == 0
        || !name.starts_with(char::is_lowercase)
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    if line
        .get(equal.end_byte() - start..)?
        .trim_start()
        .starts_with('@')
    {
        // `x = @Wrapper { ... }` survives as a declaration ending at
        // `Wrapper` and a separate record. Require both on this line.
        let binding = equal.parent().filter(|node| node.k() == Kind::Value)?;
        let marker = binding.part(Kind::Error)?;
        let tag = binding.field("body")?.part(Kind::TagValue)?;
        let record = text.get(tag.end_byte()..start + line.len())?.trim();
        let tree = parse(record)?;
        let root = tree.root_node();
        if marker.text(text) != "@"
            || marker.end_byte() != tag.start_byte()
            || root.has_error()
            || root.part(Kind::Body)?.part(Kind::Record)?.byte_range() != (0..record.len())
        {
            return None;
        }
    } else {
        let header = previous.trim();
        if spaces(previous) >= indent
            || header.contains(['#', '\\'])
            || !(header.ends_with(" ->")
                || header == "else"
                || (header.starts_with("if ") && header.ends_with(" then")))
        {
            return None;
        }
        flat_arguments(line.get(indent..)?, start + indent, Kind::Value)?;
    }
    // Even if the use is unreadable the declaration must stay local.
    let from = (start + indent) as u32;
    let mut local = BranchLocal {
        name: (from, from + name.len() as u32),
        kind: SymbolKind::Variable,
        uses: Vec::new(),
    };
    if spaces(next) != indent {
        return Some(local);
    }
    let offset = start + line.len() + 1 + indent;
    let next = next.get(indent..)?.trim_end();
    if next.starts_with('(') {
        if let Some(tree) = parse(next)
            && !tree.root_node().has_error()
            && let Some(tuple) = tree
                .root_node()
                .part(Kind::Body)
                .and_then(|body| body.part(Kind::Tuple))
            && tuple.byte_range() == (0..next.len())
        {
            for part in tuple.fields("expr") {
                if part.k() == Kind::Variable && part.text(next) == name {
                    local.uses.push((
                        (offset + part.start_byte()) as u32,
                        (offset + part.end_byte()) as u32,
                    ));
                }
            }
        }
    } else if let Some(mut args) = flat_arguments(next, offset, Kind::Variable) {
        args.retain(|site| text.get(crate::range(*site)) == Some(name));
        local.uses = args;
    }
    Some(local)
}

/// Returns the error node and half-open source byte ranges of bare arguments
/// lost in `then (f x (...), ...)`. The next parenthesis starts a separate
/// argument, not a call to `x`. A denied `spend` request stops recovery.
pub fn legacy_tuple_arguments<'t>(
    text: &str,
    node: Node<'t>,
    spend: impl FnOnce(usize) -> bool,
) -> Option<(Node<'t>, Vec<At>)> {
    let then = node.part(Kind::Then)?;
    let error = then.parts().next()?.part(Kind::Error)?;
    if !spend(then.byte_range().len()) {
        return None;
    }
    let call = then.text(text).strip_prefix('(')?.trim_start();
    let (prefix, _) = call.split_once('(')?;
    let offset = then.end_byte() - call.len();
    if !prefix.ends_with([' ', '\t']) || prefix.contains('\n') {
        return None;
    }
    let mut args = flat_arguments(prefix, offset, Kind::Variable)?;
    args.retain(|&(start, end)| {
        error.start_byte() <= start as usize && end as usize <= error.end_byte()
    });
    Some((error, args))
}

/// An aligned `if` immediately following a binding can return
/// `(f x (...), ...)` or `(x, ...)`.
pub(crate) fn tuple_result(
    text: &str,
    name: At,
    end: usize,
    node: Node<'_>,
    budget: &Budget,
) -> Option<Vec<At>> {
    let indent = node.start_position().column;
    let before = text.get(..name.0 as usize)?.rsplit_once('\n')?.1;
    let gap = text.get(end..node.start_byte())?;
    let guard = node.field("guard")?;
    let then = node.part(Kind::Then)?;
    let otherwise = node.part(Kind::Else)?;
    let tuple = otherwise.part(Kind::Tuple)?;
    // The parser can swallow a sibling arm. Check both results for a
    // dedent, not just the column of the `else` keyword.
    let indented = |arm: &str| {
        arm.lines()
            .skip(1)
            .all(|line| line.trim().is_empty() || line.len() - line.trim_start().len() > indent)
    };
    if !budget.spend(before.len() + gap.len() + node.byte_range().len())
        || indent == 0
        || before.len() != indent
        || !before.trim().is_empty()
        || !gap.contains('\n')
        || !gap.trim().is_empty()
        || guard.has_error()
        || text.get(guard.end_byte()..then.start_byte())?.trim() != "then"
        || !then.has_error()
        || !then.text(text).starts_with('(')
        || otherwise.has_error()
        || otherwise.start_position().column != indent
        || !indented(text.get(node.start_byte()..otherwise.start_byte())?)
        || !indented(otherwise.text(text))
    {
        return None;
    }
    let mut uses = legacy_tuple_arguments(text, node, |_| true)
        .map(|(_, args)| args)
        .unwrap_or_default();
    uses.extend(
        tuple
            .fields("expr")
            .filter(|part| part.k() == Kind::Variable)
            .map(at),
    );
    uses.retain(|site| text[crate::range(*site)] == text[crate::range(name)]);
    (!uses.is_empty()).then_some(uses)
}

/// A legacy `Tag A | Tag B ->` can swallow the following `when` into a
/// file-level error. Reparse two overlapping slices at the last `=`: the
/// `when` must end in a block returning the next binding's name, and the
/// assignment starting at that name must independently parse as a call.
pub(crate) fn lost_branch(
    text: &str,
    error: Node<'_>,
    budget: &Budget,
) -> Option<(Option<[At; 2]>, Vec<At>)> {
    if error.parent()?.k() != Kind::File
        || error.children().next()?.text(text) != "|"
        || !budget.spend(1 + error.byte_range().len())
    {
        return None;
    }
    let mut parts = error.part(Kind::Error)?.children();
    let arrow = parts.find(|part| part.k() == Kind::Token && part.text(text) == "->")?;
    let when = parts.next()?;
    if arrow.start_position().row != error.start_position().row
        || when.k() != Kind::NamePattern
        || when.text(text) != "when"
        || when.start_position().row <= arrow.start_position().row
    {
        return None;
    }
    let equal = parts
        .filter(|part| part.k() == Kind::Token && part.text(text) == "=")
        .last()?;
    let start = when.start_byte();
    let prefix = text.get(start..equal.start_byte())?;
    let tree = parse(prefix)?;
    let root = tree.root_node();
    if root.has_error() || root.children().count() != 1 {
        return None;
    }
    let matched = root.part(Kind::Body)?.part(Kind::Match)?;
    let branch = matched.part(Kind::MatchBranch)?;
    let block = branch.field("expr")?;
    let mut statements = block.children();
    let first = statements.next()?;
    let next = statements.next()?;
    if block.k() != Kind::Block
        || first.k() != Kind::Value
        || next.k() != Kind::Variable
        || next.part(Kind::Identifier)?.byte_range() != next.byte_range()
        || statements.next().is_some()
        || next.end_byte() != matched.end_byte()
    {
        return None;
    }
    let name = single_name(first)?;
    let values = binding_call(text, start + next.start_byte(), error.end_byte(), budget)?;
    let local = !is_lambda(first)
        && !name.text(prefix).starts_with('$')
        && name.text(prefix) != next.text(prefix)
        && branch.start_position().row > 0
        && branch.start_position().column > when.start_position().column
        && name.start_position().column > branch.start_position().column
        && name.start_position().column == next.start_position().column;
    let bindings = [name, next].map(|node| {
        (
            (start + node.start_byte()) as u32,
            (start + node.end_byte()) as u32,
        )
    });
    Some((local.then_some(bindings), values))
}

/// A retry leaves `(name, _) <-` in the gap before each RHS. Require a
/// single chain of aligned, distinct bindings ending in `Tag { ... }`.
pub(crate) fn split_backpasses<'t>(
    text: &str,
    root: Node<'t>,
    mut nodes: impl DoubleEndedIterator<Item = Node<'t>>,
    budget: &Budget,
) -> Option<SplitLambda> {
    let outer = nodes.next()?;
    let record = nodes.next_back()?.part(Kind::Record)?;
    let tag = nodes.next_back()?.part(Kind::TagValue)?;
    let indent = tag.start_position().column;
    if outer.k() != Kind::Value
        || outer.has_error()
        || outer.parent() != Some(root)
        || outer.start_position().column != 0
        || single_name(outer).is_none()
        || tag.end_position().row != record.start_position().row
        || !budget.spend(record.end_byte() - outer.start_byte() + record.descendants().len())
        || !record.text(text).ends_with('}')
        || record
            .text(text)
            .lines()
            .skip(1)
            .any(|line| !line.trim().is_empty() && line.len() - line.trim_start().len() < indent)
    {
        return None;
    }
    let mut end = outer.children().find(|n| n.kind() == "=")?.end_byte();
    let mut bindings = Vec::new();
    let mut names = FxHashSet::default();
    for part in std::iter::once(outer.field("body")?).chain(nodes) {
        let gap = text.get(end..part.start_byte())?;
        let rhs = part.text(text);
        if part.k() != Kind::Body
            || part.start_position().column <= indent
            || rhs.contains(['=', '\\'])
            || rhs.contains("->")
            || rhs.contains("<-")
            || rhs
                .lines()
                .skip(1)
                .any(|line| line.len() - line.trim_start().len() <= indent)
        {
            return None;
        }
        // The parser splits application arguments into same-line siblings.
        if bindings.is_empty() || gap.contains('\n') {
            let (left, right) = gap.split_once("<-")?;
            let (before, pattern) = left.rsplit_once('\n')?;
            let name = backpass_name(pattern)?;
            if !before.trim().is_empty()
                || !right.trim().is_empty()
                || pattern.len() - pattern.trim_start().len() != indent
                || !legacy_operand(name)
                || !names.insert(name)
                || part.part(Kind::Variable).is_none()
            {
                return None;
            }
            let start = (end + before.len() + 1 + pattern.find(name)?) as u32;
            bindings.push(((start, start + name.len() as u32), SymbolKind::Variable));
        } else if !gap.trim().is_empty() {
            return None;
        }
        end = part.end_byte();
    }
    if !text.get(end..tag.start_byte())?.trim().is_empty() {
        return None;
    }
    let uses: Vec<_> = legacy_record_fields(root, text, record.descendants())
        .map(|(_, _, value)| value)
        .filter(|&site| names.contains(&text[crate::range(site)]))
        .collect();
    (!uses.is_empty()).then_some(SplitLambda { bindings, uses })
}

/// In a legacy result record the parser can read `field: f x` as an
/// annotation, or drop both words after the colon. Return the real colon
/// and the same-line byte range of the head, not the field or argument.
/// Pass the retried file root and original source, once per file.
pub fn legacy_record_callees<'t>(
    root: Node<'t>,
    source: &str,
) -> impl Iterator<Item = (Node<'t>, std::ops::Range<usize>)> {
    legacy_record_fields(root, source, root.descendants())
        .filter_map(|(colon, head, _)| Some((colon, head?)))
}

/// Accept `label: f x` and `label: x`, keeping the optional head separate.
fn legacy_record_fields<'t>(
    root: Node<'t>,
    source: &str,
    tokens: impl Iterator<Item = Node<'t>>,
) -> impl Iterator<Item = (Node<'t>, Option<std::ops::Range<usize>>, At)> {
    let bare = |s: &str| {
        s.starts_with(char::is_lowercase)
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !matches!(s, "is" | "then" | "else" | "if" | "when" | "and" | "or")
    };
    let mut end = 0;
    let mut last_row = None;
    tokens.filter_map(move |token| {
        if token.is_missing() {
            return None;
        }
        if token.kind() == "{" {
            end = 0;
            let parent = token.parent()?;
            let outer = parent.parent()?;
            // The brace can survive on its own between a tag and a series
            // of file-level annotations. Never accept a type or pattern.
            let split =
                parent.is_error() && outer == root && parent.byte_range() == token.byte_range();
            let record = parent.k() == Kind::Record
                && parent.has_error()
                && outer.k() == Kind::Body
                && outer.parent() == Some(root);
            let pos = token.start_position();
            if !(split || record) || last_row.replace(pos.row) == Some(pos.row) {
                return None;
            }
            let prefix = source.get(token.start_byte() - pos.column..token.start_byte())?;
            let tag = prefix.trim();
            if !prefix.starts_with([' ', '\t'])
                || !(tag.is_empty() && record
                    || tag.starts_with(char::is_uppercase)
                        && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            {
                return None;
            }
            // Stop at the first brace, even on failure: no nested rescans.
            let rest = source.get(token.end_byte()..)?;
            let close = rest.find(['{', '}'])?;
            let tail = rest[close..]
                .strip_prefix('}')?
                .trim_start_matches([' ', '\t', '\r']);
            if (tail.is_empty() || tail.starts_with(['\n', '#']))
                && !tail.trim_start().starts_with(['-', '=', '<'])
                && rest[..close].bytes().all(|b| {
                    b.is_ascii_alphanumeric()
                        || b.is_ascii_whitespace()
                        || matches!(b, b'_' | b':' | b',')
                })
                && rest[..close]
                    .split(',')
                    .all(|field| field.matches(':').count() <= 1)
            {
                end = token.end_byte() + close;
            }
        }
        if token.kind() != ":"
            || token.end_byte() >= end
            || !matches!(token.parent()?.k(), Kind::Annotation | Kind::Error)
        {
            return None;
        }
        let before = source.get(..token.start_byte())?;
        let label = before.rsplit(['{', ',']).next()?.trim();
        let field = source.get(token.end_byte()..end)?.split(',').next()?;
        let rhs = field.trim_start_matches([' ', '\t']).trim_end();
        let start = token.end_byte() + field.len() - field.trim_start().len();
        let (head, value) = match rhs.split_once([' ', '\t']) {
            Some((head, arg)) if bare(head) => (
                Some(start..start + head.len()),
                arg.trim_start_matches([' ', '\t']),
            ),
            None => (None, rhs),
            _ => return None,
        };
        let end = (start + rhs.len()) as u32;
        (bare(label) && bare(value)).then_some((token, head, (end - value.len() as u32, end)))
    })
}

fn legacy_operand(word: &str) -> bool {
    simple_name(word)
        && !matches!(
            word,
            "as" | "is" | "then" | "else" | "if" | "when" | "and" | "or"
        )
}

/// Recovers the byte range of `f` from the record in `(f { ... } x y)` even
/// when `f` has no node. The `(` and trailing bare arguments must be present.
pub fn legacy_record_argument(record: Node<'_>, source: &str) -> Option<std::ops::Range<usize>> {
    let parent = record.parent()?;
    if record.k() != Kind::Record
        || record.has_error()
        || record.start_position().row != record.end_position().row
        || !(parent.is_error()
            || parent.k() == Kind::BinaryOperators && parent.parent()?.is_error())
    {
        return None;
    }
    let prefix = source.get(..record.start_byte())?;
    let head = prefix.trim_end_matches([' ', '\t']);
    let before = head.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
    if head.len() == prefix.len()
        || !before.ends_with('(')
        || !legacy_operand(&head[before.len()..])
    {
        return None;
    }
    let tail = source.get(record.end_byte()..)?;
    let end = tail.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, ' ' | '\t' | '_')))?;
    let args = &tail[..end];
    (tail.as_bytes()[end] == b')'
        && args.starts_with([' ', '\t'])
        && !args.trim().is_empty()
        && args.split_ascii_whitespace().all(legacy_operand))
    .then_some(before.len()..head.len())
}

/// In `{ label: f x }` the argument can land beside the field or follow
/// a missing operator inside it. Require the entire value to be `f x`.
pub fn legacy_field_callees<'t>(record: Node<'t>, source: &str) -> impl Iterator<Item = Node<'t>> {
    let mut rest = record.children().skip(1);
    record.children().filter_map(move |field| {
        let next = rest.next()?;
        if field.k() != Kind::RecordField {
            return None;
        }
        let body = field.part(Kind::Body)?;
        let (head, arg, end) = if next.is_error() {
            (body.part(Kind::Variable)?, next, rest.clone().next()?)
        } else {
            let mut parts = body.part(Kind::BinaryOperators)?.children();
            let (head, op, arg) = (parts.next()?, parts.next()?, parts.next()?);
            if op.k() != Kind::Operator
                || !op.byte_range().is_empty()
                || arg.k() != Kind::Variable
                || parts.next().is_some()
            {
                return None;
            }
            (head, arg, next)
        };
        let name = head.part(Kind::Identifier)?;
        let gap = source.get(head.end_byte()..arg.start_byte())?;
        (matches!(end.text(source), "," | "}")
            && head.k() == Kind::Variable
            && !head.has_error()
            && (head.byte_range() == name.byte_range() || head.part(Kind::Module).is_some())
            && head.start_byte() == body.start_byte()
            && !gap.is_empty()
            && gap.trim_matches([' ', '\t']).is_empty()
            && source
                .get(arg.end_byte()..end.start_byte())?
                .trim()
                .is_empty()
            && legacy_operand(name.text(source))
            && legacy_operand(arg.text(source)))
        .then_some(name)
    })
}

/// Return the call heads in `f [x, y]`, `f x [..] |> ...` or `f [g 'x', h 'y']`, outer first.
/// Pass the preceding declaration when recovery splits the list from `f`.
pub fn legacy_list_callees<'t>(
    expr: Node<'t>,
    previous: Option<Node<'t>>,
    source: &str,
) -> Option<Vec<Node<'t>>> {
    let name = |pattern: Node<'t>| {
        let id = pattern.part(Kind::Identifier)?;
        (pattern.k() == Kind::NamePattern
            && !pattern.has_error()
            && id.byte_range() == pattern.byte_range()
            && legacy_operand(id.text(source)))
        .then_some(id)
    };
    // Recovery can drop entire words between consecutive children.
    let gap = |left: Node<'_>, right: Node<'_>, required: bool| {
        source
            .get(left.end_byte()..right.start_byte())
            .is_some_and(|s| (!required || !s.is_empty()) && s.trim().is_empty())
    };
    let mut parts = expr.children();
    let (outer, list) = if expr.is_error() || expr.k() == Kind::Body {
        let decl = previous?;
        if expr.parent()?.k() != Kind::File
            || decl.parent() != expr.parent()
            || decl.k() != Kind::Value
            || decl.start_position().column != 0
            || decl.end_position().row != expr.start_position().row
        {
            return None;
        }
        let binding = single_name(decl)?;
        let body = decl.field("body")?;
        if binding.start_byte() != decl.start_byte() {
            return None;
        }
        // `run = \x -> f x [..] |> ...` can split into a broken declaration
        // ending at `f`, a bare argument and an intact piped list. Check the
        // entire gap so neither `pass f x` nor a qualified head can match.
        if decl.has_error() {
            if expr.has_error() {
                return None;
            }
            let (_, head) = split_arrow(body, source)?;
            let outer = head.part(Kind::Identifier)?;
            let rhs = source.get(binding.end_byte()..decl.end_byte())?;
            let arg = source.get(decl.end_byte()..expr.start_byte())?;
            let mut stages = expr.part(Kind::BinaryOperators)?.parts();
            let (list, pipe) = (stages.next()?, stages.next()?);
            return (head.k() == Kind::Variable
                && outer.byte_range() == head.byte_range()
                && legacy_operand(outer.text(source))
                && legacy_lambda(rhs)
                && rhs.split_once("->")?.1.trim() == outer.text(source)
                && arg.starts_with([' ', '\t'])
                && arg.ends_with([' ', '\t'])
                && legacy_operand(arg.trim_matches([' ', '\t']))
                && list.k() == Kind::List
                && list.start_byte() == expr.start_byte()
                && pipe.text(source) == "|>"
                && gap(list, pipe, true))
            .then(|| vec![outer]);
        }
        // Otherwise the entire RHS must be the unqualified head.
        let outer = body.part(Kind::Variable)?.part(Kind::Identifier)?;
        if source.get(binding.end_byte()..outer.start_byte())?.trim() != "="
            || outer.byte_range() != body.byte_range()
            || outer.end_byte() != decl.end_byte()
            || !legacy_operand(outer.text(source))
            || !gap(outer, expr, true)
        {
            return None;
        }
        if let Some(list) = expr
            .part(Kind::List)
            .filter(|l| l.byte_range() == expr.byte_range())
        {
            // A lost first element can leave an otherwise intact list of values.
            let items = list
                .text(source)
                .strip_prefix('[')?
                .strip_suffix(']')?
                .trim_end();
            return items
                .strip_suffix(',')
                .unwrap_or(items)
                .split(',')
                .all(|item| legacy_operand(item.trim()))
                .then(|| vec![outer]);
        }
        let (left, bar, gt) = (parts.next()?, parts.next()?, parts.next()?);
        let list = left.part(Kind::ListPattern)?;
        if !expr.is_error()
            || left.k() != Kind::DeclaredPattern
            || left.byte_range() != list.byte_range()
            || list.start_byte() != expr.start_byte()
            || bar.text(source) != "|"
            || gt.text(source) != ">"
            || bar.end_byte() != gt.start_byte()
            || gt.end_byte() != expr.end_byte()
            || !gap(list, bar, true)
            || parts.next().is_some()
        {
            return None;
        }
        (outer, list)
    } else {
        if expr.k() != Kind::OperatorFunction
            || expr.parent()?.k() != Kind::Body
            || expr.parent()?.parent()?.k() != Kind::File
        {
            return None;
        }
        // The opening parenthesis follows an argument, not `when ... is`.
        let start = expr.start_byte();
        let prefix = source.get(start - expr.start_position().column..start)?;
        if !prefix.ends_with([' ', '\t']) || !legacy_operand(prefix.split_whitespace().next_back()?)
        {
            return None;
        }
        let (open, error, pipe) = (parts.next()?, parts.next()?, parts.next()?);
        if open.text(source) != "("
            || !error.is_error()
            || pipe.k() != Kind::OperatorName
            || pipe.text(source) != "|>"
            || !parts.next()?.is_missing()
            || parts.next().is_some()
        {
            return None;
        }
        let mut call = error.children();
        let outer = name(call.next()?)?;
        let (list, close) = (call.next()?, call.next()?);
        if close.text(source) != ")"
            || call.next().is_some()
            || open.start_position().row != close.end_position().row
            || !gap(open, outer, false)
            || !gap(list, close, false)
            || !gap(close, pipe, true)
        {
            return None;
        }
        (outer, list)
    };
    if list.k() != Kind::ListPattern
        || outer.start_position().row != list.end_position().row
        || !gap(outer, list, true)
    {
        return None;
    }
    let mut items = list.children();
    let mut before = items.next().filter(|n| n.text(source) == "[")?;
    let mut names = vec![outer];
    loop {
        let (head, arg, after) = (items.next()?, items.next()?, items.next()?);
        let inner = name(head.part(Kind::NamePattern)?)?;
        let literal = arg.parts().next()?;
        if !head.is_error()
            || head.byte_range() != inner.byte_range()
            || arg.k() != Kind::Const
            || arg.has_error()
            || !matches!(literal.k(), Kind::String | Kind::Char)
            || literal.byte_range() != arg.byte_range()
            || !gap(before, inner, false)
            || !gap(inner, arg, true)
            || !gap(arg, after, false)
        {
            return None;
        }
        names.push(inner);
        match after.text(source) {
            "," => before = after,
            "]" if items.next().is_none() => return Some(names),
            _ => return None,
        }
    }
}

/// In `(f x)` or `(f x y)` recovery can leave only the final argument in the
/// expression body, with the head parsed as a pattern and `x` missing from the tree.
pub fn legacy_parenthesized_callee<'t>(error: Node<'t>, source: &str) -> Option<Node<'t>> {
    let call = error.parent().filter(|n| n.k() == Kind::Parenthesized)?;
    let mut parts = call.children();
    let open = parts.next()?;
    parts.next().filter(|n| *n == error && n.is_error())?;
    let body = parts.next()?;
    let close = parts.next()?;
    let mut head = error.children();
    let value = head.next()?;
    let name = value.part(Kind::Identifier)?;
    let gap = |left: Node<'_>, right: Node<'_>| {
        source
            .get(left.end_byte()..right.start_byte())
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| matches!(b, b' ' | b'\t')))
    };
    if let Some(literal) = head.next() {
        if literal.has_error()
            || !gap(name, literal)
            || literal.end_byte() != error.end_byte()
            || head.next().is_some()
        {
            return None;
        }
        // In `(f "x" |> g y)` the error can contain `f` and `"x" |> g`.
        if literal.k() == Kind::BinaryOperators {
            let mut parts = literal.parts();
            if parts.next()?.k() != Kind::Const
                || parts.next()?.text(source) != "|>"
                || parts.next()?.k() != Kind::Variable
                || parts.next().is_some()
            {
                return None;
            }
        } else if literal.k() != Kind::String {
            return None;
        }
    } else if value.k() != Kind::NamePattern {
        // A surviving variable already goes through lexical resolution, which
        // can see arm bindings that file-level recovery must not overwrite.
        return None;
    } else if name.end_byte() != error.end_byte() {
        let tail = source.get(name.end_byte()..error.end_byte())?;
        let arg = tail.trim_start_matches([' ', '\t']);
        if arg.len() == tail.len()
            || !arg.starts_with(char::is_lowercase)
            || !arg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || matches!(arg, "is" | "then" | "else" | "and" | "or" | "as")
        {
            return None;
        }
    }
    (call.start_position().row == call.end_position().row
        && open.text(source) == "("
        && close.text(source) == ")"
        && parts.next().is_none()
        && matches!(value.k(), Kind::Variable | Kind::NamePattern)
        && name.byte_range() == value.byte_range()
        && name.start_byte() == error.start_byte()
        && name.text(source).starts_with(char::is_lowercase)
        && !name.text(source).ends_with('!')
        && gap(error, body)
        && body.k() == Kind::Body
        && !body.has_error())
    .then_some(name)
}

/// Check the original delimiters and bare arguments when recovery drops
/// part of a grouped call in a pipeline or a `when` arm.
pub fn legacy_grouped_callee<'t>(value: Node<'t>, source: &str) -> Option<Node<'t>> {
    let error = value.parent().filter(Node::is_error)?;
    let outer = error.parent()?;
    let argument =
        |s: &str| s.starts_with([' ', '\t']) && legacy_operand(s.trim_matches([' ', '\t']));
    let name = value.part(Kind::Identifier)?;
    if value.k() != Kind::Variable
        || value.has_error()
        || name.byte_range() != value.byte_range()
        || !legacy_operand(name.text(source))
    {
        return None;
    }
    let (open, close) = match outer.k() {
        // In `if condition -> f x (g y)` the guard can absorb the arrow
        // and leave `f x` in an error just before the grouped argument.
        Kind::BinaryOperators if outer.parent()?.k() == Kind::Then => {
            let before = source.get(outer.start_byte()..error.start_byte())?;
            let after = source.get(error.end_byte()..outer.end_byte())?;
            return (value.start_byte() == error.start_byte()
                && before.trim_end_matches([' ', '\t']).ends_with("->")
                && argument(source.get(value.end_byte()..error.end_byte())?)
                && after.starts_with([' ', '\t'])
                && after.trim_start_matches([' ', '\t']).starts_with('(')
                && after.ends_with(')'))
            .then_some(name);
        }
        Kind::Parenthesized => {
            let mut parts = outer.children();
            let (open, head, arg, close) =
                (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
            if head != error
                || error.byte_range() != value.byte_range()
                || arg.k() != Kind::Body
                || arg.has_error()
                || parts.next().is_some()
                || outer.parent()?.k() != Kind::BinaryOperators
                || !source
                    .get(..open.start_byte())?
                    .trim_end_matches([' ', '\t'])
                    .ends_with("|>")
            {
                return None;
            }
            (open, close)
        }
        Kind::Match => {
            let mut parts = error.children();
            let (arrow, open, head, close) =
                (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
            if head != value
                || parts.next().is_some()
                || outer.part(Kind::MatchWord)?.text(source) != "when"
                || arrow.k() != Kind::OperatorName
                || arrow.text(source) != "->"
                || !source
                    .get(arrow.end_byte()..open.start_byte())?
                    .trim_matches([' ', '\t'])
                    .is_empty()
                || !argument(source.get(close.end_byte()..error.end_byte())?)
            {
                return None;
            }
            let pattern = source
                .get(arrow.start_byte() - arrow.start_position().column..arrow.start_byte())?
                .trim();
            if pattern != "_" && !capital_name(pattern) {
                return None;
            }
            (open, close)
        }
        Kind::MatchBranch if value.start_byte() == error.start_byte() => {
            // `f x (g y) z` leaves only `f` and the group in the error,
            // with `z` as the branch body. Never promote `f` in `pass f ...`.
            let pattern = outer.field("pattern")?;
            let group = error.children().nth(1)?;
            let arg = source.get(value.end_byte()..group.start_byte())?;
            return (outer.parent()?.part(Kind::MatchWord)?.text(source) == "when"
                && !pattern.has_error()
                && source
                    .get(pattern.end_byte()..value.start_byte())?
                    .trim_matches([' ', '\t'])
                    == "->"
                && group.k() == Kind::Parenthesized
                && group.start_position().row == group.end_position().row
                && group.end_byte() == error.end_byte()
                && group.text(source).starts_with('(')
                && group.text(source).ends_with(')')
                && argument(arg)
                && arg.ends_with([' ', '\t'])
                && argument(source.get(error.end_byte()..outer.end_byte())?))
            .then_some(name);
        }
        _ => return None,
    };
    (open.text(source) == "("
        && close.text(source) == ")"
        && source
            .get(open.end_byte()..value.start_byte())?
            .trim_matches([' ', '\t'])
            .is_empty()
        && argument(source.get(value.end_byte()..close.start_byte())?))
    .then_some(name)
}

/// Recovery can attach `field: Tag (f (x, y))` to the next declaration
/// as a type annotation. Only a match arm proves that `f` is a call here.
fn legacy_tuple_callee<'t>(annotation: Node<'t>, source: &str) -> Option<Node<'t>> {
    if !annotation.has_error() {
        return None;
    }
    let mut outer = annotation.parent()?;
    if outer.k() == Kind::Value && outer.start_byte() == annotation.start_byte() {
        outer = outer.parent()?;
    }
    if !outer.is_error() || annotation.start_position().column == 0 {
        return None;
    }
    let label = annotation
        .part(Kind::AnnotatedName)?
        .part(Kind::Identifier)?;
    let app = annotation
        .part(Kind::FunctionType)?
        .fields("param")
        .next()?;
    let tag = app.part(Kind::ConcreteType)?;
    let call = app
        .part(Kind::TypeArgument)?
        .part(Kind::ParenthesizedType)?;
    let error = call.part(Kind::Error)?;
    let name = error.part(Kind::TypeVariable)?;
    let tuple = call.part(Kind::TupleType)?;
    let gap = source.get(name.end_byte()..tuple.start_byte())?;
    if label.start_byte() != annotation.start_byte()
        || source.get(label.end_byte()..tag.start_byte())?.trim() != ":"
        || name.byte_range() != error.byte_range()
        || !name.text(source).starts_with(char::is_lowercase)
        || tuple.has_error()
        || gap.is_empty()
        || !gap.trim().is_empty()
        || annotation.start_position().row != call.end_position().row
        || source.get(tag.end_byte()..name.start_byte())?.trim() != "("
        || source.get(tuple.end_byte()..call.end_byte())?.trim() != ")"
        || !source
            .get(call.end_byte()..)?
            .trim_start()
            .starts_with([',', '}'])
    {
        return None;
    }
    // A function type can have the same damaged argument. Require an
    // indented match arm introducing this record, not a type or a pattern.
    let before = source
        .get(..annotation.start_byte())?
        .trim_end()
        .strip_suffix('{')?
        .trim_end()
        .strip_suffix("->")?;
    let (before, pattern) = before.rsplit_once('\n')?;
    let indent = pattern.len() - pattern.trim_start().len();
    legacy_when_subject(before, indent)?;
    (!pattern.trim().is_empty() && !pattern.contains(['#', '\\'])).then_some(name)
}

/// The parser splits `x || f y && g z` into `x || f`, `y && g`, `z`.
/// Require a bare argument in the next expression on the same line.
pub fn legacy_predicate_callees<'t>(
    root: Node<'t>,
    source: &str,
) -> impl Iterator<Item = Node<'t>> {
    root.children()
        .zip(root.children().skip(1))
        .filter_map(move |(part, arg)| {
            if arg.k() != Kind::Body
                || arg.has_error()
                || part.end_position().row != arg.start_position().row
            {
                return None;
            }
            let body = match part.k() {
                Kind::Value => part.field("body")?,
                Kind::Body => part,
                _ => return None,
            };
            let expr = body.part(Kind::BinaryOperators)?;
            let head = expr.parts().last()?;
            if expr.has_error() || head.k() != Kind::Variable || head.end_byte() != part.end_byte()
            {
                return None;
            }
            let name = head.part(Kind::Identifier)?;
            let before = source.get(expr.start_byte()..head.start_byte())?.trim_end();
            let gap = source.get(head.end_byte()..arg.start_byte())?;
            let mut parts = arg.part(Kind::BinaryOperators).unwrap_or(arg).parts();
            let first = parts.next()?;
            let boolean = |s: &str| s.ends_with("||") || s.ends_with("&&");
            (head.byte_range() == name.byte_range()
                && legacy_operand(name.text(source))
                && !gap.is_empty()
                && gap.trim().is_empty()
                && first.k() == Kind::Variable
                && first.start_byte() == arg.start_byte()
                && legacy_operand(first.text(source))
                && (boolean(before)
                    || before.ends_with("->")
                        && parts.next().is_some_and(|op| boolean(op.text(source)))))
            .then_some(name)
        })
}

/// Recover an application just before a piped callback or inside its body.
pub fn legacy_callback_callee<'t>(expr: Node<'t>, source: &str) -> Option<Node<'t>> {
    let mut parts = expr.children();
    // In `outer (...) (f x) |> M.run \p ->` the pipe can become a pattern
    // separator. Require the actual callback, not just a broken `|` arm.
    if expr.k() == Kind::MatchBranch {
        let pattern = parts.next().filter(|p| p.k() == Kind::EitherPattern)?;
        let arrow = parts.next()?;
        let group = pattern.children().next()?;
        let head = group.part(Kind::Error)?.part(Kind::NamePattern)?;
        let name = head.part(Kind::Identifier)?;
        let arg = source
            .get(name.end_byte()..group.end_byte())?
            .strip_suffix(')')?;
        let (stage, param) = source
            .get(group.end_byte()..arrow.start_byte())?
            .trim_start()
            .strip_prefix("|>")?
            .split_once('\\')?;
        let (module, method) = stage.trim().split_once('.')?;
        let before = source.get(..group.start_byte())?;
        return (group.k() == Kind::ParenthesizedPattern
            && before.ends_with([' ', '\t'])
            && before.trim_end_matches([' ', '\t']).ends_with(')')
            && source.get(group.start_byte()..name.start_byte())? == "("
            && legacy_operand(name.text(source))
            && arg.starts_with([' ', '\t'])
            && legacy_operand(arg.trim_start_matches([' ', '\t']))
            && capital_name(module)
            && legacy_operand(method)
            && legacy_operand(param.trim_end_matches([' ', '\t']))
            && arrow.text(source) == "->")
            .then_some(name);
    }
    // In `M.map xs \p ->` followed by `f p` and `|> ...`, recovery can
    // swallow `xs \p` and insert an empty operator between `f` and `p`.
    let (call, params, arrow) = (parts.next()?, parts.next()?, parts.next()?);
    if expr.k() != Kind::BinaryOperators
        || call.k() != Kind::Variable
        || call.has_error()
        || call.part(Kind::Module).is_none()
        || !params.is_error()
        || arrow.k() != Kind::Operator
        || arrow.text(source) != "->"
        || call.start_position().row != arrow.start_position().row
    {
        return None;
    }
    let (head, missing, arg, pipe) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let (input, param) = params.text(source).split_once('\\')?;
    let name = head.part(Kind::Identifier)?;
    let spaced = |left: Node<'_>, right: Node<'_>| {
        source
            .get(left.end_byte()..right.start_byte())
            .is_some_and(|s| !s.is_empty() && s.trim().is_empty())
    };
    (spaced(call, params)
        && input.ends_with([' ', '\t'])
        && legacy_operand(input.trim_end())
        && legacy_operand(param)
        && spaced(params, arrow)
        && spaced(arrow, head)
        && head.start_position().column > call.start_position().column
        && head.start_position().row == arrow.end_position().row + 1
        && head.k() == Kind::Variable
        && !head.has_error()
        && head.byte_range() == name.byte_range()
        && legacy_operand(name.text(source))
        && missing.k() == Kind::Operator
        && missing.byte_range().is_empty()
        && spaced(head, arg)
        && head.end_position().row == arg.start_position().row
        && arg.k() == Kind::Variable
        && !arg.has_error()
        && arg.text(source) == param
        && spaced(arg, pipe)
        && pipe.k() == Kind::Operator
        && pipe.text(source) == "|>"
        && pipe.start_position().row == arg.end_position().row + 1
        && pipe.start_position().column == head.start_position().column)
        .then_some(name)
}

/// A damaged operand can leave the other stages of `value |> f |> g` intact.
/// In `|> f .0`, `f` receives the accessor. In `|> f.0`, the field is called.
pub fn legacy_pipe_callees<'t>(expr: Node<'t>, source: &str) -> impl Iterator<Item = Node<'t>> {
    let mut piped = false;
    expr.parts().filter_map(move |part| {
        let stage = piped;
        piped = part.k() == Kind::Operator && part.text(source) == "|>";
        if !stage || part.has_error() {
            return None;
        }
        let callee = if part.k() == Kind::TupleAccess {
            let target = part.field("target")?;
            let index = part.field("index")?;
            let space = source
                .get(target.end_byte()..index.start_byte())?
                .strip_suffix('.')?;
            if space.is_empty() || !space.trim_matches([' ', '\t']).is_empty() {
                return None;
            }
            target
        } else {
            part
        };
        (callee.k() == Kind::Variable).then(|| callee.part(Kind::Identifier))?
    })
}

/// `|> Mod.f arg ""` can keep only `Mod.f` inside an error spanning
/// `Mod.f arg`. Reparse that whole fragment, not the surrounding broken arm.
pub(crate) fn legacy_pipe_arguments(
    pipe: Node<'_>,
    error: Node<'_>,
    text: &str,
    budget: &Budget,
) -> Option<Vec<At>> {
    let expr = error.parent()?;
    let mut parts = error.children();
    let head = parts.next()?;
    if expr.k() != Kind::BinaryOperators
        || pipe.parent() != Some(expr)
        || pipe.end_position().row != error.end_position().row
        || head.k() != Kind::Variable
        || head.has_error()
        || head.start_byte() != error.start_byte()
        || head.end_byte() == error.end_byte()
        || head.part(Kind::Module).is_none()
        || parts.next().is_some()
    {
        return None;
    }
    let gap = text.get(pipe.end_byte()..error.start_byte())?;
    if !budget.spend(1 + gap.len() + error.byte_range().len()) || !gap.trim().is_empty() {
        return None;
    }
    flat_arguments(error.text(text), error.start_byte(), Kind::Variable)
}

/// The identifier in a recovered `when` arm's `-> Module.value arg ...`.
/// Recovery can put the application in an error before the body, or keep
/// just the callee as the body and wrap the whole branch in an error.
pub fn legacy_branch_callee<'t>(branch: Node<'t>, source: &str) -> Option<Node<'t>> {
    let parent = branch.parent()?;
    let mut parts = branch.children();
    let pattern = parts.next()?;
    let arrow = parts.next()?;
    let head = parts.next()?;
    let variable = head.children().next()?;
    let (matched, error) = match (parent.k(), head.k()) {
        (Kind::Match, Kind::Error) => (parent, head),
        (Kind::Error, Kind::Body)
            if parent.start_byte() == branch.start_byte()
                && head.byte_range() == variable.byte_range() =>
        {
            (parent.parent()?, parent)
        }
        _ => return None,
    };
    let gap = source.get(arrow.end_byte()..variable.start_byte())?;
    let module = variable.part(Kind::Module)?;
    let name = variable.part(Kind::Identifier)?;
    if branch.k() != Kind::MatchBranch
        || matched.k() != Kind::Match
        || matched.part(Kind::MatchWord)?.text(source) != "when"
        || pattern.has_error()
        || arrow.text(source) != "->"
        || !gap.trim_matches([' ', '\t']).is_empty()
        || variable.k() != Kind::Variable
        || variable.has_error()
        || module.start_byte() != variable.start_byte()
        || source.get(module.end_byte()..name.start_byte())? != "."
        || name.end_byte() != variable.end_byte()
        || name.text(source).ends_with('!')
    {
        return None;
    }
    // The grammar drops bare arguments. Require at least one on the same
    // line, inside this error, before any trailing record update.
    let tail = source.get(name.end_byte()..error.end_byte())?;
    let args = tail.split('{').next()?;
    (args.starts_with([' ', '\t'])
        && !args.contains('\n')
        && !args.trim().is_empty()
        && args.split_whitespace().all(|arg| {
            arg.starts_with(char::is_lowercase)
                && arg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && !matches!(arg, "is" | "then" | "else" | "if" | "when" | "and" | "or")
        }))
    .then_some(name)
}

/// An earlier infix expression can swallow a file-level `f = \xs,` in an
/// error, but keep `{ a, b } -> when ...` as its next three operands. Bind
/// only that lambda's parameters, never the enclosing expression's locals.
fn record_parameters(text: &str, matched: Node<'_>, budget: &Budget) -> Option<Vec<BranchLocal>> {
    let expr = matched.parent()?;
    let pos = matched.start_position();
    if expr.k() != Kind::BinaryOperators
        || pos.column == 0
        || matched.part(Kind::MatchWord)?.text(text) != "when"
    {
        return None;
    }
    let mut parts = expr.parts().take_while(|_| budget.spend(1));
    let error = parts.find(|part| part.is_error() && part.end_position().row + 1 == pos.row)?;
    let (record, arrow) = (parts.next()?, parts.next()?);
    if record.k() != Kind::Record
        || record.has_error()
        || arrow.k() != Kind::Operator
        || arrow.text(text) != "->"
        || arrow.end_position().row + 1 != pos.row
        || parts.next()? != matched
    {
        return None;
    }
    let mut head = error.children().take_while(|_| budget.spend(1));
    let name = head.find(|part| {
        part.start_position().column == 0 && part.start_position().row + 1 == pos.row
    })?;
    let (equal, slash, first, comma) = (head.next()?, head.next()?, head.next()?, head.next()?);
    if !budget.spend(matched.end_byte() - name.start_byte())
        || name.k() != Kind::Variable
        || name.part(Kind::Identifier)?.byte_range() != name.byte_range()
        || equal.text(text) != "="
        || slash.text(text) != "\\"
        || comma.text(text) != ","
        || first.k() != Kind::Variable
        || first.has_error()
        || head.next().is_some()
        || !text[name.end_byte()..equal.start_byte()].trim().is_empty()
        || text[slash.end_byte()..comma.start_byte()].trim() != first.text(text)
        || !legacy_lambda_head(&text[equal.start_byte()..matched.end_byte()], true)
        || !text[arrow.end_byte()..matched.start_byte()]
            .trim()
            .is_empty()
    {
        return None;
    }
    let (mut locals, mut names) = pattern_bindings(text, record)?;
    names.insert(first.text(text), locals.len());
    for local in &mut locals {
        local.kind = SymbolKind::Parameter;
    }
    locals.push(BranchLocal {
        name: at(first),
        kind: SymbolKind::Parameter,
        uses: Vec::new(),
    });
    let mut mention = |site| {
        if let Some(&index) = names.get(&text[crate::range(site)]) {
            locals[index].uses.push(site);
        }
    };
    let subject = matched.part(Kind::Tuple)?;
    if subject.has_error() || subject.end_position().row != pos.row {
        return None;
    }
    record_values(subject, text, 0, budget, &mut mention);
    let mut indent = None;
    let arms = matched
        .parts()
        .filter(|part| matches!(part.k(), Kind::MatchBranch | Kind::Error));
    for (i, arm) in arms.enumerate() {
        let here = arm.start_position();
        if here.row != pos.row + i + 1
            || arm.end_position().row != here.row
            || here.column <= pos.column
            || indent
                .replace(here.column)
                .is_some_and(|col| col != here.column)
        {
            break;
        }
        let branch = if arm.is_error() {
            arm.part(Kind::MatchBranch)?
        } else {
            arm
        };
        let pattern = branch.field("pattern")?;
        if pattern.has_error()
            || words(pattern.text(text)).any(|(_, word)| names.contains_key(word))
        {
            continue;
        }
        if !arm.has_error() && pattern.k() == Kind::Wildcard {
            record_values(branch.field("expr")?, text, 0, budget, &mut mention);
            continue;
        }
        // The first error can end before the update, the second can wrap
        // the whole arm. Leave module lookup to the ordinary callee pass.
        let Some(callee) = legacy_branch_callee(branch, text) else {
            continue;
        };
        let start = callee.parent()?.start_byte();
        let Some((call, update)) = text[start..arm.end_byte()].split_once('{') else {
            continue;
        };
        let Some(args) = flat_arguments(call, start, Kind::Variable) else {
            continue;
        };
        for site in args {
            mention(site);
        }
        if let Some((base, _)) = update.split_once('&') {
            let offset = start + call.len() + 1 + base.len() - base.trim_start().len();
            mention((offset as u32, (offset + base.trim().len()) as u32));
        }
    }
    Some(locals)
}

/// A split `Tag x ->` can leave `x -> {} <- M.send` and `x |> await`
/// as separate expressions, sometimes inside one file-level error. Only the
/// bare argument of the immediately indented backpass belongs to this arm.
fn backpass_arm(text: &str, arm: Node<'_>, pipe: Node<'_>, budget: &Budget) -> Option<BranchLocal> {
    let mut rhs = pipe.parts();
    let arg = rhs.next()?;
    if arg.k() != Kind::Variable
        || rhs.next()?.text(text) != "|>"
        || rhs.next()?.k() != Kind::Variable
        || rhs.next().is_some()
        || pipe.has_error()
        || arm.has_error()
        || arm.parent()?.parent()?.k() != Kind::File
        || pipe.parent()?.parent()?.k() != Kind::File
    {
        return None;
    }
    let name = arm.parts().next()?;
    let callee = arm.part(Kind::Prefixed)?.part(Kind::Variable)?;
    let pos = name.start_position();
    let line = name.start_byte() - pos.column;
    let gap = text.get(callee.end_byte()..arg.start_byte())?;
    if name.k() != Kind::Variable
        || callee.part(Kind::Module).is_none()
        || pipe.end_position().row != pos.row + 1
        || !budget.spend(pipe.end_byte() - line)
        || !legacy_operand(name.text(text))
        || name.text(text) != arg.text(text)
        || gap.is_empty()
        || !gap.trim_matches([' ', '\t']).is_empty()
    {
        return None;
    }
    let tag = text.get(line..name.start_byte())?;
    let indent = tag.len() - tag.trim_start().len();
    let (arrow, lhs) = text
        .get(name.end_byte()..callee.start_byte())?
        .split_once('\n')?;
    if !capital_name(tag.trim())
        || arrow.trim() != "->"
        || lhs.len() - lhs.trim_start().len() <= indent
        || lhs.trim() != "{} <-"
        || !budget.spend(1 + line / 16)
    {
        return None;
    }
    let (subject, first) = legacy_when_subject(&text[..line], indent)?;
    if first != indent || !legacy_operand(subject) {
        return None;
    }
    Some(BranchLocal {
        name: at(name),
        kind: SymbolKind::Variable,
        uses: vec![at(arg)],
    })
}

/// A missing delimiter can merge unrelated scopes into one statement. After a parse
/// error, earlier declarations are unreliable until that statement ends. Each pair
/// records a byte offset and the active cutoff there (zero for no cutoff).
pub(crate) fn cuts<'t>(
    text: &str,
    root: Node<'t>,
    budget: &Budget,
    calls: &mut FxHashMap<usize, Vec<At>>,
    mut legacy: Option<(&mut Vec<Node<'t>>, &mut Vec<BranchLocal>)>,
) -> Vec<(u32, u32)> {
    let mut found = Vec::new();
    if !root.has_error() {
        return found;
    }
    // Enclosing statement ends and their most recent error offsets.
    let mut around: Vec<(usize, u32)> = Vec::new();
    let mut previous_infix = None;
    for node in root.descendants() {
        if !budget.spend(1) {
            break;
        }
        let start = node.start_byte();
        while let Some((end, _)) = around.pop_if(|(end, _)| *end <= start) {
            found.push((end as u32, around.last().map_or(0, |(_, before)| *before)));
        }
        let before = around.last().map_or(0, |(_, before)| *before);
        let is_statement = node
            .parent()
            .is_none_or(|around| matches!(around.k(), Kind::File | Kind::Members | Kind::Block));
        // A broken pattern can shadow names in its arm, not the next arm.
        if is_statement || node.k() == Kind::MatchBranch {
            around.push((node.end_byte(), before));
        }
        if let Some((callees, locals)) = &mut legacy {
            match node.k() {
                Kind::Match if node.has_error() => {
                    if let Some(parameters) = record_parameters(text, node, budget) {
                        locals.extend(parameters);
                    }
                }
                Kind::BinaryOperators => {
                    if let Some(arm) = previous_infix.replace(node) {
                        locals.extend(backpass_arm(text, arm, node, budget));
                    }
                }
                Kind::MatchBranch => callees.extend(legacy_branch_callee(node, text)),
                Kind::Annotation => callees.extend(legacy_tuple_callee(node, text)),
                Kind::Error => {
                    if let Some(head) = legacy_parenthesized_callee(node, text) {
                        callees.push(head);
                        if let Some(pipe) = node.part(Kind::BinaryOperators) {
                            callees.extend(legacy_pipe_callees(pipe, text));
                        }
                    }
                }
                _ => {}
            }
        }
        if node.is_error()
            && let Some((_, before)) = around.last_mut()
        {
            if let Some((then, values)) = then_call(text, node, budget) {
                calls.insert(then, values);
                continue;
            }
            if let Some(binding) = node.parent().filter(|part| part.k() == Kind::Value)
                && let Some(block) = binding.parent().filter(|part| part.k() == Kind::Block)
                && let Some(branch) = block.parent().filter(|part| part.k() == Kind::MatchBranch)
                && let Some(matched) = branch.parent()
                && matched
                    .part(Kind::MatchWord)
                    .is_some_and(|word| word.text(text) == "when")
                && let Some(body) = binding.field("body")
                && let Some(values) =
                    binding_call(text, binding.start_byte(), binding.end_byte(), budget)
            {
                calls.insert(body.id(), values);
                continue;
            }
            // The grammar recovers `@` (sometimes with leading indentation)
            // separately in legacy `@Wrapper`. Keep the enclosing scope only
            // for a lone marker adjacent to an unqualified constructor name.
            let after = text.get(node.end_byte()..).unwrap_or_default();
            if node.text(text).trim_start() == "@"
                && after.starts_with(char::is_uppercase)
                && let Some((_, name)) = words(after).next()
                && after.as_bytes().get(name.len()) != Some(&b'.')
            {
                continue;
            }
            *before = start as u32;
            found.push((start as u32, start as u32));
        }
    }
    found
}

fn declared_names<'t>(pattern: Node<'t>, budget: &Budget) -> Vec<Node<'t>> {
    let mut found = Vec::new();
    let mut default_end = 0;
    for part in pattern.descendants() {
        if !budget.spend(1) {
            break;
        }
        if part.start_byte() < default_end {
            continue;
        }
        let is_name = match part.k() {
            // In `{ name ?? fallback } = value`, only `name` is a declaration.
            Kind::Body => {
                default_end = part.end_byte();
                continue;
            }
            Kind::Identifier => part
                .parent()
                .is_some_and(|around| !matches!(around.k(), Kind::Tag)),
            Kind::FieldName => part.parent().is_some_and(|around| {
                around
                    .parts()
                    .nth(1)
                    .is_none_or(|next| next.k() == Kind::DefaultValue)
            }),
            _ => false,
        };
        if is_name {
            found.push(part);
        }
    }
    found
}
