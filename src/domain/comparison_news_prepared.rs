//! One immutable window's validation and interpretation, scoped to its borrowed inputs.
use super::*;
use crate::domain::{
    comparison_features::ComparisonFeatureContext,
    comparison_news_facts::ComparisonNewsInterpretation,
    comparison_news_window::ValidatedWindow,
    episode_contract::{EpisodeObservation, capacity},
    error::DomainError,
    news_result::StoredCandidate,
    state_inputs::encoded_size,
    theme_news::NewsEvidenceProjection,
};

#[derive(Serialize)]
struct FactInputView<'a> {
    context: &'a ComparisonFeatureContext,
    report_id: Uuid,
    report_as_of: DateTime<Utc>,
    candidate: &'a StoredCandidate,
    projection: &'a NewsEvidenceProjection,
    source: &'a ComparisonSourceReference,
}

#[derive(Serialize)]
pub(super) struct NewsMemo<'a> {
    pub validated: ValidatedWindow<'a>,
    pub interpretations: Vec<ComparisonNewsInterpretation>,
    pub window_hash: String,
}

/// Private fields and shared borrows prevent changing context, body or inventory
/// after validation. This process-local value cannot be deserialized from a hash.
pub struct PreparedNewsWindow<'a> {
    context: &'a ComparisonFeatureContext,
    window: &'a ComparisonNewsWindow,
    inventory: &'a BTreeMap<String, ComparisonSourceReference>,
    rules: &'a ComparisonRules,
    pub(super) memo: NewsMemo<'a>,
    bytes: usize,
}
impl<'a> PreparedNewsWindow<'a> {
    /// `maximum` is remaining workspace after the caller counts borrowed inputs.
    pub fn new(
        context: &'a ComparisonFeatureContext,
        window: &'a ComparisonNewsWindow,
        inventory: &'a BTreeMap<String, ComparisonSourceReference>,
        rules: &'a ComparisonRules,
        maximum: usize,
    ) -> Result<Self> {
        Self::prepare_checked(context, window, inventory, rules, maximum, || Ok(()))
    }

    pub(crate) fn prepare_checked<E: From<DomainError>>(
        context: &'a ComparisonFeatureContext,
        window: &'a ComparisonNewsWindow,
        inventory: &'a BTreeMap<String, ComparisonSourceReference>,
        rules: &'a ComparisonRules,
        maximum: usize,
        check: impl Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<Self, E> {
        check()?;
        rules.validate()?;
        context.validate()?;
        if window.report_id.is_nil() {
            return Err(feature_conflict("comparison_news_original_context").into());
        }
        let maximum = maximum.min(rules.maximum_frozen_bytes);
        // The validation indexes are derived from this complete bounded inventory.
        bounded_encoding(window, maximum.min(rules.maximum_batch_bytes))?;
        let mut memo = NewsMemo {
            validated: validate_window(context, window.report_id, window, inventory, rules)?,
            interpretations: vec![],
            window_hash: content_hash(window)?,
        };
        let mut bytes = encoded_size(&memo, maximum)?;
        let mut links = 0;
        let mut kinds = BTreeMap::new();
        for row in &window.candidates {
            check()?;
            links += row.projection.links.len();
            if links > MAX_THEME_LINKS {
                return Err(capacity("comparison_news_links").into());
            }
            // Measure the actual original input before copying it, reserving the
            // original one-sample result limit within the same workspace.
            let input = FactInputView {
                context,
                report_id: window.report_id,
                report_as_of: window.as_of,
                candidate: &row.candidate,
                projection: &row.projection,
                source: memo.validated.source,
            };
            let available = maximum
                .checked_sub(bytes)
                .and_then(|n| n.checked_sub(rules.maximum_sample_bytes))
                .ok_or_else(|| capacity("comparison_news_preparation"))?;
            bounded_encoding(&input, available)?;
            let result = interpret_news_facts(
                &ComparisonNewsFactInput {
                    context: context.clone(),
                    report_id: window.report_id,
                    report_as_of: window.as_of,
                    candidate: row.candidate.clone(),
                    projection: row.projection.clone(),
                    source: memo.validated.source.clone(),
                },
                rules,
            )?;
            if kinds
                .insert(&row.candidate.event_id, row.candidate.content.kind)
                .is_some_and(|prior| prior != row.candidate.content.kind)
            {
                return Err(feature_conflict("comparison_news_event_kind").into());
            }
            let growth = encoded_size(&result, maximum - bytes)?
                + usize::from(!memo.interpretations.is_empty());
            bytes = bytes
                .checked_add(growth)
                .filter(|n| *n <= maximum)
                .ok_or_else(|| capacity("comparison_news_preparation"))?;
            memo.interpretations.push(result);
        }
        if encoded_size(&memo, maximum)? != bytes {
            return Err(feature_conflict("comparison_news_preparation_bytes").into());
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

    pub fn features(&self, observation: &EpisodeObservation) -> Result<ComparisonNewsFeatures> {
        let input = NewsInputView {
            context: self.context,
            report_id: self.window.report_id,
            observation,
            window: Some(self.window),
        };
        input.validate_context(self.rules)?;
        features_from_view(input, self.inventory, self.rules, Some(self))
    }
}
