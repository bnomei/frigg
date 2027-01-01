//! Resolve definition and declaration anchors from issued targets, names or source locations.
//! Cursor queries share a SCIP lookup and language-specific fallbacks. A missing
//! binding can yield recovery actions without a definition row.

use super::*;
use crate::indexer::SymbolKind;
use crate::mcp::server::navigation_precise::GradleInput;
use crate::mcp::server::session_result_cache::SessionResultHandleLookup;
use crate::mcp::types::{
    DocumentSymbolsParams, NextActionRole, NextActionTarget, ResultUnit, TargetRef,
    canonical_next_action,
};
use std::sync::LazyLock;

fn error_code_tag(error: &ErrorData) -> Option<&str> {
    error
        .data
        .as_ref()
        .and_then(|value| value.get("error_code"))
        .and_then(|value| value.as_str())
}

struct SelectedNavigationLocationArgs {
    display_symbol: String,
    path: String,
    line: usize,
    column: usize,
    kind: Option<String>,
    precision: Option<String>,
}

struct DefinitionCursor<'a> {
    corpora: &'a [Arc<RepositorySymbolCorpus>],
    path: String,
    line: usize,
    column: Option<usize>,
    hint: Option<NavigationLocationTokenHint>,
}

/// Location response and resolution provenance.
struct PlaceAnswer {
    response: GoToDefinitionResponse,
    /// Set only for a single-repository answer.
    repository_id: Option<String>,
    precise_symbol: Option<String>,
    precision: String,
    resolution_source: &'static str,
    precise_artifacts_ingested: usize,
    precise_artifacts_failed: usize,
}

impl FriggMcpServer {
    fn selected_target_navigation_location(
        target_corpus: &RepositorySymbolCorpus,
        target: &SymbolCandidate,
        args: SelectedNavigationLocationArgs,
    ) -> NavigationLocation {
        // TypeScript overloads share a SCIP identity, but each method outline has its own ID.
        let mut selected = &target.symbol;
        if target.symbol.language == SymbolLanguage::TypeScript
            && target.symbol.kind == SymbolKind::Method
            && !args.path.is_empty()
            && let Some(index) = Self::unique_coordinate_symbol_index(
                target_corpus,
                &args.path,
                args.line,
                Some(args.column),
            )
            && let method = &target_corpus.symbols[index]
            && method.kind == SymbolKind::Method
            && method.name == args.display_symbol
        {
            selected = method;
        }
        let (container, signature) =
            Self::symbol_context_for_stable_id(target_corpus, selected.stable_id);
        NavigationLocation {
            match_id: None,
            target_ref: None,
            stable_symbol_id: Some(if selected.stable_id == target.symbol.stable_id {
                target.id.clone()
            } else {
                selected.stable_id.to_string()
            }),
            symbol: args.display_symbol,
            repository_id: target_corpus.repository_id.clone(),
            path: if args.path.is_empty() {
                Self::relative_display_path(&target.root, &target.symbol.path)
            } else {
                args.path
            },
            line: args.line,
            column: args.column,
            kind: args.kind,
            container,
            signature,
            precision: args.precision,
            follow_up_structural: Vec::new(),
        }
    }

    fn php_helper_definition_matches(
        corpora: &[Arc<RepositorySymbolCorpus>],
        helper: NavigationPhpHelperKind,
        name: &str,
        include_follow_up_structural: bool,
    ) -> Vec<NavigationLocation> {
        if name.is_empty() || name.contains(['\n', '\r', '*']) {
            return Vec::new();
        }
        let (kind, translation) = match helper {
            NavigationPhpHelperKind::Route => ("route", None),
            NavigationPhpHelperKind::Translation => {
                let Some((group, item)) = name.split_once('.') else {
                    return Vec::new();
                };
                if group.is_empty() || group.contains(['/', '\\', ':']) || item.is_empty() {
                    return Vec::new();
                }
                ("translation", Some((format!("{group}.php"), item)))
            }
            _ => return Vec::new(),
        };

        let mut matches = Vec::new();
        for corpus in corpora {
            let mut corpus_matches = Vec::new();
            for path in &corpus.source_paths {
                if let Some((file, _)) = &translation
                    && !path.ends_with(file)
                {
                    continue;
                }
                if supported_language_for_path(path, LanguageCapability::StructuralSearch)
                    != Some(SymbolLanguage::Php)
                {
                    continue;
                }

                let relative_path = Self::relative_display_path(&corpus.root, path);
                if let Some((file, _)) = &translation {
                    let locale_file = relative_path
                        .strip_prefix("lang/")
                        .or_else(|| relative_path.strip_prefix("resources/lang/"));
                    if locale_file
                        .and_then(|path| path.split_once('/'))
                        .is_none_or(|(locale, tail)| locale.is_empty() || tail != file)
                    {
                        continue;
                    }
                } else if !relative_path.starts_with("routes/") {
                    continue;
                }

                if !Self::navigation_path_within_root(&corpus.root, path) {
                    continue;
                }

                let Ok(source) = workspace_file::read_to_string(&corpus.root, path) else {
                    continue;
                };

                let offsets = match &translation {
                    Some((_, item)) => {
                        frigg_scip_php::translation_definition_offsets(&source, item)
                    }
                    None => frigg_scip_php::route_definition_offsets(&source, name),
                };
                for offset in offsets {
                    let (line, column) = crate::indexer::line_column_for_offset(&source, offset);
                    corpus_matches.push(NavigationLocation {
                        match_id: None,
                        target_ref: None,
                        stable_symbol_id: None,
                        symbol: name.to_owned(),
                        repository_id: corpus.repository_id.clone(),
                        path: relative_path.clone(),
                        line,
                        column,
                        kind: Some(kind.to_owned()),
                        container: None,
                        signature: None,
                        precision: Some("heuristic".to_owned()),
                        follow_up_structural: Vec::new(),
                    });
                }
            }

            if include_follow_up_structural {
                Self::populate_navigation_location_follow_up_structural(
                    &corpus.root,
                    &mut corpus_matches,
                );
            }
            matches.extend(corpus_matches);
        }

        Self::sort_navigation_locations(&mut matches);
        matches.dedup_by(|left, right| {
            left.repository_id == right.repository_id
                && left.path == right.path
                && left.line == right.line
                && left.column == right.column
                && left.symbol == right.symbol
                && left.kind == right.kind
                && left.precision == right.precision
        });
        matches
    }

    /// Return the loaded graph even when the cursor alone cannot identify a target.
    fn answer_at_place(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        (path, line, column): (&str, usize, Option<usize>),
        location_hint: Option<&NavigationLocationTokenHint>,
        include_follow_up_structural: bool,
        freshness_basis: &Value,
    ) -> Result<(Option<CachedPreciseGraph>, Option<PlaceAnswer>), ErrorData> {
        let resource_budgets = self.find_references_resource_budgets();
        let respond = |matches: Vec<NavigationLocation>,
                       mode: NavigationMode,
                       target_selection: NavigationTargetSelectionSummary,
                       metadata: Value| {
            let metadata = Self::metadata_with_freshness_basis(metadata, freshness_basis);
            let (metadata, note) = Self::metadata_note_pair(metadata);
            GoToDefinitionResponse {
                completeness: Self::navigation_completeness(
                    ResultUnit::Definition,
                    matches.len(),
                    Some(matches.len()),
                    mode,
                    false,
                    None,
                ),
                matches,
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                mode,
                target_selection: Some(target_selection),
                metadata,
                note,
                location_warning: None,
                ambiguous_location: None,
                recovery: RecoveryFields::default(),
            }
        };

        let helper =
            location_hint.filter(|hint| hint.resolution_source == "location_token_php_helper");
        if let Some(token_hint) = helper {
            if let Some(helper_kind) = token_hint.helper_kind
                && let Some(target) = self.select_direct_precise_navigation_target_for_php_helper(
                    corpora,
                    &token_hint.symbol_query,
                    helper_kind,
                    resource_budgets,
                )?
            {
                let mut matches = Self::direct_precise_definition_matches_for_target(
                    &target,
                    &token_hint.symbol_query,
                );
                if include_follow_up_structural {
                    Self::populate_navigation_location_follow_up_structural(
                        &target.root,
                        &mut matches,
                    );
                }
                if !matches.is_empty() {
                    let precision = Self::precise_resolution_precision(target.coverage_mode);
                    let precise_symbol = target.precise_target.symbol.clone();
                    let metadata = json!({
                        "precision": precision,
                        "heuristic": false,
                        "target_precise_symbol": precise_symbol,
                        "resolution_source": token_hint.resolution_source,
                        "precise": Self::precise_note_with_count(
                            target.coverage_mode,
                            &target.ingest_stats,
                            "definition_count",
                            matches.len(),
                        )
                    });
                    let selection = Self::navigation_target_selection_summary_for_direct(
                        &token_hint.symbol_query,
                        Some(precise_symbol.clone()),
                        token_hint.resolution_source,
                    );
                    let mode = Self::navigation_mode_from_precision_label(Some(precision));
                    let answer = PlaceAnswer {
                        response: respond(matches, mode, selection, metadata),
                        repository_id: None,
                        precise_symbol: Some(precise_symbol),
                        precision: precision.to_owned(),
                        resolution_source: token_hint.resolution_source,
                        precise_artifacts_ingested: target.ingest_stats.artifacts_ingested,
                        precise_artifacts_failed: target.ingest_stats.artifacts_failed,
                    };
                    return Ok((None, Some(answer)));
                }
            }

            if let Some(
                kind @ (NavigationPhpHelperKind::Route | NavigationPhpHelperKind::Translation),
            ) = token_hint.helper_kind
            {
                let matches = Self::php_helper_definition_matches(
                    corpora,
                    kind,
                    &token_hint.symbol_query,
                    include_follow_up_structural,
                );
                if !matches.is_empty() {
                    let (resolution_source, helper, field) =
                        if kind == NavigationPhpHelperKind::Route {
                            (
                                "location_token_php_helper_route_source",
                                "route",
                                "target_route_name",
                            )
                        } else {
                            (
                                "location_token_php_helper_translation_source",
                                "translation",
                                "target_translation_key",
                            )
                        };
                    let metadata = json!({
                        "precision": "heuristic",
                        "heuristic": true,
                        "fallback_reason": format!("{helper}_helper_source"),
                        "resolution_source": resolution_source,
                        "helper_kind": helper,
                        (field): token_hint.symbol_query,
                    });
                    let mut selection = Self::navigation_target_selection_summary_for_direct(
                        &token_hint.symbol_query,
                        None,
                        resolution_source,
                    );
                    if kind == NavigationPhpHelperKind::Translation {
                        // No application locale is known. Every matching locale ranks equally.
                        selection.candidate_count = matches.len();
                        selection.same_rank_candidate_count = matches.len();
                        selection.ambiguous_query = matches.len() > 1;
                    }
                    let mode = NavigationMode::HeuristicNoPrecise;
                    let answer = PlaceAnswer {
                        response: respond(matches, mode, selection, metadata),
                        repository_id: None,
                        precise_symbol: None,
                        precision: "heuristic".to_owned(),
                        resolution_source,
                        precise_artifacts_ingested: 0,
                        precise_artifacts_failed: 0,
                    };
                    return Ok((None, Some(answer)));
                }
            }
        }

        // A missing translation is not a reference to its containing view.
        if helper.is_some_and(|hint| hint.helper_kind == Some(NavigationPhpHelperKind::Translation))
        {
            return Ok((None, None));
        }
        let [corpus] = corpora else {
            return Ok((None, None));
        };
        let precise_graph = self.precise_graph_for_corpus(corpus, resource_budgets).ok();
        let mut choices = None;
        let found = precise_graph.clone().and_then(|precise_graph| {
            let path = Self::requested_location_path_for_corpus(corpus, path);
            let precise_graph = Self::precise_graph_for_file(precise_graph, &path);
            let mut targets =
                Self::precise_symbols_at(&precise_graph.graph, corpus, &path, line, column);
            // A dynamic key such as @lang($item['title']) may still contain
            // an indexed variable. Never resolve the key by spelling alone.
            if location_hint
                .is_some_and(|hint| hint.helper_kind == Some(NavigationPhpHelperKind::Translation))
            {
                targets.retain(|target| crate::graph::is_local_symbol(&target.symbol));
            }
            choices = Self::shared_reference_choices(
                corpus,
                &precise_graph.graph,
                &targets,
                (&path, line, column),
            );
            if choices.is_some() {
                return None;
            }
            Self::try_precise_definition_fast_path(
                corpus,
                precise_graph,
                targets,
                include_follow_up_structural,
                (&path, line, column),
                freshness_basis,
            )
        });
        let resolution_source = "location_precise_cache";
        let Some((Json(mut response), repository_id, precise_symbol, precision)) = found else {
            let unselected = choices.or_else(|| {
                column.and_then(|column| {
                    Self::outside_target_at(
                        corpora,
                        precise_graph.as_ref(),
                        (path, line, &[column]),
                    )
                })
            });
            let answer = unselected.map(|target| {
                let summary = Self::navigation_target_selection_summary_for_selection(
                    corpora,
                    &target.symbol_query,
                    &target.selection,
                    resolution_source,
                );
                let (mode, metadata) = Self::answer_without_target(
                    &target.selection,
                    Some(&summary),
                    Some(resolution_source),
                    ResultUnit::Definition,
                );
                PlaceAnswer {
                    precision: metadata["precision"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    response: respond(Vec::new(), mode, summary, metadata),
                    repository_id: Some(corpus.repository_id.clone()),
                    precise_symbol: None,
                    resolution_source,
                    precise_artifacts_ingested: 0,
                    precise_artifacts_failed: 0,
                }
            });
            return Ok((precise_graph, answer));
        };
        let selected_id = response
            .matches
            .first()
            .and_then(|first| first.stable_symbol_id.as_ref())
            .filter(|id| {
                response
                    .matches
                    .iter()
                    .all(|row| row.stable_symbol_id.as_ref() == Some(*id))
            })
            .unwrap_or(&precise_symbol);
        response.target_selection = Some(Self::navigation_target_selection_summary_for_direct(
            location_hint.map_or(precise_symbol.as_str(), |hint| hint.symbol_query.as_str()),
            Some(selected_id.clone()),
            resolution_source,
        ));
        let answer = PlaceAnswer {
            response,
            repository_id: Some(repository_id),
            precise_symbol: Some(precise_symbol),
            precision,
            resolution_source,
            precise_artifacts_ingested: 0,
            precise_artifacts_failed: 0,
        };
        Ok((precise_graph, Some(answer)))
    }

    /// Unbound search hits can name a PHP helper, a Goose overload set, or both
    /// the field and value of a Roc shorthand. An issued symbol ID takes priority.
    fn definition_cursor<'a>(
        &self,
        corpora: &'a [Arc<RepositorySymbolCorpus>],
        target: Option<&TargetRef>,
        repository_id: Option<&str>,
        place: (Option<&str>, Option<usize>, Option<usize>),
    ) -> Result<Option<DefinitionCursor<'a>>, ErrorData> {
        let mut scope = corpora;
        let (path, line, column) = match target {
            Some(
                target @ TargetRef::ResultMatch {
                    result_handle,
                    match_id,
                    ..
                },
            ) => {
                let SessionResultHandleLookup::Found(anchor) =
                    self.session_result_target_lookup(target)
                else {
                    return Ok(None);
                };
                let Some(corpus) = corpora
                    .iter()
                    .find(|c| c.repository_id == anchor.repository_id)
                else {
                    return Ok(None);
                };
                let language = SymbolLanguage::of_names_in(Path::new(&anchor.path));
                if let Some(id) = &anchor.stable_symbol_id {
                    // Only a field's own outline position can narrow a shared Nim
                    // definition. A reference may carry its owner's ID instead.
                    if language != Some(SymbolLanguage::Nim)
                        || !Self::unique_coordinate_symbol_index(
                            corpus,
                            &anchor.path,
                            anchor.line,
                            anchor.column,
                        )
                        .is_some_and(|index| {
                            let symbol = &corpus.symbols[index];
                            symbol.kind == SymbolKind::Field && symbol.stable_id.to_string() == *id
                        })
                    {
                        return Ok(None);
                    }
                } else if !matches!(
                    language,
                    Some(
                        SymbolLanguage::Php
                            | SymbolLanguage::Goose
                            | SymbolLanguage::Roc
                            | SymbolLanguage::Nim
                    )
                ) {
                    return Ok(None);
                }
                scope = std::slice::from_ref(corpus);
                self.verify_result_target_anchor_freshness(result_handle, match_id, &anchor)?;
                (anchor.path.clone(), anchor.line, anchor.column)
            }
            None => match place {
                (Some(path), Some(line), column) => (path.to_owned(), line, column),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let hint = column.and_then(|column| {
            if SymbolLanguage::of_names_in(Path::new(&path)) != Some(SymbolLanguage::Php) {
                return Self::navigation_symbol_query_token_from_location(
                    scope,
                    repository_id,
                    &path,
                    line,
                    column,
                );
            }
            // Bind both the source read and the language-file search to the same repository.
            let mut files = scope.iter().filter_map(|corpus| {
                let only = std::slice::from_ref(corpus);
                let relative = Self::file_beside_symbol(only, Some(&path), repository_id)?;
                Some((corpus, relative))
            });
            let (corpus, relative_path) = files.next()?;
            if files.next().is_some() {
                return None;
            }
            let hint = Self::php_definition_hint(corpus, relative_path, line, column)?;
            if hint.helper_kind == Some(NavigationPhpHelperKind::Translation) {
                scope = std::slice::from_ref(corpus);
            }
            Some(hint)
        });
        if target.is_some()
            && !matches!(
                SymbolLanguage::of_names_in(Path::new(&path)),
                Some(SymbolLanguage::Roc | SymbolLanguage::Nim)
            )
            && !hint.as_ref().is_some_and(|hint| {
                hint.resolution_source == "location_token_goose"
                    || column
                        .is_some_and(|column| Self::is_laravel_binding(scope, hint, line, column))
            })
        {
            return Ok(None);
        }
        Ok(Some(DefinitionCursor {
            corpora: scope,
            path,
            line,
            column,
            hint,
        }))
    }

    fn php_definition_hint(
        corpus: &RepositorySymbolCorpus,
        relative_path: String,
        line: usize,
        column: usize,
    ) -> Option<NavigationLocationTokenHint> {
        let file = corpus.root.join(&relative_path);
        let text = Self::read_source_line_for_navigation(&corpus.root, &file, line).ok()?;
        let offset = byte_offset_for_line_column(&text, 1, column)?;
        let helper = Self::php_helper_string_token_around_offset(&text, offset);
        let (symbol_query, helper_kind, resolution_source) = if let Some((name, kind)) = helper {
            (name, Some(kind), "location_token_php_helper")
        } else {
            (
                Self::identifier_token_around_offset(&text, offset)?,
                None,
                "location_token",
            )
        };
        let mut hint = NavigationLocationTokenHint {
            symbol_query,
            relative_path,
            resolution_source,
            helper_kind,
            rust_hint: None,
            scoped_selection: None,
        };
        // A quoted prefix can be part of a concatenation; a dynamic argument may have no
        // quotes at all. Only parse the file when the cursor line contains a helper call.
        if helper_kind == Some(NavigationPhpHelperKind::Translation)
            || (helper_kind.is_none()
                && ["__", "trans", "trans_choice", "Lang::get", "@lang"]
                    .into_iter()
                    .any(|name| {
                        text.match_indices(name).any(|(at, _)| {
                            at <= offset && text[at + name.len()..].trim_start().starts_with('(')
                        })
                    }))
        {
            let source = workspace_file::read_to_string(&corpus.root, &file).ok()?;
            let offset = byte_offset_for_line_column(&source, line, column)?;
            let key = frigg_scip_php::translation_key_at(&hint.relative_path, &source, offset);
            if key.is_some() || helper_kind == Some(NavigationPhpHelperKind::Translation) {
                hint.helper_kind = Some(NavigationPhpHelperKind::Translation);
                if let Some(frigg_scip_php::TranslationKey::Literal(key)) = key {
                    hint.symbol_query = key;
                    hint.resolution_source = "location_token_php_helper";
                } else {
                    hint.resolution_source = "location_token_php_unresolved_translation";
                }
            }
        }
        Some(hint)
    }

    fn is_laravel_binding(
        corpora: &[Arc<RepositorySymbolCorpus>],
        hint: &NavigationLocationTokenHint,
        line: usize,
        column: usize,
    ) -> bool {
        if matches!(
            hint.helper_kind,
            Some(NavigationPhpHelperKind::Route | NavigationPhpHelperKind::Translation)
        ) {
            return true;
        }
        if hint.helper_kind.is_some() || !hint.relative_path.ends_with(".blade.php") {
            return false;
        }
        corpora.iter().any(|corpus| {
            let file = corpus.root.join(&hint.relative_path);
            let Ok(source) = workspace_file::read_to_string(&corpus.root, &file) else {
                return false;
            };
            let Some(offset) = byte_offset_for_line_column(&source, line, column) else {
                return false;
            };
            frigg_blade_syntax::parse(&source).nodes.iter().any(|node| {
                if !node.range.contains(&offset) {
                    return false;
                }
                let text = source[node.range.clone()].trim_start();
                match node.kind {
                    "directive" | "directive_start" | "directive_end" => {
                        text.strip_prefix('@') == Some(hint.symbol_query.as_str())
                    }
                    // Stack names and other directive keys have no PHP fallback. Leave
                    // expressions following the key to normal variable resolution.
                    "parameter" if text.starts_with(['\'', '"']) => {
                        Self::first_simple_quoted_span_in_line(
                            &source,
                            node.range.start,
                            node.range.end,
                        )
                        .is_some_and(|(start, end)| {
                            start < offset
                                && offset < end
                                && !(text.starts_with('"') && source[start..end].contains('$'))
                        })
                    }
                    _ => false,
                }
            })
        })
    }

    /// Keep the cursor lookup's graph so a concurrent rebuild cannot change the fallback target.
    fn resolve_place_fallback(
        corpora: &[Arc<RepositorySymbolCorpus>],
        (path, line, column): (&str, usize, Option<usize>),
        repository_id: Option<&str>,
        location_hint: Option<NavigationLocationTokenHint>,
        precise_graph: Option<CachedPreciseGraph>,
    ) -> Result<ResolvedNavigationTarget, ErrorData> {
        // Laravel helpers and Blade directives have their own namespaces. Missing bindings
        // must not select a same-named member or the enclosing Blade section.
        if let (Some(hint), Some(column)) = (&location_hint, column)
            && Self::is_laravel_binding(corpora, hint, line, column)
        {
            return Ok(ResolvedNavigationTarget {
                symbol_query: hint.symbol_query.clone(),
                selection: NavigationTargetSelection::Unresolved(None),
                resolution_source: hint.resolution_source,
                precise_graph,
            });
        }
        let resolved = Self::resolve_navigation_target_from_location_hint(
            corpora,
            path,
            line,
            column,
            repository_id,
            location_hint,
        );
        let mut target = match column {
            Some(column) => Self::unless_open(
                resolved,
                corpora,
                precise_graph.as_ref(),
                (path, line, column),
            )?,
            None => resolved?,
        };
        target.precise_graph = precise_graph;
        Ok(target)
    }

    /// An Android resource name may appear only in the filename, not in the file's contents.
    /// Match the actual cursor token, not a different resource on the line or `android.R`.
    fn android_resource_files(
        &self,
        corpus: &RepositorySymbolCorpus,
        file: &str,
        cursor: Option<(usize, usize)>,
        name: &str,
    ) -> Option<ListFilesParams> {
        static RESOURCE: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(concat!(
                r"(?:^|[^\w.$])(?:((?:[a-zA-Z_]\w*\.)*)R\.)?",
                r"(anim|animator|color|drawable|font|interpolator|",
                r"layout|menu|mipmap|navigation|raw|transition|xml)\.([a-z_][a-z0-9_]*)\b",
            ))
            .expect("valid Android resource reference")
        });
        let (line, column) = cursor?;
        let offset = column.checked_sub(1)?;
        // Skip the extra source read for names that cannot be Android filenames.
        if name.len() > 255 || !name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') {
            return None;
        }
        let source = self
            .file_content_snapshot(&corpus.root, &corpus.root.join(file))
            .ok()?;
        let text = source.line_text(line)?;
        let resource = RESOURCE.captures_iter(text).find(|resource| {
            resource
                .get(3)
                .is_some_and(|leaf| leaf.range().contains(&offset) && leaf.as_str() == name)
        })?;
        let kind = &resource[2];
        match resource.get(1).map(|prefix| prefix.as_str()) {
            Some("android.") => return None,
            Some(_) => {}
            None => {
                // A bare `drawable` can also be a variable. Require an explicit app import.
                let imported = (1..line).any(|row| {
                    let Some(text) = source.line_text(row) else {
                        return false;
                    };
                    let mut words = text.split_whitespace();
                    if words.next() != Some("import") {
                        return false;
                    }
                    let Some(path) = words
                        .next()
                        .and_then(|path| path.trim_end_matches(';').strip_suffix(kind))
                    else {
                        return false;
                    };
                    path.ends_with(".R.") && path != "android.R." && words.next() != Some("as")
                });
                if !imported {
                    return None;
                }
            }
        }
        Some(ListFilesParams {
            repository_id: Some(corpus.repository_id.clone()),
            glob: Some(format!("{name}.*")),
            path_regex: Some(format!(r"(?:^|/)res/{kind}(?:-[^/]+)?/[^/]+$")),
            limit: Some(10),
            ..Default::default()
        })
    }

    /// A message exposes its maps as `fieldMap` even outside a Kotlin DSL or `copy` block.
    /// Check the same schema evidence before accepting an outside verdict and during recovery.
    pub(in crate::mcp::server) fn kotlin_map_spelling<'a>(
        corpus: &'a RepositorySymbolCorpus,
        source: &str,
        (line, column): (usize, usize),
        name: &str,
    ) -> Option<&'a str> {
        if !corpus.has_proto_schema
            || !name.ends_with("Map")
            || !name.starts_with(|c: char| c.is_ascii_lowercase())
        {
            return None;
        }
        let offset = byte_offset_for_line_column(source, line, column)?;
        let maps = corpus.proto_maps.get_or_init(|| {
            let mut maps = frigg_scip_jvm::ProtoMaps::default();
            if let Ok(files) = crate::manifest_validation::live_files(&corpus.root) {
                for file in files.entries.iter() {
                    if file.path.extension().is_some_and(|ext| ext == "proto")
                        && let Some(text) = Self::generated_name_input(&corpus.root, &file.path)
                    {
                        maps.add_schema(&text);
                    }
                }
            }
            maps
        });
        maps.spelling_at(source, offset, name)
    }

    // Generated Kotlin DSL names differ from the message and field names written in a schema.
    fn kotlin_schema_spelling(
        &self,
        corpus: &RepositorySymbolCorpus,
        file: &str,
        cursor: Option<(usize, usize)>,
        name: &str,
    ) -> Option<String> {
        let (line, column) = cursor?;
        let field = name.starts_with(|c: char| c.is_ascii_lowercase())
            && name.contains(|c: char| c.is_ascii_uppercase());
        if !corpus.has_proto_schema || !(field || name.ends_with("Kt") || name == "Dsl") {
            return None;
        }
        let source = self
            .file_content_snapshot(&corpus.root, &corpus.root.join(file))
            .ok()?;
        if field {
            if name.ends_with("Map")
                && let Some(spelling) = Self::kotlin_map_spelling(
                    corpus,
                    &source.read_file_content(),
                    (line, column),
                    name,
                )
            {
                return Some(spelling.to_owned());
            }
            // Other field names still need a possible DSL receiver or copy block.
            for row in (1..=line).rev() {
                let text = source.line_text(row)?;
                if text.contains("Kt.Dsl") || text.contains(".copy {") {
                    return Some(Self::camel_to_snake_case(name));
                }
                if text.trim_start().starts_with('}') || text.contains("fun ") {
                    break;
                }
            }
            return None;
        }
        static DSL: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"\b([A-Z]\w*)Kt\s*\.\s*Dsl\b").expect("Kotlin protobuf receiver")
        });
        let offset = column.checked_sub(1)?;
        let receiver = DSL
            .captures_iter(source.line_text(line)?)
            .find(|hit| hit.get(0).is_some_and(|m| m.range().contains(&offset)))?;
        Some(receiver[1].to_owned())
    }

    /// Suggest checks for an unresolved name in a single repository. Build inputs,
    /// schemas and resource paths guide the search but do not establish a binding.
    fn recover_unresolved_source(
        &self,
        (corpora, graph): (&[Arc<RepositorySymbolCorpus>], Option<&SymbolGraph>),
        target: Option<&TargetRef>,
        path: Option<&str>,
        cursor: Option<(usize, usize)>,
        selection: Option<&NavigationTargetSelectionSummary>,
        recovery: &mut RecoveryFields,
    ) {
        let Some(selection) = selection else {
            return;
        };
        if selection.status != NavigationTargetSelectionStatus::Unresolved {
            return;
        }
        // Resolution has already validated the handle and checked its revision.
        let anchor = target.and_then(|target| match self.session_result_target_lookup(target) {
            SessionResultHandleLookup::Found(anchor) => Some(anchor),
            _ => None,
        });
        let (path, cursor) = match (&anchor, path) {
            (Some(hit), _) => (
                hit.path.as_str(),
                hit.column.map(|column| (hit.line, column)),
            ),
            (None, Some(path)) => (path, cursor),
            _ => return,
        };
        let language = SymbolLanguage::from_path(Path::new(path));
        let jvm = matches!(
            language,
            Some(SymbolLanguage::Kotlin | SymbolLanguage::Java)
        );
        if !jvm
            && !matches!(
                language,
                Some(
                    SymbolLanguage::Goose
                        | SymbolLanguage::Lua
                        | SymbolLanguage::Nim
                        | SymbolLanguage::Rust
                        | SymbolLanguage::Roc
                        | SymbolLanguage::Rattle
                )
            )
            && !Self::unsupported_navigation_source(path)
        {
            return;
        }
        // Only pin a search when the requested path identifies one repository file.
        let mut files = corpora.iter().filter_map(|corpus| {
            let file = Self::file_beside_symbol(
                std::slice::from_ref(corpus),
                Some(path),
                anchor.as_ref().map(|hit| hit.repository_id.as_str()),
            )?;
            Some((corpus, file))
        });
        let (Some((corpus, file)), None) = (files.next(), files.next()) else {
            return;
        };
        if language == Some(SymbolLanguage::Roc)
            && let Some((line, column)) = cursor
            && let Ok(text) =
                Self::read_source_line_for_navigation(&corpus.root, &corpus.root.join(&file), line)
            && let Some(asset) = Self::roc_import_at(&text, column.saturating_sub(1))
        {
            if Path::new(asset).is_absolute() || asset.contains('\\') {
                return;
            }
            let path = Self::relative_display_path(
                &corpus.root,
                &corpus.root.join(file).with_file_name(asset),
            );
            if Path::new(&path).starts_with("..") {
                return;
            }
            *recovery = RecoveryFields::unresolved_name(asset);
            recovery.message = Some(format!("`{asset}` imports a file, not a Roc symbol."));
            recovery.correction_hint =
                Some("Check the path relative to the importing module with list_files.".into());
            recovery.related_tools = vec!["list_files".into()];
            recovery.set_next_actions([canonical_next_action(
                "list-roc-import",
                NextActionRole::Inspect,
                0,
                NextActionTarget::ListFiles(ListFilesParams {
                    repository_id: Some(corpus.repository_id.clone()),
                    path_regex: Some(format!("^{}$", regex::escape(&path))),
                    ..Default::default()
                }),
                "check for the imported file in this repository",
            )]);
            return;
        }
        // Preserve the written qualifier when declarations share a short name.
        let qualified_path = || {
            static QUALIFIED: LazyLock<regex::Regex> = LazyLock::new(|| {
                regex::Regex::new(r"\b(?:\w+::)+(\w+)\b").expect("qualified name")
            });
            let (line, column) = cursor?;
            let text =
                Self::read_source_line_for_navigation(&corpus.root, &corpus.root.join(&file), line)
                    .ok()?;
            QUALIFIED.captures_iter(&text).find_map(|hit| {
                let member = hit.get(1)?;
                (member.as_str() == selection.symbol_query
                    && member.range().contains(&column.saturating_sub(1)))
                .then(|| hit[0].to_owned())
            })
        };
        if language == Some(SymbolLanguage::Rust) {
            let Some(query) = qualified_path() else {
                return;
            };
            if recovery.is_empty() {
                *recovery = RecoveryFields::unresolved_name(&selection.symbol_query);
            }
            let mut actions = std::mem::take(&mut recovery.next_actions);
            for action in &mut actions {
                action.order = action.order.saturating_add(1);
            }
            actions.push(canonical_next_action(
                "verify-rust-path",
                NextActionRole::VerifyExact,
                0,
                NextActionTarget::SearchText(SearchTextParams {
                    repository_id: Some(corpus.repository_id.clone()),
                    query,
                    word: Some(true),
                    case_sensitive: Some(true),
                    ..Default::default()
                }),
                "compare qualified uses without assuming which implementation applies",
            ));
            recovery.set_next_actions(actions);
            return;
        }
        if let Some(
            language @ (SymbolLanguage::Goose
            | SymbolLanguage::Lua
            | SymbolLanguage::Nim
            | SymbolLanguage::Roc
            | SymbolLanguage::Rattle),
        ) = language
        {
            let name = &selection.symbol_query;
            if !corpus
                .symbols_by_name()
                .named(name)
                .any(|i| corpus.symbols[i].language == language)
            {
                return;
            }
            let qualified = matches!(language, SymbolLanguage::Goose | SymbolLanguage::Rattle)
                .then(qualified_path)
                .flatten();
            // An import alias need not appear in the declaration's canonical path.
            let lookup = qualified.as_ref().filter(|query| {
                crate::languages::scoped_symbols_named(
                    query,
                    &corpus.symbols,
                    corpus.symbols_by_name(),
                    &corpus.canonical_symbol_names,
                )
                .into_iter()
                .any(|(i, _)| {
                    corpus.symbols[i].language == language && corpus.symbols[i].name == *name
                })
            });
            *recovery = RecoveryFields::unresolved_name(name);
            recovery.message = Some(format!(
                "Frigg found declarations named `{name}` but cannot link this occurrence to one of them."
            ));
            recovery.correction_hint = Some(
                "Check the type or import before treating a same-name declaration as the target."
                    .to_owned(),
            );
            recovery.related_tools.insert(0, "search_symbol".to_owned());
            recovery.set_next_actions([
                canonical_next_action(
                    format!("inspect-{}-declarations", language.as_str()),
                    NextActionRole::Inspect,
                    0,
                    NextActionTarget::SearchSymbol(SearchSymbolParams {
                        repository_id: Some(corpus.repository_id.clone()),
                        query: lookup.unwrap_or(name).clone(),
                        path_class: Some(SearchSymbolPathClass::Any),
                        path_regex: if language == SymbolLanguage::Nim {
                            Some(r"(?i)\.nims?$".into())
                        } else {
                            Path::new(&file)
                                .extension()
                                .and_then(|ext| ext.to_str())
                                .map(|ext| format!(r"\.{}$", regex::escape(ext)))
                        },
                        ..Default::default()
                    }),
                    "inspect possible declarations without assuming a resolved link",
                ),
                canonical_next_action(
                    format!("search-{}-uses", language.as_str()),
                    NextActionRole::VerifyExact,
                    1,
                    NextActionTarget::SearchText(SearchTextParams {
                        repository_id: Some(corpus.repository_id.clone()),
                        query: qualified.unwrap_or_else(|| name.clone()),
                        ..Default::default()
                    }),
                    "compare how the repository uses this name",
                ),
            ]);
            return;
        }
        if jvm {
            if let (Some(graph), Some(at)) = (graph, cursor)
                && let Some(hint) = graph.jvm_declaration_hint(
                    &corpus.repository_id,
                    &file,
                    at,
                    &selection.symbol_query,
                )
            {
                let name = &selection.symbol_query;
                *recovery = RecoveryFields::unresolved_name(name);
                recovery.message = Some(format!(
                    "Frigg found a possible declaration of `{name}` in scope but cannot confirm the link."
                ));
                recovery.correction_hint = Some(
                    "Check the receiver and any arguments against the suggested declaration."
                        .into(),
                );
                recovery.related_tools = vec!["go_to_definition".into()];
                recovery.set_next_actions([canonical_next_action(
                    "inspect-possible-declaration",
                    NextActionRole::Inspect,
                    0,
                    NextActionTarget::GoToDefinition(GoToDefinitionParams {
                        repository_id: Some(hint.repository_id),
                        path: Some(hint.path),
                        line: Some(hint.range.start_line),
                        column: Some(hint.range.start_column),
                        ..Default::default()
                    }),
                    "inspect the suggested declaration before relying on it",
                )]);
                return;
            }
            if language == Some(SymbolLanguage::Kotlin)
                && let Some(cursor) = cursor
                && let Ok(source) =
                    self.file_content_snapshot(&corpus.root, &corpus.root.join(&file))
                && source.line_text(cursor.0).is_some_and(|line| {
                    if file.ends_with(".gradle.kts") {
                        line.contains("libs.")
                    } else {
                        line.contains("BuildConfig.")
                            || line.contains("Generated")
                            || line.contains("Res.")
                            || line.contains("binding")
                            || selection.symbol_query.ends_with("Binding")
                    }
                })
                && let Some(input) = Self::gradle_accessor_source(
                    &corpus.root,
                    &file,
                    &source.read_file_content(),
                    cursor,
                    &selection.symbol_query,
                    graph.map(|graph| (graph, corpus.as_ref())),
                )
            {
                let name = &selection.symbol_query;
                let word = !matches!(input, GradleInput::GeneratedClass);
                let (id, message, reason, query, path_regex) = match input {
                    GradleInput::GeneratedClass => (
                        "search-kotlin-generator",
                        format!(
                            "`{name}` may be generated in a project package. Frigg could not locate its declaration."
                        ),
                        "check Kotlin build logic for the generated class name",
                        format!("\"{name}\""),
                        r"\.kts?$".into(),
                    ),
                    GradleInput::GeneratedKey => (
                        "search-kotlin-generator-key",
                        format!(
                            "`{name}` may come from a project catalog. Frigg could not locate its declaration."
                        ),
                        "check configuration files for a possible generator input",
                        name.to_ascii_lowercase(),
                        r"\.(json|toml|ya?ml|properties)$".into(),
                    ),
                    GradleInput::Catalog { path, key } => (
                        "search-gradle-catalog",
                        format!(
                            "The Gradle catalog contains `{key}`, but Frigg cannot resolve the generated Kotlin accessor."
                        ),
                        "inspect the alias in the Gradle version catalog",
                        key,
                        format!("^{}$", regex::escape(path)),
                    ),
                    GradleInput::BuildConfig { script } => (
                        "search-build-config-field",
                        format!(
                            "The module declares `{name}` with `buildConfigField`, but Frigg cannot resolve the generated field."
                        ),
                        "inspect the field in the module's Gradle build script",
                        name.clone(),
                        format!("^{}$", regex::escape(&script)),
                    ),
                    GradleInput::ComposeValues { src } => (
                        "search-compose-values",
                        format!(
                            "`{name}` may come from this module's Compose resources. Frigg cannot resolve the generated accessor."
                        ),
                        "check the module's default and localized XML values",
                        name.clone(),
                        format!(
                            r"^{}/[^/]+/composeResources/values(?:-[^/]+)?/[^/]+\.xml$",
                            regex::escape(&src)
                        ),
                    ),
                    GradleInput::ViewBinding {
                        layout,
                        id: Some(id),
                    } => (
                        "search-view-binding-id",
                        format!(
                            "Android View Binding may generate `{name}` from `{id}` in `{layout}`. The XML is not a Kotlin definition."
                        ),
                        "inspect the view ID in this module's layout",
                        id,
                        format!("^{}$", regex::escape(&layout)),
                    ),
                    GradleInput::ViewBinding { layout, id: None } => {
                        *recovery = RecoveryFields::unresolved_name(name);
                        recovery.message = Some(format!(
                            "Android View Binding may generate `{name}` from `{layout}`. The XML is not a Kotlin definition."
                        ));
                        recovery.correction_hint =
                            Some("Inspect the source layout with `list_files`.".into());
                        recovery.related_tools = vec!["list_files".into()];
                        recovery.set_next_actions([canonical_next_action(
                            "list-view-binding-layout",
                            NextActionRole::Inspect,
                            0,
                            NextActionTarget::ListFiles(ListFilesParams {
                                repository_id: Some(corpus.repository_id.clone()),
                                path_regex: Some(format!("^{}$", regex::escape(&layout))),
                                ..Default::default()
                            }),
                            "locate the input layout for this generated binding class",
                        )]);
                        return;
                    }
                };
                *recovery = RecoveryFields::unresolved_name(&selection.symbol_query);
                recovery.message = Some(message);
                recovery.set_next_actions([canonical_next_action(
                    id,
                    NextActionRole::VerifyExact,
                    0,
                    NextActionTarget::SearchText(SearchTextParams {
                        repository_id: Some(corpus.repository_id.clone()),
                        query,
                        path_regex: Some(path_regex),
                        word: Some(word),
                        case_sensitive: Some(true),
                        limit: Some(10),
                        ..Default::default()
                    }),
                    reason,
                )]);
                return;
            }
            if language == Some(SymbolLanguage::Kotlin)
                && let Some(query) =
                    self.kotlin_schema_spelling(corpus, &file, cursor, &selection.symbol_query)
            {
                *recovery = RecoveryFields::unresolved_name(&selection.symbol_query);
                let mut actions = std::mem::take(&mut recovery.next_actions);
                actions.push(canonical_next_action(
                    "search-protobuf-schema",
                    NextActionRole::Inspect,
                    1,
                    NextActionTarget::SearchText(SearchTextParams {
                        repository_id: Some(corpus.repository_id.clone()),
                        query,
                        glob: Some("*.proto".to_owned()),
                        word: Some(true),
                        case_sensitive: Some(true),
                        ..Default::default()
                    }),
                    "check the schema spelling of a possible generated Kotlin name",
                ));
                recovery.set_next_actions(actions);
                return;
            }
            let Some(params) =
                self.android_resource_files(corpus, &file, cursor, &selection.symbol_query)
            else {
                return;
            };
            *recovery = RecoveryFields::unresolved_name(&selection.symbol_query);
            recovery.correction_hint = Some(
                "`list_files` finds candidate Android resources by filename, not resolved definitions."
                    .to_owned(),
            );
            recovery.related_tools.insert(0, "list_files".to_owned());
            // Text can still find aliases declared in res/values.
            let mut actions = std::mem::take(&mut recovery.next_actions);
            for action in &mut actions {
                action.order = 1;
            }
            actions.push(canonical_next_action(
                "list-android-resource-files",
                NextActionRole::Inspect,
                0,
                NextActionTarget::ListFiles(params),
                "look for Android resource files with this name, including qualified variants",
            ));
            recovery.set_next_actions(actions);
            return;
        }
        *recovery = RecoveryFields::unresolved_name(&selection.symbol_query);
        recovery.message = Some(
            "Frigg cannot outline this file type and found no precise link for the name here."
                .to_owned(),
        );
        let search = SearchTextParams {
            query: selection.symbol_query.clone(),
            repository_id: Some(corpus.repository_id.clone()),
            word: selection
                .symbol_query
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_')
                .then_some(true),
            ..Default::default()
        };
        // Manifest components are declared in source, not in their XML registration.
        let manifest = Path::new(&file).ends_with("AndroidManifest.xml");
        recovery.set_next_actions([
            canonical_next_action(
                "search-name-in-source",
                NextActionRole::VerifyExact,
                u16::from(manifest),
                NextActionTarget::SearchText(SearchTextParams {
                    path_regex: Some(format!("^{}$", regex::escape(&file))),
                    ..search.clone()
                }),
                "look for a local declaration in the source file",
            ),
            canonical_next_action(
                "search-name-in-repository",
                NextActionRole::VerifyExact,
                u16::from(!manifest),
                NextActionTarget::SearchText(search),
                "check other files for declarations or bindings with the same spelling",
            ),
        ]);
    }

    fn declarations_of(definitions: GoToDefinitionResponse) -> FindDeclarationsResponse {
        let mut metadata = definitions.metadata.map_or_else(|| json!({}), Value::from);
        metadata["declaration_mode"] = json!("definition_anchor_v1");
        if let Some(precise) = metadata.get_mut("precise").and_then(Value::as_object_mut)
            && let Some(count) = precise.remove("definition_count")
        {
            precise.insert("declaration_count".to_owned(), count);
        }
        let (metadata, note) = Self::metadata_note_pair(metadata);
        let count = definitions.matches.len();
        FindDeclarationsResponse {
            completeness: Self::navigation_completeness(
                ResultUnit::Declaration,
                count,
                Some(count),
                definitions.mode,
                false,
                None,
            ),
            matches: definitions.matches,
            result_handle: None,
            mode: definitions.mode,
            target_selection: definitions.target_selection,
            metadata,
            note,
            recovery: RecoveryFields::default(),
        }
    }

    /// Resolve definition anchors. Without `symbol` and `column`, a line with several names sets
    /// `ambiguous_location` and a warning.
    pub(in crate::mcp::server) async fn go_to_definition_impl(
        &self,
        mut params: GoToDefinitionParams,
    ) -> Result<Json<GoToDefinitionResponse>, ErrorData> {
        struct GoToDefinitionExecution {
            result: Result<Json<GoToDefinitionResponse>, ErrorData>,
            provenance_result: Result<(), ErrorData>,
        }

        let has_symbol = params
            .symbol
            .as_ref()
            .is_some_and(|symbol| !symbol.trim().is_empty());
        let has_location = params
            .path
            .as_ref()
            .is_some_and(|path| !path.trim().is_empty())
            && params.line.is_some();
        Self::validate_navigation_target_inputs(
            params.target.as_ref(),
            params.symbol.as_deref(),
            params.path.as_deref(),
            params.line,
            params.column,
        )?;
        params.repository_id = self.navigation_target_repository_hint(
            params.target.as_ref(),
            params.repository_id.as_deref(),
        )?;
        let page_limit = self.navigation_page_limit(params.limit)?;
        if params.target.is_none() && !has_symbol && !has_location {
            let response = GoToDefinitionResponse {
                completeness: Self::navigation_completeness(
                    ResultUnit::Definition,
                    0,
                    Some(0),
                    NavigationMode::UnavailableNoPrecise,
                    false,
                    None,
                ),
                matches: Vec::new(),
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                mode: NavigationMode::UnavailableNoPrecise,
                target_selection: None,
                metadata: None,
                note: None,
                location_warning: None,
                ambiguous_location: None,
                recovery: RecoveryFields::empty_go_to_definition(),
            };
            return Ok(Json(self.present_go_to_definition_response(
                response,
                params.response_mode,
                &[],
            )));
        }

        let (resume_offset, continuation_binding) = self
            .navigation_continuation_context(
                "go_to_definition",
                &params,
                params.repository_id.clone(),
                ResultUnit::Definition,
            )
            .await?;

        let execution_context =
            self.read_only_tool_execution_context("go_to_definition", params.repository_id.clone());
        let execution_context_for_blocking = execution_context.clone();
        let resource_budgets = self.find_references_resource_budgets();
        let params_for_blocking = params.clone();
        let server = self.clone();
        let execution = self
            .run_read_only_tool_blocking(&execution_context, move || {
                let mut scoped_repository_ids: Vec<String> = Vec::new();
                let mut selected_symbol_id: Option<String> = None;
                let mut selected_precise_symbol: Option<String> = None;
                let mut resolution_precision: Option<String> = None;
                let mut resolution_source: Option<String> = None;
                let mut target_selection_candidate_count = 0usize;
                let mut target_selection_same_rank_count = 0usize;
                let mut effective_limit: Option<usize> = None;
                let mut precise_artifacts_ingested = 0usize;
                let mut precise_artifacts_failed = 0usize;
                let mut match_count = 0usize;
                let mut held_corpora = Vec::new();
                let mut recovery_graph = None;
                let result = (|| -> Result<Json<GoToDefinitionResponse>, ErrorData> {
                    let limit = usize::MAX;
                    let include_follow_up_structural =
                        params_for_blocking.include_follow_up_structural == Some(true);
                    effective_limit = Some(page_limit);
                    let scoped_execution_context = server.scoped_read_only_tool_execution_context(
                        execution_context_for_blocking.tool_name,
                        execution_context_for_blocking.repository_hint.clone(),
                        RepositoryResponseCacheFreshnessMode::ManifestOnly,
                    )?;
                    let cache_freshness = scoped_execution_context.cache_freshness.clone();

                    let corpora = server.collect_repository_symbol_corpora(
                        params_for_blocking.repository_id.as_deref(),
                    )?;
                    held_corpora = corpora.clone();
                    scoped_repository_ids = corpora
                        .iter()
                        .map(|corpus| corpus.repository_id.clone())
                        .collect::<Vec<_>>();
                    let (symbol, line, column) = server.symbol_or_place(
                        &corpora,
                        params_for_blocking.symbol.as_deref(),
                        (
                            params_for_blocking.path.as_deref(),
                            params_for_blocking.line,
                            params_for_blocking.column,
                        ),
                        params_for_blocking.repository_id.as_deref(),
                    );

                    let response = if symbol.is_none() {
                        if let Some(cursor) = server.definition_cursor(
                            &corpora,
                            params_for_blocking.target.as_ref(),
                            params_for_blocking.repository_id.as_deref(),
                            (params_for_blocking.path.as_deref(), line, column),
                        )? {
                            let (path, line, column) = (cursor.path.as_str(), cursor.line, cursor.column);
                            let location_hint = cursor.hint;

                            let (precise_graph, answer) = server.answer_at_place(
                                cursor.corpora,
                                (path, line, column),
                                location_hint.as_ref(),
                                include_follow_up_structural,
                                &cache_freshness.basis,
                            )?;
                            if let Some(answer) = answer {
                                // Recovery must use the same field identity as the outside check.
                                recovery_graph = precise_graph.map(|index| index.graph);
                                if let Some(repository_id) = answer.repository_id {
                                    scoped_repository_ids = vec![repository_id];
                                }
                                selected_precise_symbol = answer.precise_symbol;
                                resolution_source = Some(answer.resolution_source.to_owned());
                                resolution_precision = Some(answer.precision);
                                precise_artifacts_ingested = answer.precise_artifacts_ingested;
                                precise_artifacts_failed = answer.precise_artifacts_failed;
                                match_count = answer.response.matches.len();
                                Json(answer.response)
                            } else {
                                let resolved_target = Self::resolve_place_fallback(
                                    cursor.corpora,
                                    (path, line, column),
                                    params_for_blocking.repository_id.as_deref(),
                                    location_hint,
                                    precise_graph,
                                )?;
                                resolution_source =
                                    Some(resolved_target.resolution_source.to_owned());
                                let symbol_query = resolved_target.symbol_query;
                                let target_selection = Some(
                                    Self::navigation_target_selection_summary_for_selection(
                                        &corpora,
                                        &symbol_query,
                                        &resolved_target.selection,
                                        resolved_target.resolution_source,
                                    ),
                                );
                                let target_resolution = match resolved_target.selection {
                                    NavigationTargetSelection::Resolved(target_resolution) => {
                                        target_resolution
                                    }
                                    selection => {
                                        recovery_graph = resolved_target.precise_graph.map(|index| index.graph);
                                        let (mode, metadata) = Self::answer_without_target(
                                            &selection,
                                            target_selection.as_ref(),
                                            resolution_source.as_deref(),
                                            ResultUnit::Definition,
                                        );
                                        let metadata = Self::metadata_with_freshness_basis(
                                            metadata,
                                            &cache_freshness.basis,
                                        );
                                        let (metadata, note) = Self::metadata_note_pair(metadata);
                                        return Ok(Json(GoToDefinitionResponse {
                                            completeness: FriggMcpServer::navigation_completeness(
                                                ResultUnit::Definition,
                                                0,
                                                Some(0),
                                                mode,
                                                false,
                                                None,
                                            ),
                                            matches: Vec::new(),
                                            result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                            mode,
                                            target_selection,
                                            metadata,
                                            note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                }));
                                    }
                                };
                                let (cached_precise_graph, precise_targets) = server.precise_symbols_for_target(
                                    resolved_target.precise_graph,
                                    &target_resolution,
                                    &symbol_query,
                                    (
                                        Some(path),
                                        Some(line),
                                        column,
                                    ),
                                    resolved_target.resolution_source,
                                )?;
                                target_selection_candidate_count =
                                    target_resolution.candidate_count;
                                target_selection_same_rank_count =
                                    target_resolution.selected_rank_candidate_count;
                                let target = target_resolution.candidate;
                                selected_symbol_id = Some(target.id.clone());
                                let target_corpus = target_resolution.corpus;

                                let precise_coverage = cached_precise_graph.coverage_mode;
                                let graph = cached_precise_graph.graph;
                                precise_artifacts_ingested =
                                    cached_precise_graph.ingest_stats.artifacts_ingested;
                                precise_artifacts_failed =
                                    cached_precise_graph.ingest_stats.artifacts_failed;
                                let precise_target = precise_targets.into_iter().next();
                                if let Some(precise_target) = &precise_target {
                                    selected_precise_symbol = Some(precise_target.symbol.clone());
                                }

                                let mut precise_matches = precise_target
                                    .as_ref()
                                    .map(|precise_target| {
                                        graph
                                            .precise_definitions_for_symbol(&target_corpus.repository_id, &precise_target.symbol)
                                            .into_iter()
                                            .map(|occurrence| {
                                                Self::selected_target_navigation_location(
                                                    target_corpus.as_ref(),
                                                    &target,
                                                    SelectedNavigationLocationArgs {
                                                        display_symbol: if precise_target
                                                            .display_name
                                                            .is_empty()
                                                        {
                                                            target.symbol.name.clone()
                                                        } else {
                                                            precise_target.display_name.clone()
                                                        },
                                                        path: Self::canonicalize_navigation_path(
                                                            &target.root,
                                                            &occurrence.path,
                                                        ),
                                                        line: occurrence.range.start_line,
                                                        column: occurrence.range.start_column,
                                                        kind: Self::display_symbol_kind(
                                                            &precise_target.kind,
                                                        ),
                                                        precision: Some(
                                                            Self::precise_match_precision(
                                                                precise_coverage,
                                                            )
                                                            .to_owned(),
                                                        ),
                                                    },
                                                )
                                            })
                                            .collect::<Vec<_>>()
                                    })
                                    .unwrap_or_default();
                                Self::sort_navigation_locations(&mut precise_matches);
                                if precise_matches.len() > limit {
                                    precise_matches.truncate(limit);
                                }
                                if include_follow_up_structural {
                                    Self::populate_navigation_location_follow_up_structural(
                                        &target.root,
                                        &mut precise_matches,
                                    );
                                }

                                if !precise_matches.is_empty() {
                                    let precision =
                                        Self::precise_resolution_precision(precise_coverage);
                                    resolution_precision = Some(precision.to_owned());
                                    match_count = precise_matches.len();
                                    let target_selection = Some(
                                        Self::navigation_target_selection_summary_for_direct(
                                            &symbol_query,
                                            selected_precise_symbol.clone(),
                                            "symbol_precise_direct",
                                        ),
                                    );
                                    let metadata = json!({
                                        "precision": precision,
                                        "heuristic": false,
                                        "target_symbol_id": target.id,
                                        "target_precise_symbol": selected_precise_symbol.clone(),
                                        "resolution_source": resolution_source.clone(),
                                        "target_selection": Self::navigation_target_selection_note(
                                            &symbol_query,
                                            &target,
                                            target_selection_candidate_count,
                                            target_selection_same_rank_count,
                                        ),
                                        "precise": Self::precise_note_with_count(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            "definition_count",
                                            precise_matches.len(),
                                        )
                                    });
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition,
                                            precise_matches.len(),
                                            Some(precise_matches.len()),
                                            FriggMcpServer::navigation_mode_from_precision_label(Some(precision)),
                                            false,
                                            None,
                                        ),
                                        matches: precise_matches,
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode: FriggMcpServer::navigation_mode_from_precision_label(
                                            Some(precision),
                                        ),
                                        target_selection: target_selection.clone(),
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                                } else {
                                    let mut matches = vec![Self::selected_target_navigation_location(
                                        target_corpus.as_ref(),
                                        &target,
                                        SelectedNavigationLocationArgs {
                                            display_symbol: target.symbol.name.clone(),
                                            path: String::new(),
                                            line: target.symbol.line,
                                            column: Self::fallback_definition_column(
                                                &graph,
                                                &target_corpus,
                                                &target.symbol,
                                                resolved_target.resolution_source,
                                            ),
                                            kind: Self::display_symbol_kind(
                                                target.symbol.kind.as_str(),
                                            ),
                                            precision: Some("heuristic".to_owned()),
                                        },
                                    )];
                                    Self::sort_navigation_locations(&mut matches);
                                    if matches.len() > limit {
                                        matches.truncate(limit);
                                    }
                                    if include_follow_up_structural {
                                        Self::populate_navigation_location_follow_up_structural(
                                            &target.root,
                                            &mut matches,
                                        );
                                    }

                                    resolution_precision = Some("heuristic".to_owned());
                                    match_count = matches.len();
                                    let metadata = json!({
                                        "precision": "heuristic",
                                        "heuristic": true,
                                        "fallback_reason": "precise_absent",
                                        "precise_absence_reason": Self::precise_absence_reason(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            0,
                                        ),
                                        "target_symbol_id": target.id,
                                        "resolution_source": resolution_source.clone(),
                                        "target_selection": Self::navigation_target_selection_note(
                                            &symbol_query,
                                            &target,
                                            target_selection_candidate_count,
                                            target_selection_same_rank_count,
                                        ),
                                        "precise": Self::precise_note_with_count(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            "definition_count",
                                            0,
                                        )
                                    });
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition,
                                            matches.len(),
                                            Some(matches.len()),
                                            NavigationMode::HeuristicNoPrecise,
                                            false,
                                            None,
                                        ),
                                        matches,
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode: NavigationMode::HeuristicNoPrecise,
                                        target_selection: target_selection.clone(),
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                                }
                            }
                        } else {
                            let resolved_target = server.resolve_navigation_request(
                                &corpora,
                                params_for_blocking.target.as_ref(),
                                symbol,
                                params_for_blocking.path.as_deref(),
                                params_for_blocking.line,
                                params_for_blocking.column,
                                params_for_blocking.repository_id.as_deref(),
                            )?;
                            resolution_source = Some(resolved_target.resolution_source.to_owned());
                            let symbol_query = resolved_target.symbol_query;
                            let target_selection = Some(
                                Self::navigation_target_selection_summary_for_selection(
                                    &corpora,
                                    &symbol_query,
                                    &resolved_target.selection,
                                    resolved_target.resolution_source,
                                ),
                            );
                            let target_resolution = match resolved_target.selection {
                                NavigationTargetSelection::Resolved(target_resolution) => {
                                    target_resolution
                                }
                                selection => {
                                    recovery_graph = resolved_target.precise_graph.map(|index| index.graph);
                                    let (mode, metadata) = Self::answer_without_target(
                                        &selection,
                                        target_selection.as_ref(),
                                        resolution_source.as_deref(),
                                        ResultUnit::Definition,
                                    );
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    return Ok(Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition,
                                            0,
                                            Some(0),
                                            mode,
                                            false,
                                            None,
                                        ),
                                        matches: Vec::new(),
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode,
                                        target_selection,
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                }));
                                }
                            };
                            let (cached_precise_graph, precise_targets) = server.precise_symbols_for_target(
                                resolved_target.precise_graph,
                                &target_resolution,
                                &symbol_query,
                                (
                                    params_for_blocking.path.as_deref(),
                                    params_for_blocking.line,
                                    params_for_blocking.column,
                                ),
                                resolved_target.resolution_source,
                            )?;
                            target_selection_candidate_count =
                                target_resolution.candidate_count;
                            target_selection_same_rank_count =
                                target_resolution.selected_rank_candidate_count;
                            let target = target_resolution.candidate;
                            selected_symbol_id = Some(target.id.clone());
                            let target_corpus = target_resolution.corpus;

                            let precise_coverage = cached_precise_graph.coverage_mode;
                            let graph = cached_precise_graph.graph;
                            precise_artifacts_ingested =
                                cached_precise_graph.ingest_stats.artifacts_ingested;
                            precise_artifacts_failed =
                                cached_precise_graph.ingest_stats.artifacts_failed;
                            let precise_target = precise_targets.into_iter().next();
                            if let Some(precise_target) = &precise_target {
                                selected_precise_symbol = Some(precise_target.symbol.clone());
                            }

                            let mut precise_matches = precise_target
                                .as_ref()
                                .map(|precise_target| {
                                    graph
                                        .precise_definitions_for_symbol(&target_corpus.repository_id, &precise_target.symbol)
                                        .into_iter()
                                        .map(|occurrence| {
                                            Self::selected_target_navigation_location(
                                                target_corpus.as_ref(),
                                                &target,
                                                SelectedNavigationLocationArgs {
                                                    display_symbol: if precise_target
                                                        .display_name
                                                        .is_empty()
                                                    {
                                                        target.symbol.name.clone()
                                                    } else {
                                                        precise_target.display_name.clone()
                                                    },
                                                    path: Self::canonicalize_navigation_path(
                                                        &target.root,
                                                        &occurrence.path,
                                                    ),
                                                    line: occurrence.range.start_line,
                                                    column: occurrence.range.start_column,
                                                    kind: Self::display_symbol_kind(
                                                        &precise_target.kind,
                                                    ),
                                                    precision: Some(
                                                        Self::precise_match_precision(
                                                            precise_coverage,
                                                        )
                                                        .to_owned(),
                                                    ),
                                                },
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            Self::sort_navigation_locations(&mut precise_matches);
                            if precise_matches.len() > limit {
                                precise_matches.truncate(limit);
                            }
                            if include_follow_up_structural {
                                Self::populate_navigation_location_follow_up_structural(
                                    &target.root,
                                    &mut precise_matches,
                                );
                            }

                            if !precise_matches.is_empty() {
                                let precision =
                                    Self::precise_resolution_precision(precise_coverage);
                                resolution_precision = Some(precision.to_owned());
                                match_count = precise_matches.len();
                                let metadata = json!({
                                    "precision": precision,
                                    "heuristic": false,
                                    "target_symbol_id": target.id,
                                    "target_precise_symbol": selected_precise_symbol.clone(),
                                    "resolution_source": resolution_source.clone(),
                                    "target_selection": Self::navigation_target_selection_note(
                                        &symbol_query,
                                        &target,
                                        target_selection_candidate_count,
                                        target_selection_same_rank_count,
                                    ),
                                    "precise": Self::precise_note_with_count(
                                        precise_coverage,
                                        &cached_precise_graph.ingest_stats,
                                        "definition_count",
                                        precise_matches.len(),
                                    )
                                });
                                let metadata = Self::metadata_with_freshness_basis(
                                    metadata,
                                    &cache_freshness.basis,
                                );
                                let (metadata, note) = Self::metadata_note_pair(metadata);
                                Json(GoToDefinitionResponse {
                                    completeness: FriggMcpServer::navigation_completeness(
                                        ResultUnit::Definition,
                                        precise_matches.len(),
                                        Some(precise_matches.len()),
                                        FriggMcpServer::navigation_mode_from_precision_label(Some(precision)),
                                        false,
                                        None,
                                    ),
                                    matches: precise_matches,
                                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                    mode: FriggMcpServer::navigation_mode_from_precision_label(
                                        Some(precision),
                                    ),
                                    target_selection: target_selection.clone(),
                                    metadata,
                                    note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                            } else {
                                let mut matches = vec![Self::selected_target_navigation_location(
                                    target_corpus.as_ref(),
                                    &target,
                                    SelectedNavigationLocationArgs {
                                        display_symbol: target.symbol.name.clone(),
                                        path: String::new(),
                                        line: target.symbol.line,
                                        column: target.symbol.span.start_column,
                                        kind: Self::display_symbol_kind(
                                            target.symbol.kind.as_str(),
                                        ),
                                        precision: Some("heuristic".to_owned()),
                                    },
                                )];
                                Self::sort_navigation_locations(&mut matches);
                                if matches.len() > limit {
                                    matches.truncate(limit);
                                }
                                if include_follow_up_structural {
                                    Self::populate_navigation_location_follow_up_structural(
                                        &target.root,
                                        &mut matches,
                                    );
                                }

                                resolution_precision = Some("heuristic".to_owned());
                                match_count = matches.len();
                                let metadata = json!({
                                    "precision": "heuristic",
                                    "heuristic": true,
                                    "fallback_reason": "precise_absent",
                                    "precise_absence_reason": Self::precise_absence_reason(
                                        precise_coverage,
                                        &cached_precise_graph.ingest_stats,
                                        0,
                                    ),
                                    "target_symbol_id": target.id,
                                    "resolution_source": resolution_source.clone(),
                                    "target_selection": Self::navigation_target_selection_note(
                                        &symbol_query,
                                        &target,
                                        target_selection_candidate_count,
                                        target_selection_same_rank_count,
                                    ),
                                    "precise": Self::precise_note_with_count(
                                        precise_coverage,
                                        &cached_precise_graph.ingest_stats,
                                        "definition_count",
                                        0,
                                    )
                                });
                                let metadata = Self::metadata_with_freshness_basis(
                                    metadata,
                                    &cache_freshness.basis,
                                );
                                let (metadata, note) = Self::metadata_note_pair(metadata);
                                Json(GoToDefinitionResponse {
                                    completeness: FriggMcpServer::navigation_completeness(
                                        ResultUnit::Definition,
                                        matches.len(),
                                        Some(matches.len()),
                                        NavigationMode::HeuristicNoPrecise,
                                        false,
                                        None,
                                    ),
                                    matches,
                                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                    mode: NavigationMode::HeuristicNoPrecise,
                                    target_selection: target_selection.clone(),
                                    metadata,
                                    note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                            }
                        }
                    } else {
                        match server.resolve_navigation_request(
                            &corpora,
                            params_for_blocking.target.as_ref(),
                            symbol,
                            params_for_blocking.path.as_deref(),
                            params_for_blocking.line,
                            params_for_blocking.column,
                            params_for_blocking.repository_id.as_deref(),
                        ) {
                            Ok(resolved_target) => {
                                resolution_source =
                                    Some(resolved_target.resolution_source.to_owned());
                                let symbol_query = resolved_target.symbol_query;
                                let target_selection = Some(
                                    Self::navigation_target_selection_summary_for_selection(
                                        &corpora,
                                        &symbol_query,
                                        &resolved_target.selection,
                                        resolved_target.resolution_source,
                                    ),
                                );
                                let target_resolution = match resolved_target.selection {
                                    NavigationTargetSelection::Resolved(target_resolution) => {
                                        target_resolution
                                    }
                                    selection => {
                                        let (mode, metadata) = Self::answer_without_target(
                                            &selection,
                                            target_selection.as_ref(),
                                            resolution_source.as_deref(),
                                            ResultUnit::Definition,
                                        );
                                        let metadata = Self::metadata_with_freshness_basis(
                                            metadata,
                                            &cache_freshness.basis,
                                        );
                                        let (metadata, note) = Self::metadata_note_pair(metadata);
                                        return Ok(Json(GoToDefinitionResponse {
                                            completeness: FriggMcpServer::navigation_completeness(
                                                ResultUnit::Definition, 0, Some(0),
                                                mode, false, None,
                                            ),
                                            matches: Vec::new(),
                                            result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                            mode,
                                            target_selection,
                                            metadata,
                                            note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                }));
                                    }
                                };
                                let (cached_precise_graph, precise_targets) = server.precise_symbols_for_target(
                                    resolved_target.precise_graph,
                                    &target_resolution,
                                    &symbol_query,
                                    (
                                        params_for_blocking.path.as_deref(),
                                        params_for_blocking.line,
                                        params_for_blocking.column,
                                    ),
                                    resolved_target.resolution_source,
                                )?;
                                target_selection_candidate_count =
                                    target_resolution.candidate_count;
                                target_selection_same_rank_count =
                                    target_resolution.selected_rank_candidate_count;
                                let target = target_resolution.candidate;
                                selected_symbol_id = Some(target.id.clone());
                                let target_corpus = target_resolution.corpus;

                                let precise_coverage = cached_precise_graph.coverage_mode;
                                let graph = cached_precise_graph.graph;
                                precise_artifacts_ingested =
                                    cached_precise_graph.ingest_stats.artifacts_ingested;
                                precise_artifacts_failed =
                                    cached_precise_graph.ingest_stats.artifacts_failed;
                                let precise_target = precise_targets.into_iter().next();
                                if let Some(precise_target) = &precise_target {
                                    selected_precise_symbol = Some(precise_target.symbol.clone());
                                }

                                let mut precise_matches = precise_target
                                    .as_ref()
                                    .map(|precise_target| {
                                        graph
                                        .precise_definitions_for_symbol(&target_corpus.repository_id, &precise_target.symbol)
                                        .into_iter()
                                        .map(|occurrence| {
                                            Self::selected_target_navigation_location(
                                                target_corpus.as_ref(),
                                                &target,
                                                SelectedNavigationLocationArgs {
                                                    display_symbol: if precise_target
                                                        .display_name
                                                        .is_empty()
                                                    {
                                                        target.symbol.name.clone()
                                                    } else {
                                                        precise_target.display_name.clone()
                                                    },
                                                    path: Self::canonicalize_navigation_path(
                                                        &target.root,
                                                        &occurrence.path,
                                                    ),
                                                    line: occurrence.range.start_line,
                                                    column: occurrence.range.start_column,
                                                    kind: Self::display_symbol_kind(
                                                        &precise_target.kind,
                                                    ),
                                                    precision: Some(
                                                        Self::precise_match_precision(
                                                            precise_coverage,
                                                        )
                                                        .to_owned(),
                                                    ),
                                                },
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                    })
                                    .unwrap_or_default();
                                Self::sort_navigation_locations(&mut precise_matches);
                                if precise_matches.len() > limit {
                                    precise_matches.truncate(limit);
                                }
                                if include_follow_up_structural {
                                    Self::populate_navigation_location_follow_up_structural(
                                        &target.root,
                                        &mut precise_matches,
                                    );
                                }

                                if !precise_matches.is_empty() {
                                    let precision = Self::precise_resolution_precision(precise_coverage);
                                    resolution_precision = Some(precision.to_owned());
                                    match_count = precise_matches.len();
                                    let metadata = json!({
                                        "precision": precision,
                                        "heuristic": false,
                                        "target_symbol_id": target.id,
                                        "target_precise_symbol": selected_precise_symbol.clone(),
                                        "resolution_source": resolution_source.clone(),
                                        "target_selection": Self::navigation_target_selection_note(
                                            &symbol_query,
                                            &target,
                                            target_selection_candidate_count,
                                            target_selection_same_rank_count,
                                        ),
                                        "precise": Self::precise_note_with_count(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            "definition_count",
                                            precise_matches.len(),
                                        )
                                    });
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition, precise_matches.len(), Some(precise_matches.len()),
                                            FriggMcpServer::navigation_mode_from_precision_label(Some(precision)), false, None,
                                        ),
                                        matches: precise_matches,
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode: FriggMcpServer::navigation_mode_from_precision_label(Some(
                                            precision,
                                        )),
                                        target_selection: target_selection.clone(),
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                                } else {
                                    let mut matches = vec![Self::selected_target_navigation_location(
                                        target_corpus.as_ref(),
                                        &target,
                                        SelectedNavigationLocationArgs {
                                            display_symbol: target.symbol.name.clone(),
                                            path: String::new(),
                                            line: target.symbol.line,
                                            column: target.symbol.span.start_column,
                                            kind: Self::display_symbol_kind(
                                                target.symbol.kind.as_str(),
                                            ),
                                            precision: Some("heuristic".to_owned()),
                                        },
                                    )];
                                    Self::sort_navigation_locations(&mut matches);
                                    if matches.len() > limit {
                                        matches.truncate(limit);
                                    }
                                    if include_follow_up_structural {
                                        Self::populate_navigation_location_follow_up_structural(
                                            &target.root,
                                            &mut matches,
                                        );
                                    }

                                    resolution_precision = Some("heuristic".to_owned());
                                    match_count = matches.len();
                                    let metadata = json!({
                                        "precision": "heuristic",
                                        "heuristic": true,
                                        "fallback_reason": "precise_absent",
                                        "precise_absence_reason": Self::precise_absence_reason(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            0,
                                        ),
                                        "target_symbol_id": target.id,
                                        "resolution_source": resolution_source.clone(),
                                        "target_selection": Self::navigation_target_selection_note(
                                            &symbol_query,
                                            &target,
                                            target_selection_candidate_count,
                                            target_selection_same_rank_count,
                                        ),
                                        "precise": Self::precise_note_with_count(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            "definition_count",
                                            0,
                                        )
                                    });
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition, matches.len(), Some(matches.len()),
                                            NavigationMode::HeuristicNoPrecise, false, None,
                                        ),
                                        matches,
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode: NavigationMode::HeuristicNoPrecise,
                                        target_selection: target_selection.clone(),
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                                }
                            }
                            Err(error) if error_code_tag(&error) == Some("resource_not_found") => {
                                let symbol_query = symbol
                                    .unwrap_or_default()
                                    .trim()
                                    .to_owned();
                                if let Some(direct_precise_target) = server
                                    .select_direct_precise_navigation_target(
                                        &corpora,
                                        &symbol_query,
                                        Self::file_beside_symbol(
                                            &corpora,
                                            params_for_blocking.path.as_deref(),
                                            params_for_blocking.repository_id.as_deref(),
                                        )
                                        .as_deref(),
                                        resource_budgets,
                                    )?
                                {
                                    resolution_source = Some("symbol_precise_direct".to_owned());
                                    selected_precise_symbol =
                                        Some(direct_precise_target.precise_target.symbol.clone());
                                    precise_artifacts_ingested =
                                        direct_precise_target.ingest_stats.artifacts_ingested;
                                    precise_artifacts_failed =
                                        direct_precise_target.ingest_stats.artifacts_failed;
                                    let mut precise_matches =
                                        Self::direct_precise_definition_matches_for_target(
                                            &direct_precise_target,
                                            &symbol_query,
                                        );
                                    if precise_matches.len() > limit {
                                        precise_matches.truncate(limit);
                                    }
                                    if include_follow_up_structural {
                                        Self::populate_navigation_location_follow_up_structural(
                                            &direct_precise_target.root,
                                            &mut precise_matches,
                                        );
                                    }
                                    let precision = Self::precise_resolution_precision(
                                        direct_precise_target.coverage_mode,
                                    );
                                    resolution_precision = Some(precision.to_owned());
                                    match_count = precise_matches.len();
                                    let target_selection = Some(
                                        Self::navigation_target_selection_summary_for_direct(
                                            &symbol_query,
                                            selected_precise_symbol.clone(),
                                            "symbol_precise_direct",
                                        ),
                                    );
                                    let metadata = json!({
                                        "precision": precision,
                                        "heuristic": false,
                                        "target_precise_symbol": selected_precise_symbol.clone(),
                                        "resolution_source": resolution_source.clone(),
                                        "precise": Self::precise_note_with_count(
                                            direct_precise_target.coverage_mode,
                                            &direct_precise_target.ingest_stats,
                                            "definition_count",
                                            precise_matches.len(),
                                        )
                                    });
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition, precise_matches.len(), Some(precise_matches.len()),
                                            FriggMcpServer::navigation_mode_from_precision_label(Some(precision)), false, None,
                                        ),
                                        matches: precise_matches,
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode: FriggMcpServer::navigation_mode_from_precision_label(
                                            Some(precision),
                                        ),
                                        target_selection,
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                                } else {
                                    return Err(error);
                                }
                            }
                            Err(error) => return Err(error),
                        }
                    };

                    Ok(response)
                })();
                let precision_mode = FriggMcpServer::provenance_precision_mode_from_label(
                    resolution_precision.as_deref(),
                );
                let fallback_reason = if precision_mode == WorkloadPrecisionMode::Heuristic {
                    Some(WorkloadFallbackReason::PreciseAbsent)
                } else {
                    None
                };
                let metadata = FriggMcpServer::provenance_normalized_workload_metadata(
                    "go_to_definition",
                    &scoped_repository_ids,
                    precision_mode,
                    fallback_reason,
                    None,
                    None,
                );
                let provenance_result = server.record_provenance_with_outcome_and_metadata(
                    execution_context_for_blocking.tool_name,
                    execution_context_for_blocking.repository_hint.as_deref(),
                    json!({
                        "symbol": params_for_blocking
                            .symbol
                            .as_ref()
                            .map(|symbol| Self::bounded_text(symbol)),
                        "repository_id": execution_context_for_blocking.repository_hint,
                        "path": params_for_blocking
                            .path
                            .as_ref()
                            .map(|path| Self::bounded_text(path)),
                        "line": params_for_blocking.line,
                        "column": params_for_blocking.column,
                        "limit": params_for_blocking.limit,
                        "effective_limit": effective_limit,
                    }),
                    json!({
                        "scoped_repository_ids": scoped_repository_ids,
                        "total_matches": match_count,
                        "selected_symbol_id": selected_symbol_id,
                        "selected_precise_symbol": selected_precise_symbol,
                        "resolution_precision": resolution_precision,
                        "resolution_source": resolution_source,
                        "precise_artifacts_ingested": precise_artifacts_ingested,
                        "precise_artifacts_failed": precise_artifacts_failed,
                        "match_count": match_count,
                    }),
                    Self::provenance_outcome(&result),
                    Some(metadata),
                );

                let result = result.map(|Json(mut response)| {
                    server.recover_unresolved_source(
                        (&held_corpora, recovery_graph.as_deref()),
                        params_for_blocking.target.as_ref(),
                        params_for_blocking.path.as_deref(),
                        params_for_blocking.line.zip(params_for_blocking.column),
                        response.target_selection.as_ref(),
                        &mut response.recovery,
                    );
                    let place = params_for_blocking.path.as_deref().zip(params_for_blocking.line);
                    let is_whole_line = !has_symbol && params_for_blocking.column.is_none();
                    let names = place.filter(|_| is_whole_line).map_or(0, |(path, line)| {
                        let repository_id = params_for_blocking.repository_id.as_deref();
                        server.count_names_in_line(&held_corpora, path, line, repository_id)
                    });
                    if names > 1 {
                        response.location_warning = Some(format!(
                            "This line has {names} names, and path+line does not say which one is meant. Pass column, or symbol=<name>."
                        ));
                        response.ambiguous_location = Some(true);
                        if !response.matches.is_empty() {
                            if response.recovery.correction_hint.is_none() {
                                response.recovery.correction_hint = Some(
                                    "Path+line without symbol is ambiguous. Retry go_to_definition with symbol=<name> from search_symbol (pass column when the hit includes one)."
                                        .to_owned(),
                                );
                            }
                            if response.recovery.related_tools.is_empty() {
                                response.recovery.related_tools =
                                    vec!["search_symbol".to_owned(), "go_to_definition".to_owned()];
                            }
                            // An ambiguous line identifies a file, not a symbol. Offer document
                            // symbols rather than guessing a target for the retry.
                            if let Some(path) = params_for_blocking
                                .path
                                .as_ref()
                                .filter(|path| !path.trim().is_empty())
                            {
                                response.recovery.set_next_actions([canonical_next_action(
                                    "definition-document-symbols",
                                    NextActionRole::ResolveTarget,
                                    0,
                                    NextActionTarget::DocumentSymbols(DocumentSymbolsParams {
                                        target: None,
                                        path: path.clone(),
                                        repository_id: params_for_blocking.repository_id.clone(),
                                        include_follow_up_structural: None,
                                        top_level_only: None,
                                        limit: None,
                                        resume_from: None,
                                        continuation: None,
                                        response_mode: params_for_blocking.response_mode,
                                    }),
                                    "inspect document symbols to choose a concrete symbol before retrying definition lookup",
                                )]);
                            }
                        }
                    }
                    server.paginate_navigation_rows(
                        &mut response.matches,
                        &mut response.completeness,
                        response.mode,
                        page_limit,
                        resume_offset,
                        continuation_binding,
                    );
                    Json(server.present_go_to_definition_response(
                        response,
                        params_for_blocking.response_mode,
                        &held_corpora,
                    ))
                });
                GoToDefinitionExecution {
                    result,
                    provenance_result,
                }
            })
            .await?;

        self.finalize_read_only_tool(
            &execution_context,
            execution.result,
            execution.provenance_result,
        )
    }

    /// Return definition sites as declaration anchors (`definition_anchor_v1`),
    /// not every reference to the symbol. Label outline fallbacks as heuristic.
    pub(in crate::mcp::server) async fn find_declarations_impl(
        &self,
        mut params: FindDeclarationsParams,
    ) -> Result<Json<FindDeclarationsResponse>, ErrorData> {
        Self::validate_navigation_target_inputs(
            params.target.as_ref(),
            params.symbol.as_deref(),
            params.path.as_deref(),
            params.line,
            params.column,
        )?;
        params.repository_id = self.navigation_target_repository_hint(
            params.target.as_ref(),
            params.repository_id.as_deref(),
        )?;
        struct FindDeclarationsExecution {
            result: Result<Json<FindDeclarationsResponse>, ErrorData>,
            provenance_result: Result<(), ErrorData>,
        }

        let page_limit = self.navigation_page_limit(params.limit)?;
        let (resume_offset, continuation_binding) = self
            .navigation_continuation_context(
                "find_declarations",
                &params,
                params.repository_id.clone(),
                ResultUnit::Declaration,
            )
            .await?;

        let execution_context = self
            .read_only_tool_execution_context("find_declarations", params.repository_id.clone());
        let execution_context_for_blocking = execution_context.clone();
        let params_for_blocking = params.clone();
        let server = self.clone();
        let execution = self
            .run_read_only_tool_blocking(&execution_context, move || {
                let mut scoped_repository_ids: Vec<String> = Vec::new();
                let mut selected_symbol_id: Option<String> = None;
                let mut selected_precise_symbol: Option<String> = None;
                let mut resolution_precision: Option<String> = None;
                let mut resolution_source: Option<String> = None;
                let mut target_selection_candidate_count = 0usize;
                let mut target_selection_same_rank_count = 0usize;
                let mut effective_limit: Option<usize> = None;
                let mut precise_artifacts_ingested = 0usize;
                let mut precise_artifacts_failed = 0usize;
                let mut match_count = 0usize;

                let mut held_corpora = Vec::new();
                let mut recovery_graph = None;
                let result = (|| -> Result<Json<FindDeclarationsResponse>, ErrorData> {
                    let limit = usize::MAX;
                    let include_follow_up_structural =
                        params_for_blocking.include_follow_up_structural == Some(true);
                    effective_limit = Some(page_limit);
                    let scoped_execution_context = server.scoped_read_only_tool_execution_context(
                        execution_context_for_blocking.tool_name,
                        execution_context_for_blocking.repository_hint.clone(),
                        RepositoryResponseCacheFreshnessMode::ManifestOnly,
                    )?;
                    let cache_freshness = scoped_execution_context.cache_freshness.clone();

                    let corpora = server.collect_repository_symbol_corpora(
                        params_for_blocking.repository_id.as_deref(),
                    )?;
                    held_corpora = corpora.clone();
                    scoped_repository_ids = corpora
                        .iter()
                        .map(|corpus| corpus.repository_id.clone())
                        .collect::<Vec<_>>();

                    let (symbol, line, column) = server.symbol_or_place(
                        &corpora,
                        params_for_blocking.symbol.as_deref(),
                        (
                            params_for_blocking.path.as_deref(),
                            params_for_blocking.line,
                            params_for_blocking.column,
                        ),
                        params_for_blocking.repository_id.as_deref(),
                    );
                    let mut cursor = if symbol.is_none() {
                        server.definition_cursor(
                            &corpora,
                            params_for_blocking.target.as_ref(),
                            params_for_blocking.repository_id.as_deref(),
                            (params_for_blocking.path.as_deref(), line, column),
                        )?
                    } else {
                        None
                    };
                    let resolved_target = if let Some(cursor) = &mut cursor {
                        let (path, line, column) =
                            (cursor.path.as_str(), cursor.line, cursor.column);
                        let location_hint = cursor.hint.take();
                        let (precise_graph, answer) = server.answer_at_place(
                            cursor.corpora,
                            (path, line, column),
                            location_hint.as_ref(),
                            include_follow_up_structural,
                            &cache_freshness.basis,
                        )?;
                        if let Some(answer) = answer {
                            recovery_graph = precise_graph.map(|index| index.graph);
                            if let Some(repository_id) = answer.repository_id {
                                scoped_repository_ids = vec![repository_id];
                            }
                            selected_precise_symbol = answer.precise_symbol;
                            resolution_source = Some(answer.resolution_source.to_owned());
                            resolution_precision = Some(answer.precision);
                            precise_artifacts_ingested = answer.precise_artifacts_ingested;
                            precise_artifacts_failed = answer.precise_artifacts_failed;
                            match_count = answer.response.matches.len();
                            return Ok(Json(Self::declarations_of(answer.response)));
                        }
                        Self::resolve_place_fallback(
                            cursor.corpora,
                            (path, line, column),
                            params_for_blocking.repository_id.as_deref(),
                            location_hint,
                            precise_graph,
                        )?
                    } else {
                        server.resolve_navigation_request(
                            &corpora,
                            params_for_blocking.target.as_ref(),
                            symbol,
                            params_for_blocking.path.as_deref(),
                            params_for_blocking.line,
                            params_for_blocking.column,
                            params_for_blocking.repository_id.as_deref(),
                        )?
                    };
                    resolution_source = Some(resolved_target.resolution_source.to_owned());
                    let symbol_query = resolved_target.symbol_query;
                    let target_selection =
                        Some(Self::navigation_target_selection_summary_for_selection(
                            &corpora,
                            &symbol_query,
                            &resolved_target.selection,
                            resolved_target.resolution_source,
                        ));
                    let target_resolution = match resolved_target.selection {
                        NavigationTargetSelection::Resolved(target_resolution) => target_resolution,
                        selection => {
                            recovery_graph = resolved_target.precise_graph.map(|index| index.graph);
                            let (mode, mut metadata) = Self::answer_without_target(
                                &selection,
                                target_selection.as_ref(),
                                resolution_source.as_deref(),
                                ResultUnit::Declaration,
                            );
                            metadata["declaration_mode"] = json!("definition_anchor_v1");
                            let metadata = Self::metadata_with_freshness_basis(
                                metadata,
                                &cache_freshness.basis,
                            );
                            let (metadata, note) = Self::metadata_note_pair(metadata);
                            let response = FindDeclarationsResponse {
                                completeness: FriggMcpServer::navigation_completeness(
                                    ResultUnit::Declaration,
                                    0,
                                    Some(0),
                                    mode,
                                    false,
                                    None,
                                ),
                                matches: Vec::new(),
                                result_handle: None,
                                mode,
                                target_selection,
                                metadata,
                                note,

                                recovery: RecoveryFields::default(),
                            };
                            return Ok(Json(response));
                        }
                    };
                    let (cached_precise_graph, precise_targets) = server
                        .precise_symbols_for_target(
                            resolved_target.precise_graph,
                            &target_resolution,
                            &symbol_query,
                            cursor.as_ref().map_or(
                                (
                                    params_for_blocking.path.as_deref(),
                                    params_for_blocking.line,
                                    params_for_blocking.column,
                                ),
                                |cursor| {
                                    (Some(cursor.path.as_str()), Some(cursor.line), cursor.column)
                                },
                            ),
                            resolved_target.resolution_source,
                        )?;
                    target_selection_candidate_count = target_resolution.candidate_count;
                    target_selection_same_rank_count =
                        target_resolution.selected_rank_candidate_count;
                    let target = target_resolution.candidate;
                    selected_symbol_id = Some(target.id.clone());
                    let target_corpus = target_resolution.corpus;

                    let precise_coverage = cached_precise_graph.coverage_mode;
                    let graph = cached_precise_graph.graph;
                    precise_artifacts_ingested =
                        cached_precise_graph.ingest_stats.artifacts_ingested;
                    precise_artifacts_failed = cached_precise_graph.ingest_stats.artifacts_failed;
                    let precise_target = precise_targets.into_iter().next();
                    if let Some(precise_target) = &precise_target {
                        selected_precise_symbol = Some(precise_target.symbol.clone());
                    }

                    let mut precise_matches = precise_target
                        .as_ref()
                        .map(|precise_target| {
                            graph
                                .precise_occurrences_for_symbol(
                                    &target_corpus.repository_id,
                                    &precise_target.symbol,
                                )
                                .into_iter()
                                .filter(|occurrence| occurrence.is_definition())
                                .map(|occurrence| {
                                    Self::selected_target_navigation_location(
                                        target_corpus.as_ref(),
                                        &target,
                                        SelectedNavigationLocationArgs {
                                            display_symbol: if precise_target
                                                .display_name
                                                .is_empty()
                                            {
                                                target.symbol.name.clone()
                                            } else {
                                                precise_target.display_name.clone()
                                            },
                                            path: Self::canonicalize_navigation_path(
                                                &target.root,
                                                &occurrence.path,
                                            ),
                                            line: occurrence.range.start_line,
                                            column: occurrence.range.start_column,
                                            kind: Self::display_symbol_kind(&precise_target.kind),
                                            precision: Some(
                                                Self::precise_match_precision(precise_coverage)
                                                    .to_owned(),
                                            ),
                                        },
                                    )
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    Self::sort_navigation_locations(&mut precise_matches);
                    if precise_matches.len() > limit {
                        precise_matches.truncate(limit);
                    }
                    if include_follow_up_structural {
                        Self::populate_navigation_location_follow_up_structural(
                            &target.root,
                            &mut precise_matches,
                        );
                    }

                    if !precise_matches.is_empty() {
                        let precision = Self::precise_resolution_precision(precise_coverage);
                        resolution_precision = Some(precision.to_owned());
                        match_count = precise_matches.len();
                        let metadata = json!({
                            "precision": precision,
                            "heuristic": false,
                            "declaration_mode": "definition_anchor_v1",
                            "target_symbol_id": target.id,
                            "target_precise_symbol": selected_precise_symbol.clone(),
                            "resolution_source": resolution_source.clone(),
                            "target_selection": Self::navigation_target_selection_note(
                                &symbol_query,
                                &target,
                                target_selection_candidate_count,
                                target_selection_same_rank_count,
                            ),
                            "precise": Self::precise_note_with_count(
                                precise_coverage,
                                &cached_precise_graph.ingest_stats,
                                "declaration_count",
                                precise_matches.len(),
                            )
                        });
                        let metadata =
                            Self::metadata_with_freshness_basis(metadata, &cache_freshness.basis);
                        let (metadata, note) = Self::metadata_note_pair(metadata);
                        let response = FindDeclarationsResponse {
                            completeness: FriggMcpServer::navigation_completeness(
                                ResultUnit::Declaration,
                                precise_matches.len(),
                                Some(precise_matches.len()),
                                FriggMcpServer::navigation_mode_from_precision_label(Some(
                                    precision,
                                )),
                                false,
                                None,
                            ),
                            matches: precise_matches,
                            result_handle: None,
                            mode: FriggMcpServer::navigation_mode_from_precision_label(Some(
                                precision,
                            )),
                            target_selection: target_selection.clone(),
                            metadata,
                            note,

                            recovery: RecoveryFields::default(),
                        };
                        return Ok(Json(response));
                    }

                    let mut matches = vec![Self::selected_target_navigation_location(
                        target_corpus.as_ref(),
                        &target,
                        SelectedNavigationLocationArgs {
                            display_symbol: target.symbol.name.clone(),
                            path: String::new(),
                            line: target.symbol.line,
                            column: Self::fallback_definition_column(
                                &graph,
                                &target_corpus,
                                &target.symbol,
                                resolved_target.resolution_source,
                            ),
                            kind: Self::display_symbol_kind(target.symbol.kind.as_str()),
                            precision: Some("heuristic".to_owned()),
                        },
                    )];
                    Self::sort_navigation_locations(&mut matches);
                    if matches.len() > limit {
                        matches.truncate(limit);
                    }
                    if include_follow_up_structural {
                        Self::populate_navigation_location_follow_up_structural(
                            &target.root,
                            &mut matches,
                        );
                    }

                    resolution_precision = Some("heuristic".to_owned());
                    match_count = matches.len();
                    let metadata = json!({
                        "precision": "heuristic",
                        "heuristic": true,
                        "fallback_reason": "precise_absent",
                        "precise_absence_reason": Self::precise_absence_reason(
                            precise_coverage,
                            &cached_precise_graph.ingest_stats,
                            0,
                        ),
                        "declaration_mode": "definition_anchor_v1",
                        "target_symbol_id": target.id,
                        "resolution_source": resolution_source.clone(),
                        "target_selection": Self::navigation_target_selection_note(
                            &symbol_query,
                            &target,
                            target_selection_candidate_count,
                            target_selection_same_rank_count,
                        ),
                        "precise": Self::precise_note_with_count(
                            precise_coverage,
                            &cached_precise_graph.ingest_stats,
                            "declaration_count",
                            0,
                        )
                    });
                    let metadata =
                        Self::metadata_with_freshness_basis(metadata, &cache_freshness.basis);
                    let (metadata, note) = Self::metadata_note_pair(metadata);
                    let response = FindDeclarationsResponse {
                        completeness: FriggMcpServer::navigation_completeness(
                            ResultUnit::Declaration,
                            matches.len(),
                            Some(matches.len()),
                            NavigationMode::HeuristicNoPrecise,
                            false,
                            None,
                        ),
                        matches,
                        result_handle: None,
                        mode: NavigationMode::HeuristicNoPrecise,
                        target_selection: target_selection.clone(),
                        metadata,
                        note,

                        recovery: RecoveryFields::default(),
                    };
                    Ok(Json(response))
                })();

                let precision_mode = FriggMcpServer::provenance_precision_mode_from_label(
                    resolution_precision.as_deref(),
                );
                let fallback_reason = if precision_mode == WorkloadPrecisionMode::Heuristic {
                    Some(WorkloadFallbackReason::PreciseAbsent)
                } else {
                    None
                };
                let finalization = server.tool_execution_finalization(
                    json!({
                        "scoped_repository_ids": scoped_repository_ids,
                        "selected_symbol_id": selected_symbol_id,
                        "selected_precise_symbol": selected_precise_symbol,
                        "resolution_precision": resolution_precision,
                        "resolution_source": resolution_source,
                        "precise_artifacts_ingested": precise_artifacts_ingested,
                        "precise_artifacts_failed": precise_artifacts_failed,
                        "match_count": match_count,
                    }),
                    Some(FriggMcpServer::provenance_normalized_workload_metadata(
                        execution_context_for_blocking.tool_name,
                        &scoped_repository_ids,
                        precision_mode,
                        fallback_reason,
                        None,
                        None,
                    )),
                );
                let provenance_result = server.record_provenance_with_outcome_and_metadata(
                    execution_context_for_blocking.tool_name,
                    execution_context_for_blocking.repository_hint.as_deref(),
                    json!({
                        "symbol": params_for_blocking
                            .symbol
                            .as_ref()
                            .map(|symbol| Self::bounded_text(symbol)),
                        "repository_id": execution_context_for_blocking.repository_hint,
                        "path": params_for_blocking
                            .path
                            .as_ref()
                            .map(|path| Self::bounded_text(path)),
                        "line": params_for_blocking.line,
                        "column": params_for_blocking.column,
                        "limit": params_for_blocking.limit,
                        "effective_limit": effective_limit,
                    }),
                    finalization.source_refs,
                    Self::provenance_outcome(&result),
                    finalization.normalized_workload,
                );

                let result = result.map(|Json(mut response)| {
                    server.recover_unresolved_source(
                        (&held_corpora, recovery_graph.as_deref()),
                        params_for_blocking.target.as_ref(),
                        params_for_blocking.path.as_deref(),
                        params_for_blocking.line.zip(params_for_blocking.column),
                        response.target_selection.as_ref(),
                        &mut response.recovery,
                    );
                    server.paginate_navigation_rows(
                        &mut response.matches,
                        &mut response.completeness,
                        response.mode,
                        page_limit,
                        resume_offset,
                        continuation_binding,
                    );
                    Json(server.present_find_declarations_response(
                        response,
                        params_for_blocking.response_mode,
                        &held_corpora,
                    ))
                });
                FindDeclarationsExecution {
                    result,
                    provenance_result,
                }
            })
            .await?;

        self.finalize_read_only_tool(
            &execution_context,
            execution.result,
            execution.provenance_result,
        )
    }
}

#[cfg(test)]
#[tokio::test]
async fn blade_translation_keys_resolve_all_locales_from_cursors_and_text_hits() {
    let root = tempfile::tempdir().expect("temporary workspace");
    std::fs::create_dir(root.path().join(".git")).expect("fixture git marker");
    let view = "resources/views/achievement.blade.php";
    let key = "common.unlocked-achievement";
    let english = "lang/en/common.php";
    let french = "resources/lang/fr/common.php";
    let blade = "{{ __('common.unlocked-achievement', ['name' => $name]) }}\n\
                 {{ __('common.missing') }}\n\
                 {{ __('common.unlocked-achievement' . $suffix) }}\n\
                 {{ __($key) }}\n\
                 {{-- {{ __('common.unlocked-achievement') }} --}}\n\
                 @lang('shop::common.unlocked-achievement')\n\
                 @lang('common.unlocked-achievement' . $suffix)\n\
                 @lang('common.unlocked-achievement')";
    let lang = "<?php return [\n    'unlocked-achievement' => 'Unlocked',\n];";
    for (path, text) in [
        (view, blade),
        (english, lang),
        (
            french,
            "<?php return array(\n    \"unlocked-achievement\" => 'Débloqué');",
        ),
        (
            "lang/de/common.php",
            "<?php return [/* 'unlocked-achievement' => '' */ 'other' => ['unlocked-achievement' => '']];",
        ),
        ("lang/es/user.php", lang),
        ("other/lang/en/common.php", lang),
    ] {
        let file = root.path().join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("fixture directory");
        std::fs::write(file, text).expect("fixture source");
    }
    let server = FriggMcpServer::new(crate::test_support::config_for(root.path()));
    let workspace = server.known_workspaces().remove(0);
    server
        .adopt_workspace(&workspace, true)
        .expect("adopt fixture");
    let definitions = server
        .go_to_definition_impl(GoToDefinitionParams {
            path: Some(view.to_owned()),
            line: Some(1),
            column: Some(8),
            symbol: Some(key.to_owned()),
            ..Default::default()
        })
        .await
        .expect("definition")
        .0;
    let search = server
        .search_text_impl(SearchTextParams {
            query: key.to_owned(),
            ..Default::default()
        })
        .await
        .expect("text search")
        .0;
    let hit = search
        .matches
        .iter()
        .find(|hit| hit.line == 1)
        .expect("first use");
    let declarations = server
        .find_declarations_impl(FindDeclarationsParams {
            target: Some(hit.target_ref.clone().expect("text target")),
            ..Default::default()
        })
        .await
        .expect("declarations")
        .0;
    let directive = server
        .go_to_definition_impl(GoToDefinitionParams {
            target: search
                .matches
                .iter()
                .find(|hit| hit.line == 8)
                .expect("@lang hit")
                .target_ref
                .clone(),
            ..Default::default()
        })
        .await
        .expect("@lang definition")
        .0;
    for rows in [
        &definitions.matches,
        &declarations.matches,
        &directive.matches,
    ] {
        let places: Vec<_> = rows
            .iter()
            .map(|row| (row.path.as_str(), row.line, row.column))
            .collect();
        assert_eq!(places, [(english, 2, 6), (french, 2, 6)]);
        for row in rows {
            assert_eq!(row.symbol, key);
            assert_eq!(row.kind.as_deref(), Some("translation"));
            assert_eq!(row.precision.as_deref(), Some("heuristic"));
            assert!(row.match_id.is_some() && row.target_ref.is_none());
        }
    }
    let read = server
        .read_match_impl(ReadMatchParams {
            result_handle: declarations.result_handle.expect("readable results"),
            match_id: declarations.matches[0].match_id.clone().expect("match"),
            before: None,
            after: None,
            presentation_mode: None,
            include_context_efficiency: None,
            origin: None,
        })
        .await
        .expect("read language entry");
    assert!(read.content.contains("Unlocked"));
    for line in 2..=7 {
        let answer = server
            .go_to_definition_impl(GoToDefinitionParams {
                path: Some(view.to_owned()),
                line: Some(line),
                column: Some(if line == 5 { 13 } else { 8 }),
                ..Default::default()
            })
            .await
            .expect("unresolved key")
            .0;
        assert!(
            answer.matches.is_empty(),
            "line {line}: {:?}",
            answer.matches
        );
    }
}
