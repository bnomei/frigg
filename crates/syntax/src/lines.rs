//! Indexes line starts for error recovery and syntax tree positions. The parser
//! defers indexing until the first recovery cost needs it or the tree is built.

/// Zero-based source position. Only `\n` advances the row; columns count bytes,
/// not Unicode characters or display cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Point {
    pub row: usize,
    pub column: usize,
}

impl Point {
    #[must_use]
    pub const fn new(row: usize, column: usize) -> Self {
        Self { row, column }
    }
}

impl std::fmt::Display for Point {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "({}, {})", self.row, self.column)
    }
}

pub(crate) struct Lines<'a> {
    source: &'a [u8],
    starts: Option<LineStarts>,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(source: &'a [u8]) -> Self {
        Self {
            source,
            starts: None,
        }
    }

    /// The number of line breaks from `start` to `end`.
    pub(crate) fn between(&mut self, start: u32, end: u32) -> u32 {
        let source = self.source;
        let starts = self.starts.get_or_insert_with(|| LineStarts::new(source));
        starts.row(end) - starts.row(start)
    }

    pub(crate) fn finish(self) -> LineStarts {
        self.starts.unwrap_or_else(|| LineStarts::new(self.source))
    }
}

/// The offset of the first byte of each line but the first.
#[derive(Clone, Debug)]
pub(crate) struct LineStarts(Box<[u32]>);

impl LineStarts {
    fn new(source: &[u8]) -> Self {
        Self(
            memchr::memchr_iter(b'\n', source)
                .map(|newline| newline as u32 + 1)
                .collect(),
        )
    }

    fn row(&self, offset: u32) -> u32 {
        self.0.partition_point(|&start| start <= offset) as u32
    }

    pub(crate) fn point(&self, offset: u32) -> Point {
        let row = self.row(offset);
        let start = match row {
            0 => 0,
            row => self.0[row as usize - 1],
        };
        Point::new(row as usize, (offset - start) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_break_belongs_to_the_line_that_it_ends() {
        let mut lines = Lines::new(b"ab\n\ncd");
        assert_eq!(lines.between(0, 2), 0);
        assert_eq!(lines.between(0, 3), 1);
        assert_eq!(lines.between(3, 6), 1);
        let starts = lines.finish();
        let points: Vec<_> = (0..=6)
            .map(|offset| starts.point(offset))
            .map(|point| (point.row, point.column))
            .collect();
        assert_eq!(
            points,
            [(0, 0), (0, 1), (0, 2), (1, 0), (2, 0), (2, 1), (2, 2)]
        );
    }
}
