//! B6 original typed associations. Evidence polarity is not price direction or membership proof.
pub use super::comparison_link_input::{ComparisonLinkInput, ComparisonLinkWindow};
use super::{
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureCoverage, ComparisonFeatureDefinition,
        ComparisonFeatureUnit, ComparisonFeatureValue, ComparisonSourceReference,
    },
    comparison_link_input::{LinkInputView, kind_index, validate_window},
    comparison_rules::ComparisonRules,
    error::Result,
    policy::content_hash,
    research_capabilities::ResearchFeatureFamily,
    state_inputs::bounded_encoding,
    state_numeric as n,
    theme_evidence::{EvidenceQuality, EvidenceSupport, LinkKind, ThemeEvidenceRef},
    theme_result::{ThemeLinkRow, ThemeSummary},
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[path = "comparison_link_prepared.rs"]
mod prepared;
pub use prepared::PreparedLinkWindow;

const KINDS: [LinkKind; 3] = [
    LinkKind::NewsLink,
    LinkKind::TradingLink,
    LinkKind::FundamentalLink,
];
const FIELD_KINDS: [usize; 9] = [0, 1, 2, 0, 0, 0, 0, 1, 2];
pub fn link_feature_definitions() -> Vec<ComparisonFeatureDefinition> {
    [
        (
            "dynamic_news_pair_count",
            ComparisonFeatureUnit::Count,
            "original_qualified_news_origin_security_pairs_v1",
            true,
        ),
        (
            "dynamic_trading_pair_count",
            ComparisonFeatureUnit::Count,
            "original_trading_origin_security_pairs_v1",
            true,
        ),
        (
            "dynamic_business_pair_count",
            ComparisonFeatureUnit::Count,
            "original_business_origin_security_pairs_v1",
            true,
        ),
        (
            "dynamic_news_fact_pair_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_fact_bound_pairs_over_all_news_pairs_v1",
            false,
        ),
        (
            "dynamic_news_support_pair_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_support_only_pairs_over_all_news_pairs_v1",
            false,
        ),
        (
            "dynamic_news_refute_pair_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_refute_only_pairs_over_all_news_pairs_v1",
            false,
        ),
        (
            "dynamic_news_conflict_pair_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_conflicting_pairs_over_all_news_pairs_v1",
            false,
        ),
        (
            "dynamic_trading_passed_pair_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_passed_group_pairs_over_all_trading_pairs_v1",
            false,
        ),
        (
            "dynamic_business_member_fraction",
            ComparisonFeatureUnit::Fraction,
            "original_business_evidence_member_union_fraction_v1",
            true,
        ),
    ]
    .into_iter()
    .map(|(key, unit, formula, zero)| ComparisonFeatureDefinition {
        key: key.into(),
        unit,
        formula: formula.into(),
        family: ResearchFeatureFamily::DynamicLinks,
        known_absence_encoding: zero.then(|| "0".into()),
        not_applicable_encoding: (!zero).then(|| "0".into()),
    })
    .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonLinkPolarities {
    pub supports: usize,
    pub refutes: usize,
    pub conflict: usize,
    pub uncertain: usize,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonLinkTypeAudit {
    pub kind: LinkKind,
    pub source_rows: usize,
    pub observed_source_rows: Option<usize>,
    pub source_hint_rows: usize,
    pub matched_rows: usize,
    pub matched_hint_rows: usize,
    pub qualified_rows: usize,
    pub pairs: usize,
    pub matched_members: usize,
    pub fact_bound_pairs: usize,
    pub passed_group_pairs: usize,
    pub polarities: ComparisonLinkPolarities,
    /// Counts of all matching original rows, including omitted current-name hints.
    pub original_quality_rows: BTreeMap<String, usize>,
    pub matching_rows_hash: String,
    pub pairs_hash: String,
    pub coverage: ComparisonFeatureCoverage,
    pub missing_reason: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonLinkWindowAudit {
    pub report_id: Uuid,
    pub evidence_run_id: Uuid,
    pub original_root_hash: String,
    pub material_hash: String,
    pub observation_count: usize,
    pub link_count: usize,
    pub original_summary: ThemeSummary,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonLinkFeatures {
    pub observation_hash: String,
    pub original_members: usize,
    pub window: Option<ComparisonLinkWindowAudit>,
    pub types: Vec<ComparisonLinkTypeAudit>,
    pub cells: Vec<ComparisonFeatureCell>,
    pub limitations: Vec<String>,
    pub content_hash: String,
}
#[derive(Default, Serialize)]
struct Pair {
    rows: usize,
    supports: bool,
    refutes: bool,
    uncertain: bool,
    fact_bound: bool,
    passed_group: bool,
}
fn quality(quality: EvidenceQuality) -> &'static str {
    match quality {
        EvidenceQuality::ExplicitSecurityCode => "explicit_security_code",
        EvidenceQuality::VerifiedHistoricalName => "verified_historical_name",
        EvidenceQuality::CurrentNameHint => "current_name_hint",
        EvidenceQuality::UnvalidatedGroup => "unvalidated_group",
        EvidenceQuality::PassedRegisteredNull => "passed_registered_null",
        EvidenceQuality::BusinessSourceFact => "business_source_fact",
    }
}

pub fn link_features(
    input: &ComparisonLinkInput,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ComparisonLinkFeatures> {
    input.validate(rules)?;
    features_from_view(LinkInputView::from(input), inventory, rules, None)
}

fn features_from_view(
    input: LinkInputView<'_>,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
    prepared: Option<&PreparedLinkWindow<'_>>,
) -> Result<ComparisonLinkFeatures> {
    let members: BTreeSet<_> = input.observation.members.iter().collect();
    let mut source_rows = [0; 3];
    let mut source_hint_rows = [0; 3];
    let mut complete = [false; 3];
    let mut observed = [None; 3];
    let mut missing = [Some("original_link_window_unavailable"); 3];
    let mut matched: [Vec<&ThemeLinkRow>; 3] = std::array::from_fn(|_| Vec::new());
    let mut pairs: [BTreeMap<(String, String), Pair>; 3] = std::array::from_fn(|_| BTreeMap::new());
    let mut references = Vec::new();
    let mut window_audit = None;
    if let Some(w) = input.window {
        let valid = match prepared {
            Some(p) => p.memo.validated.for_observation(input.observation),
            None => validate_window(&input, w, inventory, rules)?,
        };
        source_rows = valid.counts;
        complete = valid.complete;
        missing = valid.missing;
        observed = w.observed_counts();
        references.push(w.source.clone());
        for row in &w.links {
            let e = &row.evidence;
            let i = kind_index(e.link_kind);
            source_hint_rows[i] += usize::from(e.quality == EvidenceQuality::CurrentNameHint);
            if !members.contains(&e.security_id) {
                continue;
            }
            matched[i].push(row);
            if e.quality == EvidenceQuality::CurrentNameHint {
                continue;
            }
            let pair = pairs[i]
                .entry((row.theme_id.clone(), e.security_id.clone()))
                .or_default();
            pair.rows += 1;
            match e.support {
                EvidenceSupport::Supports => pair.supports = true,
                EvidenceSupport::Refutes => pair.refutes = true,
                EvidenceSupport::Uncertain => pair.uncertain = true,
            }
            pair.fact_bound |= matches!(
                e.evidence,
                ThemeEvidenceRef::News {
                    fact_index: Some(_),
                    ..
                }
            );
            pair.passed_group |= e.quality == EvidenceQuality::PassedRegisteredNull;
        }
        window_audit = Some(ComparisonLinkWindowAudit {
            report_id: w.run.report_id,
            evidence_run_id: w.run.id,
            original_root_hash: w.run.prepared_hash.clone(),
            material_hash: match prepared {
                Some(p) => p.memo.material_hash.clone(),
                None => w.material_hash()?,
            },
            observation_count: w.observations.len(),
            link_count: w.links.len(),
            original_summary: w.run.summary.clone().expect("validated sealed summary"),
        });
    }
    let mut audits = Vec::new();
    for i in 0..3 {
        let mut polarities = ComparisonLinkPolarities::default();
        for p in pairs[i].values() {
            if p.supports && p.refutes {
                polarities.conflict += 1;
            } else if p.supports && !p.uncertain {
                polarities.supports += 1;
            } else if p.refutes && !p.uncertain {
                polarities.refutes += 1;
            } else {
                polarities.uncertain += 1;
            }
        }
        let mut qualities = BTreeMap::new();
        for row in &matched[i] {
            *qualities
                .entry(quality(row.evidence.quality).into())
                .or_default() += 1;
        }
        audits.push(ComparisonLinkTypeAudit {
            kind: KINDS[i],
            source_rows: source_rows[i],
            observed_source_rows: observed[i],
            source_hint_rows: source_hint_rows[i],
            matched_rows: matched[i].len(),
            matched_hint_rows: matched[i]
                .iter()
                .filter(|r| r.evidence.quality == EvidenceQuality::CurrentNameHint)
                .count(),
            qualified_rows: pairs[i].values().map(|p| p.rows).sum(),
            pairs: pairs[i].len(),
            matched_members: pairs[i]
                .keys()
                .map(|(_, s)| s)
                .collect::<BTreeSet<_>>()
                .len(),
            fact_bound_pairs: pairs[i].values().filter(|p| p.fact_bound).count(),
            passed_group_pairs: pairs[i].values().filter(|p| p.passed_group).count(),
            polarities,
            original_quality_rows: qualities,
            matching_rows_hash: content_hash(&matched[i])?,
            pairs_hash: content_hash(&pairs[i].iter().collect::<Vec<_>>())?,
            coverage: ComparisonFeatureCoverage {
                covered: source_rows[i],
                expected: complete[i].then_some(source_rows[i]),
            },
            missing_reason: missing[i].map(str::to_owned),
        });
    }
    let mut numbers = [Decimal::ZERO; 9];
    for i in 0..3 {
        numbers[i] = Decimal::from(audits[i].pairs);
    }
    if audits[0].pairs > 0 {
        for (i, count) in [
            audits[0].fact_bound_pairs,
            audits[0].polarities.supports,
            audits[0].polarities.refutes,
            audits[0].polarities.conflict,
        ]
        .into_iter()
        .enumerate()
        {
            numbers[i + 3] = n::divide(Decimal::from(count), numbers[0])?;
        }
    }
    if audits[1].pairs > 0 {
        numbers[7] = n::divide(Decimal::from(audits[1].passed_group_pairs), numbers[1])?;
    }
    if !members.is_empty() {
        numbers[8] = n::divide(
            Decimal::from(audits[2].matched_members),
            Decimal::from(members.len()),
        )?;
    }
    let mut cells = Vec::new();
    for (i, definition) in link_feature_definitions().iter().enumerate() {
        let kind = FIELD_KINDS[i];
        let value = if let Some(reason) = missing[kind] {
            ComparisonFeatureValue::Missing {
                reason: reason.into(),
            }
        } else if audits[kind].pairs > 0 {
            ComparisonFeatureValue::Observed {
                value: n::store(numbers[i]),
            }
        } else if definition.known_absence_encoding.is_some() {
            ComparisonFeatureValue::KnownAbsence {
                reason: "no_qualified_original_association_pairs".into(),
            }
        } else {
            ComparisonFeatureValue::NotApplicable {
                reason: "no_original_association_pair_denominator".into(),
            }
        };
        let cell = ComparisonFeatureCell {
            key: definition.key.clone(),
            value,
            coverage: audits[kind].coverage.clone(),
            sources: references.clone(),
        };
        cell.validate(definition, inventory, input.context, rules)?;
        cells.push(cell);
    }
    let mut out = ComparisonLinkFeatures {
        observation_hash: content_hash(&input.observation)?,
        original_members: members.len(),
        window: window_audit,
        types: audits,
        cells,
        limitations: vec![
            "matching_original_securities_does_not_merge_origins".into(),
            "evidence_support_is_not_economic_or_price_direction".into(),
            "pair_counts_are_not_independent_evidence_or_membership".into(),
            "original_exploratory_availability_policy_preserved_not_upgraded".into(),
        ],
        content_hash: String::new(),
    };
    bounded_encoding(&out, rules.maximum_sample_bytes)?;
    out.content_hash = content_hash(&("m4-link-features-v1", &out))?;
    bounded_encoding(&out, rules.maximum_sample_bytes)?;
    Ok(out)
}

#[cfg(test)]
#[path = "comparison_link_features_tests.rs"]
pub(crate) mod tests;
