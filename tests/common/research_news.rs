//! Synthetic source data, complete M1-M3 products, and disposable real PostgreSQL.
use super::{
    research_sources::{domain, drive_to, request, setup, view},
    *,
};
use dx::{
    application::{history_runs::HistoryRepository, research_inputs::ResearchSourceRepository},
    domain::{
        history_request::HistoryRunRequest, news_result::CandidateContent,
        research_capabilities::ResearchCapabilityEvidence as Evidence,
    },
};

#[sqlx::test(migrations = "./migrations")]
async fn research_news_evidence_rejects_coherently_changed_article_key_against_frozen_input_page(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let original = store.research_news_evidence(&req, 0).await.unwrap();
    let anchor = original.candidates[0].anchor_id;
    for statement in [
        "ALTER TABLE article_evidence DISABLE TRIGGER USER",
        "ALTER TABLE direct_input_member DISABLE TRIGGER USER",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    let (unit, ordinal, body): (Uuid, i32, serde_json::Value) = sqlx::query_as("SELECT m.unit_id,m.ordinal,m.source_key FROM article_evidence a JOIN direct_input_member m ON m.unit_id=a.input_unit_id AND m.ordinal=a.member_ordinal WHERE a.id=$1")
        .bind(anchor).fetch_one(&pool).await.unwrap();
    let mut key: InputKey = serde_json::from_value(body).unwrap();
    let InputKey::News(news) = &mut key else {
        panic!("news fixture")
    };
    news.public_id = "coherently-forged-public-id".into();
    sqlx::query(
        "UPDATE direct_input_member SET source_key=$3,key_hash=$4 WHERE unit_id=$1 AND ordinal=$2",
    )
    .bind(unit)
    .bind(ordinal)
    .bind(serde_json::to_value(&key).unwrap())
    .bind(content_hash(&key).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE article_evidence SET public_id='coherently-forged-public-id' WHERE id=$1")
        .bind(anchor)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_news_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_news_input_page",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_news_evidence_keeps_complete_candidates_receipts_and_fixed_prefix_in_one_readonly_snapshot(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let single_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let single = PgStore::new(single_pool.clone());
    let evidence = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        single.research_news_evidence(&req, 0),
    )
    .await
    .unwrap()
    .unwrap();
    let actual:Vec<(i32,String,String)>=sqlx::query_as("SELECT ordinal,event_id,content_hash FROM news_run_candidate WHERE run_id=$1 ORDER BY ordinal").bind(evidence.news_run_id).fetch_all(&pool).await.unwrap();
    assert_eq!(
        actual,
        evidence
            .candidates
            .iter()
            .map(|c| (c.ordinal as i32, c.event_id.clone(), c.content_hash.clone()))
            .collect::<Vec<_>>()
    );
    let (articles,unclassified,title_only):(i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM news_run_article WHERE run_id=$1),count(*) FILTER(WHERE content->>'status'='unclassified_article'),count(*) FILTER(WHERE (content->>'title_only')::boolean) FROM news_run_candidate WHERE run_id=$1")
        .bind(evidence.news_run_id).fetch_one(&pool).await.unwrap();
    assert_eq!(evidence.accepted_articles, articles as usize);
    assert!(unclassified > 0 && title_only > 0 && evidence.rejected_articles > 0);
    assert_eq!(
        evidence.scanned_articles,
        evidence.accepted_articles + evidence.rejected_articles
    );
    let latest:chrono::DateTime<chrono::Utc>=sqlx::query_scalar("SELECT max((u.metadata->>'first_read_at')::timestamptz) FROM direct_input_unit u JOIN candidate_report r ON r.input_manifest_id=u.manifest_id WHERE r.id=$1 AND u.state='sealed' AND u.metadata#>>'{scope,kind}'='news'").bind(evidence.report_id).fetch_one(&pool).await.unwrap();
    assert_eq!(evidence.latest_received_at, latest);
    assert!(latest > history.sources[0].as_of);
    assert!(evidence.latest_published_at.unwrap() <= history.sources[0].as_of);
    let Evidence::Available {
        received_at,
        limitations,
        ..
    } = &evidence.capability
    else {
        panic!("valid retained news must remain available with limits")
    };
    assert_eq!(*received_at, latest);
    assert!(
        limitations
            .iter()
            .any(|s| s.starts_with("rejected_source_news_rows:"))
    );
    for candidate in &evidence.candidates {
        let stored: String = sqlx::query_scalar(
            "SELECT content_hash FROM theme_observation WHERE run_id=$1 AND id=$2",
        )
        .bind(history.sources[0].evidence_run_id)
        .bind(&candidate.observation_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(candidate.observation_hash, stored);
    }
    drive_to(&store, parent, 2).await;
    sqlx::query("DROP TABLE stock_daily")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        evidence,
        single.research_news_evidence(&req, 0).await.unwrap()
    );
    single_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_news_evidence_rejects_candidate_body_local_rehash_and_wrong_membership(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let original = store.research_news_evidence(&req, 0).await.unwrap();
    sqlx::query("ALTER TABLE news_run_candidate DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let c = &original.candidates[0];
    let body: serde_json::Value =
        sqlx::query_scalar("SELECT content FROM news_run_candidate WHERE run_id=$1 AND ordinal=$2")
            .bind(original.news_run_id)
            .bind(c.ordinal as i32)
            .fetch_one(&pool)
            .await
            .unwrap();
    let mut changed: CandidateContent = serde_json::from_value(body.clone()).unwrap();
    changed.business_signature.push_str("changed");
    sqlx::query("UPDATE news_run_candidate SET content=$3 WHERE run_id=$1 AND ordinal=$2")
        .bind(original.news_run_id)
        .bind(c.ordinal as i32)
        .bind(serde_json::to_value(&changed).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_news_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_news_candidate_hash",
    );
    sqlx::query("UPDATE news_run_candidate SET content_hash=$3 WHERE run_id=$1 AND ordinal=$2")
        .bind(original.news_run_id)
        .bind(c.ordinal as i32)
        .bind(content_hash(&changed).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_news_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_news_output_manifest",
    );
    sqlx::query(
        "UPDATE news_run_candidate SET content=$3,content_hash=$4 WHERE run_id=$1 AND ordinal=$2",
    )
    .bind(original.news_run_id)
    .bind(c.ordinal as i32)
    .bind(&body)
    .bind(&c.content_hash)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        original,
        store.research_news_evidence(&req, 0).await.unwrap()
    );
    sqlx::query("UPDATE news_run_candidate SET content=jsonb_set(content,'{business_signature}',to_jsonb(repeat('x',1048576))) WHERE run_id=$1 AND ordinal=$2")
        .bind(original.news_run_id).bind(c.ordinal as i32).execute(&pool).await.unwrap();
    domain(
        store.research_news_evidence(&req, 0).await.unwrap_err(),
        "capacity_exceeded",
        "state_bytes",
    );
    sqlx::query("UPDATE news_run_candidate SET content=$3 WHERE run_id=$1 AND ordinal=$2")
        .bind(original.news_run_id)
        .bind(c.ordinal as i32)
        .bind(&body)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE news_run_candidate SET expected_members=expected_members+1 WHERE run_id=$1 AND ordinal=$2").bind(original.news_run_id).bind(c.ordinal as i32).execute(&pool).await.unwrap();
    domain(
        store.research_news_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_news_members",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_news_evidence_binds_actual_article_time_key_anchor_and_m2_projection(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let original = store.research_news_evidence(&req, 0).await.unwrap();
    let c = &original.candidates[0];
    sqlx::query("ALTER TABLE article_evidence DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let (at, title): (chrono::DateTime<chrono::Utc>, String) =
        sqlx::query_as("SELECT first_read_at,title_excerpt FROM article_evidence WHERE id=$1")
            .bind(c.anchor_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query(
        "UPDATE article_evidence SET first_read_at=first_read_at+interval '1 second' WHERE id=$1",
    )
    .bind(c.anchor_id)
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store.research_news_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_article_reference",
    );
    sqlx::query("UPDATE article_evidence SET first_read_at=$2,title_excerpt='changed frozen excerpt' WHERE id=$1").bind(c.anchor_id).bind(at).execute(&pool).await.unwrap();
    domain(
        store.research_news_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_news_projection",
    );
    sqlx::query("UPDATE article_evidence SET title_excerpt=$2 WHERE id=$1")
        .bind(c.anchor_id)
        .bind(title)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        original,
        store.research_news_evidence(&req, 0).await.unwrap()
    );
    sqlx::query("ALTER TABLE direct_input_member DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE direct_input_member m SET key_hash=repeat('f',64) FROM article_evidence a WHERE a.id=$1 AND a.input_unit_id=m.unit_id AND a.member_ordinal=m.ordinal").bind(c.anchor_id).execute(&pool).await.unwrap();
    domain(
        store.research_news_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_article_reference",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_news_evidence_distinguishes_empty_successful_scan_from_all_rejected(
    pool: PgPool,
) {
    let (store, sources, base) = m1::fixture(&pool).await;
    let plan = store.manifest(base.input_manifest_id).await.unwrap().plan;
    for rejected_only in [true, false] {
        if rejected_only {
            sqlx::query("DELETE FROM news_article WHERE public_id<>'bad'")
                .execute(&pool)
                .await
                .unwrap();
        } else {
            sqlx::query("DELETE FROM news_article")
                .execute(&pool)
                .await
                .unwrap();
        }
        let key = if rejected_only {
            "synthetic-rejected-only"
        } else {
            "synthetic-empty-news"
        };
        let manifest = store.create_manifest(key, &plan).await.unwrap();
        for (ordinal, scope) in plan.units.iter().enumerate() {
            let read = sources.capture(scope).await.unwrap();
            persist_unit(&store, manifest.id, ordinal, &read)
                .await
                .unwrap();
        }
        store.seal_manifest(manifest.id).await.unwrap();
        let mut report = base.clone();
        report.input_manifest_id = manifest.id;
        report.intent_key = format!("{key}-report");
        let episode = source(&store, &sources, &report, &format!("{key}-source")).await;
        let history:HistoryRunRequest=serde_json::from_value(serde_json::json!({"intent_key":format!("{key}-history"),"sources":[{"evidence_run_id":episode.evidence_run_id,"as_of":episode.context.as_of}],"calendar":base.calendar,"previous_episode_run_id":null})).unwrap();
        let parent = store.create_history_job(&history).await.unwrap().id;
        drive_to(&store, parent, 1).await;
        let req = request(&[view(&store, parent, 0, report.as_of).await]);
        let evidence = store.research_news_evidence(&req, 0).await.unwrap();
        assert_eq!(evidence.accepted_articles, 0);
        assert!(evidence.candidates.is_empty());
        assert_eq!(evidence.latest_published_at, None);
        assert_eq!(evidence.rejected_articles, usize::from(rejected_only));
        assert_eq!(evidence.scanned_articles, usize::from(rejected_only));
        assert!(evidence.latest_received_at > report.as_of);
        if rejected_only {
            assert!(
                matches!(evidence.capability,Evidence::Missing{ref reason} if reason.contains("rejected_source_rows"))
            );
        } else {
            assert!(matches!(evidence.capability, Evidence::Available { .. }));
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn research_news_evidence_covers_article_member_and_input_page_boundaries(pool: PgPool) {
    let (store, sources, mut report) = m1::fixture(&pool).await;
    sqlx::query("INSERT INTO news_article SELECT 'duplicate-'||lpad(n::text,4,'0'),source,'duplicate-'||n::text,published_at,title,content,source_url FROM news_article CROSS JOIN generate_series(1,1050) n WHERE public_id='anomaly'").execute(&pool).await.unwrap();
    let plan = store.manifest(report.input_manifest_id).await.unwrap().plan;
    let manifest = store
        .create_manifest("synthetic-news-pages", &plan)
        .await
        .unwrap();
    for (ordinal, scope) in plan.units.iter().enumerate() {
        let read = sources.capture(scope).await.unwrap();
        persist_unit(&store, manifest.id, ordinal, &read)
            .await
            .unwrap();
    }
    store.seal_manifest(manifest.id).await.unwrap();
    report.input_manifest_id = manifest.id;
    report.intent_key = "synthetic-news-pages-report".into();
    let episode = source(&store, &sources, &report, "synthetic-news-pages-source").await;
    let history:HistoryRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-news-pages-history","sources":[{"evidence_run_id":episode.evidence_run_id,"as_of":episode.context.as_of}],"calendar":report.calendar,"previous_episode_run_id":null})).unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, report.as_of).await]);
    let evidence = store.research_news_evidence(&req, 0).await.unwrap();
    assert_eq!(evidence.accepted_articles, 1055);
    assert_eq!(evidence.rejected_articles, 1);
    assert_eq!(evidence.candidates.len(), 5);
    let large = evidence
        .candidates
        .iter()
        .find(|c| c.member_count > 1024)
        .expect("cross both 128-row and 1024-input boundaries");
    assert_eq!(large.member_count, 1051);
    let actual:Vec<(Uuid,i32,String)>=sqlx::query_as("SELECT a.input_unit_id,a.member_ordinal,a.source_content_hash FROM news_candidate_evidence c JOIN article_evidence a ON a.id=c.evidence_id WHERE c.run_id=$1 AND c.ordinal=$2 ORDER BY a.input_unit_id,a.member_ordinal,a.source_content_hash")
        .bind(evidence.news_run_id).bind(large.ordinal as i32).fetch_all(&pool).await.unwrap();
    assert_eq!(large.members_hash, content_hash(&actual).unwrap());
    assert_eq!(
        evidence,
        store.research_news_evidence(&req, 0).await.unwrap()
    );
    sqlx::query("ALTER TABLE direct_input_rejection DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE direct_input_rejection r SET reason='forged rejection evidence' FROM direct_input_unit u WHERE r.unit_id=u.id AND u.manifest_id=$1 AND u.metadata#>>'{scope,kind}'='news'").bind(manifest.id).execute(&pool).await.unwrap();
    domain(
        store.research_news_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_news_input_page",
    );
}
