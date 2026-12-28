//! Writes what names lead to, where the file has them.

use std::ops::Range;

use frigg_scip::{Definition, Target, Writer};

use crate::Php;
use crate::blade::Map;
use crate::syntax::Span;

/// Takes places in PHP code. If that is the PHP text of a template, they are somewhere else in the
/// file, and what the template does not have itself is left out.
pub(crate) struct Out<'a, 'o> {
    pub writer: &'a mut Writer<'o, Php>,
    pub map: Option<&'a Map>,
}

impl Out<'_, '_> {
    pub(crate) fn is_template(&self) -> bool {
        self.map.is_some()
    }

    fn place(&self, at: Span) -> Option<Range<usize>> {
        let at = at.start as usize..at.end as usize;
        match self.map {
            Some(map) => map.place(&at),
            None => Some(at),
        }
    }

    pub(crate) fn define(&mut self, at: Span, target: impl Into<Target>, what: Definition<'_>) {
        if let Some(at) = self.place(at) {
            self.writer.define(at, target, what);
        }
    }

    pub(crate) fn refer(&mut self, at: Span, target: impl Into<Target>) {
        if let Some(at) = self.place(at) {
            self.writer.refer(at, target);
        }
    }

    pub(crate) fn outside(&mut self, at: Span) {
        if let Some(at) = self.place(at) {
            self.writer.outside(at);
        }
    }

    pub(crate) fn open(&mut self, at: Span) {
        if let Some(at) = self.place(at) {
            self.writer.open(at);
        }
    }
}
