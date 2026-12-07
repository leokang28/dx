CREATE TABLE replay_job (
    id uuid PRIMARY KEY,
    idempotency_key text NOT NULL UNIQUE CHECK (length(idempotency_key) BETWEEN 1 AND 200),
    request_hash text NOT NULL,
    request jsonb NOT NULL,
    frozen jsonb NOT NULL,
    dataset_id uuid NOT NULL REFERENCES dataset_manifest(id),
    state text NOT NULL DEFAULT 'queued' CHECK (state IN ('queued','running','retry_wait','succeeded','failed','cancelled')),
    checkpoint integer NOT NULL DEFAULT 0,
    tick_count integer NOT NULL CHECK (tick_count BETWEEN 0 AND 366),
    attempt_count integer NOT NULL DEFAULT 0,
    generation bigint NOT NULL DEFAULT 0,
    owner_token uuid,
    lease_until timestamptz,
    heartbeat_at timestamptz,
    last_progress_at timestamptz,
    next_run_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    deadline_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    last_error text,
    empty_result boolean,
    CHECK (checkpoint BETWEEN 0 AND tick_count)
);
-- Claim scans only runnable/nonterminal jobs in deterministic order.
CREATE INDEX replay_due ON replay_job(next_run_at,created_at,id) WHERE state IN ('queued','retry_wait','running');
CREATE TABLE replay_attempt (
    job_id uuid NOT NULL REFERENCES replay_job(id),
    generation bigint NOT NULL,
    owner_token uuid NOT NULL,
    started_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    ended_at timestamptz,
    outcome text NOT NULL DEFAULT 'running',
    error_code text,
    PRIMARY KEY(job_id,generation)
);
CREATE FUNCTION guard_job() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.id<>OLD.id OR NEW.idempotency_key<>OLD.idempotency_key OR NEW.request_hash<>OLD.request_hash
        OR NEW.request<>OLD.request OR NEW.frozen<>OLD.frozen OR NEW.dataset_id<>OLD.dataset_id
        OR NEW.tick_count<>OLD.tick_count OR NEW.deadline_at<>OLD.deadline_at OR NEW.created_at<>OLD.created_at
        OR NEW.checkpoint<OLD.checkpoint OR NEW.generation<OLD.generation
        OR OLD.state IN ('succeeded','failed','cancelled') THEN
        RAISE EXCEPTION 'invalid job mutation' USING ERRCODE='55000';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER replay_job_guard BEFORE UPDATE ON replay_job FOR EACH ROW EXECUTE FUNCTION guard_job();
