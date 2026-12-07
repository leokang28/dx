-- Register the explicit four-session inactive policy; all sealed v1 identities remain valid.
ALTER TABLE theme_state_run DROP CONSTRAINT theme_state_run_rule_version_check;
ALTER TABLE theme_state_run ADD CONSTRAINT theme_state_run_rule_version_check
    CHECK(rule_version IN ('m3-state-v1','m3-state-v2'));

-- Preserve the complete existing source/parent guard, expanding only the version registry.
CREATE OR REPLACE FUNCTION check_theme_state_intent() RETURNS trigger LANGUAGE plpgsql AS $$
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
        OR NOT coalesce(i.payload#>>'{rules,version}' IN ('m3-state-v1','m3-state-v2'),false)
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
