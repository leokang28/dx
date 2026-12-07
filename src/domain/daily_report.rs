//! Daily report identity and capability states remain separate from execution.
use super::{
    error::{DomainError, Result},
    market_result::MarketRunRequest,
    market_rules::{CalendarSnapshot, MarketRules, ReturnPolicy},
    news_entities::EntityDictionary,
    news_result::NewsRunRequest,
    news_rules::NewsRules,
    policy::content_hash,
    replay::RetryPolicy,
    time::Mode,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailyReportRequest {
    pub intent_key: String,
    pub input_manifest_id: Uuid,
    pub session_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub news_rules: NewsRules,
    pub dictionary: EntityDictionary,
    pub market_rules: MarketRules,
    pub return_policy: ReturnPolicy,
    pub calendar: CalendarSnapshot,
    pub numeric_environment: String,
    pub retry: RetryPolicy,
}
impl DailyReportRequest {
    pub fn validate(&self) -> Result<()> {
        if self.intent_key.is_empty() || self.intent_key.len() > 128 {
            return Err(DomainError::invalid(
                "intent_key",
                "explicit bounded report intent required",
            ));
        }
        self.news_request(Uuid::nil()).validate()?;
        self.market_request(Uuid::nil()).validate()?;
        self.retry.validate()?;
        Ok(())
    }
    pub fn identity_hash(&self) -> Result<String> {
        self.validate()?;
        content_hash(&(
            self.input_manifest_id,
            self.session_date,
            self.as_of,
            self.mode,
            &self.news_rules,
            &self.dictionary,
            &self.market_rules,
            &self.return_policy,
            &self.calendar,
            &self.numeric_environment,
            env!("DX_BUILD_FINGERPRINT"),
        ))
    }
    pub fn news_request(&self, job: Uuid) -> NewsRunRequest {
        NewsRunRequest {
            intent_key: format!("report:{job}:news"),
            input_manifest_id: self.input_manifest_id,
            as_of: self.as_of,
            mode: self.mode,
            rules: self.news_rules.clone(),
            dictionary: self.dictionary.clone(),
        }
    }
    pub fn market_request(&self, job: Uuid) -> MarketRunRequest {
        MarketRunRequest {
            intent_key: format!("report:{job}:market"),
            input_manifest_id: self.input_manifest_id,
            session_date: self.session_date,
            as_of: self.as_of,
            mode: self.mode,
            rules: self.market_rules.clone(),
            return_policy: self.return_policy.clone(),
            calendar: self.calendar.clone(),
            numeric_environment: self.numeric_environment.clone(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComponentStatus {
    pub status: String,
    pub reasons: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReportCounts {
    pub source_news_articles: usize,
    pub news_candidates: usize,
    pub unclassified: usize,
    pub title_only: usize,
    pub unmapped: usize,
    pub news_response_counts: std::collections::BTreeMap<String, usize>,
    pub securities: usize,
    pub activity_statuses: std::collections::BTreeMap<String, usize>,
    pub return_statuses: std::collections::BTreeMap<String, usize>,
    pub residual_statuses: std::collections::BTreeMap<String, usize>,
    pub graph_candidates: usize,
    pub edges: usize,
    pub groups: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReportSummary {
    pub execution_status: String,
    pub overall_status: String,
    pub news_status: ComponentStatus,
    pub activity_status: ComponentStatus,
    pub return_status: ComponentStatus,
    pub graph_status: ComponentStatus,
    pub data_quality: ComponentStatus,
    pub research_eligibility: ComponentStatus,
    pub counts: ReportCounts,
    pub news_content_hash: String,
    pub market_content_hash: String,
    pub input_content_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CandidateReport {
    pub id: Uuid,
    pub input_manifest_id: Uuid,
    pub news_run_id: Uuid,
    pub market_run_id: Uuid,
    pub session_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub content_hash: String,
    pub summary: ReportSummary,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewsMarketContext {
    pub ordinal: usize,
    pub event_id: String,
    pub response_status: String,
    pub securities: Vec<NewsSecurityContext>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewsSecurityContext {
    pub security_id: String,
    pub mapping_status: String,
    pub activity_status: String,
    pub residual_status: String,
    pub price_context: Option<super::market_features::PriceContext>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportReadContext {
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub input_manifest_id: Uuid,
}
impl ReportReadContext {
    pub fn validate_report(&self, r: &CandidateReport) -> Result<()> {
        super::time::validate_timestamp(self.as_of, "as_of")?;
        if self.as_of != r.as_of
            || self.mode != r.mode
            || self.input_manifest_id != r.input_manifest_id
        {
            return Err(DomainError::new(
                "context_conflict",
                "report",
                "report cutoff, mode and input identity must match",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReportInputQuality {
    pub news_scanned: usize,
    pub news_rejected: usize,
    pub market_scanned: usize,
    pub market_rejected: usize,
}

pub fn summarize(
    request: &DailyReportRequest,
    input_hash: &str,
    quality: &ReportInputQuality,
    news: &super::news_result::NewsRunResult,
    market: &super::market_result::MarketRunResult,
) -> Result<(ReportSummary, Vec<NewsMarketContext>)> {
    request.validate()?;
    if !news.run.sealed
        || !market.run.sealed
        || news.run.input_manifest_id != request.input_manifest_id
        || market.run.input_manifest_id != request.input_manifest_id
        || news.run.as_of != request.as_of
        || news.run.mode != request.mode
        || market.run.as_of != request.as_of
        || market.run.session_date != request.session_date
        || quality.market_scanned
            != market
                .features
                .coverage
                .iter()
                .map(|d| d.observed_rows)
                .sum::<usize>()
        || quality.news_scanned != news.run.article_count + quality.news_rejected
        || news.candidates.len() != news.run.candidate_count
        || market.features.features.len() != market.run.security_count
    {
        return Err(DomainError::new(
            "context_conflict",
            "components",
            "sealed report components and source counts must match",
        ));
    }
    let stocks = market
        .features
        .features
        .iter()
        .map(|s| (s.security_id.as_str(), s))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut contexts = Vec::new();
    let mut responses = std::collections::BTreeMap::new();
    let mut unmapped = 0;
    for candidate in &news.candidates {
        let mut codes = std::collections::BTreeMap::<String, String>::new();
        for entity in &candidate.content.entities {
            if entity.status != "ambiguous" && entity.securities.len() == 1 {
                let code = entity.securities[0].clone();
                let old = codes.entry(code).or_insert_with(|| entity.status.clone());
                if entity.status == "explicit"
                    || (entity.status == "verified" && *old != "explicit")
                {
                    *old = entity.status.clone();
                }
            }
        }
        let mut securities = Vec::new();
        let mut anomaly = false;
        let mut fully_evaluated = true;
        for (security_id, mapping_status) in codes {
            let stock = stocks.get(security_id.as_str());
            let activity_status = stock.map_or("not_in_input", |s| s.activity.status.as_str());
            let residual_status = stock
                .and_then(|s| s.residuals.last())
                .map_or("not_in_input", |r| r.status.as_str());
            anomaly |= activity_status == "anomaly" || residual_status == "anomaly";
            fully_evaluated &= ["normal", "anomaly"].contains(&activity_status)
                && ["normal", "anomaly"].contains(&residual_status);
            securities.push(NewsSecurityContext {
                security_id,
                mapping_status,
                activity_status: activity_status.into(),
                residual_status: residual_status.into(),
                price_context: stock.map(|s| s.price_context.clone()),
            });
        }
        let response = if securities.is_empty() {
            unmapped += 1;
            "not_evaluable_no_mapping"
        } else if anomaly {
            "anomaly_observed"
        } else if fully_evaluated {
            "no_registered_anomaly"
        } else {
            "partially_evaluated"
        };
        *responses.entry(response.to_string()).or_insert(0) += 1;
        contexts.push(NewsMarketContext {
            ordinal: candidate.ordinal,
            event_id: candidate.event_id.clone(),
            response_status: response.into(),
            securities,
        });
    }
    fn counts<'a>(
        values: impl Iterator<Item = &'a str>,
    ) -> std::collections::BTreeMap<String, usize> {
        let mut result = std::collections::BTreeMap::new();
        for s in values {
            *result.entry(s.into()).or_insert(0) += 1;
        }
        result
    }
    let activity_statuses = counts(
        market
            .features
            .features
            .iter()
            .map(|s| s.activity.status.as_str()),
    );
    let return_statuses = counts(
        market
            .features
            .features
            .iter()
            .map(|s| s.price_return.status.as_str()),
    );
    let residual_statuses = counts(market.features.features.iter().map(|s| {
        s.residuals
            .last()
            .map_or("not_evaluated", |r| r.status.as_str())
    }));
    let unavailable = |values: &std::collections::BTreeMap<String, usize>, allowed: &[&str]| {
        values
            .iter()
            .filter(|(k, _)| !allowed.contains(&k.as_str()))
            .map(|(k, v)| format!("{k}:{v}"))
            .collect::<Vec<_>>()
    };
    let activity_reasons = unavailable(&activity_statuses, &["normal", "anomaly"]);
    let return_reasons = unavailable(&return_statuses, &["qualified"]);
    let news_reasons = if news.similarities.status == "complete" {
        vec![]
    } else {
        vec![format!("similarity_{}", news.similarities.status)]
    };
    let graph_reasons = if market.graph.status != "complete" {
        vec![market.graph.status.clone()]
    } else if market.graph.null.status != "complete" {
        vec![
            market
                .graph
                .null
                .reason
                .clone()
                .unwrap_or_else(|| market.graph.null.status.clone()),
        ]
    } else {
        vec![]
    };
    let mut quality_reasons = Vec::new();
    if quality.news_rejected > 0 {
        quality_reasons.push(format!("news_rejected:{}", quality.news_rejected));
    }
    if quality.market_rejected > 0 {
        quality_reasons.push(format!("market_rejected:{}", quality.market_rejected));
    }
    let partial = !news_reasons.is_empty()
        || !activity_reasons.is_empty()
        || !return_reasons.is_empty()
        || !graph_reasons.is_empty()
        || !quality_reasons.is_empty();
    let status = |reasons: Vec<String>| ComponentStatus {
        status: if reasons.is_empty() {
            "complete"
        } else {
            "partial"
        }
        .into(),
        reasons,
    };
    let summary = ReportSummary {
        execution_status: "succeeded".into(),
        overall_status: if partial { "partial" } else { "complete" }.into(),
        news_status: status(news_reasons),
        activity_status: status(activity_reasons),
        return_status: status(return_reasons),
        graph_status: status(graph_reasons),
        data_quality: status(quality_reasons),
        research_eligibility: ComponentStatus {
            status: "blocked".into(),
            reasons: market.capabilities.limitations.clone(),
        },
        counts: ReportCounts {
            source_news_articles: news.run.article_count,
            news_candidates: news.candidates.len(),
            unclassified: news
                .candidates
                .iter()
                .filter(|c| c.content.kind.is_none())
                .count(),
            title_only: news
                .candidates
                .iter()
                .filter(|c| c.content.title_only)
                .count(),
            unmapped,
            news_response_counts: responses,
            securities: market.features.features.len(),
            activity_statuses,
            return_statuses,
            residual_statuses,
            graph_candidates: market.graph.candidate_count,
            edges: market.graph.edges.len(),
            groups: market.graph.groups.len(),
        },
        news_content_hash: news
            .run
            .content_hash
            .clone()
            .ok_or_else(|| DomainError::invalid("news", "missing sealed hash"))?,
        market_content_hash: market
            .run
            .content_hash
            .clone()
            .ok_or_else(|| DomainError::invalid("market", "missing sealed hash"))?,
        input_content_hash: input_hash.into(),
    };
    Ok((summary, contexts))
}
