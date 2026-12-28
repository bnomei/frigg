//! Blade templates as PHP code.
//!
//! The PHP in a template is spread over echoes, arguments of directives, attributes of components
//! and blocks. [`Template::read`] puts these parts into one PHP text, with the control structures
//! that directives stand for around them. Then templates need nothing of their own to find out what
//! names mean: `@foreach ($users as $user)` says what `$user` is because it is a `foreach`.
//!
//! Parts are copied as they are written, and [`Map`] knows where each comes from. The code between
//! them comes from nowhere, so what is found there is not written into the index.

use std::ops::Range;

use frigg_blade_syntax::{Node, is_known, parse};

/// Whether a file is a template.
pub(crate) fn is_template(path: &str) -> bool {
    path.ends_with(".blade.php")
}

/// Calls of functions that begin like this stand for directives.
pub(crate) const DIRECTIVE: &str = "__blade";

const START: &str = "<?php\n";

/// How many scripts and comments can be inside of each other. Each is read again for the PHP in it.
const MAX_PARTS: usize = 3;

/// Text that the template and its PHP text have both.
#[derive(Debug, Clone, Copy)]
struct Piece {
    /// Where it is in the PHP text.
    at: usize,
    /// Where it is in the template.
    from: usize,
    length: usize,
}

/// Where the parts of a PHP text are in a template.
#[derive(Debug, Default)]
pub(crate) struct Map(Vec<Piece>);

impl Map {
    /// The place in the template. `None` if it is not from there, at least not as a whole.
    pub(crate) fn place(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let after = self.0.partition_point(|piece| piece.at <= range.start);
        let piece = self.0.get(after.checked_sub(1)?)?;
        let start = range.start - piece.at;
        let end = range.end.checked_sub(piece.at)?;
        (end <= piece.length).then(|| piece.from + start..piece.from + end)
    }
}

/// PHP code of a template.
#[derive(Debug, Default)]
pub(crate) struct Code {
    pub text: String,
    pub map: Map,
}

/// A template with everything in it that has names.
#[derive(Debug, Default)]
pub(crate) struct Template {
    pub code: Code,
    /// The names in the tags of components, without `x-`.
    pub components: Vec<Range<usize>>,
    /// The names of components that Livewire finds.
    pub livewire: Vec<Range<usize>>,
    /// PHP code that cannot stand in the text, for example because its brackets do not match.
    pub broken: Vec<Range<usize>>,
}

/// A block that has not ended yet.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    /// Whether there was an `@else`.
    If(bool),
    /// A `@forelse` before its `@empty`.
    ForElse,
    Switch,
    Other,
}

struct Reader<'s> {
    source: &'s str,
    out: Template,
    /// Imports have to be in front of everything else.
    imports: Code,
    open: Vec<Open>,
}

/// Marks everything in some code as open, given as a text of its own.
pub(crate) fn broken_code(source: &str, code: &Range<usize>) -> Code {
    let mut out = Code {
        text: START.to_owned(),
        map: Map::default(),
    };
    out.copy(source, code);
    out
}

impl Code {
    fn copy(&mut self, source: &str, range: &Range<usize>) {
        self.map.0.push(Piece {
            at: self.text.len(),
            from: range.start,
            length: range.len(),
        });
        self.text.push_str(source.get(range.clone()).unwrap_or(""));
    }
}

impl Template {
    /// Reads a template. This takes about as long as parsing its PHP text.
    pub(crate) fn read(source: &str) -> Self {
        let mut reader = Reader {
            source,
            out: Self::default(),
            imports: Code {
                text: START.to_owned(),
                map: Map::default(),
            },
            open: Vec::new(),
        };
        reader.part(0..source.len(), 0);
        let Reader {
            mut out, imports, ..
        } = reader;
        for piece in &mut out.code.map.0 {
            piece.at += imports.text.len();
        }
        out.code.map.0.splice(0..0, imports.map.0);
        out.code.text.insert_str(0, &imports.text);
        out
    }
}

/// The arguments behind the directive `at`.
fn arguments(nodes: &[Node], at: usize) -> Option<Range<usize>> {
    let mut nodes = nodes[at + 1..].iter();
    let start = nodes.next().filter(|node| node.kind == "(")?.range.end;
    let mut end = start;
    for node in nodes {
        match node.kind {
            "parameter" => end = node.range.end,
            "," => {}
            _ => break,
        }
    }
    (end > start).then_some(start..end)
}

impl<'s> Reader<'s> {
    fn text(&self, range: &Range<usize>) -> &'s str {
        self.source.get(range.clone()).unwrap_or("")
    }

    fn add(&mut self, text: &str) {
        self.out.code.text.push_str(text);
    }

    /// Reads a part of the template. Blocks that begin in it end with it.
    fn part(&mut self, range: Range<usize>, depth: usize) {
        if depth == MAX_PARTS {
            return self.out.broken.push(range);
        }
        let mut nodes = parse(self.text(&range)).nodes;
        for node in &mut nodes {
            node.range.start += range.start;
            node.range.end += range.start;
        }
        let around = self.open.len();
        let mut at = 1;
        while at < nodes.len() {
            at = self.node(&nodes, at, depth);
        }
        while self.open.len() > around {
            self.open.pop();
            self.add("}\n");
        }
    }

    /// Adds code with something around it. If it cannot stand there, a call takes its place that
    /// says that nobody knows what happens.
    fn wrap(&mut self, before: &str, code: &Range<usize>, after: &str) {
        self.add(before);
        if is_whole(self.text(code)) {
            self.out.code.copy(self.source, code);
        } else {
            self.unknown(code);
        }
        // The code can end with a comment.
        self.add("\n");
        self.add(after);
    }

    /// Code that cannot stand in the text. It can change all variables that it mentions.
    fn unknown(&mut self, code: &Range<usize>) {
        self.out.broken.push(code.clone());
        self.add(DIRECTIVE);
        self.add("_unknown(");
        for part in self.text(code).split('$').skip(1) {
            let is_part = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
            let length = part.find(|letter| !is_part(letter)).unwrap_or(part.len());
            if part.starts_with(|letter: char| letter.is_ascii_alphabetic() || letter == '_') {
                self.add("$");
                self.add(&part[..length]);
                self.add(", ");
            }
        }
        self.add(")");
    }

    /// Reads a node and returns the next one to look at.
    fn node(&mut self, nodes: &[Node], at: usize, depth: usize) -> usize {
        let node = &nodes[at];
        let name = || {
            let text = self.text(&node.range).trim_start();
            text.strip_prefix('@').unwrap_or(text)
        };
        match node.kind {
            "comment" => {
                self.comment(&node.range, depth);
                return node.next;
            }
            // Blade is not looked for in it.
            "verbatim" => return node.next,
            "raw_text" => self.part(node.range.clone(), depth + 1),
            "php_only" => self.php(nodes, at),
            "directive_start" => self.block(name(), arguments(nodes, at)),
            "directive" | "keyword" => self.directive(name(), arguments(nodes, at)),
            "directive_end" => {
                let is_alone = node
                    .parent
                    .is_some_and(|around| nodes[around].kind == "ERROR");
                let is_php = name().eq_ignore_ascii_case("endphp");
                if !is_alone && !is_php && self.open.pop().is_some() {
                    self.add("}\n");
                }
            }
            "tag_name" => self.tag(nodes, at),
            _ => {}
        }
        at + 1
    }

    /// Comments of Blade can say what variables are. Those of HTML are in the page, with what the
    /// PHP in them prints.
    fn comment(&mut self, range: &Range<usize>, depth: usize) {
        let text = self.text(range);
        let Some(inner) = text.strip_prefix("{{--") else {
            let end = range.end - if text.ends_with("-->") { 3 } else { 0 };
            let start = range.start + if text.starts_with("<!--") { 4 } else { 2 };
            return self.part(start.min(end)..end, depth + 1);
        };
        let inner = inner.strip_suffix("--}}").unwrap_or(inner);
        if inner.contains("@var") && !inner.contains("*/") {
            let start = range.start + "{{--".len();
            self.add("/** ");
            self.out
                .code
                .copy(self.source, &(start..start + inner.len()));
            // It says something about the statement behind it, and that can be another comment.
            self.add("*/;\n");
        }
    }

    /// The content of an echo or of a block of PHP.
    fn php(&mut self, nodes: &[Node], at: usize) {
        let sign = &nodes[at - 1];
        let before = match sign.kind {
            "{{" | "{!!" => "echo ",
            "php_tag" => match self.text(&sign.range).trim_start() {
                "<?=" => "echo ",
                "<?php" => "",
                // It is something else, such as `<?xml ... ?>`.
                _ => return,
            },
            _ => "",
        };
        self.wrap(before, &nodes[at].range, ";\n");
    }

    /// A directive without an end.
    fn directive(&mut self, name: &str, arguments: Option<Range<usize>>) {
        let lower = name.to_ascii_lowercase();
        match (&*lower, arguments) {
            ("php", Some(code)) => self.wrap("", &code, ";\n"),
            ("else", None) => self.branch("", None),
            ("empty", None) => {
                if let Some(open @ Open::ForElse) = self.open.last_mut() {
                    *open = Open::Other;
                    self.add("}\n{\n");
                }
            }
            ("case", Some(value)) if self.open.last() == Some(&Open::Switch) => {
                self.wrap("case ", &value, ":\n");
            }
            ("default", None) if self.open.last() == Some(&Open::Switch) => {
                self.add("default:\n");
            }
            ("break" | "continue", None) => {
                self.add(&lower);
                self.add(";\n");
            }
            ("break" | "continue", Some(value)) => match self.text(&value).trim().parse::<u32>() {
                Ok(levels) => self.add(&format!("{lower} {levels};\n")),
                Err(_) => self.wrap("if (", &value, &format!(") {lower};\n")),
            },
            ("use", Some(value)) => self.import(&value),
            // Their ends are missing.
            ("for" | "foreach" | "forelse" | "while" | "switch", Some(value)) => {
                self.unknown(&value);
                self.add(";\n");
            }
            (_, arguments) if lower.starts_with("else") => self.branch(&lower, arguments),
            (_, Some(arguments)) => self.call(name, &lower, &arguments),
            (_, None) => {}
        }
    }

    /// Adds the arguments of a directive as those of a call.
    fn call(&mut self, name: &str, lower: &str, arguments: &Range<usize>) {
        let text = self.text(arguments).trim_start();
        // Rules of CSS look like directives.
        if !is_known(name) && !text.starts_with(['\'', '"', '[', '\\']) && !text.contains('$') {
            return;
        }
        let kind = match lower {
            "extends" | "include" | "includeif" | "includeisolated" | "component" => "_view",
            "includewhen" | "includeunless" => "_view_when",
            "includefirst" | "extendsfirst" => "_view_first",
            "each" => "_view_each",
            "props" | "aware" => "_props",
            "inject" => "_inject",
            "livewire" => "_livewire",
            _ => "",
        };
        self.wrap(&format!("{DIRECTIVE}{kind}("), arguments, ");\n");
    }

    /// A directive with an end.
    fn block(&mut self, name: &str, arguments: Option<Range<usize>>) {
        let lower = name.to_ascii_lowercase();
        let mut open = Open::Other;
        match (&*lower, arguments) {
            // The code comes as a node of its own.
            ("php", _) => return,
            ("foreach" | "forelse" | "for", Some(value)) => {
                let before = match is_whole(self.text(&value)) {
                    false => "while (",
                    true if lower == "for" => "for (",
                    true => "foreach (",
                };
                self.wrap(before, &value, ") {\n");
                if lower == "forelse" {
                    open = Open::ForElse;
                }
            }
            ("while", Some(value)) => self.wrap("while (", &value, ") {\n"),
            ("switch", Some(value)) => {
                // Something can stand in front of the first case.
                self.wrap("switch (", &value, ") {\ncase 0:\n");
                open = Open::Switch;
            }
            (kind, arguments) if is_condition(kind) => {
                open = Open::If(false);
                let (before, after) = match kind {
                    "if" => ("if (", ") {\n"),
                    "unless" => ("if (!(", ")) {\n"),
                    "isset" => ("if (isset(", ")) {\n"),
                    "empty" => ("if (empty(", ")) {\n"),
                    _ => ("if (__blade(", ")) {\n"),
                };
                match arguments {
                    Some(value) => self.wrap(before, &value, after),
                    None => self.add("if (__blade()) {\n"),
                }
            }
            (_, arguments) => {
                if let Some(arguments) = arguments {
                    self.call(name, &lower, &arguments);
                }
                // This runs once, with the variables that are there.
                self.add("{\n");
            }
        }
        self.open.push(open);
    }

    /// `@else`, or `@elseif` and its relatives with a condition.
    fn branch(&mut self, name: &str, condition: Option<Range<usize>>) {
        let has_condition = !name.is_empty();
        let Some(Open::If(has_else)) = self.open.last_mut() else {
            if let Some(condition) = condition {
                self.wrap("__blade(", &condition, ");\n");
            }
            return;
        };
        if *has_else {
            self.add("}\n{\n");
            return;
        }
        *has_else = !has_condition;
        match condition {
            _ if !has_condition => self.add("} else {\n"),
            Some(value) if name == "elseif" => self.wrap("} elseif (", &value, ") {\n"),
            Some(value) => self.wrap("} elseif (__blade(", &value, ")) {\n"),
            None => self.add("} elseif (__blade()) {\n"),
        }
    }

    /// `@use('App\Models\User', 'Account')`
    fn import(&mut self, arguments: &Range<usize>) {
        let text = self.text(arguments);
        let mut names = Vec::new();
        let mut rest = 0;
        while let Some(start) = text[rest..].find(['\'', '"']).map(|at| rest + at + 1) {
            let quote = &text[start - 1..start];
            let Some(length) = text[start..].find(quote) else {
                break;
            };
            names.push(start..start + length);
            rest = start + length + 1;
        }
        if names.is_empty() {
            // Without quotes, they are written as in PHP.
            names.push(0..text.len());
        }
        let is_name = |range: &Range<usize>| {
            let is_part = |letter: char| {
                letter.is_alphanumeric()
                    || matches!(letter, '_' | '\\' | '{' | '}' | ',')
                    || letter.is_whitespace()
            };
            let text = &text[range.clone()];
            !text.trim().is_empty() && text.chars().all(is_part) && is_whole(text)
        };
        if names.len() > 2 || !names.iter().all(is_name) {
            return self.out.broken.push(arguments.clone());
        }
        for (before, name) in ["use ", " as "].iter().zip(names) {
            self.imports.text.push_str(before);
            // `'App\\Models\\User'` has two for each `\`.
            let mut from = arguments.start + name.start;
            for piece in text[name].split_inclusive("\\\\") {
                let length = piece.len() - usize::from(piece.ends_with("\\\\"));
                self.imports.copy(self.source, &(from..from + length));
                from += piece.len();
            }
        }
        self.imports.text.push_str(";\n");
    }

    /// The name in a tag, and the attributes behind it.
    fn tag(&mut self, nodes: &[Node], at: usize) {
        let node = &nodes[at];
        let (name, range) = (self.text(&node.range), node.range.clone());
        if let Some(name) = name.strip_prefix("x-").or_else(|| name.strip_prefix("x:")) {
            if name != "slot" && !name.starts_with("slot:") && !name.is_empty() {
                self.out.components.push(range.start + 2..range.end);
            }
        } else if name.starts_with("livewire:") {
            let start = range.start + "livewire:".len();
            self.out.livewire.push(start..range.end);
        } else {
            return;
        }
        let Some(around) = node.parent else { return };
        let mut next = node.next;
        while next < nodes[around].next {
            if nodes[next].kind == "attribute" {
                self.attribute(&nodes[next + 1..nodes[next].next]);
            }
            next = nodes[next].next;
        }
    }

    /// Attributes with `:` in front have PHP as their value.
    fn attribute(&mut self, parts: &[Node]) {
        let part = |kind: &str| parts.iter().find(|part| part.kind == kind);
        let Some(name) = part("attribute_name") else {
            return;
        };
        let text = self.text(&name.range);
        if text.starts_with(":$") {
            return self.wrap("__blade(", &(name.range.start + 1..name.range.end), ");\n");
        }
        if !text.starts_with(':') || text.starts_with("::") {
            return;
        }
        let Some(value) = part("quoted_attribute_value") else {
            return;
        };
        let text = self.text(&value.range);
        let quote = text.chars().next().unwrap_or(' ');
        let inner = text.get(1..).and_then(|text| text.strip_suffix(quote));
        if let Some(inner) = inner.filter(|inner| !inner.contains("{{")) {
            let start = value.range.start + 1;
            self.wrap("__blade(", &(start..start + inner.len()), ");\n");
        }
    }
}

/// Whether a block runs only if something holds.
fn is_condition(name: &str) -> bool {
    matches!(
        name,
        "if" | "unless"
            | "isset"
            | "empty"
            | "auth"
            | "guest"
            | "can"
            | "canany"
            | "cannot"
            | "env"
            | "production"
            | "error"
            | "session"
            | "hassection"
            | "sectionmissing"
            | "once"
            | "pushonce"
            | "prependonce"
            | "pushif"
    )
}

/// The length of a text such as `<<<END`, up to the line that starts with its word.
fn heredoc(code: &str) -> Option<usize> {
    let is_part = |letter: char| letter.is_alphanumeric() || letter == '_';
    let (first, _) = code.split_once('\n')?;
    let word = first[3..].trim().trim_matches(['"', '\'']);
    if word.is_empty() || !word.chars().all(is_part) {
        return None;
    }
    let mut at = first.len() + 1;
    for line in code[at..].split_inclusive('\n') {
        let rest = line.trim_start().strip_prefix(word);
        if let Some(rest) = rest.filter(|rest| !rest.starts_with(is_part)) {
            return Some(at + line.len() - rest.len());
        }
        // Code in the text can have another one with the same word.
        if line.contains("<<<") {
            return None;
        }
        at += line.len();
    }
    None
}

/// Whether some code can stand between other code: everything that begins in it ends there, and
/// nothing else does.
fn is_whole(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut open = Vec::new();
    let mut at = 0;
    // The last byte that is no space and in no comment.
    let mut last = b' ';
    while at < bytes.len() {
        let rest = &bytes[at..];
        let mut is_comment = false;
        match bytes[at] {
            quote @ (b'\'' | b'"' | b'`') => {
                at += 1;
                while at < bytes.len() && bytes[at] != quote {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                if at >= bytes.len() {
                    return false;
                }
            }
            // An echo in the arguments of a directive is a mistake.
            b'{' if rest.starts_with(b"{{") => return false,
            b'(' | b'[' | b'{' => open.push(rest[0]),
            b')' | b']' | b'}' => {
                let wanted = match rest[0] {
                    b')' => b'(',
                    b']' => b'[',
                    _ => b'{',
                };
                if open.pop() != Some(wanted) {
                    return false;
                }
            }
            b'/' if rest.starts_with(b"/*") => {
                let Some(length) = code[at + 2..].find("*/") else {
                    return false;
                };
                at += length + 3;
                is_comment = true;
            }
            b'/' | b'#'
                if rest.starts_with(b"//") || rest[0] == b'#' && !rest.starts_with(b"#[") =>
            {
                let length = rest.iter().position(|byte| *byte == b'\n');
                let line = &rest[..length.unwrap_or(rest.len())];
                if line.windows(2).any(|pair| pair == b"?>") {
                    return false;
                }
                at += line.len();
                is_comment = true;
            }
            b'<' if rest.starts_with(b"<<<") => match heredoc(&code[at..]) {
                Some(length) => at += length - 1,
                None => return false,
            },
            b'?' if rest.starts_with(b"?>") => return false,
            _ => {}
        }
        if let Some(byte) = bytes.get(at).filter(|byte| !byte.is_ascii_whitespace())
            && !is_comment
        {
            last = *byte;
        }
        at += 1;
    }
    // `foreach (...):` in one block of PHP ends in another one.
    let first = code.trim_ascii_start();
    let is_end = ["end", "else", "case ", "default:"];
    let is_end = is_end.iter().any(|word| first.starts_with(word)) && first.ends_with([';', ':']);
    open.is_empty() && last != b':' && !is_end
}
