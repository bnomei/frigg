//! Search SQLite snapshot embeddings with one query vector across repositories. An older
//! snapshot for the same provider and model can supply live passages with degraded health.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

use crate::domain::{
    ChannelDiagnostic, ChannelHealth, ChannelHealthStatus, EvidenceAnchor, EvidenceAnchorKind,
    EvidenceChannel, FriggError, FriggResult,
};
use crate::embeddings::{
    EmbeddingPurpose, EmbeddingRequest, LocalArtifactPolicy,
    SemanticEmbeddingProviderFactoryConfig, cached_semantic_embedding_provider,
    provider_factory::canonical_provider_model,
};
use crate::settings::{SemanticRuntimeCredentials, SemanticRuntimeProvider};
use crate::storage::{
    DEFAULT_VECTOR_DIMENSIONS, MAX_SEMANTIC_VECTOR_MATCHES, SemanticChunkPayload, Storage,
    resolve_provenance_db_path,
};
use crate::workspace_file;
use crate::workspace_ignores::{build_root_ignore_matcher, should_ignore_runtime_path};

use super::{
    HYBRID_SEMANTIC_CANDIDATE_POOL_MIN, HYBRID_SEMANTIC_CANDIDATE_POOL_MULTIPLIER,
    HYBRID_SEMANTIC_RETAIN_RELATIVE_FLOOR, HYBRID_SEMANTIC_RETAINED_DOCUMENT_MIN,
    HYBRID_SEMANTIC_RETAINED_DOCUMENT_MULTIPLIER, HybridChannelHit, HybridDocumentRef,
    HybridRankingIntent, HybridSemanticStatus, NormalizedSearchFilters, SearchCandidateUniverse,
    TextSearcher, hybrid_identifier_tokens, hybrid_overlap_count, hybrid_path_overlap_count,
    hybrid_path_quality_multiplier_with_intent, hybrid_query_exact_terms,
    hybrid_query_overlap_terms, semantic_excerpt,
    surfaces::{HybridSourceClass, hybrid_source_class},
};

pub(super) trait SemanticRuntimeQueryEmbeddingExecutor: Sync {
    fn embed_query<'a>(
        &'a self,
        provider: SemanticRuntimeProvider,
        model: &'a str,
        query: String,
    ) -> Pin<Box<dyn Future<Output = FriggResult<Vec<f32>>> + Send + 'a>>;
}

#[derive(Debug, Default)]
pub(super) struct RuntimeSemanticQueryEmbeddingExecutor {
    credentials: SemanticRuntimeCredentials,
    endpoint: Option<String>,
}

impl RuntimeSemanticQueryEmbeddingExecutor {
    pub(super) fn with_endpoint(
        credentials: SemanticRuntimeCredentials,
        endpoint: Option<String>,
    ) -> Self {
        Self {
            credentials,
            endpoint,
        }
    }
}

impl SemanticRuntimeQueryEmbeddingExecutor for RuntimeSemanticQueryEmbeddingExecutor {
    fn embed_query<'a>(
        &'a self,
        provider: SemanticRuntimeProvider,
        model: &'a str,
        query: String,
    ) -> Pin<Box<dyn Future<Output = FriggResult<Vec<f32>>> + Send + 'a>> {
        let model = model.trim().to_owned();
        Box::pin(async move {
            let request = EmbeddingRequest {
                model,
                input: vec![query],
                purpose: EmbeddingPurpose::Query,
                dimensions: Some(DEFAULT_VECTOR_DIMENSIONS),
                trace_id: None,
            };
            let client =
                cached_semantic_embedding_provider(SemanticEmbeddingProviderFactoryConfig {
                    provider,
                    model: &request.model,
                    credentials: &self.credentials,
                    local_artifact_policy: LocalArtifactPolicy::AllowPreparation,
                    endpoint: self.endpoint.as_deref(),
                })
                .map_err(|err| {
                    FriggError::Internal(format!(
                        "semantic query embedding provider construction failed: {err}"
                    ))
                })?;
            let response = client.embed(request).await.map_err(|err| {
                FriggError::Internal(format!(
                    "semantic query embedding provider call failed: {err}"
                ))
            })?;

            if response.vectors.len() != 1 {
                return Err(FriggError::Internal(format!(
                    "semantic query embedding response length mismatch: expected 1 vector, received {}",
                    response.vectors.len()
                )));
            }
            let vector = response
                .vectors
                .into_iter()
                .next()
                .map(|entry| entry.values);
            let Some(vector) = vector else {
                return Err(FriggError::Internal(
                    "semantic query embedding response did not include vector payload".to_owned(),
                ));
            };
            if vector.is_empty() {
                return Err(FriggError::Internal(
                    "semantic query embedding provider returned an empty vector".to_owned(),
                ));
            }
            if vector.iter().any(|value| !value.is_finite()) {
                return Err(FriggError::Internal(
                    "semantic query embedding provider returned non-finite vector values"
                        .to_owned(),
                ));
            }

            Ok(vector)
        })
    }
}

/// Move the blocking call and its cancellation token to a worker when the caller
/// is already inside Tokio. A nested runtime cannot block on the caller's thread.
pub(super) fn block_on_semantic_query_embedding(
    semantic_executor: &dyn SemanticRuntimeQueryEmbeddingExecutor,
    provider: SemanticRuntimeProvider,
    model: &str,
    query: String,
) -> FriggResult<Vec<f32>> {
    if tokio::runtime::Handle::try_current().is_ok() {
        let model_owned = model.to_owned();
        let cancellation = crate::mcp::search_work_cancellation_token();
        let cancellable = cancellation.is_some();
        return std::thread::scope(|scope| {
            let handle = scope.spawn(move || {
                crate::mcp::with_search_work_cancellation(cancellation, || {
                    let runtime = build_semantic_query_runtime()?;
                    if cancellable {
                        runtime.block_on(cancellable_semantic_query_embedding(
                            semantic_executor,
                            provider,
                            &model_owned,
                            query,
                        ))
                    } else {
                        runtime.block_on(semantic_executor.embed_query(
                            provider,
                            &model_owned,
                            query,
                        ))
                    }
                })
            });
            handle.join().map_err(|_| {
                FriggError::Internal("semantic query embedding worker thread panicked".to_owned())
            })?
        });
    }

    let runtime = build_semantic_query_runtime()?;
    runtime.block_on(semantic_executor.embed_query(provider, model, query))
}

async fn cancellable_semantic_query_embedding(
    semantic_executor: &dyn SemanticRuntimeQueryEmbeddingExecutor,
    provider: SemanticRuntimeProvider,
    model: &str,
    query: String,
) -> FriggResult<Vec<f32>> {
    let embedding = semantic_executor.embed_query(provider, model, query);
    tokio::pin!(embedding);
    loop {
        tokio::select! {
            result = &mut embedding => return result,
            () = tokio::time::sleep(Duration::from_millis(25)) => {
                if crate::mcp::search_work_should_stop() {
                    return Err(FriggError::Internal(
                        "semantic query embedding was cancelled".to_owned(),
                    ));
                }
            }
        }
    }
}

fn build_semantic_query_runtime() -> FriggResult<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to build tokio runtime for semantic query embedding request: {err}"
            ))
        })
}

fn semantic_distance_score(distance: f32) -> FriggResult<f32> {
    if !distance.is_finite() {
        return Err(FriggError::Internal(
            "semantic vector query produced non-finite distance".to_owned(),
        ));
    }

    Ok((1.0 - distance).clamp(0.0, 1.0))
}

#[derive(Debug, Clone)]
pub(super) struct SemanticChannelSearchOutput {
    pub(super) hits: Vec<HybridChannelHit>,
    pub(super) candidate_count: usize,
    pub(super) hit_count: usize,
    pub(super) health: ChannelHealth,
    pub(super) diagnostics: Vec<ChannelDiagnostic>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn search_semantic_channel_hits(
    searcher: &TextSearcher,
    query_text: &str,
    filters: &NormalizedSearchFilters,
    candidate_universe: &SearchCandidateUniverse,
    semantic_limit: usize,
    retain_limit: usize,
    credentials: &SemanticRuntimeCredentials,
    semantic_executor: &dyn SemanticRuntimeQueryEmbeddingExecutor,
) -> FriggResult<SemanticChannelSearchOutput> {
    #[derive(Debug)]
    struct PendingSemanticHit {
        repository_id: String,
        snapshot_id: String,
        chunk_id: String,
        raw_distance: f32,
    }

    searcher
        .config
        .semantic_runtime
        .validate_startup(credentials)
        .map_err(|err| {
            FriggError::InvalidInput(format!(
                "semantic runtime validation failed code={}: {err}",
                err.code()
            ))
        })?;

    let provider = searcher.config.semantic_runtime.provider.ok_or_else(|| {
        FriggError::Internal(
            "semantic runtime provider missing after successful startup validation".to_owned(),
        )
    })?;
    let model = searcher
        .config
        .semantic_runtime
        .normalized_model()
        .ok_or_else(|| {
            FriggError::Internal(
                "semantic runtime model missing after successful startup validation".to_owned(),
            )
        })?;
    let model = canonical_provider_model(provider, model).map_err(|err| {
        FriggError::InvalidInput(format!("semantic runtime model validation failed: {err}"))
    })?;
    let model = model.as_str();
    if crate::mcp::search_work_should_stop() {
        return Err(FriggError::Internal(
            "semantic search was cancelled".to_owned(),
        ));
    }
    let query_embedding = block_on_semantic_query_embedding(
        semantic_executor,
        provider,
        model,
        query_text.to_owned(),
    )?;
    if query_embedding.is_empty() {
        return Err(FriggError::Internal(
            "semantic query embedding provider returned an empty vector".to_owned(),
        ));
    }
    if query_embedding.iter().any(|value| !value.is_finite()) {
        return Err(FriggError::Internal(
            "semantic query embedding provider returned non-finite vector values".to_owned(),
        ));
    }

    let ranking_intent = HybridRankingIntent::from_query(query_text);
    // Each repository gets a vector top-k query. Only the nearest chunks across
    // all repositories share the candidate budget for loading previews.
    let semantic_candidate_limit = semantic_limit
        .saturating_mul(HYBRID_SEMANTIC_CANDIDATE_POOL_MULTIPLIER)
        .max(HYBRID_SEMANTIC_CANDIDATE_POOL_MIN);
    let semantic_vector_query_limit = semantic_candidate_limit
        .saturating_mul(4)
        .min(MAX_SEMANTIC_VECTOR_MATCHES);
    let mut pending_hits = Vec::new();
    let mut read_contexts_by_repository = BTreeMap::new();
    let mut repositories_by_id = BTreeMap::new();
    let mut snapshot_id_by_hit = BTreeMap::<(String, String), String>::new();
    let mut degraded_reasons = Vec::new();
    let mut unavailable_reasons = Vec::new();
    for repository in &candidate_universe.repositories {
        if crate::mcp::search_work_should_stop() {
            return Err(FriggError::Internal(
                "semantic search was cancelled".to_owned(),
            ));
        }
        let repository_id = repository.repository_id.clone();
        let storage_repository_id = repository.storage_repository_id.clone();
        let root = repository.root.as_path();
        let db_path = resolve_provenance_db_path(root).map_err(|err| {
            FriggError::Internal(format!(
                "semantic storage path resolution failed for repository '{storage_repository_id}': {err}"
            ))
        })?;
        if !db_path.exists() {
            unavailable_reasons.push(format!(
                "repository '{storage_repository_id}' has no semantic storage database at '{}'",
                db_path.display()
            ));
            continue;
        }
        let storage = Storage::new(db_path);
        let read_context = storage.open_semantic_read_context().map_err(|err| {
            FriggError::Internal(format!(
                "semantic storage read-context setup failed for repository '{storage_repository_id}': {err}"
            ))
        })?;
        let Some(latest_snapshot_id) = repository.snapshot_id.clone() else {
            unavailable_reasons.push(format!(
                "repository '{storage_repository_id}' has no finished index"
            ));
            continue;
        };
        let selected_snapshot_id = if let Some(ready_snapshot_id) = read_context
            .load_latest_manifest_snapshot_id_with_semantic_embeddings_for_repository_model(
                &storage_repository_id,
                provider.as_str(),
                model,
            )
            .map_err(|err| {
                FriggError::Internal(format!(
                    "semantic storage fallback snapshot lookup failed for repository '{storage_repository_id}' provider '{}' model '{}': {err}",
                    provider.as_str(),
                    model,
                ))
            })?
        {
            if ready_snapshot_id != latest_snapshot_id {
                degraded_reasons.push(format!(
                    "repository '{storage_repository_id}' using semantic fallback snapshot '{ready_snapshot_id}' because latest manifest snapshot '{latest_snapshot_id}' has no live semantic embeddings for provider '{}' model '{}'",
                    provider.as_str(),
                    model,
                ));
            }
            ready_snapshot_id
        } else if storage.semantic_index_covers_snapshot(
            &storage_repository_id,
            &latest_snapshot_id,
            provider.as_str(),
            model,
        )? {
            // Indexed, but no file had anything to embed.
            continue;
        } else {
            unavailable_reasons.push(format!(
                "repository '{storage_repository_id}' latest manifest snapshot '{}' has no live semantic embeddings for provider '{}' model '{}'",
                latest_snapshot_id,
                provider.as_str(),
                model
            ));
            continue;
        };
        let topk_matches = read_context
            .load_semantic_vector_topk_for_repository_snapshot_model(
                &storage_repository_id,
                &selected_snapshot_id,
                provider.as_str(),
                model,
                &query_embedding,
                semantic_vector_query_limit,
                filters.language.as_ref().map(|language| language.as_str()),
            )
            .map_err(|err| {
                FriggError::Internal(format!(
                    "semantic storage vector top-k load failed for repository '{storage_repository_id}' snapshot '{}': {err}",
                    selected_snapshot_id
                ))
            })?;

        for vector_hit in topk_matches {
            snapshot_id_by_hit.insert(
                (repository_id.clone(), vector_hit.chunk_id.clone()),
                selected_snapshot_id.clone(),
            );
            pending_hits.push(PendingSemanticHit {
                repository_id: repository_id.clone(),
                snapshot_id: selected_snapshot_id.clone(),
                chunk_id: vector_hit.chunk_id,
                raw_distance: vector_hit.distance,
            });
        }
        repositories_by_id.insert(repository_id.clone(), repository);
        read_contexts_by_repository.insert(repository_id, (storage_repository_id, read_context));
    }

    pending_hits.sort_by(|left, right| {
        left.raw_distance
            .total_cmp(&right.raw_distance)
            .then(left.repository_id.cmp(&right.repository_id))
            .then(left.chunk_id.cmp(&right.chunk_id))
    });
    pending_hits.truncate(semantic_candidate_limit);
    let root_ignore_matchers = repositories_by_id
        .iter()
        .map(|(id, repository)| (id.clone(), build_root_ignore_matcher(&repository.root)))
        .collect::<BTreeMap<_, _>>();

    let mut chunk_previews_by_group = BTreeMap::new();
    for ((repository_id, snapshot_id), chunk_ids) in pending_hits.iter().fold(
        BTreeMap::<(String, String), Vec<String>>::new(),
        |mut grouped, hit| {
            grouped
                .entry((hit.repository_id.clone(), hit.snapshot_id.clone()))
                .or_default()
                .push(hit.chunk_id.clone());
            grouped
        },
    ) {
        if crate::mcp::search_work_should_stop() {
            return Err(FriggError::Internal(
                "semantic search was cancelled".to_owned(),
            ));
        }
        let Some((storage_repository_id, read_context)) =
            read_contexts_by_repository.get(&repository_id)
        else {
            continue;
        };
        let Some(repository) = repositories_by_id.get(&repository_id) else {
            continue;
        };
        let mut previews = read_context
            .load_semantic_chunk_previews_for_repository_snapshot(
                storage_repository_id,
                &snapshot_id,
                &chunk_ids,
            )
            .map_err(|err| {
                FriggError::Internal(format!(
                    "semantic storage chunk preview load failed for repository '{storage_repository_id}' snapshot '{snapshot_id}': {err}"
                ))
            })?;
        // Older embeddings remain valid only for passages still present in live text.
        // Report each surviving passage at its current line.
        let embeddings_are_older = repository.snapshot_id.as_ref() != Some(&snapshot_id);
        let to_find = previews
            .values()
            .filter(|chunk| {
                embeddings_are_older
                    || repository.changed_files.contains(&chunk.path)
                    || !repository.root.join(&chunk.path).is_file()
            })
            .map(|chunk| chunk.chunk_id.clone())
            .collect::<Vec<_>>();
        if !to_find.is_empty() {
            let passages = read_context
                .load_semantic_chunk_payloads_for_repository_snapshot(
                    storage_repository_id,
                    &snapshot_id,
                    &to_find,
                )
                .map_err(|err| {
                    FriggError::Internal(format!(
                        "semantic storage chunk payload load failed for repository '{storage_repository_id}' snapshot '{snapshot_id}': {err}"
                    ))
                })?;
            let mut texts = BTreeMap::new();
            for chunk_id in to_find {
                let start_line = passages.get(&chunk_id).and_then(|passage| {
                    texts
                        .entry(passage.path.as_str())
                        .or_insert_with(|| {
                            let path = repository.root.join(&passage.path);
                            workspace_file::read_to_string(&repository.root, &path).ok()
                        })
                        .as_deref()
                        .and_then(|text| current_start_line(text, passage))
                });
                match (start_line, previews.get_mut(&chunk_id)) {
                    (Some(start_line), Some(preview)) => {
                        preview.end_line = start_line + (preview.end_line - preview.start_line);
                        preview.start_line = start_line;
                    }
                    _ => _ = previews.remove(&chunk_id),
                }
            }
        }
        chunk_previews_by_group.insert((repository_id, snapshot_id), previews);
    }

    let mut provisional_hits = pending_hits
        .into_iter()
        .filter_map(|hit| {
            let preview = chunk_previews_by_group
                .get(&(hit.repository_id.clone(), hit.snapshot_id.clone()))
                .and_then(|previews| previews.get(&hit.chunk_id))
                .cloned()?;
            let root = &repositories_by_id.get(&hit.repository_id)?.root;
            if should_ignore_runtime_path(
                root,
                Path::new(&preview.path),
                root_ignore_matchers.get(&hit.repository_id),
            ) {
                return None;
            }
            let score = semantic_distance_score(hit.raw_distance).ok()?
                * hybrid_path_quality_multiplier_with_intent(&preview.path, &ranking_intent);
            if !score.is_finite() {
                return None;
            }
            let excerpt_source = semantic_excerpt(&preview.preview_text, &preview.path);
            Some(HybridChannelHit {
                channel: EvidenceChannel::Semantic,
                document: HybridDocumentRef {
                    repository_id: hit.repository_id,
                    path: preview.path.clone(),
                    line: preview.start_line,
                    column: 1,
                },
                anchor: EvidenceAnchor::new(
                    EvidenceAnchorKind::SemanticChunk,
                    preview.start_line,
                    1,
                    preview.end_line,
                    semantic_chunk_end_column(&preview.preview_text),
                )
                .with_detail(hit.chunk_id.clone()),
                raw_score: score,
                excerpt: excerpt_source.into(),
                provenance_ids: vec![hit.chunk_id],
            })
        })
        .collect::<Vec<_>>();
    provisional_hits.sort_by(|left, right| {
        right
            .raw_score
            .total_cmp(&left.raw_score)
            .then(
                left.document
                    .repository_id
                    .cmp(&right.document.repository_id),
            )
            .then(left.document.path.cmp(&right.document.path))
            .then(left.provenance_ids.cmp(&right.provenance_ids))
    });
    let semantic_candidate_count = provisional_hits.len();
    let (mut semantic_hits, semantic_hit_count) =
        retain_semantic_hits_for_query(provisional_hits, query_text, retain_limit);

    let mut chunk_payloads_by_group = BTreeMap::new();
    for ((repository_id, snapshot_id), chunk_ids) in semantic_hits.iter().fold(
        BTreeMap::<(String, String), Vec<String>>::new(),
        |mut grouped, hit| {
            let Some(chunk_id) = hit.provenance_ids.first() else {
                return grouped;
            };
            let Some(snapshot_id) =
                snapshot_id_by_hit.get(&(hit.document.repository_id.clone(), chunk_id.clone()))
            else {
                return grouped;
            };
            grouped
                .entry((hit.document.repository_id.clone(), snapshot_id.clone()))
                .or_default()
                .push(chunk_id.clone());
            grouped
        },
    ) {
        if crate::mcp::search_work_should_stop() {
            return Err(FriggError::Internal(
                "semantic search was cancelled".to_owned(),
            ));
        }
        let Some((storage_repository_id, read_context)) =
            read_contexts_by_repository.get(&repository_id)
        else {
            continue;
        };
        let payloads = read_context
            .load_semantic_chunk_payloads_for_repository_snapshot(
                storage_repository_id,
                &snapshot_id,
                &chunk_ids,
            )
            .map_err(|err| {
                FriggError::Internal(format!(
                    "semantic storage chunk payload load failed for repository '{storage_repository_id}' snapshot '{snapshot_id}': {err}"
                ))
            })?;
        chunk_payloads_by_group.insert((repository_id, snapshot_id), payloads);
    }

    for hit in &mut semantic_hits {
        if crate::mcp::search_work_should_stop() {
            return Err(FriggError::Internal(
                "semantic search was cancelled".to_owned(),
            ));
        }
        let Some(chunk_id) = hit.provenance_ids.first() else {
            continue;
        };
        let Some(snapshot_id) =
            snapshot_id_by_hit.get(&(hit.document.repository_id.clone(), chunk_id.clone()))
        else {
            continue;
        };
        let Some(payload) = chunk_payloads_by_group
            .get(&(hit.document.repository_id.clone(), snapshot_id.clone()))
            .and_then(|payloads| payloads.get(chunk_id))
        else {
            continue;
        };
        let start_line = hit.document.line;
        hit.anchor = EvidenceAnchor::new(
            EvidenceAnchorKind::SemanticChunk,
            start_line,
            1,
            start_line + (payload.end_line - payload.start_line),
            semantic_chunk_end_column(&payload.content_text),
        )
        .with_detail(chunk_id.clone());
        hit.excerpt = semantic_excerpt(&payload.content_text, &payload.path).into();
    }

    semantic_hits.sort_by(|left, right| {
        right
            .raw_score
            .total_cmp(&left.raw_score)
            .then(
                left.document
                    .repository_id
                    .cmp(&right.document.repository_id),
            )
            .then(left.document.path.cmp(&right.document.path))
            .then(left.provenance_ids.cmp(&right.provenance_ids))
    });

    let status = if semantic_hits.is_empty() {
        if !degraded_reasons.is_empty() {
            HybridSemanticStatus::Degraded
        } else if !unavailable_reasons.is_empty() {
            HybridSemanticStatus::Unavailable
        } else {
            HybridSemanticStatus::Ok
        }
    } else if !unavailable_reasons.is_empty() || !degraded_reasons.is_empty() {
        HybridSemanticStatus::Degraded
    } else {
        HybridSemanticStatus::Ok
    };
    let mut non_ok_reasons = if matches!(status, HybridSemanticStatus::Ok) {
        Vec::new()
    } else {
        degraded_reasons
    };
    non_ok_reasons.extend(unavailable_reasons);
    let reason = (!non_ok_reasons.is_empty()).then(|| non_ok_reasons.join("; "));
    let health_status = match status {
        HybridSemanticStatus::Disabled => ChannelHealthStatus::Disabled,
        HybridSemanticStatus::Unavailable => ChannelHealthStatus::Unavailable,
        HybridSemanticStatus::Ok => ChannelHealthStatus::Ok,
        HybridSemanticStatus::Degraded => ChannelHealthStatus::Degraded,
        HybridSemanticStatus::Filtered => ChannelHealthStatus::Filtered,
    };
    let diagnostics = reason
        .as_ref()
        .map(|message| {
            vec![ChannelDiagnostic {
                code: health_status.as_str().to_owned(),
                message: message.clone(),
            }]
        })
        .unwrap_or_default();

    Ok(SemanticChannelSearchOutput {
        hits: semantic_hits,
        candidate_count: semantic_candidate_count,
        hit_count: semantic_hit_count,
        health: ChannelHealth::new(health_status, reason),
        diagnostics,
    })
}

/// Resolve duplicate passages to the occurrence nearest the indexed line.
fn current_start_line(text: &str, passage: &SemanticChunkPayload) -> Option<usize> {
    let mut line = 1;
    let mut counted = 0;
    text.match_indices(&passage.content_text)
        .map(|(start, _)| {
            line += text[counted..start].matches('\n').count();
            counted = start;
            line
        })
        .min_by_key(|line| line.abs_diff(passage.start_line))
}

fn semantic_chunk_end_column(chunk_text: &str) -> usize {
    chunk_text
        .lines()
        .last()
        .map(|line| line.chars().count().max(1))
        .unwrap_or(1)
}

/// Consume hits in descending score order and return up to two chunks per file
/// plus the distinct file count. Overlap and runtime witnesses can bypass the
/// relative score floor, not the document or chunk caps.
pub(super) fn retain_semantic_hits_for_query(
    hits: Vec<HybridChannelHit>,
    query_text: &str,
    limit: usize,
) -> (Vec<HybridChannelHit>, usize) {
    if hits.is_empty() || limit == 0 {
        return (Vec::new(), 0);
    }

    let best_raw_score = hits
        .iter()
        .map(|hit| hit.raw_score.max(0.0))
        .fold(0.0_f32, f32::max);
    if best_raw_score <= 0.0 {
        return (Vec::new(), 0);
    }

    let retain_floor = best_raw_score * HYBRID_SEMANTIC_RETAIN_RELATIVE_FLOOR;
    let query_exact_terms = hybrid_query_exact_terms(query_text);
    let retained_document_limit = limit
        .saturating_mul(HYBRID_SEMANTIC_RETAINED_DOCUMENT_MULTIPLIER)
        .max(HYBRID_SEMANTIC_RETAINED_DOCUMENT_MIN);
    let query_overlap_terms = hybrid_query_overlap_terms(query_text);
    let ranking_intent = HybridRankingIntent::from_query(query_text);
    let preserve_overlap_hits = query_overlap_terms.len() > query_exact_terms.len();
    let preserve_broad_query_hits = query_overlap_terms.len() >= 4;
    let mut retained_hits = Vec::new();
    let mut retained_documents = BTreeSet::new();
    let mut chunks_per_document = BTreeMap::<(String, String), usize>::new();

    for hit in hits {
        if hit.raw_score <= 0.0 {
            continue;
        }
        let document_key = (
            hit.document.repository_id.clone(),
            hit.document.path.clone(),
        );
        let source_class = hybrid_source_class(&hit.document.path);
        let path_overlap = hybrid_path_overlap_count(&hit.document.path, query_text);
        let excerpt_overlap =
            hybrid_overlap_count(hybrid_identifier_tokens(&hit.excerpt), &query_overlap_terms);
        let preserve_runtime_witness_hit = preserve_broad_query_hits
            && ranking_intent.wants_runtime_witnesses
            && matches!(
                source_class,
                HybridSourceClass::Runtime | HybridSourceClass::Support | HybridSourceClass::Tests
            );
        let preserve_below_floor = if preserve_runtime_witness_hit {
            true
        } else if preserve_overlap_hits {
            path_overlap + excerpt_overlap > 0
        } else if preserve_broad_query_hits {
            path_overlap + excerpt_overlap >= 2
        } else {
            false
        };
        if hit.raw_score < retain_floor && !preserve_below_floor {
            continue;
        }

        if !retained_documents.contains(&document_key)
            && retained_documents.len() >= retained_document_limit
        {
            continue;
        }
        let chunk_count = chunks_per_document.entry(document_key.clone()).or_insert(0);
        if *chunk_count >= 2 {
            continue;
        }
        *chunk_count += 1;

        retained_documents.insert(document_key);
        retained_hits.push(hit);
    }

    (retained_hits, retained_documents.len())
}
