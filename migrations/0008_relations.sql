CREATE TABLE security_relation_version (
    revision_id uuid PRIMARY KEY REFERENCES fact_revision(id),
    security_id text NOT NULL REFERENCES security_identity(security_id),
    target text NOT NULL,
    relation_type text NOT NULL CHECK (relation_type IN ('business','news_mention','concept')),
    valid_from timestamptz NOT NULL,
    valid_to timestamptz CHECK (valid_to > valid_from),
    evidence_revision_id uuid REFERENCES fact_revision(id),
    source_evidence text NOT NULL CHECK (length(btrim(source_evidence)) > 0)
);
CREATE TRIGGER security_relation_immutable BEFORE UPDATE OR DELETE ON security_relation_version FOR EACH ROW EXECUTE FUNCTION reject_mutation();
