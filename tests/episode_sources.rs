//! Synthetic local source tables exercise the actual PostgreSQL projection path.
#[path = "common/m1.rs"]
mod m1;
use dx::{
    application::{
        daily_report::ReportRepository, direct_inputs::*, episode_context::*, episode_inputs::*,
        m1_worker::*, theme_runs::*,
    },
    domain::{
        daily_report::ReportReadContext, episode_contract::*,
        episode_inputs::EpisodeCoverageStatus, policy::content_hash,
        theme_business::BusinessProjectionStatus, theme_market::MarketProjectionStatus,
        theme_result::*,
    },
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use tokio::sync::watch;

async fn fixture(pool: &PgPool) -> (PgStore, EpisodeContext) {
    let (store, sources, mut request) = m1::fixture(pool).await;
    sqlx::query("INSERT INTO news_article SELECT 'page-'||n,'synthetic','p-'||n,'2026-10-08 02:00Z',lpad(n::text,6,'0')||'.SZ 签订订单'||n||'亿元',lpad(n::text,6,'0')||'.SZ 签订订单'||n||'亿元',NULL FROM generate_series(10,149) n")
        .execute(pool).await.unwrap();
    let plan = store
        .manifest(request.input_manifest_id)
        .await
        .unwrap()
        .plan;
    let manifest = store
        .create_manifest("synthetic-multi-page", &plan)
        .await
        .unwrap();
    for (ordinal, scope) in plan.units.iter().enumerate() {
        let unit = sources.capture(scope).await.unwrap();
        persist_unit(&store, manifest.id, ordinal, &unit)
            .await
            .unwrap();
    }
    store.seal_manifest(manifest.id).await.unwrap();
    request.input_manifest_id = manifest.id;
    let job = store.create_report_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &sources, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let report = store.sealed_report(job.id).await.unwrap();
    let r: ThemeRunRequest = serde_json::from_value(serde_json::json!({"intent_key":"episode-source", "report_id": report.id,
        "context": {"as_of": report.as_of,"mode":report.mode,"input_manifest_id":report.input_manifest_id}})).unwrap();
    let job = store.create_theme_job(&r).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let run = store.theme_run(job.id).await.unwrap();
    let context = EpisodeContext {
        chain_id: "a".repeat(64),
        previous_run_hash: None,
        source_run_id: job.id,
        source_hash: run.content_hash.unwrap(),
        input_manifest_id: report.input_manifest_id,
        as_of: report.as_of,
        mode: report.mode,
        session_date: report.session_date,
        sequence: 0,
        policy_hash: "b".repeat(64),
        build_fingerprint: dx::BUILD_FINGERPRINT.into(),
    };
    (store, context)
}

fn read(c: &EpisodeContext) -> ReportReadContext {
    ReportReadContext {
        as_of: c.as_of,
        mode: c.mode,
        input_manifest_id: c.input_manifest_id,
    }
}

#[sqlx::test]
async fn sealed_source_preserves_unmapped_and_ignores_changed_live_tables(pool: PgPool) {
    let (store, c) = fixture(&pool).await;
    let source = store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap();
    let observations = source.project(&c).unwrap();
    assert_eq!(source.observations.len(), 145);
    assert!(source.links.len() > 128);
    assert_eq!(
        observations
            .iter()
            .map(|o| o.source_observation_ids.len())
            .sum::<usize>(),
        145
    );
    assert_eq!(
        observations.iter().filter(|o| o.members.is_empty()).count(),
        2
    );
    assert!(observations.iter().any(|o| o.members == ["000001.SZ"]));
    let hash = content_hash(&observations).unwrap();
    sqlx::raw_sql("DROP TABLE news_article; DROP TABLE stock_daily")
        .execute(&pool)
        .await
        .unwrap();
    let again = store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap();
    assert_eq!(content_hash(&again.project(&c).unwrap()).unwrap(), hash);
    let mut wrong = read(&c);
    wrong.as_of += chrono::Duration::seconds(1);
    assert!(store.episode_source(c.source_run_id, &wrong).await.is_err());
}

#[sqlx::test]
async fn missing_rows_and_wrong_row_hash_are_rejected(pool: PgPool) {
    let (store, c) = fixture(&pool).await;
    let before = store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap();
    // Corruption injection is confined to this disposable test database.
    sqlx::raw_sql("ALTER TABLE theme_link DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_link SET content_hash=repeat('0',64) WHERE run_id=$1")
        .bind(c.source_run_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .episode_source(c.source_run_id, &read(&c))
            .await
            .is_err()
    );
    for link in &before.links {
        sqlx::query("UPDATE theme_link SET content_hash=$3 WHERE run_id=$1 AND id=$2")
            .bind(c.source_run_id)
            .bind(&link.id)
            .bind(content_hash(&link.evidence).unwrap())
            .execute(&pool)
            .await
            .unwrap();
    }
    store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap()
        .project(&c)
        .unwrap();
    sqlx::raw_sql("ALTER TABLE theme_observation DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let source = store.theme_run(c.source_run_id).await.unwrap();
    assert_eq!(source.expected_observations, 145);
    sqlx::query("DELETE FROM theme_observation WHERE run_id=$1 AND source_kind='news' AND id NOT IN (SELECT observation_id FROM theme_link WHERE run_id=$1)").bind(c.source_run_id).execute(&pool).await.unwrap();
    assert!(
        store
            .episode_source(c.source_run_id, &read(&c))
            .await
            .is_err()
    );
}

#[sqlx::test]
async fn equal_count_valid_row_hash_cannot_replace_sealed_manifest(pool: PgPool) {
    let (store, c) = fixture(&pool).await;
    let before = store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap();
    let mut changed = before.observations[0].clone();
    let ThemeObservation::News { observation, .. } = &mut changed.content else {
        panic!("news fixture");
    };
    observation.description.push_str(" changed");
    changed.validate().unwrap();
    sqlx::raw_sql("ALTER TABLE theme_observation DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE theme_observation SET content=$3,content_hash=$4 WHERE run_id=$1 AND id=$2",
    )
    .bind(c.source_run_id)
    .bind(&changed.id)
    .bind(serde_json::to_value(&changed.content).unwrap())
    .bind(content_hash(&changed.content).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    let after = store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap();
    assert_eq!(before.observations.len(), after.observations.len());
    assert_eq!(after.project(&c).unwrap_err().code(), "context_conflict");
}

#[sqlx::test]
async fn old_build_business_hash_is_preserved_and_unsealed_source_rejected(pool: PgPool) {
    let (store, mut c) = fixture(&pool).await;
    let before = store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap();
    // An old release numerical environment is evidence, not a prerequisite to
    // reading already computed memberships in a debug/new-toolchain executable.
    sqlx::raw_sql("ALTER TABLE candidate_report_intent DISABLE TRIGGER USER; ALTER TABLE market_discovery_run DISABLE TRIGGER USER").execute(&pool).await.unwrap();
    sqlx::query("UPDATE candidate_report_intent SET payload=jsonb_set(payload,'{numeric_environment}',to_jsonb('old-release-numeric-abi'::text)) WHERE job_id=$1").bind(before.report.id).execute(&pool).await.unwrap();
    sqlx::query(
        "UPDATE market_discovery_run SET numeric_environment='old-release-numeric-abi' WHERE id=$1",
    )
    .bind(before.report.market_run_id)
    .execute(&pool)
    .await
    .unwrap();
    let old = store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap();
    assert_eq!(
        old.report_request.numeric_environment,
        "old-release-numeric-abi"
    );
    assert_eq!(
        content_hash(&before.project(&c).unwrap()).unwrap(),
        content_hash(&old.project(&c).unwrap()).unwrap()
    );
    let old_business_hash = "f".repeat(64);
    let hashes = before
        .observations
        .iter()
        .map(|o| (o.id.clone(), content_hash(&o.content).unwrap()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let links = before
        .links
        .iter()
        .map(|l| (l.id.clone(), content_hash(&l.evidence).unwrap()))
        .collect::<std::collections::BTreeMap<_, _>>();
    c.source_hash = content_hash(&(
        THEME_RULE_VERSION,
        &old_business_hash,
        hashes,
        links,
        before.run.summary.as_ref().unwrap(),
    ))
    .unwrap();
    sqlx::raw_sql("ALTER TABLE theme_evidence_intent DISABLE TRIGGER USER; ALTER TABLE theme_evidence_run DISABLE TRIGGER USER").execute(&pool).await.unwrap();
    sqlx::query("UPDATE theme_evidence_intent SET business_hash=$2 WHERE job_id=$1")
        .bind(c.source_run_id)
        .bind(old_business_hash)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_evidence_run SET prepared_hash=$2,content_hash=$2 WHERE id=$1")
        .bind(c.source_run_id)
        .bind(&c.source_hash)
        .execute(&pool)
        .await
        .unwrap();
    let after = store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap();
    assert_eq!(
        content_hash(
            &before
                .project(&EpisodeContext {
                    source_hash: before.run.prepared_hash.clone(),
                    ..c.clone()
                })
                .unwrap()
        )
        .unwrap(),
        content_hash(&after.project(&c).unwrap()).unwrap()
    );
    sqlx::query(
        "UPDATE theme_evidence_run SET sealed=false,content_hash=NULL,summary=NULL WHERE id=$1",
    )
    .bind(c.source_run_id)
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        store
            .episode_source(c.source_run_id, &read(&c))
            .await
            .is_err()
    );
}

// Only these daily structures are synthetic. They exercise calendar/policy alignment,
// not a source-backed multi-day run or a revalidated observation manifest.
fn synthetic_next_source(source: &FrozenEpisodeSource, days: i64) -> FrozenEpisodeSource {
    let mut next = FrozenEpisodeSource {
        run: source.run.clone(),
        report: source.report.clone(),
        report_request: source.report_request.clone(),
        business_hash: source.business_hash.clone(),
        observations: source.observations.clone(),
        links: source.links.clone(),
    };
    let shift = chrono::Duration::days(days);
    next.report.id = uuid::Uuid::from_u128(900 + days as u128);
    next.report.input_manifest_id = uuid::Uuid::from_u128(1000 + days as u128);
    next.report.session_date += shift;
    next.report.as_of += shift;
    next.report_request.input_manifest_id = next.report.input_manifest_id;
    next.report_request.session_date = next.report.session_date;
    next.report_request.as_of = next.report.as_of;
    let calendar = &mut next.report_request.calendar;
    for offset in 0..days {
        calendar
            .days
            .insert(calendar.to + chrono::Duration::days(offset), true);
    }
    calendar.to += shift;
    calendar.observed_at += shift;
    calendar.version = "synthetic-expanded-calendar-v2".into();
    calendar.source_content_hash = content_hash(&calendar.days).unwrap();
    next.run.id = uuid::Uuid::from_u128(800 + days as u128);
    next.run.report_id = next.report.id;
    next.run.context = ReportReadContext {
        as_of: next.report.as_of,
        mode: next.report.mode,
        input_manifest_id: next.report.input_manifest_id,
    };
    next.run.prepared_hash = content_hash(&("synthetic-daily-source", days)).unwrap();
    next.run.content_hash = Some(next.run.prepared_hash.clone());
    next
}

fn predecessor<'a>(
    context: &'a EpisodeContext,
    source: &'a FrozenEpisodeSource,
) -> EpisodePredecessor<'a> {
    EpisodePredecessor {
        context,
        content_hash: "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
        calendar: &source.report_request.calendar,
    }
}

#[sqlx::test]
async fn chronological_context_accepts_rolling_calendars_but_not_skipped_sessions(pool: PgPool) {
    let (store, c) = fixture(&pool).await;
    let source = store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap();
    let root = source_context(&source, None).unwrap();
    let mut next = synthetic_next_source(&source, 1);
    next.report_request.validate().unwrap();
    let continued = source_context(&next, Some(predecessor(&root, &source))).unwrap();
    assert_eq!(continued.chain_id, root.chain_id);
    assert_eq!(continued.sequence, 1);
    assert_eq!(continued.policy_hash, root.policy_hash);
    assert_eq!(
        continued.previous_run_hash.as_deref(),
        Some(predecessor(&root, &source).content_hash)
    );
    assert_ne!(
        source.report_request.calendar.version,
        next.report_request.calendar.version
    );
    assert_ne!(
        source.report_request.calendar.observed_at,
        next.report_request.calendar.observed_at
    );

    // Moving the window drops an old day without changing shared calendar facts.
    let calendar = &mut next.report_request.calendar;
    calendar.days.remove(&calendar.from);
    calendar.from = calendar.from.succ_opt().unwrap();
    calendar.source_content_hash = content_hash(&calendar.days).unwrap();
    next.report_request.validate().unwrap();
    assert_eq!(
        source_context(&next, Some(predecessor(&root, &source)))
            .unwrap()
            .sequence,
        1
    );

    let mut skipped = synthetic_next_source(&source, 2);
    skipped.report_request.validate().unwrap();
    assert_eq!(
        source_context(&skipped, Some(predecessor(&root, &source)))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    // A closed natural day is not a skipped exchange session.
    let closed_day = source.report.session_date.succ_opt().unwrap();
    skipped
        .report_request
        .calendar
        .days
        .insert(closed_day, false);
    skipped.report_request.calendar.source_content_hash =
        content_hash(&skipped.report_request.calendar.days).unwrap();
    skipped.report_request.validate().unwrap();
    assert_eq!(
        source_context(&skipped, Some(predecessor(&root, &source)))
            .unwrap()
            .sequence,
        1
    );

    // The previous trading day remains correct; only an older overlap fact changes.
    let conflict_date = source.report.session_date.pred_opt().unwrap();
    next.report_request
        .calendar
        .days
        .insert(conflict_date, false);
    next.report_request.calendar.source_content_hash =
        content_hash(&next.report_request.calendar.days).unwrap();
    next.report_request.validate().unwrap();
    assert_eq!(
        source_context(&next, Some(predecessor(&root, &source)))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

#[sqlx::test]
async fn predecessor_rejects_changed_policies_and_mixed_build_coordinates(pool: PgPool) {
    let (store, c) = fixture(&pool).await;
    let source = store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap();
    let root = source_context(&source, None).unwrap();
    for policy in ["market", "return", "news"] {
        let mut next = synthetic_next_source(&source, 1);
        match policy {
            "market" => next.report_request.market_rules.amount_ratio_cutoff = "3".into(),
            "return" => next
                .report_request
                .return_policy
                .version
                .push_str("-changed"),
            "news" => next.report_request.news_rules.version.push_str("-changed"),
            _ => unreachable!(),
        }
        next.report_request.validate().unwrap();
        assert_eq!(
            source_context(&next, Some(predecessor(&root, &source)))
                .unwrap_err()
                .code(),
            "context_conflict",
            "{policy}"
        );
    }
    let next = synthetic_next_source(&source, 1);
    for coordinate in ["policy", "build"] {
        let mut changed = root.clone();
        match coordinate {
            "policy" => changed.policy_hash = content_hash(&"different-source-policy").unwrap(),
            "build" => {
                changed.build_fingerprint = content_hash(&"different-episode-build").unwrap()
            }
            _ => unreachable!(),
        }
        changed.validate().unwrap();
        assert_eq!(
            source_context(&next, Some(predecessor(&changed, &source)))
                .unwrap_err()
                .code(),
            "context_conflict",
            "{coordinate}"
        );
    }
}

#[sqlx::test]
async fn source_rejections_reduce_only_the_affected_discovery_coverage(pool: PgPool) {
    use EpisodeCoverageStatus::{Complete, Partial, Unavailable};
    let (store, c) = fixture(&pool).await;
    let mut source = store
        .episode_source(c.source_run_id, &read(&c))
        .await
        .unwrap();
    // Synthetic coverage variants isolate the source-specific degradation rules.
    source.report.summary.news_status.status = "complete".into();
    source.report.summary.graph_status.status = "complete".into();
    source.report.summary.activity_status.status = "complete".into();
    source.report.summary.return_status.status = "complete".into();
    source.report.summary.data_quality.reasons.clear();
    source.run.summary.as_mut().unwrap().market.status = MarketProjectionStatus::Complete;
    source.run.summary.as_mut().unwrap().business.status = BusinessProjectionStatus::Unavailable;
    let coverage = source_coverage(&source).unwrap();
    assert_eq!(
        (coverage.news, coverage.market, coverage.business),
        (Complete, Complete, Unavailable)
    );

    source.report.summary.data_quality.reasons = vec!["news_rejected:1".into()];
    let coverage = source_coverage(&source).unwrap();
    assert_eq!(
        (coverage.news, coverage.market, coverage.business),
        (Partial, Complete, Unavailable)
    );

    source.report.summary.data_quality.reasons = vec!["market_rejected:1".into()];
    let coverage = source_coverage(&source).unwrap();
    assert_eq!(
        (coverage.news, coverage.market, coverage.business),
        (Complete, Partial, Unavailable)
    );
}

#[sqlx::test]
async fn unavailable_business_evidence_does_not_expire_an_existing_episode(pool: PgPool) {
    use dx::domain::{
        episode_inputs::EpisodeInputs, episode_tracking::track_episodes, record::Provenance,
        theme_evidence::ThemeOrigin,
    };
    let (store, root) = fixture(&pool).await;
    let mut source = store
        .episode_source(root.source_run_id, &read(&root))
        .await
        .unwrap();
    // This legal M2 summary shape is also exercised by tests/theme_business.rs:
    // no selection conflicts, but a selected relation's evidence is not yet visible.
    let business = &mut source.run.summary.as_mut().unwrap().business;
    business.status = BusinessProjectionStatus::Complete;
    business.source_selection_conflicts = 0;
    business.unavailable_evidence_relations = 1;
    let coverage = source_coverage(&source).unwrap();
    assert_eq!(coverage.business, EpisodeCoverageStatus::Partial);

    // The following business observation and historical counters are synthetic;
    // they do not claim that the source fixture provides real business history.
    let rules = EpisodeRules::baseline();
    let snapshot = EpisodeSnapshot::new(
        root.clone(),
        EpisodeObservation::new(
            ThemeOrigin::BusinessTarget {
                namespace: "synthetic-business".into(),
                target: "synthetic-target".into(),
            },
            vec![content_hash(&"synthetic-business-observation").unwrap()],
            vec!["TEST.000001.SZ".into()],
            0,
            Provenance::Synthetic,
        )
        .unwrap(),
        EpisodeTransition::Started,
        vec![],
        &rules,
    )
    .unwrap();
    let mut current = root;
    current.sequence = 4;
    current.session_date += chrono::Duration::days(4);
    current.as_of += chrono::Duration::days(4);
    current.previous_run_hash = Some(content_hash(&"synthetic-third-absent-day").unwrap());
    let mut input = EpisodeInputs {
        context: current,
        rules,
        provenance: Provenance::Synthetic,
        observations: vec![],
        previous: vec![EpisodePrior {
            snapshot,
            missing_sessions: 3,
            unknown_sessions: 0,
        }],
        restart_candidates: vec![],
        event_relations: vec![],
        coverage,
    };
    let partial = track_episodes(&input, || false).unwrap();
    assert_eq!(partial.absences.len(), 1);
    assert_eq!(partial.absences[0].missing_sessions, 3);
    assert_eq!(partial.absences[0].unknown_sessions, 1);
    assert_eq!(partial.absences[0].coverage, EpisodeCoverageStatus::Partial);
    assert!(!partial.absences[0].continuation_expired);

    // A complete empty observation still expires the same episode at the boundary.
    source
        .run
        .summary
        .as_mut()
        .unwrap()
        .business
        .unavailable_evidence_relations = 0;
    input.coverage = source_coverage(&source).unwrap();
    assert_eq!(input.coverage.business, EpisodeCoverageStatus::Complete);
    let complete = track_episodes(&input, || false).unwrap();
    assert_eq!(complete.absences[0].missing_sessions, 4);
    assert_eq!(complete.absences[0].unknown_sessions, 0);
    assert!(complete.absences[0].continuation_expired);
}
