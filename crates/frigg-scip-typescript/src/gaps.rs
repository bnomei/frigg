//! Isolates syntax errors to prevent parser recovery from changing declaration scopes.
//! An unfinished `run() {` can absorb later members or classes. Indentation identifies
//! candidate boundaries; fragments that cannot parse independently become gaps whose
//! declarations and references remain uncertain.

use std::ops::Range;

use frigg_syntax::Tree;

use crate::syntax::{Dialect, Kind, parse_all};

/// Relative budget weight of parsing versus copying source bytes.
const COPIES: usize = 16;

/// Maximum recovery depth for nested blocks.
const MAX_BLOCKS: usize = 32;

/// Nonempty line outside multiline comments and strings.
struct Line {
    start: usize,
    indent: usize,
    /// Whether a statement, a member or a property can begin here.
    begins: bool,
    /// `{` is the last thing in it, apart from comments.
    opens: bool,
    /// Minimum indentation including continuation lines of a multiline string.
    lowest: usize,
}

/// Unparseable ranges in source order.
#[derive(Debug, Clone, Default)]
pub(crate) struct Gaps {
    pub places: Vec<Range<usize>>,
    /// Starts of gaps that may contain code from enclosing blocks.
    pub open: Vec<usize>,
}

struct Finder<'t> {
    dialect: Dialect,
    text: &'t str,
    lines: Vec<Line>,
    /// Remaining byte budget. Unexamined fragments become gaps.
    left: usize,
    gaps: Vec<(Range<usize>, bool)>,
}

/// Locate unparseable ranges using the original error tree for line boundaries.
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
    // Ignore line breaks inside multiline comments and strings.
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

/// Could this line start an independent fragment?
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

    /// Accept the assembled fragment only if it parses without errors.
    fn read(&mut self, parts: &[&str]) -> Option<Tree> {
        let length = parts.iter().map(|part| part.len()).sum::<usize>();
        // Charge fixed parser setup in addition to input length.
        self.take(length + 200)?;
        let tree = parse_all(self.dialect, &parts.concat())?;
        if tree.root_node().has_error() {
            // Charge extra for parser recovery.
            self.take(length);
            return None;
        }
        Some(tree)
    }

    fn take(&mut self, bytes: usize) -> Option<()> {
        let left = self.left.checked_sub(bytes);
        self.left = left.unwrap_or(0);
        left.map(|_| ())
    }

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

    /// Skip the initial parse if the fragment is already known to be malformed.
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
        // If the smaller half parses, subdivide the larger one without parsing it as a whole.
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

    /// Search nested blocks. `None` means the entire fragment is a gap.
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
        // The enclosing syntax must parse independently of its block contents.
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

    /// Strip block interiors while preserving the enclosing syntax.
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
    /// Original block positions.
    places: Vec<usize>,
}

/// Return indices of positions outside statement, member or property lists, preserving
/// source order. Only direct list items can be removed independently. For example, `f(): {`
/// could be an unfinished return annotation rather than a block of members.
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
