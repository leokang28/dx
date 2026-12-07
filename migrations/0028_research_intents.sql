-- Additive registration only. Existing M0-M3 rows and rules remain unchanged.
ALTER TABLE m1_job DROP CONSTRAINT m1_job_kind_check;
ALTER TABLE m1_job ADD CONSTRAINT m1_job_kind_check CHECK(kind IN
 ('capture_inputs','candidate_report','theme_evidence','theme_members','theme_episodes',
  'theme_states','theme_outcomes','theme_history','research_experiment'));

CREATE TABLE research_intent (
 job_id uuid PRIMARY KEY REFERENCES m1_job(id),
 business_hash text NOT NULL CHECK(business_hash ~ '^[0-9a-f]{64}$'),
 payload jsonb NOT NULL CHECK(jsonb_typeof(payload)='object'),
 frozen_input jsonb NOT NULL CHECK(jsonb_typeof(frozen_input)='object'),
 input_hash text NOT NULL CHECK(input_hash ~ '^[0-9a-f]{64}$'),
 expected_sources integer NOT NULL CHECK(expected_sources BETWEEN 1 AND 252),
 expected_samples integer NOT NULL CHECK(expected_samples BETWEEN 0 AND 65536),
 expected_batches integer NOT NULL CHECK(expected_batches BETWEEN 0 AND 512),
 registration_kind text NOT NULL DEFAULT 'historical_simulation' CHECK(registration_kind='historical_simulation'),
 CHECK(expected_batches=(expected_samples+127)/128),
 -- PostgreSQL's JSONB text expands spacing/escaping. Application also enforces
 -- canonical request 8 MiB and complete frozen preparation 128 MiB.
 CHECK(octet_length(payload::text)<=16777216),
 CHECK(octet_length(frozen_input::text)<=268435456)
);
CREATE TRIGGER research_intent_immutable BEFORE UPDATE OR DELETE ON research_intent
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE research_source (
 job_id uuid NOT NULL REFERENCES research_intent(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 251),
 history_parent_id uuid NOT NULL,
 history_day integer NOT NULL CHECK(history_day BETWEEN 0 AND 62),
 report_id uuid NOT NULL REFERENCES candidate_report(id),
 episode_run_id uuid NOT NULL REFERENCES episode_run(id),
 as_of timestamptz NOT NULL,
 source_hash text NOT NULL CHECK(source_hash ~ '^[0-9a-f]{64}$'),
 day_hash text NOT NULL CHECK(day_hash ~ '^[0-9a-f]{64}$'),
 candidate_hash text NOT NULL CHECK(candidate_hash ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(job_id,ordinal),
 UNIQUE(job_id,history_parent_id,history_day),
 UNIQUE(job_id,episode_run_id), UNIQUE(job_id,as_of),
 FOREIGN KEY(history_parent_id,history_day) REFERENCES theme_history_day(parent_id,day_index)
);
CREATE TRIGGER research_source_immutable BEFORE UPDATE OR DELETE ON research_source
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE FUNCTION guard_research_source() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i research_intent; selected jsonb; candidate jsonb; source jsonb;
BEGIN
 SELECT * INTO STRICT i FROM research_intent WHERE job_id=NEW.job_id;
 selected := i.frozen_input#>'{source,capabilities,history,days}'->NEW.ordinal;
 candidate := i.frozen_input#>'{source,candidates}'->NEW.ordinal;
 source := i.frozen_input#>'{source,day_sources}'->NEW.ordinal;
 IF NEW.ordinal>=i.expected_sources OR selected IS NULL OR candidate IS NULL OR source IS NULL
  OR NEW.ordinal IS DISTINCT FROM (selected->>'ordinal')::int
  OR NEW.history_parent_id IS DISTINCT FROM
   (i.frozen_input#>'{source,capabilities,history,sources}'->(selected->>'history_ordinal')::int#>>'{context,parent_id}')::uuid
  OR NEW.history_day IS DISTINCT FROM (selected#>>'{day,day_index}')::int
  OR NEW.day_hash IS DISTINCT FROM selected#>>'{day,content_hash}'
  OR NEW.source_hash IS DISTINCT FROM selected#>>'{day,source_hash}'
  OR NEW.report_id IS DISTINCT FROM (source->>'report_id')::uuid
  OR NEW.as_of IS DISTINCT FROM (source->>'as_of')::timestamptz
  OR NEW.episode_run_id IS DISTINCT FROM (candidate#>>'{source,episode_run_id}')::uuid
  OR NEW.candidate_hash IS DISTINCT FROM candidate->>'original_content_hash'
  OR NOT EXISTS(SELECT 1 FROM theme_history_day d
    JOIN theme_history_source s ON s.job_id=d.parent_id AND s.ordinal=d.day_index
    JOIN candidate_report r ON r.id=s.report_id
    JOIN episode_run e ON e.id=NEW.episode_run_id
    WHERE d.parent_id=NEW.history_parent_id AND d.day_index=NEW.history_day
     AND d.content_hash=NEW.day_hash AND d.content->>'source_hash'=NEW.source_hash
     AND s.content_hash=NEW.source_hash AND s.content=source
     AND r.id=NEW.report_id AND r.sealed AND r.content_hash=source->>'report_hash'
     AND e.sealed AND e.id=(d.content#>>'{episode,receipt,child_id}')::uuid
     AND e.content_hash=d.content#>>'{episode,receipt,result_hash}')
 THEN RAISE EXCEPTION 'research source differs from frozen history' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER research_source_guard BEFORE INSERT ON research_source
 FOR EACH ROW EXECUTE FUNCTION guard_research_source();

CREATE FUNCTION check_research_registration(selected_job uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE i research_intent; j m1_job;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job;
 SELECT * INTO i FROM research_intent WHERE job_id=selected_job;
 IF NOT FOUND THEN RAISE EXCEPTION 'research intent missing' USING ERRCODE='23514'; END IF;
 IF j.kind<>'research_experiment' OR j.total_units<>i.expected_batches+1
  OR i.payload->>'intent_key' IS DISTINCT FROM j.intent_key
  OR i.payload->'retry' IS DISTINCT FROM j.retry
  OR i.payload#>>'{rules,version}' IS DISTINCT FROM 'm4-experiment-v1'
  OR i.frozen_input->>'build_fingerprint' IS DISTINCT FROM j.build_fingerprint
  OR i.input_hash IS DISTINCT FROM i.frozen_input->>'content_hash'
  OR i.business_hash IS DISTINCT FROM i.frozen_input#>>'{source,capabilities,history,request_hash}'
  OR j.manifest_id IS DISTINCT FROM (i.frozen_input#>>'{source,day_sources,0,input_manifest_id}')::uuid
  OR jsonb_array_length(i.frozen_input#>'{source,day_sources}') IS DISTINCT FROM i.expected_sources
  OR jsonb_array_length(i.frozen_input#>'{source,candidates}') IS DISTINCT FROM i.expected_sources
  OR jsonb_array_length(i.frozen_input#>'{source,capabilities,history,days}') IS DISTINCT FROM i.expected_sources
  OR jsonb_array_length(i.frozen_input#>'{preparation,samples}') IS DISTINCT FROM i.expected_samples
  OR (i.frozen_input#>>'{preparation,counts,registered}')::int IS DISTINCT FROM i.expected_samples
  OR jsonb_array_length(i.frozen_input#>'{preparation,batches}') IS DISTINCT FROM i.expected_batches
  OR (SELECT count(*) FROM research_source WHERE job_id=selected_job)<>i.expected_sources
 THEN RAISE EXCEPTION 'incomplete research registration' USING ERRCODE='23514'; END IF;
END; $$;
CREATE FUNCTION check_research_registration_row() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_TABLE_NAME='m1_job' THEN PERFORM check_research_registration(NEW.id);
 ELSE PERFORM check_research_registration(NEW.job_id); END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER research_job_complete AFTER INSERT ON m1_job
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN(NEW.kind='research_experiment')
 EXECUTE FUNCTION check_research_registration_row();
CREATE CONSTRAINT TRIGGER research_intent_complete AFTER INSERT ON research_intent
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_research_registration_row();
