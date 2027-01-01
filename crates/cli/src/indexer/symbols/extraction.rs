//! Extracts symbol definitions from source or parallel file batches, separating file access
//! paths from the paths used for stable identity.

use super::*;
use rayon::prelude::*;

/// Stable-symbol identity algorithm version included in public corpus snapshot tokens.
pub const STABLE_SYMBOL_ID_ALGORITHM_VERSION: u32 = 2;

/// Uses `path` for both navigation and stable ids.
pub fn extract_symbols_from_source(
    language: SymbolLanguage,
    path: &Path,
    source: &str,
) -> FriggResult<Vec<SymbolDefinition>> {
    extract_symbols_from_source_with_identity_path(language, path, path, source)
}

/// Hashes the repository-relative `identity_path` into stable ids and retains `path` for navigation.
pub fn extract_symbols_from_source_with_identity_path(
    language: SymbolLanguage,
    path: &Path,
    identity_path: &Path,
    source: &str,
) -> FriggResult<Vec<SymbolDefinition>> {
    extract_symbols_and_tree(language, path, Some(identity_path), source)
        .map(|(symbols, _)| symbols)
}

/// Shares the parse tree with evidence extraction. Blade returns no tree; Blood can return
/// a declaration outline with bodies masked by `frigg-scip-blood`. Without `identity_path`,
/// the caller must assign stable ids.
pub(crate) fn extract_symbols_and_tree(
    language: SymbolLanguage,
    path: &Path,
    identity_path: Option<&Path>,
    source: &str,
) -> FriggResult<(Vec<SymbolDefinition>, Option<Tree>)> {
    let mut symbols = Vec::new();
    let path = &Arc::from(path);
    let tree = if language == SymbolLanguage::Blade {
        // The embedded PHP tree uses generated offsets, not offsets into the template.
        collect_blade_symbols_from_source(path, source, &mut symbols);
        None
    } else {
        let mut parser = parser_for_path(language, path)?;
        let tree = if language == SymbolLanguage::Blood {
            parse_blood_declarations(&mut parser, source).ok_or_else(|| {
                FriggError::Internal("the Blood parser returned no syntax tree".to_owned())
            })?
        } else {
            parser.parse(source).ok_or_else(|| {
                FriggError::Internal(format!(
                    "failed to parse source for symbol extraction: {}",
                    path.display()
                ))
            })?
        };
        collect_symbols_from_tree(language, path, source, &tree, &mut symbols)?;
        Some(tree)
    };
    if let Some(identity_path) = identity_path {
        assign_symbol_identity_path(&mut symbols, identity_path);
    }
    symbols.sort_by(symbol_order_in_file);
    Ok((symbols, tree))
}

pub(crate) fn assign_symbol_identity_path(symbols: &mut [SymbolDefinition], identity_path: &Path) {
    for symbol in symbols {
        symbol.stable_id = stable_symbol_id(
            symbol.language,
            symbol.kind,
            identity_path,
            &symbol.name,
            &symbol.span,
        );
    }
}

/// Selects an adapter by path before reading UTF-8 source. An unsupported path
/// returns `InvalidInput`, unlike batch extraction which skips it.
pub fn extract_symbols_from_file(path: &Path) -> FriggResult<Vec<SymbolDefinition>> {
    let language = SymbolLanguage::from_path(path).ok_or_else(|| {
        FriggError::InvalidInput(format!(
            "unsupported source file extension for symbol extraction: {}",
            path.display()
        ))
    })?;
    let source = fs::read_to_string(path).map_err(FriggError::Io)?;
    extract_symbols_from_source(language, path, &source)
}

/// Reads supported paths in parallel. Returns symbols in path and span order,
/// with diagnostics for individual read and extraction failures.
pub fn extract_symbols_for_paths(paths: &[PathBuf]) -> SymbolExtractionOutput {
    let mut ordered_paths = paths.to_vec();
    ordered_paths.sort();

    extract_symbols_for_ordered_paths(ordered_paths)
}

/// Reads paths as supplied, then strips `root` for checkout-independent symbol ids.
/// Symbols whose paths are not children of `root` become diagnostics after extraction.
pub fn extract_symbols_for_paths_with_root(
    root: &Path,
    paths: &[PathBuf],
) -> SymbolExtractionOutput {
    let mut output = extract_symbols_for_paths(paths);
    assign_repository_relative_symbol_identities(root, &mut output);
    output
}

fn extract_symbols_for_ordered_paths(ordered_paths: Vec<PathBuf>) -> SymbolExtractionOutput {
    let mut output = ordered_paths
        .into_par_iter()
        .filter_map(|path| {
            let language = SymbolLanguage::from_path(&path)?;
            let mut output = SymbolExtractionOutput::default();
            match fs::read_to_string(&path) {
                Ok(source) => match extract_symbols_from_source(language, &path, &source) {
                    Ok(mut symbols) => output.symbols.append(&mut symbols),
                    Err(err) => output.diagnostics.push(SymbolExtractionDiagnostic {
                        path: path.clone(),
                        language: Some(language),
                        message: err.to_string(),
                    }),
                },
                Err(err) => output.diagnostics.push(SymbolExtractionDiagnostic {
                    path: path.clone(),
                    language: Some(language),
                    message: err.to_string(),
                }),
            }
            Some(output)
        })
        .reduce(SymbolExtractionOutput::default, |mut left, mut right| {
            left.symbols.append(&mut right.symbols);
            left.diagnostics.append(&mut right.diagnostics);
            left
        });

    output.symbols.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.span.start_byte.cmp(&right.span.start_byte))
            .then(left.span.end_byte.cmp(&right.span.end_byte))
            .then(left.kind.cmp(&right.kind))
            .then(left.name.cmp(&right.name))
            .then(left.stable_id.cmp(&right.stable_id))
    });
    output.diagnostics.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.language.cmp(&right.language))
            .then(left.message.cmp(&right.message))
    });
    output
}

pub(crate) fn assign_repository_relative_symbol_identities(
    root: &Path,
    output: &mut SymbolExtractionOutput,
) {
    let mut relative_symbols = Vec::with_capacity(output.symbols.len());
    for mut symbol in output.symbols.drain(..) {
        match symbol.path.strip_prefix(root) {
            Ok(relative_path) if !relative_path.as_os_str().is_empty() => {
                let relative_path = relative_path.to_path_buf();
                assign_symbol_identity_path(std::slice::from_mut(&mut symbol), &relative_path);
                relative_symbols.push(symbol);
            }
            Ok(_) | Err(_) => output.diagnostics.push(SymbolExtractionDiagnostic {
                path: symbol.path.to_path_buf(),
                language: Some(symbol.language),
                message: format!(
                    "source path {} is not a repository-relative child of {}",
                    symbol.path.display(),
                    root.display()
                ),
            }),
        }
    }
    output.symbols = relative_symbols;
    output.symbols.sort_by(symbol_definition_order);
    output.diagnostics.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.language.cmp(&right.language))
            .then(left.message.cmp(&right.message))
    });
}

fn collect_symbols_from_tree(
    language: SymbolLanguage,
    path: &Arc<Path>,
    source: &str,
    tree: &Tree,
    symbols: &mut Vec<SymbolDefinition>,
) -> FriggResult<()> {
    let mut push = |kind, name: String, span: SourceSpan| {
        symbols.push(SymbolDefinition {
            stable_id: StableSymbolId::default(),
            language,
            kind,
            name,
            path: Arc::clone(path),
            line: span.start_line,
            span,
        });
    };
    if language == SymbolLanguage::Blood {
        for (kind, name, span) in blood_declarations(source, tree.root_node()) {
            let name = name.trim();
            if !name.is_empty() {
                push(kind, name.to_owned(), span);
            }
        }
        return Ok(());
    }
    if language == SymbolLanguage::Goose {
        for (kind, name, span) in goose_declarations(source, tree.root_node()) {
            push(kind, name, span);
        }
        return Ok(());
    }
    let legacy_roc = language == SymbolLanguage::Roc
        && crate::languages::legacy_roc_header(tree.root_node(), source);
    // Keep the original tree for diagnostics; only the symbol walk uses the retry.
    let recovered = if legacy_roc {
        frigg_scip_roc::recover_legacy_tree(tree, source)
    } else {
        None
    };
    let tree = recovered.as_ref().unwrap_or(tree);
    let readers = symbol_readers(language, path)?;
    let mut python_bindings = HashMap::new();
    let root = tree.root_node();
    if legacy_roc && root.has_error() {
        let records = root
            .named_children()
            .filter(|node| node.kind() == "expr_body" && node.has_error())
            .flat_map(|node| frigg_scip_roc::legacy_record_declarations(node, source))
            // The normal symbol reader handles surviving value declarations.
            .filter(|(token, _)| token.kind() == "=");
        let errors = frigg_scip_roc::legacy_error_declarations(root, source)
            .map(|(_, equal, name)| (equal, name));
        for (token, name) in records.chain(errors) {
            let mut span = source_span(token);
            span.start_byte -= span.start_column - 1;
            span.start_column = 1;
            crate::languages::extend_roc_value(source, name, &mut span);
            push(SymbolKind::Function, name.to_owned(), span);
        }
        for binding in frigg_scip_roc::legacy_local_lambdas(root, source) {
            let name = &source[binding.byte_range()];
            let mut span = source_span(binding);
            crate::languages::extend_roc_value(source, name, &mut span);
            push(SymbolKind::Function, name.to_owned(), span);
        }
        for node in root.named_children() {
            if let Some(split) = frigg_scip_roc::legacy_wildcard_declaration(node, source) {
                // The initializer belongs to the dedented name, not the `_` arm.
                let mut span = source_span(node);
                let equal = split.equal.start_position();
                span.start_byte = split.equal.start_byte() - equal.column;
                span.start_line = equal.row + 1;
                span.start_column = 1;
                let kind = if split.is_function {
                    crate::languages::extend_roc_value(source, split.name, &mut span);
                    SymbolKind::Function
                } else {
                    SymbolKind::Const
                };
                push(kind, split.name.to_owned(), span);
            }
        }
    }
    for node in root.descendants() {
        if let Some(read) = readers.get(node)
            && let Some((mut kind, name)) = read(source, node)
        {
            // Match the Python resolver: class bindings outrank __init__ assignments,
            // which outrank other methods. The first binding wins within a rank.
            if language == SymbolLanguage::Python
                && matches!(
                    kind,
                    SymbolKind::Static
                        | SymbolKind::Const
                        | SymbolKind::Property
                        | SymbolKind::Field
                )
            {
                let mut parents = std::iter::successors(node.parent(), |parent| parent.parent());
                let rank = if kind == SymbolKind::Field {
                    let method = parents.find(|p| {
                        matches!(
                            p.kind(),
                            "function_definition" | "async_function_definition"
                        )
                    });
                    match method.and_then(|p| p.child_by_field_name("name")) {
                        Some(n) if source.get(n.byte_range()) == Some("__init__") => 1,
                        _ => 2,
                    }
                } else {
                    0
                };
                let class = parents
                    .find(|p| p.kind() == "class_definition")
                    .map(|p| p.id());
                let binding = python_bindings
                    .entry((class, name))
                    .or_insert((rank, kind, node));
                if rank < binding.0 {
                    *binding = (rank, kind, node);
                }
            } else {
                let mut span = source_span(node);
                // A broken record field can become a type annotation on the next
                // top-level declaration. Only the dedented binding owns a symbol.
                if legacy_roc
                    && node.has_error()
                    && span.start_column > 1
                    && let Some(declaration) = match node.kind() {
                        "value_declaration" => Some(node),
                        "annotation_type_def" => {
                            node.parent().filter(|n| n.kind() == "value_declaration")
                        }
                        _ => None,
                    }
                    && let Some(left) = declaration
                        .named_children()
                        .find(|n| n.kind() == "decl_left")
                {
                    if frigg_scip_roc::legacy_swallowed_lambda(left, source) {
                        continue;
                    }
                    if left.start_position().column == 0 {
                        if node != declaration {
                            continue;
                        }
                        span.start_byte = left.start_byte();
                        span.start_line = left.start_position().row + 1;
                        span.start_column = 1;
                    }
                }
                if legacy_roc && node.kind() == "value_declaration" {
                    if crate::languages::extend_roc_value(source, &name, &mut span) {
                        kind = SymbolKind::Function;
                    } else if span.start_column > 1
                        && kind == SymbolKind::Const
                        && let Some(left) = node.named_children().find(|n| n.kind() == "decl_left")
                    {
                        // Recovery lifts locals to file scope. Only the pattern belongs
                        // to the local; the enclosing function calls the initializer.
                        span = source_span(left);
                    }
                }
                // A destructuring pattern can begin with a discard or a field label.
                // Keep the declaration extent but navigate to the name it binds.
                if language == SymbolLanguage::Roc
                    && source[node.byte_range()].starts_with(['(', '{', '['])
                    && let Some(binding) = crate::languages::roc_value_binding(node)
                {
                    let start = binding.start_position();
                    span.start_byte = binding.start_byte();
                    span.start_line = start.row + 1;
                    span.start_column = start.column + 1;
                }
                push(kind, name, span);
            }
        }
    }
    for ((_, name), (_, kind, node)) in python_bindings {
        push(kind, name, source_span(node));
    }
    Ok(())
}

pub(crate) fn push_symbol_definition(
    symbols: &mut Vec<SymbolDefinition>,
    language: SymbolLanguage,
    kind: SymbolKind,
    path: &Arc<Path>,
    name: &str,
    span: SourceSpan,
) {
    let trimmed_name = name.trim();
    if trimmed_name.is_empty() {
        return;
    }
    let stable_id = stable_symbol_id(language, kind, path, trimmed_name, &span);
    if symbols.iter().any(|symbol| symbol.stable_id == stable_id) {
        return;
    }
    symbols.push(SymbolDefinition {
        stable_id,
        language,
        kind,
        name: trimmed_name.to_owned(),
        path: Arc::clone(path),
        line: span.start_line,
        span,
    });
}

fn stable_symbol_id(
    language: SymbolLanguage,
    kind: SymbolKind,
    path: &Path,
    name: &str,
    span: &SourceSpan,
) -> StableSymbolId {
    let mut hasher = Hasher::new();
    hasher.update(&STABLE_SYMBOL_ID_ALGORITHM_VERSION.to_le_bytes());
    hasher.update(&[0]);
    hasher.update(language.as_str().as_bytes());
    hasher.update(&[0]);
    hasher.update(kind.as_str().as_bytes());
    hasher.update(&[0]);
    for (index, part) in path.to_string_lossy().split('\\').enumerate() {
        if index > 0 {
            hasher.update(b"/");
        }
        hasher.update(part.as_bytes());
    }
    hasher.update(&[0]);
    hasher.update(name.as_bytes());
    hasher.update(&[0]);
    hasher.update(format!("{}\0{}", span.start_byte, span.end_byte).as_bytes());
    hasher.finalize().into()
}

fn symbol_definition_order(
    left: &SymbolDefinition,
    right: &SymbolDefinition,
) -> std::cmp::Ordering {
    left.path
        .cmp(&right.path)
        .then_with(|| symbol_order_in_file(left, right))
}

fn symbol_order_in_file(left: &SymbolDefinition, right: &SymbolDefinition) -> std::cmp::Ordering {
    (left.span.start_byte, left.span.end_byte, left.kind)
        .cmp(&(right.span.start_byte, right.span.end_byte, right.kind))
        .then_with(|| left.name.cmp(&right.name))
        .then_with(|| left.stable_id.cmp(&right.stable_id))
}
