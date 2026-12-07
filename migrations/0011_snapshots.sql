CREATE TABLE input_snapshot (
    run_id uuid NOT NULL REFERENCES replay_job(id),
    as_of timestamptz NOT NULL,
    content_hash text NOT NULL,
    content jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,as_of)
);
CREATE TRIGGER input_snapshot_immutable BEFORE UPDATE OR DELETE ON input_snapshot FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER replay_job_no_delete BEFORE DELETE ON replay_job FOR EACH ROW EXECUTE FUNCTION reject_mutation();
