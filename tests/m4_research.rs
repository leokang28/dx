//! Lightweight M4 Out-of-Sample Research PostgreSQL & HTTP Integration Tests.
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use chrono::{DateTime, Duration, Utc};
use dx::{
    application::m4_research::M4Repository,
    domain::{
        m4_splits::{
            BaselineId, ResearchSampleInput, SplitKind, SplitProtocol, TargetKindM4, TargetSpec,
        },
        m4_validation::{
            ExperimentRunRequest, ReleaseGateStatus, SplitMix64, render_markdown_report,
        },
        time::Mode,
    },
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::collections::BTreeMap;
use tower::ServiceExt;

fn build_request(intent_key: &str, planted_signal: bool, mode: Mode) -> ExperimentRunRequest {
    let start: DateTime<Utc> = "2024-01-01T08:00:00Z".parse().unwrap();
    let mut rng = SplitMix64::new(123456);
    let mut samples = Vec::new();
    for d in 0..180 {
        for k in 0..2 {
            let u = (rng.next_u64() as f64) / (u64::MAX as f64);
            let x = (u - 0.5) * 6.0;
            let u2 = (rng.next_u64() as f64) / (u64::MAX as f64);
            let p_true = if planted_signal {
                1.0 / (1.0 + (-2.4 * x).exp())
            } else {
                0.5
            };
            let y_bin = if u2 < p_true { 1.0 } else { 0.0 };
            let y_cont = if planted_signal {
                0.03 * x + (u2 - 0.5) * 0.005
            } else {
                (u2 - 0.5) * 0.04
            };
            samples.push(ResearchSampleInput {
                observation_key: format!("day-{d:03}-s{k}"),
                as_of: start + Duration::days(d),
                outcome_available_at: Some(start + Duration::days(d + 2)),
                episode_id: "continuous-180d-episode".into(),
                research_eligible: true,
                features: BTreeMap::from([("momentum_x".into(), Some(x))]),
                targets: BTreeMap::from([
                    ("hit_5d".into(), Some(y_bin)),
                    ("ret_5d".into(), Some(y_cont)),
                ]),
                regime_tag: Some(if d % 2 == 0 {
                    "bull".into()
                } else {
                    "chop".into()
                }),
            });
        }
    }
    ExperimentRunRequest {
        intent_key: intent_key.into(),
        name: format!("M4 Test {intent_key}"),
        mode,
        protocol: SplitProtocol {
            train_end: start + Duration::days(80),
            tune_end: start + Duration::days(110),
            cal_end: start + Duration::days(135),
            embargo_days: 2,
            block_days: 5,
            bootstrap_replicates: 512,
            seed: 42,
            min_split_samples: 10,
            min_clusters: 5,
            lambda_grid: vec![0.01, 0.1, 1.0, 10.0],
            targets: vec![
                TargetSpec {
                    key: "hit_5d".into(),
                    kind: TargetKindM4::Binary,
                },
                TargetSpec {
                    key: "ret_5d".into(),
                    kind: TargetKindM4::Continuous,
                },
            ],
            baseline_features: BTreeMap::from([(BaselineId::B1, vec!["momentum_x".into()])]),
        },
        samples,
    }
}

#[sqlx::test]
async fn m4_experiment_persists_tracks_holdout_exposure_verifies_direct_read_and_serves_http(
    pool: PgPool,
) {
    let store = PgStore::new(pool.clone());

    // 1. First experiment with planted signal in HistoricalPublic passes shadow gate with 0 prior holdout exposures.
    let req1 = build_request("m4-pg-signal-1", true, Mode::HistoricalPublic);
    let exp1 = store.run_research_experiment(&req1).await.unwrap();
    assert_eq!(
        exp1.release_gate_status,
        ReleaseGateStatus::PassedShadowGate
    );
    assert_eq!(exp1.prior_holdout_exposures, 0);
    // Purging and embargo both occurred without trimming Train day 0.
    assert_eq!(exp1.samples[0].split, SplitKind::Train);
    assert!(exp1.samples.iter().any(|s| s.split == SplitKind::Purged));
    assert!(exp1.samples.iter().any(|s| s.split == SplitKind::Embargoed));

    // Direct read verifies content_hash with zero model recomputation.
    let reread = store.get_research_experiment(exp1.id).await.unwrap();
    assert_eq!(reread.content_hash, exp1.content_hash);
    assert_eq!(reread.baselines.len(), 4); // B0, B1 x 2 targets

    // Sealed experiment & holdout_exposure are immutable in Postgres!
    assert!(
        sqlx::query("DELETE FROM research_experiment WHERE id=$1")
            .bind(exp1.id)
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("DELETE FROM holdout_exposure WHERE experiment_id=$1")
            .bind(exp1.id)
            .execute(&pool)
            .await
            .is_err()
    );

    // 2. Second experiment on the same Test holdout sees incremental prior_holdout_exposures > 0!
    let req2 = build_request("m4-pg-noise-2", false, Mode::HistoricalPublic);
    let exp2 = store.run_research_experiment(&req2).await.unwrap();
    assert_eq!(
        exp2.release_gate_status,
        ReleaseGateStatus::NegativeOrInconclusive
    );
    assert!(exp2.prior_holdout_exposures > 0);

    // 3. Verify HTTP /api/v2/experiments, /api/v2/experiments/{id}, /api/v2/experiments/{id}/report.
    let app = dx::api::router(store.clone());
    let list_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v2/experiments")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(list_resp.into_body(), 1024 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(list_json["items"].as_array().unwrap().len(), 2);

    let rep_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v2/experiments/{}/report", exp1.id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rep_resp.status(), StatusCode::OK);
    let md = String::from_utf8(
        axum::body::to_bytes(rep_resp.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(md, render_markdown_report(&reread));
    assert!(md.contains("passed_shadow_gate"));
}
