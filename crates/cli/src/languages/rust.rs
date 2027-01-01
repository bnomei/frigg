//! Rust outline symbols, `impl` lookup and `Self` resolution for source-based navigation.

#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use frigg_syntax::{Node, Parser};

use crate::indexer::{SymbolDefinition, SymbolKind, byte_offset_for_line_column};

use super::registry::{
    SymbolLanguage, SymbolReader, node_field_text, node_name_text, parser_for_language,
    parser_for_path,
};

/// Candidate implementation relation found without SCIP precise coverage.
#[derive(Debug, Clone)]
pub(crate) struct ImplementationMatchCandidate<'a> {
    pub(crate) source_symbol: &'a SymbolDefinition,
    pub(crate) symbol: String,
    pub(crate) relation: &'static str,
    pub(crate) fallback_reason: &'static str,
}

/// Parsed Rust query context used to bias navigation toward same-file methods and modules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RustNavigationQueryHint {
    pub(crate) symbol_query: String,
    pub(crate) prefer_same_file: bool,
    pub(crate) prefer_method: bool,
    pub(crate) module_path_segments: Vec<String>,
    pub(crate) enclosing_trait: Option<String>,
    pub(crate) enclosing_impl_type: Option<String>,
}

/// Enclosing trait and impl metadata for one Rust query anchor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RustEnclosingSymbolContext {
    pub(crate) trait_name: Option<String>,
    pub(crate) impl_type: Option<String>,
    pub(crate) impl_trait: Option<String>,
}

/// Test-context flags used to keep navigation and implementation heuristics from over-selecting tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RustSymbolContext {
    pub(crate) inside_test_module: bool,
    pub(crate) inside_cfg_test: bool,
    pub(crate) inside_test_fn: bool,
    /// Set only on otherwise unmarked symbols, and recomputed on each corpus update.
    pub(crate) inherited_module_gate: bool,
}

impl RustSymbolContext {
    pub(crate) fn is_test_context(&self) -> bool {
        self.inside_test_module
            || self.inside_cfg_test
            || self.inside_test_fn
            || self.inherited_module_gate
    }
}

/// Syntactic target of `Self`, with one-based lines and byte columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RustSelf {
    /// Name in the enclosing type, trait or `impl` header.
    Named { line: usize, column: usize },
    /// A macro may rewrite the item. Verify `member` against the indexed type or trait
    /// named `name`, or one of its members.
    InMacro {
        line: usize,
        column: usize,
        name: String,
        member: (usize, usize),
    },
    /// A type without its own declaration, such as `&Dot` or `(Dot, u8)`, with source
    /// positions for a bounded prefix of its type identifiers.
    Undeclared {
        text: String,
        parts: Vec<(usize, usize)>,
        expansion: Option<MacroImpl>,
    },
    /// No reliable target in the unexpanded syntax.
    Unclear,
}

/// Macro calls and member position the index must confirm before trusting an `impl` type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MacroImpl {
    pub(crate) member: (usize, usize),
    pub(crate) calls: Vec<(usize, usize, String)>,
}

/// Kind of Rust implementation relation inferred from an `impl` block signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RustImplementationKind {
    ConcreteTrait,
    BlanketTrait,
    Inherent,
}

/// Indexed Rust impl-block fact used by heuristic implementation and reference fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RustImplementationFact {
    pub(crate) source_symbol_index: usize,
    pub(crate) trait_name: Option<String>,
    pub(crate) self_type: String,
    pub(crate) kind: RustImplementationKind,
}

/// A file-level `mod name;` declaration, independent of which files exist in the snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RustExternalModule {
    pub(crate) source_symbol_index: usize,
    pub(crate) path_attribute: Option<Box<str>>,
}

impl RustExternalModule {
    /// Returns a position in sorted `paths`, not a symbol index. Without a literal
    /// path override, exactly one of `name.rs` and `name/mod.rs` must exist (or `.rt`
    /// equivalents for Rattle).
    pub(crate) fn target(&self, symbols: &[SymbolDefinition], paths: &[PathBuf]) -> Option<usize> {
        let symbol = &symbols[self.source_symbol_index];
        let parent = symbol.path.parent()?;
        // Overrides only veto inference: a literal alias can share the named file,
        // and a conditional override can still use the default file.
        if let Some(attr) = &self.path_attribute
            && let Some(value) = attr.strip_prefix("path")
        {
            let path = value.trim_start().strip_prefix('=')?.trim();
            return paths
                .binary_search(&parent.join(path.strip_prefix('"')?.strip_suffix('"')?))
                .ok();
        }
        let mut base = parent.to_path_buf();
        let stem = symbol.path.file_stem()?.to_str()?;
        if !matches!(stem, "lib" | "main" | "mod") {
            base.push(stem);
        }
        base.push(symbol.name.trim_start_matches("r#"));
        let extension = symbol.path.extension()?;
        paths
            .binary_search(&base.with_extension(extension))
            .ok()
            .xor(
                paths
                    .binary_search(&base.join("mod").with_extension(extension))
                    .ok(),
            )
    }
}

/// Rust source analysis attached to indexed symbols for navigation fallback.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RustIndexedSourceAnalysis {
    pub(crate) symbol_contexts_by_index: Vec<(usize, RustSymbolContext)>,
    pub(crate) external_modules: Vec<RustExternalModule>,
    pub(crate) implementation_facts: Vec<RustImplementationFact>,
}

/// Test-only Rust analysis keyed by stable symbol id (production uses index-keyed analysis).
#[cfg(test)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RustSourceAnalysis {
    pub(crate) symbol_contexts_by_stable_id:
        BTreeMap<crate::indexer::StableSymbolId, RustSymbolContext>,
    pub(crate) implementation_facts: Vec<RustImplementationFact>,
}

pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    let reader: SymbolReader = match kind {
        "mod_item" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Module, name))
        }
        "struct_item" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Struct, name))
        }
        "enum_item" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Enum, name))
        }
        "enum_variant" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::EnumCase, name))
        }
        "trait_item" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Trait, name))
        }
        "type_item" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::TypeAlias, name))
        }
        "const_item" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Const, name))
        }
        "static_item" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Static, name))
        }
        "function_item" | "function_signature_item" => |source, node| {
            let kind = if rust_has_ancestor_kind(node, &["impl_item", "trait_item"]) {
                SymbolKind::Method
            } else {
                SymbolKind::Function
            };
            node_name_text(node, source).map(|name| (kind, name))
        },
        "impl_item" => |source, node| {
            let implemented_type = node_field_text(node, source, "type");
            let implemented_trait = node_field_text(node, source, "trait");
            let name = match (implemented_trait, implemented_type) {
                (Some(trait_name), Some(type_name)) => format!("impl {trait_name} for {type_name}"),
                (None, Some(type_name)) => format!("impl {type_name}"),
                _ => "impl".to_string(),
            };
            Some((SymbolKind::Impl, name))
        },
        _ => return None,
    };
    Some(reader)
}

pub(crate) fn parse_impl_signature(symbol_name: &str) -> Option<(Option<&str>, &str)> {
    let body = symbol_name.strip_prefix("impl ")?;
    if let Some((implemented_trait, implementing_type)) = body.split_once(" for ") {
        let implemented_trait = implemented_trait.trim();
        let implementing_type = implementing_type.trim();
        if implemented_trait.is_empty() || implementing_type.is_empty() {
            return None;
        }
        return Some((Some(implemented_trait), implementing_type));
    }
    let implementing_type = body.trim();
    if implementing_type.is_empty() {
        return None;
    }
    Some((None, implementing_type))
}

pub(crate) fn source_suffix_looks_like_call(mut suffix: &str) -> bool {
    /// Bound lookahead per name to avoid quadratic scans of unclosed type argument lists.
    const TYPE_ARGUMENTS_BYTES: usize = 4096;
    suffix = suffix.trim_start_matches([' ', '\t']);
    suffix = suffix.trim_start_matches(|ch: char| ch.is_ascii_alphanumeric() || ch == '_');
    suffix = suffix.trim_start_matches([' ', '\t']);
    if suffix.starts_with('(') {
        return true;
    }
    if !suffix.starts_with("::") {
        return false;
    }

    suffix = suffix[2..].trim_start_matches([' ', '\t']);
    if !suffix.starts_with('<') {
        return false;
    }

    let mut depth = 0usize;
    let mut end_index = None;
    for (index, ch) in suffix
        .char_indices()
        .take_while(|(index, _)| *index < TYPE_ARGUMENTS_BYTES)
    {
        match ch {
            '<' => depth = depth.saturating_add(1),
            '>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end_index = Some(index + ch.len_utf8());
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(end_index) = end_index else {
        return false;
    };
    suffix[end_index..]
        .trim_start_matches([' ', '\t'])
        .starts_with('(')
}

pub(crate) fn heuristic_implementation_candidates<'a>(
    target_symbol: &'a SymbolDefinition,
    symbols: &'a [SymbolDefinition],
) -> Vec<ImplementationMatchCandidate<'a>> {
    let target_name = target_symbol.name.trim();
    if target_name.is_empty() {
        return Vec::new();
    }

    let mut matches = Vec::new();
    for symbol in symbols {
        if symbol.kind != SymbolKind::Impl || symbol.language != target_symbol.language {
            continue;
        }

        let impl_symbol_name = symbol.name.trim();
        if impl_symbol_name.is_empty() {
            continue;
        }

        let mut relation = "implementation";
        let matched_display_name = if let Some((implemented_trait, implementing_type)) =
            parse_impl_signature(impl_symbol_name)
        {
            if let Some(implemented_trait) = implemented_trait {
                if implemented_trait.eq_ignore_ascii_case(target_name) {
                    relation = "implements";
                    implementing_type.to_owned()
                } else if implementing_type.eq_ignore_ascii_case(target_name) {
                    impl_symbol_name.to_owned()
                } else {
                    continue;
                }
            } else if implementing_type.eq_ignore_ascii_case(target_name) {
                impl_symbol_name.to_owned()
            } else {
                continue;
            }
        } else {
            continue;
        };

        matches.push(ImplementationMatchCandidate {
            source_symbol: symbol,
            symbol: matched_display_name,
            relation,
            fallback_reason: "precise_absent",
        });
    }

    matches
}

#[cfg(test)]
pub(crate) fn analyze_source(source: &str, symbols: &[SymbolDefinition]) -> RustSourceAnalysis {
    let symbol_indices = (0..symbols.len()).collect::<Vec<_>>();
    let indexed = analyze_indexed_source(source, symbols, &symbol_indices);
    let symbol_contexts_by_stable_id = indexed
        .symbol_contexts_by_index
        .into_iter()
        .filter_map(|(index, context)| symbols.get(index).map(|symbol| (symbol.stable_id, context)))
        .collect();

    RustSourceAnalysis {
        symbol_contexts_by_stable_id,
        implementation_facts: indexed.implementation_facts,
    }
}

/// Derives test gates, external modules and impl facts for one file. Indices must
/// refer to symbols extracted from these source bytes and remain corpus-relative.
pub(crate) fn analyze_indexed_source(
    source: &str,
    symbols: &[SymbolDefinition],
    symbol_indices: &[usize],
) -> RustIndexedSourceAnalysis {
    #[derive(Clone, Copy)]
    struct IndexedSymbolEntry {
        index: usize,
        start: usize,
        end: usize,
    }

    #[derive(Clone, Copy)]
    struct ContextStackEntry {
        start: usize,
        end: usize,
        context: RustSymbolContext,
    }

    let mut entries = Vec::with_capacity(symbol_indices.len());
    let mut implementation_facts = Vec::new();
    for &symbol_index in symbol_indices {
        let Some(symbol) = symbols.get(symbol_index) else {
            continue;
        };
        entries.push(IndexedSymbolEntry {
            index: symbol_index,
            start: symbol.span.start_byte,
            end: symbol.span.end_byte,
        });
        if symbol.kind == SymbolKind::Impl
            && let Some(fact) = rust_implementation_fact_for_symbol(source, symbol, symbol_index)
        {
            implementation_facts.push(fact);
        }
    }
    entries.sort_by(|left, right| {
        left.start
            .cmp(&right.start)
            .then(right.end.cmp(&left.end))
            .then(left.index.cmp(&right.index))
    });

    let (file_gate, module_gates) = entries
        .first()
        .and_then(|entry| rust_inner_test_gates(source, symbols[entry.index].language))
        .unwrap_or_default();
    let file_context = RustSymbolContext {
        inside_cfg_test: file_gate,
        ..RustSymbolContext::default()
    };
    let mut stack = Vec::<ContextStackEntry>::new();
    let mut symbol_contexts_by_index = Vec::new();
    let mut external_modules = Vec::new();
    let mut gap_start = 0;
    for entry in entries {
        while let Some(ancestor) = stack.last() {
            if ancestor.start <= entry.start && ancestor.end >= entry.end {
                break;
            }
            gap_start = ancestor.end;
            stack.pop();
        }

        // Rust outer attributes precede the item span. Never scan a sibling or the
        // item's body: a test-only member must not mark its enclosing impl or module.
        let leading = source.get(gap_start..entry.start).unwrap_or_default();
        gap_start = entry.start;
        let symbol = &symbols[entry.index];
        let (own, path_attribute) = rust_symbol_self_context(leading, symbol);
        if stack.is_empty()
            && symbol.kind == SymbolKind::Module
            && source_for_symbol_span(source, symbol).ends_with(';')
        {
            external_modules.push(RustExternalModule {
                source_symbol_index: entry.index,
                path_attribute: path_attribute.map(Into::into),
            });
        }
        let module_gate = symbol.kind == SymbolKind::Module && module_gates.contains(&entry.start);
        let mut context = stack.last().map_or(file_context, |entry| entry.context);
        context.inside_test_module |= own.inside_test_module || module_gate;
        context.inside_cfg_test |= own.inside_cfg_test || module_gate;
        context.inside_test_fn |= own.inside_test_fn;
        if context.is_test_context() {
            symbol_contexts_by_index.push((entry.index, context));
        }
        stack.push(ContextStackEntry {
            start: entry.start,
            end: entry.end,
            context,
        });
    }

    RustIndexedSourceAnalysis {
        symbol_contexts_by_index,
        external_modules,
        implementation_facts,
    }
}

pub(crate) fn implementation_candidates_from_facts<'a>(
    target_symbol: &'a SymbolDefinition,
    symbols: &'a [SymbolDefinition],
    facts: &'a [RustImplementationFact],
) -> Vec<ImplementationMatchCandidate<'a>> {
    let target_name = target_symbol.name.trim();
    if target_name.is_empty() {
        return Vec::new();
    }

    let mut matches = Vec::new();
    let target_is_trait = target_symbol.kind == SymbolKind::Trait;

    for fact in facts {
        let Some(source_symbol) = symbols.get(fact.source_symbol_index) else {
            continue;
        };
        if source_symbol.language != target_symbol.language {
            continue;
        }

        if target_is_trait {
            let Some(implemented_trait) = fact.trait_name.as_deref() else {
                continue;
            };
            if !implemented_trait.eq_ignore_ascii_case(target_name) {
                continue;
            }

            matches.push(ImplementationMatchCandidate {
                source_symbol,
                symbol: fact.self_type.clone(),
                relation: match fact.kind {
                    RustImplementationKind::ConcreteTrait => "implements",
                    RustImplementationKind::BlanketTrait => "implements_blanket",
                    RustImplementationKind::Inherent => "implements",
                },
                fallback_reason: "precise_absent_rust_impl_index",
            });
            continue;
        }

        if !rust_type_matches_target(&fact.self_type, target_name) {
            continue;
        }

        matches.push(ImplementationMatchCandidate {
            source_symbol,
            symbol: source_symbol.name.clone(),
            relation: match fact.kind {
                RustImplementationKind::ConcreteTrait => "implementation",
                RustImplementationKind::BlanketTrait => "implementation_blanket",
                RustImplementationKind::Inherent => "inherent_impl",
            },
            fallback_reason: "precise_absent_rust_impl_index",
        });
    }

    matches
}

/// Infers a navigation hint at a one-based line and byte column. Rattle shares the
/// Rust lookup rules only for program identifiers, not proof text.
pub(crate) fn navigation_query_hint_from_source(
    path: &Path,
    source: &str,
    line: usize,
    column: usize,
) -> Option<RustNavigationQueryHint> {
    let language = SymbolLanguage::from_path(path)?;
    let mut parser = parser_for_path(language, path).ok()?;
    let tree = parser.parse(source)?;
    let offset = byte_offset_for_line_column(source, line, column)?;
    let focus = rust_focus_node_for_offset(tree.root_node(), offset);
    if language == SymbolLanguage::Rattle && !super::rattle::is_program_name(focus) {
        return None;
    }

    let mut ancestors = Vec::new();
    let mut cursor = Some(focus);
    while let Some(node) = cursor {
        ancestors.push(node);
        cursor = node.parent();
    }

    let mut hint = rust_use_query_hint_from_focus(focus, source);
    if hint.is_none() {
        for node in &ancestors {
            if let Some(candidate) = rust_location_query_hint_for_node(*node, focus, source) {
                hint = Some(candidate);
                break;
            }
        }
    }

    let mut hint = hint?;
    for node in &ancestors {
        match node.kind() {
            "trait_item" if hint.enclosing_trait.is_none() => {
                hint.enclosing_trait = node_name_text(*node, source);
            }
            "impl_item" if hint.enclosing_impl_type.is_none() => {
                hint.enclosing_impl_type = node_field_text(*node, source, "type");
                if hint.enclosing_trait.is_none() {
                    hint.enclosing_trait = node_field_text(*node, source, "trait");
                }
            }
            _ => {}
        }
    }

    Some(hint)
}

/// One-based byte column and spelling of a visible field or a simple `let` binding.
pub(crate) fn name_after_keyword<'a>(
    path: &Path,
    source: &'a str,
    line: usize,
    column: usize,
) -> Option<(usize, &'a str)> {
    let offset = byte_offset_for_line_column(source, line, column)?;
    let tree = parser_for_path(SymbolLanguage::from_path(path)?, path)
        .ok()?
        .parse(source)?;
    // Look inside the keyword, not at the inclusive end of a preceding comment.
    let keyword = rust_focus_node_for_offset(tree.root_node(), offset + 1);
    if keyword.start_byte() != offset {
        return None;
    }
    let parent = keyword.parent()?;
    let name = match (keyword.kind(), parent.kind()) {
        ("pub", "visibility_modifier") => {
            let field = parent.parent()?;
            if field.kind() != "field_declaration" || field.has_error() {
                return None;
            }
            field.child_by_field_name("name")?
        }
        ("let", "let_declaration") if !parent.has_error() => {
            let binding = parent.child_by_field_name("pattern")?;
            (binding.kind() == "identifier").then_some(binding)?
        }
        _ => return None,
    };
    let start = name.start_position();
    (start.row + 1 == line).then_some((start.column + 1, name.utf8_text(source.as_bytes()).ok()?))
}

/// Returns `None` if no `Self` token can be located, `Unclear` if its target is uncertain.
pub(crate) fn self_at(path: &Path, source: &str, line: usize, column: usize) -> Option<RustSelf> {
    const WORD: &str = "Self";
    let offset = byte_offset_for_line_column(source, line, column)?;
    let near = source.as_bytes().get(offset.saturating_sub(WORD.len())..)?;
    let mut words = near.windows(WORD.len()).take(WORD.len() + 1);
    words.find(|word| *word == WORD.as_bytes())?;
    let mut parser = parser_for_path(SymbolLanguage::from_path(path)?, path).ok()?;
    let tree = parser.parse(source)?;
    let word = rust_focus_node_for_offset(tree.root_node(), offset);
    let is_name = matches!(word.kind(), "identifier" | "type_identifier");
    if !is_name || word.utf8_text(source.as_bytes()) != Ok(WORD) {
        return None;
    }
    let found = rust_self_in_items(&mut parser, word, source, &mut Vec::new());
    Some(found.unwrap_or(RustSelf::Unclear))
}

/// Recognizes single-rule macros that forward `$i:item` or `$($i:item)*` intact.
/// A member symbol alone cannot distinguish `(Dot, u8)` from `(other::Dot, u8)`
/// because the index shortens paths.
pub(crate) fn whole_item_macro<'a>(
    path: &Path,
    source: &'a str,
    line: usize,
    column: usize,
) -> Option<&'a str> {
    let offset = byte_offset_for_line_column(source, line, column)?;
    let tree = parser_for_path(SymbolLanguage::from_path(path)?, path)
        .ok()?
        .parse(source)?;
    let name = rust_focus_node_for_offset(tree.root_node(), offset);
    let definition = name.parent()?;
    if definition.kind() != "macro_definition"
        || definition.has_error()
        || definition.child_by_field_name("name")?.start_byte() != offset
    {
        return None;
    }
    let mut rules = definition
        .named_children()
        .filter(|node| node.kind() == "macro_rule");
    let rule = rules.next()?;
    let pattern = rule.child_by_field_name("left")?;
    let mut output = rule.child_by_field_name("right")?;
    if rules.next().is_some() || pattern.children().count() != 3 {
        return None;
    }
    let mut binding = pattern.named_children().next()?;
    if binding.kind() == "token_repetition_pattern" && binding.children().count() == 5 {
        binding = binding.named_children().next()?;
        output = output
            .named_children()
            .find(|child| child.kind() == "token_repetition")?;
    }
    if binding.kind() != "token_binding_pattern"
        || node_field_text(binding, source, "type")? != "item"
    {
        return None;
    }
    // Attributes such as `#[cfg(...)]` may precede the item. A use inside another
    // macro call or `stringify!` does not count.
    let item = binding
        .child_by_field_name("name")?
        .utf8_text(source.as_bytes())
        .ok()?;
    output.named_children().find(|child| {
        child.kind() == "metavariable" && child.utf8_text(source.as_bytes()) == Ok(item)
    })?;
    name.utf8_text(source.as_bytes()).ok()
}

/// The type in a member symbol. Frigg writes ``impl#[`Play for Dot<T>`]play().``,
/// rust-analyzer writes ``impl#[`Dot<T>`][Play]play().``.
pub(crate) fn impl_type_of_member(symbol: &str) -> Option<&str> {
    let (_, head) = symbol.rsplit_once("impl#[")?;
    let head = match head.strip_prefix('`') {
        Some(quoted) => quoted.split_once("`]")?.0,
        None => head.split_once(']')?.0,
    };
    head.rsplit(" for ").next()
}

/// Whether the outer type in an `impl` has this name.
pub(crate) fn is_member_of_type(symbol: &str, name: &str) -> bool {
    let own_type = impl_type_of_member(symbol);
    // Ignore type arguments and disambiguators for duplicate `impl` headers.
    let path = own_type.and_then(|own_type| own_type.split(['<', '[']).next());
    path.and_then(|path| path.rsplit("::").next()) == Some(name)
}

/// Each enclosing macro requires another parse of its arguments.
const MAX_MACROS_AROUND_SELF: usize = 3;

/// Bound follow-up lookups even for arbitrarily large compound types.
const MAX_PARTS_OF_TYPE: usize = 8;

/// `None` allows lookup to continue outside a macro that contains no enclosing item.
fn rust_self_in_items(
    parser: &mut Parser,
    word: Node<'_>,
    source: &str,
    calls: &mut Vec<(usize, usize, String)>,
) -> Option<RustSelf> {
    let mut around = word;
    // Nested token trees overlap. Scan only the prefix not yet checked for items.
    let mut seen = word.start_byte();
    let mut is_after_item = false;
    let mut is_in_macro = !calls.is_empty();
    let mut member = None;
    let place_of = |name: Node<'_>| {
        let start = name.start_position();
        (start.row + 1, start.column + 1)
    };
    let head = loop {
        let inside = around;
        around = around.parent()?;
        match around.kind() {
            "impl_item" => break around.child_by_field_name("type"),
            "trait_item" | "struct_item" | "enum_item" | "union_item" => {
                member = around.child_by_field_name("name");
                break member;
            }
            "declaration_list" => member = inside.child_by_field_name("name"),
            // A macro definition can introduce its own type.
            "macro_definition" | "ERROR" => return Some(RustSelf::Unclear),
            "token_tree" => {
                let before = source.get(around.start_byte()..seen)?;
                seen = around.start_byte();
                let mut words = before.split(|letter: char| !letter.is_alphanumeric());
                is_after_item |= words
                    .any(|word| matches!(word, "impl" | "trait" | "struct" | "enum" | "union"));
            }
            "macro_invocation" if is_after_item => {
                let path = around.child_by_field_name("macro")?;
                let name = path.child_by_field_name("name").unwrap_or(path);
                let called = name.utf8_text(source.as_bytes()).ok()?;
                if called.ends_with("bitflags") {
                    is_in_macro = true;
                    member = bitflags_around(inside, word);
                    break member;
                }
                if calls.len() == MAX_MACROS_AROUND_SELF {
                    return Some(RustSelf::Unclear);
                }
                // Reparse forwarded items such as those in `cfg_rt!`, but reject custom syntax.
                let items = blank_before(source, inside.start_byte() + 1, inside.end_byte() - 1)?;
                let tree = parser.parse(&items)?;
                if tree.root_node().has_error() {
                    return Some(RustSelf::Unclear);
                }
                let word = rust_focus_node_for_offset(tree.root_node(), word.start_byte() + 1);
                let (line, column) = place_of(name);
                calls.push((line, column, called.to_owned()));
                let found = rust_self_in_items(parser, word, &items, calls);
                calls.pop();
                if found.is_some() {
                    return found;
                }
                is_after_item = false;
            }
            _ => {}
        }
    };
    // Reject a circular target when `Self` occurs in the `impl` type itself.
    let mut name = head.filter(|head| !head.byte_range().contains(&word.start_byte()));
    while let Some(outer) = name {
        name = match outer.kind() {
            "generic_type" => outer.child_by_field_name("type"),
            // `(Dot)` is `Dot`, but `(Dot,)` is a tuple.
            "tuple_type" if outer.children().all(|part| part.kind() != ",") => {
                outer.named_children().find(|part| !part.is_extra())
            }
            _ => break,
        };
    }
    if let Some(path) = name.filter(|name| name.kind() == "scoped_type_identifier") {
        name = path.child_by_field_name("name");
    }
    let found = name.and_then(|name| {
        let (line, column) = place_of(name);
        match name.kind() {
            "type_identifier" | "primitive_type" | "identifier" => {}
            "array_type" | "bounded_type" | "dynamic_type" | "function_type" | "never_type"
            | "pointer_type" | "reference_type" | "tuple_type" | "unit_type" => {
                let expansion = if is_in_macro {
                    Some(MacroImpl {
                        member: place_of(member?),
                        calls: calls.clone(),
                    })
                } else {
                    None
                };
                let names = name
                    .descendants()
                    .filter(|part| part.kind() == "type_identifier");
                return Some(RustSelf::Undeclared {
                    text: name.utf8_text(source.as_bytes()).ok()?.to_owned(),
                    parts: names.take(MAX_PARTS_OF_TYPE).map(place_of).collect(),
                    expansion,
                });
            }
            _ => return None,
        }
        if !is_in_macro {
            return Some(RustSelf::Named { line, column });
        }
        Some(RustSelf::InMacro {
            line,
            column,
            name: name.utf8_text(source.as_bytes()).ok()?.to_owned(),
            member: place_of(member?),
        })
    });
    Some(found.unwrap_or(RustSelf::Unclear))
}

/// Finds the enclosing `bitflags!` type in forms such as `struct Name: u8 { const A = 1; }`.
fn bitflags_around<'t>(arguments: Node<'t>, word: Node<'_>) -> Option<Node<'t>> {
    let mut name = None;
    let mut tokens = arguments
        .children()
        .take_while(|token| token.end_byte() <= word.start_byte());
    while let Some(token) = tokens.next() {
        if matches!(token.kind(), "struct" | "impl") {
            name = tokens.next();
        }
    }
    name
}

/// Masks the prefix before `start` to preserve byte offsets and line numbers on reparse.
fn blank_before(source: &str, start: usize, end: usize) -> Option<String> {
    let mut text = String::with_capacity(end);
    let blank = |letter| if letter == b'\n' { '\n' } else { ' ' };
    text.extend(source.as_bytes().get(..start)?.iter().copied().map(blank));
    text.push_str(source.get(start..end)?);
    Some(text)
}

pub(crate) fn relative_path_module_segments(relative_path: &str) -> Vec<String> {
    let path = Path::new(relative_path);
    let mut segments = path
        .iter()
        .map(|segment| segment.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    if segments.is_empty() {
        return segments;
    }

    if matches!(
        segments.first().map(String::as_str),
        Some("src" | "tests" | "examples" | "benches")
    ) {
        segments.remove(0);
    }

    let Some(file_name) = segments.pop() else {
        return segments;
    };
    let stem = Path::new(&file_name)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    if !stem.is_empty() && !matches!(stem, "lib" | "main" | "mod") {
        segments.push(stem.to_owned());
    }
    segments
}

pub(crate) fn enclosing_symbol_context(
    symbol: &SymbolDefinition,
    symbols: &[SymbolDefinition],
) -> RustEnclosingSymbolContext {
    let mut trait_name = None;
    let mut impl_type = None;
    let mut impl_trait = None;
    let mut best_trait_span = usize::MAX;
    let mut best_impl_span = usize::MAX;

    for candidate in symbols {
        if candidate.path != symbol.path {
            continue;
        }
        if candidate.span.start_byte > symbol.span.start_byte
            || candidate.span.end_byte < symbol.span.end_byte
        {
            continue;
        }
        let span_len = candidate
            .span
            .end_byte
            .saturating_sub(candidate.span.start_byte);
        match candidate.kind {
            SymbolKind::Trait if span_len < best_trait_span => {
                best_trait_span = span_len;
                trait_name = Some(candidate.name.clone());
            }
            SymbolKind::Impl if span_len < best_impl_span => {
                best_impl_span = span_len;
                if let Some((implemented_trait, implementing_type)) =
                    parse_impl_signature(candidate.name.as_str())
                {
                    impl_type = Some(implementing_type.to_owned());
                    impl_trait = implemented_trait.map(str::to_owned);
                }
            }
            _ => {}
        }
    }

    RustEnclosingSymbolContext {
        trait_name,
        impl_type,
        impl_trait,
    }
}

fn rust_location_query_hint_for_node(
    node: Node<'_>,
    focus: Node<'_>,
    source: &str,
) -> Option<RustNavigationQueryHint> {
    match node.kind() {
        "field_expression" if focus.kind() == "field_identifier" => {
            let field = node.child_by_field_name("field")?;
            let symbol_query = rust_node_text(field, source)?;
            Some(RustNavigationQueryHint {
                symbol_query,
                prefer_same_file: true,
                prefer_method: true,
                module_path_segments: Vec::new(),
                enclosing_trait: None,
                enclosing_impl_type: None,
            })
        }
        "scoped_identifier" => {
            let segments = rust_path_segments(node, source)?;
            let symbol_query = segments.last()?.clone();
            let first = segments.first().map(String::as_str);
            let mut hint = RustNavigationQueryHint {
                symbol_query,
                prefer_same_file: matches!(first, Some("self" | "super" | "Self")),
                prefer_method: false,
                module_path_segments: Vec::new(),
                enclosing_trait: None,
                enclosing_impl_type: None,
            };
            if segments.len() > 1 {
                let prefix = &segments[..segments.len() - 1];
                if matches!(first, Some("crate" | "self" | "super")) {
                    hint.module_path_segments = prefix
                        .iter()
                        .filter(|segment| !matches!(segment.as_str(), "crate" | "self" | "super"))
                        .cloned()
                        .collect();
                } else if prefix
                    .first()
                    .and_then(|segment| segment.chars().next())
                    .is_some_and(|ch| ch.is_ascii_uppercase())
                {
                    hint.prefer_method = true;
                    hint.enclosing_impl_type = prefix.first().cloned();
                } else {
                    hint.module_path_segments = prefix.to_vec();
                }
            }
            Some(hint)
        }
        "mod_item" => node_name_text(node, source).map(|symbol_query| RustNavigationQueryHint {
            module_path_segments: vec![symbol_query.clone()],
            symbol_query,
            prefer_same_file: false,
            prefer_method: false,
            enclosing_trait: None,
            enclosing_impl_type: None,
        }),
        "identifier" | "type_identifier" | "field_identifier" => {
            rust_node_text(node, source).map(|symbol_query| RustNavigationQueryHint {
                symbol_query,
                prefer_same_file: true,
                prefer_method: node.kind() == "field_identifier",
                module_path_segments: Vec::new(),
                enclosing_trait: None,
                enclosing_impl_type: None,
            })
        }
        _ => None,
    }
}

fn rust_use_query_hint_from_focus(
    focus: Node<'_>,
    source: &str,
) -> Option<RustNavigationQueryHint> {
    let mut current = Some(focus);
    let mut segments: Option<Vec<String>> = None;
    let mut saw_use_declaration = false;

    while let Some(node) = current {
        match node.kind() {
            "use_declaration" => {
                saw_use_declaration = true;
                break;
            }
            "use_as_clause" => {
                segments = node
                    .child_by_field_name("path")
                    .and_then(|path| rust_path_segments(path, source));
            }
            "scoped_identifier" if segments.as_ref().is_none_or(|existing| existing.len() <= 1) => {
                segments = rust_path_segments(node, source);
            }
            "identifier" | "type_identifier" | "crate" | "self" | "super" if segments.is_none() => {
                segments = rust_node_text(node, source).map(|value| vec![value]);
            }
            "scoped_use_list" => {
                if let Some(prefix) = node
                    .child_by_field_name("path")
                    .and_then(|path| rust_path_segments(path, source))
                    && let Some(existing) = segments.as_mut()
                    && !existing.starts_with(prefix.as_slice())
                {
                    let mut merged = prefix;
                    merged.extend(existing.iter().cloned());
                    *existing = merged;
                }
            }
            _ => {}
        }
        current = node.parent();
    }

    if !saw_use_declaration {
        return None;
    }
    let segments = segments?;
    let symbol_query = segments
        .last()
        .filter(|segment| !matches!(segment.as_str(), "crate" | "self" | "super"))?
        .clone();
    let module_path_segments = segments[..segments.len().saturating_sub(1)]
        .iter()
        .filter(|segment| !matches!(segment.as_str(), "crate" | "self" | "super"))
        .cloned()
        .collect::<Vec<_>>();
    Some(RustNavigationQueryHint {
        symbol_query,
        prefer_same_file: false,
        prefer_method: false,
        module_path_segments,
        enclosing_trait: None,
        enclosing_impl_type: None,
    })
}

fn rust_path_segments(node: Node<'_>, source: &str) -> Option<Vec<String>> {
    match node.kind() {
        "scoped_identifier" => {
            let mut segments = node
                .child_by_field_name("path")
                .and_then(|path| rust_path_segments(path, source))
                .unwrap_or_default();
            let name = node.child_by_field_name("name")?;
            segments.push(rust_node_text(name, source)?);
            Some(segments)
        }
        "use_as_clause" => node
            .child_by_field_name("path")
            .and_then(|path| rust_path_segments(path, source)),
        "identifier" | "type_identifier" | "field_identifier" | "crate" | "self" | "super" => {
            rust_node_text(node, source).map(|value| vec![value])
        }
        _ => None,
    }
}

fn rust_node_text(node: Node<'_>, source: &str) -> Option<String> {
    node.utf8_text(source.as_bytes())
        .ok()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Unlike structural inspection, cursor lookup also accepts the position just
/// after a token. At a shared boundary the first named child wins.
fn rust_focus_node_for_offset(root: Node<'_>, offset: usize) -> Node<'_> {
    let mut current = root;
    loop {
        let mut next_named = None;
        let mut next_any = None;
        for child in current.children() {
            if child.start_byte() > offset || child.end_byte() < offset {
                continue;
            }
            if next_any.is_none() {
                next_any = Some(child);
            }
            if child.is_named() {
                next_named = Some(child);
                break;
            }
        }
        let Some(next) = next_named.or(next_any) else {
            break;
        };
        if next == current {
            break;
        }
        current = next;
    }
    current
}

/// Inner attributes gate their entire file or inline module, not the next item.
/// Check only the opening attributes of each scope, never strings or macro bodies.
fn rust_inner_test_gates(
    source: &str,
    language: SymbolLanguage,
) -> Option<(bool, BTreeSet<usize>)> {
    // Reparse only files with a possible support gate, not every file with a cfg_attr.
    if !source
        .split("#![")
        .skip(1)
        .filter_map(|tail| tail.split_once(']'))
        .any(|(attr, _)| rust_support_cfg(attr.trim(), None))
    {
        return None;
    }
    let tree = parser_for_language(language).ok()?.parse(source)?;
    let gated = |scope: Node<'_>| {
        scope
            .named_children()
            .filter(|node| !node.is_extra() && node.kind() != "shebang")
            .take_while(|node| node.kind() == "inner_attribute_item")
            .filter_map(|node| {
                node.named_children()
                    .find(|part| part.kind() == "attribute")
            })
            .any(|attr| rust_support_cfg(&source[attr.byte_range()], None))
    };
    let root = tree.root_node();
    let modules = root
        .descendants()
        .filter(|node| {
            node.kind() == "mod_item" && node.child_by_field_name("body").is_some_and(gated)
        })
        .map(|node| node.start_byte())
        .collect();
    Some((gated(root), modules))
}

fn rust_cfg_arguments<'a>(attr: &'a str, name: &str) -> Option<&'a str> {
    let args = attr
        .strip_prefix(name)?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?
        .trim();
    Some(args.strip_suffix(',').unwrap_or(args).trim_end())
}

fn rust_support_cfg(attr: &str, module: Option<&str>) -> bool {
    let Some(condition) = rust_cfg_arguments(attr, "cfg") else {
        return false;
    };
    // A feature prefix alone says nothing about runtime use. Require an explicit
    // `test` alternative and the matching test module (Cargo hyphens become `_`).
    let any = rust_cfg_arguments(condition, "any");
    let test_feature = module
        .filter(|name| name.starts_with("test_"))
        .filter(|_| any.is_some_and(|terms| terms.split(',').any(|term| term.trim() == "test")))
        .map(|name| format!("\"{}\"", name.replace('_', "-")));
    // A single production alternative makes `any` a possible runtime gate.
    let support_only = |term: &str| {
        matches!(term, "test" | "fuzzing")
            || term.split_once('=').is_some_and(|(key, value)| {
                let value = value.trim_start();
                key.trim_end() == "feature"
                    && (value == "\"testing\"" || Some(value) == test_feature.as_deref())
            })
    };
    if let Some(terms) = any {
        terms.split(',').all(|term| support_only(term.trim()))
    } else {
        support_only(condition)
    }
}

fn rust_symbol_self_context<'a>(
    leading: &'a str,
    symbol: &SymbolDefinition,
) -> (RustSymbolContext, Option<&'a str>) {
    let module = (symbol.kind == SymbolKind::Module).then_some(symbol.name.as_str());
    let mut cfg_test = false;
    let mut test = false;
    let mut path_attribute = None;
    // A gap can still include unindexed items such as `use` declarations. Only
    // adjacent outer attributes belong to this item.
    let mut rest = leading.trim_start();
    while let Some(first) = rest.chars().next() {
        if let Some((attr, tail)) = rest.strip_prefix("#[").and_then(|s| s.split_once(']')) {
            let attr = attr.trim();
            cfg_test |= rust_support_cfg(attr, module);
            if module.is_some()
                && (attr.starts_with("path")
                    || (attr.starts_with("cfg_attr") && attr.contains("path")))
            {
                path_attribute = Some(attr);
            }
            test |= attr.starts_with("test") || attr.ends_with("::test");
            rest = tail;
        } else if rest.starts_with("//") {
            rest = rest.split_once('\n').map_or("", |(_, tail)| tail);
        } else if let Some((_, tail)) = rest.strip_prefix("/*").and_then(|s| s.split_once("*/")) {
            rest = tail;
        } else {
            cfg_test = false;
            test = false;
            path_attribute = None;
            rest = rest[first.len_utf8()..].trim_start_matches(|c| c != '#' && c != '/');
        }
        rest = rest.trim_start();
    }
    let name = symbol.name.as_str();
    let context = RustSymbolContext {
        inside_test_module: symbol.kind == SymbolKind::Module
            && (cfg_test || name == "tests" || name.ends_with("_tests")),
        inside_cfg_test: cfg_test,
        inside_test_fn: matches!(symbol.kind, SymbolKind::Function | SymbolKind::Method)
            && (test || name.starts_with("test_") || name.ends_with("_test")),
        ..RustSymbolContext::default()
    };
    (context, path_attribute)
}

fn rust_implementation_fact_for_symbol(
    source: &str,
    symbol: &SymbolDefinition,
    source_symbol_index: usize,
) -> Option<RustImplementationFact> {
    let (trait_name, self_type) = parse_impl_signature(symbol.name.as_str())?;
    let header = rust_impl_header(source_for_symbol_span(source, symbol));
    let kind = if trait_name.is_none() {
        RustImplementationKind::Inherent
    } else {
        let generic_params = rust_impl_generic_parameters(header);
        if self_type_mentions_generic_params(self_type, &generic_params) {
            RustImplementationKind::BlanketTrait
        } else {
            RustImplementationKind::ConcreteTrait
        }
    };

    Some(RustImplementationFact {
        source_symbol_index,
        trait_name: trait_name.map(str::to_owned),
        self_type: self_type.to_owned(),
        kind,
    })
}

fn source_for_symbol_span<'a>(source: &'a str, symbol: &SymbolDefinition) -> &'a str {
    let start = symbol.span.start_byte.min(source.len());
    let end = symbol.span.end_byte.min(source.len());
    if start >= end {
        return "";
    }
    source.get(start..end).unwrap_or("")
}

fn rust_impl_header(snippet: &str) -> &str {
    snippet.split('{').next().unwrap_or(snippet).trim()
}

fn rust_impl_generic_parameters(header: &str) -> BTreeSet<String> {
    let mut generics = BTreeSet::new();
    let Some(after_impl) = header.strip_prefix("impl") else {
        return generics;
    };
    let after_impl = after_impl.trim_start();
    if !after_impl.starts_with('<') {
        return generics;
    }

    let mut depth = 0usize;
    let mut body = String::new();
    for ch in after_impl.chars() {
        match ch {
            '<' => {
                depth = depth.saturating_add(1);
                if depth > 1 {
                    body.push(ch);
                }
            }
            '>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
                body.push(ch);
            }
            _ if depth > 0 => body.push(ch),
            _ => break,
        }
    }

    let mut token = String::new();
    for ch in body.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            token.push(ch);
            continue;
        }
        rust_push_generic_param_token(&mut generics, &mut token);
    }
    rust_push_generic_param_token(&mut generics, &mut token);
    generics
}

fn rust_push_generic_param_token(generics: &mut BTreeSet<String>, token: &mut String) {
    if token
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_uppercase())
    {
        generics.insert(token.clone());
    }
    token.clear();
}

fn self_type_mentions_generic_params(self_type: &str, generic_params: &BTreeSet<String>) -> bool {
    if generic_params.is_empty() {
        return false;
    }
    let mut token = String::new();
    for ch in self_type.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            token.push(ch);
            continue;
        }
        if generic_params.contains(&token) {
            return true;
        }
        token.clear();
    }
    generic_params.contains(&token)
}

fn rust_type_matches_target(self_type: &str, target_name: &str) -> bool {
    let normalized = self_type
        .split("::")
        .last()
        .unwrap_or(self_type)
        .split('<')
        .next()
        .unwrap_or(self_type)
        .trim();
    normalized.eq_ignore_ascii_case(target_name)
}

fn rust_has_ancestor_kind(node: Node<'_>, expected_kinds: &[&str]) -> bool {
    let mut cursor = node.parent();
    while let Some(parent) = cursor {
        if expected_kinds.iter().any(|kind| *kind == parent.kind()) {
            return true;
        }
        cursor = parent.parent();
    }
    false
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::languages::SymbolLanguage;

    use super::{
        ImplementationMatchCandidate, RustEnclosingSymbolContext, RustImplementationFact,
        RustImplementationKind, RustSelf, analyze_source, enclosing_symbol_context,
        heuristic_implementation_candidates, implementation_candidates_from_facts,
        is_member_of_type, navigation_query_hint_from_source, parse_impl_signature,
        relative_path_module_segments, self_at, source_suffix_looks_like_call,
    };
    use crate::indexer::{SourceSpan, SymbolDefinition, SymbolKind};

    #[test]
    fn rust_outline_keeps_each_enum_variant_declaration() {
        let source = "enum State {\n\
                          ResizingBounds,\n\
                          Moving(u32),\n\
                          Dragging { axis: bool },\n\
                      }\n\
                      enum Other { ResizingBounds = 1 }\n\
                      fn state() -> State { State::ResizingBounds }";
        let symbols = crate::indexer::extract_symbols_from_source(
            SymbolLanguage::Rust,
            Path::new("src/state.rs"),
            source,
        )
        .expect("rust source should extract symbols");
        let variants = symbols
            .iter()
            .filter(|symbol| symbol.kind == SymbolKind::EnumCase)
            .collect::<Vec<_>>();
        assert_eq!(
            variants
                .iter()
                .map(|symbol| (symbol.name.as_str(), symbol.line))
                .collect::<Vec<_>>(),
            [
                ("ResizingBounds", 2),
                ("Moving", 3),
                ("Dragging", 4),
                ("ResizingBounds", 6),
            ]
        );
        assert_ne!(variants[0].stable_id, variants[3].stable_id);
    }

    #[test]
    fn parse_impl_signature_handles_trait_and_inherent_impls() {
        assert_eq!(
            parse_impl_signature("impl Display for App"),
            Some((Some("Display"), "App"))
        );
        assert_eq!(parse_impl_signature("impl App"), Some((None, "App")));
        assert_eq!(parse_impl_signature("impl "), None);
    }

    #[test]
    fn rust_call_suffix_detection_accepts_direct_and_turbofish_calls() {
        assert!(source_suffix_looks_like_call("(arg)"));
        assert!(source_suffix_looks_like_call("::<T>(arg)"));
        assert!(source_suffix_looks_like_call("::<Vec<String>>(arg)"));
        assert!(!source_suffix_looks_like_call("::<Vec<String>"));
        assert!(!source_suffix_looks_like_call("::VALUE"));
    }

    #[test]
    fn heuristic_implementation_candidates_match_trait_and_inherent_impls() {
        let target_trait = symbol("Display", SymbolKind::Trait, 10);
        let target_type = symbol("App", SymbolKind::Struct, 11);
        let trait_impl = symbol("impl Display for App", SymbolKind::Impl, 20);
        let inherent_impl = symbol("impl App", SymbolKind::Impl, 21);
        let unrelated_impl = symbol("impl Debug for Other", SymbolKind::Impl, 22);

        let trait_symbols = [
            trait_impl.clone(),
            inherent_impl.clone(),
            unrelated_impl.clone(),
        ];
        let trait_matches = heuristic_implementation_candidates(&target_trait, &trait_symbols);
        assert_eq!(trait_matches.len(), 1);
        assert_match(
            &trait_matches[0],
            &trait_impl,
            "App",
            "implements",
            "precise_absent",
        );

        let type_symbols = [trait_impl.clone(), inherent_impl.clone(), unrelated_impl];
        let type_matches = heuristic_implementation_candidates(&target_type, &type_symbols);
        assert_eq!(type_matches.len(), 2);
        assert_match(
            &type_matches[0],
            &trait_impl,
            "impl Display for App",
            "implementation",
            "precise_absent",
        );
        assert_match(
            &type_matches[1],
            &inherent_impl,
            "impl App",
            "implementation",
            "precise_absent",
        );
    }

    #[test]
    fn rust_source_analysis_marks_test_context_and_blanket_impls() {
        let source = "pub trait Service {}\n\
                      pub struct App;\n\
                      impl<T> Service for Wrapper<T> {}\n\
                      #[cfg(test)] mod tests {\n\
                          fn helper() {}\n\
                      }\n";
        let symbols = crate::indexer::extract_symbols_from_source(
            SymbolLanguage::Rust,
            Path::new("src/lib.rs"),
            source,
        )
        .expect("rust source should extract symbols");
        let analysis = analyze_source(source, &symbols);
        let tests_module = symbols
            .iter()
            .find(|symbol| symbol.kind == SymbolKind::Module && symbol.name == "tests")
            .expect("tests module symbol");
        let helper = symbols
            .iter()
            .find(|symbol| symbol.kind == SymbolKind::Function && symbol.name == "helper")
            .expect("helper symbol");
        let impl_fact = analysis
            .implementation_facts
            .iter()
            .find(|fact| fact.trait_name.as_deref() == Some("Service"))
            .expect("trait impl fact");

        assert!(
            analysis
                .symbol_contexts_by_stable_id
                .get(&helper.stable_id)
                .expect("helper context")
                .is_test_context()
        );
        assert!(
            analysis
                .symbol_contexts_by_stable_id
                .get(&tests_module.stable_id)
                .expect("tests module context")
                .inside_cfg_test
        );
        assert_eq!(impl_fact.self_type, "Wrapper<T>");
        assert_eq!(impl_fact.kind, RustImplementationKind::BlanketTrait);
    }

    #[test]
    fn rust_inner_file_gate_covers_helpers_after_imports_and_other_items() {
        let source = r#"#![cfg(any(test, fuzzing, feature = "testing"))]
            //! Helpers for lint rules.
            use std::cell::Cell;
            pub fn set_max_iterations(max: usize) {}
            pub(crate) fn max_iterations() -> usize { 10 }
            pub fn test_contents() {}
        "#;
        let symbols = crate::indexer::extract_symbols_from_source(
            SymbolLanguage::Rust,
            Path::new("src/helpers.rs"),
            source,
        )
        .expect("rust source should extract symbols");
        let analysis = analyze_source(source, &symbols);
        assert_eq!(symbols.len(), 3);
        for symbol in &symbols {
            let context = analysis.symbol_contexts_by_stable_id[&symbol.stable_id];
            assert!(context.inside_cfg_test, "{}", symbol.name);
            assert_eq!(context.inside_test_fn, symbol.name == "test_contents");
        }
    }

    #[test]
    fn rust_inner_module_gates_only_cover_their_own_support_scopes() {
        let source = r##"#![cfg(any(test, feature = "runtime"))]
            // #![cfg(test)]
            const ATTR: &str = "#![cfg(test)]";
            mod outer {
                fn before() {}
                pub mod helpers {
                    //! Module documentation.
                    #![allow(dead_code)]
                    #![cfg(any(test, fuzzing, feature="testing",))]
                    fn first() {}
                    mod nested { fn second() {} }
                }
                fn after() {}
            }
            mod mixed { #![cfg(any(test, unix))] fn run() {} }
            mod inverse { #![cfg(not(test))] fn build() {} }
            mod conditional { #![cfg_attr(test, cfg(test))] fn start() {} }
            mod unit { #![cfg(test)] }
            mod fuzz { #![cfg(fuzzing)] }
            mod fixtures { #![cfg(feature = "testing")] }
            #[cfg(any(test, fuzzing, feature = "testing"))]
            pub mod test;
            #[cfg(any(test, feature = "runtime"))]
            pub mod production;
            #[cfg(test)] fn only_this_item() {}
            fn neighbor() {}
        "##;
        let symbols = crate::indexer::extract_symbols_from_source(
            SymbolLanguage::Rust,
            Path::new("src/lib.rs"),
            source,
        )
        .expect("rust source should extract symbols");
        let analysis = analyze_source(source, &symbols);
        let support = symbols
            .iter()
            .filter(|symbol| {
                analysis
                    .symbol_contexts_by_stable_id
                    .contains_key(&symbol.stable_id)
            })
            .map(|symbol| symbol.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            support,
            [
                "helpers",
                "first",
                "nested",
                "second",
                "unit",
                "fuzz",
                "fixtures",
                "test",
                "only_this_item"
            ]
        );
    }

    #[test]
    fn rust_impl_index_candidates_distinguish_blanket_and_inherent_impls() {
        let target_trait = symbol("Service", SymbolKind::Trait, 1);
        let target_type = symbol("Wrapper", SymbolKind::Struct, 2);
        let blanket_impl = symbol("impl Service for Wrapper<T>", SymbolKind::Impl, 8);
        let inherent_impl = symbol("impl Wrapper<T>", SymbolKind::Impl, 12);
        let facts = vec![
            RustImplementationFact {
                source_symbol_index: 0,
                trait_name: Some("Service".to_owned()),
                self_type: "Wrapper<T>".to_owned(),
                kind: RustImplementationKind::BlanketTrait,
            },
            RustImplementationFact {
                source_symbol_index: 1,
                trait_name: None,
                self_type: "Wrapper<T>".to_owned(),
                kind: RustImplementationKind::Inherent,
            },
        ];
        let symbols = vec![blanket_impl.clone(), inherent_impl.clone()];

        let trait_matches = implementation_candidates_from_facts(&target_trait, &symbols, &facts);
        assert_eq!(trait_matches.len(), 1);
        assert_match(
            &trait_matches[0],
            &blanket_impl,
            "Wrapper<T>",
            "implements_blanket",
            "precise_absent_rust_impl_index",
        );

        let type_matches = implementation_candidates_from_facts(&target_type, &symbols, &facts);
        assert_eq!(type_matches.len(), 2);
        assert_match(
            &type_matches[0],
            &blanket_impl,
            "impl Service for Wrapper<T>",
            "implementation_blanket",
            "precise_absent_rust_impl_index",
        );
        assert_match(
            &type_matches[1],
            &inherent_impl,
            "impl Wrapper<T>",
            "inherent_impl",
            "precise_absent_rust_impl_index",
        );
    }

    #[test]
    fn rust_navigation_query_hint_prefers_underlying_import_path_over_alias() {
        let source = "pub use crate::worker::helper as local_helper;\nfn local_helper() {}\n";
        let hint = navigation_query_hint_from_source(Path::new("src/lib.rs"), source, 1, 35)
            .expect("rust import alias should produce a navigation hint");
        assert_eq!(hint.symbol_query, "helper");
        assert_eq!(hint.module_path_segments, vec!["worker"]);
        assert!(!hint.prefer_same_file);
    }

    /// `«»` marks the `Self` target; no marker means the target is unclear.
    #[test]
    fn self_stands_for_the_type_or_trait_around_it() {
        for marked in [
            "impl «Dot» { fn new() -> Self { Dot } }",
            "impl Play for shapes::«Pair»<u8> { fn play(&self) -> Option<Self> { None } }",
            "impl<T> Play for «T» { fn play(&self) -> Self { todo!() } }",
            "trait «Play»: Sized { fn play(&self) -> Self; }",
            "struct «Node» { next: Option<Box<Self>> }",
            "impl Dot { fn new() { impl «Pair» { fn of() -> Self { todo!() } } } }",
            "impl «Dot» { fn new() { assert_eq!(1, size_of::<Self>()); } }",
            "impl Play for («Dot»<u8>) { fn play(&self) -> Self { todo!() } }",
            "impl Play for &Self { fn play(&self) {} }",
            "impl Play for sound!(Dot) { fn play(&self) -> Self { todo!() } }",
            "macro_rules! new { ($t:ident) => { impl $t { fn new() -> Self { $t } } }; }",
            "impl «Dot» { fn new() { items! { struct Pair; Self::pair(); } } }",
            "impl From<Dot> for «u8» { fn from(dot: Dot) -> Self { 0 } }",
            "items! { struct Flags: u8 { const ALL = Self::ONE; } }",
            "quote! { impl #name { fn new() -> Self { todo!() } } }",
        ] {
            let start = marked.find('«');
            let source = marked.replace(['«', '»'], "");
            let expected = start.map_or(RustSelf::Unclear, |start| RustSelf::Named {
                line: 1,
                column: start + 1,
            });
            let column = source.find("Self").expect("it has `Self`") + 1;
            for column in [column, column + 2, column + 4] {
                let found = self_at(Path::new("src/lib.rs"), &source, 1, column);
                assert_eq!(found.as_ref(), Some(&expected), "{marked}");
            }
        }
        for source in ["// Self", "fn run() { \"Self\" }", "impl Selfish {}"] {
            let column = source.find("Self").expect("it has the letters") + 1;
            assert_eq!(self_at(Path::new("src/lib.rs"), source, 1, column), None);
        }
    }

    /// `‹›` marks type identifiers within the compound type.
    #[test]
    fn self_can_stand_for_a_type_that_nothing_declares() {
        for (head, own_type) in [
            ("Play for &'a ‹Dot›", "&'a Dot"),
            (
                "Play for (shapes::‹Pair›<‹Dot›>, u8)",
                "(shapes::Pair<Dot>, u8)",
            ),
            ("Play for (‹Dot›,)", "(Dot,)"),
            ("Play for ()", "()"),
            ("Play for [‹Dot›]", "[Dot]"),
            ("Play for [‹Dot›; 3]", "[Dot; 3]"),
            ("Play for (((&‹Dot›)))", "&Dot"),
            ("Play for *const ‹Dot›", "*const Dot"),
            ("Play for fn(‹Dot›) -> u8", "fn(Dot) -> u8"),
            ("dyn ‹Play›", "dyn Play"),
            ("dyn ‹Play› + 'static", "dyn Play + 'static"),
        ] {
            let marked = format!("impl {head} {{ fn play(&self) -> Self {{ todo!() }} }}");
            let starts = marked.match_indices('‹').enumerate();
            let mark_length = '‹'.len_utf8() + '›'.len_utf8();
            let parts = starts.map(|(number, (start, _))| (1, start - number * mark_length + 1));
            let expected = RustSelf::Undeclared {
                text: own_type.to_owned(),
                parts: parts.collect(),
                expansion: None,
            };
            let source = marked.replace(['‹', '›'], "");
            let column = source.find("Self").expect("it has `Self`") + 1;
            let found = self_at(Path::new("src/lib.rs"), &source, 1, column);
            assert_eq!(found, Some(expected), "{marked}");
        }
    }

    /// `‹›` marks the member used to verify the expansion when it differs from the type.
    #[test]
    fn self_in_a_macro_depends_on_what_the_macro_makes() {
        for (marked, name) in [
            (
                "items! { impl «Dot»<u8> { fn ‹new›() -> Self { Dot } } }",
                "Dot",
            ),
            (
                "a! { b! { trait Play {} impl Play for «Dot» { type ‹Next› = Self; } } }",
                "Dot",
            ),
            (
                "impl Dot { fn new() { items! { impl «Pair» { fn ‹of›() -> Self {} } } } }",
                "Pair",
            ),
            (
                "items! { trait «Play» { fn play(&self) -> Self; } }",
                "Play",
            ),
            (
                "bitflags! { struct A: u8 { const X = 1; } struct «B»: u8 { const Y = Self::X; } }",
                "B",
            ),
        ] {
            let place = |mark: char| {
                let others = ['«', '»', '‹', '›']
                    .into_iter()
                    .filter(|other| *other != mark);
                let text = marked.replace(&others.collect::<Vec<_>>()[..], "");
                text.find(mark).map(|start| start + 1)
            };
            let source = marked.replace(['«', '»', '‹', '›'], "");
            let head = place('«').expect("it has a name");
            let expected = RustSelf::InMacro {
                line: 1,
                column: head,
                name: name.to_owned(),
                member: (1, place('‹').unwrap_or(head)),
            };
            let column = source.find("Self").expect("it has `Self`") + 1;
            let found = self_at(Path::new("src/lib.rs"), &source, 1, column);
            assert_eq!(found, Some(expected), "{marked}");
        }
    }

    #[test]
    fn the_symbol_of_a_member_names_its_type() {
        for (symbol, is_in_dot) in [
            ("frigg rust app . lib/impl#[Dot]new().", true),
            ("frigg rust app . lib/impl#[`Dot[1]`]new().", true),
            (
                "frigg rust app . lib/impl#[`Play for shapes::Dot<T>`]Next#",
                true,
            ),
            (
                "rust-analyzer cargo app 0.1.0 impl#[`Dot<T>`][Play]play().",
                true,
            ),
            ("frigg rust app . lib/impl#[`Play for &Dot`]play().", false),
            (
                "frigg rust app . lib/impl#[`Play for Wrap<Dot>`]play().",
                false,
            ),
            ("frigg rust app . lib/impl#[`Dot for Pair`]play().", false),
            ("frigg rust app . lib/Dot#play().", false),
        ] {
            assert_eq!(is_member_of_type(symbol, "Dot"), is_in_dot, "{symbol}");
        }
    }

    #[test]
    fn rust_navigation_query_hint_prefers_methods_for_field_calls() {
        let call_line = "    fn call(&self) { self.render(); }\n";
        let source = format!("impl App {{\n    fn render(&self) {{}}\n{call_line}}}\n");
        let hint = navigation_query_hint_from_source(
            Path::new("src/lib.rs"),
            &source,
            3,
            call_line.rfind("render").expect("method token present") + 1,
        )
        .expect("field method call should produce a navigation hint");
        assert_eq!(hint.symbol_query, "render");
        assert!(hint.prefer_method);
        assert!(hint.prefer_same_file);
        assert_eq!(hint.enclosing_impl_type.as_deref(), Some("App"));
    }

    #[test]
    fn rust_relative_path_module_segments_ignore_runtime_roots_and_mod_files() {
        assert_eq!(
            relative_path_module_segments("src/worker/mod.rs"),
            vec!["worker"]
        );
        assert_eq!(
            relative_path_module_segments("src/worker/helpers.rs"),
            vec!["worker", "helpers"]
        );
        assert_eq!(
            relative_path_module_segments("src/lib.rs"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn rust_enclosing_symbol_context_finds_trait_and_impl_containers() {
        let method = SymbolDefinition {
            stable_id: blake3::hash(b"method").into(),
            language: SymbolLanguage::Rust,
            kind: SymbolKind::Method,
            name: "render".to_owned(),
            path: Path::new("src/lib.rs").into(),
            line: 12,
            span: SourceSpan {
                start_byte: 120,
                end_byte: 160,
                start_line: 12,
                start_column: 1,
                end_line: 14,
                end_column: 1,
            },
        };
        let symbols = vec![
            SymbolDefinition {
                stable_id: blake3::hash(b"trait").into(),
                language: SymbolLanguage::Rust,
                kind: SymbolKind::Trait,
                name: "Renderer".to_owned(),
                path: Path::new("src/lib.rs").into(),
                line: 1,
                span: SourceSpan {
                    start_byte: 0,
                    end_byte: 240,
                    start_line: 1,
                    start_column: 1,
                    end_line: 20,
                    end_column: 1,
                },
            },
            SymbolDefinition {
                stable_id: blake3::hash(b"impl").into(),
                language: SymbolLanguage::Rust,
                kind: SymbolKind::Impl,
                name: "impl Renderer for App".to_owned(),
                path: Path::new("src/lib.rs").into(),
                line: 10,
                span: SourceSpan {
                    start_byte: 100,
                    end_byte: 220,
                    start_line: 10,
                    start_column: 1,
                    end_line: 18,
                    end_column: 1,
                },
            },
            method.clone(),
        ];

        let context = enclosing_symbol_context(&method, &symbols);
        assert_eq!(
            context,
            RustEnclosingSymbolContext {
                trait_name: Some("Renderer".to_owned()),
                impl_type: Some("App".to_owned()),
                impl_trait: Some("Renderer".to_owned()),
            }
        );
    }

    fn assert_match(
        candidate: &ImplementationMatchCandidate<'_>,
        source_symbol: &SymbolDefinition,
        symbol: &str,
        relation: &str,
        fallback_reason: &str,
    ) {
        assert_eq!(candidate.source_symbol, source_symbol);
        assert_eq!(candidate.symbol, symbol);
        assert_eq!(candidate.relation, relation);
        assert_eq!(candidate.fallback_reason, fallback_reason);
    }

    fn symbol(name: &str, kind: SymbolKind, line: usize) -> SymbolDefinition {
        SymbolDefinition {
            stable_id: blake3::hash(format!("{name}:{line}").as_bytes()).into(),
            language: SymbolLanguage::Rust,
            kind,
            name: name.to_owned(),
            path: Path::new("src/lib.rs").into(),
            line,
            span: SourceSpan {
                start_byte: 0,
                end_byte: 0,
                start_line: line,
                start_column: 1,
                end_line: line,
                end_column: 1,
            },
        }
    }
}
