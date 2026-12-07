//! PostgreSQL persistence for Lightweight M4 Research Experiments & Incremental Holdout Exposure Ledger.
//! Direct-read content-addressed artifacts: verifies `content_hash` on read without recomputing models.
use super::facts::PgStore;
use crate::{
    application::{
        error::{AppError, Result},
        m4_research::{ExperimentListItem, M4Repository},
    },
    domain::{
        error::DomainError,
        m4_models::ModelKind,
        m4_splits::{AssignedSample, BaselineId, SplitKind, TargetKindM4},
        m4_validation::{
            BaselineFitStatus, BaselineResult, ExperimentRunRequest, ExperimentStatus,
            ReleaseGateStatus, ResearchExperimentArtifact, execute_experiment,
        },
        time::Mode,
    },
};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use sqlx::Row;
use uuid::Uuid;

fn decode_json<T: DeserializeOwned>(value: serde_json::Value, field: &str) -> Result<T> {
    serde_json::from_value(value).map_err(|_| {
        DomainError::new("invariant_violation", field, "stored M4 JSON decode failed").into()
    })
}

fn mode_to_str(mode: Mode) -> &'static str {
    match mode {
        Mode::StrictLive => "strict_live",
        Mode::HistoricalPublic => "historical_public",
        Mode::Exploratory => "exploratory",
    }
}

fn str_to_mode(value: &str) -> Result<Mode> {
    match value {
        "strict_live" => Ok(Mode::StrictLive),
        "historical_public" => Ok(Mode::HistoricalPublic),
        "exploratory" => Ok(Mode::Exploratory),
        _ => Err(DomainError::invalid("mode", "unknown mode").into()),
    }
}

fn parse_model_kind(value: &str) -> Result<ModelKind> {
    match value {
        "constant" => Ok(ModelKind::Constant),
        "l2_logistic" => Ok(ModelKind::L2Logistic),
        "l2_ridge" => Ok(ModelKind::L2Ridge),
        _ => Err(DomainError::invalid("model_kind", "unknown model_kind").into()),
    }
}

impl M4Repository for PgStore {
    async fn run_research_experiment(
        &self,
        req: &ExperimentRunRequest,
    ) -> Result<ResearchExperimentArtifact> {
        req.validate()?;
        if let Some(existing_id) =
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM research_experiment WHERE intent_key=$1")
                .bind(&req.intent_key)
                .fetch_optional(&self.pool)
                .await?
        {
            return self.get_research_experiment(existing_id).await;
        }

        // Incremental holdout exposure lookup BEFORE sealing: counts how many Test keys were already exposed.
        let test_keys: Vec<String> = req
            .samples
            .iter()
            .filter(|s| s.as_of > req.protocol.cal_end)
            .map(|s| s.observation_key.clone())
            .collect();
        let mut prior_exposures = 0usize;
        for t in &req.protocol.targets {
            prior_exposures += self.holdout_exposure_count(&t.key, &test_keys).await?;
        }

        let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&self.pool)
            .await?;
        let artifact = execute_experiment(req, prior_exposures, now)?;

        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO research_experiment(
                id, job_id, intent_key, name, mode, rule_version, protocol,
                status, release_gate_status, summary, content_hash, sealed, created_at, finished_at
             ) VALUES($1,NULL,$2,$3,$4,$5,$6,$7,$8,$9,$10,true,$11,$12)",
        )
        .bind(artifact.id)
        .bind(&artifact.intent_key)
        .bind(&artifact.name)
        .bind(mode_to_str(artifact.mode))
        .bind(&artifact.rule_version)
        .bind(serde_json::to_value(&artifact.protocol).unwrap())
        .bind(artifact.status.as_str())
        .bind(artifact.release_gate_status.as_str())
        .bind(&artifact.summary)
        .bind(&artifact.content_hash)
        .bind(artifact.created_at)
        .bind(artifact.finished_at)
        .execute(&mut *tx)
        .await?;

        for chunk in artifact.samples.chunks(1000) {
            let ordinals: Vec<i32> = chunk.iter().map(|s| s.ordinal as i32).collect();
            let obs_keys: Vec<&str> = chunk.iter().map(|s| s.observation_key.as_str()).collect();
            let splits: Vec<&str> = chunk.iter().map(|s| s.split.as_str()).collect();
            let as_ofs: Vec<DateTime<Utc>> = chunk.iter().map(|s| s.as_of).collect();
            let outcome_ats: Vec<Option<DateTime<Utc>>> =
                chunk.iter().map(|s| s.outcome_available_at).collect();
            let episode_ids: Vec<&str> = chunk.iter().map(|s| s.episode_id.as_str()).collect();
            let dep_ids: Vec<&str> = chunk
                .iter()
                .map(|s| s.dependency_group_id.as_str())
                .collect();
            let eligibles: Vec<bool> = chunk.iter().map(|s| s.research_eligible).collect();
            let features: Vec<serde_json::Value> = chunk
                .iter()
                .map(|s| serde_json::to_value(&s.features).unwrap())
                .collect();
            let targets: Vec<serde_json::Value> = chunk
                .iter()
                .map(|s| serde_json::to_value(&s.targets).unwrap())
                .collect();
            let reasons: Vec<Option<&str>> = chunk
                .iter()
                .map(|s| s.exclusion_reason.as_deref())
                .collect();

            sqlx::query(
                "INSERT INTO research_sample(
                    experiment_id, ordinal, observation_key, split, as_of, outcome_available_at,
                    episode_id, dependency_group_id, research_eligible, features, targets, exclusion_reason
                 )
                 SELECT $1, * FROM UNNEST(
                    $2::int4[], $3::text[], $4::text[], $5::timestamptz[], $6::timestamptz[],
                    $7::text[], $8::text[], $9::bool[], $10::jsonb[], $11::jsonb[], $12::text[]
                 )",
            )
            .bind(artifact.id)
            .bind(&ordinals)
            .bind(&obs_keys)
            .bind(&splits)
            .bind(&as_ofs)
            .bind(&outcome_ats)
            .bind(&episode_ids)
            .bind(&dep_ids)
            .bind(&eligibles)
            .bind(&features)
            .bind(&targets)
            .bind(&reasons)
            .execute(&mut *tx)
            .await?;
        }

        for b in &artifact.baselines {
            sqlx::query(
                "INSERT INTO research_baseline_result(
                    experiment_id, baseline, target_key, model_kind, status, selected_lambda,
                    scaler, model_weights, calibration, metrics, bootstrap, paired_tests,
                    sensitivity, predictions, content_hash
                 ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)",
            )
            .bind(artifact.id)
            .bind(b.baseline.as_str())
            .bind(&b.target_key)
            .bind(b.model_kind.as_str())
            .bind(b.status.as_str())
            .bind(b.selected_lambda)
            .bind(
                b.scaler
                    .as_ref()
                    .map(|v| serde_json::to_value(v).unwrap())
                    .unwrap_or_else(|| serde_json::json!({})),
            )
            .bind(
                b.model
                    .as_ref()
                    .map(|v| serde_json::to_value(v).unwrap())
                    .unwrap_or_else(|| serde_json::json!({})),
            )
            .bind(
                b.calibration
                    .as_ref()
                    .map(|v| serde_json::to_value(v).unwrap())
                    .unwrap_or_else(|| serde_json::json!({})),
            )
            .bind(&b.metrics)
            .bind(
                b.bootstrap
                    .as_ref()
                    .map(|v| serde_json::to_value(v).unwrap())
                    .unwrap_or_else(|| serde_json::json!({})),
            )
            .bind(
                b.paired_tests
                    .as_ref()
                    .map(|v| serde_json::to_value(v).unwrap())
                    .unwrap_or_else(|| serde_json::json!({})),
            )
            .bind(&b.sensitivity)
            .bind(serde_json::to_value(&b.predictions).unwrap())
            .bind(&b.content_hash)
            .execute(&mut *tx)
            .await?;

            // Append every evaluated Test observation to the immutable holdout_exposure ledger!
            if b.status == BaselineFitStatus::Fitted {
                for chunk in b.predictions.chunks(1000) {
                    let ids: Vec<Uuid> = (0..chunk.len()).map(|_| Uuid::new_v4()).collect();
                    let obs_keys: Vec<&str> =
                        chunk.iter().map(|p| p.observation_key.as_str()).collect();
                    let as_ofs: Vec<DateTime<Utc>> = chunk.iter().map(|p| p.as_of).collect();
                    sqlx::query(
                        "INSERT INTO holdout_exposure(
                            id, experiment_id, target_key, observation_key, as_of
                         )
                         SELECT u.id, $1, $2, u.obs_key, u.as_of
                         FROM UNNEST($3::uuid[], $4::text[], $5::timestamptz[])
                           AS u(id, obs_key, as_of)
                         ON CONFLICT (experiment_id, target_key, observation_key) DO NOTHING",
                    )
                    .bind(artifact.id)
                    .bind(&b.target_key)
                    .bind(&ids)
                    .bind(&obs_keys)
                    .bind(&as_ofs)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }

        tx.commit().await?;
        Ok(artifact)
    }

    async fn list_research_experiments(&self, limit: usize) -> Result<Vec<ExperimentListItem>> {
        let cap = limit.clamp(1, 200) as i64;
        let rows = sqlx::query(
            "SELECT id, intent_key, name, mode, rule_version, status, release_gate_status,
                    summary, content_hash, sealed, created_at, finished_at
             FROM research_experiment
             ORDER BY created_at DESC, id
             LIMIT $1",
        )
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            items.push(ExperimentListItem {
                id: row.try_get("id")?,
                intent_key: row.try_get("intent_key")?,
                name: row.try_get("name")?,
                mode: str_to_mode(&row.try_get::<String, _>("mode")?)?,
                rule_version: row.try_get("rule_version")?,
                status: ExperimentStatus::parse(&row.try_get::<String, _>("status")?)?,
                release_gate_status: ReleaseGateStatus::parse(
                    &row.try_get::<String, _>("release_gate_status")?,
                )?,
                summary: row.try_get("summary")?,
                content_hash: row.try_get("content_hash")?,
                sealed: row.try_get("sealed")?,
                created_at: row.try_get("created_at")?,
                finished_at: row.try_get("finished_at")?,
            });
        }
        Ok(items)
    }

    async fn get_research_experiment(&self, id: Uuid) -> Result<ResearchExperimentArtifact> {
        let exp_row = sqlx::query("SELECT * FROM research_experiment WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?;

        let protocol: crate::domain::m4_splits::SplitProtocol =
            decode_json(exp_row.try_get("protocol")?, "protocol")?;
        let target_kinds: std::collections::BTreeMap<String, TargetKindM4> = protocol
            .targets
            .iter()
            .map(|t| (t.key.clone(), t.kind))
            .collect();

        let sample_rows =
            sqlx::query("SELECT * FROM research_sample WHERE experiment_id=$1 ORDER BY ordinal")
                .bind(id)
                .fetch_all(&self.pool)
                .await?;
        let mut samples = Vec::with_capacity(sample_rows.len());
        for row in sample_rows {
            samples.push(AssignedSample {
                ordinal: row.try_get::<i32, _>("ordinal")? as usize,
                observation_key: row.try_get("observation_key")?,
                split: SplitKind::parse(&row.try_get::<String, _>("split")?)?,
                as_of: row.try_get("as_of")?,
                outcome_available_at: row.try_get("outcome_available_at")?,
                episode_id: row.try_get("episode_id")?,
                dependency_group_id: row.try_get("dependency_group_id")?,
                research_eligible: row.try_get("research_eligible")?,
                features: decode_json(row.try_get("features")?, "features")?,
                targets: decode_json(row.try_get("targets")?, "targets")?,
                regime_tag: None,
                exclusion_reason: row.try_get("exclusion_reason")?,
            });
        }

        let base_rows = sqlx::query(
            "SELECT * FROM research_baseline_result
             WHERE experiment_id=$1
             ORDER BY target_key, baseline",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let mut baselines = Vec::with_capacity(base_rows.len());
        for row in base_rows {
            let target_key: String = row.try_get("target_key")?;
            let scaler_val: serde_json::Value = row.try_get("scaler")?;
            let model_val: serde_json::Value = row.try_get("model_weights")?;
            let cal_val: serde_json::Value = row.try_get("calibration")?;
            let boot_val: serde_json::Value = row.try_get("bootstrap")?;
            let paired_val: serde_json::Value = row.try_get("paired_tests")?;
            let non_empty_obj =
                |v: &serde_json::Value| v.as_object().is_some_and(|m| !m.is_empty());
            baselines.push(BaselineResult {
                baseline: BaselineId::parse(&row.try_get::<String, _>("baseline")?)?,
                target_kind: target_kinds
                    .get(&target_key)
                    .copied()
                    .unwrap_or(TargetKindM4::Binary),
                target_key,
                model_kind: parse_model_kind(&row.try_get::<String, _>("model_kind")?)?,
                status: BaselineFitStatus::parse(&row.try_get::<String, _>("status")?)?,
                selected_lambda: row.try_get("selected_lambda")?,
                scaler: if non_empty_obj(&scaler_val) {
                    Some(decode_json(scaler_val, "scaler")?)
                } else {
                    None
                },
                model: if non_empty_obj(&model_val) {
                    Some(decode_json(model_val, "model_weights")?)
                } else {
                    None
                },
                calibration: if non_empty_obj(&cal_val) {
                    Some(decode_json(cal_val, "calibration")?)
                } else {
                    None
                },
                metrics: row.try_get("metrics")?,
                bootstrap: if non_empty_obj(&boot_val) {
                    Some(decode_json(boot_val, "bootstrap")?)
                } else {
                    None
                },
                paired_tests: if non_empty_obj(&paired_val) {
                    Some(decode_json(paired_val, "paired_tests")?)
                } else {
                    None
                },
                sensitivity: row.try_get("sensitivity")?,
                predictions: decode_json(row.try_get("predictions")?, "predictions")?,
                content_hash: row.try_get("content_hash")?,
            });
        }
        // Restore canonical protocol target order so compute_hash() matches exactly.
        let target_order: std::collections::BTreeMap<&str, usize> = protocol
            .targets
            .iter()
            .enumerate()
            .map(|(i, t)| (t.key.as_str(), i))
            .collect();
        baselines.sort_by_key(|b| {
            (
                target_order
                    .get(b.target_key.as_str())
                    .copied()
                    .unwrap_or(usize::MAX),
                b.baseline,
            )
        });

        let summary: serde_json::Value = exp_row.try_get("summary")?;
        let prior_holdout_exposures =
            summary["prior_holdout_exposures"].as_u64().unwrap_or(0) as usize;
        let created_at: DateTime<Utc> = exp_row.try_get("created_at")?;
        let finished_at: DateTime<Utc> = exp_row
            .try_get::<Option<DateTime<Utc>>, _>("finished_at")?
            .unwrap_or(created_at);
        let artifact = ResearchExperimentArtifact {
            id,
            intent_key: exp_row.try_get("intent_key")?,
            name: exp_row.try_get("name")?,
            mode: str_to_mode(&exp_row.try_get::<String, _>("mode")?)?,
            rule_version: exp_row.try_get("rule_version")?,
            protocol,
            status: ExperimentStatus::parse(&exp_row.try_get::<String, _>("status")?)?,
            release_gate_status: ReleaseGateStatus::parse(
                &exp_row.try_get::<String, _>("release_gate_status")?,
            )?,
            summary,
            samples,
            baselines,
            prior_holdout_exposures,
            content_hash: exp_row
                .try_get::<Option<String>, _>("content_hash")?
                .unwrap_or_default(),
            created_at,
            finished_at,
        };
        // Direct read-path content_hash verification — zero model recomputation!
        artifact.verify_hash()?;
        Ok(artifact)
    }

    async fn holdout_exposure_count(
        &self,
        target_key: &str,
        observation_keys: &[String],
    ) -> Result<usize> {
        if observation_keys.is_empty() {
            return Ok(0);
        }
        let count: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT observation_key)
             FROM holdout_exposure
             WHERE target_key=$1 AND observation_key=ANY($2)",
        )
        .bind(target_key)
        .bind(observation_keys)
        .fetch_one(&self.pool)
        .await?;
        Ok(count as usize)
    }
}
