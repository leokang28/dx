CREATE TABLE security_version (
    revision_id uuid PRIMARY KEY REFERENCES fact_revision(id),
    security_id text NOT NULL REFERENCES security_identity(security_id),
    code text NOT NULL,
    exchange text NOT NULL,
    security_type text NOT NULL,
    board text,
    listed boolean,
    st boolean,
    suspended boolean,
    regime_reference text,
    valid_from timestamptz NOT NULL,
    valid_to timestamptz CHECK (valid_to > valid_from)
);
CREATE TRIGGER security_version_immutable BEFORE UPDATE OR DELETE ON security_version FOR EACH ROW EXECUTE FUNCTION reject_mutation();
