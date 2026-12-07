CREATE TABLE calendar_version (
    revision_id uuid PRIMARY KEY REFERENCES fact_revision(id),
    exchange text NOT NULL,
    session_date date NOT NULL,
    timezone text NOT NULL,
    is_open boolean NOT NULL
);
CREATE TABLE calendar_session (
    revision_id uuid NOT NULL REFERENCES calendar_version(revision_id),
    ordinal integer NOT NULL CHECK (ordinal >= 0),
    starts_at timestamptz NOT NULL,
    ends_at timestamptz NOT NULL CHECK (ends_at > starts_at),
    PRIMARY KEY (revision_id,ordinal)
);
CREATE TRIGGER calendar_version_immutable BEFORE UPDATE OR DELETE ON calendar_version FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER calendar_session_immutable BEFORE UPDATE OR DELETE ON calendar_session FOR EACH ROW EXECUTE FUNCTION reject_mutation();
