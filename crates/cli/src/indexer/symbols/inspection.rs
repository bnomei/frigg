//! Structural queries, syntax-tree inspection, and generated follow-up suggestions.
//!
//! Runs capture-based structural searches and emits low-noise follow-up query hints that MCP
//! structural tools and indexer diagnostics can replay without re-parsing sources.

use super::syntax::{Captured, StructuralQuery, SyntaxNode, SyntaxQuery, SyntaxTree};
use super::*;
use crate::domain::model::{
    GeneratedStructuralFollowUp, GeneratedStructuralFollowUpBasis,
    GeneratedStructuralFollowUpConfidence, GeneratedStructuralFollowUpStrategy,
    GeneratedStructuralSearchParams,
};
use smallvec::SmallVec;

const GENERATED_STRUCTURAL_CAPTURE_NAME: &str = "match";
const GENERATED_STRUCTURAL_MAX_SUGGESTIONS: usize = 3;
const LOW_SIGNAL_STRUCTURAL_NODE_KINDS: &[&str] = &[
    "source_file",
    "program",
    "chunk",
    "block",
    "expression_statement",
    "statement_block",
    "declaration_list",
    "body",
    "arguments",
    "argument_list",
    "parameter_list",
    "parameters",
    "formal_parameters",
    "visibility_modifier",
    "identifier",
    "property_identifier",
    "field_identifier",
    "type_identifier",
    "name",
    "comment",
    "string",
    "string_literal",
    "integer",
    "float",
    "number",
    "ERROR",
];

/// The file that generated follow-up suggestions name.
pub(crate) struct StructuralFollowUpContext<'a> {
    pub(crate) display_path: &'a str,
    pub(crate) repository_id: &'a str,
}

/// What a structural search wants from each file.
pub(crate) struct StructuralSearch<'a> {
    pub(crate) query: &'a StructuralQuery,
    pub(crate) result_mode: StructuralQueryResultMode,
    /// The capture that stands for a match, where the match has it.
    pub(crate) primary_capture: Option<&'a str>,
}

/// The first rows of a file, in the order of the file.
#[derive(Default)]
pub(crate) struct StructuralFileRows {
    pub(crate) rows: Vec<StructuralQueryMatch>,
    pub(crate) counts: StructuralRowCounts,
}

/// How many rows a file has in all.
#[derive(Default)]
pub(crate) struct StructuralRowCounts {
    pub(crate) rows: usize,
    pub(crate) captures: usize,
    pub(crate) rows_with_several_captures: usize,
}

/// A row before its texts are read. A broad query finds millions, and a page shows a hundred.
struct FoundRow {
    /// Where the captures of the row start in [`FoundRows::captures`].
    first_capture: usize,
    capture_count: u32,
    /// The capture that stands for the row.
    anchor: Captured,
    anchor_selection: StructuralQueryAnchorSelection,
}

/// All rows of a file.
struct FoundRows<'a> {
    tree: &'a SyntaxTree,
    query: &'a SyntaxQuery,
    source: &'a str,
    captures: Vec<Captured>,
    rows: Vec<FoundRow>,
}

impl<'a> FoundRows<'a> {
    fn range(&self, capture: Captured) -> (usize, usize) {
        let range = self.tree.node(capture.node).byte_range();
        (range.start, range.end)
    }

    /// The text of a captured node. A node without one is no result.
    fn excerpt(&self, capture: Captured) -> Option<&'a str> {
        let (start, end) = self.range(capture);
        let excerpt = self.source.get(start..end)?.trim();
        (!excerpt.is_empty()).then_some(excerpt)
    }

    fn captures_of(&self, row: &FoundRow) -> &[Captured] {
        &self.captures[row.first_capture..][..row.capture_count as usize]
    }

    fn add_capture(&mut self, capture: Captured) {
        if self.excerpt(capture).is_some() {
            self.captures.push(capture);
            self.rows.push(FoundRow {
                first_capture: self.captures.len() - 1,
                capture_count: 1,
                anchor: capture,
                anchor_selection: StructuralQueryAnchorSelection::CaptureRow,
            });
        }
    }

    fn add_match(&mut self, captures: &[Captured], primary_capture: Option<&str>) {
        let first_capture = self.captures.len();
        for &capture in captures {
            if self.excerpt(capture).is_some() {
                self.captures.push(capture);
            }
        }
        if self.captures.len() == first_capture {
            return;
        }
        let (tree, query) = (self.tree, self.query);
        let captures = &mut self.captures[first_capture..];
        captures.sort_by_key(|capture| {
            let range = tree.node(capture.node).byte_range();
            (range.start, range.end, query.capture_name(capture.name))
        });
        let (anchor, anchor_selection) =
            select_structural_anchor(tree, query, captures, primary_capture);
        self.rows.push(FoundRow {
            first_capture,
            capture_count: captures.len() as u32,
            anchor,
            anchor_selection,
        });
    }

    /// Whether two rows look the same. Their captures can be other nodes with the same text.
    fn is_same_row(&self, left: &FoundRow, right: &FoundRow) -> bool {
        let is_same = |left: Captured, right: Captured| {
            left.name == right.name && self.range(left) == self.range(right)
        };
        is_same(left.anchor, right.anchor)
            && left.anchor_selection == right.anchor_selection
            && left.capture_count == right.capture_count
            && std::iter::zip(self.captures_of(left), self.captures_of(right))
                .all(|(&left, &right)| is_same(left, right))
    }
}

/// Inspects the syntax-tree neighborhood around one byte offset in source.
pub fn inspect_syntax_tree_in_source(
    language: SymbolLanguage,
    path: &Path,
    source: &str,
    line: Option<usize>,
    column: Option<usize>,
    max_ancestors: usize,
    max_children: usize,
) -> FriggResult<SyntaxTreeInspection> {
    inspect_syntax_tree_internal(
        language,
        path,
        source,
        line,
        column,
        max_ancestors,
        max_children,
        None,
    )
    .map(|(inspection, _)| inspection)
}

#[allow(clippy::too_many_arguments)]
/// Inspects a syntax-tree neighborhood and proposes follow-up structural searches.
pub fn inspect_syntax_tree_with_follow_up_in_source(
    language: SymbolLanguage,
    path: &Path,
    display_path: &str,
    source: &str,
    line: Option<usize>,
    column: Option<usize>,
    max_ancestors: usize,
    max_children: usize,
    repository_id: &str,
) -> FriggResult<(SyntaxTreeInspection, Vec<GeneratedStructuralFollowUp>)> {
    inspect_syntax_tree_internal(
        language,
        path,
        source,
        line,
        column,
        max_ancestors,
        max_children,
        Some(StructuralFollowUpContext {
            display_path,
            repository_id,
        }),
    )
}

/// Test helper: build structural follow-up queries from a focus node and its ancestors.
#[cfg(test)]
pub fn generated_follow_up_structural_for_focus(
    language: SymbolLanguage,
    repository_id: &str,
    display_path: &str,
    focus: &SyntaxTreeInspectionNode,
    ancestors: &[SyntaxTreeInspectionNode],
) -> Vec<GeneratedStructuralFollowUp> {
    let raw_focus_kind = focus.kind.as_str();
    let focus_kind = if is_useful_named_kind(raw_focus_kind) {
        Some(raw_focus_kind)
    } else {
        ancestors
            .iter()
            .map(|node| node.kind.as_str())
            .find(|kind| is_useful_named_kind(kind))
    };
    let Some(focus_kind) = focus_kind else {
        return Vec::new();
    };
    let ancestor_kind = ancestors
        .iter()
        .map(|node| node.kind.as_str())
        .filter(|kind| is_useful_named_kind(kind))
        .find(|kind| *kind != focus_kind);
    structural_follow_up_queries_for_kinds(
        language,
        display_path,
        repository_id,
        raw_focus_kind,
        focus_kind,
        ancestor_kind,
    )
}

/// A parsed file for which structural searches are suggested.
pub(crate) struct StructuralFollowUpFile {
    language: SymbolLanguage,
    source: String,
    tree: SyntaxTree,
}

impl StructuralFollowUpFile {
    pub(crate) fn parse(
        language: SymbolLanguage,
        path: &Path,
        source: String,
    ) -> FriggResult<Self> {
        let tree = SyntaxTree::parse(language, path, &source, "structural follow-up synthesis")?;
        Ok(Self {
            language,
            source,
            tree,
        })
    }

    /// The suggestions for one location, none if it is outside the file.
    pub(crate) fn suggestions_at(
        &self,
        display_path: &str,
        line: usize,
        column: usize,
        repository_id: &str,
    ) -> Vec<GeneratedStructuralFollowUp> {
        let Some(offset) = byte_offset_for_line_column(&self.source, line, column) else {
            return Vec::new();
        };
        structural_follow_up_queries_for_node(
            self.language,
            display_path,
            repository_id,
            focus_node_for_offset(self.tree.root(), offset),
        )
    }
}

/// Runs a structural query on a file. It counts all rows and returns the first `max_rows`. With a
/// context, they suggest further searches.
pub(crate) fn search_structural_in_source(
    search: &StructuralSearch<'_>,
    language: SymbolLanguage,
    path: &Path,
    source: &str,
    max_rows: usize,
    follow_up_context: Option<&StructuralFollowUpContext<'_>>,
) -> FriggResult<StructuralFileRows> {
    let query = search.query.compiled_for(language, path)?;
    if !query.can_match(source) {
        return Ok(StructuralFileRows::default());
    }
    let tree = SyntaxTree::parse(language, path, source, "structural search")?;
    let mut found = FoundRows {
        tree: &tree,
        query: &query,
        source,
        captures: Vec::new(),
        rows: Vec::new(),
    };
    match search.result_mode {
        StructuralQueryResultMode::Captures => {
            query.visit_captures(&tree, source, |capture| found.add_capture(capture))?;
        }
        StructuralQueryResultMode::Matches => {
            query.visit_matches(&tree, source, |captures| {
                found.add_match(captures, search.primary_capture);
            })?;
        }
    }
    let follow_ups = |row: &FoundRow| {
        follow_up_context.map_or_else(Vec::new, |context| {
            structural_follow_up_queries_for_node(
                language,
                context.display_path,
                context.repository_id,
                tree.node(row.anchor.node),
            )
        })
    };
    let mut rows = std::mem::take(&mut found.rows);
    rows.sort_by_key(|row| found.range(row.anchor));
    rows.dedup_by(|row, before| {
        found.is_same_row(row, before)
            && (row.anchor.node == before.anchor.node || follow_ups(row) == follow_ups(before))
    });
    let counts = StructuralRowCounts {
        rows: rows.len(),
        captures: rows.iter().map(|row| row.capture_count as usize).sum(),
        rows_with_several_captures: rows.iter().filter(|row| row.capture_count > 1).count(),
    };
    rows.truncate(max_rows);
    let item = |capture: Captured| StructuralQueryCapture {
        name: query.capture_name(capture.name).to_owned(),
        span: tree.node(capture.node).span(),
        excerpt: found.excerpt(capture).unwrap_or_default().to_owned(),
    };
    let rows = rows
        .iter()
        .map(|row| {
            let anchor = item(row.anchor);
            StructuralQueryMatch {
                span: anchor.span,
                excerpt: anchor.excerpt,
                anchor_capture_name: Some(anchor.name),
                anchor_selection: row.anchor_selection,
                captures: found.captures_of(row).iter().copied().map(item).collect(),
                follow_up_structural: follow_ups(row),
            }
        })
        .collect();
    Ok(StructuralFileRows { rows, counts })
}

#[allow(clippy::too_many_arguments)]
fn inspect_syntax_tree_internal(
    language: SymbolLanguage,
    path: &Path,
    source: &str,
    line: Option<usize>,
    column: Option<usize>,
    max_ancestors: usize,
    max_children: usize,
    follow_up_context: Option<StructuralFollowUpContext<'_>>,
) -> FriggResult<(SyntaxTreeInspection, Vec<GeneratedStructuralFollowUp>)> {
    validate_syntax_tree_inspection_request(line, column)?;

    let tree = SyntaxTree::parse(language, path, source, "syntax inspection")?;
    let root = tree.root();
    let (raw_focus_node, focus_node) = match (line, column) {
        (Some(line), Some(column)) => {
            let offset = byte_offset_for_line_column(source, line, column).ok_or_else(|| {
                FriggError::InvalidInput(format!(
                    "location {line}:{column} is outside file {}",
                    path.display()
                ))
            })?;
            let raw_focus = focus_node_for_offset(root, offset);
            let normalized_focus = first_useful_named_node(raw_focus).unwrap_or(raw_focus);
            (Some(raw_focus), normalized_focus)
        }
        _ => (None, root),
    };

    let inspection = build_syntax_tree_inspection(
        language,
        source,
        focus_node,
        raw_focus_node,
        max_ancestors,
        max_children,
    );
    let follow_up_structural = follow_up_context
        .map(|context| {
            structural_follow_up_queries_for_node(
                language,
                context.display_path,
                context.repository_id,
                raw_focus_node.unwrap_or(focus_node),
            )
        })
        .unwrap_or_default();
    Ok((inspection, follow_up_structural))
}

fn validate_syntax_tree_inspection_request(
    line: Option<usize>,
    column: Option<usize>,
) -> FriggResult<()> {
    if line == Some(0) {
        return Err(FriggError::InvalidInput(
            "line must be greater than zero when provided".to_owned(),
        ));
    }
    if column == Some(0) {
        return Err(FriggError::InvalidInput(
            "column must be greater than zero when provided".to_owned(),
        ));
    }
    if line.is_none() != column.is_none() {
        return Err(FriggError::InvalidInput(
            "line and column must be provided together".to_owned(),
        ));
    }
    Ok(())
}

fn build_syntax_tree_inspection(
    language: SymbolLanguage,
    source: &str,
    focus_node: SyntaxNode<'_>,
    raw_focus_node: Option<SyntaxNode<'_>>,
    max_ancestors: usize,
    max_children: usize,
) -> SyntaxTreeInspection {
    let mut ancestors = SmallVec::<[SyntaxTreeInspectionNode; 8]>::new();
    let mut cursor = focus_node;
    while let Some(parent) = cursor.parent() {
        ancestors.push(syntax_tree_inspection_node(source, parent));
        cursor = parent;
        if ancestors.len() >= max_ancestors {
            break;
        }
    }

    let mut children = SmallVec::<[SyntaxTreeInspectionNode; 8]>::new();
    for child in focus_node.children() {
        children.push(syntax_tree_inspection_node(source, child));
        if children.len() >= max_children {
            break;
        }
    }

    SyntaxTreeInspection {
        language,
        focus: syntax_tree_inspection_node(source, focus_node),
        raw_focus: raw_focus_node.map(|node| syntax_tree_inspection_node(source, node)),
        ancestors: ancestors.into_vec(),
        children: children.into_vec(),
    }
}

/// The capture that stands for a match, from its captures in the order of the file.
fn select_structural_anchor(
    tree: &SyntaxTree,
    query: &SyntaxQuery,
    captures: &[Captured],
    primary_capture: Option<&str>,
) -> (Captured, StructuralQueryAnchorSelection) {
    let named = |name: &str| {
        captures
            .iter()
            .find(|capture| query.capture_name(capture.name) == name)
    };
    if let Some(&capture) = primary_capture.and_then(named) {
        return (capture, StructuralQueryAnchorSelection::PrimaryCapture);
    }
    if let Some(&capture) = named(GENERATED_STRUCTURAL_CAPTURE_NAME) {
        return (capture, StructuralQueryAnchorSelection::MatchCapture);
    }
    if let Some(&capture) = captures
        .iter()
        .find(|capture| is_useful_named_node(tree.node(capture.node)))
    {
        return (
            capture,
            StructuralQueryAnchorSelection::FirstUsefulNamedCapture,
        );
    }
    (captures[0], StructuralQueryAnchorSelection::FirstCapture)
}

fn structural_follow_up_queries_for_node(
    language: SymbolLanguage,
    display_path: &str,
    repository_id: &str,
    raw_focus_node: SyntaxNode<'_>,
) -> Vec<GeneratedStructuralFollowUp> {
    let Some(focus_node) = first_useful_named_node(raw_focus_node) else {
        return Vec::new();
    };
    let ancestor_node = next_useful_named_ancestor(focus_node);
    structural_follow_up_queries_for_kinds(
        language,
        display_path,
        repository_id,
        raw_focus_node.kind(),
        focus_node.kind(),
        ancestor_node.map(|node| node.kind()),
    )
}

fn structural_follow_up_queries_for_kinds(
    language: SymbolLanguage,
    display_path: &str,
    repository_id: &str,
    raw_focus_kind: &str,
    focus_kind: &str,
    ancestor_kind: Option<&str>,
) -> Vec<GeneratedStructuralFollowUp> {
    let basis = GeneratedStructuralFollowUpBasis {
        focus_kind: focus_kind.to_owned(),
        raw_focus_kind: (raw_focus_kind != focus_kind).then(|| raw_focus_kind.to_owned()),
        ancestor_kind: ancestor_kind.map(str::to_owned),
    };
    let mut suggestions = Vec::with_capacity(GENERATED_STRUCTURAL_MAX_SUGGESTIONS);
    push_structural_follow_up(
        &mut suggestions,
        GeneratedStructuralFollowUpStrategy::FocusNamedNodeFileScoped,
        GeneratedStructuralFollowUpConfidence::High,
        basis.clone(),
        structural_follow_up_query(focus_kind),
        Some(structural_follow_up_path_regex(display_path)),
        language,
        repository_id,
    );
    push_structural_follow_up(
        &mut suggestions,
        GeneratedStructuralFollowUpStrategy::FocusNamedNodeRepoScoped,
        GeneratedStructuralFollowUpConfidence::Medium,
        basis.clone(),
        structural_follow_up_query(focus_kind),
        None,
        language,
        repository_id,
    );
    if let Some(ancestor_kind) = ancestor_kind {
        push_structural_follow_up(
            &mut suggestions,
            GeneratedStructuralFollowUpStrategy::AncestorNamedNodeRepoScoped,
            GeneratedStructuralFollowUpConfidence::Medium,
            basis,
            structural_follow_up_query(ancestor_kind),
            None,
            language,
            repository_id,
        );
    }
    suggestions.truncate(GENERATED_STRUCTURAL_MAX_SUGGESTIONS);
    suggestions
}

#[allow(clippy::too_many_arguments)]
fn push_structural_follow_up(
    suggestions: &mut Vec<GeneratedStructuralFollowUp>,
    strategy: GeneratedStructuralFollowUpStrategy,
    confidence: GeneratedStructuralFollowUpConfidence,
    basis: GeneratedStructuralFollowUpBasis,
    query: String,
    path_regex: Option<String>,
    language: SymbolLanguage,
    repository_id: &str,
) {
    if suggestions.iter().any(|candidate| {
        candidate.params.query == query && candidate.params.path_regex == path_regex
    }) {
        return;
    }
    suggestions.push(GeneratedStructuralFollowUp {
        strategy,
        confidence,
        basis,
        params: GeneratedStructuralSearchParams {
            query,
            language: language.as_str().to_owned(),
            repository_id: repository_id.to_owned(),
            path_regex,
            limit: None,
        },
    });
}

fn first_useful_named_node(start: SyntaxNode<'_>) -> Option<SyntaxNode<'_>> {
    let mut cursor = Some(start);
    while let Some(node) = cursor {
        if is_useful_named_node(node) {
            return Some(node);
        }
        cursor = node.parent();
    }
    None
}

fn next_useful_named_ancestor(start: SyntaxNode<'_>) -> Option<SyntaxNode<'_>> {
    let mut cursor = start.parent();
    while let Some(node) = cursor {
        if is_useful_named_node(node) && node.kind() != start.kind() {
            return Some(node);
        }
        cursor = node.parent();
    }
    None
}

fn is_useful_named_node(node: SyntaxNode<'_>) -> bool {
    node.is_named() && is_useful_named_kind(node.kind())
}

fn is_useful_named_kind(kind: &str) -> bool {
    is_query_safe_named_kind(kind) && !LOW_SIGNAL_STRUCTURAL_NODE_KINDS.contains(&kind)
}

fn is_query_safe_named_kind(kind: &str) -> bool {
    !kind.is_empty()
        && kind
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn structural_follow_up_query(kind: &str) -> String {
    format!("({kind}) @{GENERATED_STRUCTURAL_CAPTURE_NAME}")
}

fn structural_follow_up_path_regex(display_path: &str) -> String {
    format!("^{}$", regex::escape(display_path))
}

fn focus_node_for_offset(root: SyntaxNode<'_>, offset: usize) -> SyntaxNode<'_> {
    let mut current = root;
    loop {
        let mut next_named = None;
        let mut next_any = None;
        for child in current.children() {
            let range = child.byte_range();
            if range.start > offset || range.end < offset {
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
        current = next;
    }
    current
}

fn syntax_tree_inspection_node(source: &str, node: SyntaxNode<'_>) -> SyntaxTreeInspectionNode {
    let span = node.span();
    SyntaxTreeInspectionNode {
        kind: node.kind().to_owned(),
        named: node.is_named(),
        excerpt: trim_syntax_excerpt(source, span.start_byte, span.end_byte),
        span,
    }
}

fn trim_syntax_excerpt(source: &str, start_byte: usize, end_byte: usize) -> String {
    const MAX_EXCERPT_CHARS: usize = 120;
    if start_byte >= end_byte || start_byte >= source.len() {
        return String::new();
    }
    let clamped_end = end_byte.min(source.len());
    let raw = String::from_utf8_lossy(&source.as_bytes()[start_byte..clamped_end]);
    let trimmed = raw.trim();
    if trimmed.chars().count() <= MAX_EXCERPT_CHARS {
        return trimmed.to_owned();
    }
    let mut excerpt = trimmed.chars().take(MAX_EXCERPT_CHARS).collect::<String>();
    excerpt.push_str("...");
    excerpt
}
