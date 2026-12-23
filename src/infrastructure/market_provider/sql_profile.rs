//! Single-source-of-truth upstream SQL dialect selector (`legacy_ifind` vs `dx_contract_v1`).
use crate::infrastructure::{deploy_config::CapabilityBinding, ports::CapabilityProvider};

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
