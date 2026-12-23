//! Optional HTTP read-only `MarketRead v1` client (RFC-0008 §3.5).
use crate::{
    application::error::Result,
    domain::{error::DomainError, market_catalog::CompactDailyBar, microstructure::MinuteBar},
    infrastructure::{
        deploy_config::{CapabilityBinding, CapabilityMode},
        http_client::{OutboundAuth, OutboundHttpClient, OutboundRetryPolicy},
        ports::CapabilityProvider,
    },
};
use chrono::NaiveDate;
use serde::Deserialize;
use std::{collections::HashMap, time::Duration};

/// Optional HTTP read-only `MarketRead v1` client (RFC-0008 §3.5) for deployments that expose
/// market data over HTTP/HTTPS instead of direct SQL connections.
#[derive(Clone, Debug)]
pub struct MarketReadHttpClient {
    client: OutboundHttpClient,
}

impl MarketReadHttpClient {
    pub fn from_url(raw_url: &str, auth: OutboundAuth) -> Result<Self> {
        let client = OutboundHttpClient::new(
            raw_url,
            auth,
            OutboundRetryPolicy {
                timeout: Duration::from_secs(20),
                max_retries: 2,
                base_backoff: Duration::from_millis(200),
                cb_threshold: 5,
                cb_cooldown: Duration::from_secs(30),
            },
        )?;
        Ok(Self { client })
    }

    pub fn from_binding(binding: &CapabilityBinding) -> Option<Self> {
        if binding.mode == CapabilityMode::Disabled
            || binding.provider != CapabilityProvider::MarketReadV1
        {
            return None;
        }
        let url = binding
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        if let Some(ref tok_env) = binding.token_env
            && !tok_env.trim().is_empty()
            && binding.resolved_token().is_none()
        {
            return None;
        }
        let client =
            OutboundHttpClient::new(url, binding.to_outbound_auth(), binding.to_retry_policy())
                .ok()?;
        Some(Self { client })
    }

    pub async fn fetch_trading_days(
        &self,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<NaiveDate>> {
        let path = format!("/v1/market/trading-days?from={from}&to={to}");
        let resp = self.client.request("GET", &path, None, &[]).await?;
        if resp.status != 200 {
            return Err(DomainError::new(
                "upstream_error",
                "market_read_v1",
                "GET /v1/market/trading-days returned non-200 status",
            )
            .into());
        }
        #[derive(Deserialize)]
        struct Resp {
            #[serde(default)]
            trading_days: Vec<NaiveDate>,
        }
        let parsed: Resp = serde_json::from_slice(&resp.body).map_err(|_| {
            DomainError::new(
                "upstream_decode",
                "market_read_v1",
                "invalid trading-days JSON",
            )
        })?;
        Ok(parsed.trading_days)
    }

    /// Fetch daily bars enforcing `price_basis == "raw"` and explicit `turnover_unit` normalization.
    pub async fn fetch_daily_bars(
        &self,
        codes: &[String],
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<HashMap<String, HashMap<NaiveDate, CompactDailyBar>>> {
        let body = serde_json::to_vec(&serde_json::json!({
            "security_ids": codes,
            "from": from.to_string(),
            "to": to.to_string(),
        }))
        .expect("valid json");
        let resp = self
            .client
            .request("POST", "/v1/market/daily-bars", Some(&body), &[])
            .await?;
        if resp.status != 200 {
            return Err(DomainError::new(
                "upstream_error",
                "market_read_v1",
                "POST /v1/market/daily-bars returned non-200 status",
            )
            .into());
        }
        #[derive(Deserialize)]
        struct WireBar {
            security_id: String,
            trade_date: NaiveDate,
            open: f64,
            high: f64,
            low: f64,
            close: f64,
            #[serde(default = "default_one")]
            adj_factor: f64,
            volume: i64,
            amount: f64,
            #[serde(default)]
            turnover: Option<f64>,
            #[serde(default)]
            float_cap_cny: Option<f64>,
        }
        fn default_one() -> f64 {
            1.0
        }
        #[derive(Deserialize)]
        struct Resp {
            price_basis: String,
            #[serde(default = "default_percent")]
            turnover_unit: String,
            #[serde(default)]
            items: Vec<WireBar>,
        }
        fn default_percent() -> String {
            "percent".into()
        }
        let parsed: Resp = serde_json::from_slice(&resp.body).map_err(|_| {
            DomainError::new(
                "upstream_decode",
                "market_read_v1",
                "invalid daily-bars JSON",
            )
        })?;
        if parsed.price_basis != "raw" {
            return Err(DomainError::invalid(
                "price_basis",
                &format!(
                    "MarketRead v1 requires raw unadjusted prices (price_basis='raw'), got '{}'",
                    parsed.price_basis
                ),
            )
            .into());
        }
        let turnover_scale = match parsed.turnover_unit.as_str() {
            "percent" => 1.0,
            "decimal" => 100.0,
            other => {
                return Err(DomainError::invalid(
                    "turnover_unit",
                    &format!(
                        "unsupported turnover_unit '{other}' (expected 'percent' or 'decimal')"
                    ),
                )
                .into());
            }
        };

        let mut out: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
        for b in parsed.items {
            if !b.close.is_finite()
                || b.close <= 0.0
                || !b.adj_factor.is_finite()
                || b.adj_factor <= 0.0
            {
                continue;
            }
            out.entry(b.security_id).or_default().insert(
                b.trade_date,
                CompactDailyBar {
                    open: b.open,
                    high: b.high,
                    low: b.low,
                    close: b.close,
                    adj_factor: b.adj_factor,
                    volume: b.volume,
                    amount: b.amount,
                    turnover: b
                        .turnover
                        .filter(|v| v.is_finite())
                        .map(|v| v * turnover_scale),
                    float_cap_cny: b.float_cap_cny.filter(|v| v.is_finite()),
                },
            );
        }
        Ok(out)
    }

    pub async fn fetch_minute_bars(
        &self,
        session_date: NaiveDate,
        codes: &[String],
    ) -> Result<HashMap<String, Vec<MinuteBar>>> {
        let body = serde_json::to_vec(&serde_json::json!({
            "trade_date": session_date.to_string(),
            "security_ids": codes,
        }))
        .expect("valid json");
        let resp = self
            .client
            .request("POST", "/v1/market/minute-bars", Some(&body), &[])
            .await?;
        if resp.status != 200 {
            return Err(DomainError::new(
                "upstream_error",
                "market_read_v1",
                "POST /v1/market/minute-bars returned non-200 status",
            )
            .into());
        }
        #[derive(Deserialize)]
        struct WireMin {
            security_id: String,
            bar_time: String, // "HH:MM:SS" or "HH:MM"
            open: f64,
            high: f64,
            low: f64,
            close: f64,
            amount: f64,
        }
        #[derive(Deserialize)]
        struct Resp {
            #[serde(default)]
            items: Vec<WireMin>,
        }
        let parsed: Resp = serde_json::from_slice(&resp.body).map_err(|_| {
            DomainError::new(
                "upstream_decode",
                "market_read_v1",
                "invalid minute-bars JSON",
            )
        })?;
        let mut out: HashMap<String, Vec<MinuteBar>> = HashMap::new();
        for m in parsed.items {
            let parts: Vec<&str> = m.bar_time.trim().split(':').collect();
            let (Some(h), Some(min)) = (
                parts.first().and_then(|s| s.parse::<u16>().ok()),
                parts.get(1).and_then(|s| s.parse::<u16>().ok()),
            ) else {
                continue;
            };
            out.entry(m.security_id).or_default().push(MinuteBar {
                minute_of_day: h * 60 + min,
                open: m.open,
                high: m.high,
                low: m.low,
                close: m.close,
                amount: m.amount,
            });
        }
        Ok(out)
    }

    /// Fetch index close history via optional `POST /v1/market/index-bars` (gracefully degrades
    /// to empty map when provider doesn't implement index bars).
    pub async fn fetch_index_closes(
        &self,
        index_code: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> HashMap<NaiveDate, f64> {
        let Ok(body) = serde_json::to_vec(&serde_json::json!({
            "codes": [index_code],
            "from": from,
            "to": to,
        })) else {
            return HashMap::new();
        };
        let Ok(resp) = self
            .client
            .request("POST", "/v1/market/index-bars", Some(&body), &[])
            .await
        else {
            return HashMap::new();
        };
        if resp.status != 200 {
            return HashMap::new();
        }
        #[derive(Deserialize)]
        struct Item {
            trade_date: NaiveDate,
            close: f64,
        }
        #[derive(Deserialize)]
        struct Resp {
            #[serde(default)]
            items: Vec<Item>,
        }
        let Ok(parsed) = serde_json::from_slice::<Resp>(&resp.body) else {
            return HashMap::new();
        };
        let mut mp = HashMap::with_capacity(parsed.items.len());
        for it in parsed.items {
            if it.close.is_finite() && it.close > 0.0 {
                mp.insert(it.trade_date, it.close);
            }
        }
        mp
    }
}
