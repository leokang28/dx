//! Synthetic closed-token assembly boundaries; actual body provenance is covered in PG.
use super::*;
use crate::domain::{
    market_rules::CalendarSnapshot,
    record::Provenance,
    research_capabilities::{ResearchCapabilityDay, derive_capabilities},
    research_request::ResearchResponse,
    research_rules::ResearchRules,
    time::Mode,
};
use chrono::{DateTime, Duration, Utc};

fn plan() -> PriceSelection {
    let at: DateTime<Utc> = "2026-11-19T08:00:00Z".parse().unwrap();
    let days = BTreeMap::from([(at.date_naive(), true)]);
    let h = "a".repeat(64);
    PriceSelection {
        original: ResearchReadContext {
            job_id: uuid::Uuid::from_u128(1),
            read_as_of: at,
            registered_at: at,
            build_fingerprint: h.clone(),
            business_hash: h.clone(),
            preparation_hash: h.clone(),
            source_index_hash: h.clone(),
            rule_version: ResearchRules::baseline().version,
            rule_hash: ResearchRules::baseline().content_hash().unwrap(),
            target_hash: h.clone(),
            partitions_hash: h.clone(),
            through_batches: 1,
            result_hash: Some(h.clone()),
            view_hash: h.clone(),
        },
        ordinal: 0,
        candidate_day_hash: h,
        context: ComparisonFeatureContext {
            trigger_at: at,
            mode: Mode::Exploratory,
            provenance: Provenance::Synthetic,
        },
        calendar: CalendarSnapshot {
            version: "synthetic".into(),
            source: "synthetic".into(),
            observed_at: at,
            from: at.date_naive(),
            to: (at + Duration::days(1)).date_naive(),
            source_content_hash: content_hash(&days).unwrap(),
            days,
        },
        candidates: vec![ComparisonPriceCandidate {
            sample_id: "b".repeat(64),
            snapshot_id: "c".repeat(64),
            members: vec![],
            population_member: false,
        }],
        window: vec![],
        codes: Default::default(),
    }
}
fn capabilities() -> ResearchCapabilities {
    derive_capabilities(
        vec![ResearchCapabilityDay {
            source_day_hash: "a".repeat(64),
            as_of: plan().context.trigger_at,
            mode: Mode::Exploratory,
            provenance: Provenance::Synthetic,
            families: ResearchFeatureFamily::ALL
                .into_iter()
                .map(|f| {
                    (
                        f,
                        ResearchCapabilityEvidence::Missing {
                            reason: "synthetic_missing_source".into(),
                        },
                    )
                })
                .collect(),
        }],
        &ResearchResponse::Continuous {},
        "0123456789abcdef",
        &ResearchRules::baseline(),
    )
    .unwrap()
}
fn builder(maximum: usize) -> FeatureDayBuilder {
    FeatureDayBuilder::new(plan(), &capabilities(), maximum).unwrap()
}
fn empty_plan() -> PriceSelection {
    let mut plan = plan();
    plan.candidates.clear();
    plan
}
fn empty_builder(maximum: usize) -> FeatureDayBuilder {
    FeatureDayBuilder::new(empty_plan(), &capabilities(), maximum).unwrap()
}
fn price(p: PriceSelection) -> OriginalFeatureMaterial {
    OriginalFeatureMaterial::Price(Box::new(
        ComparisonPriceDay::from_verified(
            p,
            vec![],
            ComparisonRules::baseline().maximum_frozen_bytes,
        )
        .unwrap(),
    ))
}
fn error(result: Result<FeatureDayBuilder>) -> super::super::error::AppError {
    match result {
        Ok(_) => panic!("invalid family was accepted"),
        Err(e) => e,
    }
}

#[test]
fn comparison_feature_assembly_rejects_incomplete_and_wrong_family_order() {
    let max = ComparisonRules::baseline().maximum_frozen_bytes;
    assert_eq!(
        builder(max).finish().unwrap_err().code(),
        "context_conflict"
    );
    let market = ComparisonMarketSourceDay::from_verified(plan(), vec![], max).unwrap();
    assert_eq!(
        error(builder(max).accept(OriginalFeatureMaterial::Market(Box::new(market)), || Ok(())))
            .code(),
        "context_conflict"
    );
    let first = empty_builder(max)
        .accept(price(empty_plan()), || Ok(()))
        .unwrap();
    assert!(first.value.samples.is_empty());
    assert_eq!(
        error(first.accept(price(empty_plan()), || Ok(()))).code(),
        "context_conflict"
    );
    assert_eq!(
        empty_builder(max)
            .accept(price(empty_plan()), || Ok(()))
            .unwrap()
            .finish()
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

#[test]
fn comparison_feature_assembly_rejects_cross_day_root_member_and_population_changes() {
    let max = ComparisonRules::baseline().maximum_frozen_bytes;
    for variant in 0..6 {
        let mut changed = plan();
        match variant {
            0 => changed.ordinal = 1,
            1 => changed.candidate_day_hash = "d".repeat(64),
            2 => changed.original.view_hash = "e".repeat(64),
            3 => changed.candidates[0].members.push("TEST.000001.SZ".into()),
            4 => changed.candidates[0].population_member = true,
            _ => changed.candidates.clear(),
        }
        assert_eq!(
            error(builder(max).accept(price(changed), || Ok(()))).code(),
            "context_conflict",
            "variant {variant}"
        );
    }
}

#[test]
fn comparison_feature_assembly_accumulated_and_projection_bytes_share_one_allowance() {
    let max = ComparisonRules::baseline().maximum_frozen_bytes;
    let prefix_bytes = size(&builder(max).value, max).unwrap();
    let raw_bytes = size(&price(plan()), max).unwrap();
    let just_individual = prefix_bytes.max(raw_bytes);
    // Both objects fit independently, but they are alive together during acceptance.
    assert_eq!(
        error(builder(just_individual).accept(price(plan()), || Ok(()))).code(),
        "capacity_exceeded"
    );
    // The result workspace is part of the same allowance, not an extra per-family MiB.
    let below_workspace =
        prefix_bytes + raw_bytes + ComparisonRules::baseline().maximum_sample_bytes - 1;
    assert_eq!(
        error(builder(below_workspace).accept(price(plan()), || Ok(()))).code(),
        "capacity_exceeded"
    );
    // The empty original day can retain its price proof, but still cannot finish
    // until the other six actual families have been checked.
    assert!(
        empty_builder(max)
            .accept(price(empty_plan()), || Ok(()))
            .is_ok()
    );
}

#[test]
fn comparison_feature_assembly_incremental_bytes_match_real_utf8_encoding_and_reject_before_growth()
{
    use crate::domain::comparison_features::{ComparisonFeatureCoverage, ComparisonFeatureValue};
    let max = ComparisonRules::baseline().maximum_frozen_bytes;
    let cell = ComparisonFeatureCell {
        key: "synthetic_byte_accounting_only".into(),
        value: ComparisonFeatureValue::Missing {
            reason: "中文、引号\"和\\换行\n".into(),
        },
        coverage: ComparisonFeatureCoverage {
            covered: 0,
            expected: None,
        },
        sources: vec![],
    };
    let mut b = builder(max);
    for cells in [
        vec![],
        vec![cell.clone()],
        vec![cell.clone(), cell.clone()],
        vec![],
    ] {
        b.append_cells(0, cells).unwrap();
        assert_eq!(b.value_bytes, serde_json::to_vec(&b.value).unwrap().len());
        assert_eq!(b.remaining().unwrap() + b.value_bytes, max);
    }
    let before = serde_json::to_vec(&b.value).unwrap();
    let growth = serde_json::to_vec(&vec![cell.clone()]).unwrap().len() - 1;
    b.maximum = b.value_bytes + growth - 1;
    assert_eq!(
        b.append_cells(0, vec![cell]).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(before, serde_json::to_vec(&b.value).unwrap());
    assert_eq!(b.value_bytes, before.len());
}

#[test]
fn comparison_feature_assembly_checks_cancellation_before_and_after_projection_work() {
    let max = ComparisonRules::baseline().maximum_frozen_bytes;
    assert_eq!(
        error(empty_builder(max).accept(price(empty_plan()), || Err(
            super::super::error::AppError::WorkTimeout
        )))
        .code(),
        "work_timeout"
    );
    let calls = std::cell::Cell::new(0);
    let check = || {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            Err(super::super::error::AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    assert_eq!(
        error(empty_builder(max).accept(price(empty_plan()), check)).code(),
        "work_timeout"
    );
    assert_eq!(calls.get(), 2);
}

#[test]
fn comparison_feature_assembly_reserves_other_live_material_until_projection_finishes() {
    let maximum = ComparisonRules::baseline().maximum_frozen_bytes;
    let ordinary = empty_builder(maximum)
        .accept(price(empty_plan()), || Ok(()))
        .unwrap();
    let reserved = empty_builder(maximum)
        .accept_while_retaining(price(empty_plan()), 4096, || Ok(()))
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&ordinary.value).unwrap(),
        serde_json::to_vec(&reserved.value).unwrap()
    );
    assert_eq!(reserved.maximum, maximum);
    assert_eq!(reserved.remaining().unwrap(), ordinary.remaining().unwrap());
    let b = empty_builder(maximum);
    let remaining = b.remaining().unwrap();
    assert_eq!(
        error(b.accept_while_retaining(price(empty_plan()), remaining, || Ok(()))).code(),
        "capacity_exceeded"
    );
    assert_eq!(
        error(
            empty_builder(maximum).accept_while_retaining(price(empty_plan()), maximum, || Ok(()))
        )
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        error(
            empty_builder(maximum).accept_while_retaining(price(empty_plan()), 4096, || Err(
                super::super::error::AppError::WorkTimeout
            ))
        )
        .code(),
        "work_timeout"
    );
}

#[test]
fn comparison_feature_assembly_initial_prefix_and_source_reads_reserve_live_state() {
    let maximum = ComparisonRules::baseline().maximum_frozen_bytes;
    let ordinary = builder(maximum);
    let prefix = ordinary.value_bytes;
    let held = 4096;
    let capabilities = capabilities();
    let b =
        FeatureDayBuilder::new_while_retaining(plan(), &capabilities, prefix + held, held).unwrap();
    assert_eq!(b.maximum, prefix + held);
    assert_eq!(b.remaining().unwrap(), held);
    assert_eq!(b.remaining_while_retaining(held).unwrap(), 0);
    assert_eq!(
        serde_json::to_vec(&b.value).unwrap(),
        serde_json::to_vec(&ordinary.value).unwrap()
    );
    assert_eq!(
        b.remaining_while_retaining(held + 1).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(
        error(FeatureDayBuilder::new_while_retaining(
            plan(),
            &capabilities,
            prefix + held - 1,
            held,
        ))
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        error(FeatureDayBuilder::new_while_retaining(
            plan(),
            &capabilities,
            held - 1,
            held,
        ))
        .code(),
        "capacity_exceeded"
    );
}
