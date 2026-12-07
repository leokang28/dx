-- DX v2 Lightweight M4 Out-of-Sample Validation & Simplified M4-D Execution Simulation (5 tables).
-- Direct-read content-addressed artifacts (write-time hash verification, zero read-time model recompute).

CREATE TABLE research_experiment (
    id uuid PRIMARY KEY,
    job_id uuid REFERENCES job(id),
    intent_key text NOT NULL UNIQUE CHECK (length(intent_key) BETWEEN 1 AND 128),
    name text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 256),
    mode text NOT NULL CHECK (mode IN ('strict_live', 'historical_public', 'exploratory')),
    rule_version text NOT NULL DEFAULT 'm4-lightweight-v2',
    protocol jsonb NOT NULL CHECK (jsonb_typeof(protocol) = 'object'),
    status text NOT NULL DEFAULT 'running' CHECK (status IN ('running', 'completed', 'insufficient_data', 'failed')),
    release_gate_status text NOT NULL DEFAULT 'unvalidated' CHECK (release_gate_status IN (
        'unvalidated', 'exploratory_only', 'negative_or_inconclusive', 'passed_shadow_gate'
    )),
    summary jsonb NOT NULL DEFAULT '{}'::jsonb,
    content_hash text CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    finished_at timestamptz
);
CREATE TRIGGER research_experiment_sealed
    BEFORE UPDATE OR DELETE ON research_experiment
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();

CREATE TABLE research_sample (
    experiment_id uuid NOT NULL REFERENCES research_experiment(id),
    ordinal integer NOT NULL CHECK (ordinal >= 0),
    observation_key text NOT NULL,
    split text NOT NULL CHECK (split IN ('train', 'tune', 'calibration', 'test', 'purged', 'embargoed')),
    as_of timestamptz NOT NULL,
    outcome_available_at timestamptz,
    episode_id text NOT NULL,
    dependency_group_id text NOT NULL,
    research_eligible boolean NOT NULL,
    features jsonb NOT NULL CHECK (jsonb_typeof(features) = 'object'),
    targets jsonb NOT NULL CHECK (jsonb_typeof(targets) = 'object'),
    exclusion_reason text,
    PRIMARY KEY (experiment_id, ordinal),
    UNIQUE (experiment_id, observation_key)
);
CREATE INDEX research_sample_split ON research_sample (experiment_id, split, as_of);
CREATE TRIGGER research_sample_immutable
    BEFORE UPDATE OR DELETE ON research_sample
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_mutation();

CREATE TABLE research_baseline_result (
    experiment_id uuid NOT NULL REFERENCES research_experiment(id),
    baseline text NOT NULL CHECK (baseline IN ('B0', 'B1', 'B2', 'B3', 'B4', 'B5', 'B6')),
    target_key text NOT NULL,
    model_kind text NOT NULL CHECK (model_kind IN ('constant', 'l2_logistic', 'l2_ridge')),
    status text NOT NULL CHECK (status IN ('fitted', 'insufficient_data', 'skipped_capability')),
    selected_lambda double precision,
    scaler jsonb NOT NULL DEFAULT '{}'::jsonb,
    model_weights jsonb NOT NULL DEFAULT '{}'::jsonb,
    calibration jsonb NOT NULL DEFAULT '{}'::jsonb,
    metrics jsonb NOT NULL DEFAULT '{}'::jsonb,
    bootstrap jsonb NOT NULL DEFAULT '{}'::jsonb,
    paired_tests jsonb NOT NULL DEFAULT '{}'::jsonb,
    sensitivity jsonb NOT NULL DEFAULT '{}'::jsonb,
    predictions jsonb NOT NULL DEFAULT '[]'::jsonb,
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (experiment_id, baseline, target_key)
);
CREATE TRIGGER research_baseline_result_immutable
    BEFORE UPDATE OR DELETE ON research_baseline_result
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_mutation();

CREATE TABLE holdout_exposure (
    id uuid PRIMARY KEY,
    experiment_id uuid NOT NULL REFERENCES research_experiment(id),
    target_key text NOT NULL,
    observation_key text NOT NULL,
    as_of timestamptz NOT NULL,
    exposed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (experiment_id, target_key, observation_key)
);
CREATE INDEX holdout_exposure_lookup ON holdout_exposure (target_key, observation_key, exposed_at);
CREATE TRIGGER holdout_exposure_immutable
    BEFORE UPDATE OR DELETE ON holdout_exposure
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_mutation();

CREATE TABLE execution_simulation (
    id uuid PRIMARY KEY,
    job_id uuid REFERENCES job(id),
    experiment_id uuid REFERENCES research_experiment(id),
    intent_key text NOT NULL UNIQUE CHECK (length(intent_key) BETWEEN 1 AND 128),
    config jsonb NOT NULL CHECK (jsonb_typeof(config) = 'object'),
    capability_status text NOT NULL CHECK (capability_status IN ('full_synthetic', 'limited_real_source', 'blocked_missing_rules')),
    capability_gaps jsonb NOT NULL DEFAULT '[]'::jsonb,
    equity_curve jsonb NOT NULL DEFAULT '[]'::jsonb,
    trades jsonb NOT NULL DEFAULT '[]'::jsonb,
    summary jsonb NOT NULL DEFAULT '{}'::jsonb,
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE TRIGGER execution_simulation_sealed
    BEFORE UPDATE OR DELETE ON execution_simulation
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();
