//! One view of syntax trees and queries for structural search and syntax inspection.
//!
//! Frigg parses and queries Blade templates itself; Tree-sitter does it for every other language.
//! Callers see the same nodes, spans and captures either way.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use super::*;
use crate::languages::{blade_query, blade_syntax, tree_sitter_language_for_path};

pub(super) enum SyntaxTree {
    TreeSitter(Tree),
    Blade(BladeTree),
}

pub(super) struct BladeTree {
    tree: blade_syntax::Tree,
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

/// A captured node and the name the query gives it.
pub(super) type Capture<'q, 't> = (&'q str, SyntaxNode<'t>);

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
                tree: blade_syntax::parse(source),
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

    /// The captured nodes of every match.
    pub(super) fn matches<'q, 't>(
        &'q self,
        tree: &'t SyntaxTree,
        source: &str,
    ) -> FriggResult<Vec<Vec<Capture<'q, 't>>>> {
        match (self, tree) {
            (Self::TreeSitter(query), SyntaxTree::TreeSitter(tree)) => {
                let names = query.capture_names();
                let mut matches = query.matches(tree, source.as_bytes());
                let mut rows = Vec::new();
                while let Some(captures) = matches.next_match() {
                    let row = captures.map(|capture| {
                        let name = &*names[capture.index];
                        (name, SyntaxNode::TreeSitter(capture.node))
                    });
                    rows.push(row.collect());
                }
                Ok(rows)
            }
            (Self::Blade(query), SyntaxTree::Blade(tree)) => {
                let names = query.capture_names();
                let matches = query
                    .matches(&tree.tree, source)
                    .map_err(|error| invalid_query(SymbolLanguage::Blade, error))?;
                Ok(matches
                    .into_iter()
                    .map(|captures| {
                        captures
                            .into_iter()
                            .map(|(name, node)| {
                                (names[name].as_str(), SyntaxNode::Blade(tree, node))
                            })
                            .collect()
                    })
                    .collect())
            }
            _ => Err(FriggError::Internal(
                "a structural query ran on a tree of another language".to_owned(),
            )),
        }
    }

    /// Every captured node on its own.
    pub(super) fn captures<'q, 't>(
        &'q self,
        tree: &'t SyntaxTree,
        source: &str,
    ) -> FriggResult<Vec<Capture<'q, 't>>> {
        let (Self::TreeSitter(query), SyntaxTree::TreeSitter(tree)) = (self, tree) else {
            return Ok(self.matches(tree, source)?.into_iter().flatten().collect());
        };
        let names = query.capture_names();
        Ok(query
            .captures(tree, source.as_bytes())
            .map(|capture| {
                let name = &*names[capture.index];
                (name, SyntaxNode::TreeSitter(capture.node))
            })
            .collect())
    }
}

fn invalid_query(language: SymbolLanguage, error: impl std::fmt::Display) -> FriggError {
    FriggError::InvalidInput(format!(
        "invalid structural query for {}: {error}",
        language.as_str()
    ))
}
