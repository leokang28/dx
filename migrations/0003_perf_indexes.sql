-- Partial composite index on `daily_brief` for trading-day queries ordered by
-- `market_session_date` (used by rotation, scorecard, macro history, recognition profiles,
-- and stock X-Ray mainline hits). Preserves the 4-table lean schema (`schema_version = 3.0.0`).

CREATE INDEX IF NOT EXISTS daily_brief_trading_session_idx
    ON daily_brief (market_session_date DESC, ingested_at DESC)
    WHERE is_trading_day = true;
