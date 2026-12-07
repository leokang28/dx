CREATE TABLE news_version (
    revision_id uuid PRIMARY KEY REFERENCES fact_revision(id),
    title text NOT NULL CHECK (length(btrim(title)) > 0),
    body text,
    title_only boolean NOT NULL,
    body_version_id text NOT NULL CHECK (length(body_version_id) > 0),
    backfilled boolean NOT NULL,
    url text,
    original_published_at timestamptz,
    event_time timestamptz,
    CHECK ((title_only AND body IS NULL) OR (NOT title_only AND body IS NOT NULL AND length(btrim(body)) > 0))
);
CREATE TRIGGER news_version_immutable BEFORE UPDATE OR DELETE ON news_version FOR EACH ROW EXECUTE FUNCTION reject_mutation();
