-- Complete immutable scope preparation only. recorded_at is NOT an exposure reservation
-- or a first-evaluation clock. Legacy registrations are not backfilled or qualified.
CREATE TABLE validation_observation_inventory (
 job_id uuid PRIMARY KEY REFERENCES validation_preparation(job_id),
 storage_version text NOT NULL CHECK(storage_version='m4-validation-observation-storage-v1'),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object'),
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 CHECK(octet_length(content::text)<=268435456)
);
CREATE TRIGGER validation_observation_inventory_immutable BEFORE UPDATE OR DELETE ON validation_observation_inventory
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

-- Children are inserted first; the final inventory insert seals and checks them once.
-- The deferred FK prevents a partial set from committing without that complete seal.
CREATE TABLE validation_observation_source (
 job_id uuid NOT NULL REFERENCES validation_observation_inventory(job_id) DEFERRABLE INITIALLY DEFERRED,
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 15),
 source_index_hash text NOT NULL CHECK(source_index_hash ~ '^[0-9a-f]{64}$'),
 purpose_counts integer[] NOT NULL CHECK(array_ndims(purpose_counts)=1 AND array_lower(purpose_counts,1)=1
   AND cardinality(purpose_counts)=5 AND array_position(purpose_counts,NULL) IS NULL
   AND 0<=ALL(purpose_counts) AND 65536>=ALL(purpose_counts)),
 observations integer NOT NULL CHECK(observations BETWEEN 0 AND 65536),
 scope_hash text NOT NULL CHECK(scope_hash ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(job_id,ordinal),
 FOREIGN KEY(job_id,ordinal) REFERENCES validation_preparation_source(job_id,ordinal),
 CHECK(observations<=purpose_counts[4]),
 CHECK(purpose_counts[1]+purpose_counts[2]+purpose_counts[3]+purpose_counts[4]+purpose_counts[5]<=65536)
);
CREATE TRIGGER validation_observation_source_immutable BEFORE UPDATE OR DELETE ON validation_observation_source
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_observation (
 job_id uuid NOT NULL,
 source_ordinal integer NOT NULL,
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 65535),
 session_date date NOT NULL CHECK(isfinite(session_date)),
 observation_id text NOT NULL CHECK(observation_id ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(job_id,source_ordinal,ordinal),
 UNIQUE(job_id,source_ordinal,session_date,observation_id),
 FOREIGN KEY(job_id,source_ordinal) REFERENCES validation_observation_source(job_id,ordinal)
);
-- Exact partial-overlap lookup; the original target is then checked in the inventory.
-- Whole-scope hashes cannot replace this date/key intersection query.
CREATE INDEX validation_observation_overlap ON validation_observation(session_date,observation_id,job_id);
CREATE TRIGGER validation_observation_immutable BEFORE UPDATE OR DELETE ON validation_observation
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE FUNCTION guard_validation_observation_child() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE expected integer; original_hash text;
BEGIN
 IF EXISTS(SELECT 1 FROM validation_observation_inventory WHERE job_id=NEW.job_id)
 THEN RAISE EXCEPTION 'observation inventory already sealed' USING ERRCODE='23514'; END IF;
 IF TG_TABLE_NAME='validation_observation_source' THEN
  SELECT source_index_hash INTO original_hash FROM validation_preparation_source WHERE job_id=NEW.job_id AND ordinal=NEW.ordinal;
  IF original_hash IS NOT NULL AND NEW.source_index_hash IS DISTINCT FROM original_hash
  THEN RAISE EXCEPTION 'observation source differs from original preparation' USING ERRCODE='23514'; END IF;
 ELSE
  SELECT observations INTO expected FROM validation_observation_source WHERE job_id=NEW.job_id AND ordinal=NEW.source_ordinal;
  IF expected IS NOT NULL AND NEW.ordinal>=expected
  THEN RAISE EXCEPTION 'observation ordinal outside complete source' USING ERRCODE='23514'; END IF;
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_observation_source_guard BEFORE INSERT ON validation_observation_source
 FOR EACH ROW EXECUTE FUNCTION guard_validation_observation_child();
CREATE TRIGGER validation_observation_guard BEFORE INSERT ON validation_observation
 FOR EACH ROW EXECUTE FUNCTION guard_validation_observation_child();

CREATE FUNCTION guard_validation_observation_inventory() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i validation_intent; p validation_preparation; s validation_observation_source;
 original jsonb; expected_target jsonb; keys jsonb; main_keys jsonb;
 original_stage validation_stage; physical bigint; main_physical bigint; total_rows bigint; source_rows bigint; expected_rows bigint; frozen_bytes bigint;
BEGIN
 SELECT * INTO STRICT i FROM validation_intent WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT p FROM validation_preparation WHERE job_id=NEW.job_id;
 expected_target:=jsonb_build_object('horizon',i.payload#>'{manifest,target,horizon}','metric',i.payload#>'{manifest,target,metric}');
 IF NEW.content->>'version' IS DISTINCT FROM 'm4-validation-registration-scopes-v1'
  OR (NEW.content->>'protocol_id')::uuid IS DISTINCT FROM NEW.job_id
  OR NEW.content->>'protocol_hash' IS DISTINCT FROM i.protocol_hash
  OR NEW.content->>'preparation_hash' IS DISTINCT FROM p.content_hash
  OR NEW.content->>'content_hash' IS DISTINCT FROM NEW.content_hash
  OR NEW.content->'scenarios' IS DISTINCT FROM i.parent_plan->'scenarios'
  OR jsonb_typeof(NEW.content->'sources') IS DISTINCT FROM 'array'
  OR NEW.content#>'{all_test,target}' IS DISTINCT FROM expected_target
  OR NEW.content#>'{main_test,target}' IS DISTINCT FROM expected_target
  OR NOT coalesce(NEW.content#>>'{all_test,observation_scope_hash}' ~ '^[0-9a-f]{64}$',false)
  OR NOT coalesce(NEW.content#>>'{main_test,observation_scope_hash}' ~ '^[0-9a-f]{64}$',false)
 THEN RAISE EXCEPTION 'observation inventory differs from original registration' USING ERRCODE='23514'; END IF;
 IF jsonb_array_length(NEW.content->'sources')<>i.expected_sources
  OR (SELECT count(*) FROM validation_observation_source WHERE job_id=NEW.job_id)<>i.expected_sources
  OR NOT EXISTS(SELECT 1 FROM validation_scenario WHERE job_id=NEW.job_id AND kind='main'
    AND fold_id=i.payload#>>'{manifest,final_holdout_fold_id}'
    AND source_ordinal=(NEW.content->>'final_source')::int)
 THEN RAISE EXCEPTION 'observation inventory lacks complete source or final fold' USING ERRCODE='23514'; END IF;
 total_rows:=0;
 FOR s IN SELECT * FROM validation_observation_source WHERE job_id=NEW.job_id ORDER BY ordinal LOOP
  SELECT * INTO STRICT original_stage FROM validation_stage WHERE job_id=s.job_id AND ordinal=s.ordinal;
  original:=NEW.content->'sources'->s.ordinal;
  source_rows:=s.purpose_counts[1]+s.purpose_counts[2]+s.purpose_counts[3]+s.purpose_counts[4]+s.purpose_counts[5];
  expected_rows:=CASE p.source_mode WHEN 'registered_run'
    THEN (p.content->'sources'->s.ordinal#>>'{candidates,registered_samples}')::bigint
    ELSE (p.content->'sources'->s.ordinal#>>'{planning,original_counts,registered}')::bigint END;
  SELECT coalesce(jsonb_agg(jsonb_build_object('session_date',session_date,'observation_id',observation_id) ORDER BY ordinal),'[]'::jsonb)
    INTO keys FROM validation_observation WHERE job_id=s.job_id AND source_ordinal=s.ordinal;
  IF source_rows IS DISTINCT FROM expected_rows
   OR (original->>'source_index')::int IS DISTINCT FROM s.ordinal
   OR original->>'scenario_id' IS DISTINCT FROM original_stage.scenario_id
   OR original->>'fold_id' IS DISTINCT FROM original_stage.content#>>'{work,fold_id}'
   OR original->>'source_index_hash' IS DISTINCT FROM s.source_index_hash
   OR original->'purpose_counts' IS DISTINCT FROM to_jsonb(s.purpose_counts)
   OR original#>'{test,target}' IS DISTINCT FROM expected_target
   OR (original#>>'{test,physical_rows}')::int IS DISTINCT FROM s.purpose_counts[4]
   OR original#>>'{test,observation_scope_hash}' IS DISTINCT FROM s.scope_hash
   OR original#>'{test,observations}' IS DISTINCT FROM keys
   OR jsonb_array_length(keys)<>s.observations
   OR EXISTS(SELECT 1 FROM (
     SELECT session_date,observation_id,lag(session_date) OVER(ORDER BY ordinal) AS previous_date,
      lag(observation_id) OVER(ORDER BY ordinal) AS previous_key
     FROM validation_observation WHERE job_id=s.job_id AND source_ordinal=s.ordinal
    ) ordered WHERE (session_date,observation_id COLLATE "C")<=(previous_date,previous_key COLLATE "C"))
  THEN RAISE EXCEPTION 'observation source body or complete canonical keys differ' USING ERRCODE='23514'; END IF;
  total_rows:=total_rows+source_rows;
 END LOOP;
 IF total_rows>262144 THEN RAISE EXCEPTION 'complete observation sources exceed row budget' USING ERRCODE='23514'; END IF;
 SELECT coalesce(jsonb_agg(jsonb_build_object('session_date',session_date,'observation_id',observation_id)
    ORDER BY session_date,observation_id COLLATE "C"),'[]'::jsonb) INTO keys
 FROM (SELECT DISTINCT session_date,observation_id FROM validation_observation WHERE job_id=NEW.job_id) all_keys;
 SELECT coalesce(jsonb_agg(jsonb_build_object('session_date',session_date,'observation_id',observation_id)
    ORDER BY session_date,observation_id COLLATE "C"),'[]'::jsonb) INTO main_keys
 FROM (SELECT DISTINCT o.session_date,o.observation_id FROM validation_observation o
   JOIN validation_scenario c ON c.job_id=o.job_id AND c.source_ordinal=o.source_ordinal AND c.kind='main'
   WHERE o.job_id=NEW.job_id) selected_keys;
 SELECT coalesce(sum(purpose_counts[4]),0) INTO physical FROM validation_observation_source WHERE job_id=NEW.job_id;
 SELECT coalesce(sum(selected_source.purpose_counts[4]),0) INTO main_physical FROM validation_observation_source selected_source
   JOIN validation_scenario c ON c.job_id=selected_source.job_id AND c.source_ordinal=selected_source.ordinal AND c.kind='main'
   WHERE selected_source.job_id=NEW.job_id;
 IF NEW.content#>'{all_test,observations}' IS DISTINCT FROM keys
  OR NEW.content#>'{main_test,observations}' IS DISTINCT FROM main_keys
  OR (NEW.content#>>'{all_test,physical_rows}')::bigint IS DISTINCT FROM physical
  OR (NEW.content#>>'{main_test,physical_rows}')::bigint IS DISTINCT FROM main_physical
 THEN RAISE EXCEPTION 'complete observation unions differ' USING ERRCODE='23514'; END IF;
 -- Physical JSONB budget includes complete original registration, not just this new document.
 SELECT octet_length(NEW.content::text)::bigint+octet_length(i.payload::text)+octet_length(i.parent_plan::text)+octet_length(p.content::text)
  +coalesce((SELECT sum(octet_length(declaration::text)) FROM validation_scenario WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(content::text)) FROM validation_stage WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(declaration::text)) FROM validation_child_reservation WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(to_jsonb(a)::text)) FROM validation_preparation_source a WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(to_jsonb(a)::text)) FROM validation_observation_source a WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(to_jsonb(a)::text)) FROM validation_observation a WHERE job_id=NEW.job_id),0)
 INTO frozen_bytes;
 IF frozen_bytes>268435456 THEN RAISE EXCEPTION 'complete observation inventory exceeds shared storage budget' USING ERRCODE='23514'; END IF;
 NEW.recorded_at:=clock_timestamp();
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_observation_inventory_guard BEFORE INSERT ON validation_observation_inventory
 FOR EACH ROW EXECUTE FUNCTION guard_validation_observation_inventory();
