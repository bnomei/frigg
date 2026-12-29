//! Java that the grammar does not know, written so that it does.
//!
//! Every change keeps the length of the text, so all places stay right, and the reader looks at the
//! first text to see what was there.

use crate::ast::Span;
use crate::lexer::{self, JavaPart};

/// Changes what the grammar cannot read. Returns `None` if there is nothing like that.
pub(crate) fn repair(text: &str) -> Option<String> {
    let mut repair = Repair {
        text,
        bytes: text.as_bytes().to_vec(),
        words: lexer::all_java_names(text),
        is_changed: false,
    };
    repair.annotations_of_varargs();
    repair.literals();
    let mut at = 0;
    while at < repair.words.len() {
        at = repair.word(at).max(at + 1);
    }
    let Repair {
        bytes, is_changed, ..
    } = repair;
    is_changed.then(|| String::from_utf8(bytes).ok()).flatten()
}

struct Repair<'s> {
    text: &'s str,
    bytes: Vec<u8>,
    words: Vec<Span>,
    is_changed: bool,
}

impl<'s> Repair<'s> {
    fn text(&self, start: u32, end: u32) -> &'s str {
        self.text
            .get(start as usize..end as usize)
            .unwrap_or_default()
    }

    fn name(&self, word: usize) -> &'s str {
        self.words
            .get(word)
            .map_or("", |span| self.text(span.start, span.end))
    }

    /// What is between a word and the next one, without the space around it.
    fn behind(&self, word: usize) -> &'s str {
        let Some(span) = self.words.get(word) else {
            return "";
        };
        let end = self.words.get(word + 1).map(|next| next.start);
        let end = end.unwrap_or(self.text.len() as u32);
        self.text(span.end, end).trim()
    }

    fn put(&mut self, start: u32, end: u32, byte: u8) {
        self.bytes[start as usize..end as usize].fill(byte);
        self.is_changed = true;
    }

    /// `Object @Nullable ... values`.
    fn annotations_of_varargs(&mut self) {
        let is_part = |char: &char| char.is_alphanumeric() || matches!(char, '_' | '$' | '.');
        for (dots, _) in self.text.match_indices("...") {
            let mut end = dots;
            loop {
                let before = self.text[..end].trim_end();
                // Long rows of dots are looked at once for each of them.
                let name = before.chars().rev().take(200).take_while(is_part);
                let start = before.len() - name.map(char::len_utf8).sum::<usize>();
                let is_annotation = start < before.len() && before[..start].ends_with('@');
                if !is_annotation || self.bytes[start - 1] == b' ' {
                    break;
                }
                self.put(start as u32 - 1, before.len() as u32, b' ');
                end = start - 1;
            }
        }
    }

    /// `00d`, `1__0`, and text blocks that end behind what looks like a comment.
    fn literals(&mut self) {
        for number in lexer::java_literals(self.text, JavaPart::Number) {
            let digits = self.text(number.start, number.end).as_bytes();
            for (at, pair) in (number.start..).zip(digits.windows(2)) {
                if pair == b"__" {
                    self.put(at, at + 1, b'0');
                }
            }
            let is_float = digits.iter().any(|byte| b"dDeEfF".contains(byte));
            if is_float && matches!(digits, [b'0', b'0'..=b'9' | b'_', ..]) {
                self.put(number.start, number.start + 1, b'1');
            }
        }
        for literal in lexer::java_literals(self.text, JavaPart::Text) {
            let text = self.text(literal.start, literal.end);
            if text.starts_with("\"\"\"") {
                for (at, _) in text.match_indices('/') {
                    let at = literal.start + at as u32;
                    self.put(at, at + 1, b' ');
                }
            }
        }
    }

    /// Looks at the code that starts with a word, and returns the first one behind it.
    fn word(&mut self, at: usize) -> usize {
        let next = at + 1;
        match self.name(at) {
            "import" if self.behind(at).is_empty() && self.name(next) == "module" => {
                if self.behind(next).is_empty() {
                    let module = self.words[next];
                    self.put(module.start, module.end, b' ');
                }
                next + 1
            }
            // The grammar only knows them at the start of a constructor.
            "super" | "this" if self.behind(at).starts_with('(') && self.starts_statement(at) => {
                let start = self.words[at].start;
                self.put(start, start + 1, b'_');
                next
            }
            "instanceof" if self.behind(at).is_empty() => self.pattern(next),
            "case" if self.behind(at).is_empty() => self.label(next),
            _ => next,
        }
    }

    fn starts_statement(&self, at: usize) -> bool {
        if at == 0 {
            return false;
        }
        let mut last = None;
        let mut rest = self.behind(at - 1);
        while let Some(sign) = rest.chars().next() {
            let comment = if rest.starts_with("//") {
                Some("\n")
            } else if rest.starts_with("/*") {
                Some("*/")
            } else {
                last = Some(sign).filter(|sign| !sign.is_whitespace()).or(last);
                None
            };
            rest = match comment {
                Some(end) => rest.split_once(end).map_or("", |(_, rest)| rest),
                None => &rest[sign.len_utf8()..],
            };
        }
        matches!(last, Some(';' | '{' | '}'))
    }

    /// `a.B(C c, d.E(F f))`, and only the names in front if nothing is in parentheses.
    fn pattern(&mut self, at: usize) -> usize {
        let mut at = at;
        let mut open = 0usize;
        loop {
            // The names of one type.
            let start = at;
            while self.behind(at) == "." && at + 1 < self.words.len() {
                at += 1;
            }
            let behind = self.behind(at);
            if behind.starts_with('(') {
                for word in start..at {
                    let (dot, next) = (self.words[word].end, self.words[word + 1].start);
                    self.put(dot, next, b'_');
                }
            }
            let mut signs = behind.chars();
            let is_over = signs.any(|sign| {
                match sign {
                    '(' => open += 1,
                    ')' => open = open.saturating_sub(1),
                    _ => {}
                }
                open == 0
            });
            at += 1;
            if is_over || open == 0 || at >= self.words.len() {
                return at;
            }
            if self.name(at) == "final" {
                self.put(self.words[at].start, self.words[at].end, b' ');
                at += 1;
            }
            // `@A.B C c`.
            if behind.ends_with('@') {
                let sign = self.text[..self.words[at].start as usize].trim_end().len() as u32 - 1;
                while self.behind(at) == "." && at + 1 < self.words.len() {
                    at += 1;
                }
                if self.behind(at).is_empty() {
                    self.put(sign, self.words[at].end, b' ');
                    at += 1;
                }
            }
        }
    }

    /// `case A a, B(C c), D _ ->`.
    fn label(&mut self, at: usize) -> usize {
        let mut unnamed = Vec::new();
        let mut has_several = false;
        let mut has_parts = false;
        let mut at = at;
        while at < self.words.len() {
            let start = at;
            at = self.pattern(at);
            has_parts |= (start..at).any(|word| self.behind(word).starts_with('('));
            // The signs behind the last word of the pattern, which can be its name.
            let mut behind = self.behind(at - 1);
            while behind.is_empty() && at < self.words.len() {
                if self.name(at) == "_" {
                    unnamed.push(at);
                }
                behind = self.behind(at);
                at += 1;
            }
            let behind = behind.trim_start_matches([')', ' ']);
            if behind != "," {
                break;
            }
            has_several = true;
        }
        // As a list of values it can be read. With parts, it would look like a call.
        let is_list = has_several && !has_parts;
        for word in unnamed.into_iter().filter(|_| is_list) {
            let span = self.words[word];
            self.put(span.start, span.end, b' ');
        }
        at
    }
}
