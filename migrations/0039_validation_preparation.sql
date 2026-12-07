-- Preserve schema38 declaration-only rows. Every newly inserted validation parent now needs
-- the complete physical preparation in the same transaction. No historical facts are invented.
CREATE TABLE validation_preparation (
 job_id uuid PRIMARY KEY REFERENCES validation_intent(job_id),
 storage_version text NOT NULL CHECK(storage_version='m4-validation-preparation-storage-v1'),
 source_mode text NOT NULL CHECK(source_mode IN ('registered_run','retrospective_review')),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object'),
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 CHECK(octet_length(content::text)<=268435456)
);
CREATE TRIGGER validation_preparation_immutable BEFORE UPDATE OR DELETE ON validation_preparation
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_preparation_source (
 job_id uuid NOT NULL REFERENCES validation_preparation(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 15),
 source_kind text NOT NULL DEFAULT 'source' CHECK(source_kind='source'),
 first_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
 source_index_hash text NOT NULL CHECK(source_index_hash ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(job_id,ordinal),
 FOREIGN KEY(job_id,ordinal,source_kind) REFERENCES validation_stage(job_id,ordinal,kind)
);
CREATE TRIGGER validation_preparation_source_immutable BEFORE UPDATE OR DELETE ON validation_preparation_source
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE FUNCTION guard_validation_preparation() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i validation_intent; j m1_job; expected_version text;
BEGIN
 SELECT * INTO STRICT i FROM validation_intent WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT j FROM m1_job WHERE id=NEW.job_id;
 expected_version:=CASE NEW.source_mode WHEN 'registered_run' THEN 'm4-validation-registered-sources-v1'
   ELSE 'm4-validation-retrospective-sources-v1' END;
 IF j.kind<>'research_validation' OR j.state<>'queued' OR j.checkpoint<>0 OR j.generation<>0 OR j.attempt_count<>0
  OR NEW.content->>'version' IS DISTINCT FROM expected_version
  OR NEW.content->>'content_hash' IS DISTINCT FROM NEW.content_hash
  OR NEW.content->'request' IS DISTINCT FROM i.payload
  OR NEW.content->'parent' IS DISTINCT FROM i.parent_plan
  OR jsonb_typeof(NEW.content->'sources') IS DISTINCT FROM 'array'
 THEN RAISE EXCEPTION 'validation preparation differs from complete original protocol' USING ERRCODE='23514'; END IF;
 IF jsonb_array_length(NEW.content->'sources')<>i.expected_sources
  OR EXISTS(SELECT 1 FROM validation_stage WHERE job_id=NEW.job_id AND kind='source' AND source_mode<>NEW.source_mode)
 THEN RAISE EXCEPTION 'validation preparation source inventory or mode differs' USING ERRCODE='23514'; END IF;
 IF NEW.source_mode='retrospective_review' THEN
  IF jsonb_typeof(NEW.content->'scenarios') IS DISTINCT FROM 'array'
   OR jsonb_typeof(NEW.content->'coverage') IS DISTINCT FROM 'object'
   OR NOT coalesce(NEW.content->>'planning_inventory_hash' ~ '^[0-9a-f]{64}$',false)
  THEN RAISE EXCEPTION 'retrospective preparation lacks its complete inventory' USING ERRCODE='23514'; END IF;
  IF jsonb_array_length(NEW.content->'scenarios')<>i.expected_scenarios
   THEN RAISE EXCEPTION 'retrospective preparation lacks scenarios' USING ERRCODE='23514'; END IF;
 ELSE
  IF jsonb_typeof(NEW.content->'observed_physical_candidates') IS DISTINCT FROM 'number'
   OR jsonb_typeof(NEW.content->'observed_scenario_candidates') IS DISTINCT FROM 'number'
   THEN RAISE EXCEPTION 'registered preparation lacks original counts' USING ERRCODE='23514'; END IF;
 END IF;
 -- The database supplies the actual storage clock; caller historical values are never accepted.
 NEW.recorded_at:=clock_timestamp();
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_preparation_guard BEFORE INSERT ON validation_preparation
 FOR EACH ROW EXECUTE FUNCTION guard_validation_preparation();

CREATE FUNCTION guard_validation_preparation_source() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE p validation_preparation; s validation_stage; original jsonb;
BEGIN
 SELECT * INTO STRICT p FROM validation_preparation WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT s FROM validation_stage WHERE job_id=NEW.job_id AND ordinal=NEW.ordinal;
 original:=p.content->'sources'->NEW.ordinal;
 IF s.kind<>'source' OR s.source_mode<>p.source_mode OR original IS NULL
  OR (original->>'source_index')::int IS DISTINCT FROM NEW.ordinal
  OR original->>'scenario_id' IS DISTINCT FROM s.scenario_id
  OR original->>'fold_id' IS DISTINCT FROM s.content#>>'{work,fold_id}'
  OR NOT coalesce(original->>'selection_hash' ~ '^[0-9a-f]{64}$',false)
  OR original->>'source_index_hash' IS DISTINCT FROM NEW.source_index_hash
  OR (original->>'first_manifest_id')::uuid IS DISTINCT FROM NEW.first_manifest_id
  OR jsonb_typeof(original->'capabilities') IS DISTINCT FROM 'object'
  OR jsonb_typeof(original#>'{capabilities,matrix}') IS DISTINCT FROM 'object'
  OR jsonb_typeof(original#>'{capabilities,days}') IS DISTINCT FROM 'array'
 THEN RAISE EXCEPTION 'validation preparation source differs from original stage or capability' USING ERRCODE='23514'; END IF;
 IF p.source_mode='registered_run' THEN
  IF jsonb_typeof(original->'candidates') IS DISTINCT FROM 'object'
   THEN RAISE EXCEPTION 'registered source lacks observed candidates' USING ERRCODE='23514'; END IF;
 ELSE
  -- The retrospective source carries the parent's namespaced selection hash.
  -- Registered-source v1 keeps its original raw declaration hash; the application
  -- verifies that namespace without changing any previously captured source body.
  IF original->>'selection_hash' IS DISTINCT FROM s.content#>>'{work,selection_hash}'
   OR jsonb_typeof(original->'parameters') IS DISTINCT FROM 'object'
   OR jsonb_typeof(original->'registered_rules') IS DISTINCT FROM 'object'
   OR jsonb_typeof(original->'planning') IS DISTINCT FROM 'object'
   OR original#>'{planning,comparison}' IS DISTINCT FROM s.content#>'{work,coordination,comparison}'
   OR NOT coalesce(original->>'research_preparation_hash' ~ '^[0-9a-f]{64}$',false)
  THEN RAISE EXCEPTION 'retrospective source lacks actual parameters or original publication' USING ERRCODE='23514'; END IF;
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_preparation_source_guard BEFORE INSERT ON validation_preparation_source
 FOR EACH ROW EXECUTE FUNCTION guard_validation_preparation_source();

CREATE FUNCTION check_validation_preparation(selected_job uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE i validation_intent; p validation_preparation; j m1_job; frozen_bytes bigint;
BEGIN
 PERFORM check_validation_registration(selected_job);
 SELECT * INTO STRICT i FROM validation_intent WHERE job_id=selected_job;
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job;
 SELECT * INTO p FROM validation_preparation WHERE job_id=selected_job;
 IF NOT FOUND THEN RAISE EXCEPTION 'complete validation preparation missing' USING ERRCODE='23514'; END IF;
 IF (SELECT count(*) FROM validation_preparation_source WHERE job_id=selected_job)<>i.expected_sources
  OR EXISTS(SELECT 1 FROM validation_stage s LEFT JOIN validation_preparation_source a
     ON a.job_id=s.job_id AND a.ordinal=s.ordinal WHERE s.job_id=selected_job AND s.kind='source'
     AND (a.ordinal IS NULL OR s.source_mode IS DISTINCT FROM p.source_mode))
  OR p.recorded_at<j.created_at
  OR j.manifest_id IS DISTINCT FROM (SELECT first_manifest_id FROM validation_preparation_source WHERE job_id=selected_job AND ordinal=0)
 THEN RAISE EXCEPTION 'incomplete validation preparation or original anchor mismatch' USING ERRCODE='23514'; END IF;
 SELECT octet_length(i.payload::text)::bigint+octet_length(i.parent_plan::text)+octet_length(p.content::text)
  +coalesce((SELECT sum(octet_length(declaration::text)) FROM validation_scenario WHERE job_id=selected_job),0)
  +coalesce((SELECT sum(octet_length(content::text)) FROM validation_stage WHERE job_id=selected_job),0)
  +coalesce((SELECT sum(octet_length(declaration::text)) FROM validation_child_reservation WHERE job_id=selected_job),0)
  +coalesce((SELECT sum(octet_length(to_jsonb(a)::text)) FROM validation_preparation_source a WHERE job_id=selected_job),0)
 INTO frozen_bytes;
 IF frozen_bytes>268435456 THEN RAISE EXCEPTION 'complete validation registration and preparation exceed shared budget' USING ERRCODE='23514'; END IF;
END; $$;
CREATE FUNCTION check_validation_preparation_row() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_TABLE_NAME='m1_job' THEN PERFORM check_validation_preparation(NEW.id);
 ELSE PERFORM check_validation_preparation(NEW.job_id); END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_new_job_preparation AFTER INSERT ON m1_job
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN(NEW.kind='research_validation')
 EXECUTE FUNCTION check_validation_preparation_row();
CREATE CONSTRAINT TRIGGER validation_preparation_complete AFTER INSERT ON validation_preparation
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_preparation_row();
CREATE CONSTRAINT TRIGGER validation_preparation_source_complete AFTER INSERT ON validation_preparation_source
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_preparation_row();
