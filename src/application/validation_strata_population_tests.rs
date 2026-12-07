//! Synthetic private state only. Actual day/page/dependency authority is checked by reused PG flows.
use super::*;
use crate::{
    application::{
        comparison_samples::ComparisonSampleBinding,
        research_samples::ResearchStageSampleCounts,
        validation_stratification::{
            ValidationMemberAmountGap, ValidationStratifiedCandidate,
            ValidationUnsupportedClassification,
        },
    },
    domain::{
        comparison_features::{ComparisonFeatureCoverage, ComparisonFeatureValue},
        research_partitions::ResearchStage,
        validation_stratification::ValidationLiquidityClass,
    },
};
use state::{DayInput, PageInput, State};

struct Day {
    receipt: ComparisonFeatureDayReceipt,
    hash: String,
    candidates: Vec<ValidationStratifiedCandidate>,
    market: ComparisonFeatureCell,
    historical: ValidationUnsupportedClassification,
}
impl Day {
    fn input(&self) -> DayInput<'_> {
        DayInput {
            original: &self.receipt,
            hash: &self.hash,
            candidates: &self.candidates,
            market: &self.market,
            market_band: Band::Unknown,
            historical: [&self.historical, &self.historical],
        }
    }
}
struct Fixture {
    source: String,
    rows: Vec<ComparisonSampleBinding>,
    hashes: Vec<String>,
    days: Vec<Day>,
    counts: ResearchSampleCounts,
}
impl Fixture {
    fn repeated(n: usize) -> Self {
        let row = super::super::validation_cohorts::tests::common().bound_row(51);
        Self::new(vec![row.original().clone(); n])
    }
    fn mixed() -> Self {
        Self::new(
            super::super::validation_cohorts::tests::common()
                .bound_rows()
                .iter()
                .map(|r| r.original().clone())
                .collect(),
        )
    }
    fn new(mut rows: Vec<ComparisonSampleBinding>) -> Self {
        let source = "a".repeat(64);
        let mut counts = ResearchSampleCounts {
            registered: rows.len(),
            population: 0,
            outside_population: 0,
            outside_partitions: 0,
            stages: ResearchStage::ALL
                .into_iter()
                .map(|s| (s, ResearchStageSampleCounts::default()))
                .collect(),
        };
        let mut days: Vec<Day> = Vec::new();
        let mut hashes = Vec::new();
        for (i, row) in rows.iter_mut().enumerate() {
            row.ordinal = i;
            row.sample_id = format!("{:064x}", i + 1);
            row.partition.trigger.sample_id = row.sample_id.clone();
            row.dependency.input.sample_id = row.sample_id.clone();
            hashes.push(content_hash(&("synthetic-strata-row", i, &row)).unwrap());
            counts.population += usize::from(row.population_member);
            counts.outside_population += usize::from(!row.population_member);
            if let Some(stage) = row.isolation.stage {
                let c = counts.stages.get_mut(&stage).unwrap();
                c.registered += 1;
                c.population += usize::from(row.population_member);
                let known = row
                    .outcome
                    .label
                    .as_ref()
                    .is_some_and(|l| l.value.is_some());
                c.known_labels += usize::from(known);
                c.unknown_labels += usize::from(!known);
                c.partition_eligible += usize::from(row.isolation.partition_eligible);
            } else {
                counts.outside_partitions += 1;
            }
            let day = match days.iter().position(|d| d.receipt.context == row.context) {
                Some(d) => d,
                None => {
                    let d = days.len();
                    days.push(Day {
                        receipt: ComparisonFeatureDayReceipt {
                            ordinal: d,
                            candidate_day_hash: content_hash(&("candidate-day", d)).unwrap(),
                            context: row.context.clone(),
                            candidates: 0,
                            source_material_hashes: BTreeMap::new(),
                            content_hash: content_hash(&("day", d)).unwrap(),
                        },
                        hash: content_hash(&("classified-day", d)).unwrap(),
                        candidates: Vec::new(),
                        market: ComparisonFeatureCell {
                            key: "market_proxy_momentum_5".into(),
                            value: ComparisonFeatureValue::Missing {
                                reason: "original short history".into(),
                            },
                            coverage: ComparisonFeatureCoverage {
                                covered: 1,
                                expected: Some(5),
                            },
                            sources: vec![],
                        },
                        historical: ValidationUnsupportedClassification {
                            band: Band::Unknown,
                            status: "unsupported",
                            reason: "original_history_unavailable",
                            original_capability: None,
                        },
                    });
                    d
                }
            };
            let missing = i % 4 == 3;
            days[day].receipt.candidates += 1;
            days[day].candidates.push(ValidationStratifiedCandidate {
                sample_id: row.sample_id.clone(),
                snapshot_id: row.snapshot_id.clone(),
                population_member: row.population_member,
                members_hash: row.members_hash.clone(),
                liquidity: ValidationLiquidityClass {
                    band: [Band::Low, Band::Middle, Band::High, Band::Unknown][i % 4],
                    expected_members: row.member_count,
                    observed_members: if missing { 0 } else { row.member_count },
                    exact_total_cny: None,
                    reason: missing.then(|| "incomplete_original_member_amounts".into()),
                    numerical_error: None,
                },
                missing_members: if missing {
                    (0..row.member_count)
                        .map(|j| ValidationMemberAmountGap {
                            security_id: format!("TEST.{j:06}.SZ"),
                            reason: "original_member_amount_missing".into(),
                            source_status: Some("accepted".into()),
                            source_error: None,
                        })
                        .collect()
                } else {
                    vec![]
                },
            });
        }
        Self {
            source,
            rows,
            hashes,
            days,
            counts,
        }
    }
    fn state(&self) -> State {
        State::new(&self.source, &self.counts, self.days.len()).unwrap()
    }
    fn days(&self, state: &mut State) {
        for day in &self.days {
            let p = state.prepare_day(day.input(), &mut || Ok(())).unwrap();
            state.commit_day(p);
        }
    }
    fn page(&self, state: &mut State, start: usize, end: usize, ordinal: usize) -> String {
        let hash = content_hash(&("synthetic-page", ordinal, start, end)).unwrap();
        let rows: Vec<_> = self.rows[start..end]
            .iter()
            .zip(&self.hashes[start..end])
            .map(|(r, h)| (r, h.as_str()))
            .collect();
        let p = state
            .prepare_page(
                PageInput {
                    source: &self.source,
                    ordinal,
                    hash: &hash,
                    rows: &rows,
                },
                &mut || Ok(()),
            )
            .unwrap();
        state.commit_page(p);
        hash
    }
    fn complete(&self) -> (State, String) {
        let mut state = self.state();
        self.days(&mut state);
        let mut chain = initial_evaluation_chain(&self.source).unwrap();
        for (i, start) in (0..self.rows.len()).step_by(128).enumerate() {
            let hash = self.page(&mut state, start, (start + 128).min(self.rows.len()), i);
            chain = extend_evaluation_chain(&chain, &hash).unwrap();
        }
        state
            .validate_complete(&self.source, &self.counts, state.pages, &chain, &mut || {
                Ok(())
            })
            .unwrap();
        (state, chain)
    }
}

#[test]
fn complete_cross_128_population_keeps_each_original_candidate_and_group() {
    let f = Fixture::repeated(129);
    let (s, _) = f.complete();
    assert_eq!(s.pages, 2);
    assert_eq!(s.rows.len(), 129);
    assert_eq!(s.purposes[&Purpose::TestEvaluation].registered, 129);
    for (i, row) in s.rows.iter().enumerate() {
        let c = &s.days[row.day_ordinal].candidates[row.candidate_ordinal];
        assert_eq!(c.sample_id, f.rows[i].sample_id);
        assert_eq!(row.original_row_hash, f.hashes[i]);
        assert_eq!(
            row.original_group_id,
            f.rows[i].dependency.combined_group_id
        );
        assert_eq!(
            c.liquidity,
            [Band::Low, Band::Middle, Band::High, Band::Unknown][i % 4]
        );
        assert_eq!(
            c.missing_member_reasons.values().sum::<usize>(),
            c.member_count - c.observed_amounts
        );
    }
    assert_eq!(s.days[0].market, f.days[0].market);
    assert_eq!(s.days[0].historical[0].status, "unsupported");
}
#[test]
fn complete_ledger_retains_five_purposes_unknown_labels_and_original_exclusions() {
    let f = Fixture::mixed();
    let (s, _) = f.complete();
    for purpose in Purpose::ALL {
        assert!(s.purposes[&purpose].registered > 0, "{purpose:?}");
    }
    assert!(s.rows.iter().any(|r| !r.known_label));
    assert!(s.rows.iter().any(|r| !r.partition_eligible));
    assert_eq!(s.rows.len(), f.rows.len());
    assert_eq!(
        s.purposes.values().map(|c| c.registered).sum::<usize>(),
        f.counts.registered
    );
    assert_eq!(
        s.purposes.values().map(|c| c.population).sum::<usize>(),
        f.counts.population
    );
    for (i, r) in s.rows.iter().enumerate() {
        assert_eq!(r.purpose, Purpose::from_stage(f.rows[i].isolation.stage));
    }
}
#[test]
fn zero_population_still_requires_every_original_empty_day() {
    let template = Fixture::repeated(1);
    let mut f = Fixture::repeated(0);
    let mut day = template.days.into_iter().next().unwrap();
    day.candidates.clear();
    day.receipt.candidates = 0;
    f.days.push(day);
    let mut s = f.state();
    let chain = initial_evaluation_chain(&f.source).unwrap();
    assert!(
        s.validate_complete(&f.source, &f.counts, 0, &chain, &mut || Ok(()))
            .is_err()
    );
    f.days(&mut s);
    s.validate_complete(&f.source, &f.counts, 0, &chain, &mut || Ok(()))
        .unwrap();
    assert!(s.rows.is_empty());
    assert_eq!(s.days.len(), 1);
    assert!(
        s.purposes
            .values()
            .all(|c| c == &ValidationStrataPurposeCounts::default())
    );
    assert!(
        s.prepare_page(
            PageInput {
                source: &f.source,
                ordinal: 0,
                hash: &"b".repeat(64),
                rows: &[]
            },
            &mut || Ok(())
        )
        .is_err()
    );
}
#[test]
fn missing_day_duplicate_candidates_or_incomplete_day_never_advance() {
    let mut f = Fixture::repeated(2);
    let mut s = f.state();
    let before = content_hash(&s).unwrap();
    for case in 0..3 {
        let original = f.days[0].receipt.clone();
        match case {
            0 => f.days[0].receipt.ordinal += 1,
            1 => f.days[0].receipt.candidates -= 1,
            _ => f.days[0].receipt.candidates += 1,
        }
        assert!(s.prepare_day(f.days[0].input(), &mut || Ok(())).is_err());
        f.days[0].receipt = original;
        assert_eq!(content_hash(&s).unwrap(), before);
    }
    let id = f.days[0].candidates[1].sample_id.clone();
    f.days[0].candidates[1].sample_id = f.days[0].candidates[0].sample_id.clone();
    assert!(s.prepare_day(f.days[0].input(), &mut || Ok(())).is_err());
    f.days[0].candidates[1].sample_id = id;
    let rows = [(&f.rows[0], f.hashes[0].as_str())];
    assert!(
        s.prepare_page(
            PageInput {
                source: &f.source,
                ordinal: 0,
                hash: &"b".repeat(64),
                rows: &rows
            },
            &mut || Ok(())
        )
        .is_err()
    );
    let p = s.prepare_day(f.days[0].input(), &mut || Ok(())).unwrap();
    s.commit_day(p);
    assert!(s.prepare_day(f.days[0].input(), &mut || Ok(())).is_err());
}
#[test]
fn page_binding_checks_original_member_identity_population_clock_and_order() {
    let f = Fixture::repeated(2);
    let mut s = f.state();
    f.days(&mut s);
    let before = content_hash(&s).unwrap();
    for case in 0..9 {
        let mut row = f.rows[0].clone();
        match case {
            0 => row.sample_id = "f".repeat(64),
            1 => row.ordinal += 1,
            2 => row.snapshot_id = "f".repeat(64),
            3 => row.members_hash = "f".repeat(64),
            4 => row.member_count += 1,
            5 => row.population_member = !row.population_member,
            6 => row.context.trigger_at += chrono::Duration::microseconds(1),
            7 => row.context.mode = crate::domain::time::Mode::StrictLive,
            _ => row.context.provenance = crate::domain::record::Provenance::Source,
        }
        let rows = [(&row, f.hashes[0].as_str())];
        assert!(
            s.prepare_page(
                PageInput {
                    source: &f.source,
                    ordinal: 0,
                    hash: &"b".repeat(64),
                    rows: &rows
                },
                &mut || Ok(())
            )
            .is_err(),
            "{case}"
        );
        assert_eq!(content_hash(&s).unwrap(), before);
    }
    let rows = [
        (&f.rows[0], f.hashes[0].as_str()),
        (&f.rows[0], f.hashes[0].as_str()),
    ];
    assert!(
        s.prepare_page(
            PageInput {
                source: &f.source,
                ordinal: 0,
                hash: &"b".repeat(64),
                rows: &rows
            },
            &mut || Ok(())
        )
        .is_err()
    );
}
#[test]
fn pages_cannot_repeat_reorder_change_source_or_finish_a_prefix() {
    let f = Fixture::repeated(129);
    let mut s = f.state();
    f.days(&mut s);
    let rows: Vec<_> = f
        .rows
        .iter()
        .zip(&f.hashes)
        .map(|(r, h)| (r, h.as_str()))
        .collect();
    for (source, ordinal, input) in [
        (&f.source, 1, &rows[128..]),
        (&"f".repeat(64), 0, &rows[..128]),
        (&f.source, 0, &rows[..]),
    ] {
        assert!(
            s.prepare_page(
                PageInput {
                    source,
                    ordinal,
                    hash: &"b".repeat(64),
                    rows: input
                },
                &mut || Ok(())
            )
            .is_err()
        );
    }
    let hash = f.page(&mut s, 0, 128, 0);
    let chain =
        extend_evaluation_chain(&initial_evaluation_chain(&f.source).unwrap(), &hash).unwrap();
    assert!(
        s.validate_complete(&f.source, &f.counts, 1, &chain, &mut || Ok(()))
            .is_err()
    );
    assert!(
        s.prepare_page(
            PageInput {
                source: &f.source,
                ordinal: 0,
                hash: &hash,
                rows: &rows[..128]
            },
            &mut || Ok(())
        )
        .is_err()
    );
    assert!(
        s.prepare_page(
            PageInput {
                source: &f.source,
                ordinal: 1,
                hash: &hash,
                rows: &rows[..1]
            },
            &mut || Ok(())
        )
        .is_err()
    );
}
#[test]
fn last_cancellation_never_returns_pending_day_or_page_and_preserves_state() {
    let f = Fixture::repeated(3);
    let mut s = f.state();
    let mut count = 0;
    s.prepare_day(f.days[0].input(), &mut || {
        count += 1;
        Ok(())
    })
    .unwrap();
    let before = content_hash(&s).unwrap();
    let mut calls = 0;
    assert!(
        s.prepare_day(f.days[0].input(), &mut || {
            calls += 1;
            if calls == count {
                Err(super::super::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .is_err()
    );
    assert_eq!(content_hash(&s).unwrap(), before);
    f.days(&mut s);
    let rows: Vec<_> = f
        .rows
        .iter()
        .zip(&f.hashes)
        .map(|(r, h)| (r, h.as_str()))
        .collect();
    let hash = "b".repeat(64);
    let mut count = 0;
    s.prepare_page(
        PageInput {
            source: &f.source,
            ordinal: 0,
            hash: &hash,
            rows: &rows,
        },
        &mut || {
            count += 1;
            Ok(())
        },
    )
    .unwrap();
    for stop in [1, 2, count] {
        let before = content_hash(&s).unwrap();
        let mut calls = 0;
        assert!(
            s.prepare_page(
                PageInput {
                    source: &f.source,
                    ordinal: 0,
                    hash: &hash,
                    rows: &rows
                },
                &mut || {
                    calls += 1;
                    if calls == stop {
                        Err(super::super::error::AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                }
            )
            .is_err()
        );
        assert_eq!(content_hash(&s).unwrap(), before);
    }
}
#[test]
fn completion_checks_original_scan_full_counts_chain_and_each_purpose() {
    let f = Fixture::mixed();
    let (mut s, chain) = f.complete();
    for (source, pages, root) in [
        (&"f".repeat(64), s.pages, &chain),
        (&f.source, s.pages + 1, &chain),
        (&f.source, s.pages, &"f".repeat(64)),
    ] {
        assert!(
            s.validate_complete(source, &f.counts, pages, root, &mut || Ok(()))
                .is_err()
        );
    }
    let original = s.purposes.clone();
    for p in Purpose::ALL {
        s.purposes.get_mut(&p).unwrap().known_labels += 1;
        assert!(
            s.validate_complete(&f.source, &f.counts, s.pages, &chain, &mut || Ok(()))
                .is_err()
        );
        s.purposes = original.clone();
    }
    let mut calls = 0;
    s.validate_complete(&f.source, &f.counts, s.pages, &chain, &mut || {
        calls += 1;
        Ok(())
    })
    .unwrap();
    let mut at = 0;
    assert!(
        s.validate_complete(&f.source, &f.counts, s.pages, &chain, &mut || {
            at += 1;
            if at == calls {
                Err(super::super::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .is_err()
    );
}
#[test]
fn inherited_visits_cannot_rewind_and_both_admission_budgets_remain_exact() {
    assert!(prefix(9, 10).is_err());
    assert_eq!(prefix(10, 10).unwrap(), 10);
    let max = ValidationRules::baseline().maximum_visits;
    assert!(prefix(usize::MAX, 10).is_err());
    let mut v = max - 1;
    tick(&mut v, &|| Ok(())).unwrap();
    assert_eq!(v, max);
    assert!(tick(&mut v, &|| Ok(())).is_err());
    let f = Fixture::repeated(3);
    let (s, _) = f.complete();
    let held = s.retained_bytes().unwrap();
    let max = ValidationRules::baseline().maximum_frozen_bytes;
    assert_eq!(budget(max, &[max - held, held]).unwrap(), max);
    assert!(budget(max, &[max - held + 1, held]).is_err());
    let mut counts = f.counts.clone();
    counts.registered = ValidationRules::baseline().maximum_samples + 1;
    assert!(State::new(&f.source, &counts, 1).is_err());
}
