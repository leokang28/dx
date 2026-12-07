CREATE TABLE frozen_policy (
    kind text NOT NULL,
    version text NOT NULL,
    content_hash text NOT NULL,
    content jsonb NOT NULL,
    PRIMARY KEY(kind,version)
);
CREATE TRIGGER frozen_policy_immutable BEFORE UPDATE OR DELETE ON frozen_policy FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TABLE dataset_manifest (
    id uuid PRIMARY KEY,
    content_hash text NOT NULL,
    policies jsonb NOT NULL,
    capture_scope jsonb NOT NULL,
    member_count integer NOT NULL CHECK (member_count BETWEEN 0 AND 10000),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE TABLE dataset_member (
    dataset_id uuid NOT NULL REFERENCES dataset_manifest(id),
    revision_id uuid NOT NULL REFERENCES fact_revision(id),
    PRIMARY KEY(dataset_id,revision_id)
);
CREATE TABLE dataset_batch (
    dataset_id uuid NOT NULL REFERENCES dataset_manifest(id),
    batch_id uuid NOT NULL REFERENCES ingestion_batch(id),
    PRIMARY KEY(dataset_id,batch_id)
);
CREATE FUNCTION guard_manifest() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' OR OLD.sealed OR NOT NEW.sealed
        OR (to_jsonb(NEW)-'sealed') <> (to_jsonb(OLD)-'sealed') THEN
        RAISE EXCEPTION 'immutable dataset' USING ERRCODE='55000';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER manifest_immutable BEFORE UPDATE OR DELETE ON dataset_manifest FOR EACH ROW EXECUTE FUNCTION guard_manifest();
CREATE FUNCTION guard_dataset_member() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE is_sealed boolean;
BEGIN
    IF TG_OP <> 'INSERT' THEN RAISE EXCEPTION 'immutable membership' USING ERRCODE='55000'; END IF;
    SELECT sealed INTO STRICT is_sealed FROM dataset_manifest WHERE id=NEW.dataset_id FOR UPDATE;
    IF is_sealed THEN RAISE EXCEPTION 'sealed dataset' USING ERRCODE='55000'; END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER dataset_member_guard BEFORE INSERT OR UPDATE OR DELETE ON dataset_member FOR EACH ROW EXECUTE FUNCTION guard_dataset_member();
CREATE TRIGGER dataset_batch_guard BEFORE INSERT OR UPDATE OR DELETE ON dataset_batch FOR EACH ROW EXECUTE FUNCTION guard_dataset_member();
