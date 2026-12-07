//! Complete immutable association validation, scoped to its original borrowed window.
use super::*;
use crate::domain::{
    comparison_features::{ComparisonFeatureContext, feature_conflict},
    comparison_link_input::{ValidatedLinkWindow, validate_window_body},
    episode_contract::{EpisodeObservation, capacity},
    error::DomainError,
    state_inputs::encoded_size,
    theme_evidence::ThemeOrigin,
};

#[derive(Serialize)]
struct OriginalBinding<'a> {
    origin: &'a ThemeOrigin,
    observations: Vec<&'a str>,
    members: BTreeSet<&'a str>,
    omitted_name_hints: usize,
}

#[derive(Serialize)]
pub(super) struct LinkMemo<'a> {
    pub validated: ValidatedLinkWindow,
    pub material_hash: String,
    origins: BTreeMap<String, OriginalBinding<'a>>,
}

/// No Deserialize, external constructor fields, or cache across original contexts.
pub struct PreparedLinkWindow<'a> {
    context: &'a ComparisonFeatureContext,
    window: &'a ComparisonLinkWindow,
    inventory: &'a BTreeMap<String, ComparisonSourceReference>,
    rules: &'a ComparisonRules,
    pub(super) memo: LinkMemo<'a>,
    bytes: usize,
}

fn grow(bytes: &mut usize, amount: usize, maximum: usize) -> Result<()> {
    *bytes = bytes
        .checked_add(amount)
        .filter(|n| *n <= maximum)
        .ok_or_else(|| capacity("comparison_link_preparation"))?;
    Ok(())
}

impl<'a> PreparedLinkWindow<'a> {
    /// `maximum` excludes borrowed inputs already charged by the caller.
    pub fn new(
        context: &'a ComparisonFeatureContext,
        window: &'a ComparisonLinkWindow,
        inventory: &'a BTreeMap<String, ComparisonSourceReference>,
        rules: &'a ComparisonRules,
        maximum: usize,
    ) -> Result<Self> {
        Self::prepare_checked(context, window, inventory, rules, maximum, || Ok(()))
    }

    pub(crate) fn prepare_checked<E: From<DomainError>>(
        context: &'a ComparisonFeatureContext,
        window: &'a ComparisonLinkWindow,
        inventory: &'a BTreeMap<String, ComparisonSourceReference>,
        rules: &'a ComparisonRules,
        maximum: usize,
        check: impl Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<Self, E> {
        check()?;
        rules.validate()?;
        context.validate()?;
        if window.run.report_id.is_nil() {
            return Err(feature_conflict("comparison_link_context").into());
        }
        let maximum = maximum.min(rules.maximum_frozen_bytes);
        bounded_encoding(window, maximum.min(rules.maximum_batch_bytes))?;
        let mut memo = LinkMemo {
            validated: validate_window_body(
                context,
                window.run.report_id,
                None,
                window,
                inventory,
                rules,
            )?,
            material_hash: String::new(),
            origins: BTreeMap::new(),
        };
        let available = maximum
            .checked_sub(encoded_size(&memo, maximum)?)
            .and_then(|n| n.checked_sub(64))
            .ok_or_else(|| capacity("comparison_link_preparation"))?;
        bounded_encoding(window, available)?;
        memo.material_hash = window.material_hash()?;
        let mut bytes = encoded_size(&memo, maximum)?;
        check()?;
        for observation in &window.observations {
            check()?;
            let origin = observation.content.origin();
            let id = origin.theme_id()?;
            if let Some(binding) = memo.origins.get(&id) {
                if binding.origin != origin {
                    return Err(feature_conflict("comparison_link_origin_collision").into());
                }
            } else {
                let binding = OriginalBinding {
                    origin,
                    observations: vec![],
                    members: BTreeSet::new(),
                    omitted_name_hints: 0,
                };
                let growth = encoded_size(&(&id, &binding), maximum - bytes)? - 2
                    + usize::from(!memo.origins.is_empty());
                grow(&mut bytes, growth, maximum)?;
                memo.origins.insert(id.clone(), binding);
            }
            let binding = memo.origins.get_mut(&id).expect("original origin inserted");
            let growth = encoded_size(&observation.id, maximum - bytes)?
                + usize::from(!binding.observations.is_empty());
            grow(&mut bytes, growth, maximum)?;
            // Input IDs were verified strictly ordered; retain repeated origins' distinct observations.
            binding.observations.push(&observation.id);
        }
        for row in &window.links {
            check()?;
            let evidence = &row.evidence;
            let binding = memo
                .origins
                .get_mut(&row.theme_id)
                .ok_or_else(|| feature_conflict("comparison_link_original_observation"))?;
            if binding.origin != &evidence.origin {
                return Err(feature_conflict("comparison_link_origin_collision").into());
            }
            if evidence.quality == EvidenceQuality::CurrentNameHint {
                let next = binding
                    .omitted_name_hints
                    .checked_add(1)
                    .ok_or_else(|| capacity("comparison_link_preparation"))?;
                let growth = encoded_size(&next, maximum)?
                    - encoded_size(&binding.omitted_name_hints, maximum)?;
                grow(&mut bytes, growth, maximum)?;
                binding.omitted_name_hints = next;
            } else if !binding.members.contains(evidence.security_id.as_str()) {
                let growth = encoded_size(&evidence.security_id, maximum - bytes)?
                    + usize::from(!binding.members.is_empty());
                grow(&mut bytes, growth, maximum)?;
                binding.members.insert(&evidence.security_id);
            }
        }
        if encoded_size(&memo, maximum)? != bytes {
            return Err(feature_conflict("comparison_link_preparation_bytes").into());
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

    pub fn features(&self, observation: &EpisodeObservation) -> Result<ComparisonLinkFeatures> {
        let input = LinkInputView {
            context: self.context,
            report_id: self.window.run.report_id,
            observation,
            window: Some(self.window),
        };
        input.validate_context(self.rules)?;
        let binding = self
            .memo
            .origins
            .get(&observation.origin.theme_id()?)
            .ok_or_else(|| feature_conflict("comparison_link_original_observation"))?;
        if binding.origin != &observation.origin
            || binding.observations.iter().copied().ne(observation
                .source_observation_ids
                .iter()
                .map(String::as_str))
            || binding
                .members
                .iter()
                .copied()
                .ne(observation.members.iter().map(String::as_str))
            || binding.omitted_name_hints != observation.omitted_name_hints
        {
            return Err(feature_conflict("comparison_link_original_observation"));
        }
        features_from_view(input, self.inventory, self.rules, Some(self))
    }
}
