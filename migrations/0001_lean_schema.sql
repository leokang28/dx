-- DX Lean Post-Close Terminal Schema (4 Purpose-Built Native Tables)
-- Replaces the legacy 40-table M0-M5/backtest schema and polymorphic fact_version bucket.
--
-- Tables:
--   1. schema_identity   : schema family & version marker
--   2. cls_concept_board : fine-grained Cailianpress concept boards & constituent lists
--   3. news_enrichment   : CDC-enriched news articles (deterministic + semantic RAG links)
--   4. daily_brief       : append-only sealed daily post-close linkage briefs + fast rotation summary

CREATE TABLE IF NOT EXISTS schema_identity (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    schema_family text NOT NULL CHECK (schema_family = 'dx-v2'),
    schema_version text NOT NULL DEFAULT '3.0.0',
    initialized_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

INSERT INTO schema_identity (singleton, schema_family, schema_version)
VALUES (true, 'dx-v2', '3.0.0')
ON CONFLICT (singleton) DO UPDATE
    SET schema_version = EXCLUDED.schema_version;

CREATE OR REPLACE FUNCTION dx_forbid_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'append-only post-close table % cannot be updated or deleted', TG_TABLE_NAME
        USING ERRCODE = '55000';
END;
$$;

CREATE TABLE IF NOT EXISTS cls_concept_board (
    board_code text PRIMARY KEY CHECK (length(trim(board_code)) > 0),
    board_name text NOT NULL CHECK (length(trim(board_name)) > 0),
    is_thematic_concept boolean NOT NULL DEFAULT true,
    member_count integer NOT NULL CHECK (member_count >= 0),
    core_count integer NOT NULL DEFAULT 0 CHECK (core_count >= 0),
    members jsonb NOT NULL CHECK (jsonb_typeof(members) = 'array'),
    content_hash text NOT NULL CHECK (length(content_hash) = 64),
    captured_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

CREATE INDEX IF NOT EXISTS cls_concept_board_thematic_idx
    ON cls_concept_board (board_code)
    WHERE is_thematic_concept AND member_count BETWEEN 3 AND 400;

CREATE TABLE IF NOT EXISTS news_enrichment (
    public_id text PRIMARY KEY CHECK (length(trim(public_id)) > 0),
    source text NOT NULL CHECK (length(trim(source)) > 0),
    published_at timestamptz NOT NULL,
    level text NOT NULL CHECK (length(trim(level)) > 0),
    primary_topic text NOT NULL DEFAULT '其他',
    title text NOT NULL,
    rule_version text NOT NULL CHECK (length(trim(rule_version)) > 0),
    semantic_provider text,
    enrichment_json jsonb NOT NULL CHECK (jsonb_typeof(enrichment_json) = 'object'),
    content_hash text NOT NULL CHECK (length(content_hash) = 64),
    enriched_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

CREATE INDEX IF NOT EXISTS news_enrichment_published_at_idx
    ON news_enrichment (published_at DESC);

CREATE TABLE IF NOT EXISTS daily_brief (
    id uuid PRIMARY KEY,
    report_date date NOT NULL,
    market_session_date date NOT NULL,
    is_trading_day boolean NOT NULL DEFAULT true,
    as_of timestamptz NOT NULL,
    as_of_shanghai text NOT NULL,
    revision_key text NOT NULL CHECK (length(trim(revision_key)) > 0),
    brief_version text NOT NULL CHECK (length(trim(brief_version)) > 0),
    up_count integer NOT NULL DEFAULT 0,
    down_count integer NOT NULL DEFAULT 0,
    limit_up_approx_count integer NOT NULL DEFAULT 0,
    total_amount_billion_cny double precision NOT NULL DEFAULT 0.0,
    equal_weight_mean_ret double precision,
    top_concept text,
    evening_news_total integer NOT NULL DEFAULT 0,
    rotation_summary jsonb NOT NULL DEFAULT '[]'::jsonb
        CHECK (jsonb_typeof(rotation_summary) = 'array'),
    brief_json jsonb NOT NULL CHECK (jsonb_typeof(brief_json) = 'object'),
    content_hash text NOT NULL CHECK (length(content_hash) = 64),
    ingested_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (report_date, revision_key, brief_version)
);

CREATE INDEX IF NOT EXISTS daily_brief_latest_by_date_idx
    ON daily_brief (report_date DESC, ingested_at DESC);

DROP TRIGGER IF EXISTS daily_brief_append_only ON daily_brief;
CREATE TRIGGER daily_brief_append_only
    BEFORE UPDATE OR DELETE ON daily_brief
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_mutation();
