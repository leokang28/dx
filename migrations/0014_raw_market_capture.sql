-- Evidence awaiting price/session interpretation is deliberately outside the
-- normalized fact tables and cannot be selected by dataset manifests.
CREATE TABLE raw_market_capture (
    id uuid PRIMARY KEY,
    source text NOT NULL CHECK (source='market.postgres.stock_daily'),
    source_time timestamp NOT NULL,
    code text NOT NULL,
    projection_version text NOT NULL,
    raw_payload text NOT NULL CHECK (octet_length(raw_payload)<=1048576),
    raw_hash text NOT NULL CHECK (raw_hash ~ '^[0-9a-f]{64}$'),
    captured_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE(source, source_time, code, projection_version, raw_hash)
);
CREATE TABLE raw_market_batch (
    id uuid PRIMARY KEY,
    source text NOT NULL CHECK (source='market.postgres.stock_daily'),
    window_start date NOT NULL,
    window_end date NOT NULL CHECK (window_end>window_start AND window_end-window_start<=7),
    cursor_before jsonb NOT NULL,
    cursor_after jsonb NOT NULL,
    exhausted boolean NOT NULL,
    status text NOT NULL CHECK (status IN ('partial','failed')),
    accepted integer NOT NULL CHECK (accepted>=0),
    duplicate integer NOT NULL CHECK (duplicate>=0),
    error_code text CHECK (error_code IN ('transport','capability_missing','capacity_exceeded','invalid_schema')),
    coverage_limitation text NOT NULL,
    captured_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK ((status='failed')=(error_code IS NOT NULL)),
    CHECK (status<>'failed' OR (accepted=0 AND duplicate=0 AND NOT exhausted AND cursor_before=cursor_after))
);
CREATE TABLE raw_market_batch_member (
    batch_id uuid NOT NULL REFERENCES raw_market_batch(id) DEFERRABLE INITIALLY DEFERRED,
    ordinal integer NOT NULL CHECK (ordinal>=0 AND ordinal<32),
    capture_id uuid NOT NULL REFERENCES raw_market_capture(id),
    PRIMARY KEY(batch_id,ordinal)
);
CREATE TRIGGER raw_market_capture_immutable BEFORE UPDATE OR DELETE ON raw_market_capture FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER raw_market_batch_immutable BEFORE UPDATE OR DELETE ON raw_market_batch FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER raw_market_member_immutable BEFORE UPDATE OR DELETE ON raw_market_batch_member FOR EACH ROW EXECUTE FUNCTION reject_mutation();
