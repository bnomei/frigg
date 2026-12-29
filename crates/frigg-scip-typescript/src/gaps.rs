//! Broken code, such as a line that somebody is typing.
//!
//! The parser makes a tree out of every text, but where code is broken the tree only guesses what
//! belongs together. Behind `run() {` without its end, the members that follow look like statements
//! and the next class like a part of the method. Names in such a tree lead to the wrong places.
//!
//! So a piece of code only counts if it can be read on its own. The indentation says where pieces
//! begin, and the parser whether one is whole. What is not whole is a gap: nobody knows what its
//! names mean, or what it declares.

use std::ops::Range;

use frigg_syntax::Tree;

use crate::syntax::{Dialect, Kind, parse_all};

/// Copying text takes less time than parsing it, by about this factor.
const COPIES: usize = 16;

/// How many blocks that are inside of each other are looked into.
const MAX_BLOCKS: usize = 32;

/// A line that is not empty, and not inside of a comment or a text with several lines.
struct Line {
    start: usize,
    indent: usize,
    /// Whether a statement, a member or a property can begin here.
    begins: bool,
    /// `{` is the last thing in it, apart from comments.
    opens: bool,
    /// The smallest indent in it and in the lines of a text that begins in it.
    lowest: usize,
}

/// All code of a file that cannot be read, in the order of the text.
#[derive(Debug, Clone, Default)]
pub(crate) struct Gaps {
    pub places: Vec<Range<usize>>,
    /// Where those begin that can contain code of the blocks around them.
    pub open: Vec<usize>,
}

struct Finder<'t> {
    dialect: Dialect,
    text: &'t str,
    lines: Vec<Line>,
    /// How many bytes can still be parsed. What is not looked at is a gap.
    left: usize,
    gaps: Vec<(Range<usize>, bool)>,
}

/// The parts of a text that cannot be read. `tree` is the one with errors.
pub(crate) fn find_gaps(dialect: Dialect, tree: &Tree, text: &str) -> Gaps {
    let mut finder = Finder {
        dialect,
        text,
        lines: lines(dialect, tree, text),
        left: (4 * text.len()).min(1_500_000) + 300_000,
        gaps: Vec::new(),
    };
    finder.split(0..finder.lines.len(), "", "", 0, true);
    let mut gaps = Gaps::default();
    finder.gaps.sort_unstable_by_key(|(place, _)| place.start);
    for (place, is_open) in finder.gaps {
        match gaps.places.last_mut() {
            Some(last) if last.end == place.start => last.end = place.end,
            _ => gaps.places.push(place),
        }
        let start = gaps.places[gaps.places.len() - 1].start;
        if is_open && gaps.open.last() != Some(&start) {
            gaps.open.push(start);
        }
    }
    gaps
}

fn lines(dialect: Dialect, tree: &Tree, text: &str) -> Vec<Line> {
    let kinds = dialect.kinds();
    // Lines in these are no code.
    let mut solid = Vec::new();
    let mut around = vec![tree.root_node().children()];
    while let Some(children) = around.last_mut() {
        let Some(node) = children.next() else {
            around.pop();
            continue;
        };
        let kind = kinds.get(usize::from(node.kind_id())).copied();
        if matches!(kind, Some(Kind::Comment | Kind::TemplateString)) {
            solid.push((node.byte_range(), kind == Some(Kind::TemplateString)));
        } else {
            around.push(node.children());
        }
    }
    let mut solid = &solid[..];
    let mut lines = Vec::<Line>::new();
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let at = start;
        start += line.len();
        solid = &solid[solid.partition_point(|(part, _)| part.end <= at)..];
        let around = solid.first().filter(|(part, _)| part.start < at);
        let mut rest = line.trim_ascii_end();
        let own = solid.partition_point(|(part, _)| part.start < start);
        for (part, _) in solid[..own].iter().rev() {
            if part.start >= at && part.end >= at + rest.len() {
                rest = text[at..part.start].trim_ascii_end();
            }
        }
        let code = line.trim_ascii_start();
        let indent = line.len() - code.len();
        if code.is_empty() {
            continue;
        }
        if let Some((_, is_text)) = around {
            if let Some(last) = lines.last_mut().filter(|_| *is_text) {
                last.lowest = last.lowest.min(indent);
            }
            continue;
        }
        lines.push(Line {
            start: at,
            indent,
            begins: begins(code),
            opens: rest.ends_with('{'),
            lowest: indent,
        });
    }
    lines
}

/// Whether code does not go on with what was before it.
fn begins(code: &str) -> bool {
    let is_word = |sign: char| sign.is_alphanumeric() || matches!(sign, '_' | '$');
    let word = code.split(|sign| !is_word(sign)).next().unwrap_or("");
    match word {
        "" => code.starts_with(['"', '\'', '`', '#', '@', '[', '(', '!', '~']),
        "as" | "catch" | "else" | "extends" | "finally" | "from" | "implements" | "in"
        | "instanceof" | "of" | "satisfies" => false,
        _ => true,
    }
}

impl Finder<'_> {
    /// The text of some lines, up to the next one.
    fn place(&self, lines: Range<usize>) -> Range<usize> {
        let start = |line: usize| self.lines.get(line).map(|line| line.start);
        start(lines.start).unwrap_or(self.text.len())..start(lines.end).unwrap_or(self.text.len())
    }

    fn add_gap(&mut self, lines: Range<usize>) {
        let own = &self.lines[lines.clone()];
        let indent = own.first().map_or(0, |line| line.indent);
        let is_open = own.iter().any(|line| line.lowest < indent);
        self.gaps.push((self.place(lines), is_open));
    }

    /// The tree of a text from several parts, if there is no error in it.
    fn read(&mut self, parts: &[&str]) -> Option<Tree> {
        let length = parts.iter().map(|part| part.len()).sum::<usize>();
        // Even a short text takes some time.
        self.take(length + 200)?;
        let tree = parse_all(self.dialect, &parts.concat())?;
        if tree.root_node().has_error() {
            // The parser tries several ways to go on, which takes longer.
            self.take(length);
            return None;
        }
        Some(tree)
    }

    /// `None` if there is not so much left.
    fn take(&mut self, bytes: usize) -> Option<()> {
        let left = self.left.checked_sub(bytes);
        self.left = left.unwrap_or(0);
        left.map(|_| ())
    }

    /// Finds the gaps in lines that are between two texts.
    fn split(
        &mut self,
        lines: Range<usize>,
        before: &str,
        after: &str,
        depth: usize,
        is_broken: bool,
    ) {
        let own = &self.lines[lines.clone()];
        let indent = own.iter().map(|line| line.indent).min().unwrap_or(0);
        let mut pieces = Vec::<Range<usize>>::new();
        let mut is_decorated = false;
        for (number, line) in lines.zip(own) {
            let begins = line.begins && line.indent == indent;
            match pieces.last_mut() {
                Some(piece) if !begins || is_decorated => piece.end = number + 1,
                _ => pieces.push(number..number + 1),
            }
            if begins {
                is_decorated = self.text[line.start + indent..].starts_with('@');
            }
        }
        self.search(&pieces, before, after, depth, is_broken);
    }

    /// Whether these pieces are whole. `is_broken` if it is known that they are not.
    fn search(
        &mut self,
        pieces: &[Range<usize>],
        before: &str,
        after: &str,
        depth: usize,
        is_broken: bool,
    ) -> bool {
        let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
            return true;
        };
        let all = first.start..last.end;
        let place = self.place(all.clone());
        if self.left == 0 {
            self.add_gap(all);
            return false;
        }
        let text = self.text;
        if !is_broken && self.read(&[before, &text[place.clone()], after]).is_some() {
            return true;
        }
        if pieces.len() == 1 {
            if self.look_into(all.clone(), before, after, depth).is_none() {
                self.add_gap(all);
            }
            return false;
        }
        // The smaller part first: if it is whole, there is no need to parse the other one.
        let middle = place.start + place.len() / 2;
        let end = pieces.partition_point(|piece| self.place(piece.clone()).end <= middle);
        let (one, other) = pieces.split_at(end.clamp(1, pieces.len() - 1));
        let size = |part: &[Range<usize>]| {
            let lines = part[0].start..part[part.len() - 1].end;
            self.place(lines).len()
        };
        let (small, large) = match size(one) <= size(other) {
            true => (one, other),
            false => (other, one),
        };
        let is_whole = self.search(small, before, after, depth, false);
        self.search(large, before, after, depth, is_whole);
        false
    }

    /// Finds the gaps in the blocks of a piece. `None` if all of it is one.
    fn look_into(
        &mut self,
        piece: Range<usize>,
        before: &str,
        after: &str,
        depth: usize,
    ) -> Option<()> {
        let mut blocks = Vec::new();
        let mut number = piece.start + 1;
        while number < piece.end {
            let start = number;
            let last = &self.lines[number - 1];
            if last.opens {
                while number < piece.end && self.lines[number].indent > last.indent {
                    number += 1;
                }
                if number > start && number < piece.end {
                    blocks.push(start..number);
                }
            }
            number += 1;
        }
        // Without what is in its blocks it has to be whole.
        let mut outline = self.outline(piece.clone(), &blocks, before, after)?;
        let tree = self.read(&[&outline.text])?;
        let others = places_in_others(self.dialect.kinds(), &tree, &outline.places);
        if !others.is_empty() {
            let mut numbers = 0..;
            blocks.retain(|_| {
                let number = numbers.next().unwrap_or(0);
                others.binary_search(&number).is_err()
            });
            outline = self.outline(piece, &blocks, before, after)?;
            self.read(&[&outline.text])?;
        }
        if blocks.is_empty() || depth == MAX_BLOCKS {
            return None;
        }
        let is_broken = blocks.len() == 1;
        for (block, at) in blocks.into_iter().zip(outline.places) {
            self.take(outline.text.len() / COPIES)?;
            let (before, after) = outline.text.split_at(at);
            self.split(block, before, after, depth + 1, is_broken);
        }
        Some(())
    }

    /// A piece without what is in its blocks, and what is around it.
    fn outline(
        &mut self,
        piece: Range<usize>,
        blocks: &[Range<usize>],
        before: &str,
        after: &str,
    ) -> Option<Outline> {
        self.take(self.place(piece.clone()).len() / COPIES)?;
        let mut text = before.to_owned();
        let mut places = Vec::new();
        let mut start = piece.start;
        for block in blocks {
            text.push_str(&self.text[self.place(start..block.start)]);
            places.push(text.len());
            start = block.end;
        }
        text.push_str(&self.text[self.place(start..piece.end)]);
        text.push_str(after);
        Some(Outline { text, places })
    }
}

struct Outline {
    text: String,
    /// Where the blocks were.
    places: Vec<usize>,
}

/// Which places are not directly in a list of statements, members or properties, where one that is
/// missing changes nothing about the others. The places are in the order of the text, and the
/// result has their numbers in the same order.
///
/// `f(): {` can be a function whose result is not typed yet. Then its statements are no members.
fn places_in_others(kinds: &[Kind], tree: &Tree, places: &[usize]) -> Vec<usize> {
    let mut others = Vec::new();
    let mut around = vec![(tree.root_node(), 0..places.len(), false)];
    while let Some((node, all, is_result)) = around.pop() {
        let kind = kinds.get(usize::from(node.kind_id()));
        let is_result = match kind {
            Some(Kind::FunctionSignature | Kind::MethodSignature) => true,
            Some(Kind::TypeAnnotation | Kind::ObjectType) => is_result,
            _ => false,
        };
        let is_list = matches!(
            kind,
            Some(
                Kind::ClassBody
                    | Kind::EnumBody
                    | Kind::InterfaceBody
                    | Kind::Object
                    | Kind::ObjectType
                    | Kind::StatementBlock
            )
        ) && !is_result;
        let mut next = all.start;
        for child in node.children() {
            let rest = &places[next..all.end];
            if rest.is_empty() {
                break;
            }
            let before = next + rest.partition_point(|at| *at <= child.start_byte());
            let inside = next + rest.partition_point(|at| *at < child.end_byte());
            if !is_list {
                others.extend(next..before);
            }
            if before < inside {
                around.push((child, before..inside, is_result));
            }
            next = before.max(inside);
        }
        if !is_list {
            others.extend(next..all.end);
        }
    }
    others.sort_unstable();
    others
}
