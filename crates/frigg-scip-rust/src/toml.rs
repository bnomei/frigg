//! Reads the part of TOML that Cargo manifests use: tables, arrays of tables, dotted and quoted
//! keys, strings, arrays, inline tables, and bare values.
//!
//! A manifest that Cargo rejects may be read anyway. Bare values other than `true` and `false` keep
//! their text, because no number or date in a manifest matters here.

use std::collections::BTreeMap;

pub(crate) type Table = BTreeMap<String, Value>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Text(String),
    Bool(bool),
    Bare(String),
    Array(Vec<Value>),
    Table(Table),
}

impl Value {
    pub(crate) fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn as_table(&self) -> Option<&Table> {
        match self {
            Self::Table(table) => Some(table),
            _ => None,
        }
    }

    pub(crate) fn as_array(&self) -> &[Value] {
        match self {
            Self::Array(values) => values,
            _ => &[],
        }
    }
}

/// Follows `path` through nested tables.
pub(crate) fn get<'t>(table: &'t Table, path: &[&str]) -> Option<&'t Value> {
    let (last, parents) = path.split_last()?;
    let mut table = table;
    for parent in parents {
        table = table.get(*parent)?.as_table()?;
    }
    table.get(*last)
}

/// Reads a document. Lines that make no sense are skipped, so an unfinished edit costs one line.
pub(crate) fn parse(text: &str) -> Table {
    let mut parser = Parser {
        rest: text,
        depth: 0,
    };
    let mut root = Table::new();
    let mut current: Vec<String> = Vec::new();
    loop {
        parser.skip_blank(true);
        if parser.rest.is_empty() {
            return root;
        }
        parser.depth = 0;
        let read = if parser.eat("[[") {
            parser.key().filter(|_| parser.eat("]]")).map(|path| {
                if let Some((last, parents)) = path.split_last()
                    && let Some(table) = open(&mut root, parents)
                    && let Value::Array(tables) = table
                        .entry(last.clone())
                        .or_insert_with(|| Value::Array(Vec::new()))
                {
                    tables.push(Value::Table(Table::new()));
                }
                current = path;
            })
        } else if parser.eat("[") {
            parser.key().filter(|_| parser.eat("]")).map(|path| {
                open(&mut root, &path);
                current = path;
            })
        } else {
            parser.entry().map(|(key, value)| {
                if let Some(table) = open(&mut root, &current) {
                    insert(table, &key, value);
                }
            })
        };
        if read.is_none() {
            parser.skip_line();
        }
    }
}

/// The table at `path`, which is created if it is missing. An array of tables means its last one.
fn open<'t>(root: &'t mut Table, path: &[String]) -> Option<&'t mut Table> {
    let mut table = root;
    for name in path {
        let next = table
            .entry(name.clone())
            .or_insert_with(|| Value::Table(Table::new()));
        table = match next {
            Value::Table(next) => next,
            Value::Array(tables) => match tables.last_mut()? {
                Value::Table(last) => last,
                _ => return None,
            },
            _ => return None,
        };
    }
    Some(table)
}

fn insert(table: &mut Table, key: &[String], value: Value) {
    if let Some((last, parents)) = key.split_last()
        && let Some(table) = open(table, parents)
    {
        table.insert(last.clone(), value);
    }
}

/// Longer keys and deeper values are skipped. No manifest comes close.
const MAX_DEPTH: usize = 32;
const MAX_KEY: usize = 1000;

struct Parser<'a> {
    rest: &'a str,
    /// How many arrays and inline tables are around the value that is read now.
    depth: usize,
}

impl Parser<'_> {
    fn eat(&mut self, token: &str) -> bool {
        let rest = self.rest.strip_prefix(token);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn take_while(&mut self, wanted: impl Fn(char) -> bool) -> String {
        let end = self.rest.find(|c| !wanted(c)).unwrap_or(self.rest.len());
        let (taken, rest) = self.rest.split_at(end);
        self.rest = rest;
        taken.to_owned()
    }

    fn skip_blank(&mut self, across_lines: bool) {
        loop {
            self.take_while(|c| c == ' ' || c == '\t' || across_lines && (c == '\n' || c == '\r'));
            if !self.rest.starts_with('#') {
                return;
            }
            self.take_while(|c| c != '\n');
        }
    }

    fn skip_line(&mut self) {
        self.take_while(|c| c != '\n');
    }

    fn key(&mut self) -> Option<Vec<String>> {
        let mut parts = Vec::new();
        loop {
            self.skip_blank(false);
            let part = if self.rest.starts_with(['"', '\'']) {
                self.string()?
            } else {
                self.take_while(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            };
            if part.is_empty() || part.len() > MAX_KEY || parts.len() == MAX_DEPTH {
                return None;
            }
            parts.push(part);
            self.skip_blank(false);
            if !self.eat(".") {
                return Some(parts);
            }
        }
    }

    fn entry(&mut self) -> Option<(Vec<String>, Value)> {
        let key = self.key()?;
        if !self.eat("=") {
            return None;
        }
        Some((key, self.value()?))
    }

    fn value(&mut self) -> Option<Value> {
        self.skip_blank(false);
        if self.depth == MAX_DEPTH {
            return None;
        }
        self.depth += 1;
        let value = self.value_inside();
        self.depth -= 1;
        value
    }

    fn value_inside(&mut self) -> Option<Value> {
        if self.rest.starts_with(['"', '\'']) {
            return self.string().map(Value::Text);
        }
        if self.eat("[") {
            let mut values = Vec::new();
            loop {
                self.skip_blank(true);
                if self.eat("]") {
                    return Some(Value::Array(values));
                }
                values.push(self.value()?);
                self.skip_blank(true);
                if !self.eat(",") && !self.rest.starts_with(']') {
                    return None;
                }
            }
        }
        if self.eat("{") {
            let mut table = Table::new();
            loop {
                self.skip_blank(true);
                if self.eat("}") {
                    return Some(Value::Table(table));
                }
                let (key, value) = self.entry()?;
                insert(&mut table, &key, value);
                self.skip_blank(true);
                if !self.eat(",") && !self.rest.starts_with('}') {
                    return None;
                }
            }
        }
        let bare = self.take_while(|c| !c.is_whitespace() && !matches!(c, ',' | ']' | '}' | '#'));
        match bare.as_str() {
            "" => None,
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            _ => Some(Value::Bare(bare)),
        }
    }

    fn string(&mut self) -> Option<String> {
        for (quote, escapes) in [("\"\"\"", true), ("'''", false)] {
            if self.eat(quote) {
                let text = self.until(quote, escapes)?;
                return Some(text.strip_prefix('\n').map(str::to_owned).unwrap_or(text));
            }
        }
        if self.eat("\"") {
            self.until("\"", true)
        } else if self.eat("'") {
            self.until("'", false)
        } else {
            None
        }
    }

    fn until(&mut self, quote: &str, escapes: bool) -> Option<String> {
        let mut text = String::new();
        loop {
            if self.eat(quote) {
                return Some(text);
            }
            let next = self.rest.chars().next()?;
            if next == '\n' && quote.len() == 1 {
                return None;
            }
            self.rest = &self.rest[next.len_utf8()..];
            if next != '\\' || !escapes {
                text.push(next);
                continue;
            }
            let escaped = self.rest.chars().next()?;
            self.rest = &self.rest[escaped.len_utf8()..];
            match escaped {
                'n' => text.push('\n'),
                't' => text.push('\t'),
                'r' => text.push('\r'),
                'u' | 'U' => {
                    let digits = if escaped == 'u' { 4 } else { 8 };
                    let code = self.rest.get(..digits)?;
                    text.push(char::from_u32(u32::from_str_radix(code, 16).ok()?)?);
                    self.rest = &self.rest[digits..];
                }
                '\n' => {
                    self.take_while(char::is_whitespace);
                }
                other => text.push(other),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_reads_as_nested_tables() {
        let table = parse(
            r#"
[package]
name = "demo" # the name
version.workspace = true
description = """
two
lines"""

[dependencies]
serde = { version = "1", features = ["derive", "rc"], }
"quoted-name" = '1.0'
broken = = 3
unclosed = "1
after.path = "../after"

[target.'cfg(windows)'.dependencies]
win = "1"

[[bin]]
name = "one"
[[bin]]
name = "two"
test = false
"#,
        );
        let text = |path: &[&str]| get(&table, path).and_then(Value::as_text);
        assert_eq!(text(&["package", "name"]), Some("demo"));
        assert_eq!(text(&["package", "description"]), Some("two\nlines"));
        let version = get(&table, &["package", "version", "workspace"]);
        assert_eq!(version, Some(&Value::Bool(true)));
        assert_eq!(text(&["dependencies", "quoted-name"]), Some("1.0"));
        assert_eq!(text(&["dependencies", "after", "path"]), Some("../after"));
        let features = get(&table, &["dependencies", "serde", "features"]);
        assert_eq!(features.map(|features| features.as_array().len()), Some(2));
        assert_eq!(
            text(&["target", "cfg(windows)", "dependencies", "win"]),
            Some("1")
        );
        let names = table["bin"].as_array().iter();
        let names = names.map(|bin| bin.as_table().and_then(|bin| bin["name"].as_text()));
        assert_eq!(names.collect::<Vec<_>>(), [Some("one"), Some("two")]);
    }

    #[test]
    fn deep_nesting_costs_only_its_line() {
        for (start, repeated) in [("a = ", "["), ("a = ", "{a="), ("", "a."), ("[", "a.")] {
            let text = format!("{start}{}b=1\nname = \"demo\"", repeated.repeat(200_000));
            let table = parse(&text);
            assert_eq!(
                table.get("name"),
                Some(&Value::Text("demo".to_owned())),
                "{repeated}"
            );
        }
    }
}
