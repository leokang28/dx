//! Synthetic history source contracts over immutable local PostgreSQL products.
use super::*;
use chrono::{DateTime, Duration, Utc};
use dx::{
    application::{
        error::AppError, history_inputs::HistorySourceRepository, member_runs::MemberRepository,
    },
    domain::{
        history_request::HistoryRunRequest,
        member_request::MemberRunRequest,
        news_input::{Article, PARSER, PROJECTION},
        theme_evidence::ThemeOrigin,
        time::Mode,
    },
};

pub(super) async fn fixture(pool: &PgPool) -> (PgStore, StateRunRequest, HistoryRunRequest) {
    let (store, state, outcome) = super::outcome_sources::fixture(pool).await;
    let mut sources = Vec::new();
    for selected in &state.sources {
        let evidence: Uuid =
            sqlx::query_scalar("SELECT source_run_id FROM episode_run WHERE id=$1")
                .bind(selected.episode_run_id)
                .fetch_one(pool)
                .await
                .unwrap();
        sources.push(serde_json::json!({"evidence_run_id":evidence,"as_of":selected.as_of}));
    }
    let request: HistoryRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-history-sources", "sources":sources,
        "calendar":outcome.calendar, "previous_episode_run_id":null,
    }))
    .unwrap();
    request.validate().unwrap();
    assert_eq!(request.state_rules.version, "m3-state-v2");
    (store, state, request)
}

pub(super) async fn complete_candidate_fixture(
    pool: &PgPool,
) -> (PgStore, Vec<StateSourceRequest>, HistoryRunRequest) {
    // Synthetic raw articles pass through the real M1 discovery and M2 projection.
    // The order trigger has no security id; the other mapped news remain intact.
    let (store, sources, base) =
        m1::fixture_with_news(pool, Some("公司拟签订1至2亿元订单。")).await;
    let root = source(&store, &sources, &base, "history-complete-root").await;
    let root_job = store.create_episode_job(&root).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, root_job.id).await;
    // next_day repeats the unmapped order; retain an independently mapped
    // expansion event on that second day as well, before its input is captured.
    sqlx::query("INSERT INTO news_article SELECT 'history-mapped-return',source,'history-mapped-return',$1,title,content,source_url FROM news_article WHERE public_id='normal'")
        .bind(base.as_of + Duration::days(1) - Duration::hours(5))
        .execute(pool).await.unwrap();
    let mut next = next_day(pool, &store, &sources, &base, 1, true).await;
    next.previous_run_id = Some(root_job.id);
    let next_job = store.create_episode_job(&next).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, next_job.id).await;
    let calendar: serde_json::Value = sqlx::query_scalar(
        "SELECT i.payload->'calendar' FROM theme_evidence_run t \
         JOIN candidate_report_intent i ON i.job_id=t.report_id WHERE t.id=$1",
    )
    .bind(next.evidence_run_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let request: HistoryRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-history-complete-candidates",
        "sources":[
            {"evidence_run_id":root.evidence_run_id,"as_of":root.context.as_of},
            {"evidence_run_id":next.evidence_run_id,"as_of":next.context.as_of},
        ],
        "calendar":calendar,"previous_episode_run_id":null,
    }))
    .unwrap();
    request.validate().unwrap();
    let episodes = vec![
        StateSourceRequest {
            episode_run_id: root_job.id,
            as_of: root.context.as_of,
            member_run_id: None,
        },
        StateSourceRequest {
            episode_run_id: next_job.id,
            as_of: next.context.as_of,
            member_run_id: None,
        },
    ];
    (store, episodes, request)
}

fn conflict(error: AppError, field: &str) {
    match error {
        AppError::Domain(error) => {
            assert_eq!(error.code, "context_conflict");
            assert_eq!(error.field, field);
        }
        other => panic!("expected context_conflict/{field}, got {other:?}"),
    }
}

async fn numeric_environment(pool: &PgPool, reports: &[Uuid], value: &str) {
    // Model a coherent older release's frozen numerical environment only in
    // this disposable DB. Neither operation executes that historical model.
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql("ALTER TABLE candidate_report_intent DISABLE TRIGGER USER; ALTER TABLE market_discovery_run DISABLE TRIGGER USER")
        .execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE candidate_report_intent SET payload=jsonb_set(payload,'{numeric_environment}',to_jsonb($2::text)) WHERE job_id=ANY($1)")
        .bind(reports).bind(value).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE market_discovery_run SET numeric_environment=$2 WHERE id IN (SELECT market_run_id FROM candidate_report WHERE id=ANY($1))")
        .bind(reports).bind(value).execute(&mut *tx).await.unwrap();
    sqlx::raw_sql("ALTER TABLE candidate_report_intent ENABLE TRIGGER USER; ALTER TABLE market_discovery_run ENABLE TRIGGER USER")
        .execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

#[sqlx::test]
async fn history_sources_freeze_complete_counts_and_replay_without_raw_or_current_numeric_abi(
    pool: PgPool,
) {
    let (store, episodes, request) = complete_candidate_fixture(&pool).await;
    let before: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let prepared = store.freeze_history_input(&request).await.unwrap();
    let after: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    prepared.validate(&request).unwrap();
    assert!(prepared.frozen_at >= before && prepared.frozen_at <= after);
    assert!(prepared.frozen_at > request.sources.last().unwrap().as_of);
    assert_eq!(prepared.days.len(), 2);
    assert_eq!(
        prepared.input_manifest_id,
        prepared.days[0].input_manifest_id
    );
    assert!(prepared.prior_members.is_empty() && prepared.previous.is_none());
    for ((day, selected), episode) in prepared.days.iter().zip(&request.sources).zip(&episodes) {
        let input = store.episode_input(episode.episode_run_id).await.unwrap();
        let (observations, links): (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM theme_observation WHERE run_id=$1),(SELECT count(*) FROM theme_link WHERE run_id=$1)",
        ).bind(selected.evidence_run_id).fetch_one(&pool).await.unwrap();
        assert_eq!(day.evidence_run_id, selected.evidence_run_id);
        assert_eq!(day.evidence_hash, input.context.source_hash);
        assert_eq!(day.as_of, selected.as_of);
        assert_eq!(day.observations, observations as usize);
        assert_eq!(day.links, links as usize);
        assert_eq!(day.projected_observations, input.observations.len());
        assert!(day.projected_observations > 0);
        assert!(
            input
                .observations
                .iter()
                .any(|observation| observation.members.is_empty()
                    && matches!(observation.origin, ThemeOrigin::NewsEvent { .. }))
        );
        assert!(
            input
                .observations
                .iter()
                .any(|observation| !observation.members.is_empty()
                    && matches!(observation.origin, ThemeOrigin::NewsEvent { .. }))
        );
        assert_eq!(
            day.projection_hash,
            content_hash(&input.observations).unwrap()
        );
        assert_eq!(day.calendar_hash, content_hash(&day.calendar).unwrap());
        assert!(day.relation_hashes.is_empty());
        assert!(day.members.is_empty());
    }
    let hash = prepared.content_hash(&request).unwrap();
    let repeat = store.freeze_history_input(&request).await.unwrap();
    assert_eq!(repeat.business_hash, prepared.business_hash);
    assert_eq!(
        serde_json::to_value(&repeat.days).unwrap(),
        serde_json::to_value(&prepared.days).unwrap()
    );
    let mut tampered = prepared.clone();
    tampered.days[0].report_hash = "f".repeat(64);
    conflict(
        tampered.validate(&request).unwrap_err(),
        "history_business_hash",
    );

    sqlx::raw_sql("DROP TABLE stock_daily; DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    let replay = store.freeze_history_input(&request).await.unwrap();
    assert_eq!(replay.business_hash, prepared.business_hash);
    assert_eq!(prepared.content_hash(&request).unwrap(), hash);

    // A mixed policy range is refused, but a consistently old recorded ABI is
    // readable without DailyReportRequest::validate imposing today's build.
    numeric_environment(
        &pool,
        &[prepared.days[0].report_id],
        "synthetic-old-release-abi",
    )
    .await;
    conflict(
        store.freeze_history_input(&request).await.unwrap_err(),
        "history_source_policy",
    );
    numeric_environment(
        &pool,
        &[prepared.days[1].report_id],
        "synthetic-old-release-abi",
    )
    .await;
    let old = store.freeze_history_input(&request).await.unwrap();
    assert!(
        old.days
            .iter()
            .all(|day| day.numeric_environment == "synthetic-old-release-abi")
    );
    assert_ne!(old.business_hash, prepared.business_hash);
    assert_eq!(
        old.days[0].projection_hash,
        prepared.days[0].projection_hash
    );
    assert_eq!(prepared.content_hash(&request).unwrap(), hash);
}

#[sqlx::test]
async fn history_sources_bind_current_prior_and_previous_and_reject_conflicts(pool: PgPool) {
    let (store, state, mut request) = fixture(&pool).await;
    let evidence = store
        .theme_run(request.sources[0].evidence_run_id)
        .await
        .unwrap();
    let step = store
        .episode_step(state.sources[0].episode_run_id)
        .await
        .unwrap();
    let observation = &step
        .snapshots
        .iter()
        .find(|snapshot| snapshot.observation.members == ["000001.SZ"])
        .unwrap()
        .observation;
    let mut member_request: MemberRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-history-current-member", "evidence_run_id":evidence.id,
        "theme_id":observation.theme_id().unwrap(), "freeze_report_id":evidence.report_id,
        "evaluation_report_id":evidence.report_id, "evaluation_context":evidence.context,
        "rules":dx::domain::member_rules::MemberRules::baseline(),
        "numeric_environment":env!("DX_NUMERIC_ENV"),
    }))
    .unwrap();
    let job = store.create_member_job(&member_request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, job.id).await;
    request.sources[0].member_run_ids = vec![job.id];
    let current = store.freeze_history_input(&request).await.unwrap();
    assert_eq!(current.days[0].members.len(), 1);
    let selected = &current.days[0].members[0];
    let member_run = store.member_run(job.id).await.unwrap();
    assert_eq!(selected.run_id, job.id);
    assert_eq!(
        selected.content_hash,
        member_run.content_hash.as_ref().unwrap().as_str()
    );
    assert_eq!(selected.origin, observation.origin);
    assert_eq!(selected.evaluation_report_id, current.days[0].report_id);
    assert_eq!(selected.as_of, request.sources[0].as_of);
    assert_eq!(selected.member_count, member_run.expected_members);
    assert_eq!(
        selected.numeric_environment,
        current.days[0].numeric_environment
    );

    let mut short = request.clone();
    short.sources.remove(0);
    short.prior_member_run_ids = vec![job.id];
    short.previous_episode_run_id = Some(state.sources[0].episode_run_id);
    short.calendar.from = current.days[1].session_date;
    short
        .calendar
        .days
        .retain(|date, _| *date >= short.calendar.from);
    short.calendar.source_content_hash = content_hash(&short.calendar.days).unwrap();
    short.validate().unwrap();
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let one_connection = PgStore::new(single.clone());
    let prior = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        one_connection.freeze_history_input(&short),
    )
    .await
    .expect("history freeze must not acquire a second connection while holding its transaction")
    .unwrap();
    single.close().await;
    assert_eq!(prior.days.len(), 1);
    assert_eq!(prior.prior_members.len(), 1);
    assert_eq!(prior.prior_members[0].run_id, job.id);
    assert!(prior.prior_members[0].as_of < prior.days[0].as_of);
    assert_eq!(prior.prior_members[0].rows_hash, selected.rows_hash);
    let previous = prior.previous.as_ref().unwrap();
    assert_eq!(previous.run_id, state.sources[0].episode_run_id);
    assert_eq!(previous.content_hash, step.content_hash);
    assert_eq!(previous.context.session_date, current.days[0].session_date);

    let mut bad = short.clone();
    bad.prior_member_run_ids.clear();
    bad.sources[0].member_run_ids = vec![job.id];
    conflict(
        store.freeze_history_input(&bad).await.unwrap_err(),
        "history_member_source",
    );
    bad = short.clone();
    bad.previous_episode_run_id = Some(state.sources[1].episode_run_id);
    conflict(
        store.freeze_history_input(&bad).await.unwrap_err(),
        "history_previous",
    );
    bad = request.clone();
    bad.sources[0].member_run_ids.clear();
    bad.prior_member_run_ids = vec![job.id];
    conflict(
        store.freeze_history_input(&bad).await.unwrap_err(),
        "history_member_source",
    );
    bad = request.clone();
    bad.sources[0].as_of += Duration::microseconds(1);
    conflict(
        store.freeze_history_input(&bad).await.unwrap_err(),
        "history_source_as_of",
    );
    bad = request.clone();
    bad.sources.pop();
    bad.sources[0].evidence_run_id = request.sources[1].evidence_run_id;
    conflict(
        store.freeze_history_input(&bad).await.unwrap_err(),
        "history_source_as_of",
    );
    bad = request.clone();
    bad.calendar.source = "different-synthetic-calendar".into();
    conflict(
        store.freeze_history_input(&bad).await.unwrap_err(),
        "history_calendar_source",
    );
    bad = request.clone();
    let old_date = current.days[0].session_date.pred_opt().unwrap();
    let old_open = *bad.calendar.days.get(&old_date).unwrap();
    bad.calendar.days.insert(old_date, !old_open);
    bad.calendar.source_content_hash = content_hash(&bad.calendar.days).unwrap();
    conflict(
        store.freeze_history_input(&bad).await.unwrap_err(),
        "history_calendar_overlap",
    );

    member_request.intent_key = "synthetic-history-ambiguous-member".into();
    let duplicate_origin = store.create_member_job(&member_request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, duplicate_origin.id).await;
    bad = request.clone();
    bad.sources[0].member_run_ids.push(duplicate_origin.id);
    conflict(
        store.freeze_history_input(&bad).await.unwrap_err(),
        "history_member_ambiguity",
    );

    let original: serde_json::Value =
        sqlx::query_scalar("SELECT payload FROM theme_member_intent WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE theme_member_intent DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_member_intent SET payload=jsonb_set(payload,'{numeric_environment}',to_jsonb('synthetic-conflicting-abi'::text)) WHERE job_id=$1")
        .bind(job.id).execute(&mut *tx).await.unwrap();
    sqlx::query("ALTER TABLE theme_member_intent ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    conflict(
        store.freeze_history_input(&request).await.unwrap_err(),
        "history_member_source",
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE theme_member_intent DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_member_intent SET payload=$2 WHERE job_id=$1")
        .bind(job.id)
        .bind(original)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE theme_member_intent ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        store
            .freeze_history_input(&request)
            .await
            .unwrap()
            .business_hash,
        current.business_hash
    );
}

async fn synthetic_article(
    pool: &PgPool,
    store: &PgStore,
    name: &str,
    published: DateTime<Utc>,
    received: DateTime<Utc>,
) -> Uuid {
    // Create a new explicitly synthetic captured unit with its own fixed receipt;
    // never rewrite the real wall-clock receipt of an existing sealed source.
    let article = Article {
        public_id: name.into(),
        source: "synthetic".into(),
        source_item_id: name.into(),
        published_at: published,
        title: Some("合成关系证据".into()),
        content: Some("合成关系证据，非历史研究资格".into()),
        source_url: None,
    };
    article.validate().unwrap();
    let source_hash = article.fingerprint().unwrap();
    let as_of = published.max(received) + Duration::hours(1);
    let scope = InputScope::News(NewsReadRequest {
        from: published - Duration::hours(1),
        to: published + Duration::seconds(1),
        as_of,
    });
    let members = vec![InputMember {
        key: InputKey::News(article.key()),
        source_content_hash: source_hash.clone(),
        rejection: None,
    }];
    let capture = CapturedUnit {
        metadata: UnitMetadata {
            scope: scope.clone(),
            projection_version: PROJECTION.into(),
            parser_version: PARSER.into(),
            started_at: received,
            first_read_at: received,
            scanned: 1,
            accepted: 1,
            rejected: 0,
            source_scan_hash: content_hash(&members).unwrap(),
        },
        members,
    };
    let manifest = store
        .create_manifest(
            name,
            &InputPlan {
                version: "direct-plan-v1".into(),
                as_of,
                mode: Mode::Exploratory,
                units: vec![scope],
            },
        )
        .await
        .unwrap();
    let unit = persist_unit(store, manifest.id, 0, &capture).await.unwrap();
    store.seal_manifest(manifest.id).await.unwrap();
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO article_evidence(id,input_unit_id,member_ordinal,source,public_id,source_content_hash,published_at,first_read_at,title_only,title_excerpt) VALUES($1,$2,0,'synthetic',$3,$4,$5,$6,false,'合成关系证据')")
        .bind(id).bind(unit).bind(name).bind(source_hash).bind(published).bind(received)
        .execute(pool).await.unwrap();
    id
}

#[sqlx::test]
async fn history_sources_freeze_all_relation_pages_and_preserve_old_selection_after_late_append(
    pool: PgPool,
) {
    let (store, state, request) = fixture(&pool).await;
    let empty = store.freeze_history_input(&request).await.unwrap();
    assert!(empty.days.iter().all(|day| day.relation_hashes.is_empty()));
    let empty_hash = empty.content_hash(&request).unwrap();
    let event = empty.days[0].current_event_ids[0].clone();
    let other: String =
        sqlx::query_scalar("SELECT id FROM news_event WHERE id<>$1 ORDER BY id LIMIT 1")
            .bind(&event)
            .fetch_one(&pool)
            .await
            .unwrap();
    let at = request.sources[0].as_of;
    let end = request.sources.last().unwrap().as_of;
    let evidence = synthetic_article(
        &pool,
        &store,
        "synthetic-history-relations",
        at - Duration::hours(4),
        at - Duration::hours(3),
    )
    .await;
    let visible = EventRelationRequest {
        from_event: event,
        to_event: other,
        kind: "updates".into(),
        evidence_id: evidence,
        effective_at: at - Duration::hours(2),
        known_at: at - Duration::hours(1),
        reason: "synthetic complete relation page".into(),
    };
    let mut expected = Vec::new();
    for ordinal in 0..129 {
        let mut relation = visible.clone();
        relation.reason = format!("synthetic complete relation {ordinal}");
        store.append_relation(&relation).await.unwrap();
        expected.push(content_hash(&relation).unwrap());
    }
    expected.sort();
    let mut future_known = visible.clone();
    future_known.known_at = end + Duration::hours(1);
    let mut future_effective = visible.clone();
    future_effective.effective_at = end + Duration::hours(1);
    let unpublished = synthetic_article(
        &pool,
        &store,
        "synthetic-history-scheduled",
        end + Duration::hours(1),
        at - Duration::hours(3),
    )
    .await;
    let mut future_publication = visible.clone();
    future_publication.evidence_id = unpublished;
    for relation in [&future_known, &future_effective, &future_publication] {
        store.append_relation(relation).await.unwrap();
    }
    let frozen = store.freeze_history_input(&request).await.unwrap();
    assert_eq!(frozen.days[0].relation_hashes, expected);
    assert_eq!(frozen.days[0].relation_hashes.len(), 129);
    for day in &frozen.days {
        for hidden in [&future_known, &future_effective, &future_publication] {
            assert!(!day.relation_hashes.contains(&content_hash(hidden).unwrap()));
        }
    }
    let frozen_hash = frozen.content_hash(&request).unwrap();
    assert_ne!(frozen.business_hash, empty.business_hash);
    let mut late = visible.clone();
    late.reason = "synthetic later registration of previously available evidence".into();
    let late_id = store.append_relation(&late).await.unwrap();
    expected.push(content_hash(&late).unwrap());
    expected.sort();
    let changed = store.freeze_history_input(&request).await.unwrap();
    assert_eq!(changed.days[0].relation_hashes, expected);
    assert_ne!(changed.business_hash, frozen.business_hash);
    frozen.validate(&request).unwrap();
    assert_eq!(frozen.content_hash(&request).unwrap(), frozen_hash);
    assert_eq!(empty.content_hash(&request).unwrap(), empty_hash);
    assert_eq!(
        store
            .freeze_history_input(&request)
            .await
            .unwrap()
            .business_hash,
        changed.business_hash
    );

    // Register only after late append: an explicit old empty set must stay
    // empty, while an ordinary new intent still discovers all visible rows.
    let mut empty_child = store
        .episode_request(state.sources[0].episode_run_id)
        .await
        .unwrap();
    empty_child.intent_key = "history-episode-frozen-empty".into();
    let empty_job = store
        .create_history_episode_job(&empty_child, &empty.days[0].relation_hashes)
        .await
        .unwrap();
    assert!(
        store
            .episode_input(empty_job.id)
            .await
            .unwrap()
            .event_relations
            .is_empty()
    );
    finish(&store, &FrozenEvidenceOnly, empty_job.id).await;
    assert_eq!(
        store
            .create_history_episode_job(&empty_child, &empty.days[0].relation_hashes)
            .await
            .unwrap()
            .id,
        empty_job.id
    );
    conflict(
        store
            .create_history_episode_job(&empty_child, &frozen.days[0].relation_hashes)
            .await
            .unwrap_err(),
        "intent_key",
    );
    conflict(
        store.create_episode_job(&empty_child).await.unwrap_err(),
        "intent_key",
    );
    let mut ordinary_child = empty_child.clone();
    ordinary_child.intent_key = "history-episode-ordinary-current".into();
    let ordinary_job = store.create_episode_job(&ordinary_child).await.unwrap();
    let ordinary_input = store.episode_input(ordinary_job.id).await.unwrap();
    assert_eq!(
        ordinary_input
            .event_relations
            .iter()
            .map(|row| content_hash(&row.relation).unwrap())
            .collect::<Vec<_>>(),
        expected
    );
    let mut exact_child = empty_child.clone();
    exact_child.intent_key = "history-episode-frozen-exact".into();
    let exact_job = store
        .create_history_episode_job(&exact_child, &frozen.days[0].relation_hashes)
        .await
        .unwrap();
    let exact_input = store.episode_input(exact_job.id).await.unwrap();
    let exact_hash = exact_input.content_hash().unwrap();
    assert_eq!(
        exact_input
            .event_relations
            .iter()
            .map(|row| content_hash(&row.relation).unwrap())
            .collect::<Vec<_>>(),
        frozen.days[0].relation_hashes
    );
    assert_eq!(exact_input.event_relations.len(), 129);
    assert!(
        !exact_input
            .event_relations
            .iter()
            .any(|row| content_hash(&row.relation).unwrap() == content_hash(&late).unwrap())
    );
    finish(&store, &FrozenEvidenceOnly, exact_job.id).await;
    assert_eq!(
        store
            .create_history_episode_job(&exact_child, &frozen.days[0].relation_hashes)
            .await
            .unwrap()
            .id,
        exact_job.id
    );
    conflict(
        store
            .create_history_episode_job(&exact_child, &expected)
            .await
            .unwrap_err(),
        "intent_key",
    );

    let missing_hash = content_hash(&"synthetic nonexistent history relation").unwrap();
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM event_relation WHERE content_hash=$1)")
            .bind(&missing_hash)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!exists);
    for (name, hash) in [
        ("missing", missing_hash),
        ("future-known", content_hash(&future_known).unwrap()),
        ("future-effective", content_hash(&future_effective).unwrap()),
        (
            "future-publication",
            content_hash(&future_publication).unwrap(),
        ),
    ] {
        let mut invalid_child = empty_child.clone();
        invalid_child.intent_key = format!("history-episode-reject-{name}");
        conflict(
            store
                .create_history_episode_job(&invalid_child, &[hash])
                .await
                .unwrap_err(),
            "episode_relation_selection",
        );
    }
    let mut reversed = frozen.days[0].relation_hashes.clone();
    reversed.reverse();
    let duplicated = vec![expected[0].clone(), expected[0].clone()];
    for (index, selected) in [reversed, duplicated, vec!["not-a-hash".into()]]
        .iter()
        .enumerate()
    {
        let mut invalid_child = empty_child.clone();
        invalid_child.intent_key = format!("history-episode-malformed-selector-{index}");
        match store
            .create_history_episode_job(&invalid_child, selected)
            .await
            .unwrap_err()
        {
            AppError::Domain(error) => {
                assert_eq!(error.code, "invalid_schema");
                assert_eq!(error.field, "episode_relation_selection");
            }
            other => panic!("expected invalid relation selector, got {other:?}"),
        }
    }

    let mut tx = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE event_relation DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE event_relation SET reason='synthetic corrupted body with retained hash' WHERE id=$1")
        .bind(late_id).execute(&mut *tx).await.unwrap();
    sqlx::query("ALTER TABLE event_relation ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    conflict(
        store.freeze_history_input(&request).await.unwrap_err(),
        "history_relation_hash_or_time",
    );
    let mut corrupted_child = empty_child.clone();
    corrupted_child.intent_key = "history-episode-corrupted-relation-body".into();
    conflict(
        store
            .create_history_episode_job(&corrupted_child, &[content_hash(&late).unwrap()])
            .await
            .unwrap_err(),
        "episode_relation_hash_or_time",
    );
    // Already frozen children do not reread a later-corrupted unrelated row.
    assert_eq!(
        store
            .episode_input(exact_job.id)
            .await
            .unwrap()
            .content_hash()
            .unwrap(),
        exact_hash
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE event_relation DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE event_relation SET reason=$2 WHERE id=$1")
        .bind(late_id)
        .bind(&late.reason)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE event_relation ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        store
            .freeze_history_input(&request)
            .await
            .unwrap()
            .business_hash,
        changed.business_hash
    );
    assert_eq!(frozen.content_hash(&request).unwrap(), frozen_hash);

    // These real sealed first-day events are outside the second day's complete
    // event set. A valid visible relation between them is still ineligible for
    // that second-day child; this is distinct from a missing hash or bad clock.
    let unrelated_events: Vec<String> =
        sqlx::query_scalar("SELECT id FROM news_event WHERE NOT(id=ANY($1)) ORDER BY id LIMIT 2")
            .bind(&empty.days[1].current_event_ids)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(unrelated_events.len(), 2);
    assert!(
        unrelated_events
            .iter()
            .all(|event| !empty.days[1].current_event_ids.contains(event))
    );
    let mut unrelated = visible;
    unrelated.from_event = unrelated_events[0].clone();
    unrelated.to_event = unrelated_events[1].clone();
    unrelated.reason = "synthetic visible relation outside the selected daily events".into();
    store.append_relation(&unrelated).await.unwrap();
    let mut unrelated_child = store
        .episode_request(state.sources[1].episode_run_id)
        .await
        .unwrap();
    unrelated_child.intent_key = "history-episode-unrelated-events".into();
    conflict(
        store
            .create_history_episode_job(&unrelated_child, &[content_hash(&unrelated).unwrap()])
            .await
            .unwrap_err(),
        "episode_relation_selection",
    );
}
