//! Independent expectations from physical frozen pages and committed original bodies.
use super::*;
use chrono::{DateTime, Utc};
#[path = "validation_comparison_use_fixture.rs"]
mod positive;
use dx::application::{
    validation_comparison_model_history::ValidationComparisonModelHistory,
    validation_comparison_uses::{ValidationComparisonUses, prepare_validation_comparison_uses},
};
use dx::domain::{
    research_capabilities::ResearchBaseline, research_partitions::ResearchStage,
    validation_rules::ValidationRules,
};
use std::collections::BTreeMap;
#[derive(Clone, Copy)]
enum Select {
    All,
    Known,
    Eligible,
    None,
    Possible,
}
struct Expected<'a> {
    phase: &'static str,
    stage: Option<ResearchStage>,
    baseline: Option<ResearchBaseline>,
    penalty: Option<&'a str>,
    receipt: Option<&'a Value>,
    first: usize,
    count: usize,
    select: Select,
}
impl<'a> Expected<'a> {
    fn new(
        phase: &'static str,
        stage: Option<ResearchStage>,
        count: usize,
        select: Select,
    ) -> Self {
        Self {
            phase,
            stage,
            baseline: None,
            penalty: None,
            receipt: None,
            first: 0,
            count,
            select,
        }
    }
    fn published(mut self, receipt: &'a Value) -> Self {
        self.receipt = Some(receipt);
        self
    }
    fn model(mut self, baseline: ResearchBaseline, penalty: Option<&'a str>) -> Self {
        self.baseline = Some(baseline);
        self.penalty = penalty;
        self
    }
}
async fn receipts(pool: &PgPool, table: &'static str, id: Uuid) -> Vec<Value> {
    sqlx::query_scalar(AssertSqlSafe(format!("SELECT jsonb_build_object('ordinal',p.ordinal,'generation',p.generation,'committed_at',p.committed_at,'receipt_at',u.committed_at,'content_hash',p.content_hash,'content',p.content) FROM {table} p JOIN m1_committed_unit u ON u.job_id=p.job_id AND u.ordinal=p.ordinal WHERE p.job_id=$1 ORDER BY p.ordinal")))
        .bind(id).fetch_all(pool).await.unwrap()
}
struct OriginalRow {
    stage: Option<ResearchStage>,
    label: usize,
    mask: u8,
}
struct Check<'a> {
    history: &'a ValidationComparisonModelHistory,
    audit: &'a ValidationComparisonUses<'a>,
    source: usize,
    rows: Vec<OriginalRow>,
    at: DateTime<Utc>,
    header: String,
    count: usize,
    overlaps: usize,
}
impl Check<'_> {
    fn accept(&mut self, expected: Expected<'_>) {
        let source = &self.history.sources()[self.source];
        let id = source.context().job_id;
        let unit = expected
            .receipt
            .map(|r| r["ordinal"].as_u64().unwrap() as usize);
        let actual: Vec<_> = self
            .audit
            .uses()
            .iter()
            .filter(|u| {
                u.job_id() == id
                    && serde_json::to_value(u.phase()).unwrap() == expected.phase
                    && u.baseline() == expected.baseline
                    && u.penalty() == expected.penalty
                    && u.original_stage() == expected.stage
                    && u.receipt().map(|r| {
                        serde_json::to_value(r).unwrap()["ordinal"]
                            .as_u64()
                            .unwrap() as usize
                    }) == unit
            })
            .collect();
        assert_eq!(
            actual.len(),
            1,
            "{} {:?} {:?} {:?} {:?}",
            expected.phase,
            expected.baseline,
            expected.penalty,
            expected.stage,
            unit
        );
        let actual = actual[0];
        self.count += 1;
        let body = serde_json::to_value(actual).unwrap();
        assert_eq!(actual.source_index(), self.source);
        assert_eq!(body["first_sample"], expected.first);
        assert_eq!(body["scope_samples"], expected.count);
        if let Some(receipt) = expected.receipt {
            assert_eq!(body["body_hash"], receipt["content_hash"]);
            for key in ["ordinal", "generation", "content_hash"] {
                assert_eq!(body["receipt"][key], receipt[key]);
            }
            for (a, b) in [
                ("committed_at", "committed_at"),
                ("receipt_committed_at", "receipt_at"),
            ] {
                assert_eq!(
                    serde_json::from_value::<DateTime<Utc>>(body["receipt"][a].clone()).unwrap(),
                    serde_json::from_value::<DateTime<Utc>>(receipt[b].clone()).unwrap()
                );
            }
            assert_eq!(
                actual.used_at(),
                serde_json::from_value::<DateTime<Utc>>(receipt["receipt_at"].clone()).unwrap()
            );
        } else {
            assert!(body["receipt"].is_null());
            assert_eq!(actual.used_at(), self.at);
            assert_eq!(body["body_hash"], self.header);
        }
        let bit = expected
            .baseline
            .map(|b| ResearchBaseline::ALL.iter().position(|v| *v == b).unwrap());
        let mut labels = [0usize; 3];
        let (mut eligible, mut selected, mut overlaps) = (0, 0, 0);
        let mut keys = BTreeMap::new();
        for (offset, row) in self.rows[expected.first..expected.first + expected.count]
            .iter()
            .enumerate()
        {
            if row.stage != expected.stage {
                continue;
            }
            labels[row.label] += 1;
            let ok = match bit {
                Some(b) => row.mask & (1 << b) != 0,
                None => !matches!(expected.select, Select::Known) || row.label == 0,
            };
            eligible += usize::from(ok);
            let select = match expected.select {
                Select::All => true,
                Select::Known => row.label == 0,
                Select::Eligible | Select::Possible => ok,
                Select::None => false,
            };
            if !select {
                continue;
            }
            selected += 1;
            let original = &source.original().rows()[expected.first + offset];
            if let Some(index) = original.scope_source() {
                overlaps += 1;
                keys.insert(original.key(), index);
            }
        }
        assert_eq!(actual.original_rows(), labels.iter().sum::<usize>());
        assert_eq!(*actual.label_counts(), labels);
        assert_eq!(actual.eligible_rows(), eligible);
        assert_eq!(actual.scope_rows(), selected);
        assert_eq!(
            actual.used_rows(),
            if matches!(expected.select, Select::Possible) {
                None
            } else {
                Some(selected)
            }
        );
        assert_eq!(
            body["scope"],
            match expected.select {
                Select::Possible => "possible",
                Select::None => "not_executed",
                _ => "confirmed",
            }
        );
        assert_eq!(actual.overlap_physical_rows(), overlaps);
        assert_eq!(
            actual
                .observations()
                .iter()
                .map(|o| (o.key(), o.scope_source()))
                .collect::<Vec<_>>(),
            keys.into_iter().collect::<Vec<_>>()
        );
        self.overlaps += actual.observations().len();
    }
}
pub(super) async fn assert_projection(pool: &PgPool, history: &ValidationComparisonModelHistory) {
    let audit =
        prepare_validation_comparison_uses(history, 0, history.reference_visits(), &|| Ok(()))
            .unwrap();
    let mut count = 0;
    let mut overlaps = 0;
    for (index, source) in history.sources().iter().enumerate() {
        let id = source.context().job_id;
        let (at,header):(DateTime<Utc>,String)=sqlx::query_as("SELECT j.created_at,i.header_hash FROM m1_job j JOIN comparison_intent i ON i.job_id=j.id WHERE j.id=$1").bind(id).fetch_one(pool).await.unwrap();
        let pages: Vec<Value> = sqlx::query_scalar(
            "SELECT content FROM comparison_input WHERE job_id=$1 ORDER BY ordinal",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .unwrap();
        let mut rows = vec![];
        for page in pages {
            for (row, cohort) in page["features"]
                .as_array()
                .unwrap()
                .iter()
                .zip(page["cohorts"].as_array().unwrap())
            {
                let original = &row["original"];
                let label = &original["outcome"]["label"];
                let mut mask = 0;
                for (bit, baseline) in ResearchBaseline::ALL.into_iter().enumerate() {
                    let b = serde_json::to_value(baseline).unwrap();
                    if cohort["selection"]["models"][b.as_str().unwrap()]["label_use_eligible"]
                        == true
                    {
                        mask |= 1 << bit;
                    }
                }
                rows.push(OriginalRow {
                    stage: serde_json::from_value(original["isolation"]["stage"].clone()).unwrap(),
                    label: if label.is_null() {
                        2
                    } else if label["value"].is_null() {
                        1
                    } else {
                        0
                    },
                    mask,
                });
            }
        }
        let n = rows.len();
        assert_eq!(n, source.original().rows().len());
        let mut check = Check {
            history,
            audit: &audit,
            source: index,
            rows,
            at,
            header,
            count: 0,
            overlaps: 0,
        };
        let purposes = [
            Some(ResearchStage::Train),
            Some(ResearchStage::Tune),
            Some(ResearchStage::Calibration),
            Some(ResearchStage::Test),
            None,
        ];
        for stage in purposes {
            check.accept(Expected::new("frozen_labels", stage, n, Select::Known));
        }
        for receipt in receipts(pool, "comparison_training", id).await {
            for baseline in ResearchBaseline::ALL[1..].iter().copied() {
                let b = serde_json::to_value(baseline).unwrap();
                assert!(!receipt["content"]["scales"][b.as_str().unwrap()].is_null());
                check.accept(
                    Expected::new("scaling", Some(ResearchStage::Train), n, Select::Eligible)
                        .published(&receipt)
                        .model(baseline, None),
                );
            }
        }
        for receipt in receipts(pool, "comparison_statistics_batch", id).await {
            let body = &receipt["content"];
            for baseline in ResearchBaseline::ALL[1..].iter().copied() {
                let b = serde_json::to_value(baseline).unwrap();
                let model = &body["models"][b.as_str().unwrap()];
                let select = if model["status"] == "calculated" {
                    if model["scale_status"] == "ready" {
                        Select::Eligible
                    } else {
                        Select::None
                    }
                } else if model["stage"] == "scaling" {
                    Select::None
                } else {
                    Select::Possible
                };
                for stage in [ResearchStage::Train, ResearchStage::Tune] {
                    let mut expected = Expected::new(
                        "statistics",
                        Some(stage),
                        body["samples"].as_u64().unwrap() as usize,
                        select,
                    )
                    .published(&receipt)
                    .model(baseline, None);
                    expected.first = body["first_sample"].as_u64().unwrap() as usize;
                    check.accept(expected);
                }
            }
        }
        for receipt in receipts(pool, "comparison_model", id).await {
            let body = &receipt["content"];
            let baseline: ResearchBaseline =
                serde_json::from_value(body["baseline"].clone()).unwrap();
            let model = &body["model"];
            if baseline == ResearchBaseline::B0 {
                check.accept(
                    Expected::new(
                        "historical_control",
                        Some(ResearchStage::Train),
                        n,
                        Select::Eligible,
                    )
                    .published(&receipt)
                    .model(baseline, None),
                );
                continue;
            }
            let candidates = &model["candidates"]["result"];
            let tuning = &model["tuning"]["result"];
            if candidates["status"] == "calculated" {
                let original = &candidates["candidates"];
                for fit in original["candidates"].as_array().unwrap() {
                    check.accept(
                        Expected::new(
                            "candidate_fit",
                            Some(ResearchStage::Train),
                            n,
                            if fit["status"] == "training_unavailable" {
                                Select::None
                            } else {
                                Select::Eligible
                            },
                        )
                        .published(&receipt)
                        .model(baseline, fit["penalty"].as_str()),
                    );
                }
                let selected = &tuning["selection"];
                let used = selected["used_samples"].as_u64().unwrap();
                check.accept(
                    Expected::new(
                        "tuning_inputs",
                        Some(ResearchStage::Tune),
                        n,
                        if used > 0 {
                            Select::Eligible
                        } else {
                            Select::None
                        },
                    )
                    .published(&receipt)
                    .model(baseline, None),
                );
                for loss in selected["losses"].as_array().unwrap() {
                    let attempted = loss["scored_samples"].as_u64().unwrap()
                        + loss["failed_samples"].as_u64().unwrap();
                    check.accept(
                        Expected::new(
                            "candidate_score",
                            Some(ResearchStage::Tune),
                            n,
                            if attempted > 0 {
                                Select::Eligible
                            } else {
                                Select::None
                            },
                        )
                        .published(&receipt)
                        .model(baseline, loss["penalty"].as_str()),
                    );
                }
            } else {
                for (phase, stage) in [
                    ("candidate_preparation", ResearchStage::Train),
                    ("tuning_inputs", ResearchStage::Tune),
                ] {
                    check.accept(
                        Expected::new(phase, Some(stage), n, Select::None)
                            .published(&receipt)
                            .model(baseline, None),
                    );
                }
            }
        }
        for receipt in receipts(pool, "comparison_prediction_batch", id).await {
            let body = &receipt["content"];
            for stage in purposes {
                let mut expected = Expected::new(
                    "prediction_batch",
                    stage,
                    body["samples"].as_array().unwrap().len(),
                    Select::All,
                )
                .published(&receipt);
                expected.first = body["first_sample"].as_u64().unwrap() as usize;
                check.accept(expected);
            }
        }
        for receipt in receipts(pool, "comparison_result", id).await {
            for stage in purposes {
                check.accept(Expected::new("summary", stage, n, Select::All).published(&receipt));
            }
        }
        count += check.count;
        overlaps += check.overlaps;
    }
    assert_eq!(audit.uses().len(), count);
    let increments = audit.reference_visits() - history.reference_visits();
    let root = audit.content_hash().to_owned();
    drop(audit);
    let maximum = ValidationRules::baseline();
    let exact = prepare_validation_comparison_uses(
        history,
        0,
        maximum.maximum_visits - increments,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(exact.reference_visits(), maximum.maximum_visits);
    assert_eq!(exact.content_hash(), root);
    drop(exact);
    assert_eq!(
        prepare_validation_comparison_uses(
            history,
            0,
            maximum.maximum_visits - increments + 1,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    println!(
        "actual comparison uses: {count} original use records, {overlaps} canonical overlaps; all physical pages/model outcomes/receipts and exact ranges independently verified"
    );
}
