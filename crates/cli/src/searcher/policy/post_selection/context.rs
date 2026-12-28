//! Post-selection context and optional repair trace for guardrail transforms.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::super::super::HybridChannelHit;
use super::super::super::HybridRankedEvidence;
use super::super::super::intent::HybridRankingIntent;
use super::super::super::path_witness_projection::StoredPathFacts;
use super::super::super::query_terms::hybrid_query_exact_terms;
use super::super::trace::PolicyStage;
use super::super::{PolicyQueryContext, SelectionCandidate, SelectionPathFacts};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PostSelectionRuleMeta {
    pub(super) id: &'static str,
    pub(super) stage: PolicyStage,
}

pub(crate) struct PostSelectionContext<'a> {
    pub(super) intent: &'a HybridRankingIntent,
    pub(super) query_text: &'a str,
    pub(super) lexical_only_mode: bool,
    pub(super) exact_terms: Vec<String>,
    pub(super) selection_query_context: PolicyQueryContext,
    pub(super) limit: usize,
    pub(super) candidate_pool: &'a [HybridRankedEvidence],
    pub(super) witness_hits: &'a [HybridChannelHit],
    stored_path_facts: StoredPathFacts,
    path_facts: RefCell<HashMap<String, Rc<SelectionPathFacts>>>,
    trace: RefCell<Option<PostSelectionTrace>>,
}

impl<'a> PostSelectionContext<'a> {
    #[cfg(test)]
    pub(crate) fn new(
        intent: &'a HybridRankingIntent,
        query_text: &'a str,
        limit: usize,
        candidate_pool: &'a [HybridRankedEvidence],
        witness_hits: &'a [HybridChannelHit],
    ) -> Self {
        Self::new_with_mode(
            intent,
            query_text,
            false,
            limit,
            candidate_pool,
            witness_hits,
            StoredPathFacts::default(),
        )
    }

    pub(crate) fn new_with_mode(
        intent: &'a HybridRankingIntent,
        query_text: &'a str,
        lexical_only_mode: bool,
        limit: usize,
        candidate_pool: &'a [HybridRankedEvidence],
        witness_hits: &'a [HybridChannelHit],
        stored_path_facts: StoredPathFacts,
    ) -> Self {
        Self::with_trace(
            intent,
            query_text,
            lexical_only_mode,
            limit,
            candidate_pool,
            witness_hits,
            stored_path_facts,
            false,
        )
    }

    #[cfg(test)]
    pub(crate) fn new_with_trace(
        intent: &'a HybridRankingIntent,
        query_text: &'a str,
        limit: usize,
        candidate_pool: &'a [HybridRankedEvidence],
        witness_hits: &'a [HybridChannelHit],
    ) -> Self {
        Self::new_with_trace_mode(
            intent,
            query_text,
            false,
            limit,
            candidate_pool,
            witness_hits,
            StoredPathFacts::default(),
        )
    }

    pub(crate) fn new_with_trace_mode(
        intent: &'a HybridRankingIntent,
        query_text: &'a str,
        lexical_only_mode: bool,
        limit: usize,
        candidate_pool: &'a [HybridRankedEvidence],
        witness_hits: &'a [HybridChannelHit],
        stored_path_facts: StoredPathFacts,
    ) -> Self {
        Self::with_trace(
            intent,
            query_text,
            lexical_only_mode,
            limit,
            candidate_pool,
            witness_hits,
            stored_path_facts,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn with_trace(
        intent: &'a HybridRankingIntent,
        query_text: &'a str,
        lexical_only_mode: bool,
        limit: usize,
        candidate_pool: &'a [HybridRankedEvidence],
        witness_hits: &'a [HybridChannelHit],
        stored_path_facts: StoredPathFacts,
        capture_trace: bool,
    ) -> Self {
        Self {
            intent,
            query_text,
            lexical_only_mode,
            exact_terms: hybrid_query_exact_terms(query_text),
            selection_query_context: PolicyQueryContext::new(intent, query_text),
            limit,
            candidate_pool,
            witness_hits,
            stored_path_facts,
            path_facts: RefCell::default(),
            trace: RefCell::new(capture_trace.then(PostSelectionTrace::default)),
        }
    }

    /// Path facts, computed once per path for all guardrails of this query.
    pub(super) fn path_facts(&self, path: &str) -> Rc<SelectionPathFacts> {
        if let Some(facts) = self.path_facts.borrow().get(path) {
            return Rc::clone(facts);
        }
        let (intent, query_context) = (self.intent, &self.selection_query_context);
        let facts = Rc::new(match self.stored_path_facts.get(path) {
            Some(stored) => SelectionPathFacts::new(
                path,
                stored.path_facts().clone(),
                &stored.path_terms,
                intent,
                query_context,
            ),
            None => SelectionPathFacts::from_path(path, intent, query_context),
        });
        self.path_facts
            .borrow_mut()
            .insert(path.to_owned(), Rc::clone(&facts));
        facts
    }

    pub(super) fn selection_candidate<'e>(
        &self,
        entry: &'e HybridRankedEvidence,
    ) -> SelectionCandidate<'e> {
        SelectionCandidate::with_path_facts(
            entry,
            self.path_facts(&entry.document.path),
            self.intent,
            &self.selection_query_context,
        )
    }

    pub(super) fn record_repair(
        &self,
        meta: PostSelectionRuleMeta,
        action: PostSelectionRepairAction,
        candidate_path: &str,
        replaced_path: Option<String>,
    ) {
        let mut trace = self.trace.borrow_mut();
        if let Some(trace) = trace.as_mut() {
            trace.events.push(PostSelectionTraceEvent {
                rule_id: meta.id,
                rule_stage: meta.stage,
                action,
                candidate_path: candidate_path.to_owned(),
                replaced_path,
            });
        }
    }

    pub(crate) fn trace_snapshot(&self) -> Option<PostSelectionTrace> {
        self.trace.borrow().clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) enum PostSelectionRepairAction {
    Inserted,
    Replaced,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct PostSelectionTraceEvent {
    pub(crate) rule_id: &'static str,
    pub(crate) rule_stage: PolicyStage,
    pub(crate) action: PostSelectionRepairAction,
    pub(crate) candidate_path: String,
    pub(crate) replaced_path: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub(crate) struct PostSelectionTrace {
    pub(crate) events: Vec<PostSelectionTraceEvent>,
}
