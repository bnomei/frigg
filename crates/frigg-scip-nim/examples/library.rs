//! Writes `src/library.nim`: what the standard library of Nim declares, without code and comments.
//!
//! ```text
//! cargo run -p frigg-scip-nim --example library -- <nim>/lib > crates/frigg-scip-nim/src/library.nim
//! ```
//!
//! Every module starts with a line `#module $std/<name>.nim`. Declarations keep their names, types
//! and parameters. A template keeps what it declares for the code around it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};

use frigg_syntax::{Node, Parser};

/// Longer values say nothing about types that is worth their space.
const MAX_VALUE: usize = 60;

struct Module<'a> {
    library: &'a Path,
    /// Lines, without those that were there before.
    lines: Vec<String>,
    /// Lines, and routines up to their result, because alternatives of a `when` can repeat them.
    known: BTreeSet<String>,
    /// Types that were there before. Several alternatives of a `when` can declare one, and the
    /// first is that of most programs.
    types: BTreeSet<String>,
    /// Types that other modules cannot name, but declarations that they can use refer to.
    private: BTreeMap<String, String>,
    /// Templates that declare routines where they are used, with their parameters and code.
    templates: BTreeMap<String, (Vec<String>, String)>,
}

fn text<'t>(node: Node<'_>, source: &'t str) -> &'t str {
    &source[node.byte_range()]
}

/// The code of a node on one line, without comments and pragmas.
fn flat(node: Node<'_>, source: &str) -> String {
    fn add(node: Node<'_>, source: &str, out: &mut String) {
        if node.kind().contains("comment") || node.kind() == "pragma_list" {
            return;
        }
        // `string{lit}` takes only some values of the type.
        if let Some(ty) = node
            .child_by_field_name("left")
            .filter(|_| node.kind() == "curly_expression")
        {
            return add(ty, source, out);
        }
        if node.children().next().is_none() || node.kind().ends_with("literal") {
            let text = text(node, source);
            let is_word =
                |sign: Option<char>| sign.is_some_and(|sign| sign.is_alphanumeric() || sign == '_');
            let is_joined = matches!(
                text,
                "(" | ")" | "[" | "]" | "," | ":" | ";" | "." | "*" | "`"
            ) || out.ends_with(['(', '[', '.', '`']);
            if !out.is_empty()
                && (!is_joined
                    || (is_word(out.chars().next_back()) && is_word(text.chars().next())))
            {
                out.push(' ');
            }
            out.push_str(text);
            return;
        }
        node.children().for_each(|child| add(child, source, out));
    }
    let mut out = String::new();
    add(node, source, &mut out);
    // Between spaces on only one side an operator belongs to what follows it.
    out.replace("` ", "`").replace(" ..", "..")
}

/// Splits `import a, b/[c, d]` into one line for each module.
fn single_imports(line: &str) -> Vec<String> {
    let line = line.replace(" / ", "/").replace(" /[", "/[");
    let (modules, except) = match line.split_once(" except ") {
        Some((modules, names)) => (modules, format!(" except {names}")),
        None => (line.as_str(), String::new()),
    };
    let modules = modules.trim_start_matches("import ");
    let mut depth = 0;
    let parts = modules.split(|sign: char| {
        depth += i32::from(sign == '[') - i32::from(sign == ']');
        sign == ',' && depth == 0
    });
    let mut lines = Vec::new();
    for part in parts.map(str::trim) {
        match part.split_once("/[") {
            Some((directory, names)) => {
                let names = names.trim_end_matches(']').split(',').map(str::trim);
                lines.extend(names.map(|name| format!("import {directory}/{name}{except}")));
            }
            None => lines.push(format!("import {part}{except}")),
        }
    }
    lines
}

fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split(|sign: char| !sign.is_alphanumeric() && sign != '_')
        .filter(|word| !word.is_empty())
}

/// The module that a line of another one imports.
fn imported<'k>(
    line: &str,
    by: &str,
    known: &'k BTreeMap<String, Vec<String>>,
) -> Option<&'k String> {
    let rest = line
        .strip_prefix("import ")
        .or_else(|| line.strip_prefix("from "))?;
    let path = rest
        .split(" import ")
        .next()?
        .split(" except ")
        .next()?
        .split(" as ")
        .next()?;
    let path = path.replace(' ', "");
    let path = path.trim_start_matches("std/");
    let beside = by
        .rsplit_once('/')
        .map(|(directory, _)| format!("{directory}/{path}"));
    let stem = path.rsplit('/').next()?;
    let found = beside.and_then(|path| known.get_key_value(&path));
    let found = found
        .or_else(|| known.get_key_value(path))
        .or_else(|| known.get_key_value(stem));
    found.map(|(name, _)| name)
}

/// Leaves out what modules import only for their code. Otherwise every program would need most of
/// the library.
fn without_unused_imports(modules: &mut BTreeMap<String, Vec<String>>) {
    let is_import = |line: &str| line.starts_with("import ") || line.starts_with("from ");
    // The names that a module shows others: all of them, and only the types.
    let mut names: BTreeMap<String, [BTreeSet<String>; 2]> = BTreeMap::new();
    for (name, lines) in &*modules {
        let own = names.entry(name.clone()).or_default();
        for line in lines.iter().filter(|line| !is_import(line)) {
            let mut words = words(line);
            let keyword = words.next();
            let declared = words.next().unwrap_or_default().to_owned();
            if keyword == Some("type") {
                own[1].insert(declared.clone());
            }
            own[0].insert(declared);
        }
    }
    loop {
        let mut is_changed = false;
        for (name, lines) in &*modules {
            let exported = lines.iter().filter(|line| line.starts_with("export "));
            let exported = exported
                .flat_map(|line| words(line))
                .collect::<BTreeSet<_>>();
            for line in lines {
                let Some(target) = imported(line, name, modules) else {
                    continue;
                };
                if exported.contains(target.rsplit('/').next().unwrap_or_default()) {
                    let more = names[target].clone();
                    let own = names.entry(name.clone()).or_default();
                    for (own, more) in own.iter_mut().zip(more) {
                        let count = own.len();
                        own.extend(more);
                        is_changed |= own.len() > count;
                    }
                }
            }
        }
        if !is_changed {
            break;
        }
    }
    let known = modules.clone();
    for (name, lines) in modules.iter_mut() {
        let (mut used, mut exported) = (BTreeSet::new(), BTreeSet::new());
        for line in known[name].iter().filter(|line| !is_import(line)) {
            match line.starts_with("export ") {
                true => exported.extend(words(line)),
                false => used.extend(words(line)),
            }
        }
        lines.retain(|line| {
            let Some(target) = imported(line, name, &known) else {
                return !is_import(line);
            };
            let [all, types] = &names[target];
            exported.contains(target.rsplit('/').next().unwrap_or_default())
                || exported.iter().any(|word| all.contains(*word))
                || used.iter().any(|word| types.contains(*word))
        });
    }
}

fn is_exported(name: Node<'_>) -> bool {
    name.kind() == "exported_symbol"
}

/// The names of symbols that a list declares, if they are exported.
fn exported(list: Node<'_>, source: &str) -> Vec<String> {
    let symbols = list
        .descendants()
        .filter(|node| node.kind() == "exported_symbol");
    symbols
        .map(|symbol| format!("{}*", text(symbol, source).trim_end_matches('*').trim_end()))
        .collect()
}

/// The fields of an object without its structure, because all of them can be used.
fn fields(node: Node<'_>, source: &str, out: &mut String) {
    for child in node.children() {
        match child.kind() {
            "field_declaration" | "variant_discriminator_declaration" => {
                let list = child
                    .children()
                    .find(|child| child.kind() == "symbol_declaration_list");
                let names = list.map(|list| exported(list, source)).unwrap_or_default();
                if let Some(ty) = child
                    .child_by_field_name("type")
                    .filter(|_| !names.is_empty())
                {
                    let _ = write!(out, "\n    {}: {}", names.join(", "), flat(ty, source));
                }
            }
            _ => fields(child, source, out),
        }
    }
}

fn type_body(node: Node<'_>, source: &str) -> String {
    match node.kind() {
        "object_declaration" => {
            let mut out = "object".to_owned();
            if let Some(parent) = node.child_by_field_name("inherits") {
                let _ = write!(out, " of {}", flat(parent, source));
            }
            fields(node, source, &mut out);
            out
        }
        "ref_type" | "pointer_type" => {
            let inner = node
                .named_children()
                .find(|child| !child.kind().contains("comment"));
            let keyword = if node.kind() == "ref_type" {
                "ref"
            } else {
                "ptr"
            };
            inner.map_or(keyword.to_owned(), |inner| {
                format!("{keyword} {}", type_body(inner, source))
            })
        }
        "enum_declaration" => {
            let names = node
                .descendants()
                .filter(|node| node.kind() == "enum_field_declaration");
            let names = names.filter_map(|field| field.named_children().next());
            let names = names.map(|name| flat(name, source)).collect::<Vec<_>>();
            format!("enum\n    {}", names.join(", "))
        }
        "concept_declaration" => "any".to_owned(),
        _ => flat(node, source),
    }
}

/// Whether a list of pragmas has one of these.
fn has_pragma(node: Node<'_>, source: &str, name: &str) -> bool {
    let lists = node
        .children()
        .filter(|child| child.kind() == "pragma_list");
    lists.flat_map(|list| list.named_children()).any(|pragma| {
        let name_of = pragma.child_by_field_name("left").unwrap_or(pragma);
        text(name_of, source) == name
    })
}

impl Module<'_> {
    fn add(&mut self, line: String) {
        if self.known.insert(line.clone()) {
            self.lines.push(line);
        }
    }

    fn file(&mut self, path: &Path) {
        let Ok(source) = std::fs::read_to_string(path) else {
            eprintln!("{} is not there", path.display());
            return;
        };
        let tree = Parser::new(frigg_grammar_nim::LANGUAGE.into()).parse(&source);
        let tree = tree.expect("a tree");
        self.block(tree.root_node(), &source, path);
    }

    fn block(&mut self, node: Node<'_>, source: &str, path: &Path) {
        for child in node.children() {
            let condition = child.child_by_field_name("condition");
            let condition = condition.map_or("", |condition| text(condition, source));
            // Almost no program is compiled for these.
            if ["defined(js)", "defined(nimscript)"]
                .iter()
                .any(|word| condition.starts_with(word))
            {
                let others = child.children().filter(|part| part.kind() == "else_branch");
                others.for_each(|part| self.block(part, source, path));
                continue;
            }
            match child.kind() {
                "import_statement" => {
                    single_imports(&flat(child, source))
                        .into_iter()
                        .for_each(|line| self.add(line));
                }
                "import_from_statement" | "export_statement" => self.add(flat(child, source)),
                "include_statement" => {
                    for name in child
                        .named_children()
                        .flat_map(|list| list.named_children())
                    {
                        let name = text(name, source).trim_matches('"').replace(' ', "");
                        let name = format!("{}.nim", name.trim_end_matches(".nim"));
                        let beside = path.with_file_name("").join(&name);
                        let place = [beside, self.library.join(&name)];
                        if let Some(place) = place.iter().find(|place| place.exists()) {
                            self.file(place);
                        }
                    }
                }
                "type_section" => self.types(child, source),
                "const_section" | "let_section" | "var_section" => self.variables(child, source),
                "template_declaration" => {
                    self.template(child, source);
                    self.routine(child, source);
                }
                kind if kind.ends_with("_declaration") => self.routine(child, source),
                // Such as `when`, and calls like `since (1, 1):`.
                "when" | "elif_branch" | "else_branch" | "statement_list" | "argument_list" => {
                    self.block(child, source, path);
                }
                "call" => {
                    self.expand(child, source, path);
                    self.block(child, source, path);
                }
                _ => {}
            }
        }
    }

    /// Remembers a template whose code declares routines that other modules can use.
    fn template(&mut self, node: Node<'_>, source: &str) {
        let (Some(name), Some(body)) = (
            node.child_by_field_name("name"),
            node.child_by_field_name("body"),
        ) else {
            return;
        };
        let declares = |child: Node<'_>| {
            child.kind().ends_with("_declaration")
                && child.child_by_field_name("name").is_some_and(is_exported)
        };
        // Those for `{lit}` are the same routines again, for values that are known early.
        if is_exported(name)
            || !body.children().any(declares)
            || text(body, source).contains("{lit}")
        {
            return;
        }
        let parameters = node.child_by_field_name("parameters");
        let parameters = parameters.into_iter().flat_map(|list| list.descendants());
        let parameters = parameters.filter(|child| child.kind() == "symbol_declaration");
        let parameters = parameters
            .map(|child| text(child, source).to_owned())
            .collect();
        let body = text(body, source).trim_start_matches('\n');
        let column = body.len() - body.trim_start().len();
        let body = body
            .lines()
            .map(|line| format!("{}\n", line.get(column..).unwrap_or_default()))
            .collect();
        self.templates
            .insert(text(name, source).to_owned(), (parameters, body));
    }

    /// The declarations that a template makes at this place.
    fn expand(&mut self, call: Node<'_>, source: &str, path: &Path) {
        let Some(name) = call.child_by_field_name("function") else {
            return;
        };
        let Some((parameters, body)) = self.templates.get(text(name, source)).cloned() else {
            return;
        };
        let arguments = call
            .children()
            .find(|child| child.kind() == "argument_list");
        let arguments = arguments.into_iter().flat_map(|list| list.named_children());
        let values = parameters
            .iter()
            .map(String::as_str)
            .zip(arguments.map(|child| text(child, source)));
        let values = values.collect::<BTreeMap<_, _>>();
        let mut code = String::new();
        let mut rest = body.as_str();
        while let Some(sign) = rest.chars().next() {
            let is_word = |sign: char| sign.is_alphanumeric() || sign == '_';
            let end = if is_word(sign) {
                rest.find(|sign| !is_word(sign))
            } else {
                Some(sign.len_utf8())
            };
            let (word, after) = rest.split_at(end.unwrap_or(rest.len()));
            code.push_str(values.get(word).unwrap_or(&word));
            rest = after;
        }
        let tree = Parser::new(frigg_grammar_nim::LANGUAGE.into())
            .parse(&code)
            .expect("a tree");
        self.block(tree.root_node(), &code, path);
    }

    /// Adds the private types that the lines mention, and those that these mention.
    fn add_private(&mut self) {
        let mut from = 0;
        while from < self.lines.len() {
            let words = self.lines[from].split(|sign: char| !sign.is_alphanumeric() && sign != '_');
            let found = words
                .filter_map(|word| self.private.remove(word))
                .collect::<Vec<_>>();
            self.lines.extend(found);
            from += 1;
        }
    }

    fn types(&mut self, section: Node<'_>, source: &str) {
        for declaration in section
            .children()
            .filter(|child| child.kind() == "type_declaration")
        {
            let mut parts = declaration
                .named_children()
                .filter(|child| !child.kind().contains("comment"));
            let Some(head) = parts.next() else { continue };
            let Some(symbol) = head.child_by_field_name("name") else {
                continue;
            };
            let name = flat(symbol, source);
            if !self.types.insert(name.clone()) {
                continue;
            }
            let mut line = format!("type {name}");
            let generics = head
                .children()
                .find(|child| child.kind() == "generic_parameter_list");
            line.extend(generics.map(|generics| flat(generics, source)));
            let pragmas = ["pure", "inheritable"]
                .into_iter()
                .filter(|name| has_pragma(head, source, name));
            let mut pragmas = pragmas.map(str::to_owned).collect::<Vec<_>>();
            let body = parts.next();
            if has_pragma(head, source, "magic") {
                pragmas.push("magic".to_owned());
            }
            if !pragmas.is_empty() {
                let _ = write!(line, " {{.{}.}}", pragmas.join(", "));
            }
            if let Some(body) = body {
                let _ = write!(line, " = {}", type_body(body, source));
            }
            match is_exported(symbol) {
                true => self.add(line),
                false => _ = self.private.insert(name, line),
            }
        }
    }

    fn variables(&mut self, section: Node<'_>, source: &str) {
        let keyword = section.kind().trim_end_matches("_section");
        for variable in section
            .children()
            .filter(|child| child.kind() == "variable_declaration")
        {
            let list = variable
                .children()
                .find(|child| child.kind() == "symbol_declaration_list");
            let names = list.map(|list| exported(list, source)).unwrap_or_default();
            if names.is_empty() {
                continue;
            }
            let ty = variable
                .child_by_field_name("type")
                .map(|ty| flat(ty, source));
            let value = variable
                .child_by_field_name("value")
                .map(|value| flat(value, source));
            let value = value.filter(|value| value.len() <= MAX_VALUE);
            let what = match (ty, value) {
                (Some(ty), _) => format!(": {ty}"),
                (None, Some(value)) => format!(" = {value}"),
                (None, None) => ": auto".to_owned(),
            };
            self.add(format!("{keyword} {}{what}", names.join(", ")));
        }
    }

    fn routine(&mut self, node: Node<'_>, source: &str) {
        let Some(name) = node
            .child_by_field_name("name")
            .filter(|name| is_exported(*name))
        else {
            return;
        };
        // The compiler gives `value[index]` a type itself, which the declaration does not say.
        let mut pragmas = node.children().filter(|part| part.kind() == "pragma_list");
        if pragmas.any(|list| {
            ["\"ArrGet\"", "\"ArrPut\""]
                .iter()
                .any(|magic| text(list, source).contains(magic))
        }) {
            return;
        }
        let keyword = node.kind().trim_end_matches("_declaration");
        let mut line = format!("{keyword} {}", flat(name, source));
        for field in ["generic_parameters", "parameters"] {
            let part = node.child_by_field_name(field);
            line.extend(part.map(|part| flat(part, source)));
        }
        if !self.known.insert(format!("{line}:")) {
            return;
        }
        if let Some(result) = node.child_by_field_name("return_type") {
            let _ = write!(line, ": {}", flat(result, source));
        }
        if keyword == "template" {
            let injected = node.descendants().filter(|symbol| {
                symbol.kind() == "symbol_declaration" && has_pragma(*symbol, source, "inject")
            });
            let names = injected.filter_map(|symbol| symbol.child_by_field_name("name"));
            let mut names = names
                .map(|name| flat(name, source))
                .collect::<BTreeSet<_>>();
            // Some of these only hand their code to another one.
            if flat(name, source).ends_with("It*") {
                names.insert("it".to_owned());
            }
            for name in &names {
                let _ = write!(line, "\n  var {name} {{.inject.}}: auto");
            }
            if !names.is_empty() {
                line = line.replacen('\n', " =\n", 1);
            }
        }
        self.add(line);
    }
}

/// The modules in a directory with the names that an import uses for them.
fn modules(library: &Path) -> BTreeMap<String, PathBuf> {
    let mut found = BTreeMap::new();
    let directories = [
        ("system", "system/"),
        ("core", ""),
        ("pure", ""),
        ("pure/collections", ""),
        ("pure/concurrency", ""),
        ("impure", ""),
        ("js", ""),
        ("posix", ""),
        ("std/private", "private/"),
        ("std", ""),
    ];
    for (directory, prefix) in directories {
        let files = std::fs::read_dir(library.join(directory))
            .into_iter()
            .flatten()
            .flatten();
        for file in files {
            let path = file.path();
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default();
            // Modules like `posix_other` are parts of `posix`.
            let is_part = stem.starts_with("posix_") && directory == "posix";
            if path.extension().is_some_and(|extension| extension == "nim") && !is_part {
                found.insert(format!("{prefix}{stem}"), path);
            }
        }
    }
    found.insert("system".to_owned(), library.join("system.nim"));
    found
}

fn main() {
    let library = PathBuf::from(std::env::args().nth(1).expect("the directory `lib` of Nim"));
    println!("# What the standard library of Nim declares, made by examples/library.rs.");
    println!(
        "# Copyright (C) 2006-2026 Andreas Rumpf and other contributors. Used under the MIT license, see LICENSES/nim.txt."
    );
    let mut all = BTreeMap::new();
    for (name, path) in modules(&library) {
        let mut module = Module {
            library: &library,
            lines: Vec::new(),
            known: BTreeSet::new(),
            types: BTreeSet::new(),
            templates: BTreeMap::new(),
            private: BTreeMap::new(),
        };
        module.file(&path);
        module.add_private();
        all.insert(name, module.lines);
    }
    without_unused_imports(&mut all);
    for (name, lines) in all {
        println!("#module $std/{name}.nim");
        lines.iter().for_each(|line| println!("{line}"));
    }
}
