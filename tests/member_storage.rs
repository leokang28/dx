mod common;
#[path = "common/m1.rs"]
mod m1;
use dx::{
    application::{daily_report::ReportRepository, m1_worker::*, theme_runs::*},
    domain::{daily_report::CandidateReport, theme_result::*},
    infrastructure::facts::PgStore,
};
use sqlx::{PgPool, Row};
use uuid::Uuid;

struct Fixture {
    report: CandidateReport,
    source: Uuid,
    observation: ThemeObservationRow,
    links: Vec<ThemeLinkRow>,
}
async fn fixture(pool: &PgPool, unmapped: bool) -> Fixture {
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
    let request:ThemeRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-theme","report_id":report.id,
        "context":{"as_of":report.as_of,"mode":report.mode,"input_manifest_id":report.input_manifest_id}})).unwrap();
    let prepared = project_theme(&store, &request).await.unwrap();
    let job = store.create_theme_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let observation = prepared
        .observations
        .into_iter()
        .find(|o| prepared.links.iter().all(|l| l.observation_id != o.id) == unmapped)
        .unwrap();
    let links = prepared
        .links
        .into_iter()
        .filter(|l| l.theme_id == observation.theme_id)
        .collect();
    Fixture {
        report,
        source: job.id,
        observation,
        links,
    }
}
async fn intent(pool: &PgPool, f: &Fixture, previous: Option<Uuid>) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) VALUES($1,'theme_members',$2,$3,$4,'{}',$3,1,clock_timestamp()+interval '1 hour')")
        .bind(id).bind(id.to_string()).bind("a".repeat(64)).bind(f.report.input_manifest_id).execute(pool).await?;
    sqlx::query("INSERT INTO theme_member_intent(job_id,evidence_run_id,theme_id,freeze_report_id,evaluation_report_id,previous_member_run_id,business_hash,payload) VALUES($1,$2,$3,$4,$4,$5,$6,'{}')")
        .bind(id).bind(f.source).bind(&f.observation.theme_id).bind(f.report.id).bind(previous).bind("a".repeat(64)).execute(pool).await?;
    Ok(id)
}
async fn start(pool: &PgPool, f: &Fixture, id: Uuid) -> Result<(), sqlx::Error> {
    let members = f
        .links
        .iter()
        .map(|l| l.evidence.security_id.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    sqlx::query("INSERT INTO theme_member_run(id,evidence_run_id,theme_id,freeze_report_id,evaluation_report_id,input_manifest_id,as_of,mode,rule_version,rule_hash,expected_observations,expected_links,expected_members,frozen_context,prepared_hash) VALUES($1,$2,$3,$4,$4,$5,$6,'exploratory','m2-member-v1',$7,1,$8,$9,$10,$7)")
        .bind(id).bind(f.source).bind(&f.observation.theme_id).bind(f.report.id).bind(f.report.input_manifest_id).bind(f.report.as_of).bind("b".repeat(64)).bind(f.links.len() as i32).bind(members as i32).bind(serde_json::json!({"origin":f.observation.content.origin()})).execute(pool).await?;
    Ok(())
}
async fn observations(pool: &PgPool, f: &Fixture, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO member_source_observation(run_id,observation_id,evidence_run_id,theme_id) VALUES($1,$2,$3,$4)")
        .bind(id).bind(&f.observation.id).bind(f.source).bind(&f.observation.theme_id).execute(pool).await?;
    Ok(())
}
async fn frozen(pool: &PgPool, id: Uuid, code: &str) -> Result<(), sqlx::Error> {
    let content = serde_json::json!({"security_id":code,"discovered":true,"prior":null});
    sqlx::query("INSERT INTO member_frozen_security(run_id,security_id,discovered,content,content_hash) VALUES($1,$2,true,$3,$4)")
        .bind(id).bind(code).bind(content).bind("c".repeat(64)).execute(pool).await?;
    Ok(())
}
async fn link(
    pool: &PgPool,
    f: &Fixture,
    id: Uuid,
    l: &ThemeLinkRow,
    code: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO member_discovery_link(run_id,security_id,link_id,observation_id,evidence_run_id) VALUES($1,$2,$3,$4,$5)")
        .bind(id).bind(code).bind(&l.id).bind(&l.observation_id).bind(f.source).execute(pool).await?;
    Ok(())
}
async fn result(pool: &PgPool, id: Uuid, content: serde_json::Value) -> Result<(), sqlx::Error> {
    let valid = content["valid_from"]
        .as_str()
        .map(str::parse::<chrono::DateTime<chrono::Utc>>)
        .transpose()
        .unwrap();
    sqlx::query("INSERT INTO theme_member_result(run_id,security_id,membership,discovered,valid_from,content,content_hash) VALUES($1,$2,$3,true,$4,$5,$6)")
        .bind(id).bind(content["security_id"].as_str().unwrap()).bind(content["membership"].as_str().unwrap()).bind(valid).bind(&content).bind(dx::domain::policy::content_hash(&content).unwrap()).execute(pool).await?;
    Ok(())
}
async fn seal(pool: &PgPool, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE theme_member_run SET sealed=true,summary='{}',content_hash=prepared_hash WHERE id=$1").bind(id).execute(pool).await?;
    Ok(())
}
fn candidate(code: &str) -> serde_json::Value {
    serde_json::json!({"security_id":code,"membership":"candidate","discovered":true,"valid_from":null,"confirmations":[]})
}

#[sqlx::test]
async fn member_reader_uses_sealed_subsets_and_survives_source_changes(pool: PgPool) {
    use dx::{
        application::member_inputs::*,
        domain::{
            member_request::MemberRunRequest, member_rules::MemberRules, policy::content_hash,
        },
    };
    let f = fixture(&pool, false).await;
    let store = PgStore::new(pool.clone());
    let request = MemberRunRequest {
        intent_key: "synthetic-members".into(),
        evidence_run_id: f.source,
        theme_id: f.observation.theme_id.clone(),
        freeze_report_id: f.report.id,
        evaluation_report_id: f.report.id,
        evaluation_context: dx::domain::daily_report::ReportReadContext {
            as_of: f.report.as_of,
            mode: f.report.mode,
            input_manifest_id: f.report.input_manifest_id,
        },
        previous_member_run_id: None,
        rules: MemberRules::baseline(),
        numeric_environment: env!("DX_NUMERIC_ENV").into(),
        retry: Default::default(),
    };
    let input = load_member_inputs(&store, &request).await.unwrap();
    assert_eq!(input.observations.len(), 1);
    assert_eq!(input.news.len(), 1);
    assert_eq!(input.freeze_features.len(), input.pools.discovery.len());
    assert!(input.business.is_empty());
    let hash = content_hash(&(
        &input.pools,
        &input.news,
        &input.freeze_features,
        &input.evaluation_features,
    ))
    .unwrap();
    sqlx::raw_sql("UPDATE stock_daily SET close=999; UPDATE news_article SET content='changed synthetic source'; DROP TABLE stock_daily; DROP TABLE news_article").execute(&pool).await.unwrap();
    let repeated = load_member_inputs(&store, &request).await.unwrap();
    assert_eq!(
        hash,
        content_hash(&(
            &repeated.pools,
            &repeated.news,
            &repeated.freeze_features,
            &repeated.evaluation_features
        ))
        .unwrap()
    );
    let mut wrong = request.clone();
    wrong.evaluation_context.as_of += chrono::Duration::seconds(1);
    assert!(load_member_inputs(&store, &wrong).await.is_err());
    wrong = request.clone();
    wrong.theme_id = "f".repeat(64);
    assert!(load_member_inputs(&store, &wrong).await.is_err());
    let mut market = input.freeze_market.clone();
    market.return_policy.version = "foreign".into();
    assert!(
        store
            .member_feature_rows(&f.report, &market, &[])
            .await
            .is_err()
    );
    assert!(
        store
            .member_news_rows(&f.report, &vec![0; 10001])
            .await
            .is_err()
    );
    let mut source = input.source;
    source.sealed = false;
    assert!(
        store
            .member_evidence_rows(&source, &request.theme_id)
            .await
            .is_err()
    );
    assert!(store.previous_membership(Uuid::new_v4()).await.is_err());
}

#[sqlx::test]
async fn predecessor_reader_requires_seal_and_preserves_confirmation_and_origin(pool: PgPool) {
    use dx::{
        application::member_inputs::MemberInputRepository,
        domain::{
            member_pools::{Confirmation, ConfirmationBasis},
            member_reference::{ChangeEvidence, RelativeStrength},
            member_state::{MemberRole, MemberState},
        },
    };
    let f = fixture(&pool, false).await;
    let store = PgStore::new(pool.clone());
    let id = intent(&pool, &f, None).await.unwrap();
    start(&pool, &f, id).await.unwrap();
    assert!(store.previous_membership(id).await.is_err());
    observations(&pool, &f, id).await.unwrap();
    let codes = f
        .links
        .iter()
        .map(|l| l.evidence.security_id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    for code in &codes {
        frozen(&pool, id, code).await.unwrap();
    }
    for l in &f.links {
        link(&pool, &f, id, l, &l.evidence.security_id)
            .await
            .unwrap();
    }
    for code in &codes {
        let original = f
            .links
            .iter()
            .find(|l| l.evidence.security_id == *code)
            .unwrap();
        let state = MemberState {
            security_id: code.clone(),
            membership: MemberRole::Core,
            discovered: true,
            valid_from: Some(f.report.as_of),
            confirmations: vec![Confirmation {
                confirmed_at: f.report.as_of,
                basis: ConfirmationBasis::CoreNews {
                    link_id: original.id.clone(),
                    published_at: original.evidence.known_at.trusted().unwrap(),
                },
            }],
            core: None,
            response: None,
            strength: RelativeStrength {
                security_id: code.clone(),
                status: "unknown".into(),
                reasons: vec!["synthetic".into()],
                own: ChangeEvidence {
                    security_id: code.clone(),
                    adjusted_change: None,
                    previous_reference: None,
                    current_reference: None,
                },
                peers: vec![],
                missing_peers: vec![],
                denominator: 0,
                peer_mean_change: None,
                relative_change: None,
            },
            reasons: vec!["synthetic".into()],
        };
        result(&pool, id, serde_json::to_value(state).unwrap())
            .await
            .unwrap();
    }
    seal(&pool, id).await.unwrap();
    let prior = store.previous_membership(id).await.unwrap();
    assert_eq!(prior.origin, *f.observation.content.origin());
    assert_eq!(prior.members.len(), codes.len());
    assert_eq!(
        prior.members[0].confirmations[0].confirmed_at,
        f.report.as_of
    );
    assert!(prior.sealed);
}

#[sqlx::test]
async fn member_sources_complete_seals_and_immutable_results_preserve_old_products(pool: PgPool) {
    let f = fixture(&pool, false).await;
    let store = PgStore::new(pool.clone());
    let before = (
        store.sealed_report(f.report.id).await.unwrap().content_hash,
        store.theme_run(f.source).await.unwrap().content_hash,
    );
    let id = intent(&pool, &f, None).await.unwrap();
    start(&pool, &f, id).await.unwrap();
    assert!(start(&pool, &f, id).await.is_err());
    assert!(seal(&pool, id).await.is_err());
    assert!(intent(&pool, &f, Some(id)).await.is_err()); // unsealed predecessor
    observations(&pool, &f, id).await.unwrap();
    assert!(observations(&pool, &f, id).await.is_err());
    let codes = f
        .links
        .iter()
        .map(|l| l.evidence.security_id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    for code in &codes {
        frozen(&pool, id, code).await.unwrap();
    }
    assert!(seal(&pool, id).await.is_err());
    assert!(link(&pool, &f, id, &f.links[0], "000099.SZ").await.is_err());
    for l in &f.links {
        link(&pool, &f, id, l, &l.evidence.security_id)
            .await
            .unwrap();
    }
    let code = &f.links[0].evidence.security_id;
    let mut invented = candidate(code);
    invented["membership"] = serde_json::json!("core");
    invented["valid_from"] = serde_json::json!(f.report.as_of);
    invented["confirmations"] = serde_json::json!([{ "confirmed_at":f.report.as_of,"basis":{"kind":"core_news","link_id":"f".repeat(64),"published_at":f.report.as_of}}]);
    assert!(result(&pool, id, invented.clone()).await.is_err());
    invented["confirmations"][0]["basis"]["link_id"] = serde_json::json!(f.links[0].id);
    invented["confirmations"][0]["confirmed_at"] =
        serde_json::json!(f.report.as_of - chrono::Duration::seconds(1));
    assert!(result(&pool, id, invented).await.is_err()); // no historical confirmation can be invented
    for code in &codes {
        result(&pool, id, candidate(code)).await.unwrap();
    }
    seal(&pool, id).await.unwrap();
    assert!(seal(&pool, id).await.is_err());
    assert!(intent(&pool, &f, Some(id)).await.is_err()); // equal-time predecessor
    for query in [
        "DELETE FROM theme_member_run WHERE id=$1",
        "DELETE FROM member_source_observation WHERE run_id=$1",
        "DELETE FROM member_frozen_security WHERE run_id=$1",
        "DELETE FROM member_discovery_link WHERE run_id=$1",
        "DELETE FROM theme_member_result WHERE run_id=$1",
    ] {
        assert!(sqlx::query(query).bind(id).execute(&pool).await.is_err());
    }
    assert!(frozen(&pool, id, "000099.SZ").await.is_err());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM theme_member_result WHERE run_id=$1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count as usize, codes.len());
    let after = (
        store.sealed_report(f.report.id).await.unwrap().content_hash,
        store.theme_run(f.source).await.unwrap().content_hash,
    );
    assert_eq!(before, after);
    let recorded = sqlx::query(
        "SELECT recorded_at>= $2 AS actual_time FROM theme_member_result WHERE run_id=$1 LIMIT 1",
    )
    .bind(id)
    .bind(f.report.as_of)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(recorded.get::<bool, _>("actual_time"));
}

#[sqlx::test]
async fn unmapped_source_seals_as_empty_and_foreign_theme_is_rejected(pool: PgPool) {
    let mut f = fixture(&pool, true).await;
    assert!(f.links.is_empty());
    let id = intent(&pool, &f, None).await.unwrap();
    start(&pool, &f, id).await.unwrap();
    assert!(seal(&pool, id).await.is_err());
    observations(&pool, &f, id).await.unwrap();
    seal(&pool, id).await.unwrap();
    let original = f.observation.theme_id.clone();
    f.observation.theme_id = "f".repeat(64);
    assert!(intent(&pool, &f, None).await.is_err());
    f.observation.theme_id = original;
    assert!(
        sqlx::query("UPDATE theme_member_intent SET payload='{}' WHERE job_id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .is_err()
    );
    dx::infrastructure::database::MIGRATOR
        .run(&pool)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM theme_member_run WHERE sealed")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
}
