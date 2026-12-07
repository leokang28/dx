//! PostgreSQL implementation of M5 Post-Close Daily Snapshots, Structured Hypotheses,
//! Post-Close Change Alerts, and Shadow/Replay Parity Observations.
use super::facts::PgStore;
use crate::{
    application::{
        error::{AppError, Result},
        m5_pipeline::*,
    },
    domain::{
        episode_contract::EpisodeSnapshot,
        error::DomainError,
        m5_changes::{ChangeEntityKind, ChangeKind, PostCloseChange, Severity, diff_snapshots},
        m5_hypothesis::{
            CreateHypothesisRequest, EvalStatus, HYPOTHESIS_RULE_VERSION, Hypothesis,
            HypothesisEvaluation, HypothesisStatus, TargetKind, UpdateHypothesisRequest,
            evaluate_hypothesis,
        },
        m5_snapshot::{
            DailySnapshot, DataQuality, MarketSummary, ParityStatus, PublishSnapshotRequest,
            SecurityAttributionEntry, SecurityPriceSnapshot, SecurityThemeLink, ShadowObservation,
            SnapshotStatus, ThemeSummaryEntry, UNVALIDATED_DISCLOSURE, compare_snapshots,
        },
        market_features::SecurityFeature,
        state_rules::StateMetric,
        state_tracking::StateSnapshot,
        theme_evidence::ThemeOrigin,
        theme_result::ThemeObservation,
        time::{Mode, validate_timestamp},
    },
};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde::de::DeserializeOwned;
use sqlx::{Postgres, Row, Transaction, postgres::PgRow};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

fn decode_json<T: DeserializeOwned>(value: serde_json::Value, field: &str) -> Result<T> {
    serde_json::from_value(value).map_err(|_| {
        DomainError::new("invariant_violation", field, "stored JSON decode failed").into()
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

fn default_post_close_as_of(trade_date: NaiveDate) -> DateTime<Utc> {
    chrono_tz::Asia::Shanghai
        .from_local_datetime(
            &trade_date
                .and_hms_opt(16, 0, 0)
                .expect("valid post-close time"),
        )
        .single()
        .expect("modern Shanghai date")
        .with_timezone(&Utc)
}

fn decode_snapshot_row(row: &PgRow) -> Result<DailySnapshot> {
    let snap = DailySnapshot {
        id: row.try_get("id")?,
        trade_date: row.try_get("trade_date")?,
        as_of: row.try_get("as_of")?,
        mode: str_to_mode(&row.try_get::<String, _>("mode")?)?,
        snapshot_version: row.try_get("snapshot_version")?,
        status: SnapshotStatus::parse(&row.try_get::<String, _>("status")?)?,
        data_quality: DataQuality::parse(&row.try_get::<String, _>("data_quality")?)?,
        pipeline_job_id: row.try_get("pipeline_job_id")?,
        input_manifest_id: row.try_get("input_manifest_id")?,
        report_id: row.try_get("report_id")?,
        evidence_run_id: row.try_get("evidence_run_id")?,
        episode_run_id: row.try_get("episode_run_id")?,
        state_run_ids: row.try_get("state_run_ids")?,
        outcome_run_ids: row.try_get("outcome_run_ids")?,
        market_summary: decode_json(row.try_get("market_summary")?, "market_summary")?,
        themes_summary: decode_json(row.try_get("themes_summary")?, "themes_summary")?,
        explanations_cache: decode_json(row.try_get("explanations_cache")?, "explanations_cache")?,
        roles_cache: decode_json(row.try_get("roles_cache")?, "roles_cache")?,
        quality_notes: decode_json(row.try_get("quality_notes")?, "quality_notes")?,
        content_hash: row.try_get("content_hash")?,
        sealed: row.try_get("sealed")?,
        published_at: row.try_get("published_at")?,
    };
    snap.verify_hash()?;
    Ok(snap)
}

fn decode_hypothesis_row(row: &PgRow) -> Result<Hypothesis> {
    Ok(Hypothesis {
        id: row.try_get("id")?,
        title: row.try_get("title")?,
        target_kind: TargetKind::parse(&row.try_get::<String, _>("target_kind")?)?,
        target_id: row.try_get("target_id")?,
        created_as_of: row.try_get("created_as_of")?,
        evidence_ids: decode_json(row.try_get("evidence_ids")?, "evidence_ids")?,
        condition_tree: decode_json(row.try_get("condition_tree")?, "condition_tree")?,
        invalidation_rule: decode_json(row.try_get("invalidation_rule")?, "invalidation_rule")?,
        price_risk_boundary: row
            .try_get::<Option<serde_json::Value>, _>("price_risk_boundary")?
            .map(|v| decode_json(v, "price_risk_boundary"))
            .transpose()?,
        expires_at: row.try_get("expires_at")?,
        rule_version: row.try_get("rule_version")?,
        status: HypothesisStatus::parse(&row.try_get::<String, _>("status")?)?,
        notes: row.try_get("notes")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn decode_eval_row(row: &PgRow) -> Result<HypothesisEvaluation> {
    Ok(HypothesisEvaluation {
        id: row.try_get("id")?,
        hypothesis_id: row.try_get("hypothesis_id")?,
        snapshot_id: row.try_get("snapshot_id")?,
        evaluated_as_of: row.try_get("evaluated_as_of")?,
        status: EvalStatus::parse(&row.try_get::<String, _>("status")?)?,
        previous_status: HypothesisStatus::parse(&row.try_get::<String, _>("previous_status")?)?,
        metric_values: decode_json(row.try_get("metric_values")?, "metric_values")?,
        missing_fields: decode_json(row.try_get("missing_fields")?, "missing_fields")?,
        price_risk_triggered: row.try_get("price_risk_triggered")?,
        explanation: row.try_get("explanation")?,
        evaluated_at: row.try_get("evaluated_at")?,
    })
}

fn decode_change_row(row: &PgRow) -> Result<PostCloseChange> {
    Ok(PostCloseChange {
        id: row.try_get("id")?,
        snapshot_id: row.try_get("snapshot_id")?,
        previous_snapshot_id: row.try_get("previous_snapshot_id")?,
        trade_date: row.try_get("trade_date")?,
        change_kind: ChangeKind::parse(&row.try_get::<String, _>("change_kind")?)?,
        entity_kind: ChangeEntityKind::parse(&row.try_get::<String, _>("entity_kind")?)?,
        entity_id: row.try_get("entity_id")?,
        severity: Severity::parse(&row.try_get::<String, _>("severity")?)?,
        dedup_key: row.try_get("dedup_key")?,
        title: row.try_get("title")?,
        detail: row.try_get("detail")?,
        created_at: row.try_get("created_at")?,
    })
}

fn decode_shadow_row(row: &PgRow) -> Result<ShadowObservation> {
    Ok(ShadowObservation {
        id: row.try_get("id")?,
        trade_date: row.try_get("trade_date")?,
        snapshot_id: row.try_get("snapshot_id")?,
        replay_snapshot_id: row.try_get("replay_snapshot_id")?,
        parity_status: ParityStatus::parse(&row.try_get::<String, _>("parity_status")?)?,
        diff_summary: row.try_get("diff_summary")?,
        matured_outcomes_checked: row.try_get("matured_outcomes_checked")?,
        notes: row.try_get("notes")?,
        recorded_at: row.try_get("recorded_at")?,
    })
}

fn origin_kind_label(origin: &ThemeOrigin) -> &'static str {
    match origin {
        ThemeOrigin::NewsEvent { .. } => "news_event",
        ThemeOrigin::MarketGroup { .. } => "market_group",
        ThemeOrigin::BusinessTarget { .. } => "business_target",
    }
}

fn observation_label(obs: &ThemeObservation) -> String {
    match obs {
        ThemeObservation::News { observation, .. } => observation.description.clone(),
        ThemeObservation::Group { observation, .. } => observation
            .name
            .clone()
            .unwrap_or_else(|| "未命名交易群体".into()),
        ThemeObservation::Business { link } => match &link.origin {
            ThemeOrigin::BusinessTarget { namespace, target } => format!("{namespace}:{target}"),
            _ => "业务标的".into(),
        },
    }
}

async fn persist_evaluations_and_changes(
    tx: &mut Transaction<'_, Postgres>,
    prev_snapshot: Option<&DailySnapshot>,
    snapshot: &DailySnapshot,
) -> Result<(Vec<HypothesisEvaluation>, Vec<PostCloseChange>)> {
    let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut **tx)
        .await?;
    let hyp_rows = sqlx::query(
        "SELECT * FROM hypothesis
         WHERE status NOT IN ('archived') AND created_as_of <= $1
         ORDER BY created_at, id",
    )
    .bind(snapshot.as_of)
    .fetch_all(&mut **tx)
    .await?;

    let mut evaluations = Vec::with_capacity(hyp_rows.len());
    for row in &hyp_rows {
        let hyp = decode_hypothesis_row(row)?;
        let eval = evaluate_hypothesis(&hyp, snapshot, now);
        let inserted = sqlx::query(
            "INSERT INTO hypothesis_evaluation(
                id, hypothesis_id, snapshot_id, evaluated_as_of, status, previous_status,
                metric_values, missing_fields, price_risk_triggered, explanation, evaluated_at
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
             ON CONFLICT (hypothesis_id, snapshot_id) DO NOTHING
             RETURNING *",
        )
        .bind(eval.id)
        .bind(eval.hypothesis_id)
        .bind(eval.snapshot_id)
        .bind(eval.evaluated_as_of)
        .bind(eval.status.as_str())
        .bind(eval.previous_status.as_str())
        .bind(serde_json::to_value(&eval.metric_values).unwrap())
        .bind(serde_json::to_value(&eval.missing_fields).unwrap())
        .bind(eval.price_risk_triggered)
        .bind(&eval.explanation)
        .bind(eval.evaluated_at)
        .fetch_optional(&mut **tx)
        .await?;
        let saved = match inserted {
            Some(r) => decode_eval_row(&r)?,
            None => {
                let existing = sqlx::query(
                    "SELECT * FROM hypothesis_evaluation WHERE hypothesis_id=$1 AND snapshot_id=$2",
                )
                .bind(eval.hypothesis_id)
                .bind(eval.snapshot_id)
                .fetch_one(&mut **tx)
                .await?;
                decode_eval_row(&existing)?
            }
        };
        let next_status = saved.status.to_hypothesis_status();
        sqlx::query("UPDATE hypothesis SET status=$2, updated_at=$3 WHERE id=$1")
            .bind(hyp.id)
            .bind(next_status.as_str())
            .bind(now)
            .execute(&mut **tx)
            .await?;
        evaluations.push(saved);
    }

    let candidate_changes = diff_snapshots(prev_snapshot, snapshot, &evaluations, now)?;
    let mut persisted_changes = Vec::with_capacity(candidate_changes.len());
    for change in candidate_changes {
        let row = sqlx::query(
            "INSERT INTO post_close_change(
                id, snapshot_id, previous_snapshot_id, trade_date, change_kind,
                entity_kind, entity_id, severity, dedup_key, title, detail, created_at
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
             ON CONFLICT (dedup_key) DO NOTHING
             RETURNING *",
        )
        .bind(change.id)
        .bind(change.snapshot_id)
        .bind(change.previous_snapshot_id)
        .bind(change.trade_date)
        .bind(change.change_kind.as_str())
        .bind(change.entity_kind.as_str())
        .bind(&change.entity_id)
        .bind(change.severity.as_str())
        .bind(&change.dedup_key)
        .bind(&change.title)
        .bind(&change.detail)
        .bind(change.created_at)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(r) = row {
            persisted_changes.push(decode_change_row(&r)?);
        }
    }
    Ok((evaluations, persisted_changes))
}

impl M5Repository for PgStore {
    async fn publish_daily_snapshot(
        &self,
        req: &PublishSnapshotRequest,
    ) -> Result<PublishSnapshotResult> {
        let mode_str = mode_to_str(req.mode);
        let mut quality_notes = Vec::new();

        // 1. Resolve sealed M1 candidate_report (explicit or latest for trade_date + mode).
        let report_row = if let Some(rid) = req.report_id {
            sqlx::query(
                "SELECT id, input_manifest_id, news_run_id, market_run_id, as_of, expected_news
                 FROM candidate_report WHERE id=$1 AND sealed",
            )
            .bind(rid)
            .fetch_optional(&self.pool)
            .await?
        } else {
            sqlx::query(
                "SELECT id, input_manifest_id, news_run_id, market_run_id, as_of, expected_news
                 FROM candidate_report
                 WHERE session_date=$1 AND mode=$2 AND sealed
                 ORDER BY as_of DESC, created_at DESC LIMIT 1",
            )
            .bind(req.trade_date)
            .bind(mode_str)
            .fetch_optional(&self.pool)
            .await?
        };

        let (report_id, input_manifest_id, news_run_id, market_run_id, report_as_of, news_count) =
            if let Some(row) = report_row {
                (
                    Some(row.try_get::<Uuid, _>("id")?),
                    Some(row.try_get::<Uuid, _>("input_manifest_id")?),
                    Some(row.try_get::<Uuid, _>("news_run_id")?),
                    Some(row.try_get::<Uuid, _>("market_run_id")?),
                    Some(row.try_get::<DateTime<Utc>, _>("as_of")?),
                    row.try_get::<i32, _>("expected_news")? as usize,
                )
            } else {
                quality_notes.push("missing_sealed_candidate_report".into());
                (None, None, None, None, None, 0)
            };

        let as_of = req
            .as_of
            .or(report_as_of)
            .unwrap_or_else(|| default_post_close_as_of(req.trade_date));
        validate_timestamp(as_of, "as_of")?;

        // 2. Load market security prices & anomaly counts directly from sealed daily_security_feature.
        let mut security_prices: BTreeMap<String, SecurityPriceSnapshot> = BTreeMap::new();
        let mut anomaly_security_count = 0usize;
        let mut candidate_group_count = 0usize;
        if let Some(mrun_id) = market_run_id {
            let feat_rows = sqlx::query(
                "SELECT security_id, activity_status, residual_status, content
                 FROM daily_security_feature WHERE run_id=$1 ORDER BY security_id",
            )
            .bind(mrun_id)
            .fetch_all(&self.pool)
            .await?;
            for row in feat_rows {
                let sec_id: String = row.try_get("security_id")?;
                let act: String = row.try_get("activity_status")?;
                let res: String = row.try_get("residual_status")?;
                if act == "anomaly" || res == "anomaly" {
                    anomaly_security_count += 1;
                }
                let feat: SecurityFeature = decode_json(row.try_get("content")?, "feature")?;
                security_prices.insert(
                    sec_id.clone(),
                    SecurityPriceSnapshot {
                        security_id: sec_id,
                        raw_close: feat
                            .price_context
                            .current
                            .as_ref()
                            .map(|p| p.raw_close.clone()),
                        adjusted_change: feat.price_return.adjusted_change.clone(),
                        amount_cny: feat.activity.current_amount.clone(),
                        activity_status: act,
                        residual_status: res,
                    },
                );
            }
            let groups: i64 =
                sqlx::query_scalar("SELECT count(*) FROM candidate_group WHERE run_id=$1")
                    .bind(mrun_id)
                    .fetch_one(&self.pool)
                    .await?;
            candidate_group_count = groups as usize;
        }
        let _ = news_run_id;

        // 3. Resolve sealed M2 theme_evidence_run.
        let evidence_run_id = if let Some(eid) = req.evidence_run_id {
            let ok: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM theme_evidence_run WHERE id=$1 AND sealed)",
            )
            .bind(eid)
            .fetch_one(&self.pool)
            .await?;
            if ok { Some(eid) } else { None }
        } else if let Some(rid) = report_id {
            sqlx::query_scalar(
                "SELECT id FROM theme_evidence_run
                 WHERE report_id=$1 AND sealed
                 ORDER BY created_at DESC LIMIT 1",
            )
            .bind(rid)
            .fetch_optional(&self.pool)
            .await?
        } else {
            None
        };
        if evidence_run_id.is_none() {
            quality_notes.push("missing_sealed_theme_evidence".into());
        }

        // Load labels & discovered links from theme_observation / theme_link if present.
        let mut theme_labels: BTreeMap<String, (String, String)> = BTreeMap::new();
        let mut theme_discovered: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        if let Some(ev_id) = evidence_run_id {
            let obs_rows = sqlx::query(
                "SELECT theme_id, content FROM theme_observation WHERE run_id=$1 ORDER BY id",
            )
            .bind(ev_id)
            .fetch_all(&self.pool)
            .await?;
            for row in obs_rows {
                let tid: String = row.try_get("theme_id")?;
                let obs: ThemeObservation = decode_json(row.try_get("content")?, "observation")?;
                theme_labels.entry(tid).or_insert_with(|| {
                    (
                        observation_label(&obs),
                        origin_kind_label(obs.origin()).into(),
                    )
                });
            }
            let link_rows =
                sqlx::query("SELECT theme_id, security_id FROM theme_link WHERE run_id=$1")
                    .bind(ev_id)
                    .fetch_all(&self.pool)
                    .await?;
            for row in link_rows {
                let tid: String = row.try_get("theme_id")?;
                let sid: String = row.try_get("security_id")?;
                theme_discovered.entry(tid).or_default().insert(sid);
            }
        }

        // 4. Load sealed M2.2 theme_member_run core/responsive memberships for this evidence_run_id.
        let mut core_by_theme: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut resp_by_theme: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut member_run_by_theme: BTreeMap<String, Uuid> = BTreeMap::new();
        let mut roles_cache: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        if let Some(ev_id) = evidence_run_id {
            let mruns = sqlx::query(
                "SELECT id, theme_id, summary FROM theme_member_run
                 WHERE evidence_run_id=$1 AND sealed ORDER BY created_at DESC",
            )
            .bind(ev_id)
            .fetch_all(&self.pool)
            .await?;
            for mr in mruns {
                let mrun_id: Uuid = mr.try_get("id")?;
                let tid: String = mr.try_get("theme_id")?;
                if member_run_by_theme.contains_key(&tid) {
                    continue;
                }
                member_run_by_theme.insert(tid.clone(), mrun_id);
                if let Some(summary) = mr.try_get::<Option<serde_json::Value>, _>("summary")? {
                    roles_cache.insert(tid.clone(), summary);
                }
                let res_rows = sqlx::query(
                    "SELECT security_id, membership FROM theme_member_result
                     WHERE run_id=$1 ORDER BY security_id",
                )
                .bind(mrun_id)
                .fetch_all(&self.pool)
                .await?;
                let mut core = Vec::new();
                let mut resp = Vec::new();
                for rr in res_rows {
                    let sid: String = rr.try_get("security_id")?;
                    let role: String = rr.try_get("membership")?;
                    match role.as_str() {
                        "core" => core.push(sid),
                        "responsive" => resp.push(sid),
                        _ => {}
                    }
                }
                core_by_theme.insert(tid.clone(), core);
                resp_by_theme.insert(tid, resp);
            }
        }

        // 5. Resolve sealed M3.1 episode_run.
        let episode_run_id = if let Some(epid) = req.episode_run_id {
            let ok: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM episode_run WHERE id=$1 AND sealed)",
            )
            .bind(epid)
            .fetch_one(&self.pool)
            .await?;
            if ok { Some(epid) } else { None }
        } else if let Some(ev_id) = evidence_run_id {
            sqlx::query_scalar(
                "SELECT id FROM episode_run
                 WHERE source_run_id=$1 AND sealed
                 ORDER BY created_at DESC LIMIT 1",
            )
            .bind(ev_id)
            .fetch_optional(&self.pool)
            .await?
        } else {
            sqlx::query_scalar(
                "SELECT id FROM episode_run
                 WHERE session_date=$1 AND mode=$2 AND sealed
                 ORDER BY as_of DESC, created_at DESC LIMIT 1",
            )
            .bind(req.trade_date)
            .bind(mode_str)
            .fetch_optional(&self.pool)
            .await?
        };
        if episode_run_id.is_none() {
            quality_notes.push("missing_sealed_episode_run".into());
        }

        // 6. Resolve sealed M3.2 theme_state_snapshot rows for this trade_date & mode.
        let state_rows = if let Some(explicit_ids) = &req.state_run_ids {
            sqlx::query(
                "SELECT s.run_id, s.episode_id, s.state, s.state_status, s.content
                 FROM theme_state_snapshot s
                 JOIN theme_state_run r ON r.id=s.run_id
                 WHERE s.run_id=ANY($1) AND r.sealed
                   AND (s.as_of AT TIME ZONE 'Asia/Shanghai')::date=$2
                 ORDER BY s.episode_id, r.created_at DESC",
            )
            .bind(explicit_ids)
            .bind(req.trade_date)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                "SELECT DISTINCT ON (s.episode_id)
                        s.run_id, s.episode_id, s.state, s.state_status, s.content
                 FROM theme_state_snapshot s
                 JOIN theme_state_run r ON r.id=s.run_id
                 WHERE r.sealed AND r.mode=$1
                   AND (s.as_of AT TIME ZONE 'Asia/Shanghai')::date=$2
                 ORDER BY s.episode_id, r.created_at DESC",
            )
            .bind(mode_str)
            .bind(req.trade_date)
            .fetch_all(&self.pool)
            .await?
        };
        let mut state_by_episode: BTreeMap<String, (Uuid, String, String, StateSnapshot)> =
            BTreeMap::new();
        let mut state_run_id_set: BTreeSet<Uuid> = BTreeSet::new();
        for row in state_rows {
            let run_id: Uuid = row.try_get("run_id")?;
            let ep_id: String = row.try_get("episode_id")?;
            if state_by_episode.contains_key(&ep_id) {
                continue;
            }
            let st: String = row.try_get("state")?;
            let st_status: String = row.try_get("state_status")?;
            let snap: StateSnapshot = decode_json(row.try_get("content")?, "state_snapshot")?;
            state_run_id_set.insert(run_id);
            state_by_episode.insert(ep_id, (run_id, st, st_status, snap));
        }

        // 7. Resolve sealed M3.3 outcome_run ids at this trade_date / as_of.
        let outcome_run_ids: Vec<Uuid> = if let Some(explicit) = &req.outcome_run_ids {
            explicit.clone()
        } else {
            sqlx::query_scalar(
                "SELECT id FROM outcome_run
                 WHERE sealed AND evaluation_as_of <= $1
                   AND evaluation_as_of >= $1 - interval '24 hours'
                 ORDER BY created_at DESC LIMIT 256",
            )
            .bind(as_of)
            .fetch_all(&self.pool)
            .await?
        };

        // 8. Assemble themes_summary (preferring episode snapshots when available, falling back to theme_observation).
        let mut themes_summary: Vec<ThemeSummaryEntry> = Vec::new();
        if let Some(ep_run_id) = episode_run_id {
            let snaps = sqlx::query(
                "SELECT theme_id, episode_id, members, content
                 FROM episode_snapshot WHERE run_id=$1 ORDER BY snapshot_id",
            )
            .bind(ep_run_id)
            .fetch_all(&self.pool)
            .await?;
            for row in snaps {
                let tid: String = row.try_get("theme_id")?;
                let ep_id: String = row.try_get("episode_id")?;
                let members: Vec<String> = row.try_get("members")?;
                let ep_snap: EpisodeSnapshot =
                    decode_json(row.try_get("content")?, "episode_snapshot")?;
                let (label, origin_kind) = theme_labels.get(&tid).cloned().unwrap_or_else(|| {
                    (
                        tid.chars().take(12).collect(),
                        origin_kind_label(&ep_snap.observation.origin).into(),
                    )
                });
                let transition = serde_json::to_value(ep_snap.transition)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned));
                let state_entry = state_by_episode.get(&ep_id);
                let (
                    state_run_id,
                    state,
                    state_status,
                    breadth,
                    activity,
                    abnormal_return,
                    concentration,
                ) = if let Some((srun_id, st, st_status, ssnap)) = state_entry {
                    let m = &ssnap.frame.metrics;
                    (
                        Some(*srun_id),
                        Some(st.clone()),
                        Some(st_status.clone()),
                        m.get(&StateMetric::Breadth).and_then(|v| v.value.clone()),
                        m.get(&StateMetric::Activity).and_then(|v| v.value.clone()),
                        m.get(&StateMetric::AbnormalReturn)
                            .and_then(|v| v.value.clone()),
                        m.get(&StateMetric::Concentration)
                            .and_then(|v| v.value.clone()),
                    )
                } else {
                    (None, None, None, None, None, None, None)
                };
                let core = core_by_theme.get(&tid).cloned().unwrap_or_default();
                let resp = resp_by_theme.get(&tid).cloned().unwrap_or_default();
                themes_summary.push(ThemeSummaryEntry {
                    member_count: members.len(),
                    discovered_members: members,
                    core_members: core,
                    responsive_members: resp,
                    theme_id: tid.clone(),
                    episode_id: Some(ep_id),
                    label,
                    origin_kind,
                    transition,
                    state,
                    state_status,
                    breadth,
                    activity,
                    abnormal_return,
                    concentration,
                    evidence_run_id,
                    state_run_id,
                    member_run_id: member_run_by_theme.get(&tid).copied(),
                });
            }
        } else {
            for (tid, (label, origin_kind)) in &theme_labels {
                let members: Vec<String> = theme_discovered
                    .get(tid)
                    .map(|s| s.iter().cloned().collect())
                    .unwrap_or_default();
                let core = core_by_theme.get(tid).cloned().unwrap_or_default();
                let resp = resp_by_theme.get(tid).cloned().unwrap_or_default();
                themes_summary.push(ThemeSummaryEntry {
                    member_count: members.len(),
                    discovered_members: members,
                    core_members: core,
                    responsive_members: resp,
                    theme_id: tid.clone(),
                    episode_id: None,
                    label: label.clone(),
                    origin_kind: origin_kind.clone(),
                    transition: None,
                    state: None,
                    state_status: None,
                    breadth: None,
                    activity: None,
                    abnormal_return: None,
                    concentration: None,
                    evidence_run_id,
                    state_run_id: None,
                    member_run_id: member_run_by_theme.get(tid).copied(),
                });
            }
        }
        themes_summary.sort_by(|a, b| a.theme_id.cmp(&b.theme_id));

        // 9. Build per-security explanations_cache (price + all themes referencing each security).
        let mut explanations_cache: BTreeMap<String, SecurityAttributionEntry> = security_prices
            .into_iter()
            .map(|(sec_id, price)| {
                (
                    sec_id.clone(),
                    SecurityAttributionEntry {
                        security_id: sec_id,
                        price: Some(price),
                        themes: Vec::new(),
                    },
                )
            })
            .collect();
        for theme in &themes_summary {
            let mut all_secs: BTreeSet<&str> = BTreeSet::new();
            for s in &theme.discovered_members {
                all_secs.insert(s.as_str());
            }
            for s in &theme.core_members {
                all_secs.insert(s.as_str());
            }
            for s in &theme.responsive_members {
                all_secs.insert(s.as_str());
            }
            for sec in all_secs {
                let membership = if theme.core_members.iter().any(|c| c == sec) {
                    "core"
                } else if theme.responsive_members.iter().any(|r| r == sec) {
                    "responsive"
                } else {
                    "discovered_candidate"
                };
                explanations_cache
                    .entry(sec.to_string())
                    .or_insert_with(|| SecurityAttributionEntry {
                        security_id: sec.to_string(),
                        price: None,
                        themes: Vec::new(),
                    })
                    .themes
                    .push(SecurityThemeLink {
                        theme_id: theme.theme_id.clone(),
                        episode_id: theme.episode_id.clone(),
                        label: theme.label.clone(),
                        origin_kind: theme.origin_kind.clone(),
                        membership: membership.into(),
                        state: theme.state.clone(),
                    });
            }
        }

        // 10. Compute state distribution, data_quality, and status honestly.
        let mut state_distribution = BTreeMap::new();
        for theme in &themes_summary {
            let key = theme
                .state
                .clone()
                .unwrap_or_else(|| "untracked".to_string());
            *state_distribution.entry(key).or_insert(0) += 1;
        }
        let (status, data_quality) = match (report_id, evidence_run_id, episode_run_id) {
            (Some(_), Some(_), Some(_)) => (SnapshotStatus::Published, DataQuality::Complete),
            (Some(_), _, _) => (SnapshotStatus::Partial, DataQuality::Partial),
            (None, None, None) => (SnapshotStatus::Partial, DataQuality::Unavailable),
            _ => (SnapshotStatus::Partial, DataQuality::Degraded),
        };
        quality_notes.sort();
        quality_notes.dedup();

        let market_summary = MarketSummary {
            trade_date: req.trade_date,
            as_of,
            mode: req.mode,
            security_count: explanations_cache.len(),
            anomaly_security_count,
            candidate_group_count,
            news_event_count: news_count,
            active_theme_count: themes_summary.len(),
            state_distribution,
            unvalidated_disclosure: UNVALIDATED_DISCLOSURE.into(),
        };

        let mut tx = self.pool.begin().await?;
        let next_ver: i32 = sqlx::query_scalar(
            "SELECT coalesce(max(snapshot_version), 0) + 1
             FROM daily_snapshot WHERE trade_date=$1 AND mode=$2",
        )
        .bind(req.trade_date)
        .bind(mode_str)
        .fetch_one(&mut *tx)
        .await?;
        let published_at: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&mut *tx)
            .await?;

        let prev_row = sqlx::query(
            "SELECT * FROM daily_snapshot
             WHERE mode=$1 AND trade_date < $2
             ORDER BY trade_date DESC, snapshot_version DESC LIMIT 1",
        )
        .bind(mode_str)
        .bind(req.trade_date)
        .fetch_optional(&mut *tx)
        .await?;
        let prev_snapshot = prev_row.as_ref().map(decode_snapshot_row).transpose()?;

        let state_run_ids: Vec<Uuid> = state_run_id_set.into_iter().collect();
        let mut snapshot = DailySnapshot {
            id: Uuid::new_v4(),
            trade_date: req.trade_date,
            as_of,
            mode: req.mode,
            snapshot_version: next_ver,
            status,
            data_quality,
            pipeline_job_id: req.pipeline_job_id,
            input_manifest_id,
            report_id,
            evidence_run_id,
            episode_run_id,
            state_run_ids,
            outcome_run_ids,
            market_summary,
            themes_summary,
            explanations_cache,
            roles_cache,
            quality_notes,
            content_hash: String::new(),
            sealed: true,
            published_at,
        };
        snapshot.content_hash = snapshot.compute_hash()?;

        sqlx::query(
            "INSERT INTO daily_snapshot(
                id, trade_date, as_of, mode, snapshot_version, status, data_quality,
                pipeline_job_id, input_manifest_id, report_id, evidence_run_id, episode_run_id,
                state_run_ids, outcome_run_ids, market_summary, themes_summary,
                explanations_cache, roles_cache, quality_notes, content_hash, sealed, published_at
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,true,$21)",
        )
        .bind(snapshot.id)
        .bind(snapshot.trade_date)
        .bind(snapshot.as_of)
        .bind(mode_str)
        .bind(snapshot.snapshot_version)
        .bind(snapshot.status.as_str())
        .bind(snapshot.data_quality.as_str())
        .bind(snapshot.pipeline_job_id)
        .bind(snapshot.input_manifest_id)
        .bind(snapshot.report_id)
        .bind(snapshot.evidence_run_id)
        .bind(snapshot.episode_run_id)
        .bind(&snapshot.state_run_ids)
        .bind(&snapshot.outcome_run_ids)
        .bind(serde_json::to_value(&snapshot.market_summary).unwrap())
        .bind(serde_json::to_value(&snapshot.themes_summary).unwrap())
        .bind(serde_json::to_value(&snapshot.explanations_cache).unwrap())
        .bind(serde_json::to_value(&snapshot.roles_cache).unwrap())
        .bind(serde_json::to_value(&snapshot.quality_notes).unwrap())
        .bind(&snapshot.content_hash)
        .bind(snapshot.published_at)
        .execute(&mut *tx)
        .await?;

        let (evaluations, changes) =
            persist_evaluations_and_changes(&mut tx, prev_snapshot.as_ref(), &snapshot).await?;
        tx.commit().await?;

        Ok(PublishSnapshotResult {
            snapshot,
            evaluations,
            changes,
        })
    }

    async fn catch_up_snapshots(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        mode: Mode,
    ) -> Result<Vec<PublishSnapshotResult>> {
        if from > to {
            return Err(DomainError::invalid("date_range", "from must be <= to").into());
        }
        let mode_str = mode_to_str(mode);
        let pending_dates: Vec<NaiveDate> = sqlx::query_scalar(
            "SELECT DISTINCT r.session_date
             FROM candidate_report r
             WHERE r.sealed AND r.mode=$1 AND r.session_date BETWEEN $2 AND $3
               AND NOT EXISTS (
                   SELECT 1 FROM daily_snapshot s
                   WHERE s.trade_date=r.session_date AND s.mode=r.mode
               )
             ORDER BY r.session_date ASC",
        )
        .bind(mode_str)
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await?;

        let mut results = Vec::with_capacity(pending_dates.len());
        for trade_date in pending_dates {
            let res = self
                .publish_daily_snapshot(&PublishSnapshotRequest {
                    trade_date,
                    mode,
                    as_of: None,
                    report_id: None,
                    evidence_run_id: None,
                    episode_run_id: None,
                    state_run_ids: None,
                    outcome_run_ids: None,
                    pipeline_job_id: None,
                })
                .await?;
            results.push(res);
        }
        Ok(results)
    }

    async fn list_snapshot_dates(
        &self,
        mode: Option<Mode>,
        limit: usize,
    ) -> Result<Vec<SnapshotDateItem>> {
        let cap = limit.clamp(1, 365) as i64;
        let rows = if let Some(m) = mode {
            sqlx::query(
                "SELECT DISTINCT ON (trade_date, mode)
                        id, trade_date, as_of, mode, snapshot_version, status, data_quality,
                        (market_summary->>'active_theme_count')::int AS active_theme_count,
                        published_at
                 FROM daily_snapshot WHERE mode=$1
                 ORDER BY trade_date DESC, mode, snapshot_version DESC
                 LIMIT $2",
            )
            .bind(mode_to_str(m))
            .bind(cap)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                "SELECT DISTINCT ON (trade_date, mode)
                        id, trade_date, as_of, mode, snapshot_version, status, data_quality,
                        (market_summary->>'active_theme_count')::int AS active_theme_count,
                        published_at
                 FROM daily_snapshot
                 ORDER BY trade_date DESC, mode, snapshot_version DESC
                 LIMIT $1",
            )
            .bind(cap)
            .fetch_all(&self.pool)
            .await?
        };
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            items.push(SnapshotDateItem {
                snapshot_id: row.try_get("id")?,
                trade_date: row.try_get("trade_date")?,
                as_of: row.try_get("as_of")?,
                mode: str_to_mode(&row.try_get::<String, _>("mode")?)?,
                snapshot_version: row.try_get("snapshot_version")?,
                status: SnapshotStatus::parse(&row.try_get::<String, _>("status")?)?,
                data_quality: DataQuality::parse(&row.try_get::<String, _>("data_quality")?)?,
                active_theme_count: row
                    .try_get::<Option<i32>, _>("active_theme_count")?
                    .unwrap_or(0) as usize,
                published_at: row.try_get("published_at")?,
            });
        }
        Ok(items)
    }

    async fn get_snapshot(
        &self,
        trade_date: Option<NaiveDate>,
        mode: Mode,
        version: Option<i32>,
    ) -> Result<DailySnapshot> {
        let mode_str = mode_to_str(mode);
        let row = match (trade_date, version) {
            (Some(date), Some(ver)) => {
                sqlx::query(
                    "SELECT * FROM daily_snapshot
                     WHERE trade_date=$1 AND mode=$2 AND snapshot_version=$3",
                )
                .bind(date)
                .bind(mode_str)
                .bind(ver)
                .fetch_optional(&self.pool)
                .await?
            }
            (Some(date), None) => {
                sqlx::query(
                    "SELECT * FROM daily_snapshot
                     WHERE trade_date=$1 AND mode=$2
                     ORDER BY snapshot_version DESC LIMIT 1",
                )
                .bind(date)
                .bind(mode_str)
                .fetch_optional(&self.pool)
                .await?
            }
            (None, _) => {
                sqlx::query(
                    "SELECT * FROM daily_snapshot
                     WHERE mode=$1
                     ORDER BY trade_date DESC, snapshot_version DESC LIMIT 1",
                )
                .bind(mode_str)
                .fetch_optional(&self.pool)
                .await?
            }
        }
        .ok_or(AppError::NotFound)?;
        decode_snapshot_row(&row)
    }

    async fn get_snapshot_by_id(&self, id: Uuid) -> Result<DailySnapshot> {
        let row = sqlx::query("SELECT * FROM daily_snapshot WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?;
        decode_snapshot_row(&row)
    }

    async fn theme_timeline(
        &self,
        theme_or_episode_id: &str,
        mode: Mode,
        limit: usize,
    ) -> Result<Vec<ThemeTimelinePoint>> {
        let cap = limit.clamp(1, 250) as i64;
        let rows = sqlx::query(
            "SELECT DISTINCT ON (trade_date) *
             FROM daily_snapshot
             WHERE mode=$1
             ORDER BY trade_date DESC, snapshot_version DESC
             LIMIT $2",
        )
        .bind(mode_to_str(mode))
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;
        let mut points = Vec::new();
        for row in rows {
            let snap = decode_snapshot_row(&row)?;
            if let Some(theme) = snap.themes_summary.into_iter().find(|t| {
                t.theme_id == theme_or_episode_id
                    || t.episode_id.as_deref() == Some(theme_or_episode_id)
            }) {
                points.push(ThemeTimelinePoint {
                    snapshot_id: snap.id,
                    trade_date: snap.trade_date,
                    as_of: snap.as_of,
                    mode: snap.mode,
                    data_quality: snap.data_quality,
                    theme,
                });
            }
        }
        points.reverse();
        Ok(points)
    }

    async fn security_attribution(
        &self,
        security_id: &str,
        trade_date: Option<NaiveDate>,
        mode: Mode,
    ) -> Result<SecurityAttributionView> {
        let snap = self.get_snapshot(trade_date, mode, None).await?;
        let attribution = snap.explanations_cache.get(security_id).cloned();
        let hypotheses = self
            .list_hypotheses(None, Some(TargetKind::Security), Some(security_id))
            .await?;
        Ok(SecurityAttributionView {
            snapshot_id: snap.id,
            trade_date: snap.trade_date,
            as_of: snap.as_of,
            mode: snap.mode,
            data_quality: snap.data_quality,
            security_id: security_id.to_string(),
            attribution,
            hypotheses,
        })
    }

    async fn event_detail(&self, event_id: &str) -> Result<serde_json::Value> {
        let row = sqlx::query(
            "SELECT e.run_id, e.ordinal, e.event_id, e.kind, e.as_of, e.mode,
                    e.first_publication, e.last_publication, e.expected_members,
                    e.content, e.relations,
                    a.source, a.public_id, a.published_at, a.first_read_at,
                    a.title_only, a.title_excerpt, a.source_url
             FROM news_event e
             JOIN article_evidence a ON a.id=e.anchor_evidence_id
             WHERE e.event_id=$1 AND e.sealed
             ORDER BY e.as_of DESC LIMIT 1",
        )
        .bind(event_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        Ok(serde_json::json!({
            "event_id": row.try_get::<String, _>("event_id")?,
            "run_id": row.try_get::<Uuid, _>("run_id")?,
            "ordinal": row.try_get::<i32, _>("ordinal")?,
            "kind": row.try_get::<String, _>("kind")?,
            "as_of": row.try_get::<DateTime<Utc>, _>("as_of")?,
            "mode": row.try_get::<String, _>("mode")?,
            "first_publication": row.try_get::<DateTime<Utc>, _>("first_publication")?,
            "last_publication": row.try_get::<DateTime<Utc>, _>("last_publication")?,
            "member_count": row.try_get::<i32, _>("expected_members")?,
            "content": row.try_get::<serde_json::Value, _>("content")?,
            "relations": row.try_get::<serde_json::Value, _>("relations")?,
            "anchor": {
                "source": row.try_get::<String, _>("source")?,
                "public_id": row.try_get::<String, _>("public_id")?,
                "published_at": row.try_get::<DateTime<Utc>, _>("published_at")?,
                "first_read_at": row.try_get::<DateTime<Utc>, _>("first_read_at")?,
                "title_only": row.try_get::<bool, _>("title_only")?,
                "title_excerpt": row.try_get::<String, _>("title_excerpt")?,
                "source_url": row.try_get::<Option<String>, _>("source_url")?,
            }
        }))
    }

    async fn create_hypothesis(&self, req: &CreateHypothesisRequest) -> Result<Hypothesis> {
        req.validate()?;
        let id = Uuid::new_v4();
        let row = sqlx::query(
            "INSERT INTO hypothesis(
                id, title, target_kind, target_id, created_as_of, evidence_ids,
                condition_tree, invalidation_rule, price_risk_boundary, expires_at,
                rule_version, status, notes
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,'active',$12)
             RETURNING *",
        )
        .bind(id)
        .bind(req.title.trim())
        .bind(req.target_kind.as_str())
        .bind(req.target_id.trim())
        .bind(req.created_as_of)
        .bind(serde_json::to_value(&req.evidence_ids).unwrap())
        .bind(serde_json::to_value(&req.condition_tree).unwrap())
        .bind(serde_json::to_value(&req.invalidation_rule).unwrap())
        .bind(
            req.price_risk_boundary
                .as_ref()
                .map(|b| serde_json::to_value(b).unwrap()),
        )
        .bind(req.expires_at)
        .bind(HYPOTHESIS_RULE_VERSION)
        .bind(&req.notes)
        .fetch_one(&self.pool)
        .await?;
        decode_hypothesis_row(&row)
    }

    async fn list_hypotheses(
        &self,
        status: Option<HypothesisStatus>,
        target_kind: Option<TargetKind>,
        target_id: Option<&str>,
    ) -> Result<Vec<Hypothesis>> {
        let rows = sqlx::query(
            "SELECT * FROM hypothesis
             WHERE ($1::text IS NULL OR status=$1)
               AND ($2::text IS NULL OR target_kind=$2)
               AND ($3::text IS NULL OR target_id=$3)
             ORDER BY updated_at DESC, id",
        )
        .bind(status.map(HypothesisStatus::as_str))
        .bind(target_kind.map(TargetKind::as_str))
        .bind(target_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_hypothesis_row).collect()
    }

    async fn get_hypothesis(&self, id: Uuid) -> Result<Hypothesis> {
        let row = sqlx::query("SELECT * FROM hypothesis WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?;
        decode_hypothesis_row(&row)
    }

    async fn update_hypothesis(
        &self,
        id: Uuid,
        req: &UpdateHypothesisRequest,
    ) -> Result<Hypothesis> {
        let existing = self.get_hypothesis(id).await?;
        let title = req
            .title
            .as_deref()
            .map(str::trim)
            .unwrap_or(&existing.title);
        if title.is_empty() || title.len() > 256 {
            return Err(DomainError::invalid("title", "title must be 1..=256 chars").into());
        }
        let expires_at = req.expires_at.unwrap_or(existing.expires_at);
        validate_timestamp(expires_at, "expires_at")?;
        if expires_at <= existing.created_as_of {
            return Err(DomainError::invalid(
                "expires_at",
                "expires_at must be strictly after created_as_of",
            )
            .into());
        }
        let status = req.status.unwrap_or(existing.status);
        let notes = req.notes.as_deref().unwrap_or(&existing.notes);
        let row = sqlx::query(
            "UPDATE hypothesis
             SET title=$2, status=$3, notes=$4, expires_at=$5, updated_at=clock_timestamp()
             WHERE id=$1 RETURNING *",
        )
        .bind(id)
        .bind(title)
        .bind(status.as_str())
        .bind(notes)
        .bind(expires_at)
        .fetch_one(&self.pool)
        .await?;
        decode_hypothesis_row(&row)
    }

    async fn list_hypothesis_evaluations(
        &self,
        hypothesis_id: Uuid,
        limit: usize,
    ) -> Result<Vec<HypothesisEvaluation>> {
        let cap = limit.clamp(1, 250) as i64;
        let rows = sqlx::query(
            "SELECT * FROM hypothesis_evaluation
             WHERE hypothesis_id=$1
             ORDER BY evaluated_as_of DESC, evaluated_at DESC
             LIMIT $2",
        )
        .bind(hypothesis_id)
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_eval_row).collect()
    }

    async fn evaluate_hypotheses_for_snapshot(
        &self,
        snapshot_id: Uuid,
    ) -> Result<(Vec<HypothesisEvaluation>, Vec<PostCloseChange>)> {
        let snapshot = self.get_snapshot_by_id(snapshot_id).await?;
        let mut tx = self.pool.begin().await?;
        let prev_row = sqlx::query(
            "SELECT * FROM daily_snapshot
             WHERE mode=$1 AND trade_date < $2
             ORDER BY trade_date DESC, snapshot_version DESC LIMIT 1",
        )
        .bind(mode_to_str(snapshot.mode))
        .bind(snapshot.trade_date)
        .fetch_optional(&mut *tx)
        .await?;
        let prev_snapshot = prev_row.as_ref().map(decode_snapshot_row).transpose()?;
        let res =
            persist_evaluations_and_changes(&mut tx, prev_snapshot.as_ref(), &snapshot).await?;
        tx.commit().await?;
        Ok(res)
    }

    async fn list_changes(
        &self,
        trade_date: Option<NaiveDate>,
        severity: Option<Severity>,
        limit: usize,
    ) -> Result<Vec<PostCloseChange>> {
        let cap = limit.clamp(1, 500) as i64;
        let rows = sqlx::query(
            "SELECT * FROM post_close_change
             WHERE ($1::date IS NULL OR trade_date=$1)
               AND ($2::text IS NULL OR severity=$2)
             ORDER BY trade_date DESC, created_at DESC, id
             LIMIT $3",
        )
        .bind(trade_date)
        .bind(severity.map(Severity::as_str))
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_change_row).collect()
    }

    async fn verify_replay_parity(
        &self,
        live_snapshot_id: Uuid,
        replay_snapshot_id: Option<Uuid>,
        notes: &str,
    ) -> Result<ShadowObservation> {
        let live = self.get_snapshot_by_id(live_snapshot_id).await?;
        let replay = match replay_snapshot_id {
            Some(rid) => Some(self.get_snapshot_by_id(rid).await?),
            None => {
                // Auto-find another snapshot version on the same trade_date & mode if available.
                let row = sqlx::query(
                    "SELECT * FROM daily_snapshot
                     WHERE trade_date=$1 AND mode=$2 AND id<>$3
                     ORDER BY snapshot_version DESC LIMIT 1",
                )
                .bind(live.trade_date)
                .bind(mode_to_str(live.mode))
                .bind(live.id)
                .fetch_optional(&self.pool)
                .await?;
                row.as_ref().map(decode_snapshot_row).transpose()?
            }
        };

        let (parity_status, diff_summary) = match &replay {
            Some(r) => compare_snapshots(&live, r),
            None => (
                ParityStatus::Unverified,
                serde_json::json!({
                    "reason": "no_replay_snapshot_available",
                    "live_hash": live.content_hash,
                }),
            ),
        };
        let matured: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM outcome_window
             WHERE maturity_status='ended'
               AND outcome_available_at IS NOT NULL
               AND outcome_available_at <= $1",
        )
        .bind(live.as_of)
        .fetch_one(&self.pool)
        .await?;

        let row = sqlx::query(
            "INSERT INTO shadow_observation(
                id, trade_date, snapshot_id, replay_snapshot_id,
                parity_status, diff_summary, matured_outcomes_checked, notes
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8)
             RETURNING *",
        )
        .bind(Uuid::new_v4())
        .bind(live.trade_date)
        .bind(live.id)
        .bind(replay.as_ref().map(|r| r.id))
        .bind(parity_status.as_str())
        .bind(&diff_summary)
        .bind(matured as i32)
        .bind(notes)
        .fetch_one(&self.pool)
        .await?;
        decode_shadow_row(&row)
    }

    async fn list_shadow_observations(&self, limit: usize) -> Result<Vec<ShadowObservation>> {
        let cap = limit.clamp(1, 250) as i64;
        let rows = sqlx::query(
            "SELECT * FROM shadow_observation
             ORDER BY trade_date DESC, recorded_at DESC
             LIMIT $1",
        )
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_shadow_row).collect()
    }
}
