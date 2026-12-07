//! New schema39 contract uses two actual preparation modes and one shared original fixture.
use super::validation_schema::{Fault as OriginalFault, Registration};
use super::*;
use dx::application::validation_registration_scope::ValidationRegistrationScopeRepository;
use dx::application::{
    validation_manifest::{ValidationModelAlternative, ValidationScenarioKind},
    validation_preparation_encoding::{
        VALIDATION_PREPARATION_STORAGE_VERSION, ValidationPreparationEncoding,
        ValidationPreparedSources,
    },
    validation_registered_sources::{
        ValidationRegisteredSourceQuery, ValidationRegisteredSourceRepository,
    },
    validation_retrospective_sources::{
        ValidationRetrospectiveSourceQuery, prepare_validation_retrospective_sources,
    },
    validation_sources::ValidationSourceSelection,
};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Postgres, Transaction};
use std::sync::atomic::{AtomicUsize, Ordering};
#[path = "validation_comparison_publications.rs"]
mod comparison_publications;
#[path = "validation_comparison_uses.rs"]
mod comparison_uses;
#[path = "validation_history_barrier.rs"]
mod history_barrier;
#[path = "validation_history_uses.rs"]
mod history_uses;
#[path = "validation_holdout_storage.rs"]
pub(super) mod holdout;
#[path = "validation_comparison_model_history.rs"]
mod model_history;
#[path = "validation_observation_storage.rs"]
pub(super) mod observations;
#[path = "validation_registration_reads.rs"]
mod reads;
#[path = "validation_research_input_history.rs"]
mod research_inputs;
#[path = "validation_research_publications.rs"]
mod research_publications;
#[path = "validation_research_uses.rs"]
mod research_uses;
#[path = "validation_reservation_scopes.rs"]
pub(super) mod reservation_scopes;
#[path = "validation_registration_scope.rs"]
mod scopes;
#[path = "validation_source_history.rs"]
mod source_history;
#[path = "validation_registration_writes.rs"]
mod writes;

#[derive(Clone, Copy, Debug)]
enum Fault {
    None,
    MissingPreparation,
    MissingSourceBody,
    CanonicalBudget,
    MissingAnchor,
    DuplicateAnchor,
    Mode,
    Request,
    Parent,
    Root,
    SourceOrder,
    Capability,
    SourceHash,
    Manifest,
    OriginalContext,
    MissingScenarios,
}

async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    input: &ValidationPreparationEncoding,
    fault: Fault,
) -> Result<(), sqlx::Error> {
    let registration = Registration {
        payload: serde_json::from_str(input.payload()).unwrap(),
        plan: serde_json::from_str(input.parent_plan()).unwrap(),
    };
    super::validation_schema::insert(
        tx,
        id,
        input.anchors()[0].first_manifest_id(),
        &registration,
        OriginalFault::None,
    )
    .await?;
    if matches!(fault, Fault::MissingPreparation) {
        return Ok(());
    }
    let mut body: Value = serde_json::from_str(input.content()).unwrap();
    match fault {
        Fault::MissingSourceBody => {
            body["sources"].as_array_mut().unwrap().pop();
        }
        Fault::Request => body["request"]["random_seed"] = json!("fedcba9876543210"),
        Fault::Parent => body["parent"]["statistics_unit_capacity"] = json!(1),
        Fault::Root => body["content_hash"] = json!("f".repeat(64)),
        Fault::SourceOrder => body["sources"][0]["source_index"] = json!(15),
        Fault::Capability => {
            body["sources"][0]
                .as_object_mut()
                .unwrap()
                .remove("capabilities");
        }
        Fault::Manifest => body["sources"][0]["first_manifest_id"] = json!(Uuid::nil()),
        Fault::OriginalContext => {
            body["sources"][0]["planning"]["comparison"]["job_id"] = json!(Uuid::nil())
        }
        Fault::MissingScenarios => {
            body["scenarios"].as_array_mut().unwrap().pop();
        }
        _ => {}
    }
    let mode = if matches!(fault, Fault::Mode) {
        "unsupported"
    } else {
        input.mode()
    };
    sqlx::query("INSERT INTO validation_preparation(job_id,storage_version,source_mode,content_hash,canonical_bytes,content,recorded_at) VALUES($1,$2,$3,$4,$5,$6,'1970-01-01T00:00:00Z')")
        .bind(id).bind(VALIDATION_PREPARATION_STORAGE_VERSION).bind(mode).bind(input.content_hash())
        .bind(if matches!(fault,Fault::CanonicalBudget) {134217729} else {input.content().len() as i32}).bind(&body).execute(&mut **tx).await?;
    let mut indexes: Vec<_> = (0..input.anchors().len()).collect();
    if matches!(fault, Fault::MissingAnchor) {
        indexes.pop();
    }
    if matches!(fault, Fault::DuplicateAnchor) {
        indexes.push(0);
    }
    for index in indexes {
        let anchor = &input.anchors()[index];
        let manifest = if matches!(fault, Fault::Manifest) && index == 0 {
            Uuid::nil()
        } else {
            anchor.first_manifest_id()
        };
        let hash = if matches!(fault, Fault::SourceHash) && index == 0 {
            "f".repeat(64)
        } else {
            anchor.source_index_hash().into()
        };
        sqlx::query("INSERT INTO validation_preparation_source(job_id,ordinal,first_manifest_id,source_index_hash) VALUES($1,$2,$3,$4)")
            .bind(id).bind(anchor.ordinal() as i32).bind(manifest).bind(hash).execute(&mut **tx).await?;
    }
    Ok(())
}
pub(super) async fn insert_complete(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    input: &ValidationPreparationEncoding,
) -> Result<(), sqlx::Error> {
    insert(tx, id, input, Fault::None).await
}

async fn persist(
    pool: &PgPool,
    input: &ValidationPreparationEncoding,
    fault: Fault,
) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await?;
    if let Err(e) = insert(&mut tx, id, input, fault).await {
        tx.rollback().await?;
        return Err(e);
    }
    tx.commit().await?;
    Ok(id)
}
fn assert_encoding(prepared: ValidationPreparedSources<'_>) -> ValidationPreparationEncoding {
    let calls = AtomicUsize::new(0);
    let input = ValidationPreparationEncoding::new(prepared, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(input.content()).unwrap(),
        serde_json::to_value(prepared).unwrap()
    );
    assert_eq!(
        serde_json::from_str::<Value>(input.payload()).unwrap(),
        serde_json::to_value(prepared.request()).unwrap()
    );
    assert_eq!(
        serde_json::from_str::<Value>(input.parent_plan()).unwrap(),
        serde_json::to_value(prepared.parent()).unwrap()
    );
    let mut body: Value = serde_json::from_str(input.content()).unwrap();
    body["content_hash"] = json!("");
    assert_eq!(
        dx::domain::policy::content_hash(&(&body["version"], &body)).unwrap(),
        input.content_hash()
    );
    assert_document(&input, serde_json::from_str(input.content()).unwrap());
    assert_eq!(input.protocol_hash(), prepared.parent().protocol_hash());
    assert_eq!(input.plan_hash(), prepared.parent().content_hash());
    assert_eq!(input.anchors().len() + 1, prepared.parent().total_stages());
    for (index, anchor) in input.anchors().iter().enumerate() {
        assert_eq!(anchor.ordinal(), index);
        let parent_hash = &body["parent"]["stages"][index]["work"]["selection_hash"];
        let actual_hash = &body["sources"][index]["selection_hash"];
        if input.mode() == "registered_run" {
            let scenario = body["request"]["manifest"]["scenarios"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["scenario_id"] == body["sources"][index]["scenario_id"])
                .unwrap();
            let selected = if scenario["evaluation"]["kind"] == "model_version" {
                &scenario["evaluation"]["alternative"]["source"]
            } else {
                &scenario["evaluation"]["source"]
            };
            assert_eq!(
                actual_hash,
                &json!(dx::domain::policy::content_hash(selected).unwrap())
            );
            assert_eq!(
                parent_hash,
                &json!(
                    dx::domain::policy::content_hash(&(
                        "m4-validation-parent-plan-v1",
                        "selection",
                        selected
                    ))
                    .unwrap()
                )
            );
            assert_ne!(
                actual_hash, parent_hash,
                "original v1 hash namespaces must remain distinct"
            );
        } else {
            assert_eq!(actual_hash, parent_hash);
        }
        assert_eq!(
            body["sources"][index]["first_manifest_id"],
            json!(anchor.first_manifest_id())
        );
        assert_eq!(
            body["sources"][index]["source_index_hash"],
            json!(anchor.source_index_hash())
        );
    }
    let same =
        ValidationPreparationEncoding::new(prepared, input.retained_bytes(), &|| Ok(())).unwrap();
    assert_eq!(same.content(), input.content());
    assert_eq!(
        ValidationPreparationEncoding::new(prepared, usize::MAX, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let total = calls.load(Ordering::SeqCst);
    for stop in [0, total / 2, total - 1] {
        let calls = AtomicUsize::new(0);
        assert_eq!(
            ValidationPreparationEncoding::new(prepared, input.retained_bytes(), &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(dx::application::error::AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    input
}
fn assert_document(input: &ValidationPreparationEncoding, content: Value) {
    let build = content["parent"]["build_fingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    let identity =
        dx::application::validation_preparation_document::ValidationPreparationDocumentIdentity {
            storage_version: VALIDATION_PREPARATION_STORAGE_VERSION,
            source_mode: input.mode(),
            content_hash: input.content_hash(),
            canonical_bytes: input.content().len(),
            protocol_hash: input.protocol_hash(),
            plan_hash: input.plan_hash(),
            build_fingerprint: &build,
        };
    let original = content.clone();
    let document =
        dx::application::validation_preparation_document::ValidationPreparationDocument::verify(
            content,
            identity,
            input.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    assert_eq!(document.content(), &original);
    assert_eq!(serde_json::to_value(&document).unwrap(), original);
    assert_eq!(document.parent().content_hash(), input.plan_hash());
    assert_eq!(
        document.request(),
        &serde_json::from_str::<dx::application::validation_protocol::ValidationProtocolRequest>(
            input.payload()
        )
        .unwrap()
    );
}

async fn assert_contract(
    pool: &PgPool,
    input: &ValidationPreparationEncoding,
    context: &dx::application::comparison_queries::ComparisonReadContext,
) {
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM m1_job")
        .fetch_one(pool)
        .await
        .unwrap();
    let mut faults = vec![
        Fault::MissingPreparation,
        Fault::MissingSourceBody,
        Fault::CanonicalBudget,
        Fault::MissingAnchor,
        Fault::DuplicateAnchor,
        Fault::Mode,
        Fault::Request,
        Fault::Parent,
        Fault::Root,
        Fault::SourceOrder,
        Fault::Capability,
        Fault::SourceHash,
        Fault::Manifest,
    ];
    if input.mode() == "retrospective_review" {
        faults.extend([Fault::OriginalContext, Fault::MissingScenarios]);
    }
    for fault in faults {
        let error = persist(pool, input, fault).await.unwrap_err();
        let expected = match fault {
            Fault::DuplicateAnchor => "23505",
            Fault::Manifest => "23503",
            _ => "23514",
        };
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some(expected),
            "{fault:?}: {error}"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_job")
                .fetch_one(pool)
                .await
                .unwrap(),
            before
        );
        let request: Value = serde_json::from_str(input.payload()).unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_job WHERE intent_key=$1")
                .bind(request["intent_key"].as_str().unwrap())
                .fetch_one(pool)
                .await
                .unwrap(),
            0
        );
    }
    let id = persist(pool, input, Fault::None).await.unwrap();
    let (body,hash,bytes,recorded,created):(Value,String,i32,chrono::DateTime<chrono::Utc>,chrono::DateTime<chrono::Utc>)=
        sqlx::query_as("SELECT p.content,p.content_hash,p.canonical_bytes,p.recorded_at,j.created_at FROM validation_preparation p JOIN m1_job j ON j.id=p.job_id WHERE p.job_id=$1")
            .bind(id).fetch_one(pool).await.unwrap();
    assert_eq!(
        body,
        serde_json::from_str::<Value>(input.content()).unwrap()
    );
    assert_eq!(hash, input.content_hash());
    assert_eq!(bytes as usize, input.content().len());
    assert_document(input, body);
    assert!(recorded >= created);
    assert_restoration(pool, id, input, recorded, created, context).await;
    let anchors:Vec<(i32,Uuid,String)>=sqlx::query_as("SELECT ordinal,first_manifest_id,source_index_hash FROM validation_preparation_source WHERE job_id=$1 ORDER BY ordinal")
        .bind(id).fetch_all(pool).await.unwrap();
    assert_eq!(
        anchors,
        input
            .anchors()
            .iter()
            .map(|a| (
                a.ordinal() as i32,
                a.first_manifest_id(),
                a.source_index_hash().to_owned()
            ))
            .collect::<Vec<_>>()
    );
    for table in ["validation_preparation", "validation_preparation_source"] {
        for statement in [
            format!("UPDATE {table} SET job_id=job_id WHERE job_id=$1"),
            format!("DELETE FROM {table} WHERE job_id=$1"),
        ] {
            assert!(
                sqlx::query(AssertSqlSafe(statement))
                    .bind(id)
                    .execute(pool)
                    .await
                    .is_err()
            );
        }
    }
    println!(
        "complete {} preparation storage: {} sources, {} canonical bytes; immutable real clock and all atomic failures verified",
        input.mode(),
        input.anchors().len(),
        input.content().len()
    );
}

async fn assert_restoration(
    pool: &PgPool,
    id: Uuid,
    input: &ValidationPreparationEncoding,
    recorded: chrono::DateTime<chrono::Utc>,
    created: chrono::DateTime<chrono::Utc>,
    context: &dx::application::comparison_queries::ComparisonReadContext,
) {
    use dx::application::validation_registration::{
        ValidationRegistrationQuery, ValidationRegistrationRepository,
    };
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(pool.connect_options().as_ref().clone())
        .await
        .unwrap();
    sqlx::query("SET default_transaction_read_only=on")
        .execute(&one)
        .await
        .unwrap();
    let store = PgStore::for_fixtures(one.clone());
    let read = store
        .validation_registration(
            ValidationRegistrationQuery {
                job_id: id,
                reserved_bytes: input.retained_bytes(),
                previous_source_bytes: 13,
                previous_visits: 17,
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    assert_eq!(
        read.document().content(),
        &serde_json::from_str::<Value>(input.content()).unwrap()
    );
    assert_eq!(read.job().id, id);
    assert_eq!(read.job().state, "queued");
    assert_eq!(read.registered_at(), created);
    assert_eq!(read.prepared_at(), recorded);
    assert!(read.source_bytes_used() > input.content().len() + 13);
    assert!(read.reference_visits() > 17);
    let original_children: Vec<(i32,String,String,String,chrono::DateTime<chrono::Utc>)> = sqlx::query_as("SELECT source_ordinal,kind,intent_key,build_fingerprint,reserved_at FROM validation_child_reservation WHERE job_id=$1 ORDER BY source_ordinal,kind")
        .bind(id).fetch_all(pool).await.unwrap();
    assert_eq!(
        read.children()
            .iter()
            .map(|c| (
                c.source_ordinal() as i32,
                c.kind().to_string(),
                c.intent_key().to_string(),
                c.build_fingerprint().to_string(),
                c.reserved_at()
            ))
            .collect::<Vec<_>>(),
        original_children
    );
    reads::exercise(pool, &store, &one, &read, input).await;
    scopes::exercise(
        pool.clone(),
        one.clone(),
        read,
        context.clone(),
        input.retained_bytes(),
    )
    .await;
    one.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn validation_preparation_complete_both_modes_atomic_and_immutable(pool: PgPool) {
    let (store, _, mut request, review) = super::validation_schema::ready(&pool).await;
    request.retry.unit_timeout_seconds = 300;
    request.retry.progress_timeout_seconds = 360;
    let before = super::research_registration::old_products(&pool).await;
    let comparison_before = super::comparison_worker::facts(&pool, review.job_id).await;
    let registered = store
        .validation_registered_sources(
            ValidationRegisteredSourceQuery {
                request: &request,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let encoded = assert_encoding(ValidationPreparedSources::Registered(&registered));
    assert_contract(&pool, &encoded, &review).await;
    drop((encoded, registered));
    writes::exercise(&pool, &request, "registered").await;
    request.intent_key.push_str("-review");
    request
        .manifest
        .scenarios
        .retain(|s| !matches!(s.evaluation, ValidationScenarioKind::TrainingWindow { .. }));
    request
        .release
        .required_scenario_ids
        .retain(|s| s != "window");
    request.manifest.scenarios[0].evaluation = ValidationScenarioKind::Main {
        source: Box::new(ValidationSourceSelection::RetrospectiveReview {
            comparison: review.clone(),
        }),
    };
    assert!(matches!(
        request.manifest.scenarios[2].evaluation,
        ValidationScenarioKind::ModelVersion {
            alternative: ValidationModelAlternative::NoAlternativeSelected {},
            ..
        }
    ));
    let retrospective = prepare_validation_retrospective_sources(
        &store,
        ValidationRetrospectiveSourceQuery {
            request: &request,
            reserved_bytes: 0,
            previous_source_bytes: 0,
            previous_visits: 0,
        },
        &|| Ok(()),
    )
    .await
    .unwrap();
    let encoded = assert_encoding(ValidationPreparedSources::Retrospective(&retrospective));
    assert_contract(&pool, &encoded, &review).await;
    writes::exercise(&pool, &request, "retrospective").await;
    assert_eq!(
        super::research_registration::old_products(&pool).await,
        before
    );
    assert_eq!(
        super::comparison_worker::facts(&pool, review.job_id).await,
        comparison_before
    );
    history_barrier::exercise(pool.clone(), store, review.job_id).await;
    research_publications::terminal_cases(pool.clone()).await;
    scopes::retrospective_snapshot(&pool, &request, &review).await;
}

pub(super) async fn assert_empty_preparation(
    pool: &PgPool,
    prepared: &dx::application::validation_retrospective_sources::ValidationRetrospectiveSources,
) {
    assert_eq!(prepared.coverage().physical.total_samples, Some(0));
    assert_eq!(prepared.sources().len(), 1);
    assert!(prepared.sources()[0].planning().pages().is_empty());
    assert_eq!(prepared.sources()[0].planning().models().len(), 7);
    let input = ValidationPreparationEncoding::new(
        ValidationPreparedSources::Retrospective(prepared),
        0,
        &|| Ok(()),
    )
    .unwrap();
    let id = persist(pool, &input, Fault::None).await.unwrap();
    let (sources, units, body): (i64, i32, Value) = sqlx::query_as("SELECT (SELECT count(*) FROM validation_preparation_source WHERE job_id=$1),j.total_units,p.content FROM validation_preparation p JOIN m1_job j ON j.id=p.job_id WHERE p.job_id=$1")
        .bind(id).fetch_one(pool).await.unwrap();
    assert_eq!(sources, 1);
    assert_eq!(units, 2);
    assert_eq!(body["coverage"]["physical"]["total_samples"], json!(0));
    assert_eq!(body, serde_json::to_value(prepared).unwrap());
    assert_document(&input, body);
    let stored = PgStore::for_fixtures(pool.clone());
    let restored = reads::read(&stored, id).await.unwrap();
    assert_eq!(
        restored.document().content()["coverage"]["physical"]["total_samples"],
        json!(0)
    );
    assert_eq!(restored.job().total_units, 2);
    writes::zero(&stored, prepared.request()).await;
    let scopes = stored
        .validation_registration_scopes(
            dx::application::validation_registration_scope::ValidationRegistrationScopeQuery {
                registration: &restored,
                reserved_bytes: input.retained_bytes(),
                previous_source_bytes: restored.source_bytes_used(),
                previous_visits: restored.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    assert_eq!(scopes.all_test().physical_rows(), 0);
    assert!(scopes.all_test().observations().is_empty());
    let scopes = observations::exercise(pool.clone(), scopes).await;
    let scopes = model_history::advanced(pool.clone(), scopes).await;
    research_inputs::advanced(pool.clone(), scopes).await;
    println!(
        "verified zero-sample preparation stored with one actual source, seven models and no fabricated page"
    );
}
