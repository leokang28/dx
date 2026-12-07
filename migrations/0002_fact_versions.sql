CREATE TABLE source_fact_version (
    id uuid PRIMARY KEY,
    source text NOT NULL CHECK (length(btrim(source)) > 0),
    fact_kind text NOT NULL CHECK (fact_kind IN ('news','market_bar','security','calendar','security_relation')),
    logical_fact_id text NOT NULL CHECK (length(btrim(logical_fact_id)) > 0),
    source_revision_key text NOT NULL CHECK (length(btrim(source_revision_key)) > 0),
    raw_media_type text NOT NULL,
    raw_payload text NOT NULL,
    raw_hash text NOT NULL CHECK (raw_hash ~ '^[0-9a-f]{64}$'),
    ingested_at timestamptz NOT NULL,
    provenance_kind text NOT NULL CHECK (provenance_kind IN ('source','synthetic')),
    UNIQUE (source, fact_kind, logical_fact_id, source_revision_key)
);
CREATE TABLE fact_revision (
    id uuid PRIMARY KEY,
    source_version_id uuid NOT NULL REFERENCES source_fact_version(id),
    parser_version text NOT NULL CHECK (length(btrim(parser_version)) > 0),
    content_hash text NOT NULL CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    source_order bigint CHECK (source_order >= 0),
    source_order_evidence text,
    operation text NOT NULL CHECK (operation IN ('upsert','retract')),
    retraction_reason text,
    version_published_at timestamptz,
    publication_trusted boolean NOT NULL,
    version_first_seen_at timestamptz,
    first_seen_trusted boolean NOT NULL,
    -- Immutable canonical parsing evidence; typed payload tables carry queryable fields.
    normalized_evidence jsonb NOT NULL,
    UNIQUE(source_version_id, parser_version),
    CHECK (source_order IS NULL OR (source_order_evidence IS NOT NULL AND length(btrim(source_order_evidence)) > 0)),
    CHECK (operation <> 'retract' OR (retraction_reason IS NOT NULL AND length(btrim(retraction_reason)) > 0)),
    CHECK (NOT publication_trusted OR version_published_at IS NOT NULL),
    CHECK (NOT first_seen_trusted OR version_first_seen_at IS NOT NULL)
);
CREATE TRIGGER source_version_immutable BEFORE UPDATE OR DELETE ON source_fact_version FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER fact_revision_immutable BEFORE UPDATE OR DELETE ON fact_revision FOR EACH ROW EXECUTE FUNCTION reject_mutation();
