use super::facts::PgStore;
use crate::{
    application::{
        error::{AppError, Result},
        member_inputs::*,
    },
    domain::{
        daily_report::CandidateReport,
        error::DomainError,
        market_features::SecurityFeature,
        market_result::MarketRunRequest,
        member_pools::PreviousMembership,
        member_state::{MemberState, prior_members},
        news_result::{ArticleEvidence, StoredCandidate},
        policy::content_hash,
        theme_evidence::MAX_THEME_LINKS,
        theme_result::{MAX_THEME_OBSERVATIONS, ThemeLinkRow, ThemeObservationRow, ThemeRun},
    },
};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::Row;
use std::collections::BTreeMap;
use uuid::Uuid;
fn conflict(field: &str) -> AppError {
    DomainError::new(
        "context_conflict",
        field,
        "stored member source differs from frozen input",
    )
    .into()
}
fn decode<T: DeserializeOwned>(v: serde_json::Value) -> Result<T> {
    Ok(serde_json::from_value(v).map_err(|_| {
        DomainError::new(
            "invariant_violation",
            "member_input",
            "invalid stored member source",
        )
    })?)
}
fn checked<T: DeserializeOwned + Serialize>(
    v: serde_json::Value,
    hash: &str,
    bytes: &mut usize,
) -> Result<T> {
    *bytes += v.to_string().len();
    if *bytes > 128 * 1024 * 1024 {
        return Err(DomainError::new(
            "capacity_exceeded",
            "member_input",
            "source projection exceeds 128 MiB read budget",
        )
        .into());
    }
    let typed: T = decode(v)?;
    if content_hash(&typed)? != hash {
        return Err(conflict("source_row_hash"));
    }
    Ok(typed)
}
impl MemberInputRepository for PgStore {
    async fn member_evidence_rows(
        &self,
        source: &ThemeRun,
        theme_id: &str,
    ) -> Result<MemberEvidenceRows> {
        source.validate_read(&source.context)?;
        let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM theme_evidence_run WHERE id=$1 AND sealed AND content_hash=$2 AND report_id=$3 AND as_of=$4 AND input_manifest_id=$5)")
            .bind(source.id).bind(&source.content_hash).bind(source.report_id).bind(source.context.as_of).bind(source.context.input_manifest_id).fetch_one(&self.pool).await?;
        if !valid {
            return Err(conflict("evidence_run"));
        }
        let mut observations = Vec::new();
        let mut links = Vec::new();
        let mut bytes = 0;
        let mut after = String::new();
        loop {
            let rows=sqlx::query("SELECT id,theme_id,content,content_hash FROM theme_observation WHERE run_id=$1 AND theme_id=$2 AND id>$3 ORDER BY id LIMIT 128")
                .bind(source.id).bind(theme_id).bind(&after).fetch_all(&self.pool).await?;
            if rows.is_empty() {
                break;
            }
            if observations.len() + rows.len() > MAX_THEME_OBSERVATIONS {
                return Err(conflict("observation_capacity"));
            }
            for row in rows {
                let observation = ThemeObservationRow {
                    id: row.try_get("id")?,
                    theme_id: row.try_get("theme_id")?,
                    content: checked(
                        row.try_get("content")?,
                        &row.try_get::<String, _>("content_hash")?,
                        &mut bytes,
                    )?,
                };
                observation.validate()?;
                after = observation.id.clone();
                observations.push(observation);
            }
        }
        if observations.is_empty() {
            return Err(AppError::NotFound);
        }
        let by_id = observations
            .iter()
            .map(|o| (o.id.clone(), o))
            .collect::<BTreeMap<_, _>>();
        after.clear();
        loop {
            let rows=sqlx::query("SELECT id,observation_id,theme_id,content,content_hash FROM theme_link WHERE run_id=$1 AND theme_id=$2 AND id>$3 ORDER BY id LIMIT 128")
                .bind(source.id).bind(theme_id).bind(&after).fetch_all(&self.pool).await?;
            if rows.is_empty() {
                break;
            }
            if links.len() + rows.len() > MAX_THEME_LINKS {
                return Err(conflict("link_capacity"));
            }
            for row in rows {
                let link = ThemeLinkRow {
                    id: row.try_get("id")?,
                    observation_id: row.try_get("observation_id")?,
                    theme_id: row.try_get("theme_id")?,
                    evidence: checked(
                        row.try_get("content")?,
                        &row.try_get::<String, _>("content_hash")?,
                        &mut bytes,
                    )?,
                };
                link.validate_observation(
                    by_id
                        .get(&link.observation_id)
                        .ok_or_else(|| conflict("link_observation"))?,
                )?;
                link.evidence
                    .validate_context(source.report_id, source.dataset_id)?;
                if !link
                    .evidence
                    .visible_at(source.context.as_of, source.context.mode)?
                {
                    return Err(conflict("link_time"));
                }
                after = link.id.clone();
                links.push(link);
            }
        }
        Ok(MemberEvidenceRows {
            observations,
            links,
        })
    }
    async fn member_news_rows(
        &self,
        report: &CandidateReport,
        ordinals: &[usize],
    ) -> Result<BTreeMap<usize, StoredCandidate>> {
        if ordinals.len() > 10000
            || ordinals.iter().any(|i| *i >= 10000)
            || ordinals.windows(2).any(|o| o[0] >= o[1])
        {
            return Err(conflict("news_ordinals"));
        }
        let mode_str = serde_json::to_value(report.mode)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM news_discovery_run WHERE id=$1 AND sealed AND input_manifest_id=$2 AND as_of=$3 AND mode=$4 AND content_hash=$5)",
        )
        .bind(report.news_run_id)
        .bind(report.input_manifest_id)
        .bind(report.as_of)
        .bind(&mode_str)
        .bind(&report.summary.news_content_hash)
        .fetch_one(&self.pool)
        .await?;
        if !valid {
            return Err(conflict("news_run"));
        }
        let mut candidates = BTreeMap::new();
        let mut bytes = 0;
        for page in ordinals.chunks(128) {
            let page = page.iter().map(|i| *i as i32).collect::<Vec<_>>();
            let rows = sqlx::query(
                "SELECT c.ordinal,c.event_id,c.expected_members,c.content,c.content_hash AS candidate_hash,a.*
                 FROM news_event c JOIN article_evidence a ON a.id=c.anchor_evidence_id
                 WHERE c.run_id=$1 AND c.ordinal=ANY($2) ORDER BY c.ordinal",
            )
            .bind(report.news_run_id)
            .bind(page)
            .fetch_all(&self.pool)
            .await?;
            for r in rows {
                let candidate = StoredCandidate {
                    ordinal: r.try_get::<i32, _>("ordinal")? as usize,
                    event_id: r.try_get("event_id")?,
                    member_count: r.try_get::<i32, _>("expected_members")? as usize,
                    content: checked(
                        r.try_get("content")?,
                        &r.try_get::<String, _>("candidate_hash")?,
                        &mut bytes,
                    )?,
                    anchor: ArticleEvidence {
                        id: r.try_get("id")?,
                        input_unit_id: r.try_get("input_unit_id")?,
                        member_ordinal: r.try_get::<i32, _>("member_ordinal")? as usize,
                        source: r.try_get("source")?,
                        public_id: r.try_get("public_id")?,
                        source_content_hash: r.try_get("source_content_hash")?,
                        published_at: r.try_get("published_at")?,
                        first_read_at: r.try_get("first_read_at")?,
                        title_only: r.try_get("title_only")?,
                        title_excerpt: r.try_get("title_excerpt")?,
                        source_url: r.try_get("source_url")?,
                    },
                };
                candidates.insert(candidate.ordinal, candidate);
            }
        }
        if candidates.len() != ordinals.len() {
            return Err(conflict("missing_candidate"));
        }
        Ok(candidates)
    }
    async fn member_feature_rows(
        &self,
        report: &CandidateReport,
        request: &MarketRunRequest,
        codes: &[String],
    ) -> Result<Vec<SecurityFeature>> {
        request.validate()?;
        if codes.len() > 10000
            || codes.windows(2).any(|v| v[0] >= v[1])
            || report.input_manifest_id != request.input_manifest_id
            || report.as_of != request.as_of
            || report.session_date != request.session_date
        {
            return Err(conflict("feature_request"));
        }
        let mode_str = serde_json::to_value(report.mode)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM market_discovery_run WHERE id=$1 AND sealed AND input_manifest_id=$2 AND as_of=$3 AND session_date=$4 AND mode=$5 AND content_hash=$6 AND rule_hash=$7 AND return_hash=$8 AND calendar_hash=$9 AND numeric_environment=$10)",
        )
        .bind(report.market_run_id)
        .bind(report.input_manifest_id)
        .bind(report.as_of)
        .bind(report.session_date)
        .bind(&mode_str)
        .bind(&report.summary.market_content_hash)
        .bind(request.rules.fingerprint()?)
        .bind(content_hash(&request.return_policy)?)
        .bind(content_hash(&request.calendar)?)
        .bind(&request.numeric_environment)
        .fetch_one(&self.pool)
        .await?;
        if !valid {
            return Err(conflict("market_run"));
        }
        let mut features = Vec::new();
        let mut bytes = 0;
        for page in codes.chunks(128) {
            let rows=sqlx::query("SELECT security_id,content,content_hash FROM daily_security_feature WHERE run_id=$1 AND security_id=ANY($2) ORDER BY security_id COLLATE \"C\"")
                .bind(report.market_run_id).bind(page).fetch_all(&self.pool).await?;
            for row in rows {
                let feature: SecurityFeature = checked(
                    row.try_get("content")?,
                    &row.try_get::<String, _>("content_hash")?,
                    &mut bytes,
                )?;
                if feature.security_id != row.try_get::<String, _>("security_id")?
                    || feature.session_date != report.session_date
                {
                    return Err(conflict("feature_identity"));
                }
                features.push(feature);
            }
        }
        Ok(features)
    }
    async fn previous_membership(&self, id: Uuid) -> Result<PreviousMembership> {
        let row=sqlx::query("SELECT theme_id,as_of,mode,sealed,content_hash,frozen_context->'origin' AS origin FROM theme_member_run WHERE id=$1 AND sealed")
            .bind(id).fetch_optional(&self.pool).await?.ok_or(AppError::NotFound)?;
        let mut prior = PreviousMembership {
            id,
            origin: decode(row.try_get("origin")?)?,
            as_of: row.try_get("as_of")?,
            mode: decode(serde_json::Value::String(row.try_get("mode")?))?,
            sealed: true,
            content_hash: row.try_get("content_hash")?,
            members: vec![],
        };
        if prior.origin.theme_id()? != row.try_get::<String, _>("theme_id")? {
            return Err(conflict("previous_origin"));
        }
        let mut after = String::new();
        let mut bytes = 0;
        loop {
            let rows=sqlx::query("SELECT security_id,content,content_hash FROM theme_member_result WHERE run_id=$1 AND membership<>'candidate' AND security_id COLLATE \"C\">$2 COLLATE \"C\" ORDER BY security_id COLLATE \"C\" LIMIT 128")
                .bind(id).bind(&after).fetch_all(&self.pool).await?;
            if rows.is_empty() {
                break;
            }
            if prior.members.len() + rows.len() > 10000 {
                return Err(conflict("previous_members_capacity"));
            }
            for row in rows {
                let state: MemberState = checked(
                    row.try_get("content")?,
                    &row.try_get::<String, _>("content_hash")?,
                    &mut bytes,
                )?;
                if state.security_id != row.try_get::<String, _>("security_id")?
                    || state.confirmations.is_empty()
                {
                    return Err(conflict("previous_member_identity"));
                }
                after = state.security_id.clone();
                prior.members.extend(prior_members(&[state]));
            }
        }
        Ok(prior)
    }
}
