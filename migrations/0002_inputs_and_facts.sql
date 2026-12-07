-- DX v2 Inputs & Local Versioned Facts (6 tables).
-- Consolidates direct-source manifests (3 tables) and lean local facts/relations (3 tables)
-- with zero write-only duplicate payload tables.

CREATE TABLE direct_input_manifest (
    id uuid PRIMARY KEY,
    intent_key text NOT NULL UNIQUE CHECK (length(intent_key) BETWEEN 1 AND 128),
    request_hash text NOT NULL CHECK (request_hash ~ '^[0-9a-f]{64}$'),
    plan jsonb NOT NULL CHECK (jsonb_typeof(plan) = 'object' AND octet_length(plan::text) <= 524288),
    expected_units integer NOT NULL CHECK (expected_units BETWEEN 1 AND 256),
    sealed boolean NOT NULL DEFAULT false,
    content_hash text CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    sealed_at timestamptz,
    CHECK (coalesce(expected_units = jsonb_array_length(plan->'units'), false)),
    CHECK (sealed = (content_hash IS NOT NULL AND sealed_at IS NOT NULL))
);
CREATE TRIGGER direct_input_manifest_sealed
    BEFORE UPDATE OR DELETE ON direct_input_manifest
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();

CREATE TABLE direct_input_unit (
    id uuid PRIMARY KEY,
    manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    ordinal integer NOT NULL CHECK (ordinal BETWEEN 0 AND 255),
    scope jsonb NOT NULL CHECK (jsonb_typeof(scope) = 'object'),
    metadata jsonb NOT NULL CHECK (octet_length(metadata::text) <= 262144),
    scanned integer NOT NULL CHECK (scanned BETWEEN 0 AND 100000),
    accepted integer NOT NULL CHECK (accepted >= 0),
    rejected integer NOT NULL CHECK (rejected >= 0),
    state text NOT NULL DEFAULT 'staged' CHECK (state IN ('staged', 'sealed', 'failed')),
    page_hashes jsonb NOT NULL DEFAULT '[]'::jsonb,
    content_hash text CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (scanned = accepted + rejected),
    CHECK ((state = 'sealed') = (content_hash IS NOT NULL))
);
CREATE UNIQUE INDEX direct_unit_sealed_slot ON direct_input_unit (manifest_id, ordinal)
    WHERE state = 'sealed';
CREATE INDEX direct_unit_attempts ON direct_input_unit (manifest_id, ordinal, created_at, id);

CREATE TABLE direct_input_member (
    unit_id uuid NOT NULL REFERENCES direct_input_unit(id),
    ordinal integer NOT NULL CHECK (ordinal BETWEEN 0 AND 99999),
    source_key jsonb NOT NULL CHECK (jsonb_typeof(source_key) = 'object' AND octet_length(source_key::text) <= 1024),
    key_hash text NOT NULL CHECK (key_hash ~ '^[0-9a-f]{64}$'),
    source_content_hash text NOT NULL CHECK (source_content_hash ~ '^[0-9a-f]{64}$'),
    accepted boolean NOT NULL,
    error_code text CHECK (error_code IS NULL OR length(error_code) BETWEEN 1 AND 64),
    error_field text CHECK (error_field IS NULL OR length(error_field) BETWEEN 1 AND 256),
    error_reason text CHECK (error_reason IS NULL OR length(error_reason) BETWEEN 1 AND 1024),
    PRIMARY KEY (unit_id, ordinal),
    UNIQUE (unit_id, key_hash),
    CHECK (accepted = (error_code IS NULL AND error_field IS NULL AND error_reason IS NULL))
);
CREATE TRIGGER direct_input_member_immutable
    BEFORE UPDATE OR DELETE ON direct_input_member
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_mutation();

CREATE TABLE fact_version (
    id uuid PRIMARY KEY,
    source_version_id uuid NOT NULL,
    source text NOT NULL CHECK (length(btrim(source)) > 0),
    fact_kind text NOT NULL CHECK (fact_kind IN ('news', 'market_bar', 'security', 'calendar', 'security_relation')),
    logical_fact_id text NOT NULL CHECK (length(btrim(logical_fact_id)) > 0),
    source_revision_key text NOT NULL CHECK (length(btrim(source_revision_key)) > 0),
    parser_version text NOT NULL CHECK (length(btrim(parser_version)) > 0),
    provenance_kind text NOT NULL CHECK (provenance_kind IN ('source', 'synthetic')),
    raw_media_type text NOT NULL,
    raw_payload text NOT NULL,
    raw_hash text NOT NULL CHECK (raw_hash ~ '^[0-9a-f]{64}$'),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    source_order bigint CHECK (source_order >= 0),
    source_order_evidence text,
    operation text NOT NULL CHECK (operation IN ('upsert', 'retract')),
    retraction_reason text,
    version_published_at timestamptz,
    publication_trusted boolean NOT NULL,
    version_first_seen_at timestamptz,
    first_seen_trusted boolean NOT NULL,
    ingested_at timestamptz NOT NULL,
    normalized_evidence jsonb NOT NULL CHECK (jsonb_typeof(normalized_evidence) = 'object'),
    UNIQUE (source, fact_kind, logical_fact_id, source_revision_key, parser_version)
);
CREATE INDEX fact_version_source_key ON fact_version (source, fact_kind, logical_fact_id, source_revision_key);
CREATE INDEX fact_version_scope ON fact_version (source, provenance_kind, parser_version, id);
CREATE TRIGGER fact_version_immutable
    BEFORE UPDATE OR DELETE ON fact_version
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_mutation();

CREATE TABLE ingestion_batch (
    id uuid PRIMARY KEY,
    source text NOT NULL,
    cursor_before jsonb,
    cursor_after jsonb,
    exhausted boolean NOT NULL,
    coverage_start timestamptz NOT NULL,
    coverage_end timestamptz NOT NULL CHECK (coverage_end > coverage_start),
    status text NOT NULL CHECK (status IN ('complete', 'partial', 'failed')),
    accepted integer NOT NULL CHECK (accepted >= 0),
    duplicate integer NOT NULL CHECK (duplicate >= 0),
    quarantined integer NOT NULL CHECK (quarantined >= 0),
    coverage_limitation text,
    error_code text,
    revision_ids uuid[] NOT NULL DEFAULT '{}',
    quarantine_items jsonb NOT NULL DEFAULT '[]'::jsonb,
    captured_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX ingestion_batch_scope ON ingestion_batch (source, coverage_start, coverage_end, id);
CREATE TRIGGER ingestion_batch_immutable
    BEFORE UPDATE OR DELETE ON ingestion_batch
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_mutation();

CREATE TABLE dataset_manifest (
    id uuid PRIMARY KEY,
    provenance_kind text NOT NULL CHECK (provenance_kind IN ('source', 'synthetic')),
    policies jsonb NOT NULL CHECK (jsonb_typeof(policies) = 'object'),
    capture_scope jsonb NOT NULL CHECK (jsonb_typeof(capture_scope) = 'object'),
    member_ids uuid[] NOT NULL DEFAULT '{}',
    batch_ids uuid[] NOT NULL DEFAULT '{}',
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT true,
    sealed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE TRIGGER dataset_manifest_sealed
    BEFORE UPDATE OR DELETE ON dataset_manifest
    FOR EACH ROW EXECUTE FUNCTION dx_forbid_sealed_update();
