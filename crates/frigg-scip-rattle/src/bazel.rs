//! Build Rattle's crate graph from literal Bazel rules and repository source links.
//! A matching crate name alone never establishes a dependency. Only rules loaded
//! from `//bazel:rules.bzl` can supply the implicit `core` edge. The Python grammar
//! reads a subset of Starlark without evaluating expressions or loading extensions.

use std::collections::{BTreeMap, BTreeSet};

use frigg_scip::Source;
use frigg_scip_rust::{Facts, Workspace};
use frigg_syntax::{Node, Parser};

struct Rule<'a> {
    directory: &'a str,
    name: &'a str,
    library: bool,
    deps: Vec<&'a str>,
}

fn join(dir: &str, file: &str) -> String {
    if dir.is_empty() {
        file.to_owned()
    } else {
        format!("{dir}/{file}")
    }
}

pub(super) fn workspace(sources: &[Source<Facts>]) -> Workspace {
    let paths: BTreeSet<_> = sources.iter().map(|s| s.path.as_str()).collect();
    let mut links = BTreeMap::new();
    let mut roots = BTreeMap::new();
    let mut parser = Parser::new(frigg_grammar_python::LANGUAGE.into());
    for Source { path, facts } in sources {
        let Some(Facts::Manifest(text)) = facts else {
            continue;
        };
        if let Some(link) = path.strip_prefix('\0') {
            // A document has one module identity. Don't choose between competing links.
            if link.ends_with(".rt") && text.ends_with(".rt") && paths.contains(text.as_ref()) {
                links
                    .entry(text.as_ref())
                    .and_modify(|old| *old = None)
                    .or_insert(Some(link));
            }
            continue;
        }
        let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
        if file == "MODULE.bazel"
            || !text.contains("rattle_")
            || file == "BUILD" && paths.contains(join(dir, "BUILD.bazel").as_str())
        {
            continue;
        }
        let Some(tree) = parser.parse(text.as_ref()) else {
            continue;
        };
        let mut local_rules = BTreeSet::new();
        for statement in tree.root_node().named_children() {
            if let Some((root, rule)) = read_statement(dir, text, statement, &mut local_rules)
                && paths.contains(root.as_str())
            {
                // A single file can have several build variants. Only use edges
                // shared by all variants, never the first matching configuration.
                roots
                    .entry(root)
                    .and_modify(|old: &mut Rule<'_>| {
                        if old.name != rule.name || old.library != rule.library {
                            old.name = "";
                        }
                        old.deps.retain(|dep| rule.deps.contains(dep));
                    })
                    .or_insert(rule);
            }
        }
    }
    let mut workspace = Workspace::default();
    for (target, link) in links {
        // Don't reassign a crate root, even if its build variants disagree.
        if let Some(link) = link
            && !roots.contains_key(target)
            && !paths.contains(link)
        {
            workspace.source_links.insert(link.into(), target.into());
        }
    }
    roots.retain(|_, rule| !rule.name.is_empty());
    let mut labels = BTreeMap::new();
    for (index, rule) in roots.values().enumerate() {
        if rule.library {
            labels
                .entry((rule.directory.to_owned(), rule.name))
                .and_modify(|slot| *slot = None)
                .or_insert(Some(index));
        }
    }
    for (root, rule) in &roots {
        // A nested MODULE.bazel changes which repository `//` labels refer to.
        let mut base = rule.directory;
        while !base.is_empty() && !paths.contains(join(base, "MODULE.bazel").as_str()) {
            base = base.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
        let mut deps = BTreeMap::new();
        for label in &rule.deps {
            let (package, name) = if let Some(name) = label.strip_prefix(':') {
                (rule.directory.to_owned(), name)
            } else if let Some(path) = label.strip_prefix("//") {
                let (dir, name) = path
                    .split_once(':')
                    .unwrap_or((path, path.rsplit('/').next().unwrap_or_default()));
                (join(base, dir), name)
            } else {
                continue;
            };
            let index = labels.get(&(package, name)).copied().flatten();
            deps.entry(name.to_owned())
                .and_modify(|old| {
                    if *old != index {
                        *old = None;
                    }
                })
                .or_insert(index);
        }
        let deps = deps
            .into_iter()
            .filter_map(|(name, index)| Some((name, index?)))
            .collect();
        workspace.add_crate(
            rule.directory.into(),
            rule.name.into(),
            root.clone(),
            rule.library,
            deps,
        );
    }
    // Without build metadata, start with lib/main before an alphabetically
    // earlier child can be claimed as an unrelated loose file.
    for path in paths {
        let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
        if path.starts_with('\0')
            || !matches!(file, "lib.rt" | "main.rt")
            || roots.contains_key(path)
        {
            continue;
        }
        let dir = dir
            .strip_suffix("/src")
            .unwrap_or(if dir == "src" { "" } else { dir });
        let name = if dir.is_empty() {
            "root"
        } else {
            dir.rsplit('/').next().unwrap_or_default()
        };
        workspace.add_crate(
            dir.into(),
            name.into(),
            path.into(),
            file == "lib.rt",
            BTreeMap::new(),
        );
    }
    workspace
}

fn read_statement<'a>(
    directory: &'a str,
    text: &'a str,
    statement: Node<'_>,
    local_rules: &mut BTreeSet<&'a str>,
) -> Option<(String, Rule<'a>)> {
    if statement.kind() != "expression_statement" || statement.has_error() {
        return None;
    }
    let call = statement.named_children().next()?;
    let function = text.get(call.child_by_field_name("function")?.byte_range())?;
    let mut args = call
        .child_by_field_name("arguments")?
        .named_children()
        .filter(|arg| !arg.is_extra());
    let literal = |node: Node<'_>| {
        let value = text.get(node.byte_range())?;
        if node.kind() != "string" || !value.starts_with(['\'', '"']) || value.len() < 2 {
            return None;
        }
        let value = value.get(1..value.len() - 1)?;
        (!value.contains(['\'', '"', '\\'])).then_some(value)
    };
    let library = match function {
        "load" => {
            // Label("//library/core") in the macro belongs to the defining repository.
            if literal(args.next()?) == Some("//bazel:rules.bzl") {
                local_rules.extend(args.filter_map(literal));
            }
            return None;
        }
        "rattle_library" => true,
        "rattle_binary" => false,
        _ => return None,
    };
    let mut uses_core = local_rules.contains(function);
    let mut name = None;
    let mut root = if library { "src/lib.rt" } else { "src/main.rt" };
    let mut deps = Vec::new();
    for arg in args {
        let value = arg.child_by_field_name("value")?;
        match text.get(arg.child_by_field_name("name")?.byte_range())? {
            "name" => name = literal(value)?.split('.').next(),
            "root" => root = literal(value)?,
            "uses_core" => uses_core &= library && value.kind() == "true",
            "deps" | "test_deps" if value.kind() == "list" => {
                for item in value.named_children().filter(|item| !item.is_extra()) {
                    match literal(item) {
                        Some(label) if label.starts_with("//") || label.starts_with(':') => {
                            deps.push(label)
                        }
                        // An unknown dependency may also be named `core`.
                        _ => uses_core = false,
                    }
                }
            }
            "deps" | "test_deps" => uses_core = false,
            _ => {}
        }
    }
    // Apply the rule default before intersecting variants and resolving label conflicts.
    if uses_core {
        deps.push("//library/core");
    }
    Some((
        join(directory, root),
        Rule {
            directory,
            name: name?,
            library,
            deps,
        },
    ))
}
