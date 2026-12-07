-- DX v2 M2 Bidirectional Theme Evidence & Out-of-Sample Members (5 tables).
-- Multi-theme explanations (M2.3) and six roles (M2.4) remain zero-table read projections.

CREATE TABLE theme_evidence_run (
    id uuid PRIMARY KEY REFERENCES job(id),
    report_id uuid NOT NULL REFERENCES candidate_report(id),
    dataset_id uuid REFERENCES dataset_manifest(id),
    input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    as_of timestamptz NOT NULL,
    mode text NOT NULL CHECK (mode IN ('strict_live', 'historical_public', 'exploratory')),
    rule_version text NOT NULL,
    rule_hash text NOT NULL CHECK (rule_hash ~ '^[0-9a-f]{64}$'),
    expected_observations integer NOT NULL CHECK (expected_observations BETWEEN 0 AND 21024),
    expected_links integer NOT NULL CHECK (expected_links BETWEEN 0 AND 100000),
    prepared_hash text NOT NULL CHECK (prepared_hash ~ '^[0-9a-f]{64}$'),
    summary jsonb CHECK (summary IS NULL OR (jsonb_typeof(summary) = 'object' AND octet_length(summary::text) <= 65536)),
    content_hash text CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK ((NOT sealed AND summary IS NULL AND content_hash IS NULL)
        OR (sealed AND summary IS NOT NULL AND content_hash IS NOT NULL AND content_hash = prepared_hash))
);
CREATE TRIGGER theme_evidence_run_sealed
    BEFORE UPDATE OR DELETE ON theme_evidence_run
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();

CREATE TABLE theme_observation (
    run_id uuid NOT NULL REFERENCES theme_evidence_run(id),
    id text NOT NULL CHECK (id ~ '^[0-9a-f]{64}$'),
    theme_id text NOT NULL CHECK (theme_id ~ '^[0-9a-f]{64}$'),
    origin jsonb NOT NULL CHECK (jsonb_typeof(origin) = 'object'),
    source_kind text NOT NULL CHECK (source_kind IN ('news', 'group', 'business')),
    news_run_id uuid,
    candidate_ordinal integer,
    anchor_evidence_id uuid REFERENCES article_evidence(id),
    market_run_id uuid,
    group_id text,
    dataset_id uuid REFERENCES dataset_manifest(id),
    revision_id uuid REFERENCES fact_version(id),
    content jsonb NOT NULL CHECK (jsonb_typeof(content) = 'object' AND octet_length(content::text) <= 16384),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (run_id, id),
    UNIQUE (run_id, id, theme_id),
    FOREIGN KEY (news_run_id, candidate_ordinal) REFERENCES news_event(run_id, ordinal),
    FOREIGN KEY (market_run_id, group_id) REFERENCES candidate_group(run_id, id)
);
CREATE INDEX theme_observation_by_theme ON theme_observation (run_id, theme_id, id);

CREATE TABLE theme_link (
    run_id uuid NOT NULL,
    id text NOT NULL CHECK (id ~ '^[0-9a-f]{64}$'),
    observation_id text NOT NULL,
    theme_id text NOT NULL,
    security_id text NOT NULL CHECK (length(security_id) BETWEEN 1 AND 64),
    link_kind text NOT NULL CHECK (link_kind IN ('fundamental_link', 'news_link', 'trading_link')),
    support text NOT NULL CHECK (support IN ('supports', 'refutes', 'uncertain')),
    quality text NOT NULL CHECK (quality IN (
        'business_source_fact', 'explicit_security_code', 'verified_historical_name',
        'current_name_hint', 'unvalidated_group', 'passed_registered_null'
    )),
    valid_from timestamptz NOT NULL,
    valid_to timestamptz CHECK (valid_to > valid_from),
    known_at timestamptz,
    observed_at timestamptz NOT NULL,
    entity_index integer CHECK (entity_index BETWEEN 0 AND 99999),
    fact_index integer CHECK (fact_index BETWEEN 0 AND 99999),
    content jsonb NOT NULL CHECK (jsonb_typeof(content) = 'object' AND octet_length(content::text) <= 16384),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (run_id, id),
    FOREIGN KEY (run_id, observation_id, theme_id) REFERENCES theme_observation(run_id, id, theme_id)
);
CREATE INDEX theme_links_by_theme ON theme_link (run_id, theme_id, id);
CREATE INDEX theme_links_by_security ON theme_link (run_id, security_id, id);

CREATE TABLE theme_member_run (
    id uuid PRIMARY KEY REFERENCES job(id),
    evidence_run_id uuid NOT NULL REFERENCES theme_evidence_run(id),
    theme_id text NOT NULL CHECK (theme_id ~ '^[0-9a-f]{64}$'),
    freeze_report_id uuid NOT NULL REFERENCES candidate_report(id),
    evaluation_report_id uuid NOT NULL REFERENCES candidate_report(id),
    previous_member_run_id uuid REFERENCES theme_member_run(id),
    input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    as_of timestamptz NOT NULL,
    mode text NOT NULL CHECK (mode IN ('strict_live', 'historical_public', 'exploratory')),
    rule_version text NOT NULL,
    rule_hash text NOT NULL CHECK (rule_hash ~ '^[0-9a-f]{64}$'),
    expected_observations integer NOT NULL CHECK (expected_observations BETWEEN 1 AND 21024),
    expected_links integer NOT NULL CHECK (expected_links BETWEEN 0 AND 100000),
    expected_members integer NOT NULL CHECK (expected_members BETWEEN 0 AND 10000),
    frozen_context jsonb NOT NULL CHECK (jsonb_typeof(frozen_context) = 'object'),
    source_observations jsonb NOT NULL DEFAULT '[]'::jsonb,
    frozen_securities jsonb NOT NULL DEFAULT '[]'::jsonb,
    discovery_links jsonb NOT NULL DEFAULT '[]'::jsonb,
    prepared_hash text NOT NULL CHECK (prepared_hash ~ '^[0-9a-f]{64}$'),
    summary jsonb CHECK (summary IS NULL OR jsonb_typeof(summary) = 'object'),
    content_hash text CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK ((NOT sealed AND summary IS NULL AND content_hash IS NULL)
        OR (sealed AND summary IS NOT NULL AND content_hash = prepared_hash AND content_hash IS NOT NULL)),
    CHECK (NOT sealed OR coalesce((summary->'counts'->>'responsive')::int, 0) = 0
        OR (summary->'null'->>'status' = 'complete' AND coalesce((summary->'null'->>'completed')::int, 0) >= 999))
);
CREATE INDEX theme_member_run_lookup ON theme_member_run (evidence_run_id, theme_id, as_of) WHERE sealed;
CREATE TRIGGER theme_member_run_sealed
    BEFORE UPDATE OR DELETE ON theme_member_run
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();

CREATE TABLE theme_member_result (
    run_id uuid NOT NULL REFERENCES theme_member_run(id),
    security_id text NOT NULL CHECK (length(security_id) BETWEEN 1 AND 64),
    membership text NOT NULL CHECK (membership IN ('candidate', 'core', 'responsive')),
    discovered boolean NOT NULL,
    valid_from timestamptz,
    content jsonb NOT NULL CHECK (jsonb_typeof(content) = 'object' AND octet_length(content::text) <= 1048576),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (run_id, security_id),
    CHECK ((membership = 'candidate' AND valid_from IS NULL) OR (membership <> 'candidate' AND valid_from IS NOT NULL))
);
CREATE INDEX member_results_by_role ON theme_member_result (run_id, membership, security_id);
