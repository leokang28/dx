-- Additive source-reference storage; no source OHLC or article bodies are copied.
CREATE TABLE direct_input_manifest (
    id uuid PRIMARY KEY,
    intent_key text NOT NULL UNIQUE CHECK(length(intent_key) BETWEEN 1 AND 128),
    request_hash text NOT NULL CHECK(request_hash ~ '^[0-9a-f]{64}$'),
    plan jsonb NOT NULL CHECK(jsonb_typeof(plan)='object' AND octet_length(plan::text)<=262144),
    expected_units integer NOT NULL CHECK(expected_units BETWEEN 1 AND 256),
    sealed boolean NOT NULL DEFAULT false,
    content_hash text CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    sealed_at timestamptz,
    CHECK(coalesce(expected_units=jsonb_array_length(plan->'units'),false)),
    CHECK(sealed=(content_hash IS NOT NULL AND sealed_at IS NOT NULL))
);
CREATE TABLE direct_input_slot (
    manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    ordinal integer NOT NULL CHECK(ordinal>=0 AND ordinal<256),
    scope jsonb NOT NULL,
    PRIMARY KEY(manifest_id,ordinal)
);
CREATE TABLE direct_input_unit (
    id uuid PRIMARY KEY,
    manifest_id uuid NOT NULL,
    ordinal integer NOT NULL,
    metadata jsonb NOT NULL CHECK(octet_length(metadata::text)<=262144),
    scanned integer NOT NULL CHECK(scanned BETWEEN 0 AND 100000),
    accepted integer NOT NULL CHECK(accepted>=0),
    rejected integer NOT NULL CHECK(rejected>=0),
    state text NOT NULL DEFAULT 'staged' CHECK(state IN ('staged','sealed','failed')),
    content_hash text CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY(manifest_id,ordinal) REFERENCES direct_input_slot(manifest_id,ordinal),
    CHECK(scanned=accepted+rejected),
    CHECK((state='sealed')=(content_hash IS NOT NULL))
);
CREATE UNIQUE INDEX direct_sealed_slot ON direct_input_unit(manifest_id,ordinal) WHERE state='sealed';
CREATE INDEX direct_unit_attempts ON direct_input_unit(manifest_id,ordinal,created_at,id);
CREATE TABLE direct_input_page (
    unit_id uuid NOT NULL REFERENCES direct_input_unit(id),
    page_index integer NOT NULL CHECK(page_index BETWEEN 0 AND 97),
    member_count integer NOT NULL CHECK(member_count BETWEEN 1 AND 1024),
    content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    PRIMARY KEY(unit_id,page_index)
);
CREATE TABLE direct_input_member (
    unit_id uuid NOT NULL,
    ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 99999),
    page_index integer NOT NULL,
    source_key jsonb NOT NULL CHECK(jsonb_typeof(source_key)='object' AND octet_length(source_key::text)<=1024),
    key_hash text NOT NULL CHECK(key_hash ~ '^[0-9a-f]{64}$'),
    source_content_hash text NOT NULL CHECK(source_content_hash ~ '^[0-9a-f]{64}$'),
    accepted boolean NOT NULL,
    PRIMARY KEY(unit_id,ordinal),
    UNIQUE(unit_id,key_hash),
    FOREIGN KEY(unit_id,page_index) REFERENCES direct_input_page(unit_id,page_index),
    CHECK(page_index=ordinal/1024)
);
CREATE TABLE direct_input_rejection (
    unit_id uuid NOT NULL,
    ordinal integer NOT NULL,
    error_code text NOT NULL CHECK(length(error_code) BETWEEN 1 AND 64),
    field text NOT NULL CHECK(length(field) BETWEEN 1 AND 256),
    reason text NOT NULL CHECK(length(reason) BETWEEN 1 AND 1024),
    PRIMARY KEY(unit_id,ordinal),
    FOREIGN KEY(unit_id,ordinal) REFERENCES direct_input_member(unit_id,ordinal)
);
CREATE FUNCTION guard_direct_slot() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE m direct_input_manifest;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable input slot' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT m FROM direct_input_manifest WHERE id=NEW.manifest_id FOR UPDATE;
    IF m.sealed OR NEW.ordinal>=m.expected_units OR NEW.scope<>(m.plan->'units'->NEW.ordinal) THEN
        RAISE EXCEPTION 'invalid input slot' USING ERRCODE='55000';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER direct_slot_guard BEFORE INSERT OR UPDATE OR DELETE ON direct_input_slot FOR EACH ROW EXECUTE FUNCTION guard_direct_slot();

CREATE FUNCTION guard_direct_reference() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE m_id uuid; u direct_input_unit; is_sealed boolean; is_accepted boolean;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable source reference' USING ERRCODE='55000'; END IF;
    SELECT manifest_id INTO STRICT m_id FROM direct_input_unit WHERE id=NEW.unit_id;
    SELECT sealed INTO STRICT is_sealed FROM direct_input_manifest WHERE id=m_id FOR UPDATE;
    SELECT * INTO STRICT u FROM direct_input_unit WHERE id=NEW.unit_id FOR UPDATE;
    IF is_sealed OR u.state<>'staged' THEN RAISE EXCEPTION 'sealed source reference' USING ERRCODE='55000'; END IF;
    IF TG_TABLE_NAME='direct_input_rejection' THEN
        SELECT accepted INTO STRICT is_accepted FROM direct_input_member WHERE unit_id=NEW.unit_id AND ordinal=NEW.ordinal;
        IF is_accepted THEN RAISE EXCEPTION 'accepted member cannot be rejected' USING ERRCODE='23514'; END IF;
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER direct_page_guard BEFORE INSERT OR UPDATE OR DELETE ON direct_input_page FOR EACH ROW EXECUTE FUNCTION guard_direct_reference();
CREATE TRIGGER direct_member_guard BEFORE INSERT OR UPDATE OR DELETE ON direct_input_member FOR EACH ROW EXECUTE FUNCTION guard_direct_reference();
CREATE TRIGGER direct_rejection_guard BEFORE INSERT OR UPDATE OR DELETE ON direct_input_rejection FOR EACH ROW EXECUTE FUNCTION guard_direct_reference();

CREATE FUNCTION guard_direct_unit() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE is_sealed boolean; actual_scope jsonb;
BEGIN
    IF TG_OP='DELETE' THEN RAISE EXCEPTION 'immutable input unit' USING ERRCODE='55000'; END IF;
    SELECT sealed INTO STRICT is_sealed FROM direct_input_manifest WHERE id=NEW.manifest_id FOR UPDATE;
    IF is_sealed THEN RAISE EXCEPTION 'sealed manifest' USING ERRCODE='55000'; END IF;
    SELECT scope INTO STRICT actual_scope FROM direct_input_slot WHERE manifest_id=NEW.manifest_id AND ordinal=NEW.ordinal;
    IF NEW.metadata->'scope' IS DISTINCT FROM actual_scope OR (NEW.metadata->>'scanned')::int IS DISTINCT FROM NEW.scanned
      OR (NEW.metadata->>'accepted')::int IS DISTINCT FROM NEW.accepted OR (NEW.metadata->>'rejected')::int IS DISTINCT FROM NEW.rejected THEN
        RAISE EXCEPTION 'unit metadata conflict' USING ERRCODE='23514';
    END IF;
    IF TG_OP='INSERT' THEN
        IF NEW.state<>'staged' THEN RAISE EXCEPTION 'new unit must be staged' USING ERRCODE='55000'; END IF;
        RETURN NEW;
    END IF;
    IF OLD.state<>'staged' OR NEW.state NOT IN ('sealed','failed') OR (to_jsonb(NEW)-'state'-'content_hash')<>(to_jsonb(OLD)-'state'-'content_hash') THEN
        RAISE EXCEPTION 'immutable unit metadata' USING ERRCODE='55000';
    END IF;
    IF NEW.state='sealed' THEN
        IF (SELECT count(*) FROM direct_input_member WHERE unit_id=NEW.id)<>NEW.scanned
          OR (SELECT count(*) FROM direct_input_member WHERE unit_id=NEW.id AND accepted)<>NEW.accepted
          OR (SELECT count(*) FROM direct_input_rejection WHERE unit_id=NEW.id)<>NEW.rejected
          OR (SELECT count(*) FROM direct_input_page WHERE unit_id=NEW.id)<>(NEW.scanned+1023)/1024
          OR EXISTS(SELECT 1 FROM direct_input_page p WHERE unit_id=NEW.id AND (page_index>=(NEW.scanned+1023)/1024 OR member_count<>least(1024,NEW.scanned-page_index*1024) OR member_count<>(SELECT count(*) FROM direct_input_member m WHERE m.unit_id=p.unit_id AND m.page_index=p.page_index)))
          OR EXISTS(SELECT 1 FROM direct_input_member WHERE unit_id=NEW.id AND ordinal>=NEW.scanned) THEN
            RAISE EXCEPTION 'incomplete source unit' USING ERRCODE='23514';
        END IF;
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER direct_unit_guard BEFORE INSERT OR UPDATE OR DELETE ON direct_input_unit FOR EACH ROW EXECUTE FUNCTION guard_direct_unit();

CREATE FUNCTION guard_direct_manifest() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='INSERT' THEN
        IF NEW.sealed OR NEW.content_hash IS NOT NULL OR NEW.sealed_at IS NOT NULL THEN RAISE EXCEPTION 'new manifest must be staged' USING ERRCODE='55000'; END IF;
        RETURN NEW;
    END IF;
    IF TG_OP='DELETE' OR OLD.sealed OR NOT NEW.sealed OR (to_jsonb(NEW)-'sealed'-'sealed_at'-'content_hash')<>(to_jsonb(OLD)-'sealed'-'sealed_at'-'content_hash') THEN
        RAISE EXCEPTION 'immutable input manifest' USING ERRCODE='55000';
    END IF;
    IF (SELECT count(*) FROM direct_input_slot WHERE manifest_id=NEW.id)<>NEW.expected_units
      OR (SELECT count(*) FROM direct_input_unit WHERE manifest_id=NEW.id AND state='sealed')<>NEW.expected_units THEN
        RAISE EXCEPTION 'incomplete input manifest' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER direct_manifest_guard BEFORE INSERT OR UPDATE OR DELETE ON direct_input_manifest FOR EACH ROW EXECUTE FUNCTION guard_direct_manifest();
