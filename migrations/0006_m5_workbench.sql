-- DX v2 M5 Post-Close Workbench, Structured Hypotheses, Change Alerts & Shadow Log (5 tables).

CREATE TABLE daily_snapshot (
    id uuid PRIMARY KEY,
    trade_date date NOT NULL,
    as_of timestamptz NOT NULL,
    mode text NOT NULL CHECK (mode IN ('strict_live', 'historical_public', 'exploratory')),
    snapshot_version integer NOT NULL DEFAULT 1 CHECK (snapshot_version >= 1),
    status text NOT NULL CHECK (status IN ('published', 'partial', 'failed')),
    data_quality text NOT NULL CHECK (data_quality IN ('complete', 'partial', 'degraded', 'unavailable')),
    pipeline_job_id uuid REFERENCES job(id),
    input_manifest_id uuid REFERENCES direct_input_manifest(id),
    report_id uuid REFERENCES candidate_report(id),
    evidence_run_id uuid REFERENCES theme_evidence_run(id),
    episode_run_id uuid REFERENCES episode_run(id),
    state_run_ids uuid[] NOT NULL DEFAULT '{}',
    outcome_run_ids uuid[] NOT NULL DEFAULT '{}',
    market_summary jsonb NOT NULL DEFAULT '{}'::jsonb,
    themes_summary jsonb NOT NULL DEFAULT '[]'::jsonb,
    explanations_cache jsonb NOT NULL DEFAULT '{}'::jsonb,
    roles_cache jsonb NOT NULL DEFAULT '{}'::jsonb,
    quality_notes jsonb NOT NULL DEFAULT '[]'::jsonb,
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT true,
    published_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (trade_date, mode, snapshot_version)
);
CREATE INDEX daily_snapshot_latest ON daily_snapshot (mode, trade_date DESC, snapshot_version DESC);
CREATE TRIGGER daily_snapshot_sealed
    BEFORE UPDATE OR DELETE ON daily_snapshot
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();

CREATE TABLE hypothesis (
    id uuid PRIMARY KEY,
    title text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 256),
    target_kind text NOT NULL CHECK (target_kind IN ('market', 'theme', 'episode', 'security')),
    target_id text NOT NULL CHECK (length(btrim(target_id)) BETWEEN 1 AND 128),
    created_as_of timestamptz NOT NULL,
    evidence_ids jsonb NOT NULL DEFAULT '[]'::jsonb,
    condition_tree jsonb NOT NULL CHECK (jsonb_typeof(condition_tree) = 'object'),
    invalidation_rule jsonb NOT NULL CHECK (jsonb_typeof(invalidation_rule) = 'object'),
    price_risk_boundary jsonb,
    expires_at timestamptz NOT NULL,
    rule_version text NOT NULL DEFAULT 'm5-hypothesis-v1',
    status text NOT NULL DEFAULT 'active' CHECK (status IN (
        'active', 'supported', 'weakened', 'invalidated', 'unresolved', 'expired', 'archived'
    )),
    notes text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (expires_at > created_as_of)
);
CREATE INDEX hypothesis_target ON hypothesis (target_kind, target_id, status);
CREATE INDEX hypothesis_status ON hypothesis (status, expires_at);

CREATE TABLE hypothesis_evaluation (
    id uuid PRIMARY KEY,
    hypothesis_id uuid NOT NULL REFERENCES hypothesis(id),
    snapshot_id uuid NOT NULL REFERENCES daily_snapshot(id),
    evaluated_as_of timestamptz NOT NULL,
    status text NOT NULL CHECK (status IN (
        'supported', 'weakened', 'invalidated', 'unresolved', 'expired'
    )),
    previous_status text NOT NULL,
    metric_values jsonb NOT NULL DEFAULT '{}'::jsonb,
    missing_fields jsonb NOT NULL DEFAULT '[]'::jsonb,
    price_risk_triggered boolean NOT NULL DEFAULT false,
    explanation text NOT NULL,
    evaluated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (hypothesis_id, snapshot_id)
);
CREATE INDEX hypothesis_eval_history ON hypothesis_evaluation (hypothesis_id, evaluated_as_of DESC);
CREATE TRIGGER hypothesis_evaluation_immutable
    BEFORE UPDATE OR DELETE ON hypothesis_evaluation
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_mutation();

CREATE TABLE post_close_change (
    id uuid PRIMARY KEY,
    snapshot_id uuid NOT NULL REFERENCES daily_snapshot(id),
    previous_snapshot_id uuid REFERENCES daily_snapshot(id),
    trade_date date NOT NULL,
    change_kind text NOT NULL CHECK (change_kind IN (
        'theme_state_change',
        'role_change',
        'hypothesis_status_change',
        'price_risk_boundary',
        'data_quality_change',
        'new_theme_detected',
        'theme_expired'
    )),
    entity_kind text NOT NULL CHECK (entity_kind IN ('market', 'theme', 'episode', 'security', 'hypothesis')),
    entity_id text NOT NULL,
    severity text NOT NULL CHECK (severity IN ('info', 'warning', 'critical')),
    dedup_key text NOT NULL UNIQUE CHECK (length(dedup_key) BETWEEN 1 AND 256),
    title text NOT NULL,
    detail jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX post_close_change_date ON post_close_change (trade_date DESC, severity, created_at DESC);
CREATE TRIGGER post_close_change_immutable
    BEFORE UPDATE OR DELETE ON post_close_change
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_mutation();

CREATE TABLE shadow_observation (
    id uuid PRIMARY KEY,
    trade_date date NOT NULL,
    snapshot_id uuid NOT NULL REFERENCES daily_snapshot(id),
    replay_snapshot_id uuid REFERENCES daily_snapshot(id),
    parity_status text NOT NULL CHECK (parity_status IN ('exact_match', 'minor_diff', 'mismatch', 'unverified')),
    diff_summary jsonb NOT NULL DEFAULT '{}'::jsonb,
    matured_outcomes_checked integer NOT NULL DEFAULT 0 CHECK (matured_outcomes_checked >= 0),
    notes text NOT NULL DEFAULT '',
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX shadow_observation_date ON shadow_observation (trade_date DESC, recorded_at DESC);
CREATE TRIGGER shadow_observation_immutable
    BEFORE UPDATE OR DELETE ON shadow_observation
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_mutation();
