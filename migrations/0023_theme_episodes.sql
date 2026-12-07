-- Additive M3 episode storage. Existing sealed M0--M2 evidence is unchanged.
-- Rollback uses the old executable with a compatible schema; never delete new results.
ALTER TABLE m1_job DROP CONSTRAINT m1_job_kind_check;
ALTER TABLE m1_job ADD CONSTRAINT m1_job_kind_check
    CHECK(kind IN ('capture_inputs','candidate_report','theme_evidence','theme_members','theme_episodes'));

CREATE TABLE episode_intent (
    job_id uuid PRIMARY KEY REFERENCES m1_job(id),
    source_run_id uuid NOT NULL REFERENCES theme_evidence_run(id),
    previous_run_id uuid,
    business_hash text NOT NULL CHECK(business_hash ~ '^[0-9a-f]{64}$'),
    payload jsonb NOT NULL CHECK(jsonb_typeof(payload)='object' AND octet_length(payload::text)<=65536),
    -- PostgreSQL jsonb adds whitespace; the application separately enforces compact 128 MiB.
    frozen_input jsonb NOT NULL CHECK(jsonb_typeof(frozen_input)='object' AND octet_length(frozen_input::text)<=268435456),
    input_hash text NOT NULL CHECK(input_hash ~ '^[0-9a-f]{64}$'),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE TRIGGER episode_intent_immutable BEFORE UPDATE OR DELETE ON episode_intent
    FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE episode_run (
    id uuid PRIMARY KEY REFERENCES episode_intent(job_id),
    chain_id text NOT NULL CHECK(chain_id ~ '^[0-9a-f]{64}$'),
    previous_run_id uuid REFERENCES episode_run(id),
    source_run_id uuid NOT NULL REFERENCES theme_evidence_run(id),
    input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    as_of timestamptz NOT NULL,
    session_date date NOT NULL,
    sequence integer NOT NULL CHECK(sequence>=0),
    policy_hash text NOT NULL CHECK(policy_hash ~ '^[0-9a-f]{64}$'),
    build_fingerprint text NOT NULL CHECK(build_fingerprint ~ '^[0-9a-f]{64}$'),
    rule_hash text NOT NULL CHECK(rule_hash ~ '^[0-9a-f]{64}$'),
    input_hash text NOT NULL CHECK(input_hash ~ '^[0-9a-f]{64}$'),
    prepared_hash text NOT NULL CHECK(prepared_hash ~ '^[0-9a-f]{64}$'),
    expected_snapshots integer NOT NULL CHECK(expected_snapshots BETWEEN 0 AND 21024),
    expected_relations integer NOT NULL CHECK(expected_relations BETWEEN 0 AND 100000),
    expected_frontier integer NOT NULL CHECK(expected_frontier BETWEEN 0 AND 42048),
    expected_expiries integer NOT NULL CHECK(expected_expiries BETWEEN 0 AND 21024),
    step jsonb CHECK(jsonb_typeof(step)='object' AND octet_length(step::text)<=134217728),
    content_hash text CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK((sequence=0)=(previous_run_id IS NULL)),
    CHECK((as_of AT TIME ZONE 'Asia/Shanghai')::date=session_date
        AND (as_of AT TIME ZONE 'Asia/Shanghai')::time>=time '15:00'),
    CHECK((NOT sealed AND step IS NULL AND content_hash IS NULL)
        OR (sealed AND step IS NOT NULL AND content_hash IS NOT NULL AND content_hash=prepared_hash))
);
ALTER TABLE episode_intent ADD FOREIGN KEY(previous_run_id) REFERENCES episode_run(id);
-- History lists use a fixed chain and cutoff with a deterministic run tie-breaker.
CREATE INDEX episode_run_history ON episode_run(chain_id,as_of,id) WHERE sealed;
CREATE INDEX episode_run_predecessor ON episode_run(previous_run_id) WHERE previous_run_id IS NOT NULL;

CREATE FUNCTION guard_episode_intent() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE c jsonb;
BEGIN
    c := NEW.frozen_input->'context';
    IF NOT EXISTS(SELECT 1 FROM m1_job j JOIN theme_evidence_run s ON s.id=NEW.source_run_id
        JOIN candidate_report r ON r.id=s.report_id
        WHERE j.id=NEW.job_id AND j.kind='theme_episodes' AND j.total_units=1
        AND j.manifest_id=s.input_manifest_id AND s.sealed AND r.sealed AND s.mode='exploratory'
        AND c->>'source_run_id'=s.id::text AND c->>'source_hash'=s.content_hash
        AND (c->>'input_manifest_id')::uuid=s.input_manifest_id
        AND (c->>'as_of')::timestamptz=s.as_of AND (c->>'session_date')::date=r.session_date
        AND c->>'mode'=s.mode AND c->>'build_fingerprint'=j.build_fingerprint)
        OR (NEW.payload->>'evidence_run_id')::uuid IS DISTINCT FROM NEW.source_run_id
        OR (NEW.payload->>'previous_run_id')::uuid IS DISTINCT FROM NEW.previous_run_id
        OR NEW.payload->'context' IS DISTINCT FROM jsonb_build_object(
            'as_of',NEW.payload#>'{context,as_of}', 'mode',c->'mode', 'input_manifest_id',c->'input_manifest_id')
        OR (NEW.payload#>>'{context,as_of}')::timestamptz IS DISTINCT FROM (c->>'as_of')::timestamptz
        OR (NEW.previous_run_id IS NULL AND ((c->>'sequence')::integer IS DISTINCT FROM 0 OR c->>'previous_run_hash' IS NOT NULL))
        OR (NEW.previous_run_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM episode_run p
            WHERE p.id=NEW.previous_run_id AND p.sealed AND p.chain_id=c->>'chain_id'
            AND p.policy_hash=c->>'policy_hash' AND p.build_fingerprint=c->>'build_fingerprint'
            AND p.sequence+1=(c->>'sequence')::integer AND p.content_hash=c->>'previous_run_hash'
            AND p.as_of<(c->>'as_of')::timestamptz AND p.session_date<(c->>'session_date')::date)) THEN
        RAISE EXCEPTION 'episode intent source or predecessor differs' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER episode_intent_guard BEFORE INSERT ON episode_intent
    FOR EACH ROW EXECUTE FUNCTION guard_episode_intent();

CREATE TABLE episode_snapshot (
    run_id uuid NOT NULL REFERENCES episode_run(id),
    snapshot_id text NOT NULL CHECK(snapshot_id ~ '^[0-9a-f]{64}$'),
    episode_id text NOT NULL CHECK(episode_id ~ '^[0-9a-f]{64}$'),
    theme_id text NOT NULL CHECK(theme_id ~ '^[0-9a-f]{64}$'),
    source_run_id uuid NOT NULL REFERENCES theme_evidence_run(id),
    members text[] NOT NULL CHECK(cardinality(members)<=10000 AND array_position(members,NULL) IS NULL),
    origin jsonb NOT NULL CHECK(jsonb_typeof(origin)='object'),
    content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=134217728
        AND coalesce(jsonb_typeof(content#>'{observation,source_observation_ids}')='array'
        AND jsonb_array_length(content#>'{observation,source_observation_ids}') BETWEEN 1 AND 21024
        AND jsonb_typeof(content->'parents')='array' AND jsonb_array_length(content->'parents')<=42048,false)),
    content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,snapshot_id),
    UNIQUE(run_id,episode_id),
    UNIQUE(run_id,theme_id)
);
-- Restart discovery filters immutable observations by source identity or member overlap,
-- then intersects the candidate run IDs with the selected predecessor's ancestry.
CREATE INDEX episode_snapshot_theme ON episode_snapshot(theme_id,run_id,snapshot_id);
CREATE INDEX episode_snapshot_members ON episode_snapshot USING gin(members);

CREATE TABLE episode_source_observation (
    run_id uuid NOT NULL,
    snapshot_id text NOT NULL,
    source_run_id uuid NOT NULL,
    observation_id text NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,observation_id),
    FOREIGN KEY(run_id,snapshot_id) REFERENCES episode_snapshot(run_id,snapshot_id),
    FOREIGN KEY(source_run_id,observation_id) REFERENCES theme_observation(run_id,id)
);
CREATE INDEX episode_source_by_snapshot ON episode_source_observation(run_id,snapshot_id,observation_id);

CREATE TABLE episode_relation (
    run_id uuid NOT NULL,
    child_snapshot_id text NOT NULL,
    parent_run_id uuid NOT NULL,
    parent_snapshot_id text NOT NULL,
    transition text NOT NULL CHECK(transition IN ('continued','split','merged','restructured','restarted')),
    evidence jsonb NOT NULL CHECK(jsonb_typeof(evidence)='object' AND octet_length(evidence::text)<=134217728),
    content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,child_snapshot_id,parent_run_id,parent_snapshot_id),
    FOREIGN KEY(run_id,child_snapshot_id) REFERENCES episode_snapshot(run_id,snapshot_id),
    FOREIGN KEY(parent_run_id,parent_snapshot_id) REFERENCES episode_snapshot(run_id,snapshot_id)
);
CREATE INDEX episode_relation_parent ON episode_relation(parent_run_id,parent_snapshot_id,run_id,child_snapshot_id);

CREATE TABLE episode_frontier (
    run_id uuid NOT NULL REFERENCES episode_run(id),
    episode_id text NOT NULL CHECK(episode_id ~ '^[0-9a-f]{64}$'),
    snapshot_run_id uuid NOT NULL,
    snapshot_id text NOT NULL,
    missing_sessions integer NOT NULL CHECK(missing_sessions BETWEEN 0 AND 3),
    unknown_sessions integer NOT NULL CHECK(unknown_sessions>=0),
    content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,episode_id),
    FOREIGN KEY(snapshot_run_id,snapshot_id) REFERENCES episode_snapshot(run_id,snapshot_id)
);
CREATE TABLE episode_expiry (
    run_id uuid NOT NULL REFERENCES episode_run(id),
    episode_id text NOT NULL CHECK(episode_id ~ '^[0-9a-f]{64}$'),
    snapshot_run_id uuid NOT NULL,
    snapshot_id text NOT NULL,
    missing_sessions integer NOT NULL CHECK(missing_sessions>3),
    unknown_sessions integer NOT NULL CHECK(unknown_sessions>=0),
    content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,episode_id),
    FOREIGN KEY(snapshot_run_id,snapshot_id) REFERENCES episode_snapshot(run_id,snapshot_id)
);
CREATE INDEX episode_expiry_snapshot ON episode_expiry(snapshot_run_id,snapshot_id,run_id);

CREATE FUNCTION guard_episode_child() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE r episode_run; p episode_run; s episode_snapshot; c episode_snapshot; f episode_frontier;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable episode evidence' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT r FROM episode_run WHERE id=NEW.run_id FOR UPDATE;
    IF r.sealed THEN RAISE EXCEPTION 'sealed episode run' USING ERRCODE='55000'; END IF;
    IF TG_TABLE_NAME='episode_snapshot' THEN
        IF NEW.source_run_id<>r.source_run_id
            OR NEW.content->>'snapshot_id' IS DISTINCT FROM NEW.snapshot_id
            OR NEW.content->>'episode_id' IS DISTINCT FROM NEW.episode_id
            OR NEW.content->>'rule_hash' IS DISTINCT FROM r.rule_hash
            OR NEW.content->'context' IS DISTINCT FROM (SELECT frozen_input->'context' FROM episode_intent WHERE job_id=r.id)
            OR NEW.content#>'{observation,members}' IS DISTINCT FROM to_jsonb(NEW.members)
            OR NEW.content#>'{observation,origin}' IS DISTINCT FROM NEW.origin
            OR NEW.members IS DISTINCT FROM ARRAY(SELECT DISTINCT v COLLATE "C" FROM unnest(NEW.members) v ORDER BY 1) THEN
            RAISE EXCEPTION 'episode snapshot context differs' USING ERRCODE='23514';
        END IF;
    ELSIF TG_TABLE_NAME='episode_source_observation' THEN
        SELECT * INTO STRICT s FROM episode_snapshot WHERE run_id=NEW.run_id AND snapshot_id=NEW.snapshot_id;
        IF NEW.source_run_id<>r.source_run_id
            OR NOT EXISTS(SELECT 1 FROM theme_observation o WHERE o.run_id=NEW.source_run_id AND o.id=NEW.observation_id
                AND o.theme_id=s.theme_id AND o.origin=s.origin)
            OR NOT coalesce(s.content#>'{observation,source_observation_ids}' @> jsonb_build_array(NEW.observation_id),false) THEN
            RAISE EXCEPTION 'episode source observation differs' USING ERRCODE='23514';
        END IF;
    ELSIF TG_TABLE_NAME='episode_relation' THEN
        SELECT * INTO STRICT p FROM episode_run WHERE id=NEW.parent_run_id;
        SELECT * INTO STRICT s FROM episode_snapshot WHERE run_id=NEW.parent_run_id AND snapshot_id=NEW.parent_snapshot_id;
        SELECT * INTO STRICT c FROM episode_snapshot WHERE run_id=NEW.run_id AND snapshot_id=NEW.child_snapshot_id;
        IF NOT p.sealed OR p.chain_id<>r.chain_id OR p.sequence>=r.sequence OR p.as_of>=r.as_of
            OR c.content->>'transition' IS DISTINCT FROM NEW.transition
            OR NOT coalesce(c.content->'parents' @> jsonb_build_array(jsonb_build_object(
                'episode_id',s.episode_id,'snapshot_id',s.snapshot_id,'evidence',NEW.evidence)),false) THEN
            RAISE EXCEPTION 'episode parent context differs' USING ERRCODE='23514';
        END IF;
    ELSE
        SELECT * INTO STRICT p FROM episode_run WHERE id=NEW.snapshot_run_id;
        SELECT * INTO STRICT s FROM episode_snapshot WHERE run_id=NEW.snapshot_run_id AND snapshot_id=NEW.snapshot_id;
        IF s.episode_id<>NEW.episode_id OR p.chain_id<>r.chain_id OR p.sequence>r.sequence
            OR (p.id<>r.id AND (NOT p.sealed OR p.as_of>=r.as_of))
            OR NEW.missing_sessions::bigint+NEW.unknown_sessions::bigint<>r.sequence::bigint-p.sequence::bigint THEN
            RAISE EXCEPTION 'episode frontier snapshot differs' USING ERRCODE='23514';
        END IF;
        IF NEW.snapshot_run_id=r.id THEN
            IF TG_TABLE_NAME='episode_expiry' OR NEW.missing_sessions<>0 OR NEW.unknown_sessions<>0 THEN
                RAISE EXCEPTION 'new episode cannot be absent' USING ERRCODE='23514';
            END IF;
        ELSE
            SELECT * INTO f FROM episode_frontier WHERE run_id=r.previous_run_id AND episode_id=NEW.episode_id;
            IF NOT FOUND OR f.snapshot_run_id<>NEW.snapshot_run_id OR f.snapshot_id<>NEW.snapshot_id
                OR NOT ((NEW.missing_sessions=f.missing_sessions+1 AND NEW.unknown_sessions=f.unknown_sessions)
                    OR (NEW.missing_sessions=f.missing_sessions AND NEW.unknown_sessions=f.unknown_sessions+1)) THEN
                RAISE EXCEPTION 'episode absence must advance the previous frontier once' USING ERRCODE='23514';
            END IF;
        END IF;
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER episode_snapshot_guard BEFORE INSERT OR UPDATE OR DELETE ON episode_snapshot FOR EACH ROW EXECUTE FUNCTION guard_episode_child();
CREATE TRIGGER episode_source_guard BEFORE INSERT OR UPDATE OR DELETE ON episode_source_observation FOR EACH ROW EXECUTE FUNCTION guard_episode_child();
CREATE TRIGGER episode_relation_guard BEFORE INSERT OR UPDATE OR DELETE ON episode_relation FOR EACH ROW EXECUTE FUNCTION guard_episode_child();
CREATE TRIGGER episode_frontier_guard BEFORE INSERT OR UPDATE OR DELETE ON episode_frontier FOR EACH ROW EXECUTE FUNCTION guard_episode_child();
CREATE TRIGGER episode_expiry_guard BEFORE INSERT OR UPDATE OR DELETE ON episode_expiry FOR EACH ROW EXECUTE FUNCTION guard_episode_child();

CREATE FUNCTION guard_episode_run() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i episode_intent; c jsonb;
BEGIN
    IF TG_OP='INSERT' THEN
        SELECT * INTO STRICT i FROM episode_intent WHERE job_id=NEW.id;
        c := i.frozen_input->'context';
        IF NEW.sealed OR NEW.source_run_id<>i.source_run_id OR NEW.previous_run_id IS DISTINCT FROM i.previous_run_id
            OR NEW.input_hash<>i.input_hash OR NEW.chain_id IS DISTINCT FROM c->>'chain_id'
            OR NEW.policy_hash IS DISTINCT FROM c->>'policy_hash' OR NEW.build_fingerprint IS DISTINCT FROM c->>'build_fingerprint'
            OR NEW.sequence IS DISTINCT FROM (c->>'sequence')::integer
            OR NEW.as_of IS DISTINCT FROM (c->>'as_of')::timestamptz
            OR NEW.session_date IS DISTINCT FROM (c->>'session_date')::date
            OR NEW.input_manifest_id IS DISTINCT FROM (c->>'input_manifest_id')::uuid
            OR NOT EXISTS(SELECT 1 FROM theme_evidence_run s JOIN candidate_report d ON d.id=s.report_id
                WHERE s.id=NEW.source_run_id AND s.sealed AND d.sealed AND s.mode='exploratory'
                AND s.as_of=NEW.as_of AND d.session_date=NEW.session_date AND s.input_manifest_id=NEW.input_manifest_id)
            OR (NEW.previous_run_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM episode_run p WHERE p.id=NEW.previous_run_id
                AND p.sealed AND p.chain_id=NEW.chain_id AND p.policy_hash=NEW.policy_hash AND p.build_fingerprint=NEW.build_fingerprint
                AND p.sequence+1=NEW.sequence AND p.as_of<NEW.as_of AND p.session_date<NEW.session_date)) THEN
            RAISE EXCEPTION 'episode run source or predecessor differs' USING ERRCODE='23514';
        END IF;
        RETURN NEW;
    END IF;
    IF TG_OP='DELETE' OR OLD.sealed OR NOT NEW.sealed
        OR (to_jsonb(NEW)-'sealed'-'step'-'content_hash')<>(to_jsonb(OLD)-'sealed'-'step'-'content_hash') THEN
        RAISE EXCEPTION 'immutable episode run' USING ERRCODE='55000';
    END IF;
    IF (SELECT count(*) FROM episode_snapshot WHERE run_id=NEW.id)<>NEW.expected_snapshots
        OR (SELECT count(*) FROM episode_relation WHERE run_id=NEW.id)<>NEW.expected_relations
        OR (SELECT count(*) FROM episode_frontier WHERE run_id=NEW.id)<>NEW.expected_frontier
        OR (SELECT count(*) FROM episode_expiry WHERE run_id=NEW.id)<>NEW.expected_expiries
        OR (SELECT count(*) FROM episode_source_observation WHERE run_id=NEW.id)<>
            (SELECT expected_observations FROM theme_evidence_run WHERE id=NEW.source_run_id)
        OR EXISTS(SELECT 1 FROM episode_snapshot s WHERE s.run_id=NEW.id
            AND (SELECT count(*) FROM episode_source_observation o WHERE o.run_id=s.run_id AND o.snapshot_id=s.snapshot_id)<>
                jsonb_array_length(s.content#>'{observation,source_observation_ids}'))
        OR EXISTS(SELECT 1 FROM episode_snapshot s WHERE s.run_id=NEW.id
            AND (SELECT count(*) FROM episode_relation p WHERE p.run_id=s.run_id AND p.child_snapshot_id=s.snapshot_id)<>
                jsonb_array_length(s.content->'parents'))
        OR NEW.step->>'content_hash' IS DISTINCT FROM NEW.prepared_hash
        OR NEW.content_hash IS DISTINCT FROM NEW.prepared_hash
        OR NEW.step->>'input_hash' IS DISTINCT FROM NEW.input_hash
        OR NEW.step->>'rule_hash' IS DISTINCT FROM NEW.rule_hash
        OR NEW.step->'context' IS DISTINCT FROM (SELECT frozen_input->'context' FROM episode_intent WHERE job_id=NEW.id)
        OR jsonb_array_length(NEW.step->'snapshots') IS DISTINCT FROM NEW.expected_snapshots THEN
        RAISE EXCEPTION 'incomplete episode output' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER episode_run_guard BEFORE INSERT OR UPDATE OR DELETE ON episode_run FOR EACH ROW EXECUTE FUNCTION guard_episode_run();

ALTER TABLE m1_committed_unit ADD COLUMN episode_run_id uuid REFERENCES episode_run(id);
ALTER TABLE m1_committed_unit DROP CONSTRAINT m1_result_kind;
ALTER TABLE m1_committed_unit ADD CONSTRAINT m1_result_kind
    CHECK(num_nonnulls(input_unit_id,news_run_id,market_run_id,report_id,theme_run_id,member_run_id,episode_run_id)<=1);
