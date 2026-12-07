//! Synthetic identity mismatches; actual source authority is exercised by existing PG fixtures.
use super::*;
use crate::domain::{record::Provenance, time::Mode};
use std::collections::BTreeMap;

fn fixture() -> (ResearchReadContext, ComparisonFeatureDayReceipt) {
    let at = "2026-12-01T07:00:00Z".parse().unwrap();
    let h = "a".repeat(64);
    (
        ResearchReadContext {
            job_id: uuid::Uuid::from_u128(1),
            read_as_of: at,
            registered_at: at,
            build_fingerprint: h.clone(),
            business_hash: h.clone(),
            preparation_hash: h.clone(),
            source_index_hash: h.clone(),
            rule_version: "synthetic".into(),
            rule_hash: h.clone(),
            target_hash: h.clone(),
            partitions_hash: h.clone(),
            through_batches: 1,
            result_hash: Some(h.clone()),
            view_hash: h.clone(),
        },
        ComparisonFeatureDayReceipt {
            ordinal: 1,
            candidate_day_hash: h.clone(),
            context: ComparisonFeatureContext {
                trigger_at: at,
                mode: Mode::Exploratory,
                provenance: Provenance::Synthetic,
            },
            candidates: 132,
            source_material_hashes: BTreeMap::from([
                (ComparisonMaterialKind::Links, "b".repeat(64)),
                (ComparisonMaterialKind::Members, "c".repeat(64)),
            ]),
            content_hash: h,
        },
    )
}
fn identity<'a>(
    original: &'a ResearchReadContext,
    day: &'a ComparisonFeatureDayReceipt,
    hash: &'a str,
) -> MaterialIdentity<'a> {
    MaterialIdentity {
        original,
        ordinal: day.ordinal,
        candidate_day_hash: &day.candidate_day_hash,
        context: &day.context,
        candidates: day.candidates,
        content_hash: hash,
    }
}

#[test]
fn original_day_retains_full_and_zero_candidate_material_requirements() {
    let (original, mut day) = fixture();
    for count in [132, 0] {
        day.candidates = count;
        for kind in [
            ComparisonMaterialKind::Links,
            ComparisonMaterialKind::Members,
        ] {
            check_material(
                &original,
                &day,
                kind,
                identity(&original, &day, &day.source_material_hashes[&kind]),
            )
            .unwrap();
            let mut missing = day.clone();
            missing.source_material_hashes.remove(&kind);
            assert!(
                check_material(
                    &original,
                    &missing,
                    kind,
                    identity(&original, &day, &day.source_material_hashes[&kind])
                )
                .is_err()
            );
        }
    }
}

#[test]
fn original_day_never_mixes_ordinal_population_context_or_material_family() {
    let (original, day) = fixture();
    for kind in [
        ComparisonMaterialKind::Links,
        ComparisonMaterialKind::Members,
    ] {
        for case in 0..8 {
            let mut changed = day.clone();
            let mut hash = day.source_material_hashes[&kind].clone();
            match case {
                0 => changed.ordinal += 1,
                1 => changed.candidate_day_hash = "d".repeat(64),
                2 => changed.candidates -= 1,
                3 => changed.context.trigger_at += chrono::Duration::microseconds(1),
                4 => changed.context.mode = Mode::StrictLive,
                5 => changed.context.provenance = Provenance::Source,
                6 => hash = "e".repeat(64),
                7 => {
                    hash = day.source_material_hashes[&if kind == ComparisonMaterialKind::Links {
                        ComparisonMaterialKind::Members
                    } else {
                        ComparisonMaterialKind::Links
                    }]
                        .clone();
                }
                _ => unreachable!(),
            }
            assert_eq!(
                check_material(&original, &day, kind, identity(&original, &changed, &hash))
                    .unwrap_err()
                    .code(),
                "context_conflict",
                "{kind:?}/{case}"
            );
        }
    }
}

#[test]
fn same_research_id_does_not_replace_complete_fixed_original_context() {
    let (original, day) = fixture();
    let encoded = serde_json::to_value(&original).unwrap();
    for field in encoded.as_object().unwrap().keys() {
        let mut changed = encoded.clone();
        changed[field] = match field.as_str() {
            "job_id" => serde_json::json!(uuid::Uuid::from_u128(2)),
            "read_as_of" | "registered_at" => {
                serde_json::json!(original.read_as_of + chrono::Duration::microseconds(1))
            }
            "through_batches" => serde_json::json!(0),
            "result_hash" => serde_json::Value::Null,
            _ => serde_json::json!("f".repeat(64)),
        };
        let changed: ResearchReadContext = serde_json::from_value(changed).unwrap();
        assert!(
            check_material(
                &original,
                &day,
                ComparisonMaterialKind::Links,
                identity(
                    &changed,
                    &day,
                    &day.source_material_hashes[&ComparisonMaterialKind::Links]
                )
            )
            .is_err(),
            "{field}"
        );
    }
}
