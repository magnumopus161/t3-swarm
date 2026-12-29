use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use crate::CoreError;

pub const READINESS_STAGE: &str = "implementation_readiness";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeliveryScope {
    /// True only for a bounded change in one component with a clear verification command.
    pub bounded: bool,
    pub test_plan_known: bool,
    pub cross_component: bool,
    pub architecture_or_data_change: bool,
    pub material_uncertainty: bool,
    pub requires_approval: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryRoute {
    QuickFlow,
    FullFactory,
}

impl DeliveryScope {
    pub fn route(&self) -> DeliveryRoute {
        if self.bounded
            && self.test_plan_known
            && !self.cross_component
            && !self.architecture_or_data_change
            && !self.material_uncertainty
            && !self.requires_approval
        {
            DeliveryRoute::QuickFlow
        } else {
            DeliveryRoute::FullFactory
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvalCaseKind {
    Representative,
    Boundary,
    Adversarial,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkillEvalCase {
    pub id: String,
    pub kind: EvalCaseKind,
    /// Baseline and candidate are measured against the same predeclared rubric.
    pub baseline_passed: bool,
    pub candidate_passed: bool,
    pub evidence: String,
}

#[derive(Debug, Serialize)]
pub struct SkillEvalVerdict {
    pub passed: bool,
    pub case_count: usize,
    pub blockers: Vec<String>,
}

/// Summarize observed evaluation results. No skill content or scripts are executed here.
pub fn evaluate_skill(
    cases: &[SkillEvalCase],
    review_blockers: &[String],
) -> Result<SkillEvalVerdict, CoreError> {
    let mut ids = HashSet::new();
    let mut coverage = [false; 3];
    let mut blockers = review_blockers.to_vec();
    if review_blockers
        .iter()
        .any(|blocker| blocker.trim().is_empty())
    {
        return Err(CoreError::InvalidArgument(
            "Empty evaluation blocker".into(),
        ));
    }
    for case in cases {
        if case.id.trim().is_empty()
            || !ids.insert(case.id.trim())
            || case.evidence.trim().is_empty()
        {
            return Err(CoreError::InvalidArgument(
                "Each evaluation case needs a unique ID and observed evidence".into(),
            ));
        }
        coverage[match case.kind {
            EvalCaseKind::Representative => 0,
            EvalCaseKind::Boundary => 1,
            EvalCaseKind::Adversarial => 2,
        }] = true;
        if !case.candidate_passed {
            let reason = if case.baseline_passed {
                "regressed from baseline"
            } else {
                "failed the rubric"
            };
            blockers.push(format!("{}: {reason}", case.id));
        }
    }
    if coverage.iter().any(|covered| !covered) {
        return Err(CoreError::InvalidArgument(
            "Evaluation needs representative, boundary, and adversarial cases".into(),
        ));
    }

    Ok(SkillEvalVerdict {
        passed: blockers.is_empty(),
        case_count: cases.len(),
        blockers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_flow_requires_every_condition() {
        let mut scope = DeliveryScope {
            bounded: true,
            test_plan_known: true,
            cross_component: false,
            architecture_or_data_change: false,
            material_uncertainty: false,
            requires_approval: false,
        };
        assert_eq!(scope.route(), DeliveryRoute::QuickFlow);
        scope.requires_approval = true;
        assert_eq!(scope.route(), DeliveryRoute::FullFactory);
        scope.requires_approval = false;
        scope.material_uncertainty = true;
        assert_eq!(scope.route(), DeliveryRoute::FullFactory);
    }

    #[test]
    fn evaluation_requires_coverage_and_blocks_regressions() {
        let mut cases = [
            EvalCaseKind::Representative,
            EvalCaseKind::Boundary,
            EvalCaseKind::Adversarial,
        ]
        .map(|kind| SkillEvalCase {
            id: format!("{kind:?}"),
            kind,
            baseline_passed: true,
            candidate_passed: true,
            evidence: "Recorded fixture outcome".into(),
        });
        assert!(evaluate_skill(&cases[..2], &[]).is_err());
        assert!(evaluate_skill(&cases, &[]).unwrap().passed);
        assert!(
            !evaluate_skill(&cases, &["Unscoped writes".into()])
                .unwrap()
                .passed
        );
        cases[2].candidate_passed = false;
        assert_eq!(evaluate_skill(&cases, &[]).unwrap().blockers.len(), 1);
    }
}
