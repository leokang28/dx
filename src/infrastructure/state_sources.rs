//! Bounded immutable-source reads. Raw M1 rows are hashed before projecting current-day fields.
use super::{daily_report::decode_report, facts::PgStore, member_runs};
use crate::{
    application::{
        episode_context::episode_policy_hash,
        error::{AppError, Result},
    },
    domain::{
        daily_report::{CandidateReport, DailyReportRequest},
        episode_contract::{EpisodeContext, EpisodeObservation, EpisodeRules, EpisodeSnapshot},
        episode_inputs::EpisodeCoverage,
        market_features::SecurityFeature,
        member_result::MemberRun,
        member_state::MemberState,
        policy::content_hash,
        state_inputs::StateSecurityInput,
        state_request::StateSourceRequest,
        state_rules::StateRules,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

pub(super) fn conflict(field: &str) -> AppError {
    crate::domain::error::DomainError::new(
        "context_conflict",
        field,
        "sealed state source differs from frozen coordinates",
    )
    .into()
}
fn capacity() -> AppError {
    crate::domain::error::DomainError::new(
        "capacity_exceeded",
        "state_sources",
        "state source transfer exceeds registered read budget",
    )
    .into()
}
pub(super) fn decode<T: DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| conflict("state_source_content"))
}

pub(super) struct SourceBudget {
    remaining: usize,
}
impl SourceBudget {
    /// A caller composing several readers supplies its existing total budget.
    pub fn with_remaining(remaining: usize) -> Self {
        Self { remaining }
    }
    pub fn remaining(&self) -> usize {
        self.remaining
    }
    pub fn new() -> Self {
        Self {
            remaining: StateRules::baseline().maximum_source_bytes,
        }
    }
    #[track_caller]
    pub fn charge(&mut self, size: i64) -> Result<()> {
        let size = usize::try_from(size).map_err(|_| capacity())?;
        let Some(remaining) = self.remaining.checked_sub(size) else {
            let caller = std::panic::Location::caller();
            tracing::debug!(target: "dx::sources", phase="transfer_budget_exceeded",
                source_bytes_remaining=self.remaining, requested_bytes=size,
                caller_file=caller.file(), caller_line=caller.line());
            return Err(capacity());
        };
        self.remaining = remaining;
        Ok(())
    }
}

pub(super) struct SourceDay {
    pub id: Uuid,
    pub previous_run_id: Option<Uuid>,
    pub context: EpisodeContext,
    pub hash: String,
    pub coverage: EpisodeCoverage,
    pub report: CandidateReport,
    pub report_request: DailyReportRequest,
    pub observation: Option<EpisodeObservation>,
}
pub(super) async fn report_source(
    tx: &mut Transaction<'_, Postgres>,
    report_id: Uuid,
    budget: &mut SourceBudget,
) -> Result<(CandidateReport, DailyReportRequest)> {
    let report = decode_report(
        sqlx::query("SELECT * FROM candidate_report WHERE id=$1 AND sealed")
            .bind(report_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AppError::NotFound)?,
    )?;
    let size: i64 = sqlx::query_scalar(
        "SELECT octet_length(payload::text)::bigint FROM candidate_report_intent WHERE job_id=$1",
    )
    .bind(report.id)
    .fetch_one(&mut **tx)
    .await?;
    budget.charge(size)?;
    // Existing candidate_report_intent permits 8 MiB compact / 12 MiB PostgreSQL text.
    if size > 12 * 1024 * 1024 {
        return Err(capacity());
    }
    let request: DailyReportRequest = decode(
        sqlx::query_scalar("SELECT payload FROM candidate_report_intent WHERE job_id=$1")
            .bind(report.id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    request.calendar.validate()?;
    request.market_rules.validate()?;
    request.return_policy.validate()?;
    request.news_rules.validate()?;
    if request.as_of != report.as_of
        || request.session_date != report.session_date
        || request.input_manifest_id != report.input_manifest_id
        || request.mode != report.mode
    {
        return Err(conflict("state_report_parent"));
    }
    Ok((report, request))
}

pub(super) async fn market_parent(
    tx: &mut Transaction<'_, Postgres>,
    report: &CandidateReport,
    request: &DailyReportRequest,
) -> Result<()> {
    let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM market_discovery_run r WHERE id=$1 AND sealed AND input_manifest_id=$2 AND as_of=$3 AND session_date=$4 AND content_hash=$5 AND rule_hash=$6 AND return_hash=$7 AND calendar_hash=$8 AND numeric_environment=$9 AND expected_securities=(SELECT count(*) FROM (SELECT 1 FROM daily_security_feature f WHERE f.run_id=r.id LIMIT 10001) complete_features))")
  .bind(report.market_run_id).bind(report.input_manifest_id).bind(report.as_of).bind(report.session_date).bind(&report.summary.market_content_hash).bind(request.market_rules.fingerprint()?).bind(content_hash(&request.return_policy)?).bind(content_hash(&request.calendar)?).bind(&request.numeric_environment).fetch_one(&mut **tx).await?;
    if !valid {
        return Err(conflict("state_market_parent"));
    }
    Ok(())
}

/// Only selected metadata/JSON fields are read; the potentially huge episode result is never fetched.
pub(super) async fn source_day(
    tx: &mut Transaction<'_, Postgres>,
    selected: &StateSourceRequest,
    budget: &mut SourceBudget,
) -> Result<SourceDay> {
    let row=sqlx::query("SELECT e.previous_run_id,e.content_hash,i.frozen_input->'context' AS context,i.frozen_input->'coverage' AS coverage,t.report_id,t.content_hash AS evidence_hash FROM episode_run e JOIN episode_intent i ON i.job_id=e.id JOIN theme_evidence_run t ON t.id=e.source_run_id WHERE e.id=$1 AND e.sealed AND t.sealed AND e.as_of=$2")
  .bind(selected.episode_run_id).bind(selected.as_of).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    let context: EpisodeContext = decode(row.try_get("context")?)?;
    context.validate()?;
    let (report, request) = report_source(tx, row.try_get("report_id")?, budget).await?;
    if context.as_of != selected.as_of
        || context.as_of != report.as_of
        || context.session_date != report.session_date
        || context.input_manifest_id != report.input_manifest_id
        || context.mode != report.mode
        || context.source_hash != row.try_get::<String, _>("evidence_hash")?
        || context.policy_hash != episode_policy_hash(&request)?
    {
        return Err(conflict("state_report_parent"));
    }
    market_parent(tx, &report, &request).await?;
    Ok(SourceDay {
        id: selected.episode_run_id,
        previous_run_id: row.try_get("previous_run_id")?,
        context,
        hash: row.try_get("content_hash")?,
        coverage: decode(row.try_get("coverage")?)?,
        report,
        report_request: request,
        observation: None,
    })
}

pub(super) async fn snapshot(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
    episode: &str,
    budget: &mut SourceBudget,
) -> Result<Option<EpisodeSnapshot>> {
    let Some(size)=sqlx::query_scalar::<_,i64>("SELECT octet_length(content::text)::bigint FROM episode_snapshot WHERE run_id=$1 AND episode_id=$2").bind(run).bind(episode).fetch_optional(&mut **tx).await? else{return Ok(None);};
    budget.charge(size)?;
    if size > 2 * StateRules::baseline().maximum_input_bytes as i64 {
        return Err(capacity());
    }
    let row=sqlx::query("SELECT snapshot_id,content,content_hash FROM episode_snapshot WHERE run_id=$1 AND episode_id=$2").bind(run).bind(episode).fetch_one(&mut **tx).await?;
    let value: EpisodeSnapshot = checked(row.try_get("content")?, row.try_get("content_hash")?)?;
    value.validate(&EpisodeRules::baseline())?;
    if value.episode_id != episode
        || value.snapshot_id != row.try_get::<String, _>("snapshot_id")?
    {
        return Err(conflict("state_episode_identity"));
    }
    Ok(Some(value))
}
fn checked<T: DeserializeOwned + Serialize>(value: serde_json::Value, hash: String) -> Result<T> {
    let value: T = decode(value)?;
    if content_hash(&value)? != hash {
        return Err(conflict("state_source_hash"));
    }
    Ok(value)
}

/// Both tables have immutable (run_id, security_id, content, content_hash) rows.
/// The table name comes exclusively from this private enum, never request text.
enum Rows {
    Members,
    Features,
}
impl Rows {
    fn selection_sql(&self) -> &'static str {
        match self {
            Self::Members => {
                "SELECT security_id,octet_length(content::text)::bigint AS bytes FROM theme_member_result WHERE run_id=$1 AND security_id>$2 AND ($3::text[] IS NULL OR security_id=ANY($3)) ORDER BY security_id LIMIT 128"
            }
            Self::Features => {
                "SELECT security_id,octet_length(content::text)::bigint AS bytes FROM daily_security_feature WHERE run_id=$1 AND security_id>$2 AND ($3::text[] IS NULL OR security_id=ANY($3)) ORDER BY security_id LIMIT 128"
            }
        }
    }
    fn content_sql(&self) -> &'static str {
        match self {
            Self::Members => {
                "SELECT security_id,content,content_hash FROM theme_member_result WHERE run_id=$1 AND security_id=ANY($2) ORDER BY security_id"
            }
            Self::Features => {
                "SELECT security_id,content,content_hash FROM daily_security_feature WHERE run_id=$1 AND security_id=ANY($2) ORDER BY security_id"
            }
        }
    }
}
async fn page(
    tx: &mut Transaction<'_, Postgres>,
    kind: Rows,
    run: Uuid,
    after: &str,
    codes: Option<&[String]>,
    budget: &mut SourceBudget,
) -> Result<Vec<(String, serde_json::Value, String)>> {
    let selected = sqlx::query(kind.selection_sql())
        .bind(run)
        .bind(after)
        .bind(codes)
        .fetch_all(&mut **tx)
        .await?;
    let mut keys = Vec::new();
    let mut bytes = 0i64;
    for row in selected {
        let size: i64 = row.try_get("bytes")?;
        if !(0..=8 * 1024 * 1024).contains(&size) {
            return Err(capacity());
        }
        if bytes + size > 8 * 1024 * 1024 {
            break;
        }
        budget.charge(size)?;
        bytes += size;
        keys.push(row.try_get::<String, _>("security_id")?);
    }
    if keys.is_empty() {
        return Ok(vec![]);
    }
    let rows = sqlx::query(kind.content_sql())
        .bind(run)
        .bind(&keys)
        .fetch_all(&mut **tx)
        .await?;
    if rows.len() != keys.len() {
        return Err(conflict("state_source_page"));
    }
    rows.into_iter()
        .zip(keys)
        .map(|(r, key)| {
            if r.try_get::<String, _>("security_id")? != key {
                return Err(conflict("state_source_order"));
            }
            Ok((key, r.try_get("content")?, r.try_get("content_hash")?))
        })
        .collect()
}
pub(super) async fn membership(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    budget: &mut SourceBudget,
) -> Result<(MemberRun, Vec<MemberState>)> {
    let run = member_runs::run(
        sqlx::query("SELECT * FROM theme_member_run WHERE id=$1 AND sealed")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AppError::NotFound)?,
    )?;
    run.validate_read(&run.context)?;
    if run.expected_members > StateRules::baseline().maximum_members {
        return Err(capacity());
    }
    let mut out = Vec::new();
    let mut after = String::new();
    loop {
        let rows = page(tx, Rows::Members, id, &after, None, budget).await?;
        if rows.is_empty() {
            break;
        }
        if out.len() + rows.len() > run.expected_members {
            return Err(conflict("state_member_count"));
        }
        for (code, content, hash) in rows {
            let value: MemberState = checked(content, hash)?;
            if value.security_id != code {
                return Err(conflict("state_member_identity"));
            }
            after = code;
            out.push(value);
        }
    }
    if out.len() != run.expected_members {
        return Err(conflict("state_member_count"));
    }
    Ok((run, out))
}
pub(super) async fn feature_page(
    tx: &mut Transaction<'_, Postgres>,
    report: &CandidateReport,
    after: &str,
    codes: &[String],
    budget: &mut SourceBudget,
) -> Result<Vec<(SecurityFeature, String)>> {
    let mut out = Vec::new();
    let rows = page(
        tx,
        Rows::Features,
        report.market_run_id,
        after,
        Some(codes),
        budget,
    )
    .await?;
    if rows.len() > codes.len() {
        return Err(conflict("state_feature_count"));
    }
    for (code, content, hash) in rows {
        let f: SecurityFeature = checked(content, hash.clone())?;
        if f.security_id != code
            || f.session_date != report.session_date
            || f.residuals.len() > 60
            || f.residuals.iter().any(|r| {
                r.date > f.session_date
                    || r.fit.as_ref().is_some_and(|fit| fit.training_to >= r.date)
            })
        {
            return Err(conflict("state_feature_context"));
        }
        if f.residuals
            .iter()
            .filter(|r| r.date == f.session_date)
            .count()
            > 1
        {
            return Err(conflict("state_current_residual"));
        }
        out.push((f, hash));
    }
    Ok(out)
}

pub(super) async fn features(
    tx: &mut Transaction<'_, Postgres>,
    source: &SourceDay,
    codes: &[String],
    budget: &mut SourceBudget,
) -> Result<Vec<StateSecurityInput>> {
    let mut out = Vec::new();
    let mut after = String::new();
    loop {
        let rows = feature_page(tx, &source.report, &after, codes, budget).await?;
        if rows.is_empty() {
            break;
        }
        if out.len() + rows.len() > codes.len() {
            return Err(conflict("state_feature_count"));
        }
        for (f, hash) in rows {
            after.clone_from(&f.security_id);
            out.push(crate::domain::state_projection::project_market_feature(
                &f,
                hash,
                source.report.as_of,
            ));
        }
    }
    Ok(out)
}

impl PgStore {
    pub(super) async fn state_ancestry(&self, id: Uuid) -> Result<Vec<Uuid>> {
        let previous = sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT previous_run_id FROM episode_run WHERE id=$1 AND sealed",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        let mut ids = super::episode_history::ancestors(self, previous).await?;
        ids.insert(0, id);
        Ok(ids)
    }
}
