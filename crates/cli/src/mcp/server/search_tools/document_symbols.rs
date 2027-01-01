//! `document_symbols` parses a live source file and binds outline pages to its content hash.

use super::*;
use crate::languages::BladeSourceEvidence;
use crate::mcp::server_cache::ContinuationBinding;
use crate::mcp::types::{DocumentSymbolItem, ResultCompleteness, ResultUnit};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Read;

/// Each nesting level costs two JSON levels. Flatten deeper symbols to stay within serde_json's
/// recursion limit while preserving their actual parent in `container`.
const MAX_OUTLINE_DEPTH: usize = 50;

const DEFAULT_DOCUMENT_SYMBOLS_LIMIT: usize = 200;
const MAX_DOCUMENT_SYMBOLS_LIMIT: usize = 1000;

impl FriggMcpServer {
    /// Counts and pages outline roots. With `top_level_only` disabled, each root brings
    /// its descendants without consuming additional page slots.
    pub(crate) async fn document_symbols_impl(
        &self,
        params: DocumentSymbolsParams,
    ) -> Result<Json<DocumentSymbolsResponse>, ErrorData> {
        let execution_context =
            self.read_only_tool_execution_context("document_symbols", params.repository_id.clone());
        let params_for_blocking = params.clone();
        let server = self.clone();
        let execution = self.run_read_only_tool_blocking(&execution_context, move || {
            let mut resolved_repository_id: Option<String> = None;
            let mut resolved_path: Option<String> = None;
            let mut symbol_count = 0usize;

            let result = (|| -> Result<Json<DocumentSymbolsResponse>, ErrorData> {
                if let Err(error) = crate::mcp::types::ContinuationValidationError::reject_mixed_cursor_forms(
                    params_for_blocking.resume_from.is_some(),
                    params_for_blocking.continuation.is_some(),
                ) {
                    return Err(Self::invalid_params(error.message.clone(), Some(json!({ "continuation": error }))));
                }
                let read_params = ReadFileParams {
                    path: params_for_blocking.path.clone(),
                    repository_id: params_for_blocking.repository_id.clone(),
                    max_bytes: None,
                    start_line: None,
                    end_line: None,
                    line_count: None,
                    presentation_mode: None,
                    include_context_efficiency: None,
                };
                let ResolvedFile {
                    repository_id,
                    root,
                    path: absolute_path,
                    display_path,
                } = server.resolve_file_path(&read_params)?;
                resolved_repository_id = Some(repository_id.clone());
                resolved_path = Some(display_path.clone());

                let language =
                    supported_language_for_path(&absolute_path, LanguageCapability::DocumentSymbols)
                        .ok_or_else(|| {
                            Self::invalid_params(
                                LanguageCapability::DocumentSymbols
                                    .unsupported_file_message("document_symbols"),
                                Some(json!({
                                    "path": display_path.clone(),
                                    "supported_extensions": LanguageCapability::DocumentSymbols.supported_extensions(),
                                })),
                            )
                        })?;
                let failed = |err: std::io::Error| {
                    Self::internal(
                        format!(
                            "failed to read source file {}: {err}",
                            absolute_path.display()
                        ),
                        None,
                    )
                };
                let mut file = workspace_file::open(&root, &absolute_path).map_err(failed)?;
                let metadata = file.metadata().map_err(failed)?;
                let bytes = usize::try_from(metadata.len()).unwrap_or(usize::MAX);
                if bytes > server.config.max_file_bytes {
                    return Err(Self::invalid_params(
                        format!("file exceeds max_bytes={}", server.config.max_file_bytes),
                        Some(json!({
                            "path": display_path.clone(),
                            "bytes": bytes,
                            "max_bytes": server.config.max_file_bytes,
                            "config_max_file_bytes": server.config.max_file_bytes,
                            "suggested_max_bytes": bytes.min(server.config.max_file_bytes),
                        })),
                    ));
                }
                let mut source = String::new();
                file.read_to_string(&mut source).map_err(failed)?;
                let top_level_only = params_for_blocking.top_level_only.unwrap_or(true);
                let request_digest = Self::document_symbols_continuation_digest(
                    &params_for_blocking,
                    &repository_id,
                    top_level_only,
                );
                let snapshot_fingerprints = vec![format!(
                    "{}:{}:{}",
                    repository_id,
                    display_path,
                    blake3::hash(source.as_bytes()).to_hex(),
                )];
                let resume_offset = match params_for_blocking.continuation.as_deref() {
                    Some(token) => server
                        .session_continuation_lookup(
                            token,
                            "document_symbols",
                            &request_digest,
                            std::slice::from_ref(&repository_id),
                            &snapshot_fingerprints,
                            ResultUnit::DocumentSymbol,
                        )
                        .map(|binding| binding.next_position)
                        .map_err(|error| Self::invalid_params(error.message.clone(), Some(json!({ "continuation": error }))))?,
                    None => params_for_blocking.resume_from.unwrap_or(0),
                };
                let (symbols, tree) = extract_symbols_and_tree(
                    language,
                    &absolute_path,
                    Some(Path::new(&display_path)),
                    &source,
                ).map_err(Self::map_frigg_error)?;
                // A multiline error can swallow the next legacy Roc declaration.
                // Recovered names do not prove the whole outline survived.
                let partial = tree.is_some_and(|tree| {
                    let root = tree.root_node();
                    let multiline = |node: frigg_syntax::Node<'_>| {
                        node.is_error() && node.start_position().row != node.end_position().row
                    };
                    language == SymbolLanguage::Roc && (tree.parser_gave_up()
                        || root.has_error() && crate::languages::legacy_roc_header(root, &source)
                            && (root.is_error() || root.named_children().any(|node| {
                                multiline(node) || node.kind() == "value_declaration"
                                    && node.has_error() && node.named_children().any(multiline)
                            })))
                });

                let follow_up_file = if params_for_blocking.include_follow_up_structural == Some(true) {
                    StructuralFollowUpFile::parse(language, &absolute_path, source.clone()).ok()
                } else {
                    None
                };
                let limit = params_for_blocking
                    .limit
                    .unwrap_or(DEFAULT_DOCUMENT_SYMBOLS_LIMIT)
                    .clamp(1, MAX_DOCUMENT_SYMBOLS_LIMIT);
                let blade_evidence = (language == SymbolLanguage::Blade)
                    .then(|| extract_blade_source_evidence_from_source(&source, &symbols));
                let (rows, total_symbols) = Self::document_symbol_page(
                    &symbols,
                    &repository_id,
                    &display_path,
                    follow_up_file.as_ref(),
                    blade_evidence.as_ref(),
                    top_level_only,
                    resume_offset..resume_offset.saturating_add(limit),
                );
                symbol_count = total_symbols;

                let metadata = if let Some(blade_evidence) = blade_evidence {
                    json!({
                        "source": "tree_sitter",
                        "language": language.as_str(),
                        "symbol_count": symbol_count,
                        "heuristic": false,
                        "blade": {
                            "relations_detected": blade_evidence.relations.len(),
                            "livewire_components": blade_evidence.livewire_components,
                            "wire_directives": blade_evidence.wire_directives,
                            "flux_components": blade_evidence.flux_components,
                            "flux_registry_version": FLUX_REGISTRY_VERSION,
                            "flux_hints": blade_evidence.flux_hints,
                        },
                    })
                } else if language == SymbolLanguage::Php {
                    let php_metadata = extract_php_source_evidence_from_source(
                        &absolute_path,
                        &source,
                        &symbols,
                    )
                    .ok()
                    .map(|evidence| {
                        json!({
                            "canonical_name_count": evidence.canonical_names_by_stable_id.len(),
                            "type_evidence_count": evidence.type_evidence.len(),
                            "target_evidence_count": evidence.target_evidence.len(),
                            "literal_evidence_count": evidence.literal_evidence.len(),
                        })
                    });
                    json!({
                        "source": "tree_sitter",
                        "language": language.as_str(),
                        "symbol_count": symbol_count,
                        "heuristic": false,
                        "php": php_metadata,
                    })
                } else {
                    json!({
                        "source": "tree_sitter",
                        "language": language.as_str(),
                        "symbol_count": symbol_count,
                        "heuristic": false,
                    })
                };
                let (metadata, note) = Self::metadata_note_pair(metadata);
                Ok(Json(server.present_document_symbols_response(
                    DocumentSymbolsResponse {
                        returned: rows.len(),
                        symbols: rows,
                        total_symbols,
                        truncated: false,
                        resume_from: None,
                        completeness: ResultCompleteness::complete(ResultUnit::DocumentSymbol, 0, 0)
                            .expect("empty document symbol response is complete"),
                        top_level_only,
                        result_handle: None,
                        metadata,
                        note,
                    },
                    &params_for_blocking,
                    resume_offset,
                    partial,
                    Some(ContinuationBinding {
                        tool: "document_symbols",
                        request_digest,
                        repository_ids: vec![repository_id],
                        snapshot_fingerprints,
                        unit: ResultUnit::DocumentSymbol,
                        next_position: 0,
                    }),
                )))
            })();

            (result, resolved_repository_id, resolved_path, symbol_count)
        })
        .await?;

        let (result, resolved_repository_id, resolved_path, symbol_count) = execution;
        let provenance_result = self
            .record_provenance_blocking(
                "document_symbols",
                execution_context.repository_hint.as_deref(),
                json!({
                    "repository_id": execution_context.repository_hint,
                    "path": Self::bounded_text(&params.path),
                }),
                json!({
                    "resolved_repository_id": resolved_repository_id,
                    "resolved_path": resolved_path,
                    "symbol_count": symbol_count,
                }),
                &result,
            )
            .await;
        self.finalize_read_only_tool(&execution_context, result, provenance_result)
    }

    fn document_symbols_continuation_digest(
        params: &DocumentSymbolsParams,
        repository_id: &str,
        top_level_only: bool,
    ) -> String {
        let normalized = json!({
            "path": params.path,
            "repository_id": repository_id,
            "include_follow_up_structural": params.include_follow_up_structural,
            "top_level_only": top_level_only,
            "limit": params.limit,
        });
        let mut hasher = DefaultHasher::new();
        normalized.to_string().hash(&mut hasher);
        format!("document-symbols-v2:{:016x}", hasher.finish())
    }

    /// Resolves ancestry across the file but allocates rows and path copies only for the page.
    fn document_symbol_page(
        symbols: &[SymbolDefinition],
        repository_id: &str,
        display_path: &str,
        follow_up_file: Option<&StructuralFollowUpFile>,
        blade: Option<&BladeSourceEvidence>,
        top_level_only: bool,
        page: std::ops::Range<usize>,
    ) -> (Vec<DocumentSymbolItem>, usize) {
        fn with_children(
            index: usize,
            children: &[Vec<usize>],
            row: &impl Fn(usize) -> DocumentSymbolItem,
        ) -> DocumentSymbolItem {
            let mut item = row(index);
            item.children = children[index]
                .iter()
                .map(|child| with_children(*child, children, row))
                .collect();
            item
        }

        let mut roots = Vec::new();
        let mut children = vec![Vec::new(); symbols.len()];
        let mut containers = vec![None; symbols.len()];
        let mut stack: Vec<usize> = Vec::new();
        for (index, container) in containers.iter_mut().enumerate() {
            let ancestors = Self::outline_ancestors(symbols, index, &mut stack, blade);
            *container = ancestors.last().copied();
            let listed_under = &ancestors[..ancestors.len().min(MAX_OUTLINE_DEPTH - 1)];
            match listed_under.last() {
                Some(parent) => children[*parent].push(index),
                None => roots.push(index),
            }
            stack.push(index);
        }

        let row = |index: usize| {
            let symbol = &symbols[index];
            let span = &symbol.span;
            DocumentSymbolItem {
                match_id: None,
                target_ref: None,
                stable_symbol_id: Some(symbol.stable_id.to_string()),
                symbol: symbol.name.clone(),
                kind: symbol.kind.as_str().to_owned(),
                repository_id: repository_id.to_owned(),
                path: display_path.to_owned(),
                line: span.start_line,
                column: span.start_column,
                end_line: Some(span.end_line),
                end_column: Some(span.end_column),
                container: containers[index]
                    .map(|container: usize| symbols[container].name.clone()),
                signature: None,
                follow_up_structural: follow_up_file
                    .map(|file| {
                        file.suggestions_at(
                            display_path,
                            span.start_line,
                            span.start_column,
                            repository_id,
                        )
                    })
                    .unwrap_or_default(),
                children: Vec::new(),
            }
        };
        let page = roots.iter().skip(page.start).take(page.len()).copied();
        let rows = if top_level_only {
            page.map(row).collect()
        } else {
            page.map(|root| with_children(root, &children, &row))
                .collect()
        };
        (rows, roots.len())
    }
}
