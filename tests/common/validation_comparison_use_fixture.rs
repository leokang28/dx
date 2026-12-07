//! A single synthetic database chain with the unchanged 32/8 sample and 3/2 group gates.
use super::*;
use chrono::Duration;
use dx::{
    application::{
        comparison_runs::ComparisonRepository,
        history_runs::HistoryRepository,
        research_runs::ResearchRepository,
        validation_comparison_model_history::{
            ValidationCandidateEvidence, ValidationPriorModel, ValidationPublishedModelEvidence,
            ValidationTuningEvidence,
        },
        validation_comparison_uses::{ValidationComparisonUsePhase, ValidationComparisonUseScope},
        validation_registration::{
            ValidationRegistrationRepository, ValidationRegistrationRequest,
        },
        validation_registration_scope::{
            ValidationRegistrationScopeQuery, ValidationRegistrationScopeRepository,
        },
        validation_source_history::{
            ValidationSourceHistoryQuery, ValidationSourceHistoryRepository,
        },
    },
    domain::{
        comparison_linear::ComparisonCandidateFitStatus,
        comparison_tuning::ComparisonTuningStatus,
        history_request::HistoryRunRequest,
        research_request::{ResearchPartition, ResearchTrack},
    },
};

async fn finish_history(store: &PgStore, id: Uuid, expected: usize) {
    let (_sender, stop) = watch::channel(false);
    tokio::time::timeout(std::time::Duration::from_secs(900), async {
        for _ in 0..2000 {
            let state = store.m1_job(id).await.unwrap();
            if state.checkpoint == expected {
                assert_eq!(state.state, "succeeded");
                return;
            }
            assert!(
                !["failed", "cancelled"].contains(&state.state.as_str()),
                "{:?}",
                state.last_error
            );
            run_m1_worker(store, &FrozenEvidenceOnly, stop.clone(), true, Some(id))
                .await
                .unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        panic!("bounded synthetic history parent did not finish");
    })
    .await
    .expect("synthetic history parent exceeded 900 seconds");
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_uses_actual_nonempty_train_tune_and_shared_test_observations(pool: PgPool) {
    tokio::spawn(async move { Box::pin(exercise(&pool)).await })
        .await
        .unwrap();
}
async fn exercise(pool: &PgPool) {
    let (store, sources, base) = crate::m1::fixture(pool).await;
    // B1 needs every explicitly selected daily report in its 21-session window.
    // Empty background ranges retain that original evidence without joining independent events.
    sqlx::query("INSERT INTO stock_daily SELECT ($1::date+o)::timestamp,code,open,high,low,close,volume,openinterest,2000000,adj_factor,turnover,totalcapital,floatcapital,pe_ttm,pe,pb FROM stock_daily CROSS JOIN generate_series(1,48) o WHERE time=$1::date::timestamp ON CONFLICT DO NOTHING")
        .bind(base.session_date).execute(pool).await.unwrap();
    let ranges = [
        (1, 20, None),
        (21, 22, Some((1, 12))),
        (23, 26, None),
        (27, 28, Some((2, 12))),
        (29, 32, None),
        (33, 34, Some((5, 12))),
        (35, 40, None),
        (41, 42, Some((6, 4))),
        (43, 46, None),
        (47, 48, Some((7, 4))),
    ];
    let mut views = vec![];
    for (group, (start, end, event)) in ranges.into_iter().enumerate() {
        if let Some((security, articles)) = event {
            let at = base.as_of + Duration::days(start);
            sqlx::query("INSERT INTO news_article(public_id,source,source_item_id,published_at,title,content,source_url) SELECT $1||'-'||i,'synthetic',$1||'-'||i,$2,$3||' 签订'||i||'万元订单。',$3||' 签订'||i||'万元订单。',NULL FROM generate_series(1,$4::int) i")
                .bind(format!("synthetic-use-group-{group}")).bind(at-Duration::hours(6)).bind(format!("{security:06}.SZ")).bind(articles).execute(pool).await.unwrap();
        }
        let mut selected = Vec::new();
        for offset in start..=end {
            selected.push(crate::next_day(pool, &store, &sources, &base, offset, false).await);
        }
        let last = selected.last().unwrap();
        let calendar:Value=sqlx::query_scalar("SELECT i.payload->'calendar' FROM candidate_report_intent i JOIN theme_evidence_run e ON e.report_id=i.job_id WHERE e.id=$1")
            .bind(last.evidence_run_id).fetch_one(pool).await.unwrap();
        let mut request:HistoryRunRequest=serde_json::from_value(json!({"intent_key":format!("synthetic-use-history-{group}"),"sources":selected.iter().map(|s|json!({"evidence_run_id":s.evidence_run_id,"as_of":s.context.as_of})).collect::<Vec<_>>(),"calendar":calendar,"previous_episode_run_id":null})).unwrap();
        request.retry.lease_seconds = 300;
        let parent = store.create_history_job(&request).await.unwrap();
        finish_history(&store, parent.id, selected.len()).await;
        views.push(
            crate::research_sources::view(
                &store,
                parent.id,
                selected.len() - 1,
                last.context.as_of,
            )
            .await,
        );
        println!("actual use fixture: sealed original range {start}..={end}, event={event:?}");
    }
    let mut research = crate::research_sources::request(&views);
    research.intent_key = "synthetic-use-actual-trained-research".into();
    research.track = ResearchTrack::Detector;
    let part = |start, end| ResearchPartition {
        start: base.as_of + Duration::days(start),
        end: base.as_of + Duration::days(end),
        label_read_as_of: base.as_of + Duration::days(end),
    };
    research.partitions.train = part(21, 36);
    research.partitions.tune = part(40, 50);
    research.partitions.calibration = part(50, 60);
    research.partitions.test = part(60, 70);
    research.validate().unwrap();
    let original = store.create_research_job(&research).await.unwrap();
    let view = crate::comparison_samples::finish(&store, original.id).await;
    println!("actual use fixture original counts: {:?}", view.counts);
    let mut request = crate::comparison_samples::request(&view);
    request.intent_key = "synthetic-use-actual-trained-comparison".into();
    request.retry.lease_seconds = 300;
    let job = store.create_comparison_job(&request).await.unwrap();
    let pages: Vec<Value> =
        sqlx::query_scalar("SELECT content FROM comparison_input WHERE job_id=$1 ORDER BY ordinal")
            .bind(job.id)
            .fetch_all(pool)
            .await
            .unwrap();
    let b1 = serde_json::to_value(ResearchBaseline::B1).unwrap();
    let mut qualified = [0usize; 2];
    for page in pages {
        for (feature, cohort) in page["features"]
            .as_array()
            .unwrap()
            .iter()
            .zip(page["cohorts"].as_array().unwrap())
        {
            let stage: Option<ResearchStage> =
                serde_json::from_value(feature["original"]["isolation"]["stage"].clone()).unwrap();
            let index = match stage {
                Some(ResearchStage::Train) => 0,
                Some(ResearchStage::Tune) => 1,
                _ => continue,
            };
            let model = &cohort["selection"]["models"][b1.as_str().unwrap()];
            assert_eq!(
                model["label_use_eligible"], true,
                "original B1 qualification {model}; cells={}",
                feature["cells"]
            );
            qualified[index] += 1;
        }
    }
    assert_eq!(qualified, [36, 8]);
    println!(
        "actual use fixture B1 complete selected price windows: {} Train and {} Tune qualified before worker",
        qualified[0], qualified[1]
    );
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(job.id))
        .await
        .unwrap();
    let finished = store.m1_job(job.id).await.unwrap();
    assert_eq!(finished.state, "succeeded", "{:?}", finished.last_error);
    let previous = crate::comparison_worker::facts(pool, job.id).await;
    let before = crate::research_registration::old_products(pool).await;
    // The current Test intentionally reuses every original Train/Tune observation, under
    // a new protocol and different complete scope. The history audit must still find them.
    let mut current = research.clone();
    current.intent_key = "synthetic-use-current-test".into();
    current.partitions.train = part(-60, -40);
    current.partitions.tune = part(-40, -20);
    current.partitions.calibration = part(-20, 0);
    current.partitions.test = part(0, 50);
    let protocol = crate::validation_registered_sources::protocol(&current);
    let registration = store
        .create_validation_job(
            ValidationRegistrationRequest {
                request: &protocol,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let scopes = store
        .validation_registration_scopes(
            ValidationRegistrationScopeQuery {
                registration: &registration,
                reserved_bytes: 0,
                previous_source_bytes: registration.source_bytes_used(),
                previous_visits: registration.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let one = crate::comparison_body_queries::readonly(pool).await;
    let reader = PgStore::for_fixtures(one.clone());
    let history = reader
        .validation_source_history(
            ValidationSourceHistoryQuery {
                scopes: &scopes,
                reserved_bytes: 0,
                previous_source_bytes: scopes.source_bytes_used(),
                previous_visits: scopes.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let comparisons = history.comparisons();
    let source = comparisons
        .sources()
        .iter()
        .find(|s| s.context().job_id == job.id)
        .unwrap();
    let ValidationPriorModel::Published { evidence, .. } = &source.models()[&ResearchBaseline::B1]
    else {
        panic!("actual B1 publication required")
    };
    let ValidationPublishedModelEvidence::Linear {
        candidates, tuning, ..
    } = evidence.as_ref()
    else {
        panic!("B1 original linear evidence required")
    };
    let ValidationCandidateEvidence::Calculated { training, fits, .. } = candidates.as_ref() else {
        panic!("actual numeric training required")
    };
    assert!(training.used_samples >= 32, "{:?}", training);
    assert!(training.combined_groups >= 3, "{:?}", training);
    assert!(training.exclusions.is_empty());
    assert!(
        fits.iter()
            .any(|f| f.status == ComparisonCandidateFitStatus::Fitted)
    );
    let ValidationTuningEvidence::Calculated { selection } = tuning.as_ref() else {
        panic!("actual Tune scoring required")
    };
    assert!(selection.used_samples() >= 8);
    assert!(selection.combined_groups() >= 2);
    assert_eq!(selection.status(), ComparisonTuningStatus::Selected);
    super::assert_projection(pool, comparisons).await;
    let reserved = serde_json::to_vec(&history).unwrap().len()
        - serde_json::to_vec(comparisons).unwrap().len();
    let uses = prepare_validation_comparison_uses(
        comparisons,
        reserved,
        history.reference_visits(),
        &|| Ok(()),
    )
    .unwrap();
    let trained = uses
        .uses()
        .iter()
        .filter(|u| {
            u.job_id() == job.id
                && u.baseline() == Some(ResearchBaseline::B1)
                && u.phase() == ValidationComparisonUsePhase::CandidateFit
        })
        .collect::<Vec<_>>();
    assert_eq!(trained.len(), 3);
    for use_ in trained {
        assert_eq!(use_.scope(), ValidationComparisonUseScope::Confirmed);
        assert_eq!(use_.used_rows(), Some(training.used_samples));
        assert_eq!(use_.overlap_physical_rows(), training.used_samples);
        assert!(!use_.observations().is_empty());
    }
    let scored = uses
        .uses()
        .iter()
        .filter(|u| {
            u.job_id() == job.id
                && u.baseline() == Some(ResearchBaseline::B1)
                && u.phase() == ValidationComparisonUsePhase::CandidateScore
        })
        .collect::<Vec<_>>();
    assert_eq!(scored.len(), 3);
    for use_ in scored {
        assert_eq!(use_.used_rows(), Some(selection.used_samples()));
        assert_eq!(use_.overlap_physical_rows(), selection.used_samples());
        assert!(!use_.observations().is_empty());
    }
    assert_eq!(
        before,
        crate::research_registration::old_products(pool).await
    );
    assert_eq!(
        previous,
        crate::comparison_worker::facts(pool, job.id).await
    );
    println!(
        "actual comparison use acceptance: B1 trained {} rows/{} original groups and scored {} Tune rows/{} groups; original model published/selected, current Test overlaps complete original rows, original products unchanged",
        training.used_samples,
        training.combined_groups,
        selection.used_samples(),
        selection.combined_groups()
    );
    crate::validation_history_complete::finish(history, &registration, &scopes);
    one.close().await;
}
