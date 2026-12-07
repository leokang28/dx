//! Real schema45 assertions share prepared originals; every rejected write rolls back.
use dx::application::{
    validation_dependencies::ValidationDependencySource,
    validation_input_preparation::{
        PreparedValidationInputPage, PreparedValidationInputScan, ValidationInputPreparation,
    },
    validation_input_reads::{
        ValidationInputQuery, ValidationInputReader, ValidationInputRepository,
        VerifiedValidationInputs,
    },
    validation_manifest::ValidationScenarioKind,
    validation_protocol::ValidationProtocolRequest,
    validation_registration::{ValidationRegistrationRepository, ValidationRegistrationRequest},
    validation_sources::{ValidationComparisonTemplate, ValidationSourceSelection},
};
use dx::infrastructure::facts::PgStore;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Case {
    id: Uuid,
    source: i32,
    comparison: Uuid,
    identity: Value,
    context: Value,
    count: i32,
    expected_pages: i32,
    pages: Vec<Value>,
    scan: Option<Value>,
    registered: ValidationProtocolRequest,
}
impl Case {
    pub(super) fn new(inputs: &VerifiedValidationInputs) -> Self {
        let actual = inputs.registration();
        let parent = actual.document().parent();
        let origin = inputs.original().origin();
        let original = origin.view();
        let request = &original.configuration;
        let mut registered = actual.document().request().clone();
        registered.intent_key = "synthetic-frozen-input-registered".into();
        registered.manifest.scenarios[0].evaluation = ValidationScenarioKind::Main {
            source: Box::new(ValidationSourceSelection::RegisteredRun {
                research: Box::new(inputs.original().research().request.clone()),
                research_build_fingerprint: original.original.context.build_fingerprint.clone(),
                comparison: Box::new(ValidationComparisonTemplate {
                    intent_key: request.intent_key.clone(),
                    score_threshold: request.score_threshold.clone(),
                    outcome_event: request.outcome_event.clone(),
                    rules: request.rules.clone(),
                    retry: request.retry.clone(),
                }),
                comparison_build_fingerprint: original.context.build_fingerprint.clone(),
            }),
        };
        Self {
            id: actual.job().id,
            source: inputs.source_index() as i32,
            comparison: original.context.job_id,
            identity: json!({"protocol_id":actual.job().id,"protocol_hash":parent.protocol_hash(),"parent_plan_hash":parent.content_hash(),
                "source_index":inputs.source_index(),"scenario_id":inputs.scenario_id(),"source_hash":inputs.source_hash(),"dependency_hash":inputs.dependency_hash()}),
            context: serde_json::to_value(&original.context).unwrap(),
            count: original.original.counts.registered as i32,
            expected_pages: original.plan.input_pages().len() as i32,
            pages: Vec::new(),
            scan: None,
            registered,
        }
    }
    pub(super) fn capture(&mut self, page: &PreparedValidationInputPage) {
        assert!(
            self.expected_pages <= 2,
            "bounded existing fixture required"
        );
        let body = serde_json::to_value(page).unwrap();
        assert_eq!(body["identity"], self.identity);
        self.pages.push(body);
    }
    pub(super) fn complete(&mut self, scan: &PreparedValidationInputScan) {
        let body = serde_json::to_value(scan).unwrap();
        assert_eq!(body["identity"], self.identity);
        assert_eq!(self.pages.len(), self.expected_pages as usize);
        self.scan = Some(body);
    }
    pub(super) fn retained_bytes(&self) -> usize {
        4 * serde_json::to_vec(&(
            &self.identity,
            &self.context,
            &self.pages,
            &self.scan,
            &self.registered,
        ))
        .unwrap()
        .len()
            + 32768
    }
    async fn source(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        identity: &Value,
        context: &Value,
        count: i32,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO validation_evaluation_source(job_id,source_ordinal,scenario_id,comparison_job_id,identity,comparison_context,registered_samples,expected_pages) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(self.id).bind(self.source).bind(self.identity["scenario_id"].as_str().unwrap()).bind(self.comparison)
            .bind(identity).bind(context).bind(count).bind(self.expected_pages).execute(&mut **tx).await?;
        Ok(())
    }
    async fn page(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        body: &Value,
        bytes: i32,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO validation_evaluation_page(job_id,source_ordinal,ordinal,comparison_job_id,first_sample,sample_count,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
            .bind(self.id).bind(self.source).bind(body["evaluation"]["ordinal"].as_i64().unwrap() as i32).bind(self.comparison)
            .bind(body["first_sample"].as_i64().unwrap() as i32).bind(body["evaluation"]["rows"].as_array().unwrap().len() as i32)
            .bind(body["content_hash"].as_str().unwrap()).bind(bytes).bind(body).execute(&mut **tx).await?;
        Ok(())
    }
    async fn scan(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        body: &Value,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO validation_evaluation_scan(job_id,source_ordinal,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5)")
            .bind(self.id).bind(self.source).bind(body["content_hash"].as_str().unwrap()).bind(serde_json::to_vec(body).unwrap().len() as i32)
            .bind(body).execute(&mut **tx).await?;
        Ok(())
    }
    pub(super) async fn assert_storage(self, pool: &PgPool) -> Self {
        let complete = self.scan.as_ref().unwrap();
        let mut missing = self.clone();
        missing.comparison = Uuid::nil();
        let mut tx = pool.begin().await.unwrap();
        rejected(
            missing
                .source(&mut tx, &missing.identity, &missing.context, missing.count)
                .await,
        );
        tx.rollback().await.unwrap();
        drop(missing);

        for fault in 0..7 {
            let mut tx = pool.begin().await.unwrap();
            let mut identity = self.identity.clone();
            let mut context = self.context.clone();
            let mut count = self.count;
            match fault {
                0 => identity["protocol_id"] = json!(Uuid::nil()),
                1 => identity["source_index"] = json!(15),
                2 => identity["scenario_id"] = json!("threshold"),
                3 => context["through_units"] = json!(0),
                4 => context["job_id"] = json!(Uuid::nil()),
                5 => count = 65537,
                _ => context["rule_hash"] = json!("f".repeat(64)),
            }
            rejected(self.source(&mut tx, &identity, &context, count).await);
            tx.rollback().await.unwrap();
        }
        if let Some(first) = self.pages.first() {
            // Simulate physical corruption only inside a transaction that always rolls back.
            for sql in [
                "DELETE FROM comparison_input WHERE job_id=$1 AND ordinal=0",
                "DELETE FROM comparison_prediction_batch WHERE job_id=$1 AND input_page=0",
            ] {
                let mut tx = pool.begin().await.unwrap();
                sqlx::query("SET LOCAL session_replication_role='replica'")
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                assert_eq!(
                    sqlx::query(sqlx::AssertSqlSafe(sql))
                        .bind(self.comparison)
                        .execute(&mut *tx)
                        .await
                        .unwrap()
                        .rows_affected(),
                    1
                );
                sqlx::query("SET LOCAL session_replication_role='origin'")
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                self.source(&mut tx, &self.identity, &self.context, self.count)
                    .await
                    .unwrap();
                rejected(
                    self.page(
                        &mut tx,
                        first,
                        serde_json::to_vec(first).unwrap().len() as i32,
                    )
                    .await,
                );
                tx.rollback().await.unwrap();
            }
            for fault in 0..12 {
                let mut tx = pool.begin().await.unwrap();
                self.source(&mut tx, &self.identity, &self.context, self.count)
                    .await
                    .unwrap();
                let mut body = first.clone();
                let mut bytes = serde_json::to_vec(&body).unwrap().len() as i32;
                match fault {
                    0 => body["identity"]["protocol_hash"] = json!("f".repeat(64)),
                    1 => {
                        body["evaluation"]["ordinal"] = json!(1);
                        body["first_sample"] = json!(128);
                    }
                    2 => body["evaluation"]["input_page_hash"] = json!("f".repeat(64)),
                    3 => body["evaluation"]["prediction_hash"] = json!("f".repeat(64)),
                    4 => body["evaluation"]["prediction_publication"]["generation"] = json!(999),
                    5 => {
                        body["evaluation"]["rows"][0]["model_rows"]
                            .as_array_mut()
                            .unwrap()
                            .pop();
                    }
                    6 => body["evaluation"]["rows"][0]["original"]["dependency"] = json!({}),
                    7 => body["evaluation"]["rows"][0]["selection"] = json!({}),
                    8 => body["evaluation"]["rows"][0]["policy"] = json!({}),
                    9 => bytes = 134217729,
                    10 => {
                        body["evaluation"]["prediction_publication"]["owner_token"] =
                            json!(Uuid::nil())
                    }
                    _ => {
                        body["evaluation"]["rows"].as_array_mut().unwrap().pop();
                    }
                }
                rejected(self.page(&mut tx, &body, bytes).await);
                tx.rollback().await.unwrap();
            }
            let mut tx = pool.begin().await.unwrap();
            self.source(&mut tx, &self.identity, &self.context, self.count)
                .await
                .unwrap();
            for body in self.pages.iter().take(self.pages.len() - 1) {
                self.page(
                    &mut tx,
                    body,
                    serde_json::to_vec(body).unwrap().len() as i32,
                )
                .await
                .unwrap();
            }
            rejected(self.scan(&mut tx, complete).await);
            tx.rollback().await.unwrap();
        }
        for fault in 0..5 {
            let mut tx = pool.begin().await.unwrap();
            self.source(&mut tx, &self.identity, &self.context, self.count)
                .await
                .unwrap();
            for body in &self.pages {
                self.page(
                    &mut tx,
                    body,
                    serde_json::to_vec(body).unwrap().len() as i32,
                )
                .await
                .unwrap();
            }
            let mut body = complete.clone();
            match fault {
                0 => body["scan"]["components"] = json!(self.count * 8 + 1),
                1 => body["scan"]["model_rows"] = json!(self.count * 7 + 1),
                2 => body["scan"]["original_counts"]["registered"] = json!(self.count + 1),
                3 => body["scan"]["pages"] = json!(self.expected_pages + 1),
                _ => body["identity"]["dependency_hash"] = json!("f".repeat(64)),
            }
            rejected(self.scan(&mut tx, &body).await);
            tx.rollback().await.unwrap();
        }
        let mut tx = pool.begin().await.unwrap();
        self.source(&mut tx, &self.identity, &self.context, self.count)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM validation_evaluation_scan WHERE job_id=$1"
            )
            .bind(self.id)
            .fetch_one(pool)
            .await
            .unwrap(),
            0
        );
        if let Some(first) = self.pages.first() {
            let mut winner = pool.begin().await.unwrap();
            self.page(
                &mut winner,
                first,
                serde_json::to_vec(first).unwrap().len() as i32,
            )
            .await
            .unwrap();
            let contender = self.clone();
            let other_pool = pool.clone();
            let (send, receive) = tokio::sync::oneshot::channel();
            let task = tokio::spawn(async move {
                let mut tx = other_pool.begin().await.unwrap();
                let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
                    .fetch_one(&mut *tx)
                    .await
                    .unwrap();
                send.send(pid).unwrap();
                let page = &contender.pages[0];
                let result = contender
                    .page(
                        &mut tx,
                        page,
                        serde_json::to_vec(page).unwrap().len() as i32,
                    )
                    .await;
                tx.rollback().await.unwrap();
                result
            });
            let pid = receive.await.unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND wait_event_type='Lock')").bind(pid).fetch_one(pool).await.unwrap();
                    if waiting { break; }
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            }).await.expect("concurrent page did not wait on actual source row lock");
            winner.commit().await.unwrap();
            rejected(task.await.unwrap());
        }
        for body in self.pages.iter().skip(1) {
            let mut tx = pool.begin().await.unwrap();
            self.page(
                &mut tx,
                body,
                serde_json::to_vec(body).unwrap().len() as i32,
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
        }
        Box::pin(self.commit_scan(pool, complete)).await;
        let pages:Vec<Value>=sqlx::query_scalar("SELECT content FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=$2 ORDER BY ordinal").bind(self.id).bind(self.source).fetch_all(pool).await.unwrap();
        assert_eq!(pages, self.pages);
        drop(pages);
        let scan: Value = sqlx::query_scalar(
            "SELECT content FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=$2",
        )
        .bind(self.id)
        .bind(self.source)
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(&scan, complete);
        drop(scan);
        for command in [
            "UPDATE validation_evaluation_source SET recorded_at=recorded_at WHERE job_id=$1",
            "DELETE FROM validation_evaluation_source WHERE job_id=$1",
            "UPDATE validation_evaluation_scan SET content=content WHERE job_id=$1",
            "DELETE FROM validation_evaluation_scan WHERE job_id=$1",
        ] {
            immutable_rejected(
                sqlx::query(sqlx::AssertSqlSafe(command))
                    .bind(self.id)
                    .execute(pool)
                    .await
                    .map(|_| ()),
            );
        }
        if let Some(first) = self.pages.first() {
            for command in [
                "UPDATE validation_evaluation_page SET content=content WHERE job_id=$1",
                "DELETE FROM validation_evaluation_page WHERE job_id=$1",
            ] {
                immutable_rejected(
                    sqlx::query(sqlx::AssertSqlSafe(command))
                        .bind(self.id)
                        .execute(pool)
                        .await
                        .map(|_| ()),
                );
            }
            let mut tx = pool.begin().await.unwrap();
            rejected(
                self.page(
                    &mut tx,
                    first,
                    serde_json::to_vec(first).unwrap().len() as i32,
                )
                .await,
            );
            tx.rollback().await.unwrap();
        } else {
            let fake = json!({"evaluation":{"ordinal":0,"rows":[null]},"first_sample":0,"content_hash":"f".repeat(64)});
            let mut tx = pool.begin().await.unwrap();
            rejected(self.page(&mut tx, &fake, 100).await);
            tx.rollback().await.unwrap();
        }
        eprintln!(
            "schema45: actual {} rows/{} pages saved across transactions; full source/row bodies, complete counts, rejected mutations and invalid references preserved",
            self.count, self.expected_pages
        );
        Box::pin(super::validation_input_restoration::assert_complete(
            pool,
            self.id,
            &self.pages,
            complete,
            self.retained_bytes(),
        ))
        .await;
        // This fixture already runs below several original verification futures. Give the
        // new recovery phase a fresh poll stack, moving the one original case without copies.
        let pool = pool.clone();
        tokio::spawn(async move {
            let complete = self.scan.as_ref().unwrap();
            if self.pages.is_empty() {
                Box::pin(super::validation_input_recovery_faults::assert_zero(
                    &pool,
                    self.id,
                    complete,
                    self.retained_bytes(),
                ))
                .await;
            } else {
                Box::pin(super::validation_input_recovery_faults::assert_nonempty(
                    &pool,
                    self.id,
                    &self.pages,
                    complete,
                    self.retained_bytes(),
                ))
                .await;
            }
            self
        })
        .await
        .unwrap()
    }
    async fn commit_scan(&self, pool: &PgPool, complete: &Value) {
        use dx::application::validation_input_restoration::{
            ValidationSavedInputReader, ValidationSavedInputRepository,
        };
        if self.pages.is_empty() {
            let one = super::comparison_body_queries::readonly(pool).await;
            let store = PgStore::for_fixtures(one.clone());
            let mut query = super::validation_input_restoration::query(self.id);
            query.reserved_bytes = self.retained_bytes();
            let reader = store
                .saved_validation_inputs(query, &|| Ok(()))
                .await
                .unwrap();
            assert!(!reader.saved().has_saved_scan());
            let mut tx = pool.begin().await.unwrap();
            self.scan(&mut tx, complete).await.unwrap();
            tx.commit().await.unwrap();
            // Actual later commit must not convert the old zero prefix into a complete scan.
            super::validation_input_restoration::assert_zero_partial(
                &reader,
                self.retained_bytes(),
            )
            .await;
            reader.close().await.unwrap();
            one.close().await;
        } else {
            let mut tx = pool.begin().await.unwrap();
            self.scan(&mut tx, complete).await.unwrap();
            tx.commit().await.unwrap();
        }
    }
    pub(super) async fn assert_registered_empty(&self, pool: &PgPool) {
        if self.expected_pages != 0 {
            return;
        }
        let store = PgStore::for_fixtures(pool.clone());
        let parent = store
            .create_validation_job(
                ValidationRegistrationRequest {
                    request: &self.registered,
                    reserved_bytes: self.retained_bytes(),
                    previous_source_bytes: 0,
                    previous_visits: 0,
                },
                &|| Ok(()),
            )
            .await
            .unwrap();
        let context = serde_json::from_value(self.context.clone()).unwrap();
        let reader = store
            .validation_inputs(
                ValidationInputQuery {
                    protocol_id: parent.job().id,
                    scenario_id: self.identity["scenario_id"].as_str().unwrap(),
                    comparison: &context,
                    reserved_bytes: self.retained_bytes() + parent.retained_bytes(),
                    previous_source_bytes: 0,
                    previous_visits: 0,
                    timeout_seconds: 300,
                },
                &|| Ok(()),
            )
            .await
            .unwrap();
        let mut registered = Self::new(reader.inputs());
        {
            let source = reader
                .inputs()
                .source(self.retained_bytes() + parent.retained_bytes(), &|| {
                    reader.check()
                })
                .unwrap();
            let deps = ValidationDependencySource::bind(
                &source,
                reader.inputs().original().research(),
                0,
                &|| reader.check(),
            )
            .unwrap();
            let prepared = ValidationInputPreparation::new(
                reader.inputs(),
                &source,
                &deps,
                registered.retained_bytes(),
                &|| reader.check(),
            )
            .unwrap();
            registered.complete(
                &prepared
                    .finish(registered.retained_bytes(), &|| reader.check())
                    .unwrap(),
            );
        }
        reader.close().await.unwrap();
        registered.assert_storage(pool).await;
    }
}
fn immutable_rejected(result: Result<(), sqlx::Error>) {
    let error = result.expect_err("immutable storage fact changed");
    assert_eq!(
        error.as_database_error().and_then(|e| e.code()).as_deref(),
        Some("55000"),
        "unexpected immutable guard failure {error}"
    );
}
fn rejected(result: Result<(), sqlx::Error>) {
    let error = result.expect_err("invalid storage fact accepted");
    let code = error
        .as_database_error()
        .and_then(|e| e.code())
        .map(|c| c.into_owned())
        .unwrap();
    assert!(
        matches!(code.as_str(), "23514" | "23503" | "23505" | "P0002"),
        "unexpected SQL failure {error}"
    );
}
