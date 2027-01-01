//! Post-selection context and optional repair trace for guardrail transforms.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use super::super::super::HybridChannelHit;
use super::super::super::HybridRankedEvidence;
use super::super::super::intent::HybridRankingIntent;
use super::super::super::query_terms::hybrid_query_exact_terms;
use super::super::trace::PolicyStage;
use super::super::{
    PolicyQueryContext, QueryPathFacts, SelectionCandidate, SelectionFacts, SelectionPathFacts,
    SelectionRules,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PostSelectionRuleMeta {
    pub(super) id: &'static str,
    pub(super) stage: PolicyStage,
}

/// One query's candidate pools and cached scoring inputs. Coverage belongs to the
/// current match list and must not be cached across repairs.
pub(crate) struct PostSelectionContext<'a> {
    pub(super) intent: &'a HybridRankingIntent,
    pub(super) query_text: &'a str,
    pub(super) lexical_only_mode: bool,
    pub(super) exact_terms: Vec<String>,
    pub(super) selection_query_context: PolicyQueryContext,
    pub(super) limit: usize,
    pub(super) candidate_pool: &'a [HybridRankedEvidence],
    pub(super) witness_hits: &'a [HybridChannelHit],
    path_facts: Rc<QueryPathFacts>,
    selection_rules: OnceCell<SelectionRules>,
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
            Rc::default(),
        )
    }

    pub(crate) fn new_with_mode(
        intent: &'a HybridRankingIntent,
        query_text: &'a str,
        lexical_only_mode: bool,
        limit: usize,
        candidate_pool: &'a [HybridRankedEvidence],
        witness_hits: &'a [HybridChannelHit],
        path_facts: Rc<QueryPathFacts>,
    ) -> Self {
        Self::with_trace(
            intent,
            query_text,
            lexical_only_mode,
            limit,
            candidate_pool,
            witness_hits,
            path_facts,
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
            Rc::default(),
        )
    }

    pub(crate) fn new_with_trace_mode(
        intent: &'a HybridRankingIntent,
        query_text: &'a str,
        lexical_only_mode: bool,
        limit: usize,
        candidate_pool: &'a [HybridRankedEvidence],
        witness_hits: &'a [HybridChannelHit],
        path_facts: Rc<QueryPathFacts>,
    ) -> Self {
        Self::with_trace(
            intent,
            query_text,
            lexical_only_mode,
            limit,
            candidate_pool,
            witness_hits,
            path_facts,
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
        path_facts: Rc<QueryPathFacts>,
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
            path_facts,
            selection_rules: OnceCell::new(),
            trace: RefCell::new(capture_trace.then(PostSelectionTrace::default)),
        }
    }

    pub(super) fn path_facts(&self, path: &str) -> Rc<SelectionPathFacts> {
        self.path_facts
            .get(path, self.intent, &self.selection_query_context)
    }

    /// Only query facts affect rule pruning, so the first candidate can initialize the cache.
    pub(super) fn selection_rules(&self, facts: &SelectionFacts) -> &SelectionRules {
        self.selection_rules
            .get_or_init(|| SelectionRules::for_question(facts))
    }

    pub(super) fn is_cli_test_support(&self, path: &str) -> bool {
        self.path_facts(path).shared_path.is_cli_test_support
    }

    pub(super) fn is_plain_test_support(&self, path: &str) -> bool {
        let path_facts = self.path_facts(path);
        let facts = &path_facts.shared_path;
        facts.is_test_support && !facts.is_example_support && !facts.is_bench_support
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
    /// The candidate took another path's slot. A swap can leave both paths selected.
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

/// Guardrail promotions in execution order, not a replay of the final ranking.
/// Sorting the existing config or test slots does not emit events.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub(crate) struct PostSelectionTrace {
    pub(crate) events: Vec<PostSelectionTraceEvent>,
}
