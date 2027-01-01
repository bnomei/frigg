//! Lower Blade expressions and directives to a single PHP control flow for name resolution.
//! Only verbatim fragments map back to the template; synthetic wrappers produce no index entries.

use std::ops::Range;

use frigg_blade_syntax::{Node, is_known, parse};

use crate::facts::Space;
use crate::lower::is_identifier;
use crate::syntax::{Kind, NodeExt};

pub(crate) fn is_template(path: &str) -> bool {
    path.ends_with(".blade.php")
}

/// Find named PHP functions in Blade. Each byte range starts at the function name
/// in the original template and extends through the body. Skip declarations with
/// parse errors or spanning more than one verbatim fragment.
pub fn blade_function_definitions(source: &str) -> Vec<(&str, Range<usize>)> {
    const KEYWORD: &[u8] = b"function";
    if !source
        .as_bytes()
        .windows(KEYWORD.len())
        .any(|word| word.eq_ignore_ascii_case(KEYWORD))
    {
        return Vec::new();
    }
    let code = Template::read(source).code;
    let Some(tree) = crate::syntax::parse(&code.text) else {
        return Vec::new();
    };
    tree.root_node()
        .descendants()
        .filter(|node| node.k() == Kind::FunctionDefinition && !node.has_error())
        .filter_map(|node| {
            let declaration = code.map.place(&node.byte_range())?;
            let name = code.map.place(&node.field("name")?.byte_range())?;
            Some((source.get(name.clone())?, name.start..declaration.end))
        })
        .collect()
}

/// Prefix for synthetic calls recognized by the directive resolver.
pub(crate) const DIRECTIVE: &str = "__blade";

const START: &str = "<?php\n";

/// Limit recursive parsing of scripts and comments that can contain Blade syntax.
const MAX_PARTS: usize = 3;

/// A verbatim fragment shared by the template and synthesized PHP.
#[derive(Debug, Clone, Copy)]
struct Piece {
    /// Byte offset in the synthesized PHP.
    at: usize,
    /// Byte offset in the original template.
    from: usize,
    length: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Map(Vec<Piece>);

impl Map {
    /// Map only ranges contained in a single verbatim fragment.
    pub(crate) fn place(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let after = self.0.partition_point(|piece| piece.at <= range.start);
        let piece = self.0.get(after.checked_sub(1)?)?;
        let start = range.start - piece.at;
        let end = range.end.checked_sub(piece.at)?;
        (end <= piece.length).then(|| piece.from + start..piece.from + end)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Code {
    pub text: String,
    pub map: Map,
}

#[derive(Debug, Default)]
pub(crate) struct Template {
    pub code: Code,
    /// Custom directive names excluding `@`, independent of their PHP arguments.
    pub directives: Vec<Range<usize>>,
    /// Component name spans exclude the `x-` or `x:` prefix.
    pub components: Vec<Range<usize>>,
    pub livewire: Vec<Range<usize>>,
    /// Only the action method or model property, not modifiers, arguments or nested keys.
    pub wire_members: Vec<(Space, Range<usize>)>,
    /// One witness suffices to keep potential targets open for the whole template.
    pub dynamic_action: Option<Range<usize>>,
    /// Fragments with unmatched delimiters or other unsafe boundaries.
    pub broken: Vec<Range<usize>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    /// True after the final `@else`.
    If(bool),
    /// `@forelse` awaiting `@empty`.
    ForElse,
    Switch,
    Other,
}

struct Reader<'s> {
    source: &'s str,
    out: Template,
    /// Hoist Blade imports ahead of the generated statements.
    imports: Code,
    open: Vec<Open>,
}

/// Isolate malformed PHP for open-name lookup so unmatched delimiters cannot
/// consume adjacent fragments.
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

    /// Close blocks opened in this fragment before returning to the enclosing template.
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

    fn wrap(&mut self, before: &str, code: &Range<usize>, after: &str) {
        self.add(before);
        if is_whole(self.text(code)) {
            self.out.code.copy(self.source, code);
        } else {
            self.unknown(code);
        }
        // Keep a trailing line comment from swallowing the wrapper.
        self.add("\n");
        self.add(after);
    }

    /// Model an isolated fragment as a possible write to every variable it mentions.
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

    fn node(&mut self, nodes: &[Node], at: usize, depth: usize) -> usize {
        let node = &nodes[at];
        let name = || {
            let text = self.source[node.range.clone()].trim_start();
            text.strip_prefix('@').unwrap_or(text)
        };
        if matches!(node.kind, "directive" | "directive_start") && !is_known(name()) {
            self.out
                .directives
                .push(node.range.end - name().len()..node.range.end);
        }
        match node.kind {
            "comment" => {
                self.comment(&node.range, depth);
                return node.next;
            }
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
            // Ordinary HTML tags can have Livewire bindings. Embedded scripts and comments cannot.
            "attribute" if depth == 0 => self.wire(&node.range),
            _ => {}
        }
        at + 1
    }

    /// Blade comments contribute only `@var` hints; HTML comments can contain executable PHP.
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
            // Give each `@var` its own statement, even between adjacent comments.
            self.add("*/;\n");
        }
    }

    fn php(&mut self, nodes: &[Node], at: usize) {
        let sign = &nodes[at - 1];
        let before = match sign.kind {
            "{{" | "{!!" => "echo ",
            "php_tag" => match self.text(&sign.range).trim_start() {
                "<?=" => "echo ",
                "<?php" => "",
                // Exclude non-PHP processing instructions such as `<?xml ... ?>`.
                _ => return,
            },
            _ => "",
        };
        self.wrap(before, &nodes[at].range, ";\n");
    }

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
            // An unmatched directive must not change the surrounding control flow.
            ("for" | "foreach" | "forelse" | "while" | "switch", Some(value)) => {
                self.unknown(&value);
                self.add(";\n");
            }
            (_, arguments) if lower.starts_with("else") => self.branch(&lower, arguments),
            (_, Some(arguments)) => self.call(name, &lower, &arguments),
            (_, None) => {}
        }
    }

    fn call(&mut self, name: &str, lower: &str, arguments: &Range<usize>) {
        let text = self.text(arguments).trim_start();
        // Avoid interpreting CSS at-rules as custom Blade directives.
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
            "lang" => "_lang",
            _ => "",
        };
        self.wrap(&format!("{DIRECTIVE}{kind}("), arguments, ");\n");
    }

    fn block(&mut self, name: &str, arguments: Option<Range<usize>>) {
        let lower = name.to_ascii_lowercase();
        let mut open = Open::Other;
        match (&*lower, arguments) {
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
                // A synthetic case lets PHP parse content before the first `@case`.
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
                // Model unrecognized blocks as straight-line code in the current scope.
                self.add("{\n");
            }
        }
        self.open.push(open);
    }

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
            // Unquoted `@use` arguments follow PHP import syntax.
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
            // Collapse escaped namespace separators without shifting subsequent source spans.
            let mut from = arguments.start + name.start;
            for piece in text[name].split_inclusive("\\\\") {
                let length = piece.len() - usize::from(piece.ends_with("\\\\"));
                self.imports.copy(self.source, &(from..from + length));
                from += piece.len();
            }
        }
        self.imports.text.push_str(";\n");
    }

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

    /// Livewire bindings are separate from the PHP in any embedded Blade echoes.
    fn wire(&mut self, range: &Range<usize>) {
        const EVENTS: &[&str] = &[
            "click", "dblclick", "submit", "change", "input", "blur", "focus", "keydown", "keyup",
            "keypress", "init", "poll",
        ];
        let Some((attribute, value)) = self
            .text(range)
            .strip_prefix("wire:")
            .and_then(|s| s.split_once('='))
        else {
            return;
        };
        let mut modifiers = attribute.trim_end().split('.');
        let binding = modifiers.next().unwrap_or_default();
        if binding != "model" && !EVENTS.contains(&binding) {
            return;
        }
        let value = value.trim_start();
        let (start, value) = match value.strip_prefix(['\'', '"']) {
            Some(rest) => {
                let rest = rest.trim_start();
                let Some(inner) = rest.strip_suffix(&value[..1]) else {
                    return;
                };
                (range.end - rest.len(), inner.trim_end())
            }
            None => (range.end - value.len(), value),
        };
        if binding == "model" {
            // A static path such as `filters.0.name` refers only to `$filters` on the owner.
            let mut path = value.split('.');
            let name = path.next().unwrap_or_default();
            let is_key = |key: &str| {
                is_identifier(key) || !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit())
            };
            let is_modifier = |part: &str| {
                !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            };
            if is_identifier(name) && path.all(is_key) && modifiers.all(is_modifier) {
                self.out
                    .wire_members
                    .push((Space::Property, start..start + name.len()));
            }
            return;
        }
        let call = value
            .strip_suffix(')')
            .and_then(|call| call.split_once('('));
        let call = call.filter(|(_, args)| !args.contains(['(', ')']) || is_whole(args));
        let name = call.map_or(value, |(name, _)| name.trim_end());
        if is_identifier(name) {
            self.out
                .wire_members
                .push((Space::Method, start..start + name.len()));
        } else if !matches!(
            name,
            "" | "$refresh" | "$commit" | "$set" | "$toggle" | "$dispatch" | "$emit"
        ) && !name.starts_with("$parent.")
        {
            self.out
                .dynamic_action
                .get_or_insert(start..start + value.len());
        }
    }

    /// A single `:` introduces PHP; `::` escapes the binding syntax.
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

/// Byte length through the heredoc terminator, if unambiguous.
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
        // Interpolated code can contain a nested heredoc with the same label.
        if line.contains("<<<") {
            return None;
        }
        at += line.len();
    }
    None
}

/// Reject fragments that could escape their PHP wrapper or consume adjacent code.
fn is_whole(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut open = Vec::new();
    let mut at = 0;
    // Last non-whitespace byte outside comments.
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
            // Blade echoes are invalid inside directive arguments.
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
    // Alternative syntax can span PHP blocks, e.g. `foreach (...):` and `endforeach`.
    let first = code.trim_ascii_start();
    let is_end = ["end", "else", "case ", "default:"];
    let is_end = is_end.iter().any(|word| first.starts_with(word)) && first.ends_with([';', ':']);
    open.is_empty() && last != b':' && !is_end
}
