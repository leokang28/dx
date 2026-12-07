//! Reuse only one immutable, fully validated original group window.
use super::*;
use crate::domain::{
    comparison_features::ComparisonFeatureContext,
    comparison_group_input::ValidatedGroups,
    episode_contract::{EpisodeObservation, capacity},
    error::DomainError,
    state_inputs::encoded_size,
};

#[derive(Serialize)]
pub(super) struct GroupMemo<'a> {
    pub validated: ValidatedGroups,
    pub window_hash: String,
    pub projection_hash: String,
    pub member_feature_hashes: BTreeMap<&'a str, Option<String>>,
}

/// Shared borrows bind validation to exact original inputs. No external construction,
/// deserialization or process-wide cache can turn an unverified hash into this proof.
pub struct PreparedGroupWindow<'a> {
    context: &'a ComparisonFeatureContext,
    window: &'a ComparisonGroupWindow,
    inventory: &'a BTreeMap<String, ComparisonSourceReference>,
    rules: &'a ComparisonRules,
    pub(super) memo: GroupMemo<'a>,
    bytes: usize,
}
impl<'a> PreparedGroupWindow<'a> {
    /// Caller has already charged the borrowed inputs to its shared workspace.
    pub fn new(
        context: &'a ComparisonFeatureContext,
        window: &'a ComparisonGroupWindow,
        inventory: &'a BTreeMap<String, ComparisonSourceReference>,
        rules: &'a ComparisonRules,
        maximum: usize,
    ) -> Result<Self> {
        Self::prepare_checked(context, window, inventory, rules, maximum, || Ok(()))
    }

    pub(crate) fn prepare_checked<E: From<DomainError>>(
        context: &'a ComparisonFeatureContext,
        window: &'a ComparisonGroupWindow,
        inventory: &'a BTreeMap<String, ComparisonSourceReference>,
        rules: &'a ComparisonRules,
        maximum: usize,
        check: impl Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<Self, E> {
        check()?;
        rules.validate()?;
        context.validate()?;
        if window.report_id.is_nil() {
            return Err(feature_conflict("comparison_group_original_context").into());
        }
        let maximum = maximum.min(rules.maximum_frozen_bytes);
        // Bound the complete validation input before deriving any auxiliary indexes.
        bounded_encoding(window, maximum.min(rules.maximum_batch_bytes))?;
        let mut memo = GroupMemo {
            validated: validate_window(context, window.report_id, window, inventory, rules)?,
            window_hash: String::new(),
            projection_hash: String::new(),
            member_feature_hashes: BTreeMap::new(),
        };
        let hashes_available = maximum
            .checked_sub(encoded_size(&memo, maximum)?)
            .and_then(|n| n.checked_sub(128))
            .ok_or_else(|| capacity("comparison_group_preparation"))?;
        bounded_encoding(window, hashes_available)?;
        memo.window_hash = content_hash(window)?;
        bounded_encoding(&window.projection, hashes_available)?;
        memo.projection_hash = content_hash(&window.projection)?;
        let mut bytes = encoded_size(&memo, maximum)?;
        check()?;
        for group in &window.groups {
            check()?;
            // The original member inventory is sorted and complete. Borrow its bodies;
            // account for the actual serialization workspace before hashing them.
            let fingerprint = if let Some(features) = &window.member_features {
                let selected = group
                    .members
                    .iter()
                    .map(|member| {
                        features
                            .binary_search_by(|feature| feature.security_id.cmp(member))
                            .map(|index| &features[index])
                            .map_err(|_| feature_conflict("comparison_group_member_inventory"))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let available = maximum
                    .checked_sub(bytes)
                    .and_then(|n| n.checked_sub(rules.maximum_sample_bytes))
                    .ok_or_else(|| capacity("comparison_group_preparation"))?;
                bounded_encoding(&selected, available)?;
                Some(content_hash(&selected)?)
            } else {
                None
            };
            let growth = encoded_size(&(&group.id, &fingerprint), maximum - bytes)? - 2
                + usize::from(!memo.member_feature_hashes.is_empty());
            bytes = bytes
                .checked_add(growth)
                .filter(|n| *n <= maximum)
                .ok_or_else(|| capacity("comparison_group_preparation"))?;
            memo.member_feature_hashes
                .insert(group.id.as_str(), fingerprint);
        }
        if encoded_size(&memo, maximum)? != bytes {
            return Err(feature_conflict("comparison_group_preparation_bytes").into());
        }
        check()?;
        Ok(Self {
            context,
            window,
            inventory,
            rules,
            memo,
            bytes,
        })
    }

    pub fn retained_bytes(&self) -> usize {
        self.bytes
    }

    pub fn features(&self, observation: &EpisodeObservation) -> Result<ComparisonGroupFeatures> {
        let input = GroupInputView {
            context: self.context,
            report_id: self.window.report_id,
            observation,
            window: Some(self.window),
        };
        input.validate_context(self.rules)?;
        features_from_view(input, self.inventory, self.rules, Some(self))
    }
}
