//! Visible syntax nodes in preorder, with each subtree stored as a contiguous range.
//! The builder resolves fields and supertypes through hidden nodes before traversal.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::str::Utf8Error;

use frigg_syntax_tables::{BUILTIN_SYM_ERROR, FieldId, LanguageTables, Symbol};

use crate::arena::{Arena, ChildRange, EXTRA, MISSING, NodeId, VISIBLE, clear};
use crate::language::{
    Language, Productions, alias_at, field_id_for_name, public_symbol, symbol_metadata,
};
use crate::lines::{LineStarts, Point};

/// A node in 20 bytes.
#[derive(Clone, Copy)]
pub(crate) struct Record {
    pub(crate) start: u32,
    pub(crate) end: u32,
    /// The node after this one and its descendants.
    pub(crate) next: u32,
    pub(crate) parent: u32,
    pub(crate) info: Info,
}

/// The bits of a symbol of the grammar.
pub(crate) const SYMBOL_BITS: u32 = 10;

/// The kind, the field, the supertypes and the flags of a node.
///
/// The kind has 10 bits, the field 6 and the supertypes 8. [`Builder::new`] checks that a grammar
/// has no more of them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Info(u32);

impl Info {
    const KIND_BITS: u32 = SYMBOL_BITS;
    const FIELD_SHIFT: u32 = Self::KIND_BITS;
    const FIELD_BITS: u32 = 6;
    const SUPERTYPE_SHIFT: u32 = Self::FIELD_SHIFT + Self::FIELD_BITS;
    const SUPERTYPE_BITS: u32 = 8;
    const NAMED: u32 = 1 << 24;
    const EXTRA: u32 = 1 << 25;
    const MISSING: u32 = 1 << 26;
    /// The node or a descendant is an error or a missing token.
    const HAS_ERROR: u32 = 1 << 27;
    /// The grammar allows a later sibling with the same field.
    const FIELD_CONTINUES: u32 = 1 << 28;
    /// The field comes from a hidden node, and the grammar does not list it for the parent. So the
    /// parent does not find the node by its field.
    const FIELD_IS_UNLISTED: u32 = 1 << 29;
    /// The grammar lists the field for the parent of the parent as well. It does so for the fields of
    /// a hidden rule, also where an alias or one of its children takes the place of the rule.
    const FIELD_IS_LENT: u32 = 1 << 30;
    /// An error in a place where the grammar renames the child.
    const IS_RENAMED_ERROR: u32 = 1 << 31;

    /// Stands for [`BUILTIN_SYM_ERROR`]. The symbol 0 is the end of the file, which is hidden.
    const ERROR_KIND: u32 = 0;

    /// The kind of a node with this symbol or alias.
    fn new(language: &LanguageTables, symbol: Symbol) -> Self {
        let metadata = symbol_metadata(language, symbol);
        let named = if metadata.named { Self::NAMED } else { 0 };
        Self(u32::from(public_symbol(language, symbol)) | named)
    }

    #[inline]
    fn has(self, flag: u32) -> bool {
        self.0 & flag != 0
    }

    /// The symbol, or 0 for an error.
    #[inline]
    pub(crate) fn kind(self) -> usize {
        (self.0 & ((1 << Self::KIND_BITS) - 1)) as usize
    }

    #[inline]
    fn field(self) -> FieldId {
        (self.0 >> Self::FIELD_SHIFT & ((1 << Self::FIELD_BITS) - 1)) as FieldId
    }

    #[inline]
    fn supertypes(self) -> u32 {
        self.0 >> Self::SUPERTYPE_SHIFT & ((1 << Self::SUPERTYPE_BITS) - 1)
    }
}

/// Owns visible nodes and line offsets, not the source bytes. Keep the original
/// source for text lookups and query predicates.
#[derive(Clone)]
pub struct Tree {
    language: Language,
    pub(crate) nodes: Box<[Record]>,
    lines: LineStarts,
    pub(crate) parser_gave_up: bool,
    has_lent_fields: bool,
}

impl fmt::Debug for Tree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{{Tree {:?}}}", self.root_node())
    }
}

impl Tree {
    /// Top-level node. Its range can exclude leading whitespace even when it
    /// extends to the end of the file.
    #[must_use]
    pub fn root_node(&self) -> Node<'_> {
        self.node(0)
    }

    /// Whether a parser limit produced a single `ERROR` node instead of a recovered tree.
    #[must_use]
    pub fn parser_gave_up(&self) -> bool {
        self.parser_gave_up
    }

    /// Reconstructs a handle from this tree's [`Node::id`] without checking bounds.
    /// Reading a node with an out-of-range index panics.
    #[inline]
    #[must_use]
    pub fn node(&self, index: u32) -> Node<'_> {
        Node { tree: self, index }
    }
}

/// A node identified by its tree and preorder index.
#[derive(Clone, Copy)]
pub struct Node<'tree> {
    tree: &'tree Tree,
    index: u32,
}

impl PartialEq for Node<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index && std::ptr::eq(self.tree, other.tree)
    }
}

impl Eq for Node<'_> {}

impl Hash for Node<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.index.hash(state);
    }
}

impl fmt::Debug for Node<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (start, end) = (self.start_position(), self.end_position());
        write!(f, "{{Node {} {start} - {end}}}", self.kind())
    }
}

impl<'tree> Node<'tree> {
    #[inline]
    fn record(&self) -> &'tree Record {
        &self.tree.nodes[self.index as usize]
    }

    #[inline]
    fn info(&self) -> Info {
        self.record().info
    }

    /// Preorder index, unique only within this tree.
    #[inline]
    #[must_use]
    pub fn id(&self) -> usize {
        self.index as usize
    }

    /// The grammar that assigned this node its numeric kind.
    #[inline]
    #[must_use]
    pub fn language(&self) -> Language {
        self.tree.language
    }

    /// The name of the node in the grammar. Tokens without a name have their text.
    #[inline]
    #[must_use]
    pub fn kind(&self) -> &'static str {
        kind_name(self.tree.language, self.info().kind())
    }

    /// Grammar-specific public symbol, including any alias, or `u16::MAX` for `ERROR`.
    #[inline]
    #[must_use]
    pub fn kind_id(&self) -> u16 {
        match self.info().kind() {
            0 => BUILTIN_SYM_ERROR,
            kind => kind as u16,
        }
    }

    #[inline]
    #[must_use]
    pub fn is_named(&self) -> bool {
        self.info().has(Info::NAMED)
    }

    /// Whether the grammar allows the node anywhere, such as a comment.
    #[inline]
    #[must_use]
    pub fn is_extra(&self) -> bool {
        self.info().has(Info::EXTRA)
    }

    /// Tests this node for `ERROR`, not missing tokens or errors in descendants.
    #[inline]
    #[must_use]
    pub fn is_error(&self) -> bool {
        self.info().kind() == Info::ERROR_KIND as usize
    }

    /// Whether the parser inserted the token to recover from an error.
    #[inline]
    #[must_use]
    pub fn is_missing(&self) -> bool {
        self.info().has(Info::MISSING)
    }

    /// Whether the subtree carries a recovery cost, including missing tokens and
    /// whole-file errors. Use [`Node::is_error`] to test the node's own kind.
    #[inline]
    #[must_use]
    pub fn has_error(&self) -> bool {
        self.info().has(Info::HAS_ERROR)
    }

    #[inline]
    #[must_use]
    pub fn start_byte(&self) -> usize {
        self.record().start as usize
    }

    #[inline]
    #[must_use]
    pub fn end_byte(&self) -> usize {
        self.record().end as usize
    }

    /// Half-open byte range in the original source. Inserted tokens have empty ranges.
    #[inline]
    #[must_use]
    pub fn byte_range(&self) -> Range<usize> {
        self.start_byte()..self.end_byte()
    }

    #[must_use]
    pub fn start_position(&self) -> Point {
        self.tree.lines.point(self.record().start)
    }

    #[must_use]
    pub fn end_position(&self) -> Point {
        self.tree.lines.point(self.record().end)
    }

    /// Decodes the node's byte range in the original source. Panics if the range
    /// extends past `source`; invalid UTF-8 within it returns an error.
    pub fn utf8_text<'a>(&self, source: &'a [u8]) -> Result<&'a str, Utf8Error> {
        std::str::from_utf8(&source[self.byte_range()])
    }

    #[inline]
    #[must_use]
    pub fn parent(&self) -> Option<Self> {
        (self.index != 0).then(|| Self {
            tree: self.tree,
            index: self.record().parent,
        })
    }

    #[inline]
    #[must_use]
    pub fn children(&self) -> Children<'tree> {
        Children {
            tree: self.tree,
            next: self.index + 1,
            end: self.record().next,
        }
    }

    /// Skips anonymous children such as punctuation but keeps named extras such as comments.
    pub fn named_children(&self) -> impl Iterator<Item = Self> + use<'tree> {
        self.children().filter(Self::is_named)
    }

    /// The field that the node has in its parent.
    #[must_use]
    pub fn field_name(&self) -> Option<&'static str> {
        let names = &self.tree.language.tables.field_names;
        names.get(usize::from(self.info().field())).copied()?
    }

    /// Resolves the first node the grammar assigns to `name`, even through an
    /// aliased hidden rule. An `ERROR` node exposes no fields through this lookup.
    #[must_use]
    pub fn child_by_field_name(&self, name: &str) -> Option<Self> {
        self.child_by_field(|node| node.field_name() == Some(name))
    }

    pub(crate) fn child_by_field_id(&self, field: FieldId) -> Option<Self> {
        self.child_by_field(|node| node.field_id() == field)
    }

    fn child_by_field(&self, matches: impl Fn(Self) -> bool) -> Option<Self> {
        let listed = |node: &Self| !node.info().has(Info::FIELD_IS_UNLISTED) && matches(*node);
        if !self.tree.has_lent_fields {
            return self.children().find(listed);
        }
        let mut parent = *self;
        // A child lends its own fields, and not those that only its children lend to it.
        'search: loop {
            for child in parent.children() {
                if listed(&child) {
                    return Some(child);
                }
                if child
                    .children()
                    .any(|node| node.info().has(Info::FIELD_IS_LENT) && listed(&node))
                {
                    parent = child;
                    continue 'search;
                }
            }
            return None;
        }
    }

    /// Filters direct children by [`Node::field_name`]. Hidden rules can make
    /// the first result differ from [`Node::child_by_field_name`].
    pub fn children_by_field_name(&self, name: &str) -> impl Iterator<Item = Self> + use<'tree> {
        let field = field_id_for_name(self.tree.language.tables, name.as_bytes());
        self.children()
            .filter(move |child| field != 0 && child.field_id() == field)
    }

    pub(crate) fn next_sibling(&self) -> Option<Self> {
        let next = self.record().next;
        let end = self.parent()?.record().next;
        (next < end).then_some(Self {
            tree: self.tree,
            index: next,
        })
    }

    /// The node and all nodes below it, each before its children.
    pub fn descendants(&self) -> impl ExactSizeIterator<Item = Self> + use<'tree> {
        let tree = self.tree;
        (self.index..self.record().next).map(move |index| Self { tree, index })
    }

    #[inline]
    pub(crate) fn field_id(&self) -> FieldId {
        self.info().field()
    }

    /// Whether the grammar allows a later sibling with the same field.
    pub(crate) fn field_continues(&self) -> bool {
        self.info().has(Info::FIELD_CONTINUES)
    }

    /// Whether the node is an error for a query that looks at its children. C 0.26.13 takes an error
    /// in the place of a renamed child for a node with that name.
    pub(crate) fn is_error_for_children(&self) -> bool {
        self.is_error() && !self.info().has(Info::IS_RENAMED_ERROR)
    }

    /// The hidden supertypes between this node and its parent, as a set of bits. The bit of a
    /// supertype comes from [`supertype_bit`].
    pub(crate) fn supertypes(&self) -> u32 {
        self.info().supertypes()
    }
}

/// The name of a [`Info::kind`].
#[inline]
fn kind_name(language: Language, kind: usize) -> &'static str {
    match kind {
        0 => "ERROR",
        _ => language.tables.symbol_names[kind],
    }
}

/// Per-grammar lookup table that resolves kind names once and indexes nodes by numeric kind.
pub struct KindTable<T> {
    language: Language,
    entries: Box<[Option<T>]>,
}

impl<T: Copy> KindTable<T> {
    /// Asks `entry_for` about the name of every kind. Several kinds can have the same name.
    #[must_use]
    pub fn new(language: Language, entry_for: impl Fn(&str) -> Option<T>) -> Self {
        let kinds = 0..language.tables.symbol_names.len();
        Self {
            language,
            entries: kinds
                .map(|kind| entry_for(kind_name(language, kind)))
                .collect(),
        }
    }

    /// The entry for [`Node::kind`]. The node must come from a tree of the same grammar.
    #[inline]
    #[must_use]
    pub fn get(&self, node: Node<'_>) -> Option<T> {
        debug_assert_eq!(node.tree.language, self.language);
        self.entries[node.info().kind()]
    }
}

/// Direct visible children in source order, including anonymous tokens and extras.
#[derive(Clone)]
pub struct Children<'tree> {
    tree: &'tree Tree,
    next: u32,
    end: u32,
}

impl<'tree> Iterator for Children<'tree> {
    type Item = Node<'tree>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.next >= self.end {
            return None;
        }
        let node = Node {
            tree: self.tree,
            index: self.next,
        };
        self.next = node.record().next;
        Some(node)
    }
}

/// The bit of a supertype in [`Node::supertypes`], or 0 if `symbol` is no supertype.
pub(crate) fn supertype_bit(language: &LanguageTables, symbol: Symbol) -> u32 {
    let is_supertype = |symbol: usize| language.symbol_metadata[symbol].supertype;
    let symbol = usize::from(symbol);
    if is_supertype(symbol) {
        1 << (0..symbol).filter(|&symbol| is_supertype(symbol)).count()
    } else {
        0
    }
}

/// Copies the visible nodes of a parse into a [`Tree`].
pub(crate) struct Builder {
    /// What each symbol adds to the [`Info`] of its node, or of the nodes below a hidden one.
    infos: Box<[Info]>,
    frames: Vec<Frame>,
}

/// A node whose children the builder is copying.
#[derive(Clone, Copy)]
struct Frame {
    /// The places of the children in the arena.
    children: ChildRange,
    production: u16,
    is_visible: bool,
    /// The index of the next child without the extras.
    structural_index: u32,
    /// The visible node that gets the children. It is the frame's own node if that is visible.
    parent: u32,
    /// The bits of [`Info`] that the children get from hidden nodes: a field and supertypes.
    inherited: u32,
    // Propagate fields down the stack to avoid retracing chains of hidden list nodes.
    /// The fields that this node and all hidden ones above it pass on to the visible parent.
    listed: FieldSet,
    /// The fields that the visible parent passes on to its own parent.
    lent: FieldSet,
    /// The fields that the hidden nodes above, or the visible parent, have after this node.
    later: FieldSet,
}

/// A bit for each field.
type FieldSet = u64;

const ALL_FIELDS: FieldSet = FieldSet::MAX;

const FIELD_MASK: u32 = ((1 << Info::FIELD_BITS) - 1) << Info::FIELD_SHIFT
    | Info::FIELD_CONTINUES
    | Info::FIELD_IS_UNLISTED
    | Info::FIELD_IS_LENT;
const SUPERTYPE_MASK: u32 = ((1 << Info::SUPERTYPE_BITS) - 1) << Info::SUPERTYPE_SHIFT;

impl Builder {
    pub(crate) fn new(language: &LanguageTables) -> Self {
        let symbols = language.symbol_metadata.len();
        let supertypes = language.symbol_metadata.iter().filter(|m| m.supertype);
        assert!(
            symbols <= 1 << Info::KIND_BITS
                && language.field_count < 1 << Info::FIELD_BITS
                && language.field_count < FieldSet::BITS
                && supertypes.count() <= Info::SUPERTYPE_BITS as usize,
            "the grammar has more symbols, fields or supertypes than a node can store"
        );
        let infos = (0..symbols as Symbol).map(|symbol| match supertype_bit(language, symbol) {
            0 => Info::new(language, symbol),
            bit => Info(bit << Info::SUPERTYPE_SHIFT),
        });
        Self {
            infos: infos.collect(),
            frames: Vec::new(),
        }
    }

    pub(crate) fn clear(&mut self) {
        clear(&mut self.frames);
    }

    pub(crate) fn build(
        &mut self,
        language: Language,
        productions: &Productions,
        arena: &Arena,
        root: NodeId,
        lines: LineStarts,
    ) -> Tree {
        let count = arena.totals(root).node_count as usize;
        let mut has_lent_fields = false;
        let mut nodes: Vec<Record> = Vec::with_capacity(count);
        nodes.push(self.record(arena, root, arena.symbol(root), (0, 0), 0));
        self.frames.push(Frame {
            children: arena.child_range(root),
            production: arena.production(root),
            is_visible: true,
            structural_index: 0,
            parent: 0,
            inherited: 0,
            listed: ALL_FIELDS,
            lent: 0,
            later: 0,
        });
        while let Some(frame) = self.frames.last_mut() {
            let Some(child) = arena.next_child(&mut frame.children) else {
                if frame.is_visible {
                    nodes[frame.parent as usize].next = nodes.len() as u32;
                }
                self.frames.pop();
                continue;
            };
            let flags = arena.flags(child);
            let mut symbol = arena.symbol(child);
            let mut is_visible = flags & VISIBLE != 0;
            let (production, mut parent) = (frame.production, frame.parent);
            let mut inherited = frame.inherited;
            // The fields that the grammar lists for the child, and for what comes after it.
            let (listed, mut passed, mut later) = (frame.listed, 0, frame.later);
            let mut lent = frame.lent;
            if flags & EXTRA != 0 {
                // An extra belongs to no field.
                inherited &= !FIELD_MASK;
                let index = frame.structural_index;
                if symbol == BUILTIN_SYM_ERROR && alias_at(language.tables, production, index) != 0
                {
                    inherited |= Info::IS_RENAMED_ERROR;
                }
            } else {
                let index = frame.structural_index;
                frame.structural_index += 1;
                if let Some(slot) = productions.child(production, index) {
                    if slot.alias != 0 {
                        (symbol, is_visible) = (slot.alias, true);
                    }
                    later |= slot.later;
                    passed = slot.inherited & listed;
                    let own = slot.field;
                    if own != 0 {
                        let mut field = u32::from(own) << Info::FIELD_SHIFT;
                        if later & 1 << own != 0 {
                            field |= Info::FIELD_CONTINUES;
                        }
                        if listed & 1 << own == 0 {
                            field |= Info::FIELD_IS_UNLISTED;
                        }
                        if lent & 1 << own != 0 {
                            has_lent_fields = true;
                            field |= Info::FIELD_IS_LENT;
                        }
                        inherited = inherited & !FIELD_MASK | field;
                    }
                }
            }
            if is_visible {
                let index = nodes.len() as u32;
                nodes.push(self.record(arena, child, symbol, (index, parent), inherited));
                (parent, inherited) = (index, 0);
                (lent, passed, later) = (passed, ALL_FIELDS, 0);
            } else if let Some(info) = self.infos.get(usize::from(symbol)) {
                inherited |= info.0 & SUPERTYPE_MASK;
            }
            let children = arena.child_range(child);
            if !children.is_empty() {
                self.frames.push(Frame {
                    children,
                    production: arena.production(child),
                    is_visible,
                    structural_index: 0,
                    parent,
                    inherited,
                    listed: passed,
                    lent,
                    later,
                });
            }
        }
        debug_assert_eq!(nodes.len(), count);
        Tree {
            language,
            nodes: nodes.into_boxed_slice(),
            lines,
            parser_gave_up: false,
            has_lent_fields,
        }
    }

    /// A node without descendants.
    #[inline]
    fn record(
        &self,
        arena: &Arena,
        node: NodeId,
        symbol: Symbol,
        (index, parent): (u32, u32),
        inherited: u32,
    ) -> Record {
        let flags = arena.flags(node);
        let mut info = inherited;
        info |= match symbol {
            BUILTIN_SYM_ERROR => Info::ERROR_KIND | Info::NAMED,
            _ => self.infos[usize::from(symbol)].0,
        };
        if flags & EXTRA != 0 {
            info |= Info::EXTRA;
        }
        if flags & MISSING != 0 {
            info |= Info::MISSING;
        }
        if arena.error_cost(node) != 0 {
            info |= Info::HAS_ERROR;
        }
        Record {
            start: arena.start(node),
            end: arena.end(node),
            next: index + 1,
            parent,
            info: Info(info),
        }
    }
}
