-- Additive M3 state storage. Existing source data and sealed results are retained.
-- Roll back by stopping state workers and using a schema-compatible executable;
-- do not drop these tables or delete appended results to roll back application code.
-- SQL enforces relationships, lifecycle and field identities. Rust verifies canonical hashes.
ALTER TABLE m1_job DROP CONSTRAINT m1_job_kind_check;
ALTER TABLE m1_job ADD CONSTRAINT m1_job_kind_check
    CHECK(kind IN ('capture_inputs','candidate_report','theme_evidence','theme_members','theme_episodes','theme_states'));

CREATE TABLE theme_state_intent (
    job_id uuid PRIMARY KEY REFERENCES m1_job(id),
    episode_id text NOT NULL CHECK(episode_id ~ '^[0-9a-f]{64}$'),
    prior_member_run_id uuid REFERENCES theme_member_run(id),
    previous_run_id uuid,
    previous_as_of timestamptz,
    business_hash text NOT NULL CHECK(business_hash ~ '^[0-9a-f]{64}$'),
    payload jsonb NOT NULL CHECK(jsonb_typeof(payload)='object' AND octet_length(payload::text)<=65536),
    -- PreparedStateInput wrapper; application compact JSON remains limited to 128 MiB.
    frozen_input jsonb NOT NULL CHECK(jsonb_typeof(frozen_input)='object' AND octet_length(frozen_input::text)<=268435456),
    input_hash text NOT NULL CHECK(input_hash ~ '^[0-9a-f]{64}$'),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    UNIQUE(job_id,input_hash),
    CHECK((previous_run_id IS NULL)=(previous_as_of IS NULL)),
    CHECK(coalesce(jsonb_typeof(frozen_input->'input')='object'
        AND jsonb_typeof(frozen_input#>'{input,days}')='array'
        AND jsonb_array_length(frozen_input#>'{input,days}') BETWEEN 1 AND 21
        AND (frozen_input->>'rule_hash') ~ '^[0-9a-f]{64}$',false))
);
CREATE TRIGGER theme_state_intent_immutable BEFORE UPDATE OR DELETE ON theme_state_intent
    FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE theme_state_source (
    job_id uuid NOT NULL REFERENCES theme_state_intent(job_id),
    ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 20),
    episode_run_id uuid NOT NULL REFERENCES episode_run(id),
    report_id uuid NOT NULL REFERENCES candidate_report(id),
    member_run_id uuid REFERENCES theme_member_run(id),
    as_of timestamptz NOT NULL,
    episode_hash text NOT NULL CHECK(episode_hash ~ '^[0-9a-f]{64}$'),
    report_hash text NOT NULL CHECK(report_hash ~ '^[0-9a-f]{64}$'),
    member_hash text CHECK(member_hash ~ '^[0-9a-f]{64}$'),
    PRIMARY KEY(job_id,ordinal),
    UNIQUE(job_id,episode_run_id),
    UNIQUE(job_id,as_of),
    UNIQUE(job_id,ordinal,episode_run_id,as_of),
    CHECK((member_run_id IS NULL)=(member_hash IS NULL))
);

CREATE TABLE theme_state_run (
    id uuid PRIMARY KEY REFERENCES theme_state_intent(job_id),
    episode_id text NOT NULL CHECK(episode_id ~ '^[0-9a-f]{64}$'),
    mode text NOT NULL CHECK(mode='exploratory'),
    provenance text NOT NULL CHECK(provenance IN ('source','synthetic')),
    first_as_of timestamptz NOT NULL,
    last_as_of timestamptz NOT NULL,
    policy_hash text NOT NULL CHECK(policy_hash ~ '^[0-9a-f]{64}$'),
    build_fingerprint text NOT NULL CHECK(build_fingerprint ~ '^[0-9a-f]{64}$'),
    rule_version text NOT NULL CHECK(rule_version='m3-state-v1'),
    rule_hash text NOT NULL CHECK(rule_hash ~ '^[0-9a-f]{64}$'),
    -- Domain StateInputs hash and PreparedStateInput wrapper hash are separate identities.
    input_hash text NOT NULL CHECK(input_hash ~ '^[0-9a-f]{64}$'),
    frozen_input_hash text NOT NULL CHECK(frozen_input_hash ~ '^[0-9a-f]{64}$'),
    prepared_hash text NOT NULL CHECK(prepared_hash ~ '^[0-9a-f]{64}$'),
    expected_snapshots integer NOT NULL CHECK(expected_snapshots BETWEEN 1 AND 21),
    result jsonb CHECK(jsonb_typeof(result)='object' AND octet_length(result::text)<=134217728),
    content_hash text CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY(id,frozen_input_hash) REFERENCES theme_state_intent(job_id,input_hash),
    CHECK(first_as_of<=last_as_of),
    CHECK((NOT sealed AND result IS NULL AND content_hash IS NULL)
        OR (sealed AND result IS NOT NULL AND content_hash IS NOT NULL AND content_hash=prepared_hash))
);
ALTER TABLE theme_state_intent ADD FOREIGN KEY(previous_run_id) REFERENCES theme_state_run(id);
-- Explicit episode history, ordered by the immutable window endpoint and run identity.
CREATE INDEX theme_state_run_history ON theme_state_run(episode_id,last_as_of,id) WHERE sealed;

CREATE TABLE theme_state_snapshot (
    run_id uuid NOT NULL REFERENCES theme_state_run(id),
    ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 20),
    as_of timestamptz NOT NULL,
    source_episode_run_id uuid NOT NULL,
    episode_id text NOT NULL CHECK(episode_id ~ '^[0-9a-f]{64}$'),
    state text NOT NULL CHECK(state IN ('unobserved','anomaly','emerging','expanding','crowded','diverging','recovering','consolidating','declining','inactive')),
    state_status text NOT NULL CHECK(state_status IN ('provisional','supported','insufficient_data')),
    changed_at timestamptz NOT NULL,
    content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=134217728),
    content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    PRIMARY KEY(run_id,as_of),
    UNIQUE(run_id,ordinal),
    FOREIGN KEY(run_id,ordinal,source_episode_run_id,as_of)
        REFERENCES theme_state_source(job_id,ordinal,episode_run_id,as_of),
    CHECK(changed_at<=as_of)
);
ALTER TABLE theme_state_intent ADD FOREIGN KEY(previous_run_id,previous_as_of)
    REFERENCES theme_state_snapshot(run_id,as_of);

CREATE FUNCTION guard_theme_state_source() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i theme_state_intent; d jsonb; p jsonb;
BEGIN
    IF TG_OP<>'INSERT' THEN
        RAISE EXCEPTION 'immutable state source' USING ERRCODE='55000';
    END IF;
    SELECT * INTO STRICT i FROM theme_state_intent WHERE job_id=NEW.job_id FOR UPDATE;
    d := i.frozen_input->'input'->'days'->NEW.ordinal;
    p := i.payload->'sources'->NEW.ordinal;
    IF jsonb_typeof(d) IS DISTINCT FROM 'object' OR jsonb_typeof(p) IS DISTINCT FROM 'object'
        OR (d->>'episode_run_id')::uuid IS DISTINCT FROM NEW.episode_run_id
        OR (p->>'episode_run_id')::uuid IS DISTINCT FROM NEW.episode_run_id
        OR (d->>'report_id')::uuid IS DISTINCT FROM NEW.report_id
        OR (d->>'as_of')::timestamptz IS DISTINCT FROM NEW.as_of
        OR (p->>'as_of')::timestamptz IS DISTINCT FROM NEW.as_of
        OR d->>'episode_run_hash' IS DISTINCT FROM NEW.episode_hash
        OR d->>'report_hash' IS DISTINCT FROM NEW.report_hash
        OR (p->>'member_run_id')::uuid IS DISTINCT FROM NEW.member_run_id
        OR d->>'confirmation_source_hash' IS DISTINCT FROM NEW.member_hash
        OR (d->>'confirmation_complete')::boolean IS DISTINCT FROM (NEW.member_run_id IS NOT NULL)
        OR NOT EXISTS(SELECT 1 FROM episode_run e
            JOIN episode_intent x ON x.job_id=e.id
            JOIN theme_evidence_run t ON t.id=e.source_run_id
            JOIN candidate_report r ON r.id=t.report_id
            WHERE e.id=NEW.episode_run_id AND r.id=NEW.report_id
            AND e.sealed AND t.sealed AND r.sealed
            AND e.content_hash=NEW.episode_hash AND r.content_hash=NEW.report_hash
            AND e.as_of=NEW.as_of AND t.as_of=NEW.as_of AND r.as_of=NEW.as_of
            AND e.session_date=r.session_date AND r.session_date=(d->>'session_date')::date
            AND e.input_manifest_id=t.input_manifest_id AND t.input_manifest_id=r.input_manifest_id
            AND t.mode=i.frozen_input#>>'{input,mode}' AND r.mode=t.mode
            AND e.policy_hash=i.frozen_input#>>'{input,policy_hash}'
            AND x.frozen_input->>'provenance'=i.frozen_input#>>'{input,provenance}'
            AND x.frozen_input#>>'{context,mode}'=r.mode
            AND (x.frozen_input#>>'{context,source_run_id}')::uuid=t.id
            AND x.frozen_input#>>'{context,source_hash}'=t.content_hash
            AND (x.frozen_input#>>'{context,input_manifest_id}')::uuid=r.input_manifest_id
            AND (x.frozen_input#>>'{context,as_of}')::timestamptz=e.as_of
            AND (x.frozen_input#>>'{context,session_date}')::date=e.session_date
            AND x.frozen_input#>>'{context,chain_id}'=e.chain_id
            AND x.frozen_input#>>'{context,policy_hash}'=e.policy_hash
            AND x.frozen_input#>>'{context,build_fingerprint}'=e.build_fingerprint
            AND (x.frozen_input#>>'{context,sequence}')::integer=e.sequence)
        OR (NEW.member_run_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM theme_member_run m
            JOIN candidate_report r ON r.id=NEW.report_id
            WHERE m.id=NEW.member_run_id AND m.sealed AND m.content_hash=NEW.member_hash
            AND m.as_of=NEW.as_of AND m.mode=r.mode AND m.evaluation_report_id=r.id
            AND m.input_manifest_id=r.input_manifest_id
            AND m.frozen_context->>'evaluation_report_hash'=NEW.report_hash)) THEN
        RAISE EXCEPTION 'state source differs from frozen coordinates' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_state_source_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_state_source
    FOR EACH ROW EXECUTE FUNCTION guard_theme_state_source();

-- Defer only the multi-row completeness check: an intent and all 1..21 sources
-- are committed together. Sources remain individually checked and append-only.
CREATE FUNCTION check_theme_state_intent() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i theme_state_intent; j m1_job; n integer; first_source theme_state_source;
    last_source theme_state_source; first_episode episode_run; source_row theme_state_source;
    e episode_run; prior_episode episode_run; c jsonb;
BEGIN
    SELECT * INTO STRICT i FROM theme_state_intent WHERE job_id=NEW.job_id;
    SELECT * INTO STRICT j FROM m1_job WHERE id=i.job_id;
    n := jsonb_array_length(i.frozen_input#>'{input,days}');
    IF jsonb_typeof(i.payload->'sources') IS DISTINCT FROM 'array'
        OR jsonb_array_length(i.payload->'sources') IS DISTINCT FROM n
        OR n NOT BETWEEN 1 AND 21
        OR (SELECT count(*) FROM theme_state_source WHERE job_id=i.job_id) IS DISTINCT FROM n::bigint
        OR (SELECT min(ordinal) FROM theme_state_source WHERE job_id=i.job_id) IS DISTINCT FROM 0
        OR (SELECT max(ordinal) FROM theme_state_source WHERE job_id=i.job_id) IS DISTINCT FROM n-1
        OR j.kind IS DISTINCT FROM 'theme_states' OR j.total_units IS DISTINCT FROM 1
        OR i.payload->>'episode_id' IS DISTINCT FROM i.episode_id
        OR i.frozen_input#>>'{input,episode_id}' IS DISTINCT FROM i.episode_id
        OR i.frozen_input#>>'{input,mode}' IS DISTINCT FROM 'exploratory'
        OR NOT coalesce(i.frozen_input#>>'{input,provenance}' IN ('source','synthetic'),false)
        OR NOT coalesce((i.frozen_input#>>'{input,policy_hash}') ~ '^[0-9a-f]{64}$',false)
        OR i.frozen_input->>'business_hash' IS DISTINCT FROM i.business_hash
        OR i.frozen_input->>'build_fingerprint' IS DISTINCT FROM j.build_fingerprint
        OR NOT coalesce(j.build_fingerprint ~ '^[0-9a-f]{64}$',false)
        OR i.payload#>>'{rules,version}' IS DISTINCT FROM 'm3-state-v1'
        OR (i.payload->>'prior_member_run_id')::uuid IS DISTINCT FROM i.prior_member_run_id
        OR (i.payload#>>'{previous,run_id}')::uuid IS DISTINCT FROM i.previous_run_id
        OR (i.payload#>>'{previous,snapshot_as_of}')::timestamptz IS DISTINCT FROM i.previous_as_of THEN
        RAISE EXCEPTION 'incomplete state intent' USING ERRCODE='23514';
    END IF;
    SELECT * INTO STRICT first_source FROM theme_state_source WHERE job_id=i.job_id AND ordinal=0;
    SELECT * INTO STRICT last_source FROM theme_state_source WHERE job_id=i.job_id AND ordinal=n-1;
    SELECT * INTO STRICT first_episode FROM episode_run WHERE id=first_source.episode_run_id;
    -- Match the application's 10000-predecessor budget, plus the selected current
    -- run. A missing current observation may use an ancestor on this exact branch.
    IF NOT EXISTS(
        WITH RECURSIVE ancestry AS (
            SELECT id,previous_run_id,0 AS depth FROM episode_run
                WHERE id=first_source.episode_run_id AND sealed
            UNION ALL
            SELECT p.id,p.previous_run_id,a.depth+1 FROM episode_run p
                JOIN ancestry a ON p.id=a.previous_run_id WHERE p.sealed AND a.depth<10000
        )
        SELECT 1 FROM ancestry a JOIN episode_snapshot s ON s.run_id=a.id
            WHERE s.episode_id=i.episode_id
            AND NOT EXISTS(SELECT 1 FROM ancestry tail
                WHERE tail.depth=10000 AND tail.previous_run_id IS NOT NULL)
    ) THEN
        RAISE EXCEPTION 'state episode is absent from the bounded selected branch' USING ERRCODE='23514';
    END IF;
    IF NOT EXISTS(SELECT 1 FROM candidate_report r WHERE r.id=last_source.report_id
        AND r.input_manifest_id=j.manifest_id
        AND (i.frozen_input->>'input_manifest_id')::uuid=r.input_manifest_id)
        OR (i.prior_member_run_id IS NULL AND (
            i.frozen_input#>'{input,prior_member_hash}' IS DISTINCT FROM 'null'::jsonb
            OR i.frozen_input#>'{input,prior_member_as_of}' IS DISTINCT FROM 'null'::jsonb
            OR i.frozen_input#>'{input,pool}' IS DISTINCT FROM '[]'::jsonb))
        OR (i.prior_member_run_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM theme_member_run m
            WHERE m.id=i.prior_member_run_id AND m.sealed AND m.as_of<first_source.as_of
            AND m.mode=i.frozen_input#>>'{input,mode}'
            AND m.content_hash=i.frozen_input#>>'{input,prior_member_hash}'
            AND m.as_of=(i.frozen_input#>>'{input,prior_member_as_of}')::timestamptz))
        OR (i.previous_run_id IS NULL AND i.frozen_input->'previous' IS DISTINCT FROM 'null'::jsonb)
        OR (i.previous_run_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM theme_state_run p
            JOIN theme_state_snapshot s ON s.run_id=p.id
            WHERE p.id=i.previous_run_id AND p.sealed AND s.as_of=i.previous_as_of
            AND s.as_of<first_source.as_of AND p.episode_id=i.episode_id AND s.episode_id=i.episode_id
            AND p.rule_hash=i.frozen_input->>'rule_hash'
            AND p.rule_version=i.payload#>>'{rules,version}'
            AND p.build_fingerprint=j.build_fingerprint
            AND p.mode=i.frozen_input#>>'{input,mode}'
            AND p.provenance=i.frozen_input#>>'{input,provenance}'
            AND p.policy_hash=i.frozen_input#>>'{input,policy_hash}'
            AND s.content=i.frozen_input->'previous'
            AND first_episode.previous_run_id=s.source_episode_run_id)) THEN
        RAISE EXCEPTION 'state intent manifest or previous context differs' USING ERRCODE='23514';
    END IF;
    FOR source_row IN SELECT * FROM theme_state_source WHERE job_id=i.job_id ORDER BY ordinal LOOP
        SELECT * INTO STRICT e FROM episode_run WHERE id=source_row.episode_run_id;
        SELECT frozen_input->'context' INTO STRICT c FROM episode_intent WHERE job_id=e.id;
        IF source_row.ordinal>0 AND (
            e.previous_run_id IS DISTINCT FROM prior_episode.id
            OR c->>'previous_run_hash' IS DISTINCT FROM prior_episode.content_hash
            OR e.sequence IS DISTINCT FROM prior_episode.sequence+1
            OR e.chain_id IS DISTINCT FROM prior_episode.chain_id
            OR e.policy_hash IS DISTINCT FROM prior_episode.policy_hash
            OR e.build_fingerprint IS DISTINCT FROM prior_episode.build_fingerprint
            OR e.as_of<=prior_episode.as_of OR e.session_date<=prior_episode.session_date) THEN
            RAISE EXCEPTION 'state sources must follow the selected episode branch' USING ERRCODE='23514';
        END IF;
        prior_episode := e;
    END LOOP;
    RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER theme_state_intent_complete AFTER INSERT ON theme_state_intent
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_theme_state_intent();

CREATE FUNCTION guard_theme_state_snapshot() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE r theme_state_run; d jsonb;
BEGIN
    IF TG_OP<>'INSERT' THEN
        RAISE EXCEPTION 'immutable state snapshot' USING ERRCODE='55000';
    END IF;
    SELECT * INTO STRICT r FROM theme_state_run WHERE id=NEW.run_id FOR UPDATE;
    IF r.sealed THEN RAISE EXCEPTION 'sealed state run' USING ERRCODE='55000'; END IF;
    SELECT frozen_input->'input'->'days'->NEW.ordinal INTO STRICT d
        FROM theme_state_intent WHERE job_id=r.id;
    IF NEW.ordinal>=r.expected_snapshots OR NEW.episode_id IS DISTINCT FROM r.episode_id
        OR NEW.as_of<r.first_as_of OR NEW.as_of>r.last_as_of
        OR NEW.content->>'episode_id' IS DISTINCT FROM NEW.episode_id
        OR NEW.content->>'mode' IS DISTINCT FROM r.mode
        OR NEW.content->>'provenance' IS DISTINCT FROM r.provenance
        OR NEW.content->>'policy_hash' IS DISTINCT FROM r.policy_hash
        OR NEW.content->>'rule_hash' IS DISTINCT FROM r.rule_hash
        OR NEW.content->>'content_hash' IS DISTINCT FROM NEW.content_hash
        OR NEW.content->>'state' IS DISTINCT FROM NEW.state
        OR NEW.content->>'state_status' IS DISTINCT FROM NEW.state_status
        OR (NEW.content->>'changed_at')::timestamptz IS DISTINCT FROM NEW.changed_at
        OR (NEW.content#>>'{frame,as_of}')::timestamptz IS DISTINCT FROM NEW.as_of
        OR (NEW.content#>>'{frame,session_date}')::date IS DISTINCT FROM (d->>'session_date')::date
        OR (d->>'as_of')::timestamptz IS DISTINCT FROM NEW.as_of
        OR (d->>'episode_run_id')::uuid IS DISTINCT FROM NEW.source_episode_run_id
        OR NOT coalesce((NEW.content->>'source_hash') ~ '^[0-9a-f]{64}$',false)
        OR NOT coalesce(NEW.content->'previous_hash'='null'::jsonb
            OR (NEW.content->>'previous_hash') ~ '^[0-9a-f]{64}$',false) THEN
        RAISE EXCEPTION 'state snapshot differs from frozen source' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_state_snapshot_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_state_snapshot
    FOR EACH ROW EXECUTE FUNCTION guard_theme_state_snapshot();

CREATE FUNCTION guard_theme_state_run() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i theme_state_intent; n integer; row_count bigint; first_ordinal integer;
    last_ordinal integer; stored_bytes bigint; snapshots jsonb; previous_hash text;
    snapshot theme_state_snapshot;
BEGIN
    IF TG_OP='DELETE' THEN
        RAISE EXCEPTION 'immutable state run' USING ERRCODE='55000';
    END IF;
    SELECT * INTO STRICT i FROM theme_state_intent WHERE job_id=NEW.id;
    IF TG_OP='INSERT' THEN
        n := jsonb_array_length(i.frozen_input#>'{input,days}');
        IF NEW.sealed OR NEW.result IS NOT NULL OR NEW.content_hash IS NOT NULL
            OR NEW.episode_id IS DISTINCT FROM i.episode_id
            OR NEW.mode IS DISTINCT FROM i.frozen_input#>>'{input,mode}'
            OR NEW.provenance IS DISTINCT FROM i.frozen_input#>>'{input,provenance}'
            OR NEW.policy_hash IS DISTINCT FROM i.frozen_input#>>'{input,policy_hash}'
            OR NEW.build_fingerprint IS DISTINCT FROM i.frozen_input->>'build_fingerprint'
            OR NEW.rule_version IS DISTINCT FROM i.payload#>>'{rules,version}'
            OR NEW.rule_hash IS DISTINCT FROM i.frozen_input->>'rule_hash'
            OR NEW.frozen_input_hash IS DISTINCT FROM i.input_hash
            OR NEW.expected_snapshots IS DISTINCT FROM n
            OR NEW.first_as_of IS DISTINCT FROM (i.frozen_input#>>'{input,days,0,as_of}')::timestamptz
            OR NEW.last_as_of IS DISTINCT FROM (i.frozen_input->'input'->'days'->(n-1)->>'as_of')::timestamptz
            OR (SELECT count(*) FROM theme_state_source WHERE job_id=NEW.id) IS DISTINCT FROM n::bigint THEN
            RAISE EXCEPTION 'state run differs from immutable intent' USING ERRCODE='23514';
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.sealed OR NOT NEW.sealed
        OR (to_jsonb(NEW)-'sealed'-'result'-'content_hash') IS DISTINCT FROM
            (to_jsonb(OLD)-'sealed'-'result'-'content_hash') THEN
        RAISE EXCEPTION 'immutable state run' USING ERRCODE='55000';
    END IF;
    SELECT count(*),min(ordinal),max(ordinal),coalesce(sum(octet_length(content::text)),0)
        INTO row_count,first_ordinal,last_ordinal,stored_bytes FROM theme_state_snapshot WHERE run_id=NEW.id;
    IF row_count IS DISTINCT FROM NEW.expected_snapshots::bigint
        OR first_ordinal IS DISTINCT FROM 0 OR last_ordinal IS DISTINCT FROM NEW.expected_snapshots-1
        OR stored_bytes>134217728 THEN
        RAISE EXCEPTION 'incomplete or oversized state snapshots' USING ERRCODE='23514';
    END IF;
    SELECT jsonb_agg(content ORDER BY ordinal) INTO snapshots FROM theme_state_snapshot WHERE run_id=NEW.id;
    IF NEW.content_hash IS DISTINCT FROM NEW.prepared_hash
        OR NEW.result->>'content_hash' IS DISTINCT FROM NEW.prepared_hash
        OR NEW.result->>'input_hash' IS DISTINCT FROM NEW.input_hash
        OR NEW.result->>'rule_hash' IS DISTINCT FROM NEW.rule_hash
        OR NEW.result->>'rule_version' IS DISTINCT FROM NEW.rule_version
        OR NEW.result->>'provenance' IS DISTINCT FROM NEW.provenance
        OR NEW.result->'snapshots' IS DISTINCT FROM snapshots THEN
        RAISE EXCEPTION 'state result differs from staged snapshots' USING ERRCODE='23514';
    END IF;
    previous_hash := i.frozen_input#>>'{previous,content_hash}';
    FOR snapshot IN SELECT * FROM theme_state_snapshot WHERE run_id=NEW.id ORDER BY ordinal LOOP
        IF snapshot.content->>'previous_hash' IS DISTINCT FROM previous_hash THEN
            RAISE EXCEPTION 'state snapshot hash chain differs' USING ERRCODE='23514';
        END IF;
        previous_hash := snapshot.content_hash;
    END LOOP;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_state_run_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_state_run
    FOR EACH ROW EXECUTE FUNCTION guard_theme_state_run();

ALTER TABLE m1_committed_unit ADD COLUMN state_run_id uuid REFERENCES theme_state_run(id);
ALTER TABLE m1_committed_unit DROP CONSTRAINT m1_result_kind;
ALTER TABLE m1_committed_unit ADD CONSTRAINT m1_result_kind
    CHECK(num_nonnulls(input_unit_id,news_run_id,market_run_id,report_id,theme_run_id,member_run_id,episode_run_id,state_run_id)<=1);
