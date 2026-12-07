//! Joint original decisions, not outcome accuracy. Unknown never agrees with unknown.
use super::comparison_trigger::ComparisonTriggerState;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationAgreement {
    BothTriggered,
    BothNotTriggered,
    CandidateOnly,
    BaselineOnly,
    NotComparable,
}
impl ValidationAgreement {
    pub const ALL: [Self; 5] = [
        Self::BothTriggered,
        Self::BothNotTriggered,
        Self::CandidateOnly,
        Self::BaselineOnly,
        Self::NotComparable,
    ];

    pub fn from_decisions(
        candidate: ComparisonTriggerState,
        baseline: ComparisonTriggerState,
    ) -> Self {
        use ComparisonTriggerState::{NotTriggered, Triggered, Unknown};
        match (candidate, baseline) {
            (Triggered, Triggered) => Self::BothTriggered,
            (NotTriggered, NotTriggered) => Self::BothNotTriggered,
            (Triggered, NotTriggered) => Self::CandidateOnly,
            (NotTriggered, Triggered) => Self::BaselineOnly,
            (Unknown, _) | (_, Unknown) => Self::NotComparable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_joint_states_keep_unknown_outside_agreement_and_direction() {
        use ComparisonTriggerState::{NotTriggered as N, Triggered as T, Unknown as U};
        use ValidationAgreement::*;
        for (candidate, baseline, expected) in [
            (T, T, BothTriggered),
            (N, N, BothNotTriggered),
            (T, N, CandidateOnly),
            (N, T, BaselineOnly),
            (T, U, NotComparable),
            (N, U, NotComparable),
            (U, T, NotComparable),
            (U, N, NotComparable),
            (U, U, NotComparable),
        ] {
            assert_eq!(
                ValidationAgreement::from_decisions(candidate, baseline),
                expected
            );
        }
    }
}
