//! Lexical and path-witness channel hit construction.
//!
//! Converts `TextMatch` rows into weighted `EvidenceHit` candidates for the ranker, including
//! excerpt alignment multipliers, path-quality scaling, and path-witness anchor selection.

use crate::domain::model::TextMatch;
use crate::domain::{EvidenceAnchor, EvidenceAnchorKind, EvidenceChannel, EvidenceHit};
use memchr::memchr_iter;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::sync::Arc;

use super::{
    HybridChannelHit, HybridDocumentRef, HybridRankingIntent, RepositoryCandidateUniverse,
    SearchCandidateUniverse, SearchExecutionOutput, SearchLexicalBackend,
    StoredPathWitnessProjection, hybrid_excerpt_has_build_flow_anchor,
    hybrid_excerpt_has_test_double_anchor, hybrid_identifier_tokens, hybrid_overlap_count,
    hybrid_path_overlap_tokens, hybrid_query_overlap_terms,
    policy::{
        PathWitnessFacts,
        hybrid_path_quality_multiplier_with_intent as policy_path_quality_multiplier_with_intent,
        hybrid_path_witness_recall_score_from_context,
    },
    query_terms::{hybrid_lowercase_identifier_tokens, hybrid_term_overlaps_any},
    sort_matches_deterministically, sort_search_diagnostics_deterministically,
};

#[cfg(test)]
pub(super) fn build_hybrid_lexical_hits(matches: &[TextMatch]) -> Vec<HybridChannelHit> {
    build_hybrid_lexical_hits_with_intent(matches, &HybridRankingIntent::default(), "")
}

#[cfg(test)]
pub(super) fn build_hybrid_lexical_hits_for_query(
    matches: &[TextMatch],
    query_text: &str,
) -> Vec<HybridChannelHit> {
    let intent = HybridRankingIntent::from_query(query_text);
    build_hybrid_lexical_hits_with_intent(matches, &intent, query_text)
}

#[derive(Debug, Clone)]
pub(super) struct HybridLexicalQueryFeatures {
    exact_terms: Vec<String>,
    overlap_terms: Vec<String>,
}

impl HybridLexicalQueryFeatures {
    pub(super) fn from_query_text(query_text: &str) -> Self {
        Self {
            exact_terms: super::hybrid_query_exact_terms(query_text),
            overlap_terms: hybrid_query_overlap_terms(query_text),
        }
    }

    pub(super) fn exact_terms(&self) -> &[String] {
        &self.exact_terms
    }

    pub(super) fn overlap_terms(&self) -> &[String] {
        &self.overlap_terms
    }
}

#[cfg(test)]
pub(super) fn build_hybrid_lexical_hits_with_intent(
    matches: &[TextMatch],
    intent: &HybridRankingIntent,
    query_text: &str,
) -> Vec<HybridChannelHit> {
    let query_features = HybridLexicalQueryFeatures::from_query_text(query_text);
    build_hybrid_lexical_hits_with_features(matches, intent, &query_features)
}

pub(super) fn build_hybrid_lexical_hits_with_features(
    matches: &[TextMatch],
    intent: &HybridRankingIntent,
    query_features: &HybridLexicalQueryFeatures,
) -> Vec<HybridChannelHit> {
    build_hybrid_hits_from_matches_with_intent(
        matches,
        intent,
        query_features,
        EvidenceChannel::LexicalManifest,
        EvidenceAnchorKind::TextSpan,
    )
}

pub(super) fn build_hybrid_path_witness_hits_with_intent(
    matches: &[TextMatch],
    intent: &HybridRankingIntent,
    query_text: &str,
) -> Vec<HybridChannelHit> {
    let query_features = HybridLexicalQueryFeatures::from_query_text(query_text);
    let mut hits = build_hybrid_hits_from_matches_with_intent(
        matches,
        intent,
        &query_features,
        EvidenceChannel::PathSurfaceWitness,
        EvidenceAnchorKind::PathWitness,
    );
    for (hit, found) in hits.iter_mut().zip(matches.iter()) {
        hit.provenance_ids = vec![format!(
            "path_witness:{}:{}:{}",
            hit.document.path, hit.document.line, hit.document.column
        )];
        if let Some(score_hint_millis) = found.witness_score_hint_millis {
            hit.raw_score = score_hint_millis as f32 / 1000.0;
        }
        if let Some(extra_provenance_ids) = &found.witness_provenance_ids {
            hit.provenance_ids
                .extend(extra_provenance_ids.iter().cloned());
            hit.provenance_ids.sort();
            hit.provenance_ids.dedup();
        }
    }
    hits
}

fn build_hybrid_hits_from_matches_with_intent(
    matches: &[TextMatch],
    intent: &HybridRankingIntent,
    query_features: &HybridLexicalQueryFeatures,
    channel: EvidenceChannel,
    anchor_kind: EvidenceAnchorKind,
) -> Vec<EvidenceHit> {
    let mut frequency_by_document = BTreeMap::<(&str, &str), f32>::new();
    for found in matches {
        *frequency_by_document
            .entry((&found.repository_id, &found.path))
            .or_insert(0.0) += 1.0;
    }
    // A file can have hundreds of matches, and the rating of its path is the same for all of them.
    let mut path_quality = HashMap::<&str, f32>::new();
    // The rows of one line share its excerpt, and a minified line can be megabytes long with thousands
    // of matches.
    let mut excerpt_alignment = HashMap::<*const str, f32>::new();

    matches
        .iter()
        .map(|found| {
            let score_hint = found
                .witness_score_hint_millis
                .filter(|_| matches!(channel, EvidenceChannel::PathSurfaceWitness));
            let raw_score = match score_hint {
                Some(millis) => millis as f32 / 1000.0,
                None => {
                    let frequency =
                        frequency_by_document[&(found.repository_id.as_str(), found.path.as_str())];
                    let quality = *path_quality.entry(&found.path).or_insert_with(|| {
                        hybrid_path_quality_multiplier_with_intent(&found.path, intent)
                    });
                    let alignment = *excerpt_alignment
                        .entry(Arc::as_ptr(&found.excerpt))
                        .or_insert_with(|| {
                            hybrid_excerpt_alignment_multiplier(
                                &found.excerpt,
                                intent,
                                query_features,
                            )
                        });
                    frequency.sqrt() * quality * alignment
                }
            };
            let anchor = EvidenceAnchor::new(
                anchor_kind,
                found.line,
                found.column,
                found.line,
                found.column,
            );
            let anchor = match anchor_kind {
                EvidenceAnchorKind::PathWitness => anchor.with_detail(found.path.clone()),
                _ => anchor,
            };
            HybridChannelHit {
                channel,
                document: HybridDocumentRef {
                    repository_id: found.repository_id.clone(),
                    path: found.path.clone(),
                    line: found.line,
                    column: found.column,
                },
                anchor,
                raw_score,
                excerpt: found.excerpt.clone(),
                provenance_ids: vec![format!(
                    "text:{}:{}:{}",
                    found.path, found.line, found.column
                )],
            }
        })
        .collect()
}

fn hybrid_excerpt_alignment_multiplier(
    excerpt: &str,
    intent: &HybridRankingIntent,
    query_features: &HybridLexicalQueryFeatures,
) -> f32 {
    let query_terms = query_features.overlap_terms();
    if query_terms.is_empty() {
        return 1.0;
    }

    let excerpt_terms = hybrid_identifier_tokens(excerpt);
    let overlap = hybrid_overlap_count(&excerpt_terms, query_terms);
    let mut multiplier = match overlap {
        0 => 1.0,
        1 => 1.05,
        2 => 1.14,
        _ => 1.24,
    };
    if hybrid_excerpt_has_exact_identifier_anchor_with_terms(excerpt, query_features.exact_terms())
    {
        multiplier *= 1.18;
    }

    if intent.wants_entrypoint_build_flow {
        if hybrid_excerpt_has_build_flow_anchor(excerpt, query_terms) {
            multiplier *= 1.24;
        }
        if hybrid_excerpt_has_test_double_anchor(excerpt) {
            multiplier *= 0.72;
        }
    }

    multiplier
}

fn hybrid_excerpt_has_exact_identifier_anchor_with_terms(
    excerpt: &str,
    exact_terms: &[String],
) -> bool {
    let normalized = excerpt.trim().to_ascii_lowercase();
    exact_terms
        .iter()
        .filter(|term| term.contains('_') || term.len() >= 16)
        .any(|term| normalized.contains(term))
}

pub(super) fn hybrid_path_quality_multiplier_with_intent(
    path: &str,
    intent: &HybridRankingIntent,
) -> f32 {
    policy_path_quality_multiplier_with_intent(path, intent)
}

pub(super) use super::policy::PolicyQueryContext as HybridPathWitnessQueryContext;

fn score_path_witness_anchor_line(
    line: &str,
    path_terms: &[String],
    query_context: &HybridPathWitnessQueryContext,
    normalized_line: &mut String,
) -> usize {
    normalized_line.clear();
    normalized_line.push_str(line);
    normalized_line.make_ascii_lowercase();
    let mut score = 0;
    for term in hybrid_lowercase_identifier_tokens(normalized_line) {
        if hybrid_term_overlaps_any(term, &query_context.query_overlap_terms) {
            score += 4;
        }
        if hybrid_term_overlaps_any(term, path_terms) {
            score += 2;
        }
    }
    if query_context
        .exact_terms
        .iter()
        .any(|term: &String| normalized_line.contains(term.as_str()))
    {
        score += 8;
    }

    score
}

fn max_path_witness_anchor_score(
    path_terms: &[String],
    query_context: &HybridPathWitnessQueryContext,
) -> usize {
    query_context.query_overlap_terms.len().saturating_mul(4)
        + path_terms.len().saturating_mul(2)
        + if query_context.exact_terms.is_empty() {
            0
        } else {
            8
        }
}

pub(super) fn best_path_witness_anchor_in_file(
    path: &str,
    file_path: &Path,
    query_context: &HybridPathWitnessQueryContext,
) -> Option<(usize, String)> {
    let bytes = fs::read(file_path).ok()?;
    best_path_witness_anchor_in_bytes(path, &bytes, query_context)
}

fn best_path_witness_anchor_in_bytes(
    path: &str,
    bytes: &[u8],
    query_context: &HybridPathWitnessQueryContext,
) -> Option<(usize, String)> {
    let scrubbed = if super::content_scrub::should_scrub_leading_markdown_comment(path) {
        std::str::from_utf8(bytes)
            .ok()
            .map(|content| super::content_scrub::scrub_search_content(path, content).into_owned())
    } else {
        None
    };
    let bytes: &[u8] = scrubbed.as_deref().map(str::as_bytes).unwrap_or(bytes);

    let path_terms = hybrid_path_overlap_tokens(path);
    let max_score = max_path_witness_anchor_score(&path_terms, query_context);
    let mut first_non_empty: Option<(usize, String)> = None;
    let mut best_excerpt: Option<(usize, String)> = None;
    let mut best_score = 0usize;
    let mut normalized_line = String::new();
    let _ = for_each_trimmed_utf8_line(bytes, |line_number, line| {
        if line.is_empty() {
            return true;
        }
        if first_non_empty.is_none() {
            first_non_empty = Some((line_number, line.to_owned()));
        }

        let score =
            score_path_witness_anchor_line(line, &path_terms, query_context, &mut normalized_line);
        if score > best_score {
            best_score = score;
            best_excerpt = Some((line_number, line.to_owned()));
            if best_score >= max_score {
                return false;
            }
        }
        true
    });

    best_excerpt.or(first_non_empty)
}

#[cfg(test)]
fn best_path_witness_anchor_in_reader<R: std::io::Read>(
    path: &str,
    mut reader: R,
    query_context: &HybridPathWitnessQueryContext,
) -> Option<(usize, String)> {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).ok()?;
    best_path_witness_anchor_in_bytes(path, &bytes, query_context)
}

fn for_each_trimmed_utf8_line<F>(bytes: &[u8], mut visit: F) -> Option<()>
where
    F: FnMut(usize, &str) -> bool,
{
    let mut line_start = 0usize;
    let mut line_number = 0usize;

    for newline_index in memchr_iter(b'\n', bytes) {
        line_number = line_number.saturating_add(1);
        let mut line_bytes = &bytes[line_start..newline_index];
        if line_bytes.ends_with(b"\r") {
            line_bytes = &line_bytes[..line_bytes.len().saturating_sub(1)];
        }
        let line = std::str::from_utf8(line_bytes).ok()?.trim();
        if !visit(line_number, line) {
            return Some(());
        }
        line_start = newline_index.saturating_add(1);
    }

    if line_start < bytes.len() {
        line_number = line_number.saturating_add(1);
        let line = std::str::from_utf8(&bytes[line_start..]).ok()?.trim();
        let _ = visit(line_number, line);
    }

    Some(())
}

pub(super) fn hybrid_path_witness_recall_score(
    path: &str,
    intent: &HybridRankingIntent,
    query_context: &HybridPathWitnessQueryContext,
) -> Option<f32> {
    let projection = StoredPathWitnessProjection::from_path(path);
    hybrid_path_witness_recall_score_for_projection(path, &projection, intent, query_context)
}

pub(super) fn hybrid_path_witness_recall_score_for_projection(
    path: &str,
    projection: &StoredPathWitnessProjection,
    intent: &HybridRankingIntent,
    query_context: &HybridPathWitnessQueryContext,
) -> Option<f32> {
    if !intent.wants_path_witness_recall() {
        return None;
    }

    let ctx = PathWitnessFacts::from_projection(path, projection, intent, query_context);

    hybrid_path_witness_recall_score_from_context(&ctx)
}

pub(super) fn merge_hybrid_lexical_search_output(
    base: &mut SearchExecutionOutput,
    supplement: SearchExecutionOutput,
    limit: usize,
) {
    let merged_backend = match (base.lexical_backend, supplement.lexical_backend) {
        (Some(left), Some(right)) if left == right => Some(left),
        (Some(_), Some(_)) => Some(SearchLexicalBackend::Mixed),
        (Some(left), None) => Some(left),
        (None, Some(right)) => Some(right),
        (None, None) => None,
    };
    let merged_backend_note = match (
        base.lexical_backend_note.as_deref(),
        supplement.lexical_backend_note.as_deref(),
    ) {
        (Some(left), Some(right)) if left == right => Some(left.to_owned()),
        (Some(left), Some(right)) => Some(format!("{left}; {right}")),
        (Some(left), None) => Some(left.to_owned()),
        (None, Some(right)) => Some(right.to_owned()),
        (None, None) => None,
    };
    let mut merged_by_key: BTreeMap<(String, String, usize, usize, Arc<str>), TextMatch> =
        BTreeMap::new();
    for found in std::mem::take(&mut base.matches) {
        merged_by_key.insert(
            (
                found.repository_id.clone(),
                found.path.clone(),
                found.line,
                found.column,
                found.excerpt.clone(),
            ),
            found,
        );
    }
    for found in supplement.matches {
        merged_by_key
            .entry((
                found.repository_id.clone(),
                found.path.clone(),
                found.line,
                found.column,
                found.excerpt.clone(),
            ))
            .or_insert(found);
    }

    base.matches = merged_by_key.into_values().collect::<Vec<_>>();
    sort_matches_deterministically(&mut base.matches);
    base.matches.truncate(limit);
    base.total_matches = base
        .total_matches
        .saturating_add(supplement.total_matches)
        .max(base.matches.len());
    for (file, summary) in supplement.file_matches {
        let merged = base.file_matches.entry(file).or_default();
        merged.count = merged.count.saturating_add(summary.count);
        merged.retained.extend(summary.retained);
        merged.retained.sort();
        merged.retained.truncate(limit);
    }

    base.diagnostics
        .entries
        .extend(supplement.diagnostics.entries);
    sort_search_diagnostics_deterministically(&mut base.diagnostics.entries);
    base.diagnostics.entries.dedup();
    base.lexical_backend = merged_backend;
    base.lexical_backend_note = merged_backend_note;
}

pub(super) fn candidate_universe_delta(
    full: &SearchCandidateUniverse,
    already_scanned: &SearchCandidateUniverse,
) -> Option<SearchCandidateUniverse> {
    let mut repositories = Vec::with_capacity(full.repositories.len());
    for repository in &full.repositories {
        let Some(scanned_repository) = already_scanned
            .repositories
            .iter()
            .find(|candidate| candidate.repository_id == repository.repository_id)
        else {
            repositories.push(repository.clone());
            continue;
        };

        let scanned_paths = scanned_repository
            .candidates
            .iter()
            .map(|candidate| candidate.relative_path.as_str())
            .collect::<BTreeSet<_>>();
        let candidates = repository
            .candidates
            .iter()
            .filter(|candidate| !scanned_paths.contains(candidate.relative_path.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            continue;
        }

        repositories.push(RepositoryCandidateUniverse {
            repository_id: repository.repository_id.clone(),
            storage_repository_id: repository.storage_repository_id.clone(),
            root: repository.root.clone(),
            snapshot_id: repository.snapshot_id.clone(),
            changed_files: Arc::clone(&repository.changed_files),
            candidates,
        });
    }

    if repositories.is_empty() {
        return None;
    }

    Some(SearchCandidateUniverse {
        repositories,
        diagnostics: full.diagnostics.clone(),
    })
}

pub(super) fn semantic_excerpt(content_text: &str, fallback_path: &str) -> String {
    content_text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| fallback_path.to_owned())
}

pub(super) fn hybrid_path_has_exact_stem_match(path: &str, exact_terms: &[String]) -> bool {
    super::query_terms::hybrid_path_has_exact_stem_match(path, exact_terms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn witness_anchor_reader_keeps_best_matching_line() {
        let query_context = HybridPathWitnessQueryContext::from_query_text("build flow entrypoint");
        let source = Cursor::new(
            "\nplain header\nsetup unrelated values\nbuild entrypoint wires workflow\n",
        );

        let anchor = best_path_witness_anchor_in_reader("scripts/build.rs", source, &query_context);

        assert_eq!(
            anchor,
            Some((4, "build entrypoint wires workflow".to_owned()))
        );
    }

    #[test]
    fn witness_anchor_reader_falls_back_to_first_non_empty_line() {
        let query_context = HybridPathWitnessQueryContext::from_query_text("jobs listeners queue");
        let source = Cursor::new("\nheader line\nanother unrelated value\n");

        let anchor =
            best_path_witness_anchor_in_reader("guides/overview.md", source, &query_context);

        assert_eq!(anchor, Some((2, "header line".to_owned())));
    }

    #[test]
    fn witness_anchor_scrubs_leading_markdown_html_comment() {
        let query_context = HybridPathWitnessQueryContext::from_query_text("project overview");
        let source = Cursor::new("<!-- frigg-internal: hidden note -->\n# Project\n");

        let anchor = best_path_witness_anchor_in_reader("README.md", source, &query_context);

        let (line, excerpt) = anchor.expect("anchor should resolve");
        assert!(
            !excerpt.contains("frigg-internal"),
            "leading markdown comment must be scrubbed, got: {excerpt}"
        );
        assert_eq!((line, excerpt.as_str()), (2, "# Project"));
    }

    #[test]
    fn witness_anchor_does_not_scrub_non_markdown_leading_comment() {
        let query_context = HybridPathWitnessQueryContext::from_query_text("project overview");
        let source = Cursor::new("<!-- not markdown -->\nbody\n");

        let anchor = best_path_witness_anchor_in_reader("notes.txt", source, &query_context);

        assert_eq!(anchor, Some((1, "<!-- not markdown -->".to_owned())));
    }

    #[test]
    fn path_witness_hits_preserve_score_hints_and_overlay_provenance() {
        let hits = build_hybrid_path_witness_hits_with_intent(
            &[TextMatch {
                match_id: None,
                target_ref: None,
                repository_id: "repo-001".to_owned(),
                path: "tests/unit/user_service_test.rs".to_owned(),
                line: 7,
                column: 1,
                excerpt: "fn user_service_test() {}".into(),
                witness_score_hint_millis: Some(4_200),
                witness_provenance_ids: Some(vec![
                    "overlay:test_subject:tests/unit/user_service_test.rs->src/user_service.rs"
                        .to_owned(),
                ]),
            }],
            &HybridRankingIntent::from_query("user service tests"),
            "user service tests",
        );

        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].raw_score, 4.2);
        assert!(
            hits[0]
                .provenance_ids
                .iter()
                .any(|id| id == "path_witness:tests/unit/user_service_test.rs:7:1")
        );
        assert!(hits[0].provenance_ids.iter().any(|id| {
            id == "overlay:test_subject:tests/unit/user_service_test.rs->src/user_service.rs"
        }));
    }

    #[test]
    fn hybrid_lexical_query_features_share_exact_and_overlap_terms() {
        let features = HybridLexicalQueryFeatures::from_query_text("runtime_helper runtime");

        assert_eq!(
            features.exact_terms(),
            &["runtime_helper".to_owned(), "runtime".to_owned(),]
        );
        assert!(
            features.overlap_terms().iter().any(|term| term == "helper"),
            "overlap terms should retain identifier splits for reuse"
        );
        assert!(
            features
                .overlap_terms()
                .iter()
                .any(|term| term == "runtime_helper"),
            "overlap terms should retain the original query token"
        );
    }
}
