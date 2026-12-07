mod common;
#[path = "common/m1.rs"]
mod m1;
use dx::{
    application::{
        daily_report::ReportRepository,
        ingestion::ingest_one,
        m1_worker::{M1JobRepository, run_m1_owned},
        news_discovery::NewsRepository,
    },
    domain::{
        daily_report::CandidateReport, m1_job::M1Lease, policy::content_hash, theme_evidence::*,
        theme_news::project_news_candidate,
    },
    infrastructure::{database::MIGRATOR, facts::PgStore},
};
use sqlx::{PgPool, Row};
use uuid::Uuid;

async fn report(pool: &PgPool) -> (PgStore, CandidateReport) {
    let (store, sources, request) = m1::fixture(pool).await;
    let job = store.create_report_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &sources, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let report = store.sealed_report(job.id).await.unwrap();
    (store, report)
}

async fn start(pool: &PgPool, report: &CandidateReport, observations: i32, links: i32) -> Uuid {
    start_with_dataset(pool, report, observations, links, None).await
}
async fn start_with_dataset(
    pool: &PgPool,
    report: &CandidateReport,
    observations: i32,
    links: i32,
    dataset: Option<Uuid>,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) VALUES($1,'theme_evidence',$2,$3,$4,'{}',$3,1,clock_timestamp()+interval '1 hour')")
        .bind(id).bind(id.to_string()).bind("a".repeat(64)).bind(report.input_manifest_id).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO theme_evidence_intent(job_id,report_id,business_hash,payload,dataset_id) VALUES($1,$2,$3,'{}',$4)")
        .bind(id).bind(report.id).bind("a".repeat(64)).bind(dataset).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO theme_evidence_run(id,report_id,input_manifest_id,as_of,mode,rule_version,rule_hash,expected_observations,expected_links,prepared_hash,dataset_id) VALUES($1,$2,$3,$4,'exploratory','m2-evidence-v1',$5,$6,$7,$5,$8)")
        .bind(id).bind(report.id).bind(report.input_manifest_id).bind(report.as_of).bind("b".repeat(64)).bind(observations).bind(links).bind(dataset).execute(pool).await.unwrap();
    id
}
async fn insert_link(
    pool: &PgPool,
    run: Uuid,
    observation: &str,
    link: &ThemeLinkEvidence,
) -> Result<(), sqlx::Error> {
    let (entity, fact) = match link.evidence {
        ThemeEvidenceRef::News {
            entity_index,
            fact_index,
            ..
        } => (Some(entity_index as i32), fact_index.map(|i| i as i32)),
        _ => (None, None),
    };
    let json = serde_json::to_value(link).unwrap();
    sqlx::query("INSERT INTO theme_link(run_id,id,observation_id,theme_id,security_id,link_kind,support,quality,valid_from,valid_to,known_at,observed_at,entity_index,fact_index,content,content_hash) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$2)")
        .bind(run).bind(link.fingerprint().unwrap()).bind(observation).bind(link.origin.theme_id().unwrap()).bind(&link.security_id)
        .bind(json["link_kind"].as_str().unwrap()).bind(json["support"].as_str().unwrap()).bind(json["quality"].as_str().unwrap())
        .bind(link.validity.valid_from).bind(link.validity.valid_to).bind(link.known_at.at()).bind(link.observed_at).bind(entity).bind(fact).bind(&json).execute(pool).await?;
    Ok(())
}
async fn seal(pool: &PgPool, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE theme_evidence_run SET sealed=true,summary='{}',content_hash=prepared_hash WHERE id=$1").bind(id).execute(pool).await?;
    Ok(())
}

#[sqlx::test]
async fn source_references_seal_completeness_and_immutable_outputs(pool: PgPool) {
    let (store, report) = report(&pool).await;
    let news = store.news_result(report.news_run_id).await.unwrap();
    let candidate = news
        .candidates
        .iter()
        .find(|c| !c.content.entities.is_empty())
        .unwrap();
    let projection =
        project_news_candidate(report.id, report.as_of, report.mode, candidate).unwrap();
    let link = &projection.links[0];
    let run = start(&pool, &report, 1, 1).await;
    assert!(seal(&pool, run).await.is_err());
    assert!(
        sqlx::query("UPDATE theme_evidence_run SET sealed=true,summary='{}' WHERE id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .is_err()
    );
    let observation = "c".repeat(64);
    let query = "INSERT INTO theme_observation(run_id,id,theme_id,origin,source_kind,news_run_id,candidate_ordinal,anchor_evidence_id,content,content_hash) VALUES($1,$2,$3,$4,'news',$5,$6,$7,'{}',$2)";
    // Another discovery run cannot supply this report's observation.
    let mut foreign_request = store
        .report_request(report.id)
        .await
        .unwrap()
        .news_request(Uuid::new_v4());
    foreign_request.intent_key = "foreign-news".into();
    let foreign = store.create_news_run(&foreign_request).await.unwrap();
    assert!(
        sqlx::query(query)
            .bind(run)
            .bind(&observation)
            .bind(link.origin.theme_id().unwrap())
            .bind(serde_json::to_value(&link.origin).unwrap())
            .bind(foreign.id)
            .bind(candidate.ordinal as i32)
            .bind(candidate.anchor.id)
            .execute(&pool)
            .await
            .is_err()
    );
    sqlx::query(query)
        .bind(run)
        .bind(&observation)
        .bind(link.origin.theme_id().unwrap())
        .bind(serde_json::to_value(&link.origin).unwrap())
        .bind(report.news_run_id)
        .bind(candidate.ordinal as i32)
        .bind(candidate.anchor.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(seal(&pool, run).await.is_err());
    assert!(
        sqlx::query(query)
            .bind(run)
            .bind("d".repeat(64))
            .bind(link.origin.theme_id().unwrap())
            .bind(serde_json::to_value(&link.origin).unwrap())
            .bind(report.news_run_id)
            .bind(candidate.ordinal as i32)
            .bind(candidate.anchor.id)
            .execute(&pool)
            .await
            .is_err()
    );
    let mut forged = link.clone();
    // Use a valid A-share identity absent from this candidate.
    forged.security_id = "000099.SZ".into();
    assert!(
        insert_link(&pool, run, &observation, &forged)
            .await
            .is_err()
    );
    forged = link.clone();
    if let ThemeEvidenceRef::News { report_id, .. } = &mut forged.evidence {
        *report_id = Uuid::new_v4();
    }
    assert!(
        insert_link(&pool, run, &observation, &forged)
            .await
            .is_err()
    );
    forged = link.clone();
    forged.validity.valid_from = report.as_of + chrono::Duration::seconds(1);
    assert!(
        insert_link(&pool, run, &observation, &forged)
            .await
            .is_err()
    );
    insert_link(&pool, run, &observation, link).await.unwrap();
    seal(&pool, run).await.unwrap();
    for sql in [
        "DELETE FROM theme_link",
        "UPDATE theme_link SET support='supports'",
        "DELETE FROM theme_observation",
        "UPDATE theme_observation SET content='{}'",
        "DELETE FROM theme_evidence_run",
        "UPDATE theme_evidence_run SET summary='{}'",
        "UPDATE theme_evidence_intent SET payload='{}'",
    ] {
        assert!(sqlx::query(sql).execute(&pool).await.is_err(), "{sql}");
    }
    assert!(insert_link(&pool, run, &observation, link).await.is_err());
    assert_eq!(
        store.sealed_report(report.id).await.unwrap().content_hash,
        report.content_hash
    );
    let zero = start(&pool, &report, 0, 0).await;
    seal(&pool, zero).await.unwrap();
    let row = sqlx::query("SELECT sealed,expected_links FROM theme_evidence_run WHERE id=$1")
        .bind(zero)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(row.get::<bool, _>("sealed"));
    assert_eq!(row.get::<i32, _>("expected_links"), 0);
}

#[sqlx::test]
async fn business_observation_requires_frozen_membership_and_current_business_fact(pool: PgPool) {
    use dx::{
        application::datasets::*,
        domain::{record::*, selection::Revision, theme_business::project_business_relation},
    };
    let (_, report) = report(&pool).await;
    let store = PgStore::for_fixtures(pool.clone());
    let mut record = common::news("1");
    record.source = "TEST.reference".into();
    record.logical_fact_id = "TEST.business".into();
    record.fact = Payload::SecurityRelation(Relation {
        security_id: "TEST.000001.SZ".into(),
        target: "synthetic-target".into(),
        relation_type: RelationKind::Business,
        validity: Validity {
            valid_from: "2026-01-01T00:00:00Z".parse().unwrap(),
            valid_to: None,
        },
        evidence_revision_id: None,
        source_evidence: "synthetic".into(),
    });
    let saved = ingest_one(&store, record.clone()).await.unwrap();
    let mut concept = record.clone();
    concept.logical_fact_id = "TEST.concept".into();
    if let Payload::SecurityRelation(v) = &mut concept.fact {
        v.relation_type = RelationKind::Concept;
    }
    let concept_id = ingest_one(&store, concept).await.unwrap().revision_id;
    let mut future = record.clone();
    future.logical_fact_id = "TEST.future-business".into();
    if let Payload::SecurityRelation(v) = &mut future.fact {
        v.validity.valid_from = report.as_of + chrono::Duration::days(1);
    }
    let future_id = ingest_one(&store, future).await.unwrap().revision_id;
    let dataset = store
        .seal(SealRequest {
            policies: common::policies(),
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    let revision = Revision {
        id: saved.revision_id,
        record,
    };
    let link = project_business_relation(dataset.id, &revision, report.as_of, report.mode, 0)
        .unwrap()
        .unwrap();
    let run = start_with_dataset(&pool, &report, 1, 1, Some(dataset.id)).await;
    let query = "INSERT INTO theme_observation(run_id,id,theme_id,origin,source_kind,dataset_id,revision_id,content,content_hash) VALUES($1,$2,$3,$4,'business',$5,$6,'{}',$2)";
    for rejected in [concept_id, future_id, Uuid::new_v4()] {
        assert!(
            sqlx::query(query)
                .bind(run)
                .bind("c".repeat(64))
                .bind(link.origin.theme_id().unwrap())
                .bind(serde_json::to_value(&link.origin).unwrap())
                .bind(dataset.id)
                .bind(rejected)
                .execute(&pool)
                .await
                .is_err()
        );
    }
    let without_source = start(&pool, &report, 1, 0).await;
    assert!(
        sqlx::query(query)
            .bind(without_source)
            .bind("c".repeat(64))
            .bind(link.origin.theme_id().unwrap())
            .bind(serde_json::to_value(&link.origin).unwrap())
            .bind(dataset.id)
            .bind(saved.revision_id)
            .execute(&pool)
            .await
            .is_err()
    );
    sqlx::query(query)
        .bind(run)
        .bind("c".repeat(64))
        .bind(link.origin.theme_id().unwrap())
        .bind(serde_json::to_value(&link.origin).unwrap())
        .bind(dataset.id)
        .bind(saved.revision_id)
        .execute(&pool)
        .await
        .unwrap();
    insert_link(&pool, run, &"c".repeat(64), &link)
        .await
        .unwrap();
    seal(&pool, run).await.unwrap();
    // A matching group identity alone is insufficient without the actual source group.
    let origin = ThemeOrigin::MarketGroup {
        group_id: "d".repeat(64),
    };
    assert!(sqlx::query("INSERT INTO theme_observation(run_id,id,theme_id,origin,source_kind,market_run_id,group_id,content,content_hash) VALUES($1,$2,$3,$4,'group',$5,$2,'{}',$2)")
        .bind(without_source).bind("d".repeat(64)).bind(origin.theme_id().unwrap()).bind(serde_json::to_value(origin).unwrap()).bind(report.market_run_id).execute(&pool).await.is_err());
}

#[sqlx::test(migrations = false)]
async fn theme_upgrade_preserves_sealed_report_and_m0_fact_and_repeats(pool: PgPool) {
    let dir = std::env::temp_dir().join(format!("dx-before-m2-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    for entry in
        std::fs::read_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations"))
            .unwrap()
    {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let name_text = name.to_str().unwrap();
        if name_text.ends_with(".sql")
            && name_text.split('_').next().unwrap().parse::<i64>().unwrap() <= 20
        {
            std::fs::copy(entry.path(), dir.join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let fact = common::news("1");
    let fact_hash = content_hash(&fact).unwrap();
    let saved = ingest_one(&PgStore::for_fixtures(pool.clone()), fact)
        .await
        .unwrap();
    // Synthetic upgrade fixture: schema 20 uses the original M1 claim protocol.
    // The current scheduler requires the migrated history tables; the real
    // report worker still builds and seals all three original report units.
    let (store, sources, request) = m1::fixture(&pool).await;
    let job = store.create_report_job(&request).await.unwrap();
    let owner_token = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    assert_eq!(
        sqlx::query(
            "UPDATE m1_job SET state='running',generation=generation+1,
             attempt_count=attempt_count+1,owner_token=$2,
             lease_until=least(deadline_at,clock_timestamp()+$3::int*interval '1 second'),
             heartbeat_at=clock_timestamp(),last_progress_at=clock_timestamp(),
             updated_at=clock_timestamp()
             WHERE id=$1 AND kind='candidate_report' AND state='queued'
               AND generation=0 AND attempt_count=0 AND deadline_at>clock_timestamp()",
        )
        .bind(job.id)
        .bind(owner_token)
        .bind(job.retry.lease_seconds as i32)
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected(),
        1
    );
    sqlx::query("INSERT INTO m1_attempt(job_id,generation,owner_token) VALUES($1,1,$2)")
        .bind(job.id)
        .bind(owner_token)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let lease = M1Lease {
        job: store.m1_job(job.id).await.unwrap(),
        owner_token,
    };
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &sources, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let report = store.sealed_report(job.id).await.unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    assert!(store.claim_m1(Some(job.id)).await.unwrap().is_none());
    assert_eq!(
        store.sealed_report(report.id).await.unwrap().content_hash,
        report.content_hash
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT content_hash FROM fact_revision WHERE id=$1")
            .bind(saved.revision_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        fact_hash
    );
    let run = start(&pool, &report, 0, 0).await;
    seal(&pool, run).await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
