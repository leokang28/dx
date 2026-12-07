-- DX v2 M1 Dual-Path Discovery & Daily Candidate Report (8 tables).
-- Fixes PIT leakage in news_event via explicit (mode, sealed, as_of, first_known_at) columns
-- and removes hardcoded exploratory-only locks on market/report tables.

CREATE TABLE news_discovery_run (
    id uuid PRIMARY KEY,
    intent_key text NOT NULL UNIQUE CHECK (length(intent_key) BETWEEN 1 AND 128),
    request_hash text NOT NULL CHECK (request_hash ~ '^[0-9a-f]{64}$'),
    input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    as_of timestamptz NOT NULL,
    mode text NOT NULL CHECK (mode IN ('strict_live', 'historical_public', 'exploratory')),
    rule_version text NOT NULL,
    rule_hash text NOT NULL CHECK (rule_hash ~ '^[0-9a-f]{64}$'),
    dedup_window_seconds bigint NOT NULL DEFAULT 604800 CHECK (dedup_window_seconds > 0),
    dictionary_version text NOT NULL,
    dictionary_hash text NOT NULL CHECK (dictionary_hash ~ '^[0-9a-f]{64}$'),
    expected_articles integer NOT NULL CHECK (expected_articles BETWEEN 0 AND 700000),
    candidate_count integer CHECK (candidate_count BETWEEN 0 AND 3500000),
    similarities jsonb,
    content_hash text CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (sealed = (content_hash IS NOT NULL AND candidate_count IS NOT NULL AND similarities IS NOT NULL))
);
CREATE TRIGGER news_discovery_run_sealed
    BEFORE UPDATE OR DELETE ON news_discovery_run
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();

CREATE TABLE article_evidence (
    id uuid PRIMARY KEY,
    run_id uuid REFERENCES news_discovery_run(id),
    input_unit_id uuid NOT NULL,
    member_ordinal integer NOT NULL,
    source text NOT NULL,
    public_id text NOT NULL,
    source_content_hash text NOT NULL,
    published_at timestamptz NOT NULL,
    first_read_at timestamptz NOT NULL,
    title_only boolean NOT NULL,
    title_excerpt text NOT NULL CHECK (length(title_excerpt) <= 512),
    source_url text,
    UNIQUE (run_id, input_unit_id, member_ordinal),
    FOREIGN KEY (input_unit_id, member_ordinal) REFERENCES direct_input_member(unit_id, ordinal)
);
CREATE INDEX article_evidence_run ON article_evidence (run_id, id);

CREATE TABLE news_event (
    run_id uuid NOT NULL REFERENCES news_discovery_run(id),
    ordinal integer NOT NULL CHECK (ordinal >= 0 AND ordinal < 3500000),
    event_id text NOT NULL CHECK (event_id ~ '^[0-9a-f]{64}$'),
    kind text NOT NULL,
    rule_hash text NOT NULL CHECK (rule_hash ~ '^[0-9a-f]{64}$'),
    group_fingerprint text NOT NULL,
    as_of timestamptz NOT NULL,
    mode text NOT NULL CHECK (mode IN ('strict_live', 'historical_public', 'exploratory')),
    first_known_at timestamptz NOT NULL,
    first_publication timestamptz NOT NULL,
    last_publication timestamptz NOT NULL,
    anchor_evidence_id uuid NOT NULL REFERENCES article_evidence(id),
    expected_members integer NOT NULL CHECK (expected_members BETWEEN 1 AND 700000),
    evidence_ids uuid[] NOT NULL DEFAULT '{}',
    relations jsonb NOT NULL DEFAULT '[]'::jsonb,
    content jsonb NOT NULL CHECK (octet_length(content::text) <= 2097152),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    members_hash text NOT NULL CHECK (members_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (run_id, ordinal),
    CHECK (last_publication >= first_publication AND last_publication - first_publication < interval '7 days')
);
CREATE INDEX news_event_pit_dedup
    ON news_event (rule_hash, kind, group_fingerprint, mode, as_of, first_known_at, event_id)
    WHERE sealed;
CREATE INDEX news_event_by_id ON news_event (event_id, as_of, run_id);

CREATE OR REPLACE FUNCTION dx_forbid_sealed_news_event() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.sealed THEN
        IF TG_OP = 'DELETE'
           OR NEW.run_id IS DISTINCT FROM OLD.run_id
           OR NEW.ordinal IS DISTINCT FROM OLD.ordinal
           OR NEW.event_id IS DISTINCT FROM OLD.event_id
           OR NEW.kind IS DISTINCT FROM OLD.kind
           OR NEW.rule_hash IS DISTINCT FROM OLD.rule_hash
           OR NEW.group_fingerprint IS DISTINCT FROM OLD.group_fingerprint
           OR NEW.as_of IS DISTINCT FROM OLD.as_of
           OR NEW.mode IS DISTINCT FROM OLD.mode
           OR NEW.first_known_at IS DISTINCT FROM OLD.first_known_at
           OR NEW.first_publication IS DISTINCT FROM OLD.first_publication
           OR NEW.last_publication IS DISTINCT FROM OLD.last_publication
           OR NEW.anchor_evidence_id IS DISTINCT FROM OLD.anchor_evidence_id
           OR NEW.expected_members IS DISTINCT FROM OLD.expected_members
           OR NEW.evidence_ids IS DISTINCT FROM OLD.evidence_ids
           OR NEW.content IS DISTINCT FROM OLD.content
           OR NEW.content_hash IS DISTINCT FROM OLD.content_hash
           OR NEW.members_hash IS DISTINCT FROM OLD.members_hash
           OR NEW.sealed IS DISTINCT FROM OLD.sealed THEN
            RAISE EXCEPTION USING ERRCODE = '55000', MESSAGE = 'sealed news_event is immutable';
        END IF;
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER news_event_sealed
    BEFORE UPDATE OR DELETE ON news_event
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_news_event();

CREATE OR REPLACE FUNCTION dx_forbid_sealed_market_child() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM market_discovery_run WHERE id = OLD.run_id AND sealed) THEN
        RAISE EXCEPTION USING ERRCODE = '55000', MESSAGE = 'sealed market_discovery_run child is immutable';
    END IF;
    IF TG_OP = 'DELETE' THEN RETURN OLD; ELSE RETURN NEW; END IF;
END;
$$;

CREATE TABLE market_discovery_run (
    id uuid PRIMARY KEY,
    intent_key text NOT NULL UNIQUE CHECK (length(intent_key) BETWEEN 1 AND 128),
    request_hash text NOT NULL CHECK (request_hash ~ '^[0-9a-f]{64}$'),
    input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    session_date date NOT NULL,
    as_of timestamptz NOT NULL,
    mode text NOT NULL CHECK (mode IN ('strict_live', 'historical_public', 'exploratory')),
    rule_version text NOT NULL,
    rule_hash text NOT NULL CHECK (rule_hash ~ '^[0-9a-f]{64}$'),
    return_version text NOT NULL,
    return_hash text NOT NULL CHECK (return_hash ~ '^[0-9a-f]{64}$'),
    calendar_version text NOT NULL,
    calendar_hash text NOT NULL CHECK (calendar_hash ~ '^[0-9a-f]{64}$'),
    numeric_environment text NOT NULL,
    build_fingerprint text NOT NULL,
    expected_securities integer NOT NULL CHECK (expected_securities BETWEEN 0 AND 10000),
    edge_count integer CHECK (edge_count BETWEEN 0 AND 523776),
    group_count integer CHECK (group_count BETWEEN 0 AND 1024),
    feature_summary jsonb,
    graph_summary jsonb,
    capabilities jsonb,
    content_hash text CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (sealed = (
        content_hash IS NOT NULL
        AND edge_count IS NOT NULL
        AND group_count IS NOT NULL
        AND feature_summary IS NOT NULL
        AND graph_summary IS NOT NULL
        AND capabilities IS NOT NULL
    ))
);
CREATE TRIGGER market_discovery_run_sealed
    BEFORE UPDATE OR DELETE ON market_discovery_run
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();

CREATE TABLE daily_security_feature (
    run_id uuid NOT NULL REFERENCES market_discovery_run(id),
    security_id text NOT NULL,
    activity_status text NOT NULL,
    return_status text NOT NULL,
    residual_status text NOT NULL,
    current_input_unit uuid,
    current_member_ordinal integer,
    content jsonb NOT NULL CHECK (octet_length(content::text) <= 1048576),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    PRIMARY KEY (run_id, security_id),
    FOREIGN KEY (current_input_unit, current_member_ordinal) REFERENCES direct_input_member(unit_id, ordinal),
    CHECK ((current_input_unit IS NULL) = (current_member_ordinal IS NULL))
);
CREATE INDEX daily_feature_activity ON daily_security_feature (run_id, activity_status, security_id);
CREATE INDEX daily_feature_return ON daily_security_feature (run_id, return_status, security_id);
CREATE TRIGGER daily_security_feature_sealed
    BEFORE UPDATE OR DELETE ON daily_security_feature
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_market_child();

CREATE TABLE candidate_group (
    run_id uuid NOT NULL REFERENCES market_discovery_run(id),
    id text NOT NULL,
    status text NOT NULL,
    expected_members integer NOT NULL CHECK (expected_members BETWEEN 3 AND 1024),
    members text[] NOT NULL DEFAULT '{}',
    content jsonb NOT NULL CHECK (octet_length(content::text) <= 131072),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    PRIMARY KEY (run_id, id)
);
CREATE INDEX candidate_group_members ON candidate_group USING gin (members);
CREATE TRIGGER candidate_group_sealed
    BEFORE UPDATE OR DELETE ON candidate_group
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_market_child();

CREATE TABLE candidate_edge (
    run_id uuid NOT NULL,
    left_security text NOT NULL,
    right_security text NOT NULL,
    status text NOT NULL,
    content jsonb NOT NULL CHECK (octet_length(content::text) <= 16384),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    PRIMARY KEY (run_id, left_security, right_security),
    CHECK (left_security < right_security),
    FOREIGN KEY (run_id, left_security) REFERENCES daily_security_feature(run_id, security_id),
    FOREIGN KEY (run_id, right_security) REFERENCES daily_security_feature(run_id, security_id)
);
CREATE TRIGGER candidate_edge_sealed
    BEFORE UPDATE OR DELETE ON candidate_edge
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_market_child();

CREATE TABLE candidate_report (
    id uuid PRIMARY KEY REFERENCES job(id),
    input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    news_run_id uuid NOT NULL REFERENCES news_discovery_run(id),
    market_run_id uuid NOT NULL REFERENCES market_discovery_run(id),
    session_date date NOT NULL,
    as_of timestamptz NOT NULL,
    mode text NOT NULL CHECK (mode IN ('strict_live', 'historical_public', 'exploratory')),
    expected_news integer NOT NULL CHECK (expected_news BETWEEN 0 AND 3500000),
    news_contexts jsonb NOT NULL DEFAULT '[]'::jsonb,
    summary jsonb,
    content_hash text CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (sealed = (summary IS NOT NULL AND content_hash IS NOT NULL))
);
CREATE INDEX candidate_report_date ON candidate_report (session_date, mode, as_of) WHERE sealed;
CREATE TRIGGER candidate_report_sealed
    BEFORE UPDATE OR DELETE ON candidate_report
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();
