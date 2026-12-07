//! Private transactional staging. Actual source/day/page authority belongs to the public adapter.
use super::*;
use crate::{
    application::{
        comparison_samples::ComparisonSampleBinding,
        validation_stratification::{
            ValidationStratifiedCandidate, ValidationUnsupportedClassification,
        },
    },
    domain::{episode_contract::digest, research_partitions::ResearchStage},
};
use std::collections::BTreeSet;

pub(super) struct DayInput<'a> {
    pub original: &'a ComparisonFeatureDayReceipt,
    pub hash: &'a str,
    pub market: &'a ComparisonFeatureCell,
    pub market_band: Band,
    pub historical: [&'a ValidationUnsupportedClassification; 2],
    pub candidates: &'a [ValidationStratifiedCandidate],
}
pub(super) struct PageInput<'a> {
    pub source: &'a str,
    pub ordinal: usize,
    pub hash: &'a str,
    pub rows: &'a [(&'a ComparisonSampleBinding, &'a str)],
}
#[derive(Debug, Serialize)]
struct Entry {
    day: usize,
    candidate: usize,
    accepted: bool,
}
#[derive(Debug, Serialize)]
pub(super) struct State {
    source: String,
    expected_counts: ResearchSampleCounts,
    expected_days: usize,
    pub days: Vec<ValidationStrataDayReference>,
    index: BTreeMap<String, Entry>,
    pub pages: usize,
    pub rows: Vec<ValidationStrataRow>,
    chain: String,
    pub purposes: BTreeMap<Purpose, ValidationStrataPurposeCounts>,
}
#[derive(Serialize)]
pub(super) struct PendingDay {
    day: ValidationStrataDayReference,
    index: BTreeMap<String, Entry>,
}
#[derive(Serialize)]
pub(super) struct PendingPage {
    rows: Vec<ValidationStrataRow>,
    ids: Vec<String>,
    chain: String,
    purposes: BTreeMap<Purpose, ValidationStrataPurposeCounts>,
}
impl PendingDay {
    pub fn retained_growth(&self) -> Result<usize> {
        let max = ValidationRules::baseline().maximum_frozen_bytes;
        budget(max, &[size(self, max)?, self.index.len() * 512, SCRATCH])
    }
}
impl PendingPage {
    pub fn retained_growth(&self) -> Result<usize> {
        let max = ValidationRules::baseline().maximum_frozen_bytes;
        budget(max, &[size(self, max)?, self.rows.len() * 256, SCRATCH])
    }
}
impl State {
    pub fn new(source: &str, counts: &ResearchSampleCounts, days: usize) -> Result<Self> {
        if !digest(source) || counts.registered > ValidationRules::baseline().maximum_samples {
            return Err(conflict("validation_strata_population_source").into());
        }
        Ok(Self {
            source: source.into(),
            expected_counts: counts.clone(),
            expected_days: days,
            days: Vec::new(),
            index: BTreeMap::new(),
            pages: 0,
            rows: Vec::new(),
            chain: initial_evaluation_chain(source)?,
            purposes: Purpose::ALL
                .into_iter()
                .map(|p| (p, ValidationStrataPurposeCounts::default()))
                .collect(),
        })
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        let max = ValidationRules::baseline().maximum_frozen_bytes;
        budget(
            max,
            &[
                size(self, max)?,
                self.index.len() * 512,
                self.rows.len() * 256,
                SCRATCH,
            ],
        )
    }
    pub fn prepare_day(
        &self,
        input: DayInput<'_>,
        tick: &mut impl FnMut() -> Result<()>,
    ) -> Result<PendingDay> {
        tick()?;
        let count = input.candidates.len();
        if self.pages != 0
            || self.days.len() >= self.expected_days
            || input.original.ordinal != self.days.len()
            || input.original.candidates != count
            || !digest(input.hash)
            || self
                .index
                .len()
                .checked_add(count)
                .is_none_or(|n| n > self.expected_counts.registered)
        {
            return Err(conflict("validation_strata_population_day").into());
        }
        let mut candidates = Vec::with_capacity(count);
        let mut index = BTreeMap::new();
        for (i, c) in input.candidates.iter().enumerate() {
            tick()?;
            if [&c.sample_id, &c.snapshot_id, &c.members_hash]
                .iter()
                .any(|h| !digest(h))
                || self.index.contains_key(&c.sample_id)
                || index.contains_key(&c.sample_id)
                || c.liquidity.observed_members > c.liquidity.expected_members
                || c.missing_members.len()
                    != c.liquidity.expected_members - c.liquidity.observed_members
            {
                return Err(conflict("validation_strata_population_candidate").into());
            }
            let mut reasons = BTreeMap::new();
            for gap in &c.missing_members {
                tick()?;
                *reasons.entry(gap.reason.clone()).or_insert(0) += 1;
            }
            candidates.push(ValidationStrataCandidate {
                sample_id: c.sample_id.clone(),
                snapshot_id: c.snapshot_id.clone(),
                members_hash: c.members_hash.clone(),
                population_member: c.population_member,
                member_count: c.liquidity.expected_members,
                observed_amounts: c.liquidity.observed_members,
                liquidity: c.liquidity.band,
                liquidity_reason: c.liquidity.reason.clone(),
                numerical_error: c.liquidity.numerical_error.clone(),
                missing_member_reasons: reasons,
            });
            index.insert(
                c.sample_id.clone(),
                Entry {
                    day: self.days.len(),
                    candidate: i,
                    accepted: false,
                },
            );
        }
        let historical = input.historical.map(|h| ValidationStrataHistory {
            band: h.band,
            status: h.status.into(),
            reason: h.reason.into(),
            original_capability: h.original_capability.clone(),
        });
        let day = ValidationStrataDayReference {
            original: input.original.clone(),
            classification_hash: input.hash.into(),
            market: input.market.clone(),
            market_band: input.market_band,
            historical,
            candidates,
        };
        tick()?;
        Ok(PendingDay { day, index })
    }
    pub fn commit_day(&mut self, pending: PendingDay) {
        self.index.extend(pending.index);
        self.days.push(pending.day);
    }
    pub fn prepare_page(
        &self,
        page: PageInput<'_>,
        tick: &mut impl FnMut() -> Result<()>,
    ) -> Result<PendingPage> {
        tick()?;
        if self.days.len() != self.expected_days
            || self.index.len() != self.expected_counts.registered
            || page.source != self.source
            || page.ordinal != self.pages
            || !digest(page.hash)
            || page.rows.is_empty()
            || page.rows.len() > 128
            || self
                .rows
                .len()
                .checked_add(page.rows.len())
                .is_none_or(|n| n > self.expected_counts.registered)
        {
            return Err(conflict("validation_strata_population_page").into());
        }
        let mut rows = Vec::with_capacity(page.rows.len());
        let mut ids = Vec::with_capacity(page.rows.len());
        let mut seen = BTreeSet::new();
        let mut purposes = self.purposes.clone();
        for (offset, (original, hash)) in page.rows.iter().enumerate() {
            tick()?;
            let e = self
                .index
                .get(&original.sample_id)
                .ok_or_else(|| conflict("validation_strata_population_row_candidate"))?;
            let day = &self.days[e.day];
            let c = &day.candidates[e.candidate];
            if e.accepted
                || !seen.insert(original.sample_id.as_str())
                || original.ordinal != self.rows.len() + offset
                || !digest(hash)
                || original.snapshot_id != c.snapshot_id
                || original.members_hash != c.members_hash
                || original.member_count != c.member_count
                || original.population_member != c.population_member
                || original.context != day.original.context
            {
                return Err(conflict("validation_strata_population_row_binding").into());
            }
            let purpose = Purpose::from_stage(original.isolation.stage);
            let known_label = original
                .outcome
                .label
                .as_ref()
                .is_some_and(|l| l.value.is_some());
            let counts = purposes.get_mut(&purpose).expect("all original purposes");
            counts.registered += 1;
            counts.population += usize::from(original.population_member);
            counts.known_labels += usize::from(known_label);
            counts.unknown_labels += usize::from(!known_label);
            counts.partition_eligible += usize::from(original.isolation.partition_eligible);
            rows.push(ValidationStrataRow {
                ordinal: original.ordinal,
                original_row_hash: (*hash).into(),
                day_ordinal: e.day,
                candidate_ordinal: e.candidate,
                purpose,
                known_label,
                partition_eligible: original.isolation.partition_eligible,
                original_group_id: original.dependency.combined_group_id.clone(),
            });
            ids.push(original.sample_id.clone());
        }
        let chain = extend_evaluation_chain(&self.chain, page.hash)?;
        tick()?;
        Ok(PendingPage {
            rows,
            ids,
            chain,
            purposes,
        })
    }
    pub fn commit_page(&mut self, pending: PendingPage) {
        for id in pending.ids {
            self.index
                .get_mut(&id)
                .expect("fully checked candidate")
                .accepted = true;
        }
        self.rows.extend(pending.rows);
        self.chain = pending.chain;
        self.purposes = pending.purposes;
        self.pages += 1;
    }
    pub fn validate_complete(
        &self,
        source: &str,
        counts: &ResearchSampleCounts,
        pages: usize,
        chain: &str,
        tick: &mut impl FnMut() -> Result<()>,
    ) -> Result<()> {
        tick()?;
        if source != self.source
            || counts != &self.expected_counts
            || pages != self.pages
            || chain != self.chain
            || self.days.len() != self.expected_days
            || self.index.len() != counts.registered
            || self.rows.len() != counts.registered
        {
            return Err(conflict("validation_strata_population_incomplete").into());
        }
        for e in self.index.values() {
            tick()?;
            if !e.accepted {
                return Err(conflict("validation_strata_population_missing_candidate").into());
            }
        }
        let mut registered = 0;
        let mut population = 0;
        for p in Purpose::ALL {
            tick()?;
            let c = &self.purposes[&p];
            registered += c.registered;
            population += c.population;
            if c.known_labels + c.unknown_labels != c.registered {
                return Err(conflict("validation_strata_population_denominator").into());
            }
            let stage = match p {
                Purpose::TrainDiagnostic => Some(ResearchStage::Train),
                Purpose::TuneDiagnostic => Some(ResearchStage::Tune),
                Purpose::CalibrationFit => Some(ResearchStage::Calibration),
                Purpose::TestEvaluation => Some(ResearchStage::Test),
                Purpose::OutsideRegisteredIntervals => None,
            };
            if let Some(stage) = stage {
                let expected = counts
                    .stages
                    .get(&stage)
                    .ok_or_else(|| conflict("validation_strata_population_stages"))?;
                if (
                    c.registered,
                    c.population,
                    c.known_labels,
                    c.unknown_labels,
                    c.partition_eligible,
                ) != (
                    expected.registered,
                    expected.population,
                    expected.known_labels,
                    expected.unknown_labels,
                    expected.partition_eligible,
                ) {
                    return Err(conflict("validation_strata_population_stage_counts").into());
                }
            } else if c.registered != counts.outside_partitions {
                return Err(conflict("validation_strata_population_outside_counts").into());
            }
        }
        if registered != counts.registered
            || population != counts.population
            || registered - population != counts.outside_population
        {
            return Err(conflict("validation_strata_population_counts").into());
        }
        tick()?;
        Ok(())
    }
}
