//! Actual already-read sources and one reused M3-only fixture; no new SQLx entry.
use super::*;
use dx::application::{
    research_runs::ResearchRepository,
    validation_history_gaps::{
        ValidationHistoryGapOrigin as Origin, prepare_validation_history_gaps,
    },
    validation_history_uses::{ValidationHistoryUses, prepare_validation_history_uses},
    validation_registration::{ValidationRegistrationRepository, ValidationRegistrationRequest},
    validation_registration_scope::{
        ValidationRegistrationScopeQuery, ValidationRegistrationScopeRepository,
    },
    validation_source_history::{ValidationSourceHistoryQuery, ValidationSourceHistoryRepository},
};
use dx::domain::{
    research_partitions::ResearchStage, research_request::ResearchRunRequest,
    validation_holdout::ValidationHoldoutUseKind, validation_rules::ValidationRules,
};
use std::collections::BTreeSet;

pub(crate) fn assert_projection(uses: &ValidationHistoryUses<'_>) {
    let gaps =
        prepare_validation_history_gaps(uses, 0, uses.reference_visits(), &|| Ok(())).unwrap();
    assert!(std::ptr::eq(gaps.original(), uses));
    assert!(!gaps.external_access_attested());
    let mut expected = 5 * (uses.source_counts()[0] + uses.source_counts()[1]);
    for (old, proof) in uses
        .original()
        .reservations()
        .reservations()
        .iter()
        .zip(uses.original().prior_scans())
    {
        if proof.scan().is_some() {
            continue;
        }
        expected += old.recorded_ledger().content()["uses"]
            .as_array()
            .unwrap()
            .len();
        expected += old.recorded_ledger().content()["incomplete_reasons"]
            .as_array()
            .unwrap()
            .len();
    }
    assert_eq!(gaps.gaps().len(), expected);
    for g in gaps.gaps() {
        assert_eq!(g.facts().kind, ValidationHoldoutUseKind::UnknownUse);
        assert_eq!(g.facts().used_at, None);
        assert!(g.facts().owner.is_none());
        assert_eq!(g.facts().shared_observations, g.observations().len());
        assert!(!g.reason().trim().is_empty());
        match g.origin() {
            Origin::ResearchExecutionOrRead { source_index }
            | Origin::ComparisonExecutionOrRead { source_index } => {
                let source = match g.origin() {
                    Origin::ResearchExecutionOrRead { .. } => {
                        &uses.original().research().sources()[source_index]
                    }
                    _ => uses.original().comparisons().sources()[source_index].original(),
                };
                let rows: Vec<_> = source
                    .rows()
                    .iter()
                    .filter(|r| r.stage() == g.facts().original_stage)
                    .collect();
                let mut labels = [0; 3];
                let mut physical = 0;
                let mut keys = BTreeSet::new();
                for r in &rows {
                    labels[match r.label() {
                        None => 2,
                        Some(l) if l.value.is_some() => 0,
                        Some(_) => 1,
                    }] += 1;
                    if r.scope_source().is_some() {
                        physical += 1;
                        keys.insert(r.key().clone());
                    }
                }
                assert_eq!(g.possible_rows(), Some(rows.len()));
                assert_eq!(g.label_counts(), Some(&labels));
                assert_eq!(g.overlap_physical_rows(), Some(physical));
                assert_eq!(g.observations(), keys.into_iter().collect::<Vec<_>>());
                assert!(g.original_claim().is_none());
            }
            Origin::UnverifiedRecordedUse {
                reservation_index,
                use_index,
            } => {
                let old = &uses.original().reservations().reservations()[reservation_index];
                let claim = &old.recorded_ledger().content()["uses"][use_index];
                assert!(std::ptr::eq(g.original_claim().unwrap(), claim));
                let shared = serde_json::to_value(&old.overlap().shared).unwrap();
                let keys: Vec<_> = claim["observations"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|k| shared.as_array().unwrap().contains(k))
                    .cloned()
                    .collect();
                assert_eq!(
                    serde_json::to_value(g.observations()).unwrap(),
                    serde_json::json!(keys)
                );
                assert_eq!(g.possible_rows(), None);
                assert_eq!(g.label_counts(), None);
                assert_eq!(g.overlap_physical_rows(), None);
            }
            Origin::RecordedIncompleteReason {
                reservation_index,
                reason_index,
            } => {
                let old = &uses.original().reservations().reservations()[reservation_index];
                assert_eq!(
                    g.reason(),
                    old.recorded_ledger().content()["incomplete_reasons"][reason_index]
                        .as_str()
                        .unwrap()
                );
                assert_eq!(g.observations(), old.overlap().shared);
                assert_eq!(g.possible_rows(), None);
            }
        }
    }
    let delta = gaps.reference_visits() - uses.reference_visits();
    let rules = ValidationRules::baseline();
    let exact =
        prepare_validation_history_gaps(uses, 0, rules.maximum_visits - delta, &|| Ok(())).unwrap();
    assert_eq!(exact.reference_visits(), rules.maximum_visits);
    assert_eq!(
        serde_json::to_value(&exact).unwrap(),
        serde_json::to_value(&gaps).unwrap()
    );
    assert_eq!(
        prepare_validation_history_gaps(uses, 0, rules.maximum_visits - delta + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        prepare_validation_history_gaps(
            uses,
            rules.maximum_frozen_bytes - uses.retained_bytes(),
            uses.reference_visits(),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(gaps.source_bytes_used(), uses.source_bytes_used());
    println!(
        "actual historical gaps: {expected} original five-purpose envelopes and recorded claims/reasons; unknown clocks, complete intersections and joint budgets preserved"
    );
}

pub(crate) async fn m3_only(pool: PgPool, mut research: ResearchRunRequest) {
    tokio::spawn(async move { Box::pin(async {
        let old=super::research_registration::old_products(&pool).await;
        assert!(old.iter().any(|s|s.starts_with("outcome:")));
        let count: i64=sqlx::query_scalar("SELECT count(*) FROM m1_job WHERE kind IN ('research_experiment','research_comparison','research_validation')").fetch_one(&pool).await.unwrap();
        assert_eq!(count,0,"the original M3 fixture must not already contain M4 use");
        // Move the original synthetic source dates into Test without changing any source data.
        for part in [&mut research.partitions.train,&mut research.partitions.tune,&mut research.partitions.calibration,&mut research.partitions.test] {
            part.start-=chrono::Duration::days(10);part.end-=chrono::Duration::days(10);part.label_read_as_of-=chrono::Duration::days(10);
        }
        research.intent_key="synthetic-gap-legacy-research".into();
        research.retry.lease_seconds=300;research.retry.unit_timeout_seconds=300;research.retry.progress_timeout_seconds=360;research.retry.total_timeout_seconds=86400;
        let mut request=super::validation_registered_sources::protocol(&research);
        request.intent_key="synthetic-gap-m3-only-parent".into();
        let store=PgStore::for_fixtures(pool.clone());
        let registered=store.create_validation_job(ValidationRegistrationRequest{request:&request,reserved_bytes:0,previous_source_bytes:0,previous_visits:0},&||Ok(())).await.unwrap();
        let scopes=store.validation_registration_scopes(ValidationRegistrationScopeQuery{registration:&registered,reserved_bytes:0,previous_source_bytes:registered.source_bytes_used(),previous_visits:registered.reference_visits(),timeout_seconds:300},&||Ok(())).await.unwrap();
        assert!(!scopes.all_test().observations().is_empty());
        let children=super::validation_history_children::declarations(&registered,&scopes);
        research=match children.declarations()[0].selection(){dx::application::validation_sources::ValidationSourceSelection::RegisteredRun{research,..}=>research.as_ref().clone(),_=>panic!("registered fixture")};
        let one=super::comparison_body_queries::readonly(&pool).await;let reader=PgStore::for_fixtures(one.clone());
        let query=||ValidationSourceHistoryQuery{scopes:&scopes,reserved_bytes:0,previous_source_bytes:scopes.source_bytes_used(),previous_visits:scopes.reference_visits(),timeout_seconds:300};
        {
            let history=reader.validation_source_history(query(),&||Ok(())).await.unwrap();
            super::validation_history_children::assert_projection(&pool,&history,Some(&children)).await;
            let uses=prepare_validation_history_uses(&history,0,history.reference_visits(),&||Ok(())).unwrap();
            assert_eq!(uses.source_counts(),&[0,0,0]);assert_eq!(uses.use_counts(),&[0,0,0]);
            let gaps=prepare_validation_history_gaps(&uses,0,uses.reference_visits(),&||Ok(())).unwrap();
            assert!(gaps.gaps().is_empty());assert!(!gaps.external_access_attested());
            assert_projection(&uses);
            drop(gaps);drop(uses);
            super::validation_history_complete::finish(history,&registered,&scopes);
            super::validation_history_complete::reject_missing_prefix(&reader,&registered,&scopes).await;
        }
        super::validation_preparation_storage::holdout::assert_empty_scan(&pool,&scopes).await;
        let job=store.create_research_job(&research).await.unwrap();assert_eq!(job.state,"queued");
        assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM m1_attempt WHERE job_id=$1").bind(job.id).fetch_one(&pool).await.unwrap(),0);
        let pending={
            let history=reader.validation_source_history(query(),&||Ok(())).await.unwrap();
            super::validation_history_children::assert_projection(&pool,&history,Some(&children)).await;
            assert!(history.research().publications()[0].receipts().is_empty());
            let uses=prepare_validation_history_uses(&history,0,history.reference_visits(),&||Ok(())).unwrap();
            let gaps=prepare_validation_history_gaps(&uses,0,uses.reference_visits(),&||Ok(())).unwrap();
            assert_eq!(gaps.gaps().len(),5);
            let test=gaps.gaps().iter().find(|g|g.facts().original_stage==Some(ResearchStage::Test)).unwrap();
            assert!(test.possible_rows().unwrap()>0);assert_eq!(test.observations(),scopes.all_test().observations());
            assert_projection(&uses);let saved=serde_json::to_value(gaps.gaps()).unwrap();
            drop(gaps);drop(uses);
            super::validation_history_complete::finish(history,&registered,&scopes);saved
        };
        let (_sender,stop)=watch::channel(false);
        run_m1_worker(&store,&FrozenEvidenceOnly,stop,true,Some(job.id)).await.unwrap();
        assert_eq!(store.m1_job(job.id).await.unwrap().state,"succeeded");
        {
            let history=reader.validation_source_history(query(),&||Ok(())).await.unwrap();
            super::validation_history_children::assert_projection(&pool,&history,Some(&children)).await;
            assert!(!history.research().publications()[0].receipts().is_empty());
            let uses=prepare_validation_history_uses(&history,0,history.reference_visits(),&||Ok(())).unwrap();
            assert!(uses.research().uses().len()>5);
            let gaps=prepare_validation_history_gaps(&uses,0,uses.reference_visits(),&||Ok(())).unwrap();
            assert_eq!(serde_json::to_value(gaps.gaps()).unwrap(),pending);
            assert_projection(&uses);
            drop(gaps);drop(uses);
            super::validation_history_complete::finish(history,&registered,&scopes);
        }
        super::validation_history_children::matched_and_mismatched(pool.clone(),&children,&scopes,job.id).await;
        assert_eq!(super::research_registration::old_products(&pool).await,old);
        assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM validation_holdout_start").fetch_one(&pool).await.unwrap(),0);
        one.close().await;
        println!("M3-only history: {} actual protected Test observations with no old M4 sources/uses/internal gaps; real zero-attempt queued research and later full worker publication retain the same five gap envelopes; old M3 products unchanged",scopes.all_test().observations().len());
    }).await }).await.unwrap();
}
