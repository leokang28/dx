//! Registered, inspectable post-close state rules. These thresholds have no predictive validation.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    role_evidence::number,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const STATE_VERSION: &str = "m3-state-v1";
pub const HISTORY_STATE_VERSION: &str = "m3-state-v2";
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeState {
    Unobserved,
    Anomaly,
    Emerging,
    Expanding,
    Crowded,
    Diverging,
    Recovering,
    Consolidating,
    Declining,
    Inactive,
}
impl ThemeState {
    pub const ALL: [Self; 10] = [
        Self::Unobserved,
        Self::Anomaly,
        Self::Emerging,
        Self::Expanding,
        Self::Crowded,
        Self::Diverging,
        Self::Recovering,
        Self::Consolidating,
        Self::Declining,
        Self::Inactive,
    ];
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateMetric {
    Candidate,
    IndependentEvidence,
    Breadth,
    AbnormalReturn,
    AbsoluteReturn,
    Activity,
    Concentration,
    PriceExtension,
    BreadthChange,
    ActivityChange,
    NewConfirmed,
    Shock,
    CoreResilience,
    PriceRepair,
    MemberRepair,
    RepairHold,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    Less,
    LessEqual,
    Equal,
    GreaterEqual,
    Greater,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateCondition {
    pub metric: StateMetric,
    pub operator: Comparison,
    pub threshold: String,
    pub window_sessions: usize,
    pub minimum_samples: usize,
}
/// Disjunction of conjunctions; bounded, nonrecursive, with explicit three-valued evaluation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatePredicate {
    pub any: Vec<Vec<StateCondition>>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateRule {
    pub state: ThemeState,
    pub allowed_from: Vec<ThemeState>,
    pub priority: u8,
    pub enter: StatePredicate,
    pub exit: StatePredicate,
    pub minimum_duration_sessions: usize,
    pub evidence_name: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateRules {
    pub version: String,
    pub validation_status: String,
    pub window_unit: String,
    pub maximum_sessions: usize,
    pub maximum_members: usize,
    pub maximum_observations: usize,
    pub maximum_input_bytes: usize,
    pub maximum_source_bytes: usize,
    pub maximum_output_bytes: usize,
    pub minimum_pool: usize,
    pub anomaly_z: String,
    pub shock_residual: String,
    pub repair_threshold: String,
    pub repair_hold_sessions: usize,
    pub rules: Vec<StateRule>,
}
fn cond(
    metric: StateMetric,
    operator: Comparison,
    threshold: &str,
    minimum_samples: usize,
) -> StateCondition {
    StateCondition {
        metric,
        operator,
        threshold: threshold.into(),
        window_sessions: 1,
        minimum_samples,
    }
}
fn all(conditions: Vec<StateCondition>) -> StatePredicate {
    StatePredicate {
        any: vec![conditions],
    }
}
fn either(conditions: Vec<StateCondition>) -> StatePredicate {
    StatePredicate {
        any: conditions.into_iter().map(|c| vec![c]).collect(),
    }
}
impl StateRules {
    pub fn baseline() -> Self {
        use Comparison::*;
        use StateMetric::*;
        use ThemeState::*;
        let c = |m, op, t| cond(m, op, t, 3);
        let flag = |m, op, t| cond(m, op, t, 1);
        let active = vec![
            Emerging,
            Expanding,
            Crowded,
            Diverging,
            Recovering,
            Consolidating,
            Declining,
        ];
        let observed = vec![
            Anomaly,
            Emerging,
            Expanding,
            Crowded,
            Diverging,
            Recovering,
            Consolidating,
            Declining,
        ];
        let mut rules = Vec::new();
        let mut add = |state, allowed_from, priority, enter, exit, duration, name: &str| {
            rules.push(StateRule {
                state,
                allowed_from,
                priority,
                enter,
                exit,
                minimum_duration_sessions: duration,
                evidence_name: name.into(),
            })
        };
        add(
            Inactive,
            observed.clone(),
            0,
            all(vec![
                flag(Candidate, Equal, "0"),
                c(Breadth, LessEqual, "0.1"),
            ]),
            all(vec![flag(Candidate, Equal, "1")]),
            3,
            "inactive_observations",
        );
        add(
            Declining,
            observed.clone(),
            1,
            all(vec![
                c(Breadth, LessEqual, "0.2"),
                c(Activity, LessEqual, "0.8"),
            ]),
            either(vec![
                c(Breadth, GreaterEqual, "0.3"),
                c(Activity, GreaterEqual, "0.9"),
            ]),
            3,
            "sustained_weakening",
        );
        add(
            Recovering,
            vec![Diverging, Recovering],
            2,
            all(vec![
                c(PriceRepair, GreaterEqual, "0.5"),
                c(MemberRepair, GreaterEqual, "0.5"),
                flag(RepairHold, GreaterEqual, "2"),
            ]),
            either(vec![
                c(PriceRepair, Less, "0.3"),
                c(MemberRepair, Less, "0.3"),
            ]),
            1,
            "price_and_member_repair",
        );
        add(
            Diverging,
            active.clone(),
            3,
            StatePredicate {
                any: vec![
                    vec![
                        flag(Shock, Equal, "1"),
                        flag(CoreResilience, GreaterEqual, "0"),
                    ],
                    vec![
                        flag(Shock, Equal, "1"),
                        c(MemberRepair, GreaterEqual, "0.25"),
                    ],
                ],
            },
            StatePredicate {
                any: vec![
                    vec![flag(Shock, Equal, "0")],
                    vec![
                        flag(CoreResilience, Less, "0"),
                        c(MemberRepair, Less, "0.1"),
                    ],
                ],
            },
            1,
            "observed_shock_support",
        );
        add(
            Crowded,
            active.clone(),
            4,
            StatePredicate {
                any: vec![
                    vec![
                        c(PriceExtension, GreaterEqual, "0.1"),
                        c(Concentration, GreaterEqual, "0.5"),
                    ],
                    vec![
                        c(PriceExtension, GreaterEqual, "0.1"),
                        c(Activity, GreaterEqual, "2"),
                    ],
                ],
            },
            StatePredicate {
                any: vec![
                    vec![c(PriceExtension, Less, "0.05")],
                    vec![c(Concentration, Less, "0.3"), c(Activity, Less, "1.2")],
                ],
            },
            1,
            "trading_crowding_proxy",
        );
        add(
            Expanding,
            active.clone(),
            5,
            all(vec![
                c(BreadthChange, GreaterEqual, "0.1"),
                c(ActivityChange, GreaterEqual, "0.1"),
                flag(NewConfirmed, GreaterEqual, "1"),
            ]),
            either(vec![
                c(BreadthChange, LessEqual, "0"),
                c(ActivityChange, LessEqual, "0"),
            ]),
            2,
            "validated_expansion",
        );
        add(
            Emerging,
            vec![Anomaly, Emerging, Consolidating, Declining],
            6,
            all(vec![
                flag(IndependentEvidence, Equal, "1"),
                c(Breadth, GreaterEqual, "0.5"),
                c(AbnormalReturn, Greater, "0"),
            ]),
            either(vec![
                c(Breadth, Less, "0.3"),
                c(AbnormalReturn, LessEqual, "0"),
            ]),
            1,
            "independent_emergence",
        );
        add(
            Consolidating,
            active,
            7,
            all(vec![
                c(AbsoluteReturn, LessEqual, "0.01"),
                c(Breadth, GreaterEqual, "0.2"),
                c(Breadth, LessEqual, "0.5"),
            ]),
            either(vec![
                c(AbsoluteReturn, Greater, "0.02"),
                c(Breadth, Less, "0.1"),
                c(Breadth, Greater, "0.6"),
            ]),
            2,
            "bounded_consolidation",
        );
        add(
            Anomaly,
            vec![Unobserved, Anomaly],
            8,
            all(vec![flag(Candidate, Equal, "1")]),
            all(vec![flag(Candidate, Equal, "0")]),
            1,
            "unvalidated_anomaly",
        );
        add(
            Unobserved,
            vec![Unobserved],
            9,
            all(vec![flag(Candidate, Equal, "0")]),
            all(vec![flag(Candidate, Equal, "1")]),
            1,
            "no_candidate_observed",
        );
        Self {
            version: STATE_VERSION.into(),
            validation_status: "unvalidated_research_parameters".into(),
            window_unit: "exchange_session".into(),
            maximum_sessions: 21,
            maximum_members: 10000,
            maximum_observations: 210000,
            maximum_input_bytes: 128 * 1024 * 1024,
            maximum_source_bytes: 2 * 1024 * 1024 * 1024,
            maximum_output_bytes: 64 * 1024 * 1024,
            minimum_pool: 3,
            anomaly_z: "3".into(),
            shock_residual: "-0.02".into(),
            repair_threshold: "0.5".into(),
            repair_hold_sessions: 2,
            rules,
        }
    }
    /// Preserve the episode continuation allowance before declaring inactivity.
    /// Like v1, these are registered research parameters, not validated predictions.
    pub fn history_compatible() -> Self {
        let mut rules = Self::baseline();
        rules.version = HISTORY_STATE_VERSION.into();
        for rule in &mut rules.rules {
            if rule.state == ThemeState::Inactive {
                rule.minimum_duration_sessions = 4;
            }
        }
        rules
    }
    pub fn registered(version: &str) -> Result<Self> {
        match version {
            STATE_VERSION => Ok(Self::baseline()),
            HISTORY_STATE_VERSION => Ok(Self::history_compatible()),
            _ => Err(DomainError::invalid(
                "state_rules",
                "unknown registered state rule version",
            )),
        }
    }
    /// Resolve an immutable snapshot's exact registered rule identity.
    pub fn for_hash(hash: &str) -> Result<Self> {
        for version in [STATE_VERSION, HISTORY_STATE_VERSION] {
            let rules = Self::registered(version)?;
            if rules.content_hash()? == hash {
                return Ok(rules);
            }
        }
        Err(DomainError::invalid(
            "state_rule_hash",
            "unknown registered state rule hash",
        ))
    }
    pub fn validate(&self) -> Result<()> {
        let bad = || {
            DomainError::invalid(
                "state_rules",
                "complete registered rules with unique priorities required",
            )
        };
        if self.rules.len() != 10 {
            return Err(bad());
        }
        let mut states = BTreeSet::new();
        let mut priorities = BTreeSet::new();
        for rule in &self.rules {
            if !states.insert(rule.state)
                || !priorities.insert(rule.priority)
                || rule.allowed_from.is_empty()
                || rule.allowed_from.len() > 10
                || rule.minimum_duration_sessions == 0
                || rule.minimum_duration_sessions > self.maximum_sessions
                || rule.evidence_name.is_empty()
            {
                return Err(bad());
            }
            for predicate in [&rule.enter, &rule.exit] {
                if predicate.any.is_empty() || predicate.any.len() > 8 {
                    return Err(bad());
                }
                for group in &predicate.any {
                    if group.is_empty() || group.len() > 8 {
                        return Err(bad());
                    }
                    for c in group {
                        number(&c.threshold)?;
                        if c.window_sessions == 0
                            || c.window_sessions > self.maximum_sessions
                            || c.minimum_samples == 0
                            || c.minimum_samples > self.maximum_members
                        {
                            return Err(bad());
                        }
                    }
                }
            }
        }
        if self != &Self::registered(&self.version)? {
            return Err(DomainError::invalid(
                "state_rules",
                "parameter changes require a newly registered version",
            ));
        }
        Ok(())
    }
    pub fn content_hash(&self) -> Result<String> {
        self.validate()?;
        content_hash(self)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn state_rule_contract_rejects_missing_threshold_window_priority_and_mutation() {
        let r = StateRules::baseline();
        r.validate().unwrap();
        assert_eq!(
            r.rules.iter().map(|r| r.state).collect::<BTreeSet<_>>(),
            ThemeState::ALL.into_iter().collect()
        );
        for kind in 0..6 {
            let mut broken = r.clone();
            match kind {
                0 => {
                    broken.rules.pop();
                }
                1 => broken.rules[0].enter.any[0][0].threshold = "".into(),
                2 => broken.rules[0].enter.any[0][0].window_sessions = 0,
                3 => broken.rules[0].priority = 1,
                4 => broken.rules[0].allowed_from.clear(),
                _ => broken.repair_threshold = "0.4".into(),
            }
            assert!(broken.validate().is_err(), "{kind}");
        }
        let mut json = serde_json::to_value(&r).unwrap();
        json["rules"][0].as_object_mut().unwrap().remove("exit");
        assert!(serde_json::from_value::<StateRules>(json).is_err());
        assert_eq!(
            r.content_hash().unwrap(),
            StateRules::baseline().content_hash().unwrap()
        );
        assert_eq!(r.validation_status, "unvalidated_research_parameters");
    }

    #[test]
    fn registered_history_rules_preserve_the_original_v1_identity() {
        let baseline = StateRules::baseline();
        assert_eq!(STATE_VERSION, "m3-state-v1");
        assert_eq!(baseline.version, STATE_VERSION);
        assert_eq!(
            baseline.content_hash().unwrap(),
            "7f46b9a9fbd93b90f9a85c3716a349b75de2edd5a77af62dd5fe29dba3cbc0a5"
        );
        let history = StateRules::history_compatible();
        assert_eq!(history.version, "m3-state-v2");
        assert_eq!(history.validation_status, "unvalidated_research_parameters");
        assert_ne!(
            history.content_hash().unwrap(),
            baseline.content_hash().unwrap()
        );
        for rules in [&baseline, &history] {
            assert_eq!(StateRules::registered(&rules.version).unwrap(), *rules);
            assert_eq!(
                StateRules::for_hash(&rules.content_hash().unwrap()).unwrap(),
                *rules
            );
        }
        let mut restored = history;
        restored.version = STATE_VERSION.into();
        let inactive = restored
            .rules
            .iter_mut()
            .find(|rule| rule.state == ThemeState::Inactive)
            .unwrap();
        assert_eq!(inactive.minimum_duration_sessions, 4);
        inactive.minimum_duration_sessions = 3;
        assert_eq!(restored, baseline);
    }

    #[test]
    fn history_rule_registration_rejects_unknown_versions_hashes_and_parameters() {
        for version in ["", "m3-state-v3", "M3-state-v2"] {
            assert!(StateRules::registered(version).is_err());
            let mut rules = StateRules::history_compatible();
            rules.version = version.into();
            assert!(rules.validate().is_err());
        }
        for hash in [String::new(), "f".repeat(64), "0".repeat(63)] {
            assert!(StateRules::for_hash(&hash).is_err());
        }
        for duration in [0, 3, 5, 22] {
            let mut rules = StateRules::history_compatible();
            rules
                .rules
                .iter_mut()
                .find(|rule| rule.state == ThemeState::Inactive)
                .unwrap()
                .minimum_duration_sessions = duration;
            assert!(rules.content_hash().is_err(), "duration={duration}");
        }
        for kind in 0..4 {
            let mut rules = StateRules::history_compatible();
            match kind {
                0 => rules.maximum_sessions += 1,
                1 => rules.minimum_pool -= 1,
                2 => rules.repair_threshold = "0.4".into(),
                _ => rules.validation_status = "validated".into(),
            }
            assert!(rules.validate().is_err(), "mutation={kind}");
        }
        let mut relabelled = StateRules::baseline();
        relabelled.version = HISTORY_STATE_VERSION.into();
        assert!(relabelled.validate().is_err());
    }
}
