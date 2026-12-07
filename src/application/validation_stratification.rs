//! Complete original daily classification. The later page collector proves population coverage.
use super::{
    comparison_feature_range::ComparisonFeatureDayReceipt,
    comparison_feature_sources::ComparisonMaterialKind,
    comparison_market_sources::ComparisonMarketSourceDay,
    comparison_price_sources::{ComparisonPriceCandidate, ComparisonPriceDay},
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    research_queries::ResearchReadContext,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_protocol::ValidationProtocolRequest,
};
use crate::domain::{
    comparison_features::{ComparisonFeatureCell, ComparisonFeatureContext},
    market_features::SecurityFeature,
    policy::content_hash,
    record::Provenance,
    research_capabilities::{
        ResearchCapabilityDay, ResearchCapabilityEvidence, ResearchFeatureFamily,
    },
    state_inputs::conflict,
    validation_rules::ValidationRules,
    validation_stratification::{
        VALIDATION_STRATIFICATION_VERSION as VERSION, ValidationLiquidityClass,
        ValidationStrataBoundaries, ValidationStratumBand,
    },
};
use serde::Serialize;
use std::collections::BTreeSet;

const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Debug, Serialize)]
pub struct ValidationMemberAmountGap {
    pub security_id: String,
    pub reason: String,
    pub source_status: Option<String>,
    pub source_error: Option<crate::domain::error::DomainError>,
}

#[derive(Debug, Serialize)]
pub struct ValidationStratifiedCandidate {
    pub sample_id: String,
    pub snapshot_id: String,
    pub population_member: bool,
    pub members_hash: String,
    pub liquidity: ValidationLiquidityClass,
    pub missing_members: Vec<ValidationMemberAmountGap>,
}

#[derive(Debug, Serialize)]
pub struct ValidationUnsupportedClassification {
    pub band: ValidationStratumBand,
    pub status: &'static str,
    pub reason: &'static str,
    pub original_capability: Option<ResearchCapabilityEvidence>,
}

/// Only actual opaque price/market materials and the full source can construct a day.
/// This is not a complete population, independent group or publication qualification.
/// ```compile_fail
/// let _: dx::application::validation_stratification::ValidationStratificationDay = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn remove_unknown(day: &mut dx::application::validation_stratification::ValidationStratificationDay) {
///     day.candidates().clear();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationStratificationDay {
    version: &'static str,
    request_hash: String,
    source_hash: String,
    original_day: ComparisonFeatureDayReceipt,
    original_capability: ResearchCapabilityDay,
    market: ComparisonFeatureCell,
    market_band: ValidationStratumBand,
    historical_regime: ValidationUnsupportedClassification,
    historical_industry: ValidationUnsupportedClassification,
    candidates: Vec<ValidationStratifiedCandidate>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}

struct Material<'a> {
    original: &'a ResearchReadContext,
    ordinal: usize,
    day_hash: &'a str,
    context: &'a ComparisonFeatureContext,
    candidates: &'a [ComparisonPriceCandidate],
    hash: &'a str,
}
fn check_material(
    original: &ResearchReadContext,
    day: &ComparisonFeatureDayReceipt,
    kind: ComparisonMaterialKind,
    actual: &Material<'_>,
) -> Result<()> {
    if original != actual.original
        || day.ordinal != actual.ordinal
        || day.candidate_day_hash != actual.day_hash
        || day.context != *actual.context
        || day.candidates != actual.candidates.len()
        || day.source_material_hashes.get(&kind).map(String::as_str) != Some(actual.hash)
    {
        return Err(conflict("validation_strata_original_day").into());
    }
    Ok(())
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_strata_visits"))?;
    Ok(())
}
fn historical(
    capability: Option<&ResearchCapabilityEvidence>,
    regime: bool,
) -> ValidationUnsupportedClassification {
    ValidationUnsupportedClassification {
        band: ValidationStratumBand::Unknown,
        status: "unsupported",
        reason: if regime {
            "original_historical_regime_body_unavailable"
        } else {
            "original_historical_industry_body_unavailable"
        },
        original_capability: capability.cloned(),
    }
}

fn candidate(
    input: &ComparisonPriceCandidate,
    current: Option<&[SecurityFeature]>,
    provenance: Provenance,
    bounds: &ValidationStrataBoundaries,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<ValidationStratifiedCandidate> {
    tick(visits, check)?;
    let mut amounts = Vec::with_capacity(input.members.len());
    let mut missing = Vec::new();
    if input.members.windows(2).any(|w| w[0] >= w[1]) {
        return Err(conflict("validation_strata_original_members").into());
    }
    for member in &input.members {
        tick(visits, check)?;
        let raw = if provenance == Provenance::Synthetic {
            member
                .strip_prefix("TEST.")
                .ok_or_else(|| conflict("validation_strata_namespace"))?
        } else {
            member
        };
        let feature = current.and_then(|features| {
            features
                .binary_search_by(|f| f.security_id.as_str().cmp(raw))
                .ok()
                .map(|i| &features[i])
        });
        let (amount, reason) = match feature {
            None => (None, "original_member_feature_missing"),
            Some(f) if f.source_status != "accepted" => (None, "original_member_source_rejected"),
            Some(f) => (
                f.activity.current_amount.as_deref(),
                "original_member_amount_missing",
            ),
        };
        amounts.push(amount);
        if amount.is_none() {
            missing.push(ValidationMemberAmountGap {
                security_id: member.clone(),
                reason: reason.into(),
                source_status: feature.map(|f| f.source_status.clone()),
                source_error: feature.and_then(|f| f.source_error.clone()),
            });
        }
    }
    let liquidity = bounds.liquidity(&amounts)?;
    tick(visits, check)?;
    Ok(ValidationStratifiedCandidate {
        sample_id: input.sample_id.clone(),
        snapshot_id: input.snapshot_id.clone(),
        population_member: input.population_member,
        members_hash: content_hash(&input.members)?,
        liquidity,
        missing_members: missing,
    })
}

impl ValidationStratificationDay {
    pub fn prepare(
        request: &ValidationProtocolRequest,
        source: &ValidationEvaluationSource<'_>,
        prices: &ComparisonPriceDay,
        market: &ComparisonMarketSourceDay,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        let maximum = source.rules.maximum_frozen_bytes;
        let declaration = size(request, source.rules.maximum_request_bytes)?;
        let material_bytes = size(&(prices, market), maximum)?;
        // Actual originals, normalized request, market input+encoding and bounded output coexist.
        let held = budget(
            maximum,
            &[
                source.reserved,
                source.retained,
                reserved,
                declaration,
                declaration,
                declaration,
                declaration,
                material_bytes,
                SCRATCH,
            ],
        )?;
        budget(
            maximum,
            &[held, material_bytes, material_bytes, material_bytes],
        )?;
        let request = request.normalized()?;
        source.verify_dependency_manifest(&request.manifest, check)?;
        let day = source
            .origin
            .registration()
            .header()
            .days
            .get(prices.ordinal())
            .ok_or_else(|| conflict("validation_strata_ordinal"))?;
        for (kind, actual) in [
            (
                ComparisonMaterialKind::Price,
                Material {
                    original: prices.original(),
                    ordinal: prices.ordinal(),
                    day_hash: prices.candidate_day_hash(),
                    context: prices.context(),
                    candidates: prices.candidates(),
                    hash: prices.content_hash(),
                },
            ),
            (
                ComparisonMaterialKind::Market,
                Material {
                    original: market.original(),
                    ordinal: market.ordinal(),
                    day_hash: market.candidate_day_hash(),
                    context: market.context(),
                    candidates: market.candidates(),
                    hash: market.content_hash(),
                },
            ),
        ] {
            check_material(&source.view().original.context, day, kind, &actual)?;
        }
        let capability = source
            .view()
            .original
            .capabilities
            .sources
            .get(day.ordinal)
            .ok_or_else(|| conflict("validation_strata_capability_day"))?;
        if capability.as_of != day.context.trigger_at
            || capability.mode != day.context.mode
            || capability.provenance != day.context.provenance
        {
            return Err(conflict("validation_strata_capability_day").into());
        }
        let bounds = ValidationStrataBoundaries::new(&request.release.stratification)?;
        for report in market.reports() {
            for _ in &report.roster {
                tick(&mut visits, check)?;
            }
        }
        let market_values = market.features()?;
        let cell = market_values
            .cells
            .iter()
            .find(|c| c.key == "market_proxy_momentum_5")
            .ok_or_else(|| conflict("validation_strata_market_coordinate"))?
            .clone();
        let market_band = bounds.market(&cell.value)?;
        drop(market_values);
        let date = day
            .context
            .trigger_at
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        let current = prices
            .reports()
            .iter()
            .find(|r| r.report.session_date == date);
        let mut candidates = Vec::new();
        let mut seen = BTreeSet::new();
        let mut output_bytes = SCRATCH;
        for (price, market) in prices.candidates().iter().zip(market.candidates()) {
            if price.sample_id != market.sample_id
                || price.snapshot_id != market.snapshot_id
                || price.population_member != market.population_member
                || price.members != market.members
                || !seen.insert(price.sample_id.as_str())
            {
                return Err(conflict("validation_strata_candidates").into());
            }
            let input_bytes = size(price, maximum)?;
            budget(
                maximum,
                &[
                    held,
                    output_bytes,
                    output_bytes,
                    input_bytes,
                    input_bytes,
                    material_bytes,
                    SCRATCH,
                ],
            )?;
            let result = candidate(
                price,
                current.map(|r| r.features.as_slice()),
                day.context.provenance,
                &bounds,
                &mut visits,
                check,
            )?;
            output_bytes = budget(maximum, &[output_bytes, size(&result, maximum)?, 256])?;
            budget(maximum, &[held, output_bytes, output_bytes, SCRATCH])?;
            candidates.push(result);
        }
        let mut result = Self {
            version: VERSION,
            request_hash: content_hash(&request)?,
            source_hash: source.content_hash().into(),
            original_day: day.clone(),
            original_capability: capability.clone(),
            market: cell,
            market_band,
            historical_regime: historical(None, true),
            historical_industry: historical(
                capability
                    .families
                    .get(&ResearchFeatureFamily::HistoricalIndustry),
                false,
            ),
            candidates,
            content_hash: String::new(),
            retained: 0,
            visits: 0,
        };
        let output = size(&result, maximum)?;
        budget(maximum, &[held, output, output, SCRATCH])?;
        tick(&mut visits, check)?;
        result.content_hash = content_hash(&result)?;
        result.retained = budget(maximum, &[size(&result, maximum)?, SCRATCH])?;
        result.visits = visits;
        check()?;
        Ok(result)
    }
    pub fn request_hash(&self) -> &str {
        &self.request_hash
    }
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn original_day(&self) -> &ComparisonFeatureDayReceipt {
        &self.original_day
    }
    pub fn market(&self) -> &ComparisonFeatureCell {
        &self.market
    }
    pub fn market_band(&self) -> ValidationStratumBand {
        self.market_band
    }
    pub fn historical_regime(&self) -> &ValidationUnsupportedClassification {
        &self.historical_regime
    }
    pub fn historical_industry(&self) -> &ValidationUnsupportedClassification {
        &self.historical_industry
    }
    pub fn candidates(&self) -> &[ValidationStratifiedCandidate] {
        &self.candidates
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

#[cfg(test)]
#[path = "validation_stratification_tests.rs"]
mod tests;
