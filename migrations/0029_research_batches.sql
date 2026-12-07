-- One immutable batch and its complete sample rows share the M1 receipt/checkpoint.
CREATE TABLE research_batch (
 job_id uuid NOT NULL REFERENCES research_intent(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 511),
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 first_sample integer NOT NULL CHECK(first_sample=ordinal*128),
 sample_count integer NOT NULL CHECK(sample_count BETWEEN 1 AND 128),
 preparation_hash text NOT NULL CHECK(preparation_hash ~ '^[0-9a-f]{64}$'),
 source_index_hash text NOT NULL CHECK(source_index_hash ~ '^[0-9a-f]{64}$'),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(job_id,ordinal),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation),
 FOREIGN KEY(job_id,ordinal) REFERENCES m1_committed_unit(job_id,ordinal) DEFERRABLE INITIALLY DEFERRED
);
CREATE TRIGGER research_batch_immutable BEFORE UPDATE OR DELETE ON research_batch
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE research_sample (
 job_id uuid NOT NULL,
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 65535),
 batch_ordinal integer GENERATED ALWAYS AS (ordinal/128) STORED,
 sample_id text NOT NULL CHECK(sample_id ~ '^[0-9a-f]{64}$'),
 source_day integer NOT NULL CHECK(source_day BETWEEN 0 AND 251),
 stage text CHECK(stage IN ('train','tune','calibration','test')),
 population_member boolean NOT NULL,
 partition_eligible boolean NOT NULL,
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=2097152),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(job_id,ordinal), UNIQUE(job_id,sample_id),
 FOREIGN KEY(job_id,batch_ordinal) REFERENCES research_batch(job_id,ordinal),
 FOREIGN KEY(job_id,source_day) REFERENCES research_source(job_id,ordinal),
 CHECK((content->>'ordinal')::int IS NOT DISTINCT FROM ordinal),
 CHECK((content->>'source_day_ordinal')::int IS NOT DISTINCT FROM source_day),
 CHECK(content#>>'{candidate,sample_id}' IS NOT DISTINCT FROM sample_id),
 CHECK(content#>>'{isolation,stage}' IS NOT DISTINCT FROM stage),
 CHECK((content#>>'{candidate,population_member}')::boolean IS NOT DISTINCT FROM population_member),
 CHECK((content#>>'{isolation,partition_eligible}')::boolean IS NOT DISTINCT FROM partition_eligible),
 CHECK(content->>'content_hash' IS NOT DISTINCT FROM content_hash)
);
CREATE TRIGGER research_sample_immutable BEFORE UPDATE OR DELETE ON research_sample
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE research_result (
 job_id uuid PRIMARY KEY REFERENCES research_intent(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 512),
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 sealed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation),
 FOREIGN KEY(job_id,ordinal) REFERENCES m1_committed_unit(job_id,ordinal) DEFERRABLE INITIALLY DEFERRED,
 CHECK(content->>'content_hash' IS NOT DISTINCT FROM content_hash)
);
CREATE TRIGGER research_result_immutable BEFORE UPDATE OR DELETE ON research_result
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE FUNCTION research_owner(selected_job uuid, selected_generation bigint, selected_owner uuid)
 RETURNS m1_job LANGUAGE plpgsql AS $$
DECLARE j m1_job;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job FOR UPDATE;
 IF j.kind<>'research_experiment' OR j.state<>'running' OR j.generation<>selected_generation
  OR j.owner_token IS DISTINCT FROM selected_owner OR j.lease_until<=clock_timestamp() OR j.deadline_at<=clock_timestamp()
  OR NOT EXISTS(SELECT 1 FROM m1_attempt WHERE job_id=j.id AND generation=j.generation
    AND owner_token=selected_owner AND ended_at IS NULL)
 THEN RAISE EXCEPTION 'research ownership lost' USING ERRCODE='23514'; END IF;
 RETURN j;
END; $$;

CREATE FUNCTION guard_research_batch() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE j m1_job; i research_intent; plan jsonb;
BEGIN
 j := research_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT i FROM research_intent WHERE job_id=j.id;
 plan := i.frozen_input#>'{preparation,batches}'->NEW.ordinal;
 IF NEW.ordinal<>j.checkpoint OR NEW.ordinal>=i.expected_batches OR plan IS NULL
  OR NEW.first_sample IS DISTINCT FROM (plan->>'first_sample')::int
  OR NEW.sample_count IS DISTINCT FROM (plan->>'samples')::int
  OR NEW.content_hash IS DISTINCT FROM plan->>'content_hash'
  OR NEW.preparation_hash<>i.input_hash
  OR NEW.source_index_hash IS DISTINCT FROM i.frozen_input#>>'{source,content_hash}'
 THEN RAISE EXCEPTION 'research batch differs from frozen plan' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER research_batch_guard BEFORE INSERT ON research_batch
 FOR EACH ROW EXECUTE FUNCTION guard_research_batch();

CREATE FUNCTION guard_research_sample() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE j m1_job; b research_batch;
BEGIN
 SELECT * INTO STRICT b FROM research_batch WHERE job_id=NEW.job_id AND ordinal=NEW.ordinal/128;
 j := research_owner(b.job_id,b.generation,b.owner_token);
 IF j.checkpoint<>b.ordinal OR NEW.ordinal<b.first_sample OR NEW.ordinal>=b.first_sample+b.sample_count
 THEN RAISE EXCEPTION 'research sample outside current batch' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER research_sample_guard BEFORE INSERT ON research_sample
 FOR EACH ROW EXECUTE FUNCTION guard_research_sample();

CREATE FUNCTION check_research_batch_complete() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE positions jsonb;
BEGIN
 SELECT jsonb_path_query_array(frozen_input,format('$.preparation.samples[%s to %s]',NEW.first_sample,NEW.first_sample+NEW.sample_count-1)::jsonpath)
 INTO STRICT positions FROM research_intent WHERE job_id=NEW.job_id;
 IF (SELECT count(*) FROM research_sample WHERE job_id=NEW.job_id AND batch_ordinal=NEW.ordinal)<>NEW.sample_count
  OR jsonb_array_length(positions) IS DISTINCT FROM NEW.sample_count
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(positions) WITH ORDINALITY p(v,n)
    LEFT JOIN research_sample s ON s.job_id=NEW.job_id AND s.ordinal=NEW.first_sample+p.n-1
    WHERE s.ordinal IS NULL OR s.sample_id IS DISTINCT FROM p.v->>'sample_id'
     OR s.content_hash IS DISTINCT FROM p.v->>'sample_hash' OR s.source_day IS DISTINCT FROM (p.v->>'day')::int)
  OR NOT EXISTS(SELECT 1 FROM m1_committed_unit u WHERE u.job_id=NEW.job_id AND u.ordinal=NEW.ordinal AND u.generation=NEW.generation)
 THEN RAISE EXCEPTION 'research batch incomplete or mixed' USING ERRCODE='23514'; END IF;
 RETURN NULL;
END; $$;
-- A constraint trigger runs once per batch, avoiding a full frozen JSON scan per sample.
CREATE CONSTRAINT TRIGGER research_batch_complete AFTER INSERT ON research_batch
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_research_batch_complete();

CREATE FUNCTION guard_research_result() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE j m1_job; i research_intent; empty_stages jsonb;
BEGIN
 j := research_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT i FROM research_intent WHERE job_id=j.id;
 SELECT coalesce(jsonb_agg(stage ORDER BY n),'[]'::jsonb) INTO empty_stages
 FROM unnest(ARRAY['train','tune','calibration','test']) WITH ORDINALITY s(stage,n)
 WHERE (i.frozen_input#>'{preparation,counts,stages}'->stage->>'partition_eligible')::int=0;
 IF j.checkpoint<>i.expected_batches OR NEW.ordinal<>i.expected_batches
  OR (NEW.content->>'job_id')::uuid IS DISTINCT FROM j.id
  OR (NEW.content->>'registered_at')::timestamptz IS DISTINCT FROM j.created_at
  OR NEW.content->>'registration_kind' IS DISTINCT FROM i.registration_kind
  OR NEW.content->>'business_hash' IS DISTINCT FROM i.business_hash
  OR NEW.content->>'preparation_hash' IS DISTINCT FROM i.input_hash
  OR NEW.content->>'source_index_hash' IS DISTINCT FROM i.frozen_input#>>'{source,content_hash}'
  OR NEW.content->>'build_fingerprint' IS DISTINCT FROM j.build_fingerprint
  OR NEW.content->>'rule_version' IS DISTINCT FROM i.payload#>>'{rules,version}'
  OR NEW.content->>'rule_hash' IS DISTINCT FROM i.frozen_input#>>'{source,capabilities,matrix,rule_hash}'
  OR NEW.content->'empty_eligible_stages' IS DISTINCT FROM empty_stages
  OR NEW.content->>'status' IS DISTINCT FROM (CASE WHEN jsonb_array_length(empty_stages)>0 THEN 'insufficient_data' ELSE 'prepared' END)
  OR NEW.content->'counts' IS DISTINCT FROM i.frozen_input#>'{preparation,counts}'
  OR NEW.content->'dependencies' IS DISTINCT FROM i.frozen_input#>'{preparation,dependencies,counts}'
  OR NEW.content->'capabilities' IS DISTINCT FROM i.frozen_input#>'{source,capabilities,matrix}'
  OR NEW.content->'target' IS DISTINCT FROM i.payload->'target'
  OR NEW.content->'track' IS DISTINCT FROM i.payload->'track'
  OR NEW.content->'population' IS DISTINCT FROM i.payload->'population'
  OR NEW.content->>'model_fitted' IS DISTINCT FROM 'false'
  OR NEW.content->>'research_eligible' IS DISTINCT FROM 'false'
  OR (NEW.content->>'batches')::int IS DISTINCT FROM i.expected_batches
 THEN RAISE EXCEPTION 'research result differs from registration' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER research_result_guard BEFORE INSERT ON research_result
 FOR EACH ROW EXECUTE FUNCTION guard_research_result();

CREATE FUNCTION check_research_progress(selected_job uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE j m1_job; i research_intent; batches integer;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job;
 SELECT * INTO STRICT i FROM research_intent WHERE job_id=selected_job;
 batches := least(j.checkpoint,i.expected_batches);
 IF (SELECT count(*) FROM research_batch WHERE job_id=j.id)<>batches
  OR (SELECT count(*) FROM research_sample WHERE job_id=j.id)<>least(batches*128,i.expected_samples)
  OR (SELECT count(*) FROM m1_committed_unit WHERE job_id=j.id)<>j.checkpoint
  OR EXISTS(SELECT 1 FROM m1_committed_unit u WHERE u.job_id=j.id AND (u.ordinal<0 OR u.ordinal>=j.checkpoint
    OR (u.ordinal<i.expected_batches AND NOT EXISTS(SELECT 1 FROM research_batch b WHERE b.job_id=j.id AND b.ordinal=u.ordinal AND b.generation=u.generation))))
  OR EXISTS(SELECT 1 FROM research_batch b WHERE b.job_id=j.id AND b.ordinal>=batches)
  OR (j.state='succeeded') IS DISTINCT FROM (j.checkpoint=i.expected_batches+1)
  OR (j.state='succeeded') IS DISTINCT FROM (EXISTS(SELECT 1 FROM research_result WHERE job_id=j.id))
  OR (j.state='succeeded' AND NOT EXISTS(SELECT 1 FROM research_result r JOIN m1_committed_unit u
    ON u.job_id=r.job_id AND u.ordinal=r.ordinal AND u.generation=r.generation WHERE r.job_id=j.id))
 THEN RAISE EXCEPTION 'research checkpoint lacks complete committed output' USING ERRCODE='23514'; END IF;
END; $$;
CREATE FUNCTION check_research_progress_row() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE selected_job uuid;
BEGIN
 IF TG_TABLE_NAME='m1_job' THEN selected_job:=NEW.id; ELSE selected_job:=NEW.job_id; END IF;
 IF EXISTS(SELECT 1 FROM m1_job WHERE id=selected_job AND kind='research_experiment')
 THEN PERFORM check_research_progress(selected_job); END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER research_progress_complete AFTER UPDATE ON m1_job
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN(NEW.kind='research_experiment' AND (NEW.checkpoint IS DISTINCT FROM OLD.checkpoint OR NEW.state='succeeded'))
 EXECUTE FUNCTION check_research_progress_row();
CREATE CONSTRAINT TRIGGER research_receipt_complete AFTER INSERT ON m1_committed_unit
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_research_progress_row();
CREATE CONSTRAINT TRIGGER research_result_complete AFTER INSERT ON research_result
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_research_progress_row();
