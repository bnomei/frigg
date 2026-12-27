//! Query-time projection lookups for path-witness recall and graph context.
//!
//! Scores path-witness candidates from cached projections, applies overlay boosts, and assembles
//! the read-only graph adjacency view used by the graph channel.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use crate::domain::EvidenceDocumentRef;
use crate::storage::{PathRelationProjection, PathSurfaceTermProjection};

use super::super::intent::HybridRankingIntent;
use super::super::lexical_channel::{
    HybridPathWitnessQueryContext, hybrid_path_witness_recall_score,
    hybrid_path_witness_recall_score_for_projection,
};
use super::super::overlay_projection::{
    PathOverlayBoost, StoredEntrypointSurfaceProjection,
    accumulate_companion_surface_overlay_boosts, accumulate_relation_overlay_boosts,
    accumulate_test_subject_overlay_boosts, entrypoint_surface_overlay_boost,
};
use super::super::path_witness_projection::{
    GenericWitnessSurfaceFamily, StoredPathWitnessProjection, generic_surface_families_from_bits,
    generic_surface_family_from_name,
};
use super::super::path_witness_search::PathWitnessCandidate;
use super::super::retrieval_projection::PATH_RELATION_PROJECTION_HEURISTIC_VERSION;
use super::super::surfaces::coverage_subtree_root;
use super::super::types::{HybridPathWitnessProjectionCacheKey, RepositoryCandidateUniverse};

use super::{
    ProjectedGraphAdjacentRelation, ProjectedGraphContext, ProjectedGraphRelations,
    ProjectionStoreService,
};

impl ProjectionStoreService {
    pub(in crate::searcher) fn load_projected_graph_context_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
    ) -> Option<ProjectedGraphContext> {
        let snapshot_id = repository.snapshot_id.as_deref()?;
        let graph = self.load_projected_graph_relations(repository, snapshot_id, || {
            self.load_read_only_path_relation_projections_for_repository(repository, snapshot_id)
        })?;
        Some(ProjectedGraphContext {
            relations: Arc::clone(&graph.relations),
            adjacency_by_path: Arc::clone(&graph.adjacency_by_path),
            surface_terms_by_path: self
                .load_read_only_path_surface_term_projections_for_repository(
                    repository,
                    snapshot_id,
                )?,
            anchors_by_path: self
                .load_read_only_path_anchor_sketches_for_repository(repository, snapshot_id)?,
        })
    }

    fn load_projected_graph_relations(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
        load_relations: impl FnOnce() -> Option<Arc<Vec<PathRelationProjection>>>,
    ) -> Option<Arc<ProjectedGraphRelations>> {
        let cache_key = HybridPathWitnessProjectionCacheKey {
            repository_id: repository.repository_id.clone(),
            root: repository.root.clone(),
            snapshot_id: snapshot_id.to_owned(),
            heuristic_version: PATH_RELATION_PROJECTION_HEURISTIC_VERSION,
        };
        if let Some(cached) = self
            .projected_graph_adjacency_cache
            .read()
            .ok()?
            .get(&cache_key)
            .cloned()
        {
            return Some(cached);
        }

        let load_epoch = self.capture_projection_cache_epoch();
        let relations = load_relations()?;
        let graph = Arc::new(ProjectedGraphRelations {
            adjacency_by_path: Arc::new(build_projected_graph_adjacency_index(&relations)),
            relations,
        });
        self.insert_cached_projection_entry(
            &self.projected_graph_adjacency_cache,
            cache_key,
            Arc::clone(&graph),
            load_epoch,
        )?;
        Some(graph)
    }

    pub(in crate::searcher) fn projected_path_witness_candidates_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        base_repository: Option<&RepositoryCandidateUniverse>,
        intent: &HybridRankingIntent,
        query_context: &HybridPathWitnessQueryContext,
    ) -> Option<Vec<PathWitnessCandidate>> {
        let base_repository = base_repository.unwrap_or(repository);
        let projections = if let Some(snapshot_id) = base_repository.snapshot_id.as_deref() {
            self.load_read_only_path_witness_projections_for_repository(
                base_repository,
                snapshot_id,
            )?
        } else {
            live_path_witness_projections_for_repository(base_repository)
        };
        let base_candidates_by_path = base_repository
            .candidates
            .iter()
            .map(|candidate| {
                (
                    candidate.relative_path.clone(),
                    candidate.absolute_path.clone(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let projections_by_path = projections
            .iter()
            .map(|projection| (projection.path.clone(), projection))
            .collect::<BTreeMap<_, _>>();
        if base_candidates_by_path
            .keys()
            .any(|path| !projections_by_path.contains_key(path))
        {
            return None;
        }
        let surface_terms_by_path =
            base_repository
                .snapshot_id
                .as_deref()
                .and_then(|snapshot_id| {
                    self.load_read_only_path_surface_term_projections_for_repository(
                        base_repository,
                        snapshot_id,
                    )
                });

        let overlay_boosts_by_path = self.overlay_boosts_for_repository(
            repository,
            Some(base_repository),
            intent,
            query_context,
        );
        let mut scored = Vec::new();
        for (rel_path, path) in &base_candidates_by_path {
            let projection = projections_by_path.get(rel_path)?;
            let base_score = hybrid_path_witness_recall_score_for_projection(
                rel_path,
                projection,
                intent,
                query_context,
            );
            let (surface_term_bonus, mut surface_term_provenance_ids) = path_surface_term_bonus(
                surface_terms_by_path
                    .as_ref()
                    .and_then(|surface_terms| surface_terms.get(rel_path)),
                query_context,
            );
            let overlay_boost = overlay_boosts_by_path
                .get(rel_path)
                .cloned()
                .unwrap_or_default();
            let Some(score) = base_score
                .map(|score| score + surface_term_bonus + overlay_boost.bonus_score())
                .or_else(|| {
                    (overlay_boost.bonus_millis > 0 || surface_term_bonus > 0.0)
                        .then_some(surface_term_bonus + overlay_boost.bonus_score())
                })
            else {
                continue;
            };
            surface_term_provenance_ids.extend(overlay_boost.provenance_ids.clone());
            scored.push(PathWitnessCandidate {
                score,
                repository_id: repository.repository_id.clone(),
                rel_path: rel_path.clone(),
                path: path.clone(),
                witness_provenance_ids: surface_term_provenance_ids,
            });
        }

        for candidate in &repository.candidates {
            if base_candidates_by_path.contains_key(&candidate.relative_path) {
                continue;
            }
            let base_score =
                hybrid_path_witness_recall_score(&candidate.relative_path, intent, query_context);
            let (surface_term_bonus, mut surface_term_provenance_ids) = path_surface_term_bonus(
                surface_terms_by_path
                    .as_ref()
                    .and_then(|surface_terms| surface_terms.get(&candidate.relative_path)),
                query_context,
            );
            let overlay_boost = overlay_boosts_by_path
                .get(&candidate.relative_path)
                .cloned()
                .unwrap_or_default();
            let Some(score) = base_score
                .map(|score| score + surface_term_bonus + overlay_boost.bonus_score())
                .or_else(|| {
                    (overlay_boost.bonus_millis > 0 || surface_term_bonus > 0.0)
                        .then_some(surface_term_bonus + overlay_boost.bonus_score())
                })
            else {
                continue;
            };
            surface_term_provenance_ids.extend(overlay_boost.provenance_ids.clone());
            scored.push(PathWitnessCandidate {
                score,
                repository_id: repository.repository_id.clone(),
                rel_path: candidate.relative_path.clone(),
                path: candidate.absolute_path.clone(),
                witness_provenance_ids: surface_term_provenance_ids,
            });
        }

        Some(scored)
    }

    pub(in crate::searcher) fn overlay_boosts_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        base_repository: Option<&RepositoryCandidateUniverse>,
        intent: &HybridRankingIntent,
        query_context: &HybridPathWitnessQueryContext,
    ) -> BTreeMap<String, PathOverlayBoost> {
        let mut overlay_boosts_by_path = BTreeMap::<String, PathOverlayBoost>::new();
        let base_repository = base_repository.unwrap_or(repository);

        if (intent.wants_tests || intent.wants_test_witness_recall)
            && let Some(snapshot_id) = base_repository.snapshot_id.as_deref()
            && let Some(test_subject_projections) = self
                .load_read_only_test_subject_projections_for_repository(
                    base_repository,
                    snapshot_id,
                )
        {
            for (path, boost) in accumulate_test_subject_overlay_boosts(
                test_subject_projections.as_ref(),
                intent,
                query_context,
            ) {
                merge_path_overlay_boost(&mut overlay_boosts_by_path, path, boost);
            }
        }

        if let Some(snapshot_id) = base_repository.snapshot_id.as_deref() {
            let relation_overlay_applied = match (
                self.load_read_only_path_relation_projections_for_repository(
                    base_repository,
                    snapshot_id,
                ),
                self.load_read_only_path_surface_term_projections_for_repository(
                    base_repository,
                    snapshot_id,
                ),
            ) {
                (Some(path_relations), Some(path_surface_terms)) => {
                    for (path, boost) in accumulate_relation_overlay_boosts(
                        path_relations.as_ref(),
                        path_surface_terms.as_ref(),
                        intent,
                        query_context,
                    ) {
                        merge_path_overlay_boost(&mut overlay_boosts_by_path, path, boost);
                    }
                    true
                }
                _ => false,
            };

            if !relation_overlay_applied
                && let Some(path_witness_projections) = self
                    .load_read_only_path_witness_projections_for_repository(
                        base_repository,
                        snapshot_id,
                    )
            {
                for (path, boost) in accumulate_companion_surface_overlay_boosts(
                    path_witness_projections.as_ref(),
                    intent,
                    query_context,
                ) {
                    merge_path_overlay_boost(&mut overlay_boosts_by_path, path, boost);
                }
            }
        } else {
            let path_witness_projections =
                live_path_witness_projections_for_repository(base_repository);
            for (path, boost) in accumulate_companion_surface_overlay_boosts(
                path_witness_projections.as_ref(),
                intent,
                query_context,
            ) {
                merge_path_overlay_boost(&mut overlay_boosts_by_path, path, boost);
            }
        }

        let wants_entrypoint_overlay = intent.wants_entrypoint_build_flow
            || intent.wants_runtime_config_artifacts
            || intent.wants_ci_workflow_witnesses
            || intent.wants_scripts_ops_witnesses;
        if !wants_entrypoint_overlay {
            return overlay_boosts_by_path;
        }

        let mut stored_projection_paths = BTreeSet::<String>::new();
        if let Some(snapshot_id) = base_repository.snapshot_id.as_deref()
            && let Some(entrypoint_surface_projections) = self
                .load_read_only_entrypoint_surface_projections_for_repository(
                    base_repository,
                    snapshot_id,
                )
        {
            for projection in entrypoint_surface_projections.iter() {
                stored_projection_paths.insert(projection.path.clone());
                if let Some(boost) =
                    entrypoint_surface_overlay_boost(projection, intent, query_context)
                {
                    merge_path_overlay_boost(
                        &mut overlay_boosts_by_path,
                        projection.path.clone(),
                        boost,
                    );
                }
            }
        }

        for candidate in &repository.candidates {
            if stored_projection_paths.contains(&candidate.relative_path) {
                continue;
            }
            if let Some(projection) =
                StoredEntrypointSurfaceProjection::from_path(&candidate.relative_path)
                && let Some(boost) =
                    entrypoint_surface_overlay_boost(&projection, intent, query_context)
            {
                merge_path_overlay_boost(
                    &mut overlay_boosts_by_path,
                    candidate.relative_path.clone(),
                    boost,
                );
            }
        }

        overlay_boosts_by_path
    }

    /// Coverage hints of the found files, keyed by repository id and path. A repository can hold
    /// tens of thousands of relations, and ranking only asks about files that a channel found.
    pub(crate) fn coverage_hint_keys_for_repositories(
        &self,
        repositories: &[RepositoryCandidateUniverse],
        found_files: &[&EvidenceDocumentRef],
    ) -> BTreeMap<(String, String), Vec<(GenericWitnessSurfaceFamily, String)>> {
        let mut hints =
            BTreeMap::<(String, String), Vec<(GenericWitnessSurfaceFamily, String)>>::new();
        for repository in repositories {
            let Some(snapshot_id) = repository.snapshot_id.as_deref() else {
                continue;
            };
            let found_paths = found_files
                .iter()
                .filter(|document| document.repository_id == repository.repository_id)
                .map(|document| document.path.as_str())
                .collect::<HashSet<_>>();
            let Some(rows) = self.load_read_only_subtree_coverage_projections_for_repository(
                repository,
                snapshot_id,
            ) else {
                continue;
            };
            for row in rows.iter() {
                if !found_paths.contains(row.exemplar_path.as_str()) {
                    continue;
                }
                let Some(family) = generic_surface_family_from_name(&row.family) else {
                    continue;
                };
                hints
                    .entry((repository.repository_id.clone(), row.exemplar_path.clone()))
                    .or_default()
                    .push((family, row.subtree_root.clone()));
            }

            if let Some(rows) = self
                .load_read_only_path_relation_projections_for_repository(repository, snapshot_id)
            {
                for row in rows.iter() {
                    if !coverage_row_relevant_relation_kind(&row.relation_kind) {
                        continue;
                    }

                    // Each end of a relation gets the families of the other end.
                    for (path, other_family_bits) in [
                        (&row.src_path, row.dst_family_bits),
                        (&row.dst_path, row.src_family_bits),
                    ] {
                        if !found_paths.contains(path.as_str()) {
                            continue;
                        }
                        let Some(subtree_root) = coverage_subtree_root(path) else {
                            continue;
                        };
                        for family in generic_surface_families_from_bits(other_family_bits) {
                            hints
                                .entry((repository.repository_id.clone(), path.clone()))
                                .or_default()
                                .push((family, subtree_root.clone()));
                        }
                    }
                }
            }
        }

        for values in hints.values_mut() {
            values.sort();
            values.dedup();
        }
        hints
    }

    pub(crate) fn best_path_witness_anchor_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        rel_path: &str,
        query_context: &HybridPathWitnessQueryContext,
    ) -> Option<(usize, String)> {
        let snapshot_id = repository.snapshot_id.as_deref()?;
        let sketches =
            self.load_read_only_path_anchor_sketches_for_repository(repository, snapshot_id)?;
        let anchors = sketches.get(rel_path)?;
        anchors
            .iter()
            .filter_map(|anchor| {
                let overlap = anchor
                    .terms
                    .iter()
                    .filter(|term| {
                        query_context
                            .query_overlap_terms
                            .iter()
                            .any(|candidate| candidate == *term)
                    })
                    .count() as u32;
                let exact = query_context
                    .exact_terms
                    .iter()
                    .any(|term| anchor.excerpt.to_ascii_lowercase().contains(term.as_str()));
                let score = overlap
                    .saturating_mul(6)
                    .saturating_add(u32::from(exact).saturating_mul(8))
                    .saturating_add(anchor.score_hint.min(64) as u32);
                (score > 0).then_some((
                    score,
                    anchor.line,
                    anchor.excerpt.clone(),
                    anchor.anchor_rank,
                ))
            })
            .max_by(|left, right| {
                left.0
                    .cmp(&right.0)
                    .then_with(|| right.1.cmp(&left.1))
                    .then_with(|| right.3.cmp(&left.3))
            })
            .map(|(_, line, excerpt, _)| (line, excerpt))
    }
}

fn merge_path_overlay_boost(
    boosts_by_path: &mut BTreeMap<String, PathOverlayBoost>,
    path: String,
    boost: PathOverlayBoost,
) {
    boosts_by_path.entry(path).or_default().merge(boost);
}

fn build_projected_graph_adjacency_index(
    relations: &[PathRelationProjection],
) -> BTreeMap<String, Vec<ProjectedGraphAdjacentRelation>> {
    let mut adjacency = BTreeMap::<String, Vec<ProjectedGraphAdjacentRelation>>::new();
    for (relation_index, relation) in relations.iter().enumerate() {
        adjacency
            .entry(relation.src_path.clone())
            .or_default()
            .push(ProjectedGraphAdjacentRelation {
                direction_rank: 0,
                target_path: relation.dst_path.clone(),
                relation_index,
            });
        adjacency
            .entry(relation.dst_path.clone())
            .or_default()
            .push(ProjectedGraphAdjacentRelation {
                direction_rank: 1,
                target_path: relation.src_path.clone(),
                relation_index,
            });
    }

    for entries in adjacency.values_mut() {
        entries.sort_by(|left, right| {
            let left_relation = &relations[left.relation_index];
            let right_relation = &relations[right.relation_index];
            projected_graph_relation_order_key(left_relation)
                .cmp(&projected_graph_relation_order_key(right_relation))
                .reverse()
                .then(left.direction_rank.cmp(&right.direction_rank))
                .then(left.target_path.cmp(&right.target_path))
        });
    }

    adjacency
}

fn projected_graph_relation_order_key(relation: &PathRelationProjection) -> (usize, &str, &str) {
    (
        relation.score_hint,
        relation.relation_kind.as_str(),
        relation.evidence_source.as_str(),
    )
}

fn path_surface_term_bonus(
    projection: Option<&PathSurfaceTermProjection>,
    query_context: &HybridPathWitnessQueryContext,
) -> (f32, Vec<String>) {
    let Some(projection) = projection else {
        return (0.0, Vec::new());
    };
    let weighted_overlap = query_context
        .query_overlap_terms
        .iter()
        .filter_map(|term| projection.term_weights.get(term))
        .map(|weight| *weight as u32)
        .sum::<u32>()
        .min(20);
    let exact_term_match = query_context.exact_terms.iter().any(|term| {
        projection
            .exact_terms
            .iter()
            .any(|candidate| candidate == term)
    });
    let bonus = weighted_overlap as f32 * 0.01 + if exact_term_match { 0.08 } else { 0.0 };
    if bonus == 0.0 {
        return (0.0, Vec::new());
    }

    let mut provenance_ids = vec![format!("projection:path_surface_term:{}", projection.path)];
    if exact_term_match {
        provenance_ids.push(format!(
            "projection:path_surface_term:exact:{}",
            projection.path
        ));
    }
    (bonus, provenance_ids)
}

fn coverage_row_relevant_relation_kind(relation_kind: &str) -> bool {
    relation_kind == "companion_surface"
}

fn live_path_witness_projections_for_repository(
    repository: &RepositoryCandidateUniverse,
) -> Arc<Vec<StoredPathWitnessProjection>> {
    Arc::new(
        repository
            .candidates
            .iter()
            .map(|candidate| StoredPathWitnessProjection::from_path(&candidate.relative_path))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repositories_with_the_same_id_do_not_drop_each_others_projections() {
        let service = ProjectionStoreService::new();
        let observe = |root: &str, scip_key: &str| {
            service.observe_scip_key("repo-001", root.as_ref(), scip_key.to_owned());
            service.capture_projection_cache_epoch()
        };

        let epoch = observe("/tmp/with-scip", "key-1");
        assert_eq!(observe("/tmp/without-scip", ""), epoch);
        assert_eq!(observe("/tmp/with-scip", "key-1"), epoch);
        assert_ne!(observe("/tmp/with-scip", "key-2"), epoch);
    }

    #[test]
    fn graph_positions_never_outlive_the_relations_they_point_into() {
        let relations = |targets: &[&str]| {
            let relation = |target: &&str| PathRelationProjection {
                src_path: "src/user.rs".to_owned(),
                dst_path: (*target).to_owned(),
                relation_kind: "symbol_reference".to_owned(),
                evidence_source: "scip".to_owned(),
                src_symbol_id: None,
                dst_symbol_id: None,
                src_family_bits: 0,
                dst_family_bits: 0,
                shared_terms: Vec::new(),
                score_hint: 120,
            };
            Some(Arc::new(targets.iter().map(relation).collect::<Vec<_>>()))
        };
        let targets = |graph: &ProjectedGraphRelations| {
            graph.adjacency_by_path["src/user.rs"]
                .iter()
                .map(|adjacent| graph.relations[adjacent.relation_index].dst_path.clone())
                .collect::<Vec<_>>()
        };
        let service = ProjectionStoreService::new();
        let repository = RepositoryCandidateUniverse {
            repository_id: "repo-001".to_owned(),
            storage_repository_id: "repo-001".to_owned(),
            root: "/tmp/repo-001".into(),
            snapshot_id: Some("snapshot-001".to_owned()),
            candidates: Vec::new(),
        };

        // While one query loads the rows, they are replaced and the caches are dropped.
        let running = service.load_projected_graph_relations(&repository, "snapshot-001", || {
            let old = relations(&["src/a.rs", "src/b.rs", "src/c.rs"]);
            service.invalidate_repository("repo-001");
            old
        });
        assert_eq!(targets(&running.expect("running query")).len(), 3);

        let next = service.load_projected_graph_relations(&repository, "snapshot-001", || {
            relations(&["src/d.rs"])
        });
        assert_eq!(targets(&next.expect("next query")), ["src/d.rs"]);
    }
}
