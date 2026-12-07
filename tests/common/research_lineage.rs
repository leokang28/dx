//! Full ancestry from real sealed synthetic M1-M3 products; corruption stays in sqlx-owned DBs.
use super::research_sources::{domain, drive_to, request, setup, view};
use super::*;
use dx::{
    application::{
        history_queries::HistoryQueryRepository, history_runs::HistoryRepository,
        research_inputs::ResearchSourceRepository,
    },
    domain::{
        history_request::HistoryRunRequest, policy::content_hash,
        research_request::ResearchRunRequest,
    },
};
use std::collections::BTreeSet;
use std::time::Duration as Timeout;

async fn complete(pool: &PgPool) -> (PgStore, HistoryRunRequest, ResearchRunRequest) {
    let (store, history, parent) = setup(pool).await;
    drive_to(&store, parent, history.sources.len()).await;
    let selected = view(
        &store,
        parent,
        history.sources.len() - 1,
        history.sources.last().unwrap().as_of,
    )
    .await;
    (store, history, request(&[selected]))
}

#[sqlx::test(migrations = "./migrations")]
async fn research_lineage_reads_complete_parents_on_one_connection_with_stable_canonical_identity(
    pool: PgPool,
) {
    let (store, _, request) = complete(&pool).await;
    let options = (*pool.connect_options())
        .clone()
        .options([("default_transaction_read_only", "on")]);
    let pool_one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Timeout::from_secs(3))
        .connect_with(options)
        .await
        .unwrap();
    let reader = PgStore::new(pool_one.clone());
    let result = tokio::time::timeout(
        Timeout::from_secs(15),
        reader.research_day_sources(&request, 1),
    )
    .await
    .expect("must share one read-only snapshot")
    .unwrap();
    result
        .lineage
        .validate(&result.candidates, &request.rules)
        .unwrap();
    let candidate_day = store.research_candidate_day(&request, 1).await.unwrap();
    assert_eq!(
        content_hash(&candidate_day).unwrap(),
        content_hash(&result.candidates).unwrap()
    );
    assert!(
        result.lineage.snapshots.len() > result.candidates.samples.len(),
        "fixture must have real ancestors"
    );
    assert!(result.lineage.sources.iter().any(|s| !s.parents.is_empty()));
    let actual:Vec<(Uuid,String)>=sqlx::query_as(r#"WITH RECURSIVE closure(run_id,snapshot_id) AS (
        SELECT run_id,snapshot_id FROM episode_snapshot WHERE run_id=$1
        UNION SELECT r.parent_run_id,r.parent_snapshot_id FROM episode_relation r JOIN closure c ON r.run_id=c.run_id AND r.child_snapshot_id=c.snapshot_id
    ) SELECT run_id,snapshot_id FROM closure ORDER BY run_id,snapshot_id"#)
        .bind(result.candidates.source.episode_run_id).fetch_all(&pool).await.unwrap();
    assert_eq!(
        result
            .lineage
            .sources
            .iter()
            .map(|s| (s.reference.run_id, s.reference.snapshot_id.clone()))
            .collect::<Vec<_>>(),
        actual
    );
    let repeated = reader.research_day_sources(&request, 1).await.unwrap();
    assert_eq!(
        content_hash(&result).unwrap(),
        content_hash(&repeated).unwrap()
    );
    let mut later = request.clone();
    later.histories[0].as_of += chrono::Duration::days(1);
    let updated = store
        .history_view(&dx::application::history_queries::HistoryViewRequest {
            parent_id: later.histories[0].parent_id,
            through_day: Some(1),
            as_of: later.histories[0].as_of,
        })
        .await
        .unwrap();
    later.histories[0].prefix_hash = updated.context.prefix_hash;
    assert_eq!(
        result.lineage.content_hash,
        reader
            .research_day_sources(&later, 1)
            .await
            .unwrap()
            .lineage
            .content_hash
    );
    pool_one.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_lineage_rejects_missing_edges_bad_evidence_and_missing_or_misbound_parent_body(
    pool: PgPool,
) {
    let (store, _, request) = complete(&pool).await;
    let before = store.research_day_sources(&request, 1).await.unwrap();
    let edge = before
        .lineage
        .sources
        .iter()
        .find(|s| !s.parents.is_empty())
        .unwrap();
    let parent = &edge.parents[0];
    let saved:serde_json::Value=sqlx::query_scalar("SELECT to_jsonb(r) FROM episode_relation r WHERE run_id=$1 AND child_snapshot_id=$2 AND parent_run_id=$3 AND parent_snapshot_id=$4")
        .bind(edge.reference.run_id).bind(&edge.reference.snapshot_id).bind(parent.run_id).bind(&parent.snapshot_id).fetch_one(&pool).await.unwrap();
    sqlx::query("ALTER TABLE episode_relation DISABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM episode_relation WHERE run_id=$1 AND child_snapshot_id=$2 AND parent_run_id=$3 AND parent_snapshot_id=$4")
        .bind(edge.reference.run_id).bind(&edge.reference.snapshot_id).bind(parent.run_id).bind(&parent.snapshot_id).execute(&pool).await.unwrap();
    domain(
        store.research_day_sources(&request, 1).await.unwrap_err(),
        "context_conflict",
        "research_lineage_missing_parent",
    );
    sqlx::query("INSERT INTO episode_relation SELECT * FROM jsonb_populate_record(NULL::episode_relation,$1)").bind(saved).execute(&pool).await.unwrap();
    sqlx::query("UPDATE episode_relation SET evidence=jsonb_set(evidence,'{same_origin}',to_jsonb(NOT(evidence->>'same_origin')::boolean)) WHERE run_id=$1 AND child_snapshot_id=$2")
        .bind(edge.reference.run_id).bind(&edge.reference.snapshot_id).execute(&pool).await.unwrap();
    domain(
        store.research_day_sources(&request, 1).await.unwrap_err(),
        "context_conflict",
        "research_lineage_parent",
    );
    let original = before
        .lineage
        .snapshots
        .iter()
        .find(|s| s.snapshot_id == edge.reference.snapshot_id)
        .unwrap();
    for p in &original.parents {
        sqlx::query("UPDATE episode_relation SET evidence=$3 WHERE run_id=$1 AND child_snapshot_id=$2 AND parent_snapshot_id=$4")
            .bind(edge.reference.run_id).bind(&edge.reference.snapshot_id).bind(serde_json::to_value(&p.evidence).unwrap()).bind(&p.snapshot_id).execute(&pool).await.unwrap();
    }
    sqlx::query("ALTER TABLE episode_relation ENABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE episode_snapshot DISABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    let parent_row: serde_json::Value = sqlx::query_scalar(
        "DELETE FROM episode_snapshot s WHERE run_id=$1 AND snapshot_id=$2 RETURNING to_jsonb(s)",
    )
    .bind(parent.run_id)
    .bind(&parent.snapshot_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    domain(
        store.research_day_sources(&request, 1).await.unwrap_err(),
        "context_conflict",
        "research_lineage_missing_snapshot",
    );
    sqlx::query("INSERT INTO episode_snapshot SELECT * FROM jsonb_populate_record(NULL::episode_snapshot,$1)").bind(parent_row).execute(&pool).await.unwrap();
    sqlx::query("UPDATE episode_snapshot SET content=jsonb_set(content,'{synthetic_padding}',to_jsonb(repeat('x',2097152))) WHERE run_id=$1 AND snapshot_id=$2")
        .bind(parent.run_id).bind(&parent.snapshot_id).execute(&pool).await.unwrap();
    domain(
        store.research_day_sources(&request, 1).await.unwrap_err(),
        "capacity_exceeded",
        "research_source_bytes",
    );
    sqlx::query("UPDATE episode_snapshot SET content=content-'synthetic_padding' WHERE run_id=$1 AND snapshot_id=$2")
        .bind(parent.run_id).bind(&parent.snapshot_id).execute(&pool).await.unwrap();
    sqlx::query("UPDATE episode_snapshot SET content=jsonb_set(content,'{context,policy_hash}',to_jsonb(repeat('f',64))) WHERE run_id=$1 AND snapshot_id=$2")
        .bind(parent.run_id).bind(&parent.snapshot_id).execute(&pool).await.unwrap();
    domain(
        store.research_day_sources(&request, 1).await.unwrap_err(),
        "context_conflict",
        "research_lineage_source_context",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_lineage_rejects_extra_physical_sources_and_preserves_a_valid_explicit_alias(
    pool: PgPool,
) {
    let (store, _, request) = complete(&pool).await;
    let before = store.research_day_sources(&request, 1).await.unwrap();
    let edge = before
        .lineage
        .sources
        .iter()
        .find(|s| !s.parents.is_empty())
        .unwrap();
    let parent = &edge.parents[0];
    let mut duplicate: EpisodeRunRequest = serde_json::from_value(
        sqlx::query_scalar::<_, serde_json::Value>(
            "SELECT payload FROM episode_intent WHERE job_id=$1",
        )
        .bind(parent.run_id)
        .fetch_one(&pool)
        .await
        .unwrap(),
    )
    .unwrap();
    duplicate.intent_key = "synthetic-physical-parent-alias".into();
    let alias = store.create_episode_job(&duplicate).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, alias.id).await;
    let aliased = store.episode_step(alias.id).await.unwrap();
    assert!(
        aliased
            .snapshots
            .iter()
            .any(|s| s.snapshot_id == parent.snapshot_id)
    );
    sqlx::query("ALTER TABLE episode_relation DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE episode_relation SET parent_run_id=$5 WHERE run_id=$1 AND child_snapshot_id=$2 AND parent_run_id=$3 AND parent_snapshot_id=$4")
        .bind(edge.reference.run_id).bind(&edge.reference.snapshot_id).bind(parent.run_id).bind(&parent.snapshot_id).bind(alias.id).execute(&pool).await.unwrap();
    sqlx::query("ALTER TABLE episode_relation ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let after = store.research_day_sources(&request, 1).await.unwrap();
    let ids = |x: &dx::application::research_lineage::ResearchLineageInventory| {
        x.snapshots
            .iter()
            .map(|s| s.snapshot_id.clone())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(ids(&before.lineage), ids(&after.lineage));
    assert_ne!(before.lineage.content_hash, after.lineage.content_hash);
    assert!(
        after
            .lineage
            .sources
            .iter()
            .any(|s| s.reference.run_id == alias.id)
    );
    assert_eq!(
        content_hash(&before.candidates).unwrap(),
        content_hash(&after.candidates).unwrap()
    );
    let mut changed = after.lineage.clone();
    let mut orphan = changed.sources[0].clone();
    orphan.reference.run_id = Uuid::new_v4();
    changed.sources.push(orphan);
    changed
        .sources
        .sort_by(|a, b| a.reference.cmp(&b.reference));
    changed.content_hash = changed.fingerprint(&request.rules).unwrap();
    domain(
        changed
            .validate(&after.candidates, &request.rules)
            .unwrap_err(),
        "context_conflict",
        "research_lineage_extra_source",
    );
}

#[path = "mod.rs"]
mod m0_fixture;

pub(super) async fn business_fixture(pool: &PgPool) -> (PgStore, ResearchRunRequest, Uuid) {
    business_fixture_with_record(pool, |_| {}).await
}

pub(super) async fn business_fixture_with_record(
    pool: &PgPool,
    prepare: impl FnOnce(&mut dx::domain::record::NormalizedRecord),
) -> (PgStore, ResearchRunRequest, Uuid) {
    use dx::{
        application::{
            datasets::{DatasetRepository, SealRequest},
            ingestion::ingest_one,
        },
        domain::{record::*, time::Mode},
    };
    let (store, sources, base) = m1::fixture(pool).await;
    let report_job = store.create_report_job(&base).await.unwrap();
    finish(&store, &sources, report_job.id).await;
    let report = store.sealed_report(report_job.id).await.unwrap();
    // Entire fixture is synthetic and confined to this sqlx database. Source
    // wire values simulate the direct adapter contract; they are not real evidence.
    // The independent mixed-provenance test below keeps the Synthetic guard intact.
    use dx::domain::{
        policy::{AvailabilityPolicy, Frozen, SelectionPolicy},
        time::{TimeEvidence, VersionTimes},
    };
    use std::collections::BTreeMap;
    let source_name = "synthetic_source.business";
    let mut record = NormalizedRecord {
        validity_from_capture: false,
        schema_version: "normalized-0.1".into(),
        source: source_name.into(),
        logical_fact_id: "synthetic_source.research-business".into(),
        source_revision_key: "1".into(),
        source_order: Some(1),
        source_order_evidence: Some("synthetic source-shaped fixture".into()),
        parser_version: "test-v1".into(),
        operation: Operation::Upsert,
        retraction_reason: None,
        times: VersionTimes {
            version_published_at: TimeEvidence::Trusted {
                at: report.as_of - chrono::Duration::days(1),
                evidence: "synthetic public timestamp".into(),
            },
            version_first_seen_at: TimeEvidence::Missing {
                reason: "synthetic source shape".into(),
            },
            ingested_at: report.as_of,
        },
        raw_payload: RawPayload {
            media_type: "text/plain".into(),
            text: "synthetic source-shaped business fixture; never real evidence".into(),
        },
        provenance_kind: Provenance::Source,
        fact: Payload::SecurityRelation(Relation {
            security_id: "000001.SZ".into(),
            target: "synthetic research business".into(),
            relation_type: RelationKind::Business,
            validity: Validity {
                valid_from: report.as_of - chrono::Duration::days(1),
                valid_to: None,
            },
            evidence_revision_id: None,
            source_evidence: "synthetic source-shaped filing".into(),
        }),
    };
    prepare(&mut record);
    let before_capture: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(pool)
            .await
            .unwrap();
    let stored = ingest_one(&store, record).await.unwrap();
    let received:chrono::DateTime<chrono::Utc>=sqlx::query_scalar("SELECT s.ingested_at FROM source_fact_version s JOIN fact_revision r ON r.source_version_id=s.id WHERE r.id=$1").bind(stored.revision_id).fetch_one(pool).await.unwrap();
    let after_capture: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(
        received >= before_capture && received <= after_capture,
        "source receipts retain actual database capture time"
    );
    let mut policies = m0_fixture::policies();
    policies.availability = Frozen::new(
        "a1".into(),
        AvailabilityPolicy {
            source_delays_seconds: BTreeMap::from([(source_name.into(), 0)]),
        },
    )
    .unwrap();
    policies.selection = Frozen::new(
        "s1".into(),
        SelectionPolicy {
            source_priority: BTreeMap::from([(source_name.into(), 1)]),
            parser_versions: BTreeMap::from([(source_name.into(), "test-v1".into())]),
        },
    )
    .unwrap();
    let dataset = store
        .seal(SealRequest {
            policies,
            provenance: Provenance::Source,
            expected_members: None,
        })
        .await
        .unwrap();
    let mut business = m0_fixture::context(dataset.id, &report.as_of.to_rfc3339());
    business.mode = Mode::Exploratory;
    let evidence:ThemeRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-research-business-evidence","report_id":report.id,
        "context":{"as_of":report.as_of,"mode":report.mode,"input_manifest_id":report.input_manifest_id},"business_context":business})).unwrap();
    let evidence_job = store.create_theme_job(&evidence).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, evidence_job.id).await;
    let history:HistoryRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-research-business-history","sources":[{"evidence_run_id":evidence_job.id,"as_of":report.as_of}],"calendar":base.calendar})).unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let request = request(&[view(&store, parent, 0, report.as_of).await]);
    (store, request, evidence_job.id)
}

#[sqlx::test(migrations = "./migrations")]
async fn research_lineage_keeps_business_outside_population_through_actual_m0_m3_pipeline(
    pool: PgPool,
) {
    use dx::domain::research_candidates::ResearchCandidateExclusion;
    let (store, request, evidence_id) = business_fixture(&pool).await;
    let result = store.research_day_sources(&request, 0).await.unwrap();
    assert_eq!(result.candidates.counts.excluded_samples, 1);
    let excluded = result
        .candidates
        .samples
        .iter()
        .find(|s| !s.population_member)
        .unwrap();
    assert_eq!(
        excluded.exclusions,
        [ResearchCandidateExclusion::OriginOutsidePopulation]
    );
    assert!(excluded.discovery_path.is_none());
    assert_eq!(
        result.candidates.counts.registered_samples,
        result.candidates.counts.population_samples + 1
    );
    assert_eq!(
        result.candidates.counts.raw_observations,
        result.candidates.counts.covered_raw_observations
    );
    assert!(
        result
            .lineage
            .snapshots
            .iter()
            .any(|s| s.snapshot_id == excluded.snapshot.snapshot_id)
    );
    let raw: i64 = sqlx::query_scalar("SELECT count(*) FROM theme_observation WHERE run_id=$1")
        .bind(evidence_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(raw as usize, result.candidates.raw_observations.len());
}

#[sqlx::test(migrations = "./migrations")]
async fn research_lineage_rejects_mixed_synthetic_business_in_source_shaped_history(pool: PgPool) {
    use dx::{
        application::{
            datasets::{DatasetRepository, SealRequest},
            ingestion::ingest_one,
        },
        domain::{record::*, time::Mode},
    };
    let (store, sources, base) = m1::fixture(&pool).await;
    let report_job = store.create_report_job(&base).await.unwrap();
    finish(&store, &sources, report_job.id).await;
    let report = store.sealed_report(report_job.id).await.unwrap();
    let mut record = m0_fixture::news("1");
    record.source = "TEST.reference".into();
    record.logical_fact_id = "TEST.research-business".into();
    record.fact = Payload::SecurityRelation(Relation {
        security_id: "TEST.000001.SZ".into(),
        target: "synthetic research business".into(),
        relation_type: RelationKind::Business,
        validity: Validity {
            valid_from: report.as_of - chrono::Duration::days(1),
            valid_to: None,
        },
        evidence_revision_id: None,
        source_evidence: "synthetic filing".into(),
    });
    let fixture_store = PgStore::for_fixtures(pool.clone());
    ingest_one(&fixture_store, record).await.unwrap();
    let dataset = fixture_store
        .seal(SealRequest {
            policies: m0_fixture::policies(),
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    let mut business = m0_fixture::context(dataset.id, &report.as_of.to_rfc3339());
    business.mode = Mode::Exploratory;
    let evidence:ThemeRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-research-business-evidence","report_id":report.id,
        "context":{"as_of":report.as_of,"mode":report.mode,"input_manifest_id":report.input_manifest_id},"business_context":business})).unwrap();
    let evidence_job = store.create_theme_job(&evidence).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, evidence_job.id).await;
    let history:HistoryRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-research-business-history","sources":[{"evidence_run_id":evidence_job.id,"as_of":report.as_of}],"calendar":base.calendar})).unwrap();
    domain(
        store.create_history_job(&history).await.unwrap_err(),
        "context_conflict",
        "episode_source_counts",
    );
}
