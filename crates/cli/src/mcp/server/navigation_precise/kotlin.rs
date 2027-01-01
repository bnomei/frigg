//! Trace generated Kotlin names to Gradle inputs and flag unindexed delegated property calls.

use super::*;
use crate::mcp::types::{NextActionRole, NextActionTarget, canonical_next_action};

pub(in crate::mcp::server) const KOTLIN_DELEGATE_CHECK: &str = "kotlin-delegate-properties";

/// Where to check an unresolved Kotlin name. `GeneratedClass` and `GeneratedKey`
/// suggest searches from an import without identifying a particular generator input.
pub(in crate::mcp::server) enum GradleInput {
    Catalog { path: &'static str, key: String },
    BuildConfig { script: String },
    ComposeValues { src: String },
    ViewBinding { layout: String, id: Option<String> },
    GeneratedClass,
    GeneratedKey,
}

impl FriggMcpServer {
    /// Read a repository file for recovery only if its complete UTF-8 contents fit
    /// the file budget. An oversized or unreadable input supplies no evidence.
    pub(in crate::mcp::server) fn generated_name_input(
        root: &Path,
        path: impl AsRef<Path>,
    ) -> Option<String> {
        use std::io::Read;

        const LIMIT: usize = crate::settings::DEFAULT_MAX_FILE_BYTES;
        let file = root.join(path);
        if !Self::navigation_path_within_root(root, &file) || !file.is_file() {
            return None;
        }
        let mut text = String::new();
        let mut reader = workspace_file::open(root, &file)
            .ok()?
            .take(LIMIT as u64 + 1);
        (reader.read_to_string(&mut text).ok()? <= LIMIT).then_some(text)
    }

    /// A Gradle input is local evidence for a generated name, not a JVM definition.
    pub(in crate::mcp::server) fn gradle_accessor_source(
        root: &Path,
        path: &str,
        source: &str,
        (line, column): (usize, usize),
        name: &str,
        index: Option<(&SymbolGraph, &RepositorySymbolCorpus)>,
    ) -> Option<GradleInput> {
        if !path.ends_with(".gradle.kts") && !path.ends_with(".kt") {
            return None;
        }
        // A Kotlin field can have a following call. Gradle catalog aliases can span dots.
        let offset = byte_offset_for_line_column(source, line, column)?;
        let boundary = |c: char| !c.is_alphanumeric() && !matches!(c, '.' | '_' | '$');
        let kotlin = path.ends_with(".kt");
        // A copied `.field` hit starts on the separator, before the selected name.
        let offset = offset + usize::from(kotlin && source.as_bytes().get(offset) == Some(&b'.'));
        let end = offset
            + source
                .get(offset..)?
                .split(|c| boundary(c) || (kotlin && c == '.'))
                .next()?
                .len();
        let chain = source[..end].rsplit(boundary).next()?;
        if chain.rsplit('.').next()? != name || !(end - name.len()..end).contains(&offset) {
            return None;
        }
        if kotlin {
            let receiver = chain.rsplit_once('.').map_or("", |(receiver, _)| receiver);
            let binding = (name.ends_with("Binding")
                && (chain == name || receiver.ends_with(".databinding")))
                || ["binding.", "binding!!.", "binding?."]
                    .iter()
                    .any(|prefix| source[..end - name.len()].ends_with(prefix));
            if !binding
                && !matches!(
                    receiver,
                    "BuildConfig" | "Res.string" | "Res.plurals" | "Res.array"
                )
            {
                return kotlin_generated_input(index?.1, path, source, offset, receiver, name);
            }
            // Only the module owning src/<set>/{java,kotlin} can corroborate this import.
            let path = Path::new(path);
            let src = path.ancestors().find(|dir| dir.ends_with("src"))?;
            let mut parts = path.strip_prefix(src).ok()?.iter();
            let set = parts.next()?;
            let language = parts.next()?.to_str()?;
            if !matches!(language, "java" | "kotlin") {
                return None;
            }
            if binding {
                if set != "main"
                    || source.len() > crate::settings::DEFAULT_MAX_FILE_BYTES
                    || !source.contains(".databinding.")
                {
                    return None;
                }
                return Self::view_binding_source(root, src, path, source, offset, name, index);
            }
            let script = src.with_file_name("build.gradle.kts");
            let script = Self::relative_display_path(root, &script);
            let build = Self::generated_name_input(root, &script)?;
            return if receiver == "BuildConfig" {
                frigg_scip_jvm::has_build_config_field(source, offset, name, &build)
                    .then_some(GradleInput::BuildConfig { script })
            } else {
                frigg_scip_jvm::has_compose_resource_import(source, offset, name, &build).then(
                    || GradleInput::ComposeValues {
                        src: Self::relative_display_path(root, src),
                    },
                )
            };
        }
        let chain = chain.strip_prefix("libs.")?;
        if chain.len() > 255
            || chain.split('.').any(|part| {
                part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_alphanumeric())
            })
        {
            return None;
        }
        let (section, alias) = match chain.split_once('.') {
            Some(("plugins", alias)) => ("[plugins]", alias),
            Some(("versions", alias)) => ("[versions]", alias),
            Some(("bundles", alias)) => ("[bundles]", alias),
            _ => ("[libraries]", chain),
        };

        const CATALOG: &str = "gradle/libs.versions.toml";
        let catalog = Self::generated_name_input(root, CATALOG)?;
        // Only accept simple assignments. A line in a multiline string can look like a key.
        let mut in_section = false;
        for row in catalog.lines() {
            let row = row.split('#').next()?.trim();
            if row.contains("\"\"\"") || row.contains("'''") {
                return None;
            }
            if row.starts_with('[') {
                in_section = row == section;
            } else if in_section && let Some((key, value)) = row.split_once('=') {
                let key = key.trim();
                if key.len() == alias.len()
                    && key.split(['-', '_']).eq(alias.split('.'))
                    && value.trim_start().starts_with(['{', '[', '\'', '"'])
                {
                    return Some(GradleInput::Catalog {
                        path: CATALOG,
                        key: key.to_owned(),
                    });
                }
            }
        }
        None
    }

    /// Only consult the owning module's script and the one default layout implied by the import.
    fn view_binding_source(
        root: &Path,
        src: &Path,
        path: &Path,
        source: &str,
        offset: usize,
        name: &str,
        index: Option<(&SymbolGraph, &RepositorySymbolCorpus)>,
    ) -> Option<GradleInput> {
        let groovy = src.with_file_name("build.gradle");
        let kotlin = src.with_file_name("build.gradle.kts");
        let script = match (
            root.join(&groovy).try_exists().ok()?,
            root.join(&kotlin).try_exists().ok()?,
        ) {
            (true, false) => groovy,
            (false, true) => kotlin,
            _ => return None,
        };
        // Don't follow module-local symlinks to a different module's script or layout.
        let canonical = root.canonicalize().ok()?;
        let input = |file: &Path| {
            let expected = canonical.join(file.strip_prefix(root).unwrap_or(file));
            if expected.canonicalize().ok()? != expected {
                return None;
            }
            Self::generated_name_input(root, file)
        };
        let build = input(&script)?;
        let namespace = frigg_scip_jvm::view_binding_namespace(&build)?;
        let mut parser = crate::languages::parser_for_path(SymbolLanguage::Kotlin, path).ok()?;
        let tree = parser.parse(source)?;
        // Follow only a unique binding field in the already parsed file, never a namesake.
        let field_definition = |site: PreciseRange| {
            let (graph, corpus) = index?;
            let id = &corpus.repository_id;
            let path = path.to_str()?;
            if !graph.is_file_of_own_index(id, path) {
                return None;
            }
            let symbols = graph.precise_symbols_at_location(
                id,
                path,
                site.start_line,
                Some(site.start_column),
            );
            let [field] = &symbols[..] else { return None };
            let definitions = graph.precise_definitions_for_symbol(id, &field.symbol);
            let [definition] = &definitions[..] else {
                return None;
            };
            (definition.path == path).then_some(definition.range)
        };
        let class = kotlin_view_binding(
            tree.root_node(),
            source,
            offset,
            name,
            namespace,
            field_definition,
        )?;
        let stem = class.strip_suffix("Binding")?;
        if !stem.starts_with(|c: char| c.is_ascii_uppercase())
            || [stem, name]
                .iter()
                .any(|s| s.len() > 255 || !s.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return None;
        }
        let layout = src.join(format!(
            "main/res/layout/{}.xml",
            Self::camel_to_snake_case(stem)
        ));
        let xml = input(&layout)?;
        let id = (name != class).then(|| Self::camel_to_snake_case(name));
        layout_has_binding(&xml, id.as_deref()).then(|| GradleInput::ViewBinding {
            layout: Self::relative_display_path(root, &layout),
            id,
        })
    }

    /// The JVM resolver infers a delegated property's type without recording the
    /// implicit operator calls. Only the use list is partial, not the explicit rows.
    pub(in crate::mcp::server) fn kotlin_delegate_recovery(
        graph: &SymbolGraph,
        root: &Path,
        target: Option<&crate::graph::PreciseSymbolRecord>,
        coverage: &mut PreciseCoverageMode,
        tool: &'static str,
        empty: bool,
    ) -> Option<RecoveryFields> {
        let target = target?;
        let name = target.display_name.as_str();
        if !matches!(name, "getValue" | "setValue" | "provideDelegate")
            || !matches!(target.kind.as_str(), "method" | "function")
            || *coverage == PreciseCoverageMode::None
            || resolver_of_symbol(&target.symbol)?.name() != "jvm"
        {
            return None;
        }
        let id = &target.repository_id;
        let site = graph.precise_definition_occurrence_for_symbol(id, &target.symbol)?;
        let path = Path::new(&site.path);
        if !SymbolLanguage::Kotlin.matches_path(path) || !graph.is_file_of_own_index(id, &site.path)
        {
            return None;
        }
        let source = Self::generated_name_input(root, path)?;
        let mut parser = crate::languages::parser_for_path(SymbolLanguage::Kotlin, path).ok()?;
        let tree = parser.parse(&source)?;
        let owner = kotlin_delegate_owner(tree.root_node(), &source, site.range, name)?;
        *coverage = PreciseCoverageMode::Partial;
        let mut recovery = if empty {
            RecoveryFields::query_miss(tool, Some(name))
        } else {
            RecoveryFields::default()
        };
        recovery.correction_hint = Some(format!(
            "The Kotlin index can miss implicit `{name}` calls. Check properties delegated with `by {owner}` and follow references to each property."
        ));
        recovery.next_actions.push(canonical_next_action(
            KOTLIN_DELEGATE_CHECK,
            NextActionRole::VerifyExact,
            0,
            NextActionTarget::SearchText(SearchTextParams {
                query: format!("by {owner}"),
                repository_id: Some(id.clone()),
                pattern_type: Some(SearchPatternType::Literal),
                path_regex: Some(r"\.kts?$".to_owned()),
                case_sensitive: Some(true),
                ..Default::default()
            }),
            "check for Kotlin delegated properties; a declaration alone does not prove an operator call",
        ));
        Some(recovery)
    }
}

/// Only suggest a generator for a direct import in or just below a project package.
fn kotlin_generated_input(
    corpus: &RepositorySymbolCorpus,
    path: &str,
    source: &str,
    offset: usize,
    receiver: &str,
    name: &str,
) -> Option<GradleInput> {
    let class = if name.starts_with("Generated") {
        name
    } else {
        receiver
    };
    if !class
        .strip_prefix("Generated")?
        .starts_with(|c: char| c.is_ascii_uppercase())
        || class.contains('.')
        || source.len() > crate::settings::DEFAULT_MAX_FILE_BYTES
    {
        return None;
    }
    let input = if class == name {
        GradleInput::GeneratedClass
    } else if name.starts_with(|c: char| c.is_ascii_uppercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        GradleInput::GeneratedKey
    } else {
        return None;
    };
    let local = |package: &str| {
        corpus.symbols_by_name().named(package).any(|i| {
            let item = &corpus.symbols[i];
            item.language == SymbolLanguage::Kotlin && item.kind == SymbolKind::Module
        })
    };
    let mut parser =
        crate::languages::parser_for_path(SymbolLanguage::Kotlin, Path::new(path)).ok()?;
    let tree = parser.parse(source)?;
    let mut package = None;
    for node in tree
        .root_node()
        .descendants()
        .take_while(|n| n.start_byte() <= offset)
    {
        if node.kind() == "import_header" {
            let mut parts = node.named_children();
            let import = &source[parts.next()?.byte_range()];
            if let Some((prefix, imported)) = import.rsplit_once('.')
                && imported == class
            {
                if parts.next().is_some() || package.is_some() {
                    return None;
                }
                package = Some(prefix);
            }
        } else if matches!(node.kind(), "simple_identifier" | "type_identifier")
            && node.byte_range().contains(&offset)
            && &source[node.byte_range()] == name
        {
            let package = package?;
            if class == name && !receiver.is_empty() && receiver != package {
                return None;
            }
            return (local(package)
                || package
                    .rsplit_once('.')
                    .is_some_and(|(parent, _)| local(parent)))
            .then_some(input);
        }
    }
    None
}

/// An imported type alone says nothing about `binding` in another class. For inherited
/// receivers require the binding to be the enclosing superclass's sole type argument.
fn kotlin_view_binding<'s>(
    root: frigg_syntax::Node<'_>,
    source: &'s str,
    offset: usize,
    name: &str,
    namespace: &str,
    field_definition: impl FnOnce(PreciseRange) -> Option<PreciseRange>,
) -> Option<&'s str> {
    if root.has_error() {
        return None;
    }
    let text = |n: frigg_syntax::Node<'_>| &source[n.byte_range()];
    let site = root.descendants().find(|n| {
        matches!(n.kind(), "simple_identifier" | "type_identifier")
            && n.byte_range().contains(&offset)
            && text(*n) == name
    })?;
    let parent = site.parent()?;
    let mut field_type = None;
    let class = match parent.kind() {
        "identifier"
            if parent.parent()?.kind() == "import_header"
                && parent.named_children().last()? == site =>
        {
            text(site)
        }
        "user_type" if text(parent) == name => text(site),
        "navigation_expression"
            if parent.parent()?.kind() == "call_expression"
                && parent.named_children().next()? == site
                && matches!(text(parent.named_children().last()?), ".inflate" | ".bind") =>
        {
            text(site)
        }
        "navigation_suffix" if name.starts_with(|c: char| c.is_ascii_lowercase()) => {
            let access = parent.parent()?;
            // Assignment chains are flat, reads are nested. Check the entire prefix in both.
            let receiver = &source[access.start_byte()..parent.start_byte()];
            if access.parent()?.kind() == "call_expression" {
                return None;
            }
            if receiver.ends_with(".binding") {
                let binding = access.descendants().find(|n| {
                    n.kind() == "simple_identifier"
                        && n.end_byte() == parent.start_byte()
                        && text(*n) == "binding"
                })?;
                let range = field_definition(call_name_range(binding))?;
                let field = root
                    .descendants()
                    .find(|n| {
                        n.kind() == "simple_identifier"
                            && text(*n) == "binding"
                            && call_name_range(*n) == range
                    })?
                    .parent()?;
                match field.kind() {
                    "class_parameter"
                        if field
                            .named_children()
                            .any(|n| n.kind() == "binding_pattern_kind") => {}
                    "variable_declaration"
                        if field.parent()?.kind() == "property_declaration"
                            && field.parent()?.parent()?.kind() == "class_body" => {}
                    _ => return None,
                }
                let ty = field.named_children().find(|n| n.kind() == "user_type")?;
                field_type = Some(ty.start_byte());
                text(ty)
            } else if matches!(receiver, "binding" | "binding!!") {
                let owner = std::iter::successors(Some(access), |n| n.parent())
                    .find(|n| n.kind() == "class_body")?
                    .parent()?;
                if owner.kind() != "class_declaration" {
                    return None;
                }
                let base = owner
                    .named_children()
                    .find(|n| n.kind() == "delegation_specifier")?
                    .named_children()
                    .find(|n| n.kind() == "constructor_invocation")?
                    .named_children()
                    .find(|n| n.kind() == "user_type")?;
                text(base)
                    .split_once('<')?
                    .1
                    .strip_suffix('>')?
                    .trim_end_matches('?')
            } else {
                return None;
            }
        }
        _ => return None,
    };
    // A local `binding` can shadow an inherited receiver, but not `holder.binding`.
    let inherited = name != class && field_type.is_none();
    let type_site = field_type.unwrap_or(offset);
    let expected = format!("{namespace}.databinding.{class}");
    let mut imported = false;
    for node in root.descendants() {
        if node.kind() == "import_header" {
            let mut parts = node.named_children();
            let path = text(parts.next()?);
            let imported_name = path.rsplit('.').next()?;
            if inherited && imported_name == "binding" {
                return None;
            }
            if imported_name == class {
                if imported || path != expected || parts.next().is_some() {
                    return None;
                }
                imported = true;
            }
        }
        if !matches!(node.kind(), "simple_identifier" | "type_identifier") {
            continue;
        }
        let ident = text(node).trim_matches('`');
        if ident != class && (!inherited || ident != "binding") {
            continue;
        }
        // A local, parameter, import alias or member can hide either the class or the receiver.
        let declaration = node.parent()?;
        let kind = declaration.kind();
        if (kind.ends_with("_declaration")
            || kind.ends_with("parameter")
            || matches!(kind, "type_alias" | "import_alias" | "catch_block"))
            && std::iter::successors(declaration.parent(), |n| n.parent())
                .find(|n| {
                    matches!(
                        n.kind(),
                        "function_declaration"
                            | "lambda_literal"
                            | "statements"
                            | "class_body"
                            | "class_declaration"
                    )
                })
                .is_none_or(|scope| scope.byte_range().contains(&type_site))
        {
            return None;
        }
    }
    imported.then_some(class)
}

/// Inspect literal attributes on start tags, not commented views or references in other values.
fn layout_has_binding(mut xml: &str, id: Option<&str>) -> bool {
    use std::sync::LazyLock;

    static ATTRIBUTE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"([\w:.-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).expect("XML attribute")
    });
    let mut found = false;
    while let Some((_, tag)) = xml.split_once('<') {
        if let Some(comment) = tag.strip_prefix("!--") {
            let Some((_, rest)) = comment.split_once("-->") else {
                return false;
            };
            xml = rest;
            continue;
        }
        let Some((tag, rest)) = tag.split_once('>') else {
            return false;
        };
        xml = rest;
        if tag.starts_with('/') || tag.starts_with("?xml ") {
            continue;
        }
        if !tag.starts_with(|c: char| c.is_ascii_alphabetic()) || tag.contains('<') {
            return false;
        }
        found |= id.is_none();
        for attr in ATTRIBUTE.captures_iter(tag) {
            let (_, [key, value]) = attr.extract();
            if key == "tools:viewBindingIgnore" && value == "true" {
                return false;
            }
            if key == "android:id"
                && let Some(id) = id
            {
                found |= value
                    .strip_prefix("@+id/")
                    .or_else(|| value.strip_prefix("@id/"))
                    == Some(id);
            }
        }
    }
    found
}

/// Inspect only the selected overload. Overrides of Kotlin's standard delegates
/// inherit `operator`, but a same-named ordinary method is not a delegate.
fn kotlin_delegate_owner<'s>(
    root: frigg_syntax::Node<'_>,
    source: &'s str,
    range: PreciseRange,
    name: &str,
) -> Option<&'s str> {
    let text = |node: frigg_syntax::Node<'_>| &source[node.byte_range()];
    let ident = root.descendants().find(|node| {
        node.kind() == "simple_identifier" && text(*node) == name && call_name_range(*node) == range
    })?;
    let method = ident
        .parent()
        .filter(|node| node.kind() == "function_declaration")?;
    let child = |kind| method.named_children().find(|node| node.kind() == kind);
    let modifiers = child("modifiers")?;
    let has = |word| modifiers.named_children().any(|node| text(node) == word);
    let params = child("function_value_parameters")?;
    let mut params = params
        .named_children()
        .filter(|node| node.kind() == "parameter");
    let property = params.nth(1)?;
    if params.count() != usize::from(name == "setValue") {
        return None;
    }
    let type_name = |node: frigg_syntax::Node<'_>| {
        node.named_children()
            .find(|part| part.kind() == "user_type")?
            .named_children()
            .filter(|part| part.kind() == "type_identifier")
            .last()
            .map(text)
    };
    if let Some(receiver) = method.child_by_field_name("receiver") {
        return has("operator").then(|| type_name(receiver)).flatten();
    }
    let class = method
        .parent()
        .filter(|node| node.kind() == "class_body")?
        .parent()?;
    if !has("operator") {
        let inherits = class.named_children().any(|node| {
            node.kind() == "delegation_specifier"
                && matches!(
                    (name, type_name(node)),
                    ("getValue" | "setValue", Some("ReadWriteProperty"))
                        | ("getValue", Some("ReadOnlyProperty"))
                        | ("provideDelegate", Some("PropertyDelegateProvider"))
                )
        });
        if !has("override") || !inherits || type_name(property) != Some("KProperty") {
            return None;
        }
    }
    class
        .named_children()
        .find(|node| node.kind() == "type_identifier")
        .map(text)
}
