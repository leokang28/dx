-- Reference BYO-Data SQL views adapting an `ifind_db`-style market database to the canonical
-- `dx-market-contract v1` read-only interface (RFC-0008 §2.1).
--
-- Deployers with custom PostgreSQL schemas can adapt the SELECT bodies below while keeping
-- view names and column types fixed, then set `provider = "dx_contract_v1"` in `dx-deploy.toml`.

CREATE OR REPLACE VIEW v_dx_trading_days AS
SELECT
    days::date AS trade_date,
    (days = tradingdays) AS is_open
FROM public.tradingdays;

CREATE OR REPLACE VIEW v_dx_stock_info AS
SELECT
    code::text AS security_id,
    coalesce(name, '')::text AS security_name,
    coalesce(exchange, '')::text AS exchange,
    coalesce(industry, '')::text AS industry,
    coalesce(status, '在市')::text AS status,
    list_date::date AS list_date,
    delist_date::date AS delist_date
FROM public.stock_info;

CREATE OR REPLACE VIEW v_dx_stock_daily AS
SELECT
    code::text AS security_id,
    time::date AS trade_date,
    open::float8 AS open,
    high::float8 AS high,
    low::float8 AS low,
    close::float8 AS close,
    coalesce(adj_factor, 1.0)::float8 AS adj_factor,
    coalesce(volume, 0)::bigint AS volume,
    coalesce(amount, 0.0)::float8 AS amount,
    turnover::float8 AS turnover_pct,
    floatcapital::float8 AS float_cap_cny
FROM public.stock_daily;

CREATE OR REPLACE VIEW v_dx_index_daily AS
SELECT
    code::text AS index_code,
    time::date AS trade_date,
    open::float8 AS open,
    high::float8 AS high,
    low::float8 AS low,
    close::float8 AS close,
    coalesce(volume, 0)::bigint AS volume,
    coalesce(amount, 0.0)::float8 AS amount
FROM public.index_daily;

CREATE OR REPLACE VIEW v_dx_stock_minute AS
SELECT
    code::text AS security_id,
    time::date AS trade_date,
    time::time AS bar_time,
    open::float8 AS open,
    high::float8 AS high,
    low::float8 AS low,
    close::float8 AS close,
    coalesce(volume, 0)::float8 AS volume,
    coalesce(amount, 0.0)::float8 AS amount
FROM public.stock_minute;
