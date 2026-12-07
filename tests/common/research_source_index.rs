//! Compact indexes over complete synthetic source snapshots stored in real PostgreSQL.
use super::{
    research_sources::{drive_to, request, setup, view},
    *,
};
use dx::application::{
    research_inputs::ResearchSourceRepository, research_source_index::ResearchIndexedDay,
};
use dx::domain::policy::content_hash;
use std::collections::BTreeMap;

#[sqlx::test(migrations = "./migrations")]
async fn research_source_index_complete_shared_sources_repeat_on_one_readonly_connection(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let first = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let read_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(read_pool.clone());
    let prefix = reader.research_source_index(&first).await.unwrap();
    drive_to(&store, parent, 2).await;
    assert_eq!(
        prefix.content_hash,
        reader
            .research_source_index(&first)
            .await
            .unwrap()
            .content_hash
    );
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let result = reader.research_source_index(&req).await.unwrap();
    result.validate(&req, dx::BUILD_FINGERPRINT).unwrap();
    assert_eq!(result.candidates.len(), 2);
    assert_eq!(
        result.candidates[0].original_content_hash,
        prefix.candidates[0].original_content_hash
    );
    assert_eq!(
        result.capabilities.content_hash,
        store
            .research_capabilities(&req)
            .await
            .unwrap()
            .content_hash
    );
    assert_eq!(
        result.outcomes.content_hash,
        store
            .research_outcome_inventory(&req)
            .await
            .unwrap()
            .content_hash
    );
    let mut expected_nodes = BTreeMap::new();
    let mut expected_sources = BTreeMap::new();
    let mut separate_nodes = 0;
    let mut raw = 0;
    for ordinal in 0..2 {
        let original = store.research_day_sources(&req, ordinal).await.unwrap();
        assert_eq!(
            result.candidates[ordinal].original_content_hash,
            original.candidates.content_hash
        );
        raw += original.candidates.raw_observations.len();
        separate_nodes += original.lineage.snapshots.len();
        for node in original.lineage.snapshots {
            expected_nodes.insert(node.snapshot_id.clone(), content_hash(&node).unwrap());
        }
        for source in original.lineage.sources {
            expected_sources.insert(source.reference.clone(), content_hash(&source).unwrap());
        }
    }
    assert!(
        expected_nodes.len() < separate_nodes,
        "shared ancestors must actually be deduplicated"
    );
    assert_eq!(
        result
            .lineage
            .snapshots
            .iter()
            .map(|s| (s.snapshot_id.clone(), content_hash(s).unwrap()))
            .collect::<BTreeMap<_, _>>(),
        expected_nodes
    );
    assert_eq!(
        result
            .lineage
            .sources
            .iter()
            .map(|s| (s.reference.clone(), content_hash(s).unwrap()))
            .collect::<BTreeMap<_, _>>(),
        expected_sources
    );
    assert_eq!(result.counts.raw_observations, raw);
    assert_eq!(
        result.counts.registered_samples,
        result.outcomes.labels.len()
    );
    assert_eq!(
        result.calendar.from,
        history.sources[0]
            .as_of
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive()
    );
    assert!(!result.outcome_calendars.sources.is_empty());
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&reader.research_source_index(&req).await.unwrap()).unwrap()
    );
    super::validation_registered_sources::assert_complete(
        &pool, &reader, &read_pool, &req, &result,
    )
    .await;
    super::validation_history_gaps::m3_only(pool.clone(), req.clone()).await;
    read_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_source_index_rejects_missing_mixed_and_rehashed_cross_source_bindings(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let original = store.research_source_index(&req).await.unwrap();
    // Calendar union uses explicit source dates, crops irrelevant training lookback,
    // and never fills a natural-date gap. These calendars are deliberately synthetic.
    {
        use chrono::Duration;
        use dx::application::research_calendar::{ResearchOutcomeCalendars, research_calendar};
        let mut empty = original.outcomes.clone();
        empty.labels.clear();
        let additional = ResearchOutcomeCalendars::default();
        let anchor = original.day_sources[0].session_date;
        let calendar = |from: i64, to: i64| {
            let mut c = original.day_sources[0].calendar.clone();
            c.from = anchor + Duration::days(from);
            c.to = anchor + Duration::days(to);
            c.days = (from..to)
                .map(|n| (anchor + Duration::days(n), true))
                .collect();
            c.source_content_hash = content_hash(&c.days).unwrap();
            c.validate().unwrap();
            c
        };
        let mut days = original.day_sources.clone();
        days[0].calendar = calendar(-90, 310);
        days[1].calendar = calendar(300, 400);
        days[1].session_date = anchor + Duration::days(365);
        let cropped = research_calendar(&days, &empty, &additional, &req).unwrap();
        assert_eq!(cropped.from, anchor);
        assert_eq!(cropped.days.len(), 366);
        days[1].calendar = calendar(311, 400);
        assert!(research_calendar(&days, &empty, &additional, &req).is_err());
        days[1].calendar = calendar(300, 400);
        days[1]
            .calendar
            .days
            .insert(anchor + Duration::days(305), false);
        days[1].calendar.source_content_hash = content_hash(&days[1].calendar.days).unwrap();
        assert!(research_calendar(&days, &empty, &additional, &req).is_err());
        days[1].calendar = calendar(300, 500);
        days[1].session_date = anchor + Duration::days(401);
        assert!(research_calendar(&days, &empty, &additional, &req).is_err());
        let mut embargo = req.clone();
        embargo.isolation.embargo_sessions = 1;
        let mut too_far = original.day_sources.clone();
        for source in &mut too_far {
            source.calendar = calendar(0, 2);
        }
        assert!(research_calendar(&too_far, &empty, &additional, &embargo).is_err());
    }
    let rejected = |mut changed: dx::application::research_source_index::ResearchSourceIndex| {
        changed.content_hash = changed.fingerprint(&req).unwrap();
        assert!(changed.validate(&req, dx::BUILD_FINGERPRINT).is_err());
    };
    let mut changed = original.clone();
    changed.capabilities.history.sources[0].selected_days -= 1;
    changed.capabilities.history.content_hash = content_hash(&(
        "research-history-index-v1",
        &changed.capabilities.history.request_hash,
        &changed.capabilities.history.sources,
        &changed.capabilities.history.days,
    ))
    .unwrap();
    changed.outcomes.history_index_hash = changed.capabilities.history.content_hash.clone();
    changed.outcomes.content_hash = changed.outcomes.fingerprint(&req).unwrap();
    changed.capabilities.content_hash = changed.capabilities.fingerprint(&req.rules).unwrap();
    rejected(changed);
    let mut changed = original.clone();
    changed.candidates.swap(0, 1);
    rejected(changed);
    let mut changed = original.clone();
    changed.day_sources[0] = changed.day_sources[1].clone();
    rejected(changed);
    let mut changed = original.clone();
    changed.counts.registered_samples -= 1;
    rejected(changed);
    let mut changed = original.clone();
    changed.lineage.sources.pop();
    changed.lineage.content_hash = changed.lineage.fingerprint(&req.rules).unwrap();
    rejected(changed);
    let mut changed = original.clone();
    changed.outcomes.labels.pop();
    changed.outcomes.content_hash = changed.outcomes.fingerprint(&req).unwrap();
    rejected(changed);
    let mut changed = original.clone();
    changed.outcome_calendars.sources.clear();
    rejected(changed);
    let mut changed = original.clone();
    changed.calendar.days.pop_first();
    changed.calendar.source_content_hash = content_hash(&changed.calendar.days).unwrap();
    rejected(changed);
    // Actual storage corruption is rejected even though all caller-visible old hashes remain.
    let id = original.outcomes.sources[0].reference.run_id;
    sqlx::query("ALTER TABLE theme_outcome_run DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE theme_outcome_run SET sealed=false,result=NULL,content_hash=NULL WHERE id=$1",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    assert!(store.research_source_index(&req).await.is_err());
    super::validation_registered_sources::assert_corrupt(&store, &req).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_source_index_compact_candidates_retain_the_exact_full_original_root(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    for ordinal in 0..2 {
        let source = store.research_day_sources(&req, ordinal).await.unwrap();
        let original = source.candidates.content_hash.clone();
        let mut snapshots = source
            .lineage
            .snapshots
            .iter()
            .map(|s| (s.snapshot_id.as_str(), s))
            .collect::<BTreeMap<_, _>>();
        let indexed = ResearchIndexedDay::from_day(ordinal, source.candidates, &req.rules).unwrap();
        indexed.verify_original(&snapshots, &req.rules).unwrap();
        assert_eq!(indexed.original_content_hash, original);
        assert_eq!(indexed.samples.len(), indexed.counts.registered_samples);
        let mut changed = indexed.clone();
        changed.samples[0].population_member = !changed.samples[0].population_member;
        assert_eq!(
            changed
                .verify_original(&snapshots, &req.rules)
                .unwrap_err()
                .field,
            "research_indexed_candidate_root"
        );
        let mut changed = indexed.clone();
        changed.counts.registered_samples += 1;
        assert_eq!(
            changed
                .verify_original(&snapshots, &req.rules)
                .unwrap_err()
                .field,
            "research_indexed_candidate_root"
        );
        snapshots.remove(indexed.samples[0].snapshot_id.as_str());
        assert_eq!(
            indexed
                .verify_original(&snapshots, &req.rules)
                .unwrap_err()
                .field,
            "research_indexed_candidate_snapshot"
        );
    }
}
