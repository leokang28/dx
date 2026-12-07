CREATE TABLE m1_job (
    id uuid PRIMARY KEY,
    kind text NOT NULL CHECK(kind IN ('capture_inputs','candidate_report')),
    intent_key text NOT NULL UNIQUE CHECK(length(intent_key) BETWEEN 1 AND 128),
    request_hash text NOT NULL CHECK(request_hash ~ '^[0-9a-f]{64}$'),
    manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    retry jsonb NOT NULL,
    build_fingerprint text NOT NULL,
    total_units integer NOT NULL CHECK(total_units BETWEEN 1 AND 1024),
    checkpoint integer NOT NULL DEFAULT 0 CHECK(checkpoint>=0 AND checkpoint<=total_units),
    state text NOT NULL DEFAULT 'queued' CHECK(state IN ('queued','running','retry_wait','succeeded','failed','cancelled')),
    generation bigint NOT NULL DEFAULT 0 CHECK(generation>=0),
    attempt_count integer NOT NULL DEFAULT 0 CHECK(attempt_count>=0),
    owner_token uuid,
    lease_until timestamptz,
    heartbeat_at timestamptz,
    last_progress_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    next_run_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    deadline_at timestamptz NOT NULL,
    last_error text,
    CHECK((state='running')=(owner_token IS NOT NULL AND lease_until IS NOT NULL)),
    CHECK(state<>'succeeded' OR checkpoint=total_units)
);
CREATE UNIQUE INDEX m1_capture_per_manifest ON m1_job(manifest_id) WHERE kind='capture_inputs';
CREATE INDEX m1_due_work ON m1_job(next_run_at,created_at,id) WHERE state IN ('queued','retry_wait','running');
CREATE TABLE m1_attempt (
    job_id uuid NOT NULL REFERENCES m1_job(id),generation bigint NOT NULL,owner_token uuid NOT NULL,
    started_at timestamptz NOT NULL DEFAULT clock_timestamp(),ended_at timestamptz,
    outcome text CHECK(outcome IN ('succeeded','failed','retry_wait','cancelled','released','lease_expired')),
    error_code text,
    PRIMARY KEY(job_id,generation),
    CHECK((ended_at IS NULL)=(outcome IS NULL))
);
CREATE TABLE m1_committed_unit (
    job_id uuid NOT NULL REFERENCES m1_job(id),ordinal integer NOT NULL,generation bigint NOT NULL,
    input_unit_id uuid REFERENCES direct_input_unit(id),committed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(job_id,ordinal),FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation)
);
CREATE TRIGGER m1_commit_immutable BEFORE UPDATE OR DELETE ON m1_committed_unit FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE FUNCTION guard_m1_job() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='DELETE' THEN RAISE EXCEPTION 'persistent M1 intent' USING ERRCODE='55000'; END IF;
    IF (NEW.id,NEW.kind,NEW.intent_key,NEW.request_hash,NEW.manifest_id,NEW.retry,NEW.build_fingerprint,NEW.total_units,NEW.created_at,NEW.deadline_at)
       IS DISTINCT FROM (OLD.id,OLD.kind,OLD.intent_key,OLD.request_hash,OLD.manifest_id,OLD.retry,OLD.build_fingerprint,OLD.total_units,OLD.created_at,OLD.deadline_at)
       OR NEW.checkpoint<OLD.checkpoint OR NEW.generation<OLD.generation OR NEW.attempt_count<OLD.attempt_count
       OR OLD.state IN ('succeeded','failed','cancelled') THEN RAISE EXCEPTION 'immutable M1 intent or terminal result' USING ERRCODE='55000'; END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER m1_job_guard BEFORE UPDATE OR DELETE ON m1_job FOR EACH ROW EXECUTE FUNCTION guard_m1_job();
CREATE FUNCTION guard_m1_attempt() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='DELETE' OR OLD.ended_at IS NOT NULL OR NEW.ended_at IS NULL
      OR (to_jsonb(NEW)-'ended_at'-'outcome'-'error_code')<>(to_jsonb(OLD)-'ended_at'-'outcome'-'error_code') THEN
      RAISE EXCEPTION 'immutable M1 attempt' USING ERRCODE='55000';
    END IF;RETURN NEW;
END; $$;
CREATE TRIGGER m1_attempt_guard BEFORE UPDATE OR DELETE ON m1_attempt FOR EACH ROW EXECUTE FUNCTION guard_m1_attempt();
