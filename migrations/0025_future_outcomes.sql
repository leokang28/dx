-- Additive future-outcome storage; preserve existing source data and all results.
-- Roll back application code by stopping outcome workers and using a compatible
-- executable, not by deleting appended outcomes or rewriting older migrations.
-- SQL binds identities, ancestry and publication. Rust verifies canonical hashes,
-- completion-versus-correction fact retention and the numerical result. M1's
-- final transaction remains responsible for lease fencing and the job receipt.
ALTER TABLE m1_job DROP CONSTRAINT m1_job_kind_check;
ALTER TABLE m1_job ADD CONSTRAINT m1_job_kind_check
    CHECK(kind IN ('capture_inputs','candidate_report','theme_evidence','theme_members','theme_episodes','theme_states','theme_outcomes'));

CREATE TABLE theme_outcome_plan (
    plan_hash text PRIMARY KEY CHECK(plan_hash ~ '^[0-9a-f]{64}$'),
    episode_run_id uuid NOT NULL REFERENCES episode_run(id),
    episode_id text NOT NULL CHECK(episode_id ~ '^[0-9a-f]{64}$'),
    snapshot_id text NOT NULL CHECK(snapshot_id ~ '^[0-9a-f]{64}$'),
    trigger_as_of timestamptz NOT NULL CHECK(isfinite(trigger_as_of)),
    content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
    FOREIGN KEY(episode_run_id,snapshot_id) REFERENCES episode_snapshot(run_id,snapshot_id)
);

CREATE TABLE theme_outcome_intent (
    job_id uuid PRIMARY KEY REFERENCES m1_job(id),
    plan_hash text NOT NULL REFERENCES theme_outcome_plan(plan_hash),
    previous_run_id uuid,
    business_hash text NOT NULL CHECK(business_hash ~ '^[0-9a-f]{64}$'),
    payload jsonb NOT NULL CHECK(jsonb_typeof(payload)='object' AND octet_length(payload::text)<=2097152),
    -- PreparedOutcomeInput; compact application encoding remains capped at 128 MiB.
    frozen_input jsonb NOT NULL CHECK(jsonb_typeof(frozen_input)='object' AND octet_length(frozen_input::text)<=268435456),
    input_hash text NOT NULL CHECK(input_hash ~ '^[0-9a-f]{64}$'),
    expected_sources integer NOT NULL CHECK(expected_sources BETWEEN 1 AND 12),
    UNIQUE(job_id,input_hash)
);
CREATE TABLE theme_outcome_source (
    job_id uuid NOT NULL REFERENCES theme_outcome_intent(job_id),
    ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 11),
    report_id uuid NOT NULL REFERENCES candidate_report(id),
    report_hash text NOT NULL CHECK(report_hash ~ '^[0-9a-f]{64}$'),
    as_of timestamptz NOT NULL CHECK(isfinite(as_of)),
    episode_run_id uuid REFERENCES episode_run(id),
    member_run_id uuid REFERENCES theme_member_run(id),
    state_run_id uuid REFERENCES theme_state_run(id),
    PRIMARY KEY(job_id,ordinal),
    UNIQUE(job_id,report_id),
    UNIQUE(job_id,as_of),
    CHECK(episode_run_id IS NOT NULL OR (member_run_id IS NULL AND state_run_id IS NULL))
);

CREATE TABLE theme_outcome_run (
    id uuid PRIMARY KEY REFERENCES theme_outcome_intent(job_id),
    plan_hash text NOT NULL REFERENCES theme_outcome_plan(plan_hash),
    episode_id text NOT NULL CHECK(episode_id ~ '^[0-9a-f]{64}$'),
    mode text NOT NULL CHECK(mode='exploratory'),
    provenance text NOT NULL CHECK(provenance IN ('source','synthetic')),
    source_as_of timestamptz NOT NULL CHECK(isfinite(source_as_of)),
    evaluation_as_of timestamptz NOT NULL CHECK(isfinite(evaluation_as_of)),
    visible_from timestamptz NOT NULL CHECK(isfinite(visible_from)),
    correction_floor timestamptz CHECK(isfinite(correction_floor)),
    previous_run_id uuid REFERENCES theme_outcome_run(id),
    revision_kind text NOT NULL CHECK(revision_kind IN ('initial','completion','correction')),
    build_fingerprint text NOT NULL CHECK(build_fingerprint ~ '^[0-9a-f]{64}$'),
    rule_version text NOT NULL CHECK(rule_version='m3-outcome-v1'),
    rule_hash text NOT NULL CHECK(rule_hash ~ '^[0-9a-f]{64}$'),
    -- OutcomeData and PreparedOutcomeInput have different canonical identities.
    input_hash text NOT NULL CHECK(input_hash ~ '^[0-9a-f]{64}$'),
    frozen_input_hash text NOT NULL CHECK(frozen_input_hash ~ '^[0-9a-f]{64}$'),
    prepared_hash text NOT NULL CHECK(prepared_hash ~ '^[0-9a-f]{64}$'),
    expected_windows integer NOT NULL CHECK(expected_windows=4),
    result jsonb CHECK(jsonb_typeof(result)='object' AND octet_length(result::text)<=134217728),
    content_hash text CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY(id,frozen_input_hash) REFERENCES theme_outcome_intent(job_id,input_hash),
    CHECK(source_as_of<=evaluation_as_of AND visible_from=evaluation_as_of),
    CHECK(correction_floor IS NULL OR correction_floor<=visible_from),
    CHECK((NOT sealed AND result IS NULL AND content_hash IS NULL)
        OR (sealed AND result IS NOT NULL AND content_hash IS NOT NULL AND content_hash=prepared_hash))
);
ALTER TABLE theme_outcome_intent ADD FOREIGN KEY(previous_run_id) REFERENCES theme_outcome_run(id);
-- Only published versions form the single chain. Cancelled or failed attempts
-- keep their immutable intent and staging rows without reserving a chain slot.
-- These indexes arbitrate concurrent publication even when prechecks race.
CREATE UNIQUE INDEX theme_outcome_initial_run ON theme_outcome_run(plan_hash)
    WHERE previous_run_id IS NULL AND sealed;
CREATE UNIQUE INDEX theme_outcome_successor_run ON theme_outcome_run(previous_run_id)
    WHERE previous_run_id IS NOT NULL AND sealed;

CREATE TABLE theme_outcome_window (
    run_id uuid NOT NULL REFERENCES theme_outcome_run(id),
    ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 3),
    horizon integer NOT NULL CHECK(horizon IN (1,3,5,10)),
    content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=16777216),
    content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    PRIMARY KEY(run_id,ordinal),
    UNIQUE(run_id,horizon)
);

-- Match state_ancestry: selected current run plus at most 10000 predecessors.
-- An overlong branch is rejected even when the requested ancestor appears early.
CREATE FUNCTION outcome_episode_contains(descendant uuid, ancestor uuid)
RETURNS boolean LANGUAGE sql STABLE AS $$
    WITH RECURSIVE ancestry AS (
        SELECT id,previous_run_id,0 AS depth FROM episode_run WHERE id=descendant AND sealed
        UNION ALL
        SELECT p.id,p.previous_run_id,a.depth+1 FROM episode_run p
            JOIN ancestry a ON p.id=a.previous_run_id WHERE p.sealed AND a.depth<10000
    )
    SELECT EXISTS(SELECT 1 FROM ancestry WHERE id=ancestor)
        AND NOT EXISTS(SELECT 1 FROM ancestry WHERE depth=10000 AND previous_run_id IS NOT NULL)
$$;

CREATE FUNCTION guard_theme_outcome_plan() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE c jsonb; e episode_run; s episode_snapshot; t theme_evidence_run; r candidate_report;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable outcome plan' USING ERRCODE='55000'; END IF;
    c := NEW.content->'candidate';
    IF jsonb_typeof(c) IS DISTINCT FROM 'object'
        OR NEW.content->>'content_hash' IS DISTINCT FROM NEW.plan_hash
        OR NOT coalesce((NEW.content->>'rule_hash') ~ '^[0-9a-f]{64}$',false)
        OR jsonb_typeof(NEW.content->'windows') IS DISTINCT FROM 'array'
        OR jsonb_array_length(NEW.content->'windows') IS DISTINCT FROM 4
        OR jsonb_typeof(c->'securities') IS DISTINCT FROM 'array'
        OR NOT coalesce(c ?& ARRAY['core','state_hash'],false) THEN
        RAISE EXCEPTION 'invalid outcome plan shape' USING ERRCODE='23514';
    END IF;
    SELECT * INTO STRICT e FROM episode_run WHERE id=NEW.episode_run_id AND sealed;
    SELECT * INTO STRICT s FROM episode_snapshot WHERE run_id=e.id AND snapshot_id=NEW.snapshot_id;
    SELECT * INTO STRICT t FROM theme_evidence_run WHERE id=e.source_run_id AND sealed;
    SELECT * INTO STRICT r FROM candidate_report WHERE id=t.report_id AND sealed;
    IF NEW.episode_id IS DISTINCT FROM s.episode_id
        OR NEW.trigger_as_of IS DISTINCT FROM e.as_of
        OR (c->>'episode_run_id')::uuid IS DISTINCT FROM e.id
        OR c->>'episode_id' IS DISTINCT FROM NEW.episode_id
        OR c->>'snapshot_id' IS DISTINCT FROM NEW.snapshot_id
        OR c->>'snapshot_hash' IS DISTINCT FROM s.content_hash
        OR (c->>'trigger_at')::timestamptz IS DISTINCT FROM NEW.trigger_as_of
        OR (c->>'session_date')::date IS DISTINCT FROM e.session_date
        OR (c->>'report_id')::uuid IS DISTINCT FROM r.id
        OR c->>'report_hash' IS DISTINCT FROM r.content_hash
        OR (c->>'input_manifest_id')::uuid IS DISTINCT FROM r.input_manifest_id
        OR e.input_manifest_id IS DISTINCT FROM r.input_manifest_id
        OR t.as_of IS DISTINCT FROM e.as_of OR r.as_of IS DISTINCT FROM e.as_of
        OR c->>'mode' IS DISTINCT FROM 'exploratory' OR c->>'mode' IS DISTINCT FROM r.mode
        OR c->>'mode' IS DISTINCT FROM s.content#>>'{context,mode}'
        OR c->>'provenance' IS DISTINCT FROM s.content#>>'{observation,provenance}'
        OR c->>'policy_hash' IS DISTINCT FROM e.policy_hash
        OR NOT coalesce((c->>'analysis_policy_hash') ~ '^[0-9a-f]{64}$',false)
        OR c->'securities' IS DISTINCT FROM s.content#>'{observation,members}' THEN
        RAISE EXCEPTION 'outcome plan differs from complete sealed candidate' USING ERRCODE='23514';
    END IF;
    IF c->'core' IS DISTINCT FROM 'null'::jsonb AND NOT EXISTS(
        SELECT 1 FROM theme_member_run m WHERE m.id=(c#>>'{core,member_run_id}')::uuid
            AND m.sealed AND m.content_hash=c#>>'{core,source_hash}'
            AND m.as_of=(c#>>'{core,as_of}')::timestamptz AND m.as_of<=NEW.trigger_as_of
            AND m.mode=c->>'mode' AND m.frozen_context->'origin'=s.content#>'{observation,origin}'
    ) THEN
        RAISE EXCEPTION 'outcome core is not a visible sealed member source' USING ERRCODE='23514';
    END IF;
    IF c->'state_hash' IS DISTINCT FROM 'null'::jsonb AND NOT EXISTS(
        SELECT 1 FROM theme_state_snapshot x JOIN theme_state_run q ON q.id=x.run_id
        WHERE q.sealed AND x.content_hash=c->>'state_hash' AND x.episode_id=NEW.episode_id
            AND x.as_of<=NEW.trigger_as_of AND q.mode=c->>'mode' AND q.provenance=c->>'provenance'
            AND q.policy_hash=c->>'policy_hash'
            AND outcome_episode_contains(NEW.episode_run_id,x.source_episode_run_id)
    ) THEN
        RAISE EXCEPTION 'outcome state is not a visible snapshot on the selected branch' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_outcome_plan_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_outcome_plan
    FOR EACH ROW EXECUTE FUNCTION guard_theme_outcome_plan();

CREATE FUNCTION guard_theme_outcome_intent() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE p theme_outcome_plan; j m1_job; parent theme_outcome_run;
    f jsonb; v jsonb; c jsonb; cutoff timestamptz; evaluated timestamptz; frozen timestamptz;
    own_known timestamptz; kind text;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable outcome intent' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT p FROM theme_outcome_plan WHERE plan_hash=NEW.plan_hash;
    SELECT * INTO STRICT j FROM m1_job WHERE id=NEW.job_id;
    f := NEW.frozen_input; v := f->'version'; c := p.content->'candidate';
    cutoff := (f->>'source_as_of')::timestamptz;
    evaluated := (f#>>'{data,input,evaluation_as_of}')::timestamptz;
    frozen := (f->>'frozen_at')::timestamptz;
    own_known := (v->>'correction_known_at')::timestamptz;
    kind := v->>'kind';
    IF jsonb_typeof(f->'data') IS DISTINCT FROM 'object'
        OR jsonb_typeof(f#>'{data,input}') IS DISTINCT FROM 'object'
        OR jsonb_typeof(f#>'{data,input,days}') IS DISTINCT FROM 'array'
        OR jsonb_array_length(f#>'{data,input,days}')>12
        OR jsonb_typeof(f#>'{data,contexts}') IS DISTINCT FROM 'object'
        OR jsonb_typeof(f#>'{data,contexts,dynamic}') IS DISTINCT FROM 'array'
        OR jsonb_typeof(f#>'{data,contexts,states}') IS DISTINCT FROM 'array'
        OR jsonb_array_length(f#>'{data,contexts,dynamic}')>11
        OR jsonb_array_length(f#>'{data,contexts,states}')>11
        OR jsonb_typeof(v) IS DISTINCT FROM 'object'
        OR NOT coalesce(v ?& ARRAY['previous','correction_known_at'],false)
        OR jsonb_typeof(f->'sources') IS DISTINCT FROM 'array'
        OR jsonb_array_length(f->'sources') IS DISTINCT FROM NEW.expected_sources
        OR jsonb_typeof(NEW.payload->'sources') IS DISTINCT FROM 'array'
        OR jsonb_array_length(NEW.payload->'sources')>12
        OR jsonb_typeof(NEW.payload->'rules') IS DISTINCT FROM 'object'
        OR f#>'{data,input,plan}' IS DISTINCT FROM p.content
        OR NEW.payload->'calendar' IS DISTINCT FROM p.content->'calendar'
        OR j.kind IS DISTINCT FROM 'theme_outcomes' OR j.total_units IS DISTINCT FROM 1
        OR j.intent_key IS DISTINCT FROM NEW.payload->>'intent_key'
        OR j.manifest_id IS DISTINCT FROM (c->>'input_manifest_id')::uuid
        OR (f->>'input_manifest_id')::uuid IS DISTINCT FROM j.manifest_id
        OR f->>'build_fingerprint' IS DISTINCT FROM j.build_fingerprint
        OR NOT coalesce(j.build_fingerprint ~ '^[0-9a-f]{64}$',false)
        OR (NEW.payload->>'episode_run_id')::uuid IS DISTINCT FROM p.episode_run_id
        OR NEW.payload->>'episode_id' IS DISTINCT FROM p.episode_id
        OR (NEW.payload->>'trigger_as_of')::timestamptz IS DISTINCT FROM p.trigger_as_of
        OR (NEW.payload->>'core_member_run_id')::uuid IS DISTINCT FROM (c#>>'{core,member_run_id}')::uuid
        OR NEW.payload#>>'{rules,version}' IS DISTINCT FROM 'm3-outcome-v1'
        OR cutoff IS NULL OR evaluated IS NULL OR frozen IS NULL
        OR NOT isfinite(cutoff) OR NOT isfinite(evaluated) OR NOT isfinite(frozen)
        OR cutoff IS DISTINCT FROM (NEW.payload->>'evaluation_as_of')::timestamptz
        OR cutoff<p.trigger_as_of
        OR (v->>'visible_from')::timestamptz IS DISTINCT FROM evaluated
        OR NOT coalesce(kind IN ('initial','completion','correction'),false)
        OR NOT coalesce(length(btrim(v->>'reason'))>0 AND octet_length(v->>'reason')<=512,false)
        OR v->>'reason' IS DISTINCT FROM NEW.payload->>'revision_reason'
        OR (v#>>'{previous,run_id}')::uuid IS DISTINCT FROM NEW.previous_run_id
        OR (NEW.payload#>>'{previous,run_id}')::uuid IS DISTINCT FROM NEW.previous_run_id THEN
        RAISE EXCEPTION 'outcome intent differs from frozen request or job' USING ERRCODE='23514';
    END IF;
    IF NEW.previous_run_id IS NULL THEN
        IF EXISTS(SELECT 1 FROM theme_outcome_run
            WHERE plan_hash=NEW.plan_hash AND previous_run_id IS NULL AND sealed) THEN
            RAISE EXCEPTION 'outcome plan already has a published initial version' USING ERRCODE='23505';
        END IF;
        IF kind IS DISTINCT FROM 'initial' OR evaluated IS DISTINCT FROM cutoff
            OR v->'previous' IS DISTINCT FROM 'null'::jsonb
            OR NEW.payload->'previous' IS DISTINCT FROM 'null'::jsonb
            OR v->'correction_known_at' IS DISTINCT FROM 'null'::jsonb THEN
            RAISE EXCEPTION 'invalid initial outcome revision' USING ERRCODE='23514';
        END IF;
    ELSE
        SELECT * INTO STRICT parent FROM theme_outcome_run WHERE id=NEW.previous_run_id AND sealed;
        IF EXISTS(SELECT 1 FROM theme_outcome_run WHERE previous_run_id=parent.id AND sealed) THEN
            RAISE EXCEPTION 'outcome predecessor already has a published successor' USING ERRCODE='23505';
        END IF;
        IF parent.plan_hash IS DISTINCT FROM NEW.plan_hash
            OR kind IS DISTINCT FROM NEW.payload#>>'{previous,kind}'
            OR kind='initial' OR evaluated<=parent.evaluation_as_of
            OR evaluated<parent.visible_from
            OR v#>>'{previous,result_hash}' IS DISTINCT FROM parent.content_hash
            OR v#>>'{previous,plan_hash}' IS DISTINCT FROM parent.plan_hash
            OR (v#>>'{previous,evaluation_as_of}')::timestamptz IS DISTINCT FROM parent.evaluation_as_of
            OR (v#>>'{previous,visible_from}')::timestamptz IS DISTINCT FROM parent.visible_from
            OR NOT coalesce((v->'previous') ? 'correction_floor',false)
            OR (v#>>'{previous,correction_floor}')::timestamptz IS DISTINCT FROM parent.correction_floor
            OR parent.rule_hash IS DISTINCT FROM p.content->>'rule_hash'
            OR (SELECT payload->'rules' FROM theme_outcome_intent WHERE job_id=parent.id)
                IS DISTINCT FROM NEW.payload->'rules' THEN
            RAISE EXCEPTION 'outcome predecessor differs from actual sealed parent' USING ERRCODE='23514';
        END IF;
        IF kind='completion' AND (evaluated IS DISTINCT FROM cutoff
            OR v->'correction_known_at' IS DISTINCT FROM 'null'::jsonb) THEN
            RAISE EXCEPTION 'invalid outcome completion clock' USING ERRCODE='23514';
        END IF;
        IF kind='correction' AND (own_known IS NULL OR own_known IS DISTINCT FROM frozen
            OR own_known<=parent.visible_from OR evaluated IS DISTINCT FROM greatest(cutoff,frozen)) THEN
            RAISE EXCEPTION 'invalid outcome correction knowledge clock' USING ERRCODE='23514';
        END IF;
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_outcome_intent_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_outcome_intent
    FOR EACH ROW EXECUTE FUNCTION guard_theme_outcome_intent();

CREATE FUNCTION guard_theme_outcome_source() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i theme_outcome_intent; p theme_outcome_plan; r candidate_report; root episode_run;
    e episode_run; f jsonb; selected jsonb; requested jsonb; previous_episode uuid;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable outcome source' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT i FROM theme_outcome_intent WHERE job_id=NEW.job_id FOR UPDATE;
    SELECT * INTO STRICT p FROM theme_outcome_plan WHERE plan_hash=i.plan_hash;
    SELECT * INTO STRICT root FROM episode_run WHERE id=p.episode_run_id;
    f := i.frozen_input;
    selected := f->'sources'->NEW.ordinal;
    IF NEW.ordinal>=i.expected_sources OR jsonb_typeof(selected) IS DISTINCT FROM 'object'
        OR NOT coalesce(selected ?& ARRAY['episode_run_id','member_run_id','state_run_id'],false)
        OR (selected->>'report_id')::uuid IS DISTINCT FROM NEW.report_id
        OR selected->>'report_hash' IS DISTINCT FROM NEW.report_hash
        OR (selected->>'as_of')::timestamptz IS DISTINCT FROM NEW.as_of
        OR (selected->>'episode_run_id')::uuid IS DISTINCT FROM NEW.episode_run_id
        OR (selected->>'member_run_id')::uuid IS DISTINCT FROM NEW.member_run_id
        OR (selected->>'state_run_id')::uuid IS DISTINCT FROM NEW.state_run_id
        OR NEW.as_of<p.trigger_as_of OR NEW.as_of>(f->>'source_as_of')::timestamptz THEN
        RAISE EXCEPTION 'outcome source differs from frozen coordinates' USING ERRCODE='23514';
    END IF;
    SELECT * INTO STRICT r FROM candidate_report WHERE id=NEW.report_id AND sealed;
    IF r.content_hash IS DISTINCT FROM NEW.report_hash OR r.as_of IS DISTINCT FROM NEW.as_of
        OR r.mode IS DISTINCT FROM p.content#>>'{candidate,mode}' THEN
        RAISE EXCEPTION 'outcome source report is not the sealed selected report' USING ERRCODE='23514';
    END IF;
    SELECT value INTO requested FROM jsonb_array_elements(i.payload->'sources')
        WHERE (value->>'report_id')::uuid=NEW.report_id;
    IF requested IS NOT NULL THEN
        IF (requested->>'as_of')::timestamptz IS DISTINCT FROM NEW.as_of
            OR (requested->>'episode_run_id')::uuid IS DISTINCT FROM NEW.episode_run_id
            OR (requested->>'member_run_id')::uuid IS DISTINCT FROM NEW.member_run_id
            OR (requested->>'state_run_id')::uuid IS DISTINCT FROM NEW.state_run_id THEN
            RAISE EXCEPTION 'outcome source differs from requested selection' USING ERRCODE='23514';
        END IF;
    ELSIF NEW.report_id IS DISTINCT FROM (p.content#>>'{candidate,report_id}')::uuid
        OR NEW.episode_run_id IS DISTINCT FROM p.episode_run_id
        OR NEW.member_run_id IS NOT NULL OR NEW.state_run_id IS NOT NULL THEN
        RAISE EXCEPTION 'unrequested outcome source' USING ERRCODE='23514';
    END IF;
    IF NEW.episode_run_id IS NOT NULL THEN
        SELECT * INTO STRICT e FROM episode_run WHERE id=NEW.episode_run_id AND sealed;
        IF e.chain_id IS DISTINCT FROM root.chain_id OR e.policy_hash IS DISTINCT FROM root.policy_hash
            OR e.build_fingerprint IS DISTINCT FROM root.build_fingerprint
            OR e.as_of IS DISTINCT FROM NEW.as_of OR e.session_date IS DISTINCT FROM r.session_date
            OR e.input_manifest_id IS DISTINCT FROM r.input_manifest_id
            OR NOT EXISTS(SELECT 1 FROM theme_evidence_run t JOIN episode_intent x ON x.job_id=e.id
                WHERE t.id=e.source_run_id AND t.sealed AND t.report_id=NEW.report_id
                AND t.input_manifest_id=r.input_manifest_id AND t.as_of=NEW.as_of AND t.mode=r.mode
                AND x.frozen_input->>'provenance'=p.content#>>'{candidate,provenance}') THEN
            RAISE EXCEPTION 'outcome episode source differs from report or root context' USING ERRCODE='23514';
        END IF;
        -- Read the preceding explicit selection from the immutable wrapper, so
        -- source inserts need not occur in ordinal order within the transaction.
        SELECT (value->>'episode_run_id')::uuid INTO previous_episode
            FROM jsonb_array_elements(f->'sources') WITH ORDINALITY AS source(value,position)
            WHERE position<=NEW.ordinal AND value->>'episode_run_id' IS NOT NULL
            ORDER BY position DESC LIMIT 1;
        previous_episode := coalesce(previous_episode,p.episode_run_id);
        IF NOT outcome_episode_contains(e.id,previous_episode) THEN
            RAISE EXCEPTION 'outcome episode source crosses or exceeds the bounded branch' USING ERRCODE='23514';
        END IF;
    END IF;
    IF NEW.member_run_id IS NOT NULL AND NOT EXISTS(
        SELECT 1 FROM theme_member_run m
        WHERE m.id=NEW.member_run_id AND m.sealed AND m.as_of=NEW.as_of
            AND m.evaluation_report_id=r.id AND m.input_manifest_id=r.input_manifest_id
            AND m.mode=r.mode AND m.frozen_context->>'evaluation_report_hash'=r.content_hash
    ) THEN
        RAISE EXCEPTION 'outcome member source differs from selected report' USING ERRCODE='23514';
    END IF;
    IF NEW.state_run_id IS NOT NULL AND NOT EXISTS(
        SELECT 1 FROM theme_state_run q JOIN theme_state_snapshot s ON s.run_id=q.id
            JOIN theme_state_source t ON t.job_id=q.id AND t.as_of=s.as_of
        WHERE q.id=NEW.state_run_id AND q.sealed AND s.as_of=NEW.as_of
            AND s.source_episode_run_id=NEW.episode_run_id AND t.report_id=NEW.report_id
            AND s.episode_id=p.episode_id AND q.episode_id=p.episode_id
            AND q.mode=r.mode AND q.provenance=p.content#>>'{candidate,provenance}'
            AND q.policy_hash=root.policy_hash
    ) THEN
        RAISE EXCEPTION 'outcome state source differs from selected episode or report' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_outcome_source_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_outcome_source
    FOR EACH ROW EXECUTE FUNCTION guard_theme_outcome_source();

-- A single intent transaction stores every source. Reuse the complete-set check
-- at run insertion, rather than relying on the deferred trigger having fired.
CREATE FUNCTION check_theme_outcome_sources(selected_job uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE i theme_outcome_intent; p theme_outcome_plan; source_row theme_outcome_source;
    previous_as_of timestamptz; day jsonb; requested jsonb; context_row jsonb;
BEGIN
    SELECT * INTO STRICT i FROM theme_outcome_intent WHERE job_id=selected_job;
    SELECT * INTO STRICT p FROM theme_outcome_plan WHERE plan_hash=i.plan_hash;
    IF (SELECT count(*) FROM theme_outcome_source WHERE job_id=i.job_id)
            IS DISTINCT FROM i.expected_sources::bigint
        OR (SELECT min(ordinal) FROM theme_outcome_source WHERE job_id=i.job_id) IS DISTINCT FROM 0
        OR (SELECT max(ordinal) FROM theme_outcome_source WHERE job_id=i.job_id)
            IS DISTINCT FROM i.expected_sources-1 THEN
        RAISE EXCEPTION 'incomplete outcome sources' USING ERRCODE='23514';
    END IF;
    FOR source_row IN SELECT * FROM theme_outcome_source WHERE job_id=i.job_id ORDER BY ordinal LOOP
        IF (previous_as_of IS NOT NULL AND source_row.as_of<=previous_as_of)
            OR NOT EXISTS(SELECT 1 FROM jsonb_array_elements(i.frozen_input#>'{data,input,days}') d
                WHERE (d#>>'{report,report_id}')::uuid=source_row.report_id
                AND d#>>'{report,report_hash}'=source_row.report_hash
                AND (d#>>'{report,as_of}')::timestamptz=source_row.as_of) THEN
            RAISE EXCEPTION 'outcome source order or report coverage differs' USING ERRCODE='23514';
        END IF;
        previous_as_of := source_row.as_of;
    END LOOP;
    FOR day IN SELECT value FROM jsonb_array_elements(i.frozen_input#>'{data,input,days}') LOOP
        IF NOT coalesce(day ? 'report',false) THEN
            RAISE EXCEPTION 'missing outcome report availability marker' USING ERRCODE='23514';
        END IF;
        IF day->'report' IS DISTINCT FROM 'null'::jsonb AND NOT EXISTS(
            SELECT 1 FROM theme_outcome_source s JOIN candidate_report r ON r.id=s.report_id
            WHERE s.job_id=i.job_id AND s.report_id=(day#>>'{report,report_id}')::uuid
                AND s.report_hash=day#>>'{report,report_hash}'
                AND s.as_of=(day#>>'{report,as_of}')::timestamptz
                AND r.input_manifest_id=(day#>>'{report,input_manifest_id}')::uuid
                AND r.session_date=(day->>'session_date')::date
                AND day#>>'{report,analysis_policy_hash}'=p.content#>>'{candidate,analysis_policy_hash}'
        ) THEN
            RAISE EXCEPTION 'frozen outcome report lacks a matching source' USING ERRCODE='23514';
        END IF;
    END LOOP;
    IF NOT EXISTS(SELECT 1 FROM theme_outcome_source s WHERE s.job_id=i.job_id
        AND s.report_id=(p.content#>>'{candidate,report_id}')::uuid
        AND s.report_hash=p.content#>>'{candidate,report_hash}'
        AND s.as_of=p.trigger_as_of AND s.episode_run_id=p.episode_run_id) THEN
        RAISE EXCEPTION 'outcome trigger report source is missing' USING ERRCODE='23514';
    END IF;
    FOR requested IN SELECT value FROM jsonb_array_elements(i.payload->'sources') LOOP
        IF NOT EXISTS(SELECT 1 FROM theme_outcome_source s WHERE s.job_id=i.job_id
            AND s.report_id=(requested->>'report_id')::uuid
            AND s.as_of=(requested->>'as_of')::timestamptz
            AND s.episode_run_id IS NOT DISTINCT FROM (requested->>'episode_run_id')::uuid
            AND s.member_run_id IS NOT DISTINCT FROM (requested->>'member_run_id')::uuid
            AND s.state_run_id IS NOT DISTINCT FROM (requested->>'state_run_id')::uuid) THEN
            RAISE EXCEPTION 'requested outcome source is missing' USING ERRCODE='23514';
        END IF;
    END LOOP;
    FOR context_row IN SELECT value FROM jsonb_array_elements(i.frozen_input#>'{data,contexts,dynamic}') LOOP
        IF NOT EXISTS(SELECT 1 FROM theme_outcome_source s JOIN episode_run e ON e.id=s.episode_run_id
            LEFT JOIN theme_member_run m ON m.id=s.member_run_id
            WHERE s.job_id=i.job_id AND s.as_of=(context_row->>'as_of')::timestamptz
                AND s.episode_run_id=(context_row->>'episode_run_id')::uuid
                AND e.content_hash=context_row->>'episode_run_hash'
                AND context_row->>'episode_id'=p.episode_id
                AND s.member_run_id IS NOT DISTINCT FROM (context_row->>'member_run_id')::uuid
                AND m.content_hash IS NOT DISTINCT FROM context_row->>'member_source_hash'
                AND e.session_date=(context_row->>'session_date')::date) THEN
            RAISE EXCEPTION 'outcome dynamic context lacks a matching source' USING ERRCODE='23514';
        END IF;
    END LOOP;
    FOR context_row IN SELECT value FROM jsonb_array_elements(i.frozen_input#>'{data,contexts,states}') LOOP
        IF NOT EXISTS(SELECT 1 FROM theme_outcome_source s JOIN theme_state_snapshot x
            ON x.run_id=s.state_run_id AND x.as_of=s.as_of
            WHERE s.job_id=i.job_id AND s.state_run_id=(context_row->>'state_run_id')::uuid
                AND s.as_of=(context_row#>>'{snapshot,frame,as_of}')::timestamptz
                AND x.content=context_row->'snapshot') THEN
            RAISE EXCEPTION 'outcome future state lacks a matching source' USING ERRCODE='23514';
        END IF;
    END LOOP;
END; $$;
CREATE FUNCTION check_theme_outcome_intent() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM check_theme_outcome_sources(NEW.job_id);
    RETURN NEW;
END; $$;
CREATE CONSTRAINT TRIGGER theme_outcome_intent_complete AFTER INSERT ON theme_outcome_intent
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_theme_outcome_intent();

CREATE FUNCTION guard_theme_outcome_window() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE r theme_outcome_run; p theme_outcome_plan; w jsonb; c jsonb; horizon_at_ordinal integer;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable outcome window' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT r FROM theme_outcome_run WHERE id=NEW.run_id FOR UPDATE;
    IF r.sealed THEN RAISE EXCEPTION 'sealed outcome run' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT p FROM theme_outcome_plan WHERE plan_hash=r.plan_hash;
    w := p.content->'windows'->NEW.ordinal;
    c := NEW.content->'clock';
    horizon_at_ordinal := CASE NEW.ordinal WHEN 0 THEN 1 WHEN 1 THEN 3 WHEN 2 THEN 5 WHEN 3 THEN 10 END;
    IF NEW.horizon IS DISTINCT FROM horizon_at_ordinal
        OR (w->>'horizon')::integer IS DISTINCT FROM NEW.horizon
        OR jsonb_typeof(c) IS DISTINCT FROM 'object'
        OR NOT coalesce(c ?& ARRAY['planned_anchor_at','window_end'],false)
        OR (c->>'horizon')::integer IS DISTINCT FROM NEW.horizon
        OR (c->>'evaluation_as_of')::timestamptz IS DISTINCT FROM r.evaluation_as_of
        OR (c->>'planned_anchor_at')::timestamptz
            IS DISTINCT FROM (p.content#>>'{anchor,planned_close_at}')::timestamptz
        OR (c->>'window_end')::timestamptz IS DISTINCT FROM (w->>'window_end')::timestamptz
        OR jsonb_typeof(NEW.content->'total_return') IS DISTINCT FROM 'object'
        OR jsonb_typeof(NEW.content->'analysis_price') IS DISTINCT FROM 'object'
        OR jsonb_typeof(NEW.content->'benchmark_return') IS DISTINCT FROM 'object'
        OR jsonb_typeof(NEW.content->'excess_return') IS DISTINCT FROM 'object' THEN
        RAISE EXCEPTION 'outcome window differs from the registered clock' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_outcome_window_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_outcome_window
    FOR EACH ROW EXECUTE FUNCTION guard_theme_outcome_window();

CREATE FUNCTION guard_theme_outcome_run() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i theme_outcome_intent; p theme_outcome_plan; parent_floor timestamptz; expected_floor timestamptz;
    windows jsonb; expected_dates jsonb; frame_dates jsonb; observation_dates jsonb; context_dates jsonb;
    row_count bigint; first_ordinal integer; last_ordinal integer; stored_bytes bigint;
BEGIN
    IF TG_OP='DELETE' THEN RAISE EXCEPTION 'immutable outcome run' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT i FROM theme_outcome_intent WHERE job_id=NEW.id;
    SELECT * INTO STRICT p FROM theme_outcome_plan WHERE plan_hash=i.plan_hash;
    IF TG_OP='INSERT' THEN
        IF i.previous_run_id IS NOT NULL THEN
            SELECT correction_floor INTO STRICT parent_floor FROM theme_outcome_run
                WHERE id=i.previous_run_id AND sealed;
        END IF;
        expected_floor := greatest(parent_floor,(i.frozen_input#>>'{version,correction_known_at}')::timestamptz);
        IF NEW.sealed OR NEW.result IS NOT NULL OR NEW.content_hash IS NOT NULL
            OR NEW.plan_hash IS DISTINCT FROM i.plan_hash OR NEW.episode_id IS DISTINCT FROM p.episode_id
            OR NEW.mode IS DISTINCT FROM p.content#>>'{candidate,mode}'
            OR NEW.provenance IS DISTINCT FROM p.content#>>'{candidate,provenance}'
            OR NEW.source_as_of IS DISTINCT FROM (i.frozen_input->>'source_as_of')::timestamptz
            OR NEW.evaluation_as_of IS DISTINCT FROM (i.frozen_input#>>'{data,input,evaluation_as_of}')::timestamptz
            OR NEW.visible_from IS DISTINCT FROM (i.frozen_input#>>'{version,visible_from}')::timestamptz
            OR NEW.correction_floor IS DISTINCT FROM expected_floor
            OR NEW.previous_run_id IS DISTINCT FROM i.previous_run_id
            OR NEW.revision_kind IS DISTINCT FROM i.frozen_input#>>'{version,kind}'
            OR NEW.build_fingerprint IS DISTINCT FROM i.frozen_input->>'build_fingerprint'
            OR NEW.rule_version IS DISTINCT FROM i.payload#>>'{rules,version}'
            OR NEW.rule_hash IS DISTINCT FROM p.content->>'rule_hash'
            OR NEW.frozen_input_hash IS DISTINCT FROM i.input_hash
            OR NEW.expected_windows IS DISTINCT FROM 4 THEN
            RAISE EXCEPTION 'outcome run differs from immutable intent' USING ERRCODE='23514';
        END IF;
        -- A retry of this same run may already be sealed and is handled by
        -- INSERT ... ON CONFLICT(id) in the repository. Other attempts cannot
        -- stage behind a published winner; final sealing is also index-fenced.
        IF EXISTS(SELECT 1 FROM theme_outcome_run r WHERE r.sealed AND r.id<>NEW.id
            AND ((NEW.previous_run_id IS NULL AND r.previous_run_id IS NULL AND r.plan_hash=NEW.plan_hash)
                OR (NEW.previous_run_id IS NOT NULL AND r.previous_run_id=NEW.previous_run_id))) THEN
            RAISE EXCEPTION 'outcome chain slot is already published' USING ERRCODE='23505';
        END IF;
        PERFORM check_theme_outcome_sources(NEW.id);
        RETURN NEW;
    END IF;
    IF OLD.sealed OR NOT NEW.sealed
        OR (to_jsonb(NEW)-'sealed'-'result'-'content_hash') IS DISTINCT FROM
            (to_jsonb(OLD)-'sealed'-'result'-'content_hash') THEN
        RAISE EXCEPTION 'immutable outcome run' USING ERRCODE='55000';
    END IF;
    SELECT count(*),min(ordinal),max(ordinal),coalesce(sum(octet_length(content::text)),0)
        INTO row_count,first_ordinal,last_ordinal,stored_bytes FROM theme_outcome_window WHERE run_id=NEW.id;
    IF row_count IS DISTINCT FROM NEW.expected_windows::bigint
        OR first_ordinal IS DISTINCT FROM 0 OR last_ordinal IS DISTINCT FROM 3
        OR stored_bytes>134217728 THEN
        RAISE EXCEPTION 'incomplete or oversized outcome windows' USING ERRCODE='23514';
    END IF;
    SELECT jsonb_agg(content ORDER BY ordinal) INTO windows FROM theme_outcome_window WHERE run_id=NEW.id;
    IF NEW.content_hash IS DISTINCT FROM NEW.prepared_hash
        OR NEW.result->>'content_hash' IS DISTINCT FROM NEW.prepared_hash
        OR NEW.result->>'input_hash' IS DISTINCT FROM NEW.input_hash
        OR NEW.result->>'rule_hash' IS DISTINCT FROM NEW.rule_hash
        OR NEW.result->>'rule_version' IS DISTINCT FROM NEW.rule_version
        OR (NEW.result->>'evaluation_as_of')::timestamptz IS DISTINCT FROM NEW.evaluation_as_of
        OR NEW.result->'plan' IS DISTINCT FROM p.content
        OR NEW.result->'version' IS DISTINCT FROM i.frozen_input->'version'
        OR NEW.result#>'{returns,windows}' IS DISTINCT FROM windows
        OR jsonb_typeof(NEW.result#>'{returns,frames}') IS DISTINCT FROM 'array'
        OR jsonb_typeof(NEW.result->'observations') IS DISTINCT FROM 'array'
        OR jsonb_typeof(NEW.result->'contexts') IS DISTINCT FROM 'array'
        OR jsonb_typeof(NEW.result->'labels') IS DISTINCT FROM 'object'
        OR jsonb_typeof(NEW.result->'limitations') IS DISTINCT FROM 'array' THEN
        RAISE EXCEPTION 'outcome result differs from staged windows or frozen identity' USING ERRCODE='23514';
    END IF;
    -- Calculations emit every registered common session, including missing facts
    -- and future sessions. Sparse input days therefore cannot define row counts.
    SELECT coalesce(jsonb_agg(to_jsonb(day) ORDER BY day),'[]'::jsonb) INTO expected_dates FROM (
        SELECT key::date AS day FROM jsonb_each(p.content#>'{calendar,days}')
        WHERE value='true'::jsonb AND key::date>=(p.content#>>'{anchor,session_date}')::date
        ORDER BY key::date LIMIT 11
    ) path;
    SELECT coalesce(jsonb_agg(value->'session_date' ORDER BY position),'[]'::jsonb) INTO frame_dates
        FROM jsonb_array_elements(NEW.result#>'{returns,frames}') WITH ORDINALITY AS f(value,position);
    SELECT coalesce(jsonb_agg(value->'session_date' ORDER BY position),'[]'::jsonb) INTO observation_dates
        FROM jsonb_array_elements(NEW.result->'observations') WITH ORDINALITY AS o(value,position);
    SELECT coalesce(jsonb_agg(value->'session_date' ORDER BY position),'[]'::jsonb) INTO context_dates
        FROM jsonb_array_elements(NEW.result->'contexts') WITH ORDINALITY AS c(value,position);
    IF frame_dates IS DISTINCT FROM expected_dates OR observation_dates IS DISTINCT FROM expected_dates
        OR context_dates IS DISTINCT FROM expected_dates
        OR EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.result->'observations') o
            WHERE (o->>'fixed_denominator')::integer IS DISTINCT FROM (p.content->>'total_weight_units')::integer) THEN
        RAISE EXCEPTION 'outcome result common-session rows are incomplete or reordered' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_outcome_run_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_outcome_run
    FOR EACH ROW EXECUTE FUNCTION guard_theme_outcome_run();

ALTER TABLE m1_committed_unit ADD COLUMN outcome_run_id uuid REFERENCES theme_outcome_run(id);
ALTER TABLE m1_committed_unit DROP CONSTRAINT m1_result_kind;
ALTER TABLE m1_committed_unit ADD CONSTRAINT m1_result_kind
    CHECK(num_nonnulls(input_unit_id,news_run_id,market_run_id,report_id,theme_run_id,member_run_id,episode_run_id,state_run_id,outcome_run_id)<=1);
