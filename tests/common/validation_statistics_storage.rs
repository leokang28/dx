//! Schema46 uses the complete actual encoding already produced by the original consumer.
//! SQL receipt checks establish storage/ownership only; typed publication belongs to its writer.
use dx::application::{
    validation_preparation_encoding::{ValidationPreparationEncoding, ValidationPreparedSources},
    validation_protocol::ValidationProtocolRequest,
    validation_registered_sources::{
        ValidationRegisteredSourceQuery, ValidationRegisteredSourceRepository,
    },
    validation_retrospective_sources::{
        ValidationRetrospectiveSourceQuery, prepare_validation_retrospective_sources,
    },
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_work_plan::ValidationStatisticsPlan,
};
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[path = "validation_discovery_preparation.rs"]
mod discovery;
#[path = "validation_failed_source_preparation.rs"]
mod failed_source;
#[path = "validation_original_day_preparation.rs"]
mod original_day;
#[path = "validation_page_audit_preparation.rs"]
mod page_audit;
#[path = "validation_statistics_writes.rs"]
mod writes;

pub(super) async fn verify(
    pool: &PgPool,
    encoding: ValidationStatisticsEncoding,
    plan: Option<std::sync::Arc<ValidationStatisticsPlan>>,
) {
    let pool = pool.clone();
    // Owned async boundary keeps the existing deep fixture on the default task stack.
    tokio::spawn(async move { Case::new(&pool, encoding, plan).await.verify(&pool).await })
        .await
        .unwrap();
}

#[derive(Clone)]
struct Case {
    id: Uuid,
    owner: Uuid,
    content_hash: String,
    plan_hash: String,
    canonical_bytes: usize,
    visits: usize,
    preparation: std::sync::Arc<ValidationPreparationEncoding>,
    expected: std::sync::Arc<ValidationStatisticsEncoding>,
    body: Value,
    plan: Option<std::sync::Arc<ValidationStatisticsPlan>>,
}
impl Case {
    fn reserved(&self) -> usize {
        self.preparation.retained_bytes()
            + 6 * self.canonical_bytes
            + self.plan.as_ref().map_or(0, |p| p.retained_bytes())
    }
    async fn new(
        pool: &PgPool,
        encoding: ValidationStatisticsEncoding,
        plan: Option<std::sync::Arc<ValidationStatisticsPlan>>,
    ) -> Self {
        let body: Value = serde_json::from_str(encoding.content()).unwrap();
        let request: ValidationProtocolRequest =
            serde_json::from_value(body["catalog"]["request"].clone()).unwrap();
        let store = dx::infrastructure::facts::PgStore::for_fixtures(pool.clone());
        let reserved = encoding.retained_bytes()
            + 6 * encoding.canonical_bytes()
            + plan.as_ref().map_or(0, |p| p.retained_bytes());
        let (preparation, visits) = if body["inventory"]["parent"]["stages"][0]["work"]["coordination"]
            ["mode"]
            == "registered_run"
        {
            let source = store
                .validation_registered_sources(
                    ValidationRegisteredSourceQuery {
                        request: &request,
                        reserved_bytes: reserved,
                        previous_source_bytes: 0,
                        previous_visits: encoding.reference_visits(),
                    },
                    &|| Ok(()),
                )
                .await
                .unwrap();
            (
                ValidationPreparationEncoding::new(
                    ValidationPreparedSources::Registered(&source),
                    reserved,
                    &|| Ok(()),
                )
                .unwrap(),
                source.reference_visits(),
            )
        } else {
            let source = prepare_validation_retrospective_sources(
                &store,
                ValidationRetrospectiveSourceQuery {
                    request: &request,
                    reserved_bytes: reserved,
                    previous_source_bytes: 0,
                    previous_visits: encoding.reference_visits(),
                },
                &|| Ok(()),
            )
            .await
            .unwrap();
            (
                ValidationPreparationEncoding::new(
                    ValidationPreparedSources::Retrospective(&source),
                    reserved,
                    &|| Ok(()),
                )
                .unwrap(),
                source.reference_visits(),
            )
        };
        assert_eq!(
            serde_json::from_str::<Value>(preparation.parent_plan()).unwrap(),
            body["inventory"]["parent"]
        );
        Self {
            id: Uuid::new_v4(),
            owner: Uuid::new_v4(),
            content_hash: encoding.content_hash().into(),
            plan_hash: encoding.plan_hash().into(),
            canonical_bytes: encoding.canonical_bytes(),
            visits,
            preparation: std::sync::Arc::new(preparation),
            expected: std::sync::Arc::new(encoding),
            body,
            plan,
        }
    }
    fn sources(&self) -> &[Value] {
        self.body["inventory"]["sources"].as_array().unwrap()
    }
    fn units(&self) -> &[Value] {
        self.body["plan"]["contents"]["units"].as_array().unwrap()
    }
    async fn parent(&self, tx: &mut Transaction<'_, Postgres>) {
        super::validation_preparation_storage::insert_complete(tx, self.id, &self.preparation)
            .await
            .unwrap();
        sqlx::query("UPDATE m1_job SET state='running',generation=1,attempt_count=1,owner_token=$2,lease_until=clock_timestamp()+interval '1 hour',checkpoint=$3 WHERE id=$1")
            .bind(self.id).bind(self.owner).bind(self.sources().len() as i32).execute(&mut **tx).await.unwrap();
        sqlx::query("INSERT INTO m1_attempt(job_id,generation,owner_token) VALUES($1,1,$2)")
            .bind(self.id)
            .bind(self.owner)
            .execute(&mut **tx)
            .await
            .unwrap();
    }
    async fn plan(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        body: &Value,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO validation_statistics_plan(job_id,storage_version,content_hash,plan_hash,canonical_bytes,content,source_count,unit_count,coordination_units,source_bytes,reference_visits,workspace_peak_bytes,generation,owner_token,recorded_at) VALUES($1,'m4-validation-statistics-storage-v1',$2,$3,$4,$5,$6,$7,$8,100,$9,2097152,1,$10,'1970-01-01T00:00:00Z')")
            .bind(self.id).bind(&self.content_hash).bind(&self.plan_hash)
            .bind(self.canonical_bytes as i32).bind(body).bind(self.sources().len() as i32)
            .bind(self.units().len() as i32).bind(self.body["plan"]["coordination_units_upper_bound"].as_i64().unwrap() as i32)
            .bind(self.visits as i64).bind(self.owner).execute(&mut **tx).await?;
        Ok(())
    }
    async fn source(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        index: usize,
        body: &Value,
    ) -> Result<(), sqlx::Error> {
        let source = &body["source"];
        let published = body["kind"] == "published";
        let comparison = if published {
            Some(uuid(&source["comparison"]["job_id"]))
        } else if source["kind"] == "comparison" {
            Some(uuid(&source["job"]["id"]))
        } else {
            None
        };
        let research = if published || comparison.is_some() {
            uuid(&source["original"]["job_id"])
        } else {
            uuid(&source["job"]["id"])
        };
        let job = comparison.unwrap_or(research);
        sqlx::query("INSERT INTO validation_statistics_source(job_id,ordinal,outcome,source_job_id,research_job_id,comparison_job_id,content_hash,content) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(self.id).bind(index as i32).bind(body["kind"].as_str().unwrap()).bind(job).bind(research).bind(comparison)
            .bind(source["content_hash"].as_str().unwrap()).bind(body).execute(&mut **tx).await?;
        Ok(())
    }
    async fn insert_units(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        units: &Value,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO validation_statistics_unit(job_id,ordinal,content_hash,content) SELECT $1,(value->>'ordinal')::int,value->>'content_hash',value FROM jsonb_array_elements($2::jsonb)")
            .bind(self.id).bind(units).execute(&mut **tx).await?;
        Ok(())
    }
    async fn complete(&self, tx: &mut Transaction<'_, Postgres>) {
        self.plan(tx, &self.body).await.unwrap();
        for (i, source) in self.sources().iter().enumerate() {
            self.source(tx, i, source).await.unwrap();
        }
        self.insert_units(tx, &self.body["plan"]["contents"]["units"])
            .await
            .unwrap();
    }
    async fn receipt(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        n: usize,
        owner: Uuid,
        counters: (i64, i64, i32),
    ) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO validation_statistics_receipt(job_id,ordinal,unit_hash,result_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes,committed_at) VALUES($1,$2,$3,$3,1,$4,$5,$6,$7,'1970-01-01T00:00:00Z')")
            .bind(self.id).bind(n as i32).bind(self.units()[n]["content_hash"].as_str().unwrap()).bind(owner)
            .bind(counters.0).bind(counters.1).bind(counters.2).execute(&mut **tx).await?;
        Ok(())
    }
    async fn verify(&self, pool: &PgPool) {
        // A true commit, with only the plan, fails and removes the newly registered parent too.
        let mut missing = pool.begin().await.unwrap();
        self.parent(&mut missing).await;
        self.plan(&mut missing, &self.body).await.unwrap();
        rejected(missing.commit().await);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_job WHERE id=$1")
                .bind(self.id)
                .fetch_one(pool)
                .await
                .unwrap(),
            0
        );

        let mut tx = pool.begin().await.unwrap();
        self.parent(&mut tx).await;
        for path in [
            "/inventory/parent/content_hash",
            "/catalog/request/random_seed",
            "/catalog/inventory_hash",
            "/strata/catalog_hash",
            "/plan/strata_hash",
            "/plan/dependency_graph_hash",
            "/plan/coordination_units_upper_bound",
            "/plan/total_work_units_upper_bound",
            "/plan/retry/max_attempts",
        ] {
            let mut body = self.body.clone();
            // Existing fields only: a changed field cannot be silently ignored by this fixture.
            let value = body.pointer_mut(path).unwrap();
            *value = if value.is_number() {
                json!(1025)
            } else {
                json!("f".repeat(64))
            };
            savepoint(&mut tx).await;
            rejected(self.plan(&mut tx, &body).await);
            restore(&mut tx).await;
        }
        self.plan(&mut tx, &self.body).await.unwrap();
        // Complete source bodies and actual physical parent/source identities are required.
        for i in 0..self.sources().len() {
            let mut body = self.sources()[i].clone();
            body["source"]["scenario_id"] = json!("changed");
            savepoint(&mut tx).await;
            rejected(self.source(&mut tx, i, &body).await);
            restore(&mut tx).await;
            self.source(&mut tx, i, &self.sources()[i]).await.unwrap();
        }
        let mut omitted = self.body["plan"]["contents"]["units"].clone();
        omitted.as_array_mut().unwrap().pop();
        savepoint(&mut tx).await;
        self.insert_units(&mut tx, &omitted).await.unwrap();
        rejected(
            sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
                .execute(&mut *tx)
                .await,
        );
        restore(&mut tx).await;

        let mut changed = self.body["plan"]["contents"]["units"].clone();
        changed[0]["products"] = json!([]);
        // Some first units have no products; change a real work coordinate in that case.
        changed[0]["work"]["unexpected"] = json!(true);
        savepoint(&mut tx).await;
        self.insert_units(&mut tx, &changed).await.unwrap();
        rejected(
            sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
                .execute(&mut *tx)
                .await,
        );
        restore(&mut tx).await;

        self.insert_units(&mut tx, &self.body["plan"]["contents"]["units"])
            .await
            .unwrap();
        sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
            .execute(&mut *tx)
            .await
            .unwrap();
        // Once the deferred complete check has fired, no later transaction/statement
        // may append a new step outside this exact plan.
        let mut extra = self.units()[0].clone();
        extra["ordinal"] = json!(self.units().len());
        extra["content_hash"] = json!("f".repeat(64));
        assert!(
            self.units()
                .iter()
                .all(|u| u["content_hash"] != extra["content_hash"])
        );
        savepoint(&mut tx).await;
        rejected(self.insert_units(&mut tx, &json!([extra])).await);
        restore(&mut tx).await;
        let stored: Value =
            sqlx::query_scalar("SELECT content FROM validation_statistics_plan WHERE job_id=$1")
                .bind(self.id)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert_eq!(stored, self.body);
        let units: Value = sqlx::query_scalar("SELECT jsonb_agg(content ORDER BY ordinal) FROM validation_statistics_unit WHERE job_id=$1")
            .bind(self.id).fetch_one(&mut *tx).await.unwrap();
        assert_eq!(units, self.body["plan"]["contents"]["units"]);
        let original_parent: Value =
            sqlx::query_scalar("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
                .bind(self.id)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        let counters = (100, self.visits as i64, 2097152);
        for sql in [
            "UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1",
            "UPDATE m1_job SET checkpoint=total_units WHERE id=$1",
            "UPDATE m1_job SET generation=generation+1 WHERE id=$1",
            "UPDATE m1_job SET state='cancelled',owner_token=NULL,lease_until=NULL WHERE id=$1",
            "UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='released' WHERE job_id=$1 AND generation=1",
        ] {
            savepoint(&mut tx).await;
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(self.id)
                .execute(&mut *tx)
                .await
                .unwrap();
            rejected(self.receipt(&mut tx, 0, self.owner, counters).await);
            restore(&mut tx).await;
        }
        for (n, owner, budget) in [
            (1, self.owner, counters),
            (0, Uuid::new_v4(), counters),
            (0, self.owner, (99, counters.1, counters.2)),
            (0, self.owner, (100, counters.1 - 1, counters.2)),
            (0, self.owner, (100, counters.1, counters.2 - 1)),
            (0, self.owner, (2147483649, counters.1, counters.2)),
            (0, self.owner, (100, 268435457, counters.2)),
            (0, self.owner, (100, counters.1, 134217729)),
        ] {
            savepoint(&mut tx).await;
            rejected(self.receipt(&mut tx, n, owner, budget).await);
            restore(&mut tx).await;
        }
        self.receipt(&mut tx, 0, self.owner, counters)
            .await
            .unwrap();
        savepoint(&mut tx).await;
        rejected(self.receipt(&mut tx, 0, self.owner, counters).await);
        restore(&mut tx).await;
        let full = (2147483648, 268435456, 134217728);
        self.receipt(&mut tx, 1, self.owner, full).await.unwrap();
        savepoint(&mut tx).await;
        rejected(self.receipt(&mut tx, 2, self.owner, counters).await);
        restore(&mut tx).await;
        self.receipt(&mut tx, 2, self.owner, full).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM validation_statistics_receipt WHERE job_id=$1"
            )
            .bind(self.id)
            .fetch_one(&mut *tx)
            .await
            .unwrap(),
            3
        );
        for table in [
            "validation_statistics_plan",
            "validation_statistics_source",
            "validation_statistics_unit",
            "validation_statistics_receipt",
        ] {
            for action in ["UPDATE", "DELETE"] {
                savepoint(&mut tx).await;
                let sql = if action == "UPDATE" {
                    format!("UPDATE {table} SET job_id=job_id WHERE job_id=$1")
                } else {
                    format!("DELETE FROM {table} WHERE job_id=$1")
                };
                let e = sqlx::query(sqlx::AssertSqlSafe(sql))
                    .bind(self.id)
                    .execute(&mut *tx)
                    .await
                    .unwrap_err();
                assert_eq!(
                    e.as_database_error().unwrap().code().as_deref(),
                    Some("55000")
                );
                restore(&mut tx).await;
            }
        }
        let parent: Value = sqlx::query_scalar("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
            .bind(self.id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(
            parent, original_parent,
            "fine steps cannot change fixed parent progress or clocks"
        );
        assert!(sqlx::query_scalar::<_, bool>("SELECT p.recorded_at>=j.created_at AND NOT EXISTS(SELECT 1 FROM validation_statistics_receipt r WHERE r.job_id=p.job_id AND r.committed_at<p.recorded_at) FROM validation_statistics_plan p JOIN m1_job j ON j.id=p.job_id WHERE p.job_id=$1")
            .bind(self.id).fetch_one(&mut *tx).await.unwrap());
        tx.rollback().await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_job WHERE id=$1")
                .bind(self.id)
                .fetch_one(pool)
                .await
                .unwrap(),
            0
        );
        eprintln!(
            "statistics storage: {} actual sources / {} original units, atomic full body, owner, prefix, exact cumulative bounds and rollback passed",
            self.sources().len(),
            self.units().len()
        );
        if self.sources()[0]["kind"] == "published"
            && self.sources()[0]["source"]["original_counts"]["registered"] == 0
        {
            self.competition(pool).await;
            self.source_completion(pool).await;
            writes::persist(pool, self, false).await;
        } else {
            let first = &self.sources()[0];
            // These existing tests also inspect earlier hypothetical protocols sharing reserved
            // child intents. Keep all their rollback assertions, then persist the last protocol
            // for the physical reader: failed Research and cancelled Comparison cover both kinds
            // and terminal states without weakening the original global reservation uniqueness.
            let last_failure = first["source"]["kind"] == "research"
                && first["source"]["job"]["state"] == "failed"
                || first["source"]["kind"] == "comparison"
                    && first["source"]["job"]["state"] == "cancelled";
            if first["kind"] == "failed" && !last_failure {
                return;
            }
            let mut tx = pool.begin().await.unwrap();
            self.parent(&mut tx).await;
            tx.commit().await.unwrap();
            self.source_completion(pool).await;
            let usage = writes::persist(pool, self, true).await;
            let mut tx = pool.begin().await.unwrap();
            self.receipt(
                &mut tx,
                0,
                self.owner,
                (
                    usage.source_bytes as i64,
                    usage.reference_visits as i64,
                    usage.workspace_peak_bytes as i32,
                ),
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
        }
        super::validation_statistics_registration::verify(
            pool,
            self.id,
            &self.expected,
            self.reserved(),
            self.visits,
        )
        .await;
        if let Some(plan) = &self.plan {
            // Small originals carry the unit/failure matrix. Nonempty multi-source and
            // cross-page wiring reuse their retained full snapshots and this same helper.
            if self.sources()[0]["kind"] == "failed"
                || self.sources()[0]["source"]["original_counts"]["registered"] == 0
            {
                super::validation_dependency_preparation::verify_in_database(
                    pool,
                    self.id,
                    self.expected.clone(),
                    plan.clone(),
                    self.reserved(),
                )
                .await;
            }
            if self.sources()[0]["kind"] == "failed" {
                failed_source::verify(
                    pool,
                    self.id,
                    self.expected.clone(),
                    plan.clone(),
                    self.sources()[0]["source"].clone(),
                    self.preparation.retained_bytes() + 6 * self.canonical_bytes,
                )
                .await;
            } else if self.sources()[0]["source"]["original_counts"]["registered"] == 0 {
                failed_source::reject_success(
                    pool,
                    self.id,
                    self.expected.clone(),
                    self.reserved(),
                )
                .await;
            }
        }
        if let Some(plan) = &self.plan
            && self.sources()[0]["kind"] == "published"
        {
            original_day::verify(
                pool,
                self.id,
                self.expected.clone(),
                plan.clone(),
                self.preparation.retained_bytes() + 6 * self.canonical_bytes,
            )
            .await;
            page_audit::verify(
                pool,
                self.id,
                self.expected.clone(),
                plan.clone(),
                self.preparation.retained_bytes() + 6 * self.canonical_bytes,
            )
            .await;
            discovery::verify(
                pool,
                self.id,
                self.expected.clone(),
                plan.clone(),
                self.preparation.retained_bytes() + 6 * self.canonical_bytes,
            )
            .await;
        }
        if self.sources()[0]["kind"] == "failed"
            && self.sources()[0]["source"]["kind"] == "research"
        {
            writes::takeover(pool, self).await;
        }
    }

    async fn source_completion(&self, pool: &PgPool) {
        // Reuse the original source before its existing statistics persistence checks.
        // Only these small fixtures exercise complete-source wiring, not the error matrix.
        if let Some(plan) = &self.plan
            && self.sources().len() == 1
            && self.sources()[0]["source"]["original_counts"]["registered"]
                .as_u64()
                .is_some_and(|rows| rows <= 5)
        {
            super::validation_statistics_recovery::verify_source_completion(
                pool,
                self.id,
                self.expected.clone(),
                plan.clone(),
                self.preparation.retained_bytes() + 6 * self.canonical_bytes,
            )
            .await;
        }
    }

    async fn competition(&self, pool: &PgPool) {
        let mut parent = pool.begin().await.unwrap();
        self.parent(&mut parent).await;
        parent.commit().await.unwrap();
        for plan in [true, false] {
            let mut winner = pool.begin().await.unwrap();
            if plan {
                self.complete(&mut winner).await;
            } else {
                self.receipt(
                    &mut winner,
                    0,
                    self.owner,
                    (100, self.visits as i64, 2097152),
                )
                .await
                .unwrap();
            }
            let other = self.clone();
            let connection = pool.clone();
            let (sender, receiver) = tokio::sync::oneshot::channel();
            let waiter = tokio::spawn(async move {
                let mut tx = connection.begin().await.unwrap();
                sqlx::query("SET LOCAL lock_timeout='5s'")
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
                    .fetch_one(&mut *tx)
                    .await
                    .unwrap();
                sender.send(pid).unwrap();
                let result = if plan {
                    other.plan(&mut tx, &other.body).await
                } else {
                    other
                        .receipt(&mut tx, 0, other.owner, (100, other.visits as i64, 2097152))
                        .await
                };
                rejected(result);
                tx.rollback().await.unwrap();
            });
            let pid = receiver.await.unwrap();
            let limit = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                let waiting: bool = sqlx::query_scalar("SELECT coalesce((SELECT wait_event_type='Lock' FROM pg_stat_activity WHERE pid=$1),false)")
                    .bind(pid).fetch_one(pool).await.unwrap();
                if waiting {
                    break;
                }
                assert!(
                    !waiter.is_finished() && std::time::Instant::now() < limit,
                    "actual competing writer did not wait on the parent lock"
                );
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            winner.commit().await.unwrap();
            waiter.await.unwrap();
            if plan {
                super::validation_statistics_registration::verify(
                    pool,
                    self.id,
                    &self.expected,
                    self.reserved(),
                    self.visits,
                )
                .await;
            }
        }
        // A new transaction extends the committed prefix; it cannot reset the first budget or clock.
        let first: Value = sqlx::query_scalar(
            "SELECT to_jsonb(r) FROM validation_statistics_receipt r WHERE job_id=$1 AND ordinal=0",
        )
        .bind(self.id)
        .fetch_one(pool)
        .await
        .unwrap();
        let mut next = pool.begin().await.unwrap();
        self.receipt(
            &mut next,
            1,
            self.owner,
            (101, self.visits as i64 + 1, 2097152),
        )
        .await
        .unwrap();
        next.commit().await.unwrap();
        let kept: Value = sqlx::query_scalar(
            "SELECT to_jsonb(r) FROM validation_statistics_receipt r WHERE job_id=$1 AND ordinal=0",
        )
        .bind(self.id)
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(first, kept);
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM validation_statistics_receipt WHERE job_id=$1"
            )
            .bind(self.id)
            .fetch_one(pool)
            .await
            .unwrap(),
            2
        );
        assert!(
            sqlx::query_scalar::<_, bool>(
                "SELECT checkpoint=total_units-1 FROM m1_job WHERE id=$1"
            )
            .bind(self.id)
            .fetch_one(pool)
            .await
            .unwrap()
        );
        eprintln!(
            "statistics storage: real plan/receipt lock races and cross-transaction contiguous prefix passed; fixed parent statistics stage remains open"
        );
    }
}
fn uuid(value: &Value) -> Uuid {
    value.as_str().unwrap().parse().unwrap()
}
fn rejected<T: std::fmt::Debug>(result: Result<T, sqlx::Error>) {
    let error = result.unwrap_err();
    let code = error.as_database_error().and_then(|e| e.code()).unwrap();
    assert!(
        matches!(code.as_ref(), "23514" | "23503" | "23505"),
        "{error}"
    );
}
async fn savepoint(tx: &mut Transaction<'_, Postgres>) {
    sqlx::query("SAVEPOINT statistics_fault")
        .execute(&mut **tx)
        .await
        .unwrap();
}
async fn restore(tx: &mut Transaction<'_, Postgres>) {
    sqlx::query("ROLLBACK TO SAVEPOINT statistics_fault")
        .execute(&mut **tx)
        .await
        .unwrap();
    sqlx::query("RELEASE SAVEPOINT statistics_fault")
        .execute(&mut **tx)
        .await
        .unwrap();
}
