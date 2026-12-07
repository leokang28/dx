//! Use the already read physical history and existing original SQL bodies; no new upstream tree.
use super::*;
use chrono::{DateTime, Utc};
use dx::application::{
    validation_research_input_history::ValidationResearchInputHistory,
    validation_research_uses::{
        ValidationResearchUsePhase as Phase, prepare_validation_research_uses,
    },
};
use dx::domain::{research_partitions::ResearchStage, validation_rules::ValidationRules};
use std::collections::BTreeMap;

type SummaryReceipt = (i32, DateTime<Utc>, DateTime<Utc>, i64, String);

pub(super) async fn assert_projection(pool: &PgPool, history: &ValidationResearchInputHistory) {
    let audit =
        prepare_validation_research_uses(history, 0, history.reference_visits(), &|| Ok(()))
            .unwrap();
    let mut expected_uses = 0;
    let mut shared = 0;
    for (source_index, source) in history.sources().iter().enumerate() {
        let (frozen,at,root):(Value,DateTime<Utc>,String)=sqlx::query_as("SELECT i.frozen_input,j.created_at,i.input_hash FROM research_intent i JOIN m1_job j ON j.id=i.job_id WHERE i.job_id=$1")
            .bind(source.job_id()).fetch_one(pool).await.unwrap();
        let positions = frozen["preparation"]["samples"].as_array().unwrap();
        assert_eq!(positions.len(), source.rows().len());
        let original: Vec<_> = positions
            .iter()
            .map(|p| {
                let value = &frozen["source"]["outcomes"]["labels"]
                    [p["outcome"].as_u64().unwrap() as usize];
                let stage: Option<ResearchStage> =
                    serde_json::from_value(value["stage"].clone()).unwrap();
                let label = &value["label"];
                let kind = if label.is_null() {
                    2
                } else if label["value"].is_null() {
                    1
                } else {
                    0
                };
                (stage, kind)
            })
            .collect();
        let mut scopes = vec![(
            Phase::FrozenLabels,
            None,
            0,
            positions.len(),
            at,
            None,
            None,
            root,
        )];
        let batches:Vec<(i32,i32,i32,DateTime<Utc>,i64,String)>=sqlx::query_as("SELECT b.ordinal,b.first_sample,b.sample_count,u.committed_at,u.generation,b.content_hash FROM research_batch b JOIN m1_committed_unit u ON u.job_id=b.job_id AND u.ordinal=b.ordinal WHERE b.job_id=$1 ORDER BY b.ordinal")
            .bind(source.job_id()).fetch_all(pool).await.unwrap();
        for (ordinal, first, count, at, generation, hash) in batches {
            scopes.push((
                Phase::SampleBatch,
                Some(ordinal as usize),
                first as usize,
                count as usize,
                at,
                Some(generation),
                None,
                hash,
            ));
        }
        let result:Option<SummaryReceipt>=sqlx::query_as("SELECT r.ordinal,u.committed_at,r.sealed_at,u.generation,r.content_hash FROM research_result r JOIN m1_committed_unit u ON u.job_id=r.job_id AND u.ordinal=r.ordinal WHERE r.job_id=$1")
            .bind(source.job_id()).fetch_optional(pool).await.unwrap();
        if let Some((ordinal, at, seal, generation, hash)) = result {
            scopes.push((
                Phase::Summary,
                Some(ordinal as usize),
                0,
                positions.len(),
                at,
                Some(generation),
                Some(seal),
                hash,
            ));
        }
        for (phase, unit, first, count, at, generation, sealed, hash) in scopes {
            for stage in [
                Some(ResearchStage::Train),
                Some(ResearchStage::Tune),
                Some(ResearchStage::Calibration),
                Some(ResearchStage::Test),
                None,
            ] {
                expected_uses += 1;
                let matches: Vec<_> = audit
                    .uses()
                    .iter()
                    .filter(|u| {
                        u.job_id() == source.job_id()
                            && u.phase() == phase
                            && u.evidence_unit() == unit
                            && u.original_stage() == stage
                    })
                    .collect();
                assert_eq!(matches.len(), 1);
                let use_ = matches[0];
                assert_eq!(use_.source_index(), source_index);
                assert_eq!(use_.used_at(), at);
                let body = serde_json::to_value(use_).unwrap();
                assert_eq!(body["first_sample"], first);
                assert_eq!(body["scope_samples"], count);
                assert_eq!(body["body_hash"], hash);
                assert_eq!(body["generation"], json!(generation));
                assert_eq!(body["sealed_at"], json!(sealed));
                let mut labels = [0; 3];
                let mut selected = 0;
                let mut overlapping = 0;
                let mut keys = BTreeMap::new();
                for (offset, (purpose, label)) in original[first..first + count].iter().enumerate()
                {
                    if *purpose != stage {
                        continue;
                    }
                    labels[*label] += 1;
                    if phase == Phase::FrozenLabels && *label != 0 {
                        continue;
                    }
                    selected += 1;
                    let row = &source.rows()[first + offset];
                    if let Some(index) = row.scope_source() {
                        overlapping += 1;
                        keys.insert(row.key(), index);
                    }
                }
                assert_eq!(*use_.label_counts(), labels);
                assert_eq!(use_.original_rows(), labels.iter().sum::<usize>());
                assert_eq!(use_.selected_rows(), selected);
                assert_eq!(use_.overlap_physical_rows(), overlapping);
                assert_eq!(
                    use_.observations()
                        .iter()
                        .map(|k| (k.key(), k.scope_source()))
                        .collect::<Vec<_>>(),
                    keys.into_iter().collect::<Vec<_>>()
                );
                shared += use_.observations().len();
            }
        }
    }
    assert_eq!(audit.uses().len(), expected_uses);
    let added = audit.reference_visits() - history.reference_visits();
    let root = audit.content_hash().to_owned();
    drop(audit);
    let max = ValidationRules::baseline();
    let exact =
        prepare_validation_research_uses(history, 0, max.maximum_visits - added, &|| Ok(()))
            .unwrap();
    assert_eq!(exact.reference_visits(), max.maximum_visits);
    assert_eq!(exact.content_hash(), root);
    drop(exact);
    assert_eq!(
        prepare_validation_research_uses(history, 0, max.maximum_visits - added + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        prepare_validation_research_uses(
            history,
            max.maximum_frozen_bytes,
            history.reference_visits(),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    println!(
        "actual research uses: {expected_uses} purpose records, {shared} canonical overlaps; physical frozen labels and exact published ranges/receipts verified; unknown retained and shared budgets enforced"
    );
}
