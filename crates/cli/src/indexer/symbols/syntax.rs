//! One view of syntax trees and queries for structural search and syntax inspection.
//!
//! Frigg parses and queries Blade templates itself; Tree-sitter does it for every other language.
//! Callers see the same nodes, spans and captures either way.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use super::*;
use crate::languages::{blade_query, tree_sitter_language_for_path};

pub(super) enum SyntaxTree {
    TreeSitter(Tree),
    Blade(BladeTree),
}

pub(super) struct BladeTree {
    tree: frigg_blade_syntax::Tree,
    /// Byte offset of every line, to find the line of a node without reading the source again.
    line_starts: Vec<usize>,
}

#[derive(Clone, Copy)]
pub(super) enum SyntaxNode<'t> {
    TreeSitter(Node<'t>),
    Blade(&'t BladeTree, usize),
}

pub(super) enum SyntaxQuery {
    TreeSitter(Box<Query>),
    Blade(blade_query::Query),
}

/// A structural query for any number of files. Compiling it often takes longer than searching a
/// file, so every grammar compiles it once.
pub struct StructuralQuery {
    text: String,
    /// Compiled queries by Tree-sitter grammar, `None` for Blade.
    compiled: Mutex<HashMap<Option<Language>, Arc<SyntaxQuery>>>,
    stop: Arc<AtomicBool>,
}

impl StructuralQuery {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.trim().to_owned(),
            compiled: Mutex::default(),
            stop: Arc::default(),
        }
    }

    /// Lets the query end early once `stop` is true. A search can then miss matches without an
    /// error, so the caller has to look at `stop` after it.
    pub fn stop_with(self, stop: Arc<AtomicBool>) -> Self {
        Self { stop, ..self }
    }

    pub(super) fn compiled_for(
        &self,
        language: SymbolLanguage,
        path: &Path,
    ) -> FriggResult<Arc<SyntaxQuery>> {
        if self.text.is_empty() {
            return Err(FriggError::InvalidInput(
                "structural query must not be empty".to_owned(),
            ));
        }
        let grammar = match language {
            SymbolLanguage::Blade => None,
            _ => Some(tree_sitter_language_for_path(language, path)?),
        };
        let mut compiled = self.compiled.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(query) = compiled.get(&grammar) {
            return Ok(Arc::clone(query));
        }
        let query = match grammar {
            None => blade_query::Query::parse(&self.text)
                .map(SyntaxQuery::Blade)
                .map_err(|error| invalid_query(language, error))?,
            Some(grammar) => Query::new(grammar, &self.text, Arc::clone(&self.stop))
                .map(|query| SyntaxQuery::TreeSitter(Box::new(query)))
                .map_err(|error| invalid_query(language, error))?,
        };
        let query = Arc::new(query);
        compiled.insert(grammar, Arc::clone(&query));
        Ok(query)
    }
}

/// A captured node and the name that the query gives it, as numbers for [`SyntaxTree::node`] and
/// [`SyntaxQuery::capture_name`]. A broad query captures millions of nodes.
#[derive(Clone, Copy)]
pub(super) struct Captured {
    pub(super) name: u32,
    pub(super) node: u32,
}

impl SyntaxTree {
    pub(super) fn parse(
        language: SymbolLanguage,
        path: &Path,
        source: &str,
        operation: &str,
    ) -> FriggResult<Self> {
        if language == SymbolLanguage::Blade {
            let line_starts = std::iter::once(0)
                .chain(source.match_indices('\n').map(|(at, _)| at + 1))
                .collect();
            return Ok(Self::Blade(BladeTree {
                tree: frigg_blade_syntax::parse(source),
                line_starts,
            }));
        }
        let mut parser = parser_for_path(language, path)?;
        parser.parse(source).map(Self::TreeSitter).ok_or_else(|| {
            FriggError::Internal(format!(
                "failed to parse source for {operation}: {}",
                path.display()
            ))
        })
    }

    pub(super) fn root(&self) -> SyntaxNode<'_> {
        match self {
            Self::TreeSitter(tree) => SyntaxNode::TreeSitter(tree.root_node()),
            Self::Blade(tree) => SyntaxNode::Blade(tree, 0),
        }
    }

    #[inline]
    pub(super) fn node(&self, number: u32) -> SyntaxNode<'_> {
        match self {
            Self::TreeSitter(tree) => SyntaxNode::TreeSitter(tree.node(number)),
            Self::Blade(tree) => SyntaxNode::Blade(tree, number as usize),
        }
    }
}

impl BladeTree {
    fn line_and_column(&self, offset: usize) -> (usize, usize) {
        let line = self.line_starts.partition_point(|&start| start <= offset);
        (line, offset - self.line_starts[line - 1] + 1)
    }
}

impl<'t> SyntaxNode<'t> {
    pub(super) fn kind(self) -> &'static str {
        match self {
            Self::TreeSitter(node) => node.kind(),
            Self::Blade(tree, node) => tree.tree.nodes[node].kind,
        }
    }

    pub(super) fn is_named(self) -> bool {
        match self {
            Self::TreeSitter(node) => node.is_named(),
            Self::Blade(tree, node) => tree.tree.nodes[node].named,
        }
    }

    pub(super) fn byte_range(self) -> Range<usize> {
        match self {
            Self::TreeSitter(node) => node.byte_range(),
            Self::Blade(tree, node) => tree.tree.nodes[node].range.clone(),
        }
    }

    pub(super) fn span(self) -> SourceSpan {
        match self {
            Self::TreeSitter(node) => source_span(node),
            Self::Blade(tree, _) => {
                let Range { start, end } = self.byte_range();
                let (start_line, start_column) = tree.line_and_column(start);
                let (end_line, end_column) = tree.line_and_column(end);
                SourceSpan {
                    start_byte: start,
                    end_byte: end,
                    start_line,
                    start_column,
                    end_line,
                    end_column,
                }
            }
        }
    }

    pub(super) fn parent(self) -> Option<Self> {
        match self {
            Self::TreeSitter(node) => node.parent().map(Self::TreeSitter),
            Self::Blade(tree, node) => tree.tree.nodes[node]
                .parent
                .map(|parent| Self::Blade(tree, parent)),
        }
    }

    pub(super) fn children(self) -> Vec<Self> {
        match self {
            Self::TreeSitter(node) => node.children().map(Self::TreeSitter).collect(),
            Self::Blade(tree, node) => tree
                .tree
                .children(node)
                .map(|child| Self::Blade(tree, child))
                .collect(),
        }
    }
}

impl SyntaxQuery {
    /// Whether the source can have a match. If not, then nobody has to parse it.
    pub(super) fn can_match(&self, source: &str) -> bool {
        match self {
            Self::TreeSitter(query) => query.can_match(source.as_bytes()),
            Self::Blade(_) => true,
        }
    }

    pub(super) fn capture_name(&self, number: u32) -> &str {
        match self {
            Self::TreeSitter(query) => &query.capture_names()[number as usize],
            Self::Blade(query) => &query.capture_names()[number as usize],
        }
    }

    /// Calls `visit` with the captured nodes of every match.
    pub(super) fn visit_matches(
        &self,
        tree: &SyntaxTree,
        source: &str,
        mut visit: impl FnMut(&[Captured]),
    ) -> FriggResult<()> {
        let mut captured = Vec::new();
        match (self, tree) {
            (Self::TreeSitter(query), SyntaxTree::TreeSitter(tree)) => {
                let mut matches = query.matches(tree, source.as_bytes());
                while let Some(captures) = matches.next_match() {
                    captured.clear();
                    captured.extend(captures.map(Captured::from));
                    visit(&captured);
                }
            }
            (Self::Blade(query), SyntaxTree::Blade(tree)) => {
                let matches = query
                    .matches(&tree.tree, source)
                    .map_err(|error| invalid_query(SymbolLanguage::Blade, error))?;
                for captures in matches {
                    captured.clear();
                    captured.extend(captures.into_iter().map(|(name, node)| Captured {
                        name: name as u32,
                        node: node as u32,
                    }));
                    visit(&captured);
                }
            }
            _ => {
                return Err(FriggError::Internal(
                    "a structural query ran on a tree of another language".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Calls `visit` with every captured node on its own.
    pub(super) fn visit_captures(
        &self,
        tree: &SyntaxTree,
        source: &str,
        mut visit: impl FnMut(Captured),
    ) -> FriggResult<()> {
        if let (Self::TreeSitter(query), SyntaxTree::TreeSitter(tree)) = (self, tree) {
            let captures = query.captures(tree, source.as_bytes());
            captures.map(Captured::from).for_each(visit);
            return Ok(());
        }
        self.visit_matches(tree, source, |captures| {
            captures.iter().copied().for_each(&mut visit);
        })
    }
}

impl From<frigg_syntax::Capture<'_>> for Captured {
    fn from(capture: frigg_syntax::Capture<'_>) -> Self {
        Self {
            name: capture.index as u32,
            node: capture.node.id() as u32,
        }
    }
}

fn invalid_query(language: SymbolLanguage, error: impl std::fmt::Display) -> FriggError {
    FriggError::InvalidInput(format!(
        "invalid structural query for {}: {error}",
        language.as_str()
    ))
}
