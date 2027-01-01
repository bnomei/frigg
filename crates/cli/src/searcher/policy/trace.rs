//! Serializable score transitions for path quality, path-witness recall, and selection.
//! Post-selection repairs share the stage labels but record paths rather than scores.

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
/// Stage label attached to each applied retrieval-policy rule.
pub(crate) enum PolicyStage {
    PathQuality,
    PathWitness,
    SelectionBase,
    SelectionContracts,
    SelectionNovelty,
    SelectionRuntimeWitness,
    SelectionRuntimeConfig,
    SelectionLaravelUi,
    SelectionTestWitness,
    SelectionNavigation,
    SelectionCiScriptsOps,
    SelectionEntrypoint,
    SelectionDiversification,
    SelectionTail,
    PostSelectionRuntime,
    PostSelectionMixedSupport,
    PostSelectionLaravel,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub(crate) enum PolicyEffect {
    Add(f32),
    Multiply(f32),
}

/// One applied effect with matching `all` and `any` leaves in declaration order.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub(crate) struct PolicyRuleTrace {
    pub rule_id: &'static str,
    pub stage: PolicyStage,
    pub predicate_ids: Vec<&'static str>,
    pub effect: PolicyEffect,
    pub before: f32,
    pub after: f32,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub(crate) struct PolicyTrace {
    pub rules: Vec<PolicyRuleTrace>,
}

/// An absent trace means tracing was disabled; an empty trace means no effect applied.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub(crate) struct PolicyEvaluation {
    pub score: f32,
    pub trace: Option<PolicyTrace>,
}
