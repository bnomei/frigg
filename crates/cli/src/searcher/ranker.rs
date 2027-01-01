//! Blends channel scores per anchor, then groups anchors by repository and path.
//! A document keeps one representative excerpt while other anchors contribute to its score.

use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::domain::{EvidenceAnchor, EvidenceChannel, FriggResult};

use super::{HybridChannelHit, HybridChannelWeights, HybridDocumentRef, HybridRankedEvidence};

struct HybridScoreAccumulator<'a> {
    excerpt: &'a Arc<str>,
    excerpt_channel_priority: usize,
    lexical_score: f32,
    witness_score: f32,
    graph_score: f32,
    semantic_score: f32,
    lexical_sources: Vec<&'a String>,
    witness_sources: Vec<&'a String>,
    graph_sources: Vec<&'a String>,
    semantic_sources: Vec<&'a String>,
}

type HybridScoresByAnchor<'a> =
    BTreeMap<(&'a HybridDocumentRef, &'a EvidenceAnchor), HybridScoreAccumulator<'a>>;

impl HybridScoreAccumulator<'_> {
    fn to_evidence(
        &self,
        (document, anchor): (&HybridDocumentRef, &EvidenceAnchor),
        blended_score: f32,
    ) -> HybridRankedEvidence {
        let owned = |sources: &[&String]| sources.iter().copied().cloned().collect();
        HybridRankedEvidence {
            document: document.clone(),
            anchor: anchor.clone(),
            excerpt: Arc::clone(self.excerpt),
            blended_score,
            lexical_score: self.lexical_score,
            witness_score: self.witness_score,
            graph_score: self.graph_score,
            semantic_score: self.semantic_score,
            lexical_sources: owned(&self.lexical_sources),
            witness_sources: owned(&self.witness_sources),
            graph_sources: owned(&self.graph_sources),
            semantic_sources: owned(&self.semantic_sources),
        }
    }
}

fn blended_lexical_family_score(lexical_score: f32, witness_score: f32) -> f32 {
    let lexical_score = lexical_score.clamp(0.0, 1.0);
    let witness_score = witness_score.clamp(0.0, 1.0);
    if witness_score <= 0.0 {
        lexical_score
    } else {
        (lexical_score * 0.7 + witness_score * 0.3).clamp(0.0, 1.0)
    }
}

fn excerpt_channel_priority(channel: EvidenceChannel) -> usize {
    match channel {
        EvidenceChannel::LexicalManifest => 4,
        EvidenceChannel::PathSurfaceWitness => 3,
        EvidenceChannel::GraphPrecise => 2,
        EvidenceChannel::Semantic => 1,
    }
}

/// Rank at most `limit` distinct repository paths without diversification or guardrails.
/// Pass path witnesses alongside text hits in `lexical_hits`: each input slice has its
/// own normalization maximum, while the hit's channel determines which score it updates.
/// A zero limit skips weight validation.
pub fn rank_hybrid_evidence(
    lexical_hits: &[HybridChannelHit],
    graph_hits: &[HybridChannelHit],
    semantic_hits: &[HybridChannelHit],
    weights: HybridChannelWeights,
    limit: usize,
) -> FriggResult<Vec<HybridRankedEvidence>> {
    if limit == 0 {
        return Ok(Vec::new());
    }

    let ranked_anchors = blend_hybrid_evidence(lexical_hits, graph_hits, semantic_hits, weights)?;
    Ok(group_hybrid_ranked_evidence(
        &ranked_anchors,
        weights,
        limit,
    ))
}

pub(super) fn rank_lexical_hybrid_hits(
    lexical_hits: &[HybridChannelHit],
    weights: HybridChannelWeights,
) -> FriggResult<Vec<HybridRankedEvidence>> {
    let weights = weights.validate()?;
    let mut by_anchor = HybridScoresByAnchor::new();
    apply_hybrid_channel_hits(&[lexical_hits], &mut by_anchor);

    let mut ranked = by_anchor
        .into_iter()
        .map(|(key, state)| {
            let blended_score =
                blended_lexical_family_score(state.lexical_score, state.witness_score)
                    * weights.lexical;
            state.to_evidence(key, blended_score)
        })
        .collect::<Vec<_>>();

    ranked.sort_by(|left, right| {
        right
            .blended_score
            .total_cmp(&left.blended_score)
            .then_with(|| right.lexical_score.total_cmp(&left.lexical_score))
            .then_with(|| right.witness_score.total_cmp(&left.witness_score))
            .then(left.document.cmp(&right.document))
            .then(left.anchor.cmp(&right.anchor))
            .then(left.excerpt.cmp(&right.excerpt))
    });

    Ok(ranked)
}

pub(super) fn blend_hybrid_evidence(
    lexical_hits: &[HybridChannelHit],
    graph_hits: &[HybridChannelHit],
    semantic_hits: &[HybridChannelHit],
    weights: HybridChannelWeights,
) -> FriggResult<Vec<HybridRankedEvidence>> {
    let ranked = blend_hybrid_anchors([lexical_hits, &[]], graph_hits, semantic_hits, weights)?;
    Ok(ranked.iter().map(RankedAnchor::to_evidence).collect())
}

/// Borrow candidate data until the bounded anchor pool needs owned evidence.
pub(super) struct RankedAnchor<'a> {
    pub(super) document: &'a HybridDocumentRef,
    anchor: &'a EvidenceAnchor,
    blended_score: f32,
    scores: HybridScoreAccumulator<'a>,
}

impl RankedAnchor<'_> {
    pub(super) fn to_evidence(&self) -> HybridRankedEvidence {
        self.scores
            .to_evidence((self.document, self.anchor), self.blended_score)
    }
}

/// Text hits and path witnesses share a normalization maximum and a channel weight.
/// Repeated hits at the same anchor contribute their strongest score per channel
/// but retain all distinct provenance IDs.
pub(super) fn blend_hybrid_anchors<'a>(
    lexical_hits: [&'a [HybridChannelHit]; 2],
    graph_hits: &'a [HybridChannelHit],
    semantic_hits: &'a [HybridChannelHit],
    weights: HybridChannelWeights,
) -> FriggResult<Vec<RankedAnchor<'a>>> {
    let weights = weights.validate()?;
    let mut by_anchor = HybridScoresByAnchor::new();

    apply_hybrid_channel_hits(&lexical_hits, &mut by_anchor);
    apply_hybrid_channel_hits(&[graph_hits], &mut by_anchor);
    apply_hybrid_channel_hits(&[semantic_hits], &mut by_anchor);

    let mut ranked = by_anchor
        .into_iter()
        .map(|(key, state)| {
            let blended_score =
                (blended_lexical_family_score(state.lexical_score, state.witness_score)
                    * weights.lexical)
                    + (state.graph_score * weights.graph)
                    + (state.semantic_score * weights.semantic);
            let (document, anchor) = key;
            RankedAnchor {
                document,
                anchor,
                blended_score,
                scores: state,
            }
        })
        .collect::<Vec<_>>();

    ranked.sort_by(|left, right| {
        let (left_scores, right_scores) = (&left.scores, &right.scores);
        right
            .blended_score
            .total_cmp(&left.blended_score)
            .then_with(|| {
                right_scores
                    .lexical_score
                    .total_cmp(&left_scores.lexical_score)
            })
            .then_with(|| {
                right_scores
                    .witness_score
                    .total_cmp(&left_scores.witness_score)
            })
            .then_with(|| right_scores.graph_score.total_cmp(&left_scores.graph_score))
            .then_with(|| {
                right_scores
                    .semantic_score
                    .total_cmp(&left_scores.semantic_score)
            })
            .then_with(|| left.document.cmp(right.document))
            .then_with(|| left.anchor.cmp(right.anchor))
    });

    Ok(ranked)
}

pub(super) fn group_hybrid_ranked_evidence(
    ranked_anchors: &[HybridRankedEvidence],
    weights: HybridChannelWeights,
    limit: usize,
) -> Vec<HybridRankedEvidence> {
    let mut grouped = group_all_hybrid_ranked_evidence(ranked_anchors, weights);
    grouped.truncate(limit);
    grouped
}

/// Feed anchors in rank order: the first sets the file's scores and later anchors
/// fill a diminishing share of the remaining gap to one. Choosing a more informative
/// excerpt never resets those accumulated scores.
pub(super) fn group_all_hybrid_ranked_evidence(
    ranked_anchors: &[HybridRankedEvidence],
    weights: HybridChannelWeights,
) -> Vec<HybridRankedEvidence> {
    #[derive(Clone)]
    struct GroupedEvidence {
        winner: HybridRankedEvidence,
        corroborating_anchor_count: usize,
    }

    // Anchors on a minified line share the excerpt; tokenize it once.
    let mut excerpt_tokens = FxHashMap::<*const str, usize>::default();
    let mut anchor_priority = |entry: &HybridRankedEvidence| {
        let token_count = *excerpt_tokens
            .entry(Arc::as_ptr(&entry.excerpt))
            .or_insert_with(|| representative_excerpt_token_count(&entry.excerpt));
        representative_anchor_priority(entry, token_count)
    };

    let mut grouped_by_document = BTreeMap::<(&str, &str), GroupedEvidence>::new();
    for anchor in ranked_anchors {
        let key = (
            anchor.document.repository_id.as_str(),
            anchor.document.path.as_str(),
        );
        match grouped_by_document.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(GroupedEvidence {
                    winner: anchor.clone(),
                    corroborating_anchor_count: 0,
                });
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let grouped = entry.get_mut();
                let corroborating_anchor_count = grouped.corroborating_anchor_count;
                let winner = &mut grouped.winner;
                let replace_representative = anchor_priority(anchor) > anchor_priority(winner);
                winner.lexical_score = corroborate_channel_score(
                    winner.lexical_score,
                    anchor.lexical_score,
                    corroborating_anchor_count,
                );
                winner.witness_score = corroborate_channel_score(
                    winner.witness_score,
                    anchor.witness_score,
                    corroborating_anchor_count,
                );
                winner.graph_score = corroborate_channel_score(
                    winner.graph_score,
                    anchor.graph_score,
                    corroborating_anchor_count,
                );
                winner.semantic_score = corroborate_channel_score(
                    winner.semantic_score,
                    anchor.semantic_score,
                    corroborating_anchor_count,
                );
                winner.blended_score =
                    (blended_lexical_family_score(winner.lexical_score, winner.witness_score)
                        * weights.lexical)
                        + (winner.graph_score * weights.graph)
                        + (winner.semantic_score * weights.semantic);
                for source in &anchor.lexical_sources {
                    insert_sorted_unique(&mut winner.lexical_sources, source.clone());
                }
                for source in &anchor.witness_sources {
                    insert_sorted_unique(&mut winner.witness_sources, source.clone());
                }
                for source in &anchor.graph_sources {
                    insert_sorted_unique(&mut winner.graph_sources, source.clone());
                }
                for source in &anchor.semantic_sources {
                    insert_sorted_unique(&mut winner.semantic_sources, source.clone());
                }
                if replace_representative {
                    winner.document = anchor.document.clone();
                    winner.anchor = anchor.anchor.clone();
                    winner.excerpt = Arc::clone(&anchor.excerpt);
                }
                grouped.corroborating_anchor_count =
                    grouped.corroborating_anchor_count.saturating_add(1);
            }
        }
    }

    let mut grouped = grouped_by_document
        .into_values()
        .map(|grouped| grouped.winner)
        .collect::<Vec<_>>();
    grouped.sort_by(|left, right| {
        right
            .blended_score
            .total_cmp(&left.blended_score)
            .then_with(|| right.lexical_score.total_cmp(&left.lexical_score))
            .then_with(|| right.witness_score.total_cmp(&left.witness_score))
            .then_with(|| right.graph_score.total_cmp(&left.graph_score))
            .then_with(|| right.semantic_score.total_cmp(&left.semantic_score))
            .then(left.document.cmp(&right.document))
            .then(left.anchor.cmp(&right.anchor))
            .then(left.excerpt.cmp(&right.excerpt))
    });
    grouped
}

fn representative_anchor_priority(
    entry: &HybridRankedEvidence,
    excerpt_token_count: usize,
) -> (usize, usize, i32, i32, i32) {
    let has_witness = entry.witness_score > 0.0;
    let has_lexical = entry.lexical_score > 0.0;
    let has_graph = entry.graph_score > 0.0;
    let has_semantic = entry.semantic_score > 0.0;

    let channel_tier = if has_lexical {
        4
    } else if has_witness {
        3
    } else if has_graph {
        2
    } else if has_semantic {
        1
    } else {
        0
    };
    let corroboration_tier = usize::from(has_witness || has_lexical || has_graph);
    let excerpt_len_tier = entry.excerpt.len() as i32;
    let lexical_family_tier =
        ((entry.lexical_score.max(entry.witness_score)).clamp(0.0, 1.0) * 1000.0).round() as i32;
    let graph_tier = (entry.graph_score.clamp(0.0, 1.0) * 1000.0).round() as i32;

    (
        corroboration_tier,
        excerpt_token_count,
        excerpt_len_tier,
        channel_tier,
        lexical_family_tier.max(graph_tier),
    )
}

fn representative_excerpt_token_count(excerpt: &str) -> usize {
    excerpt
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|token| token.len() >= 2)
        .count()
}

fn corroborate_channel_score(
    current: f32,
    supporting: f32,
    corroborating_anchor_count: usize,
) -> f32 {
    let current = current.clamp(0.0, 1.0);
    let supporting = supporting.clamp(0.0, 1.0);
    if supporting <= 0.0 {
        return current;
    }

    let corroboration_weight =
        (0.35_f32 / (corroborating_anchor_count as f32 + 1.0)).clamp(0.05, 0.35);
    (1.0 - ((1.0 - current) * (1.0 - supporting * corroboration_weight))).clamp(current, 1.0)
}

fn apply_hybrid_channel_hits<'a>(
    hits: &[&'a [HybridChannelHit]],
    by_anchor: &mut HybridScoresByAnchor<'a>,
) {
    let mut ordered_hits = hits.iter().copied().flatten().collect::<Vec<_>>();
    let max_raw_score = ordered_hits
        .iter()
        .map(|hit| hit.raw_score.max(0.0))
        .fold(0.0_f32, f32::max);
    ordered_hits.sort_by(|left, right| {
        left.document
            .cmp(&right.document)
            .then(left.anchor.cmp(&right.anchor))
            .then_with(|| right.raw_score.total_cmp(&left.raw_score))
            .then(left.provenance_ids.cmp(&right.provenance_ids))
            .then(left.excerpt.cmp(&right.excerpt))
    });

    for hit in ordered_hits {
        let normalized_score = normalize_channel_score(hit.raw_score, max_raw_score);
        let state = by_anchor
            .entry((&hit.document, &hit.anchor))
            .or_insert_with(|| HybridScoreAccumulator {
                excerpt: &hit.excerpt,
                excerpt_channel_priority: excerpt_channel_priority(hit.channel),
                lexical_score: 0.0,
                witness_score: 0.0,
                graph_score: 0.0,
                semantic_score: 0.0,
                lexical_sources: Vec::new(),
                witness_sources: Vec::new(),
                graph_sources: Vec::new(),
                semantic_sources: Vec::new(),
            });

        let hit_excerpt_priority = excerpt_channel_priority(hit.channel);
        if state.excerpt.is_empty()
            || hit_excerpt_priority > state.excerpt_channel_priority
            || (hit_excerpt_priority == state.excerpt_channel_priority
                && hit.excerpt != *state.excerpt
                && representative_excerpt_token_count(&hit.excerpt)
                    > representative_excerpt_token_count(state.excerpt))
        {
            state.excerpt = &hit.excerpt;
            state.excerpt_channel_priority = hit_excerpt_priority;
        }

        match hit.channel {
            EvidenceChannel::LexicalManifest => {
                if normalized_score > state.lexical_score {
                    state.lexical_score = normalized_score;
                }
                for provenance_id in &hit.provenance_ids {
                    insert_sorted_unique(&mut state.lexical_sources, provenance_id);
                }
            }
            EvidenceChannel::PathSurfaceWitness => {
                if normalized_score > state.witness_score {
                    state.witness_score = normalized_score;
                }
                for provenance_id in &hit.provenance_ids {
                    insert_sorted_unique(&mut state.witness_sources, provenance_id);
                }
            }
            EvidenceChannel::GraphPrecise => {
                if normalized_score > state.graph_score {
                    state.graph_score = normalized_score;
                }
                for provenance_id in &hit.provenance_ids {
                    insert_sorted_unique(&mut state.graph_sources, provenance_id);
                }
            }
            EvidenceChannel::Semantic => {
                if normalized_score > state.semantic_score {
                    state.semantic_score = normalized_score;
                }
                for provenance_id in &hit.provenance_ids {
                    insert_sorted_unique(&mut state.semantic_sources, provenance_id);
                }
            }
        }
    }
}

fn normalize_channel_score(raw_score: f32, max_raw_score: f32) -> f32 {
    if max_raw_score <= 0.0 {
        return 0.0;
    }

    (raw_score.max(0.0) / max_raw_score).clamp(0.0, 1.0)
}

fn insert_sorted_unique<T: Ord>(values: &mut Vec<T>, value: T) {
    match values.binary_search(&value) {
        Ok(_) => {}
        Err(index) => values.insert(index, value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        EvidenceAnchor, EvidenceAnchorKind, EvidenceChannel, EvidenceDocumentRef, EvidenceHit,
    };

    fn ranked_evidence(
        path: &str,
        line: usize,
        blended_score: f32,
        lexical_score: f32,
    ) -> HybridRankedEvidence {
        ranked_evidence_with_channels(path, line, blended_score, lexical_score, 0.0)
    }

    fn ranked_evidence_with_channels(
        path: &str,
        line: usize,
        blended_score: f32,
        lexical_score: f32,
        witness_score: f32,
    ) -> HybridRankedEvidence {
        HybridRankedEvidence {
            document: EvidenceDocumentRef {
                repository_id: "repo-001".to_owned(),
                path: path.to_owned(),
                line,
                column: 1,
            },
            anchor: EvidenceAnchor::new(EvidenceAnchorKind::TextSpan, line, 1, line, 24),
            excerpt: format!("{path}:{line}").into(),
            blended_score,
            lexical_score,
            witness_score,
            graph_score: 0.0,
            semantic_score: 0.0,
            lexical_sources: vec![format!("lexical:{path}:{line}")],
            witness_sources: if witness_score > 0.0 {
                vec![format!("witness:{path}:{line}")]
            } else {
                Vec::new()
            },
            graph_sources: Vec::new(),
            semantic_sources: Vec::new(),
        }
    }

    fn evidence_hit(
        path: &str,
        line: usize,
        channel: EvidenceChannel,
        raw_score: f32,
    ) -> EvidenceHit {
        EvidenceHit {
            channel,
            document: EvidenceDocumentRef {
                repository_id: "repo-001".to_owned(),
                path: path.to_owned(),
                line,
                column: 1,
            },
            anchor: EvidenceAnchor::new(EvidenceAnchorKind::TextSpan, line, 1, line, 24),
            raw_score,
            excerpt: format!("{path}:{line}").into(),
            provenance_ids: vec![format!("{}:{path}:{line}", channel.as_str())],
        }
    }

    #[test]
    fn hybrid_ranking_document_aggregation_promotes_corroborating_anchors_without_replacing_winner()
    {
        let corroborated = ranked_evidence("src/a.rs", 10, 0.68, 0.68);
        let corroborating = ranked_evidence("src/a.rs", 30, 0.65, 0.65);
        let competing = ranked_evidence("src/b.rs", 20, 0.72, 0.72);
        let weights = HybridChannelWeights {
            lexical: 1.0,
            graph: 0.0,
            semantic: 0.0,
        };

        let grouped = group_hybrid_ranked_evidence(
            &[
                competing.clone(),
                corroborated.clone(),
                corroborating.clone(),
            ],
            weights,
            10,
        );

        assert_eq!(grouped[0].document.path, "src/a.rs");
        assert_eq!(grouped[0].anchor.start_line, corroborated.anchor.start_line);
        assert!(
            grouped[0].blended_score > competing.blended_score,
            "corroborating anchors should be able to lift the winning document above a single-peak competitor: {grouped:?}"
        );
        assert_eq!(
            grouped[0].lexical_sources,
            vec![
                "lexical:src/a.rs:10".to_owned(),
                "lexical:src/a.rs:30".to_owned(),
            ]
        );
    }

    #[test]
    fn hybrid_ranking_routes_path_surface_witness_hits_into_witness_channel() {
        let weights = HybridChannelWeights {
            lexical: 1.0,
            graph: 0.0,
            semantic: 0.0,
        };
        let ranked = blend_hybrid_evidence(
            &[
                evidence_hit("src/server.rs", 12, EvidenceChannel::LexicalManifest, 0.8),
                evidence_hit(
                    "src/server.rs",
                    12,
                    EvidenceChannel::PathSurfaceWitness,
                    0.6,
                ),
            ],
            &[],
            &[],
            weights,
        )
        .expect("hybrid blend should succeed");

        assert_eq!(ranked.len(), 1);
        assert!(ranked[0].lexical_score > 0.0);
        assert!(ranked[0].witness_score > 0.0);
        assert_eq!(
            ranked[0].lexical_sources,
            vec!["lexical_manifest:src/server.rs:12".to_owned()]
        );
        assert_eq!(
            ranked[0].witness_sources,
            vec!["path_surface_witness:src/server.rs:12".to_owned()]
        );
    }

    #[test]
    fn hybrid_ranking_without_witness_hits_preserves_lexical_only_behavior() {
        let weights = HybridChannelWeights {
            lexical: 1.0,
            graph: 0.0,
            semantic: 0.0,
        };
        let lexical_only = rank_lexical_hybrid_hits(
            &[evidence_hit(
                "src/server.rs",
                12,
                EvidenceChannel::LexicalManifest,
                0.8,
            )],
            weights,
        )
        .expect("lexical ranking should succeed");
        let blended = blend_hybrid_evidence(
            &[evidence_hit(
                "src/server.rs",
                12,
                EvidenceChannel::LexicalManifest,
                0.8,
            )],
            &[],
            &[],
            weights,
        )
        .expect("hybrid blend should succeed");

        assert_eq!(blended.len(), 1);
        assert_eq!(blended[0].lexical_score, lexical_only[0].lexical_score);
        assert_eq!(blended[0].blended_score, lexical_only[0].blended_score);
        assert_eq!(blended[0].witness_score, 0.0);
        assert!(blended[0].witness_sources.is_empty());
    }

    #[test]
    fn hybrid_ranking_document_aggregation_corroborates_witness_channel() {
        let weights = HybridChannelWeights {
            lexical: 1.0,
            graph: 0.0,
            semantic: 0.0,
        };
        let corroborated = ranked_evidence_with_channels("src/a.rs", 10, 0.68, 0.60, 0.40);
        let corroborating = ranked_evidence_with_channels("src/a.rs", 30, 0.65, 0.55, 0.35);

        let grouped = group_hybrid_ranked_evidence(
            &[corroborated.clone(), corroborating.clone()],
            weights,
            10,
        );

        assert_eq!(grouped.len(), 1);
        assert!(grouped[0].witness_score > corroborated.witness_score);
        assert_eq!(
            grouped[0].witness_sources,
            vec![
                "witness:src/a.rs:10".to_owned(),
                "witness:src/a.rs:30".to_owned(),
            ]
        );
    }
}
