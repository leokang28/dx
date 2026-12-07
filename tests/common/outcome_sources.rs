//! Synthetic evidence through real sealed M1/M2/M3 rows in disposable PostgreSQL databases.
use super::*;
use chrono::{DateTime, Utc};
use dx::{
    application::{
        error::AppError,
        member_runs::MemberRepository,
        outcome_inputs::{OutcomeSourceRepository, PreparedOutcomeInput},
    },
    domain::{
        market_features::SecurityFeature, member_request::MemberRunRequest,
        outcome_clock::OutcomeClockStatus, outcome_measure::OutcomeStatus,
        outcome_request::OutcomeRunRequest, outcome_result::calculate_outcomes, time::TimeEvidence,
    },
};

pub(super) async fn fixture(pool: &PgPool) -> (PgStore, StateRunRequest, OutcomeRunRequest) {
    let (store, _, _, state) = state_fixture(pool).await;
    let mut selected = Vec::new();
    for source in &state.sources {
        let report_id: Uuid = sqlx::query_scalar(
            "SELECT t.report_id FROM episode_run e \
             JOIN theme_evidence_run t ON t.id=e.source_run_id WHERE e.id=$1",
        )
        .bind(source.episode_run_id)
        .fetch_one(pool)
        .await
        .unwrap();
        selected.push(serde_json::json!({
            "report_id": report_id,
            "as_of": source.as_of,
            "episode_run_id": source.episode_run_id,
            "member_run_id": null,
            "state_run_id": null,
        }));
    }
    let second_report: Uuid = serde_json::from_value(selected[1]["report_id"].clone()).unwrap();
    let calendar: serde_json::Value =
        sqlx::query_scalar("SELECT request_payload->'calendar' FROM job WHERE id=$1")
            .bind(second_report)
            .fetch_one(pool)
            .await
            .unwrap();
    let request: OutcomeRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key": "synthetic-outcome-sources",
        "episode_run_id": state.sources[0].episode_run_id,
        "episode_id": state.episode_id,
        "trigger_as_of": state.sources[0].as_of,
        "core_member_run_id": null,
        "sources": selected,
        "calendar": calendar,
        "evaluation_as_of": state.sources[1].as_of,
        "previous": null,
        "revision_reason": "initial_outcomes",
    }))
    .unwrap();
    request.validate().unwrap();
    (store, state, request)
}

fn assert_conflict(error: AppError, field: &str) {
    match error {
        AppError::Domain(error) => {
            assert_eq!(error.code, "context_conflict");
            assert_eq!(error.field, field);
        }
        other => panic!("expected context_conflict/{field}, got {other:?}"),
    }
}

fn result_hash(prepared: &PreparedOutcomeInput, request: &OutcomeRunRequest) -> String {
    calculate_outcomes(
        &prepared.data,
        &prepared.version,
        &request.rules,
        &mut || Ok(()),
    )
    .unwrap()
    .content_hash
}

#[sqlx::test]
async fn outcome_sources_keep_original_receipts_core_and_independent_state_pools(pool: PgPool) {
    let (store, state, mut request) = fixture(&pool).await;
    let root = store.episode_step(request.episode_run_id).await.unwrap();
    let selected = root
        .snapshots
        .iter()
        .find(|snapshot| snapshot.episode_id == request.episode_id)
        .unwrap();
    assert_eq!(selected.observation.members, ["000001.SZ"]);
    let evidence_id: Uuid = sqlx::query_scalar("SELECT source_run_id FROM episode_run WHERE id=$1")
        .bind(request.episode_run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let evidence = store.theme_run(evidence_id).await.unwrap();
    let member: MemberRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key": "outcome-trigger-core",
        "evidence_run_id": evidence.id,
        "theme_id": selected.observation.theme_id().unwrap(),
        "freeze_report_id": evidence.report_id,
        "evaluation_report_id": evidence.report_id,
        "evaluation_context": evidence.context,
        "rules": dx::domain::member_rules::MemberRules::baseline(),
        "numeric_environment": env!("DX_NUMERIC_ENV"),
    }))
    .unwrap();
    let member_job = store.create_member_job(&member).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, member_job.id).await;
    let member_run = store.member_run(member_job.id).await.unwrap();
    assert_eq!(member_run.context.as_of, request.trigger_as_of);
    assert_eq!(member_run.summary.as_ref().unwrap().counts.core, 1);
    request.core_member_run_id = Some(member_job.id);
    request.sources[0].member_run_id = Some(member_job.id);

    // The repeated proposition keeps its origin; a shorter outcome calendar
    // cannot discard a still-active confirmation from the previous source day.
    let second_id = request.sources[1].episode_run_id.unwrap();
    let second_step = store.episode_step(second_id).await.unwrap();
    let second_snapshot = second_step
        .snapshots
        .iter()
        .find(|snapshot| snapshot.episode_id == request.episode_id)
        .unwrap();
    assert_eq!(
        second_snapshot.observation.origin,
        selected.observation.origin
    );
    assert_eq!(
        member_run.frozen_context.origin,
        second_snapshot.observation.origin
    );
    let mut short = request.clone();
    short.intent_key = "outcome-short-calendar-prior-core".into();
    short.episode_run_id = second_id;
    short.trigger_as_of = request.sources[1].as_of;
    short.sources = vec![request.sources[1].clone()];
    short.calendar.from = short
        .trigger_as_of
        .with_timezone(&chrono_tz::Asia::Shanghai)
        .date_naive();
    short
        .calendar
        .days
        .retain(|date, _| *date >= short.calendar.from);
    short.calendar.version = "synthetic-short-outcome-calendar".into();
    short.calendar.source_content_hash = content_hash(&short.calendar.days).unwrap();
    assert!(member_run.context.as_of < short.trigger_as_of);
    assert_eq!(short.calendar.days.len(), 1);
    short.validate().unwrap();
    let short_prepared = store.freeze_outcome_input(&short).await.unwrap();
    let prior_core = short_prepared
        .data
        .input
        .plan
        .candidate
        .core
        .as_ref()
        .unwrap();
    assert_eq!(prior_core.member_run_id, member_job.id);
    assert_eq!(prior_core.as_of, member_run.context.as_of);
    assert_eq!(prior_core.securities, ["000001.SZ"]);
    assert_eq!(
        short_prepared.data.input.plan.calendar.from,
        short.calendar.from
    );

    // This state run has its own empty prior pool despite the outcome's confirmed core.
    let state_job = store.create_state_job(&state).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, state_job.id).await;
    for source in &mut request.sources {
        source.state_run_id = Some(state_job.id);
    }
    let prepared = store.freeze_outcome_input(&request).await.unwrap();
    prepared.validate(&request).unwrap();
    assert_eq!(prepared.source_as_of, request.evaluation_as_of);
    assert_eq!(
        prepared.data.input.evaluation_as_of,
        request.evaluation_as_of
    );
    assert_eq!(prepared.data.input.plan.candidate.securities, ["000001.SZ"]);
    let core = prepared.data.input.plan.candidate.core.as_ref().unwrap();
    assert_eq!(core.member_run_id, member_job.id);
    assert_eq!(core.as_of, request.trigger_as_of);
    assert_eq!(core.securities, ["000001.SZ"]);
    assert_eq!(prepared.data.contexts.states.len(), 2);
    for state in &prepared.data.contexts.states {
        assert_eq!(state.state_run_id, state_job.id);
        assert!(state.pool.is_empty());
        assert_eq!(state.snapshot.frame.diffusion.frozen_denominator, 0);
    }
    assert_eq!(prepared.data.contexts.dynamic[0].confirmed, ["000001.SZ"]);
    for day in &prepared.data.input.days {
        assert_eq!(day.observations.len(), 1);
        assert!(day.benchmark.is_none());
        let observation = &day.observations[0];
        let quote = observation.quote.as_ref().unwrap();
        let report = day.report.as_ref().unwrap();
        let feature: serde_json::Value = sqlx::query_scalar(
            "SELECT f.content FROM candidate_report r \
             JOIN daily_security_feature f ON f.run_id=r.market_run_id \
             WHERE r.id=$1 AND f.security_id='000001.SZ'",
        )
        .bind(report.report_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        let feature: SecurityFeature = serde_json::from_value(feature).unwrap();
        let price = feature.price_context.current.unwrap();
        assert_eq!(quote.raw_close, price.raw_close);
        assert_eq!(quote.adj_factor, price.adj_factor);
        assert_eq!(quote.raw_close, "10.8");
        assert_eq!(quote.adj_factor.as_deref(), Some("1"));
        assert_eq!(quote.reference.input_unit_id, price.reference.input_unit_id);
        assert_eq!(
            quote.reference.member_ordinal,
            price.reference.member_ordinal
        );
        assert_eq!(
            quote.reference.source_content_hash,
            price.reference.source_content_hash
        );
        let received: DateTime<Utc> = sqlx::query_scalar(
            "SELECT (metadata->>'first_read_at')::timestamptz FROM direct_input_unit WHERE id=$1",
        )
        .bind(quote.reference.input_unit_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(quote.evidence.times.ingested_at, received);
        assert!(received > request.evaluation_as_of);
        assert_ne!(received, report.as_of);
        assert_eq!(
            quote.evidence.source_hash,
            quote.reference.source_content_hash
        );
        assert!(matches!(
            quote.evidence.times.version_published_at,
            TimeEvidence::Unverified { .. }
        ));
        assert!(observation.actions.is_none());
        assert!(observation.special.is_none());
    }
    let result = calculate_outcomes(
        &prepared.data,
        &prepared.version,
        &request.rules,
        &mut || Ok(()),
    )
    .unwrap();
    let first = &result.returns.windows[0];
    assert_eq!(first.clock.horizon, 1);
    assert_eq!(
        first.analysis_price.endpoint_return.status,
        OutcomeStatus::Observed
    );
    assert_eq!(
        first.analysis_price.endpoint_return.value.as_deref(),
        Some("0")
    );
    assert_eq!(
        first.total_return.endpoint_return.status,
        OutcomeStatus::Incomplete
    );
    assert_eq!(first.excess_return.status, OutcomeStatus::Incomplete);
    assert_eq!(
        result.returns.windows[1].clock.status,
        OutcomeClockStatus::CalendarPending
    );
    assert_eq!(
        result.returns.windows[1]
            .analysis_price
            .endpoint_return
            .status,
        OutcomeStatus::Pending
    );
    assert!(
        result
            .contexts
            .iter()
            .all(|frame| frame.state_pool_matches_candidate == Some(false))
    );
    assert!(
        result
            .observations
            .iter()
            .all(|frame| frame.fixed_denominator == 1 && frame.core_denominator == Some(1))
    );
    let input_hash = prepared.data.fingerprint(&request.rules).unwrap();
    let repeat = store.freeze_outcome_input(&request).await.unwrap();
    assert_eq!(repeat.data.fingerprint(&request.rules).unwrap(), input_hash);
    assert_eq!(result_hash(&repeat, &request), result.content_hash);

    sqlx::raw_sql("DROP TABLE stock_daily; DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    let without_raw = store.freeze_outcome_input(&request).await.unwrap();
    assert_eq!(
        without_raw.data.fingerprint(&request.rules).unwrap(),
        input_hash
    );
    assert_eq!(result_hash(&without_raw, &request), result.content_hash);
}

async fn replace_feature(pool: &PgPool, run: Uuid, feature: &SecurityFeature) {
    sqlx::raw_sql("ALTER TABLE daily_security_feature DISABLE TRIGGER USER")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE daily_security_feature SET content=$2,content_hash=$3 WHERE run_id=$1 AND security_id='000001.SZ'")
        .bind(run).bind(serde_json::to_value(feature).unwrap()).bind(content_hash(feature).unwrap())
        .execute(pool).await.unwrap();
    sqlx::raw_sql("ALTER TABLE daily_security_feature ENABLE TRIGGER USER")
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test]
async fn outcome_sources_reject_wrong_selection_and_corrupt_sealed_coordinates(pool: PgPool) {
    let (store, _, request) = fixture(&pool).await;
    let baseline = store.freeze_outcome_input(&request).await.unwrap();
    let mut wrong = request.clone();
    wrong.sources[1].as_of -= chrono::Duration::seconds(1);
    assert_eq!(
        store.freeze_outcome_input(&wrong).await.unwrap_err().code(),
        "not_found"
    );

    let second = request.sources[1].episode_run_id.unwrap();
    let branch: serde_json::Value =
        sqlx::query_scalar("SELECT request_payload->'request' FROM job WHERE id=$1")
            .bind(second)
            .fetch_one(&pool)
            .await
            .unwrap();
    let mut branch: EpisodeRunRequest = serde_json::from_value(branch).unwrap();
    branch.intent_key = "outcome-unrelated-episode-root".into();
    branch.previous_run_id = None;
    let branch_job = store.create_episode_job(&branch).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, branch_job.id).await;
    wrong = request.clone();
    wrong.sources[1].episode_run_id = Some(branch_job.id);
    assert_conflict(
        store.freeze_outcome_input(&wrong).await.unwrap_err(),
        "outcome_episode_branch",
    );

    wrong = request.clone();
    let overlap = *wrong.calendar.days.keys().next().unwrap();
    wrong.calendar.days.insert(overlap, false);
    wrong.calendar.source_content_hash = content_hash(&wrong.calendar.days).unwrap();
    wrong.validate().unwrap();
    assert_conflict(
        store.freeze_outcome_input(&wrong).await.unwrap_err(),
        "outcome_calendar_overlap",
    );

    let (market, value): (Uuid, serde_json::Value) = sqlx::query_as(
        "SELECT f.run_id,f.content FROM candidate_report r \
         JOIN daily_security_feature f ON f.run_id=r.market_run_id \
         WHERE r.id=$1 AND f.security_id='000001.SZ'",
    )
    .bind(request.sources[1].report_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let original: SecurityFeature = serde_json::from_value(value).unwrap();
    let mut corrupt = original.clone();
    let old_hash = &original
        .price_context
        .current
        .as_ref()
        .unwrap()
        .reference
        .source_content_hash;
    let false_hash = if old_hash == &"f".repeat(64) {
        "e".repeat(64)
    } else {
        "f".repeat(64)
    };
    corrupt
        .price_context
        .current
        .as_mut()
        .unwrap()
        .reference
        .source_content_hash
        .clone_from(&false_hash);
    corrupt
        .price_return
        .current_reference
        .as_mut()
        .unwrap()
        .source_content_hash = false_hash;
    // Both JSON references agree and the full row hash is valid; the SQL member linkage differs.
    replace_feature(&pool, market, &corrupt).await;
    let stored_hash: String = sqlx::query_scalar("SELECT content_hash FROM daily_security_feature WHERE run_id=$1 AND security_id='000001.SZ'")
        .bind(market).fetch_one(&pool).await.unwrap();
    assert_eq!(stored_hash, content_hash(&corrupt).unwrap());
    assert_conflict(
        store.freeze_outcome_input(&request).await.unwrap_err(),
        "outcome_quote_source_reference",
    );
    replace_feature(&pool, market, &original).await;

    let unit = baseline.data.input.days[0].observations[0]
        .quote
        .as_ref()
        .unwrap()
        .reference
        .input_unit_id;
    let metadata: serde_json::Value =
        sqlx::query_scalar("SELECT metadata FROM direct_input_unit WHERE id=$1")
            .bind(unit)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::raw_sql("ALTER TABLE direct_input_unit DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE direct_input_unit SET metadata=metadata-'first_read_at' WHERE id=$1")
        .bind(unit)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE direct_input_unit ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    assert_conflict(
        store.freeze_outcome_input(&request).await.unwrap_err(),
        "outcome_receipt_missing",
    );
    sqlx::raw_sql("ALTER TABLE direct_input_unit DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE direct_input_unit SET metadata=$2 WHERE id=$1")
        .bind(unit)
        .bind(metadata)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE direct_input_unit ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();

    sqlx::raw_sql("ALTER TABLE market_discovery_run DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE market_discovery_run SET expected_securities=expected_securities+1 WHERE id=$1",
    )
    .bind(market)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql("ALTER TABLE market_discovery_run ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    assert_conflict(
        store.freeze_outcome_input(&request).await.unwrap_err(),
        "state_market_parent",
    );
    sqlx::raw_sql("ALTER TABLE market_discovery_run DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE market_discovery_run SET expected_securities=expected_securities-1 WHERE id=$1",
    )
    .bind(market)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql("ALTER TABLE market_discovery_run ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .freeze_outcome_input(&request)
            .await
            .unwrap()
            .data
            .fingerprint(&request.rules)
            .unwrap(),
        baseline.data.fingerprint(&request.rules).unwrap()
    );
}

#[sqlx::test]
async fn outcome_sources_keep_unmapped_candidates_and_unknown_flags(pool: PgPool) {
    let (store, _, mut request) = fixture(&pool).await;
    let root = store.episode_step(request.episode_run_id).await.unwrap();
    request.episode_id = root
        .snapshots
        .iter()
        .find(|snapshot| snapshot.observation.members.is_empty())
        .unwrap()
        .episode_id
        .clone();
    let prepared = store.freeze_outcome_input(&request).await.unwrap();
    assert!(prepared.data.input.plan.candidate.securities.is_empty());
    assert!(prepared.data.input.plan.candidate.core.is_none());
    assert_eq!(prepared.data.input.days.len(), 2);
    assert!(
        prepared
            .data
            .input
            .days
            .iter()
            .all(|day| day.observations.is_empty())
    );
    let result = calculate_outcomes(
        &prepared.data,
        &prepared.version,
        &request.rules,
        &mut || Ok(()),
    )
    .unwrap();
    assert_eq!(
        result
            .returns
            .windows
            .iter()
            .map(|window| window.clock.horizon)
            .collect::<Vec<_>>(),
        [1, 3, 5, 10]
    );
    for window in &result.returns.windows {
        for measure in [
            &window.total_return.endpoint_return,
            &window.total_return.close_mfe,
            &window.total_return.close_mae,
            &window.total_return.close_max_drawdown,
            &window.analysis_price.endpoint_return,
            &window.analysis_price.close_mfe,
            &window.analysis_price.close_mae,
            &window.analysis_price.close_max_drawdown,
            &window.excess_return,
        ] {
            assert_eq!(measure.status, OutcomeStatus::NotApplicable);
            assert_eq!(measure.denominator, 0);
            assert!(measure.value.is_none());
        }
    }
    assert_eq!(result.labels.one_day_wonder.value, None);
    assert_eq!(result.labels.startup_failed.value, None);
    assert!(!result.labels.one_day_wonder.reasons.is_empty());
    assert!(!result.labels.startup_failed.reasons.is_empty());
}

#[sqlx::test]
async fn outcome_sources_follow_current_origin_for_dynamic_confirmations(pool: PgPool) {
    let (store, sources, base) = m1::fixture(&pool).await;
    let first_as_of = base.as_of + chrono::Duration::days(1);
    sqlx::query("INSERT INTO news_article(public_id,source,source_item_id,published_at,title,content,source_url) VALUES('outcome-first-order','synthetic','outcome-first-order',$1,'000001.SZ 000002.SZ 000003.SZ 签订订单1亿元','000001.SZ 000002.SZ 000003.SZ 签订订单1亿元',NULL)")
        .bind(first_as_of - chrono::Duration::hours(6)).execute(&pool).await.unwrap();
    let first_request = next_day(&pool, &store, &sources, &base, 1, false).await;
    let first_job = store.create_episode_job(&first_request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, first_job.id).await;
    let root = store.episode_step(first_job.id).await.unwrap();
    let initial = root
        .snapshots
        .iter()
        .find(|snapshot| snapshot.observation.members == ["000001.SZ", "000002.SZ", "000003.SZ"])
        .unwrap();
    let third_as_of = base.as_of + chrono::Duration::days(2);
    // A genuinely different published proposition creates a new event through M1.
    // No sealed source, identity or confirmation is rewritten for this scenario.
    sqlx::query("INSERT INTO news_article(public_id,source,source_item_id,published_at,title,content,source_url) VALUES('outcome-new-order','synthetic','outcome-new-order',$1,'000001.SZ 000002.SZ 000003.SZ 签订新订单2亿元','000001.SZ 000002.SZ 000003.SZ 签订新订单2亿元',NULL)")
        .bind(third_as_of - chrono::Duration::hours(6)).execute(&pool).await.unwrap();
    let mut third_request = next_day(&pool, &store, &sources, &base, 2, false).await;
    third_request.previous_run_id = Some(first_job.id);
    let third_job = store.create_episode_job(&third_request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, third_job.id).await;
    let third = store.episode_step(third_job.id).await.unwrap();
    let current = third
        .snapshots
        .iter()
        .find(|snapshot| snapshot.observation.members == ["000001.SZ", "000002.SZ", "000003.SZ"])
        .unwrap();
    assert_eq!(current.episode_id, initial.episode_id);
    assert_eq!(current.transition, EpisodeTransition::Continued);
    assert_ne!(current.observation.origin, initial.observation.origin);
    assert_eq!(current.parents.len(), 1);
    assert!(!current.parents[0].evidence.same_origin);
    assert_eq!(current.parents[0].evidence.common_members, 3);
    assert_eq!(current.parents[0].evidence.union_members, 3);

    let evidence = store
        .theme_run(third_request.evidence_run_id)
        .await
        .unwrap();
    let member: MemberRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key": "outcome-current-origin-members",
        "evidence_run_id": evidence.id,
        "theme_id": current.observation.theme_id().unwrap(),
        "freeze_report_id": evidence.report_id,
        "evaluation_report_id": evidence.report_id,
        "evaluation_context": evidence.context,
        "rules": dx::domain::member_rules::MemberRules::baseline(),
        "numeric_environment": env!("DX_NUMERIC_ENV"),
    }))
    .unwrap();
    let member_job = store.create_member_job(&member).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, member_job.id).await;
    let member_run = store.member_run(member_job.id).await.unwrap();
    assert_eq!(member_run.frozen_context.origin, current.observation.origin);
    assert_ne!(member_run.frozen_context.origin, initial.observation.origin);
    assert_eq!(member_run.context.as_of, third_as_of);
    let calendar: serde_json::Value =
        sqlx::query_scalar("SELECT request_payload->'calendar' FROM job WHERE id=$1")
            .bind(evidence.report_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let first_evidence = store
        .theme_run(first_request.evidence_run_id)
        .await
        .unwrap();
    let request: OutcomeRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key": "outcome-origin-change",
        "episode_run_id": first_job.id,
        "episode_id": initial.episode_id,
        "trigger_as_of": first_as_of,
        "core_member_run_id": null,
        "sources": [
            {"report_id":first_evidence.report_id,"as_of":first_as_of,"episode_run_id":first_job.id,"member_run_id":null,"state_run_id":null},
            {"report_id":evidence.report_id,"as_of":third_as_of,"episode_run_id":third_job.id,"member_run_id":member_job.id,"state_run_id":null}
        ],
        "calendar":calendar,"evaluation_as_of":third_as_of,"previous":null,
        "revision_reason":"initial_outcomes"
    })).unwrap();
    let prepared = store.freeze_outcome_input(&request).await.unwrap();
    assert_eq!(prepared.data.contexts.dynamic.len(), 2);
    let dynamic = prepared.data.contexts.dynamic.last().unwrap();
    assert_eq!(dynamic.as_of, third_as_of);
    assert_eq!(dynamic.episode_id, initial.episode_id);
    assert_eq!(dynamic.episode_run_id, third_job.id);
    assert_eq!(dynamic.member_run_id, Some(member_job.id));
    assert!(dynamic.confirmation_complete);
    assert_eq!(dynamic.discovered, ["000001.SZ", "000002.SZ", "000003.SZ"]);
    assert_eq!(
        dynamic.confirmed.len(),
        member_run.summary.as_ref().unwrap().counts.core
            + member_run.summary.as_ref().unwrap().counts.responsive
    );
    assert_eq!(
        prepared.data.input.plan.candidate.snapshot_id,
        initial.snapshot_id
    );
    assert_eq!(
        prepared.data.input.plan.candidate.securities,
        ["000001.SZ", "000002.SZ", "000003.SZ"]
    );
    assert!(
        prepared.data.input.plan.candidate.core.is_none(),
        "future core evidence cannot change the trigger's core"
    );
}
