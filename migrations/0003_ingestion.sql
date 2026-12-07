CREATE TABLE ingestion_batch (
    id uuid PRIMARY KEY,
    source text NOT NULL,
    cursor_before jsonb,
    cursor_after jsonb,
    exhausted boolean NOT NULL,
    coverage_start timestamptz NOT NULL,
    coverage_end timestamptz NOT NULL CHECK (coverage_end > coverage_start),
    status text NOT NULL CHECK (status IN ('complete','partial','failed')),
    accepted integer NOT NULL CHECK (accepted >= 0),
    duplicate integer NOT NULL CHECK (duplicate >= 0),
    quarantined integer NOT NULL CHECK (quarantined >= 0),
    error_code text,
    captured_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE TABLE batch_revision (
    batch_id uuid NOT NULL REFERENCES ingestion_batch(id) DEFERRABLE INITIALLY DEFERRED,
    ordinal integer NOT NULL CHECK (ordinal >= 0),
    revision_id uuid NOT NULL REFERENCES fact_revision(id),
    supplied_ingested_at timestamptz NOT NULL,
    PRIMARY KEY (batch_id, ordinal)
);
CREATE TABLE quarantine (
    batch_id uuid NOT NULL REFERENCES ingestion_batch(id) DEFERRABLE INITIALLY DEFERRED,
    ordinal integer NOT NULL,
    code text NOT NULL,
    field text NOT NULL,
    reason text NOT NULL,
    raw_record text NOT NULL,
    PRIMARY KEY (batch_id,ordinal)
);
-- Used to freeze collection evidence alongside a dataset, by source/window.
CREATE INDEX ingestion_batch_scope ON ingestion_batch(source,coverage_start,coverage_end,id);
CREATE TRIGGER ingestion_batch_immutable BEFORE UPDATE OR DELETE ON ingestion_batch FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER batch_revision_immutable BEFORE UPDATE OR DELETE ON batch_revision FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER quarantine_immutable BEFORE UPDATE OR DELETE ON quarantine FOR EACH ROW EXECUTE FUNCTION reject_mutation();
