//! Fixed evaluation identities and chronological main folds, without source qualification.
use super::{
    comparison_b0::ComparisonB0ControlKind,
    comparison_trigger::ComparisonTriggerComponentKind,
    error::{DomainError, Result},
    research_capabilities::ResearchBaseline,
    research_request::{ResearchPartitions, ResearchResponse},
    validation_rules::ValidationRules,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationComponent {
    B0Historical,
    B0Random,
    B1,
    B2,
    B3,
    B4,
    B5,
    B6,
}

impl ValidationComponent {
    pub const ALL: [Self; 8] = [
        Self::B0Historical,
        Self::B0Random,
        Self::B1,
        Self::B2,
        Self::B3,
        Self::B4,
        Self::B5,
        Self::B6,
    ];

    pub fn baseline(self) -> ResearchBaseline {
        match self {
            Self::B0Historical | Self::B0Random => ResearchBaseline::B0,
            Self::B1 => ResearchBaseline::B1,
            Self::B2 => ResearchBaseline::B2,
            Self::B3 => ResearchBaseline::B3,
            Self::B4 => ResearchBaseline::B4,
            Self::B5 => ResearchBaseline::B5,
            Self::B6 => ResearchBaseline::B6,
        }
    }

    pub fn original_kind(self, response: &ResearchResponse) -> ComparisonTriggerComponentKind {
        use ComparisonB0ControlKind as B0;
        use ComparisonTriggerComponentKind as Kind;
        match (self, response) {
            (Self::B0Historical, ResearchResponse::Continuous {}) => Kind::B0(B0::TrainingMean),
            (Self::B0Random, ResearchResponse::Continuous {}) => {
                Kind::B0(B0::SeededTrainingResponse)
            }
            (Self::B0Historical, ResearchResponse::Binary { .. }) => Kind::B0(B0::TrainingRate),
            (Self::B0Random, ResearchResponse::Binary { .. }) => Kind::B0(B0::SeededUniformScore),
            _ => Kind::SelectedLinear,
        }
    }
}

pub(crate) fn validate_id(value: &str, field: &str) -> Result<()> {
    let alphanumeric = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    if value.is_empty()
        || value.len() > 64
        || !value.bytes().next().is_some_and(alphanumeric)
        || !value
            .bytes()
            .all(|b| alphanumeric(b) || b == b'_' || b == b'-')
    {
        return Err(DomainError::invalid(
            field,
            "1..64 lowercase ASCII identifier bytes, starting with a letter or digit required",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationFold {
    pub fold_id: String,
    pub partitions: ResearchPartitions,
}

pub fn validate_validation_folds(
    folds: &[ValidationFold],
    final_holdout_fold_id: &str,
    rules: &ValidationRules,
) -> Result<()> {
    rules.validate()?;
    if folds.is_empty() {
        return Err(DomainError::invalid(
            "validation_folds",
            "at least one explicit main fold required",
        ));
    }
    if folds.len() > rules.maximum_main_folds {
        return Err(DomainError::new(
            "capacity_exceeded",
            "validation_folds",
            "main fold count exceeds the registered budget",
        ));
    }
    if folds
        .last()
        .is_none_or(|fold| fold.fold_id != final_holdout_fold_id)
    {
        return Err(DomainError::invalid(
            "validation_final_holdout",
            "the explicitly reserved final holdout must be the last main fold",
        ));
    }
    let mut ids = BTreeSet::new();
    for (index, fold) in folds.iter().enumerate() {
        validate_id(&fold.fold_id, "validation_fold_id")?;
        fold.partitions.validate()?;
        if !ids.insert(&fold.fold_id)
            || index > 0 && folds[index - 1].partitions.test.end > fold.partitions.test.start
        {
            return Err(DomainError::invalid(
                "validation_folds",
                "unique fold identities and chronological nonoverlapping main Test intervals required",
            ));
        }
    }
    Ok(())
}
