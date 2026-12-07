-- DX v2 M3 Episodes, States & Future Outcomes (7 tables).
-- Removes build_fingerprint chain lock-in, exploratory-only locks, and 10-table history scheduler.

CREATE TABLE episode_run (
    id uuid PRIMARY KEY REFERENCES job(id),
    chain_id text NOT NULL CHECK (chain_id ~ '^[0-9a-f]{64}$'),
    previous_run_id uuid REFERENCES episode_run(id),
    source_run_id uuid NOT NULL REFERENCES theme_evidence_run(id),
    input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    as_of timestamptz NOT NULL,
    session_date date NOT NULL,
    mode text NOT NULL DEFAULT 'exploratory' CHECK (mode IN ('strict_live', 'historical_public', 'exploratory')),
    sequence integer NOT NULL CHECK (sequence >= 0),
    policy_hash text NOT NULL CHECK (policy_hash ~ '^[0-9a-f]{64}$'),
    build_fingerprint text NOT NULL CHECK (build_fingerprint ~ '^[0-9a-f]{64}$'),
    rule_hash text NOT NULL CHECK (rule_hash ~ '^[0-9a-f]{64}$'),
    input_hash text NOT NULL CHECK (input_hash ~ '^[0-9a-f]{64}$'),
    prepared_hash text NOT NULL CHECK (prepared_hash ~ '^[0-9a-f]{64}$'),
    expected_snapshots integer NOT NULL CHECK (expected_snapshots BETWEEN 0 AND 21024),
    expected_relations integer NOT NULL CHECK (expected_relations BETWEEN 0 AND 100000),
    expected_frontier integer NOT NULL CHECK (expected_frontier BETWEEN 0 AND 42048),
    expected_expiries integer NOT NULL CHECK (expected_expiries BETWEEN 0 AND 21024),
    frontier jsonb NOT NULL DEFAULT '[]'::jsonb,
    expiries jsonb NOT NULL DEFAULT '[]'::jsonb,
    step jsonb CHECK (step IS NULL OR jsonb_typeof(step) = 'object'),
    content_hash text CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK ((sequence = 0) = (previous_run_id IS NULL)),
    CHECK ((as_of AT TIME ZONE 'Asia/Shanghai')::date = session_date
        AND (as_of AT TIME ZONE 'Asia/Shanghai')::time >= time '15:00'),
    CHECK ((NOT sealed AND step IS NULL AND content_hash IS NULL)
        OR (sealed AND step IS NOT NULL AND content_hash IS NOT NULL AND content_hash = prepared_hash))
);
CREATE INDEX episode_run_history ON episode_run (chain_id, as_of, id) WHERE sealed;
CREATE INDEX episode_run_predecessor ON episode_run (previous_run_id) WHERE previous_run_id IS NOT NULL;
CREATE TRIGGER episode_run_sealed
    BEFORE UPDATE OR DELETE ON episode_run
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();

CREATE TABLE episode_snapshot (
    run_id uuid NOT NULL REFERENCES episode_run(id),
    snapshot_id text NOT NULL CHECK (snapshot_id ~ '^[0-9a-f]{64}$'),
    episode_id text NOT NULL CHECK (episode_id ~ '^[0-9a-f]{64}$'),
    theme_id text NOT NULL CHECK (theme_id ~ '^[0-9a-f]{64}$'),
    source_run_id uuid NOT NULL REFERENCES theme_evidence_run(id),
    members text[] NOT NULL DEFAULT '{}',
    source_observation_ids text[] NOT NULL DEFAULT '{}',
    origin jsonb NOT NULL CHECK (jsonb_typeof(origin) = 'object'),
    content jsonb NOT NULL CHECK (jsonb_typeof(content) = 'object'),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (run_id, snapshot_id),
    UNIQUE (run_id, episode_id),
    UNIQUE (run_id, theme_id)
);
CREATE INDEX episode_snapshot_theme ON episode_snapshot (theme_id, run_id, snapshot_id);
CREATE INDEX episode_snapshot_members ON episode_snapshot USING gin (members);

CREATE TABLE episode_relation (
    run_id uuid NOT NULL,
    child_snapshot_id text NOT NULL,
    parent_run_id uuid NOT NULL,
    parent_snapshot_id text NOT NULL,
    transition text NOT NULL CHECK (transition IN ('continued', 'split', 'merged', 'restructured', 'restarted')),
    evidence jsonb NOT NULL CHECK (jsonb_typeof(evidence) = 'object'),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (run_id, child_snapshot_id, parent_run_id, parent_snapshot_id),
    FOREIGN KEY (run_id, child_snapshot_id) REFERENCES episode_snapshot(run_id, snapshot_id),
    FOREIGN KEY (parent_run_id, parent_snapshot_id) REFERENCES episode_snapshot(run_id, snapshot_id)
);
CREATE INDEX episode_relation_parent ON episode_relation (parent_run_id, parent_snapshot_id, run_id, child_snapshot_id);

CREATE TABLE theme_state_run (
    id uuid PRIMARY KEY REFERENCES job(id),
    episode_id text NOT NULL CHECK (episode_id ~ '^[0-9a-f]{64}$'),
    previous_run_id uuid REFERENCES theme_state_run(id),
    previous_as_of timestamptz,
    prior_member_run_id uuid REFERENCES theme_member_run(id),
    mode text NOT NULL CHECK (mode IN ('strict_live', 'historical_public', 'exploratory')),
    provenance text NOT NULL CHECK (provenance IN ('source', 'synthetic')),
    first_as_of timestamptz NOT NULL,
    last_as_of timestamptz NOT NULL,
    policy_hash text NOT NULL CHECK (policy_hash ~ '^[0-9a-f]{64}$'),
    build_fingerprint text NOT NULL CHECK (build_fingerprint ~ '^[0-9a-f]{64}$'),
    rule_version text NOT NULL CHECK (rule_version IN ('m3-state-v1', 'm3-state-v2')),
    rule_hash text NOT NULL CHECK (rule_hash ~ '^[0-9a-f]{64}$'),
    input_hash text NOT NULL CHECK (input_hash ~ '^[0-9a-f]{64}$'),
    frozen_input_hash text NOT NULL CHECK (frozen_input_hash ~ '^[0-9a-f]{64}$'),
    prepared_hash text NOT NULL CHECK (prepared_hash ~ '^[0-9a-f]{64}$'),
    expected_snapshots integer NOT NULL CHECK (expected_snapshots BETWEEN 1 AND 21),
    sources jsonb NOT NULL DEFAULT '[]'::jsonb,
    result jsonb CHECK (result IS NULL OR jsonb_typeof(result) = 'object'),
    content_hash text CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (first_as_of <= last_as_of),
    CHECK ((NOT sealed AND result IS NULL AND content_hash IS NULL)
        OR (sealed AND result IS NOT NULL AND content_hash IS NOT NULL AND content_hash = prepared_hash))
);
CREATE INDEX theme_state_run_history ON theme_state_run (episode_id, last_as_of, id) WHERE sealed;
CREATE TRIGGER theme_state_run_sealed
    BEFORE UPDATE OR DELETE ON theme_state_run
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();

CREATE TABLE theme_state_snapshot (
    run_id uuid NOT NULL REFERENCES theme_state_run(id),
    ordinal integer NOT NULL CHECK (ordinal BETWEEN 0 AND 20),
    as_of timestamptz NOT NULL,
    source_episode_run_id uuid NOT NULL REFERENCES episode_run(id),
    episode_id text NOT NULL CHECK (episode_id ~ '^[0-9a-f]{64}$'),
    state text NOT NULL CHECK (state IN (
        'unobserved', 'anomaly', 'emerging', 'expanding', 'crowded',
        'diverging', 'recovering', 'consolidating', 'declining', 'inactive'
    )),
    state_status text NOT NULL CHECK (state_status IN ('provisional', 'supported', 'insufficient_data')),
    changed_at timestamptz NOT NULL,
    content jsonb NOT NULL CHECK (jsonb_typeof(content) = 'object'),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    PRIMARY KEY (run_id, as_of),
    UNIQUE (run_id, ordinal),
    CHECK (changed_at <= as_of)
);
CREATE INDEX theme_state_snapshot_episode ON theme_state_snapshot (episode_id, as_of, run_id);

CREATE TABLE outcome_run (
    id uuid PRIMARY KEY REFERENCES job(id),
    plan_hash text NOT NULL CHECK (plan_hash ~ '^[0-9a-f]{64}$'),
    episode_run_id uuid NOT NULL REFERENCES episode_run(id),
    episode_id text NOT NULL CHECK (episode_id ~ '^[0-9a-f]{64}$'),
    snapshot_id text NOT NULL CHECK (snapshot_id ~ '^[0-9a-f]{64}$'),
    mode text NOT NULL CHECK (mode IN ('strict_live', 'historical_public', 'exploratory')),
    provenance text NOT NULL CHECK (provenance IN ('source', 'synthetic')),
    source_as_of timestamptz NOT NULL CHECK (isfinite(source_as_of)),
    evaluation_as_of timestamptz NOT NULL CHECK (isfinite(evaluation_as_of)),
    visible_from timestamptz NOT NULL CHECK (isfinite(visible_from)),
    correction_floor timestamptz CHECK (isfinite(correction_floor)),
    previous_run_id uuid REFERENCES outcome_run(id),
    revision_kind text NOT NULL CHECK (revision_kind IN ('initial', 'completion', 'correction')),
    build_fingerprint text NOT NULL CHECK (build_fingerprint ~ '^[0-9a-f]{64}$'),
    rule_version text NOT NULL,
    rule_hash text NOT NULL CHECK (rule_hash ~ '^[0-9a-f]{64}$'),
    input_hash text NOT NULL CHECK (input_hash ~ '^[0-9a-f]{64}$'),
    frozen_input_hash text NOT NULL CHECK (frozen_input_hash ~ '^[0-9a-f]{64}$'),
    prepared_hash text NOT NULL CHECK (prepared_hash ~ '^[0-9a-f]{64}$'),
    expected_windows integer NOT NULL CHECK (expected_windows = 4),
    plan jsonb NOT NULL CHECK (jsonb_typeof(plan) = 'object'),
    sources jsonb NOT NULL DEFAULT '[]'::jsonb,
    result jsonb CHECK (result IS NULL OR jsonb_typeof(result) = 'object'),
    content_hash text CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY (episode_run_id, snapshot_id) REFERENCES episode_snapshot(run_id, snapshot_id),
    CHECK (source_as_of <= evaluation_as_of AND visible_from = evaluation_as_of),
    CHECK (correction_floor IS NULL OR correction_floor <= visible_from),
    CHECK ((NOT sealed AND result IS NULL AND content_hash IS NULL)
        OR (sealed AND result IS NOT NULL AND content_hash IS NOT NULL AND content_hash = prepared_hash))
);
CREATE UNIQUE INDEX outcome_initial_run ON outcome_run (plan_hash)
    WHERE previous_run_id IS NULL AND sealed;
CREATE UNIQUE INDEX outcome_successor_run ON outcome_run (previous_run_id)
    WHERE previous_run_id IS NOT NULL AND sealed;
CREATE INDEX outcome_run_episode ON outcome_run (episode_id, source_as_of, evaluation_as_of) WHERE sealed;
CREATE TRIGGER outcome_run_sealed
    BEFORE UPDATE OR DELETE ON outcome_run
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();

CREATE TABLE outcome_window (
    run_id uuid NOT NULL REFERENCES outcome_run(id),
    ordinal integer NOT NULL CHECK (ordinal BETWEEN 0 AND 3),
    horizon integer NOT NULL CHECK (horizon IN (1, 3, 5, 10)),
    maturity_status text NOT NULL DEFAULT 'pending',
    outcome_available_at timestamptz,
    research_eligible boolean NOT NULL DEFAULT false,
    content jsonb NOT NULL CHECK (jsonb_typeof(content) = 'object'),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    PRIMARY KEY (run_id, ordinal),
    UNIQUE (run_id, horizon)
);
CREATE INDEX outcome_window_matured ON outcome_window (horizon, outcome_available_at)
    WHERE outcome_available_at IS NOT NULL;
