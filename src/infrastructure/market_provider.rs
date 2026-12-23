//! Unified upstream market data contract adapter (RFC-0008 §2.1 & §3.5):
//! 1. `MarketSqlProfile`: single-source-of-truth SQL dialect selector supporting both the local
//!    legacy `ifind_db` schema (`public.stock_daily`, `public.tradingdays`, ...) and the canonical
//!    BYO-Data `dx-market-contract v1` views (`v_dx_trading_days`, `v_dx_stock_info`,
//!    `v_dx_stock_daily`, `v_dx_index_daily`, `v_dx_stock_minute`).
//! 2. `MarketReadHttpClient`: optional HTTP read-only `MarketRead v1` client reusing
//!    `OutboundHttpClient` (TLS/Auth/Keep-Alive/CircuitBreaker), strictly enforcing
//!    `price_basis == "raw"` and normalizing `turnover_unit` (`"decimal"` -> `"percent"`).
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MarketSqlProfile {
    /// Legacy local `ifind_db` table/column names (default for 100% backward compatibility).
    #[default]
    IfindLegacy,
    /// Canonical BYO-Data contract views (`v_dx_*`, RFC-0008 §2.1).
    DxContractV1,
}

impl MarketSqlProfile {
    pub fn from_binding(binding: &CapabilityBinding) -> Self {
        match binding.provider {
            CapabilityProvider::DxContractV1 => Self::DxContractV1,
            _ => Self::IfindLegacy,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::IfindLegacy => "ifind_legacy",
            Self::DxContractV1 => "dx_contract_v1",
        }
    }

    /// Trading calendar range query (`$1: NaiveDate`, `$2: NaiveDate`) -> `NaiveDate`.
    pub fn trading_days_range_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT days FROM public.tradingdays
                 WHERE days >= $1 AND days <= $2 AND days = tradingdays
                 ORDER BY days"
            }
            Self::DxContractV1 => {
                "SELECT trade_date AS days FROM v_dx_trading_days
                 WHERE trade_date >= $1 AND trade_date <= $2 AND is_open = true
                 ORDER BY trade_date"
            }
        }
    }

    /// Full security master table -> `(code, name, exchange, industry, status, list_date, delist_date)`.
    pub fn stock_info_all_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT code, coalesce(name,'') AS name, coalesce(exchange,'') AS exchange,
                        coalesce(industry,'') AS industry, coalesce(status,'') AS status,
                        list_date, delist_date
                 FROM public.stock_info ORDER BY code"
            }
            Self::DxContractV1 => {
                "SELECT security_id AS code, coalesce(security_name,'') AS name,
                        coalesce(exchange,'') AS exchange, coalesce(industry,'') AS industry,
                        coalesce(status,'在市') AS status, list_date, delist_date
                 FROM v_dx_stock_info ORDER BY security_id"
            }
        }
    }

    /// Index daily bars (`$1: &[String]`, `$2: NaiveDate`, `$3: NaiveDate`).
    pub fn index_daily_range_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT time::date AS d, code,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(volume, 0)::bigint AS volume,
                        coalesce(amount, 0.0)::float8 AS amount
                 FROM public.index_daily
                 WHERE code = ANY($1) AND time >= $2::timestamp AND time < $3::timestamp"
            }
            Self::DxContractV1 => {
                "SELECT trade_date AS d, index_code AS code,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(volume, 0)::bigint AS volume,
                        coalesce(amount, 0.0)::float8 AS amount
                 FROM v_dx_index_daily
                 WHERE index_code = ANY($1) AND trade_date >= $2 AND trade_date < $3"
            }
        }
    }

    /// Full-market daily bars in `[bar_start, bar_end)` (`$1: NaiveDate`, `$2: NaiveDate`).
    pub fn stock_daily_window_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT time::date AS d, code,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 0.0)::float8 AS adj_factor,
                        coalesce(volume, 0)::bigint AS volume,
                        coalesce(amount, 0.0)::float8 AS amount,
                        turnover::float8 AS turnover,
                        floatcapital::float8 AS float_cap_cny
                 FROM public.stock_daily
                 WHERE time >= $1::timestamp AND time < $2::timestamp"
            }
            Self::DxContractV1 => {
                "SELECT trade_date AS d, security_id AS code,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 1.0)::float8 AS adj_factor,
                        coalesce(volume, 0)::bigint AS volume,
                        coalesce(amount, 0.0)::float8 AS amount,
                        turnover_pct::float8 AS turnover,
                        float_cap_cny::float8 AS float_cap_cny
                 FROM v_dx_stock_daily
                 WHERE trade_date >= $1 AND trade_date < $2"
            }
        }
    }

    /// Code-filtered daily bars (`$1: &[String]`, `$2: NaiveDate`, `$3: NaiveDate`).
    pub fn stock_daily_for_codes_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT code, time::date AS d,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 1.0)::float8 AS adj_factor
                 FROM public.stock_daily
                 WHERE code = ANY($1) AND time >= $2::timestamp AND time < $3::timestamp
                 ORDER BY code, time"
            }
            Self::DxContractV1 => {
                "SELECT security_id AS code, trade_date AS d,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 1.0)::float8 AS adj_factor
                 FROM v_dx_stock_daily
                 WHERE security_id = ANY($1) AND trade_date >= $2 AND trade_date < $3
                 ORDER BY security_id, trade_date"
            }
        }
    }

    /// Latest available daily bar date in `[from, to)` (`$1: NaiveDate`, `$2: NaiveDate`).
    pub fn latest_bar_date_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT max(time)::date FROM public.stock_daily
                 WHERE time >= $1::timestamp AND time < $2::timestamp"
            }
            Self::DxContractV1 => {
                "SELECT max(trade_date) FROM v_dx_stock_daily
                 WHERE trade_date >= $1 AND trade_date < $2"
            }
        }
    }

    /// Single-stock daily OHLCV history (`$1: code`, `$2: start_d`, `$3: end_d`).
    pub fn single_stock_daily_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT time::date AS d,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 1.0)::float8 AS adj_factor,
                        coalesce(volume, 0)::bigint AS volume,
                        coalesce(amount, 0.0)::float8 AS amount,
                        turnover::float8 AS turnover
                 FROM public.stock_daily
                 WHERE code = $1 AND time >= $2::timestamp AND time < $3::timestamp
                 ORDER BY time ASC"
            }
            Self::DxContractV1 => {
                "SELECT trade_date AS d,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 1.0)::float8 AS adj_factor,
                        coalesce(volume, 0)::bigint AS volume,
                        coalesce(amount, 0.0)::float8 AS amount,
                        turnover_pct::float8 AS turnover
                 FROM v_dx_stock_daily
                 WHERE security_id = $1 AND trade_date >= $2 AND trade_date < $3
                 ORDER BY trade_date ASC"
            }
        }
    }

    /// Single-index close history (`$1: index_code`, `$2: start_d`, `$3: end_d`).
    pub fn single_index_close_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT time::date AS d, coalesce(close, 0.0)::float8 AS close
                 FROM public.index_daily
                 WHERE code = $1 AND time >= $2::timestamp AND time < $3::timestamp
                 ORDER BY time ASC"
            }
            Self::DxContractV1 => {
                "SELECT trade_date AS d, coalesce(close, 0.0)::float8 AS close
                 FROM v_dx_index_daily
                 WHERE index_code = $1 AND trade_date >= $2 AND trade_date < $3
                 ORDER BY trade_date ASC"
            }
        }
    }

    /// Batch `(trade_date, security_id)` daily OHLC + adj_factor lookup for scorecard verification
    /// (`$1: &[NaiveDate]`, `$2: &[String]`, `$3: NaiveDate`, `$4: NaiveDate`).
    pub fn scorecard_daily_batch_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT s.code,
                        s.time::date AS d,
                        coalesce(s.open, 0.0)::float8 AS open,
                        coalesce(s.high, 0.0)::float8 AS high,
                        coalesce(s.close, 0.0)::float8 AS close,
                        coalesce(s.adj_factor, 1.0)::float8 AS adj_factor
                 FROM unnest($1::date[], $2::text[]) AS k(d, c)
                 JOIN public.stock_daily s ON s.time = k.d::timestamp AND s.code = k.c
                 WHERE s.time >= $3::timestamp AND s.time <= $4::timestamp"
            }
            Self::DxContractV1 => {
                "SELECT s.security_id AS code,
                        s.trade_date AS d,
                        coalesce(s.open, 0.0)::float8 AS open,
                        coalesce(s.high, 0.0)::float8 AS high,
                        coalesce(s.close, 0.0)::float8 AS close,
                        coalesce(s.adj_factor, 1.0)::float8 AS adj_factor
                 FROM unnest($1::date[], $2::text[]) AS k(d, c)
                 JOIN v_dx_stock_daily s ON s.trade_date = k.d AND s.security_id = k.c
                 WHERE s.trade_date >= $3 AND s.trade_date <= $4"
            }
        }
    }

    /// Lightweight open/close quote lookup for watchlist reconciliation (`$1: &[String]`, `$2: start_d`, `$3: end_d`).
    pub fn session_quotes_range_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT code, time::date AS d,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 1.0)::float8 AS adj_factor
                 FROM public.stock_daily
                 WHERE code = ANY($1) AND time >= $2::timestamp AND time < $3::timestamp
                 ORDER BY code, time ASC"
            }
            Self::DxContractV1 => {
                "SELECT security_id AS code, trade_date AS d,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 1.0)::float8 AS adj_factor
                 FROM v_dx_stock_daily
                 WHERE security_id = ANY($1) AND trade_date >= $2 AND trade_date < $3
                 ORDER BY security_id, trade_date ASC"
            }
        }
    }

    /// Lightweight low/close anchor lookup for watchlist MA5/low cards (`$1: &[String]`, `$2: start_d`, `$3: end_d`).
    pub fn execution_anchors_range_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT code, time::date AS d,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 1.0)::float8 AS adj_factor
                 FROM public.stock_daily
                 WHERE code = ANY($1) AND time >= $2::timestamp AND time < $3::timestamp
                 ORDER BY code, time ASC"
            }
            Self::DxContractV1 => {
                "SELECT security_id AS code, trade_date AS d,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 1.0)::float8 AS adj_factor
                 FROM v_dx_stock_daily
                 WHERE security_id = ANY($1) AND trade_date >= $2 AND trade_date < $3
                 ORDER BY security_id, trade_date ASC"
            }
        }
    }

    /// Post-close 1-minute bars for a trading day (`$1: &[String]`, `$2: NaiveDateTime`, `$3: NaiveDateTime`).
    pub fn stock_minute_day_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT code,
                        (EXTRACT(HOUR FROM time)::int * 60 + EXTRACT(MINUTE FROM time)::int) AS min_of_day,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(amount, 0.0)::float8 AS amount
                 FROM public.stock_minute
                 WHERE code = ANY($1)
                   AND time >= $2::timestamp
                   AND time <= $3::timestamp
                 ORDER BY code, time ASC"
            }
            Self::DxContractV1 => {
                "SELECT security_id AS code,
                        (EXTRACT(HOUR FROM bar_time)::int * 60 + EXTRACT(MINUTE FROM bar_time)::int) AS min_of_day,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(amount, 0.0)::float8 AS amount
                 FROM v_dx_stock_minute
                 WHERE security_id = ANY($1)
                   AND bar_time >= $2::timestamp
                   AND bar_time <= $3::timestamp
                 ORDER BY security_id, bar_time ASC"
            }
        }
    }

    /// Earliest / latest date probes on `stock_minute` using a liquid benchmark code.
    pub fn stock_minute_min_date_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT min(time)::date FROM public.stock_minute WHERE code = '000001.SZ'"
            }
            Self::DxContractV1 => {
                "SELECT min(bar_time)::date FROM v_dx_stock_minute WHERE security_id = '000001.SZ'"
            }
        }
    }

    pub fn stock_minute_max_date_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT max(time)::date FROM public.stock_minute WHERE code = '000001.SZ'"
            }
            Self::DxContractV1 => {
                "SELECT max(bar_time)::date FROM v_dx_stock_minute WHERE security_id = '000001.SZ'"
            }
        }
    }

    /// Health & contract verification probes for `dx verify-deps`.
    pub fn verify_trading_days_probe_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT count(*)::bigint, max(days) FROM public.tradingdays WHERE days = tradingdays"
            }
            Self::DxContractV1 => {
                "SELECT count(*)::bigint, max(trade_date) FROM v_dx_trading_days WHERE is_open = true"
            }
        }
    }

    pub fn verify_stock_daily_probe_sql(self) -> &'static str {
        match self {
            Self::IfindLegacy => {
                "SELECT max(time)::date,
                        count(*) FILTER (
                            WHERE close <= 0 OR coalesce(adj_factor, 1.0) <= 0 OR coalesce(amount, 0) < 0
                        )::bigint
                 FROM public.stock_daily
                 WHERE time >= now() - interval '14 days'"
            }
            Self::DxContractV1 => {
                "SELECT max(trade_date),
                        count(*) FILTER (
                            WHERE close <= 0 OR coalesce(adj_factor, 1.0) <= 0 OR coalesce(amount, 0) < 0
                        )::bigint
                 FROM v_dx_stock_daily
                 WHERE trade_date >= (now() - interval '14 days')::date"
            }
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        routing::{get, post},
    };

    #[test]
    fn sql_profile_switches_cleanly_between_ifind_legacy_and_dx_contract_v1() {
        assert!(
            MarketSqlProfile::IfindLegacy
                .stock_daily_window_sql()
                .contains("public.stock_daily")
        );
        assert!(
            MarketSqlProfile::DxContractV1
                .stock_daily_window_sql()
                .contains("v_dx_stock_daily")
        );
        assert!(
            MarketSqlProfile::DxContractV1
                .trading_days_range_sql()
                .contains("v_dx_trading_days")
        );
        assert!(
            MarketSqlProfile::DxContractV1
                .stock_info_all_sql()
                .contains("v_dx_stock_info")
        );
        assert!(
            MarketSqlProfile::DxContractV1
                .scorecard_daily_batch_sql()
                .contains("v_dx_stock_daily")
        );
        assert!(
            MarketSqlProfile::DxContractV1
                .stock_minute_day_sql()
                .contains("v_dx_stock_minute")
        );
        assert!(
            MarketSqlProfile::DxContractV1
                .verify_trading_days_probe_sql()
                .contains("v_dx_trading_days")
        );
    }

    #[test]
    fn no_hardcoded_legacy_market_tables_outside_market_provider() {
        let forbidden = [
            "public.stock_daily",
            "public.stock_info",
            "public.tradingdays",
            "public.index_daily",
            "public.stock_minute",
        ];
        fn walk_rs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_dir() {
                    walk_rs(&p, out);
                } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        walk_rs(std::path::Path::new("src"), &mut files);
        let mut violations = Vec::new();
        for f in files {
            if f.ends_with("src/infrastructure/market_provider.rs") {
                continue;
            }
            let raw = std::fs::read_to_string(&f).unwrap_or_default();
            for (idx, line) in raw.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with("//") {
                    continue;
                }
                for pat in forbidden {
                    if trimmed.contains(pat) {
                        violations.push(format!("{}:{}: {}", f.display(), idx + 1, trimmed));
                    }
                }
            }
        }
        assert!(
            violations.is_empty(),
            "All upstream market SQL queries MUST go through MarketSqlProfile; found hardcoded legacy table references:\n{}",
            violations.join("\n")
        );
    }

    #[tokio::test]
    async fn market_read_v1_validates_raw_price_basis_and_normalizes_decimal_turnover() {
        let app = Router::new()
            .route(
                "/v1/market/trading-days",
                get(|| async {
                    Json(serde_json::json!({"trading_days": ["2026-12-22", "2026-12-23"]}))
                }),
            )
            .route(
                "/v1/market/daily-bars",
                post(|| async {
                    Json(serde_json::json!({
                        "price_basis": "raw",
                        "turnover_unit": "decimal",
                        "items": [{
                            "security_id": "000001.SZ",
                            "trade_date": "2026-12-23",
                            "open": 10.0, "high": 11.0, "low": 9.9, "close": 11.0,
                            "adj_factor": 1.25, "volume": 5000000, "amount": 54000000.0,
                            "turnover": 0.052, "float_cap_cny": 12000000000.0
                        }]
                    }))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let h = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client =
            MarketReadHttpClient::from_url(&format!("http://{addr}"), OutboundAuth::None).unwrap();
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let days = client.fetch_trading_days(d1, d2).await.unwrap();
        assert_eq!(days, vec![d1, d2]);

        let bars = client
            .fetch_daily_bars(&["000001.SZ".into()], d1, d2)
            .await
            .unwrap();
        let bar = bars["000001.SZ"][&d2];
        assert!(
            (bar.turnover.unwrap() - 5.2).abs() < 1e-9,
            "decimal 0.052 must normalize to 5.2%"
        );
        h.abort();

        // Non-raw adjusted prices must be rejected.
        let bad_app = Router::new().route(
            "/v1/market/daily-bars",
            post(|| async { Json(serde_json::json!({"price_basis": "qfq", "items": []})) }),
        );
        let l2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a2 = l2.local_addr().unwrap();
        let h2 = tokio::spawn(async move {
            let _ = axum::serve(l2, bad_app).await;
        });
        let c2 =
            MarketReadHttpClient::from_url(&format!("http://{a2}"), OutboundAuth::None).unwrap();
        assert!(
            c2.fetch_daily_bars(&["000001.SZ".into()], d1, d2)
                .await
                .is_err()
        );
        h2.abort();
    }
}
