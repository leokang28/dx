-- DX v2 Core Schema: identity guard and unified durable job platform (4 tables).
-- Append-only guarantees are enforced via PostgreSQL role privileges and a single
-- reusable seal-protection trigger rather than per-table PL/pgSQL trigger webs.

CREATE TABLE schema_identity (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    schema_family text NOT NULL CHECK (schema_family = 'dx-v2'),
    schema_version text NOT NULL DEFAULT '2.0.0',
    initialized_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
INSERT INTO schema_identity (schema_family, schema_version) VALUES ('dx-v2', '2.0.0');

CREATE FUNCTION dx_forbid_sealed_update() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'immutable record cannot be deleted: %', TG_TABLE_NAME USING ERRCODE = '55000';
    END IF;
    IF OLD.sealed THEN
        RAISE EXCEPTION 'sealed record is immutable: %', TG_TABLE_NAME USING ERRCODE = '55000';
    END IF;
    RETURN NEW;
END;
$$;

CREATE FUNCTION dx_forbid_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'append-only record is immutable: %', TG_TABLE_NAME USING ERRCODE = '55000';
END;
$$;

CREATE TABLE job (
    id uuid PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN (
        'replay',
        'capture_inputs',
        'candidate_report',
        'theme_evidence',
        'theme_members',
        'theme_episodes',
        'theme_states',
        'theme_outcomes',
        'theme_history',
        'daily_pipeline',
        'research_experiment',
        'execution_simulation'
    )),
    intent_key text NOT NULL UNIQUE CHECK (length(intent_key) BETWEEN 1 AND 128),
    request_hash text NOT NULL CHECK (request_hash ~ '^[0-9a-f]{64}$'),
    business_hash text CHECK (business_hash ~ '^[0-9a-f]{64}$'),
    request_payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    manifest_id uuid,
    parent_job_id uuid REFERENCES job(id),
    state text NOT NULL DEFAULT 'queued' CHECK (state IN (
        'queued', 'running', 'retry_wait', 'waiting', 'succeeded', 'failed', 'cancelled'
    )),
    total_units integer NOT NULL DEFAULT 1 CHECK (total_units >= 0 AND total_units <= 4096),
    checkpoint integer NOT NULL DEFAULT 0 CHECK (checkpoint >= 0 AND checkpoint <= total_units),
    generation bigint NOT NULL DEFAULT 0 CHECK (generation >= 0),
    attempt_count integer NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
    retry jsonb NOT NULL,
    build_fingerprint text NOT NULL,
    owner_token uuid,
    lease_until timestamptz,
    heartbeat_at timestamptz,
    last_progress_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    next_run_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    deadline_at timestamptz NOT NULL,
    empty_result boolean NOT NULL DEFAULT false,
    quality_summary jsonb,
    progress_state jsonb,
    summary jsonb,
    last_error text,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK ((state = 'running') = (owner_token IS NOT NULL AND lease_until IS NOT NULL)),
    CHECK (state <> 'succeeded' OR checkpoint = total_units)
);

CREATE INDEX job_due_work ON job (kind, next_run_at, created_at, id)
    WHERE state IN ('queued', 'retry_wait', 'running', 'waiting');
CREATE INDEX job_parent_lookup ON job (parent_job_id) WHERE parent_job_id IS NOT NULL;
CREATE UNIQUE INDEX job_capture_per_manifest ON job (manifest_id)
    WHERE kind = 'capture_inputs' AND manifest_id IS NOT NULL;

CREATE TABLE job_attempt (
    job_id uuid NOT NULL REFERENCES job(id),
    generation bigint NOT NULL CHECK (generation >= 1),
    owner_token uuid NOT NULL,
    started_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    ended_at timestamptz,
    outcome text CHECK (outcome IN (
        'succeeded', 'failed', 'retry_wait', 'waiting', 'cancelled', 'released', 'lease_expired'
    )),
    error_code text,
    PRIMARY KEY (job_id, generation),
    CHECK ((ended_at IS NULL) = (outcome IS NULL))
);

CREATE TABLE job_unit_receipt (
    job_id uuid NOT NULL REFERENCES job(id),
    unit_kind text NOT NULL CHECK (length(unit_kind) BETWEEN 1 AND 64),
    ordinal integer NOT NULL CHECK (ordinal >= 0),
    generation bigint NOT NULL,
    step_key text NOT NULL DEFAULT '',
    child_job_id uuid REFERENCES job(id),
    artifact_id uuid,
    as_of timestamptz,
    content_hash text NOT NULL DEFAULT '',
    content jsonb NOT NULL DEFAULT '{}'::jsonb,
    committed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (job_id, unit_kind, ordinal)
);

CREATE UNIQUE INDEX job_receipt_step_key ON job_unit_receipt (job_id, unit_kind, step_key)
    WHERE step_key <> '';
CREATE UNIQUE INDEX job_receipt_snapshot_as_of ON job_unit_receipt (job_id, as_of)
    WHERE unit_kind = 'input_snapshot' AND as_of IS NOT NULL;
CREATE INDEX job_receipt_child ON job_unit_receipt (child_job_id) WHERE child_job_id IS NOT NULL;
CREATE TRIGGER job_unit_receipt_immutable
    BEFORE UPDATE OR DELETE ON job_unit_receipt
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_mutation();
