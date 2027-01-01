//! Declarative retrieval-policy DSL: predicate leaves compose `all`/`any`/`none` gates, and
//! score rules bind predicates to kernel effects at a [`PolicyStage`].

use super::kernel::PolicyProgram;
use super::trace::{PolicyEffect, PolicyStage};

pub(crate) type PredicateFn<Ctx> = fn(&Ctx) -> bool;
pub(crate) type RuleFn<Ctx> = fn(&Ctx) -> Option<PolicyEffect>;

/// A named, deterministic test. Tracing can evaluate it again on the same facts.
#[derive(Clone, Copy)]
pub(crate) struct PredicateLeaf<Ctx: 'static> {
    pub id: &'static str,
    pub eval: PredicateFn<Ctx>,
    /// True only when the query alone determines the result for every candidate and round.
    pub of_question: bool,
}

impl<Ctx: 'static> PredicateLeaf<Ctx> {
    pub(crate) const fn new(id: &'static str, eval: PredicateFn<Ctx>) -> Self {
        Self {
            id,
            eval,
            of_question: false,
        }
    }

    pub(crate) const fn of_question(id: &'static str, eval: PredicateFn<Ctx>) -> Self {
        Self {
            id,
            eval,
            of_question: true,
        }
    }
}

/// Every `all` leaf must match and no `none` leaf may match. An empty `any` group
/// imposes no constraint; otherwise at least one of its leaves must match.
#[derive(Clone, Copy)]
pub(crate) struct Predicate<Ctx: 'static> {
    pub all: &'static [PredicateLeaf<Ctx>],
    pub any: &'static [PredicateLeaf<Ctx>],
    pub none: &'static [PredicateLeaf<Ctx>],
}

impl<Ctx: 'static> Predicate<Ctx> {
    pub(crate) const ALWAYS: Self = Self {
        all: &[],
        any: &[],
        none: &[],
    };

    pub(crate) const fn new(
        all: &'static [PredicateLeaf<Ctx>],
        any: &'static [PredicateLeaf<Ctx>],
        none: &'static [PredicateLeaf<Ctx>],
    ) -> Self {
        Self { all, any, none }
    }

    pub(crate) const fn all(all: &'static [PredicateLeaf<Ctx>]) -> Self {
        Self::new(all, &[], &[])
    }

    pub(crate) const fn any(any: &'static [PredicateLeaf<Ctx>]) -> Self {
        Self::new(&[], any, &[])
    }
}

/// A matching predicate permits evaluation. Returning `None` leaves both score and trace unchanged.
#[derive(Clone, Copy)]
pub(crate) struct ScoreRule<Ctx: 'static> {
    pub id: &'static str,
    pub stage: PolicyStage,
    pub when: Predicate<Ctx>,
    pub eval: RuleFn<Ctx>,
}

impl<Ctx: 'static> ScoreRule<Ctx> {
    pub(crate) const fn when(
        id: &'static str,
        stage: PolicyStage,
        when: Predicate<Ctx>,
        eval: RuleFn<Ctx>,
    ) -> Self {
        Self {
            id,
            stage,
            when,
            eval,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ScoreRuleSet<Ctx: 'static> {
    pub rules: &'static [ScoreRule<Ctx>],
}

impl<Ctx: 'static> ScoreRuleSet<Ctx> {
    pub(crate) const fn new(rules: &'static [ScoreRule<Ctx>]) -> Self {
        Self { rules }
    }
}

/// Traces name matching `all` and `any` leaves, not absent exclusions.
fn matched_predicate_ids<Ctx: 'static>(ctx: &Ctx, predicate: &Predicate<Ctx>) -> Vec<&'static str> {
    predicate
        .all
        .iter()
        .chain(predicate.any)
        .filter(|leaf| (leaf.eval)(ctx))
        .map(|leaf| leaf.id)
        .collect()
}

pub(crate) fn predicate_matches<Ctx: 'static>(ctx: &Ctx, predicate: &Predicate<Ctx>) -> bool {
    predicate.all.iter().all(|leaf| (leaf.eval)(ctx))
        && (predicate.any.is_empty() || predicate.any.iter().any(|leaf| (leaf.eval)(ctx)))
        && !predicate.none.iter().any(|leaf| (leaf.eval)(ctx))
}

/// Candidate-independent pruning preserves the declaration order of surviving rules.
pub(crate) struct QuestionRules<Ctx: 'static> {
    rules: Vec<&'static ScoreRule<Ctx>>,
}

impl<Ctx: 'static> QuestionRules<Ctx> {
    /// Any candidate can supply `ctx`: pruning evaluates only query-dependent leaves.
    pub(crate) fn new(ctx: &Ctx, rule_sets: &[ScoreRuleSet<Ctx>]) -> Self {
        let holds = |leaf: &PredicateLeaf<Ctx>| leaf.of_question && (leaf.eval)(ctx);
        let fails = |leaf: &PredicateLeaf<Ctx>| leaf.of_question && !(leaf.eval)(ctx);
        let rules = rule_sets
            .iter()
            .flat_map(|rule_set| rule_set.rules)
            .filter(|rule| {
                let when = &rule.when;
                // A candidate-dependent alternative keeps an `any` gate open until scoring.
                !when.all.iter().any(fails)
                    && (when.any.is_empty() || !when.any.iter().all(fails))
                    && !when.none.iter().any(holds)
            })
            .collect();
        Self { rules }
    }

    pub(crate) fn apply(&self, program: &mut PolicyProgram, ctx: &Ctx) {
        for rule in &self.rules {
            apply_score_rule(program, ctx, rule);
        }
    }
}

fn apply_score_rule<Ctx: 'static>(
    program: &mut PolicyProgram,
    ctx: &Ctx,
    rule: &ScoreRule<Ctx>,
) -> bool {
    if !predicate_matches(ctx, &rule.when) {
        return false;
    }
    let Some(effect) = (rule.eval)(ctx) else {
        return false;
    };
    program.apply_effect(rule.id, rule.stage, effect, || {
        matched_predicate_ids(ctx, &rule.when)
    });
    true
}

/// Apply score rules in order; returns whether any rule matched and applied an effect.
pub(crate) fn apply_score_rules<Ctx: 'static>(
    program: &mut PolicyProgram,
    ctx: &Ctx,
    rules: &[ScoreRule<Ctx>],
) -> bool {
    let mut applied = false;
    for rule in rules {
        applied |= apply_score_rule(program, ctx, rule);
    }
    applied
}

pub(crate) fn apply_score_rule_sets<Ctx: 'static>(
    program: &mut PolicyProgram,
    ctx: &Ctx,
    rule_sets: &[ScoreRuleSet<Ctx>],
) -> bool {
    let mut applied = false;
    for rule_set in rule_sets {
        applied |= apply_score_rules(program, ctx, rule_set.rules);
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    struct TestCtx {
        enabled: bool,
        multiplier: f32,
    }

    fn gate(ctx: &TestCtx) -> bool {
        ctx.enabled
    }

    const TEST_ENABLED: PredicateLeaf<TestCtx> = PredicateLeaf::new("test.enabled", gate);
    const TEST_GATE: PredicateLeaf<TestCtx> = PredicateLeaf::new("test.gate", gate);
    const TEST_ENABLED_PREDICATES: &[PredicateLeaf<TestCtx>] = &[TEST_ENABLED];
    const TEST_GATE_PREDICATES: &[PredicateLeaf<TestCtx>] = &[TEST_GATE];

    fn add_rule(ctx: &TestCtx) -> Option<PolicyEffect> {
        ctx.enabled.then_some(PolicyEffect::Add(2.0))
    }

    fn mul_rule(ctx: &TestCtx) -> Option<PolicyEffect> {
        ctx.enabled
            .then_some(PolicyEffect::Multiply(ctx.multiplier))
    }

    #[test]
    fn policy_rules_apply_in_declared_order() {
        let ctx = TestCtx {
            enabled: true,
            multiplier: 3.0,
        };
        let rules = &[
            ScoreRule::when(
                "test.add",
                PolicyStage::PathQuality,
                Predicate::all(TEST_ENABLED_PREDICATES),
                add_rule,
            ),
            ScoreRule::when(
                "test.mul",
                PolicyStage::PathQuality,
                Predicate::ALWAYS,
                mul_rule,
            ),
        ];
        let mut program = PolicyProgram::with_trace(1.0);
        apply_score_rules(&mut program, &ctx, rules);
        let evaluation = program.finish();
        let trace = evaluation.trace.expect("trace");
        assert_eq!(evaluation.score, 9.0);
        assert_eq!(trace.rules[0].predicate_ids, vec!["test.enabled"]);
        assert!(trace.rules[1].predicate_ids.is_empty());
    }

    #[test]
    fn policy_rules_predicates_are_deterministic() {
        let predicate = Predicate::all(TEST_GATE_PREDICATES);
        assert!(predicate_matches(
            &TestCtx {
                enabled: true,
                multiplier: 1.0,
            },
            &predicate,
        ));
        assert!(!predicate_matches(
            &TestCtx {
                enabled: false,
                multiplier: 1.0,
            },
            &predicate,
        ));
    }
}
