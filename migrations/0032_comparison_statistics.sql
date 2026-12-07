-- Complete statistics, first Train context and M1 progress commit together.
-- Later model/prediction migrations extend the currently executable prefix.
CREATE TABLE comparison_training (
 job_id uuid PRIMARY KEY REFERENCES comparison_intent(job_id),
 ordinal integer NOT NULL DEFAULT 0 CHECK(ordinal=0),
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 header_hash text NOT NULL CHECK(header_hash ~ '^[0-9a-f]{64}$'),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 committed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 UNIQUE(job_id,content_hash),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation),
 FOREIGN KEY(job_id,ordinal) REFERENCES m1_committed_unit(job_id,ordinal) DEFERRABLE INITIALLY DEFERRED,
 CHECK(content->>'version' IS NOT DISTINCT FROM 'm4-comparison-training-context-v1'),
 CHECK((content->>'job_id')::uuid IS NOT DISTINCT FROM job_id),
 CHECK(content->>'header_hash' IS NOT DISTINCT FROM header_hash),
 CHECK(content->>'content_hash' IS NOT DISTINCT FROM content_hash)
);
CREATE TRIGGER comparison_training_immutable BEFORE UPDATE OR DELETE ON comparison_training
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE comparison_statistics_batch (
 job_id uuid NOT NULL REFERENCES comparison_intent(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 255),
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 first_sample integer GENERATED ALWAYS AS (ordinal*256) STORED,
 sample_count integer NOT NULL CHECK(sample_count BETWEEN 1 AND 256),
 first_input_page integer GENERATED ALWAYS AS (ordinal*2) STORED,
 second_input_page integer GENERATED ALWAYS AS (CASE WHEN sample_count>128 THEN ordinal*2+1 ELSE NULL END) STORED,
 header_hash text NOT NULL CHECK(header_hash ~ '^[0-9a-f]{64}$'),
 training_hash text NOT NULL CHECK(training_hash ~ '^[0-9a-f]{64}$'),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 committed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,ordinal),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation),
 FOREIGN KEY(job_id,ordinal) REFERENCES m1_committed_unit(job_id,ordinal) DEFERRABLE INITIALLY DEFERRED,
 FOREIGN KEY(job_id,training_hash) REFERENCES comparison_training(job_id,content_hash),
 FOREIGN KEY(job_id,first_input_page) REFERENCES comparison_input(job_id,ordinal),
 FOREIGN KEY(job_id,second_input_page) REFERENCES comparison_input(job_id,ordinal),
 CHECK(content->>'version' IS NOT DISTINCT FROM 'm4-comparison-statistics-preparation-v1'),
 CHECK((content->>'job_id')::uuid IS NOT DISTINCT FROM job_id),
 CHECK(content->>'header_hash' IS NOT DISTINCT FROM header_hash),
 CHECK(content->>'training_hash' IS NOT DISTINCT FROM training_hash),
 CHECK(content->>'content_hash' IS NOT DISTINCT FROM content_hash),
 CHECK((content#>>'{unit,ordinal}')::int IS NOT DISTINCT FROM ordinal),
 CHECK((content->>'first_sample')::int IS NOT DISTINCT FROM first_sample),
 CHECK((content->>'samples')::int IS NOT DISTINCT FROM sample_count)
);
CREATE TRIGGER comparison_statistics_immutable BEFORE UPDATE OR DELETE ON comparison_statistics_batch
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE FUNCTION comparison_owner(selected_job uuid, selected_generation bigint, selected_owner uuid)
 RETURNS m1_job LANGUAGE plpgsql AS $$
DECLARE j m1_job;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job FOR UPDATE;
 IF j.kind<>'research_comparison' OR j.state<>'running' OR j.generation<>selected_generation
  OR j.owner_token IS DISTINCT FROM selected_owner OR j.lease_until IS NULL
  OR j.lease_until<=clock_timestamp() OR j.deadline_at<=clock_timestamp()
  OR NOT EXISTS(SELECT 1 FROM m1_attempt WHERE job_id=j.id AND generation=j.generation
    AND owner_token=selected_owner AND ended_at IS NULL)
 THEN RAISE EXCEPTION 'comparison ownership lost' USING ERRCODE='23514'; END IF;
 RETURN j;
END; $$;

CREATE FUNCTION guard_comparison_training() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE j m1_job; i comparison_intent; hashes jsonb; model record; s jsonb;
BEGIN
 j := comparison_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT i FROM comparison_intent WHERE job_id=j.id;
 SELECT coalesce(jsonb_agg(content_hash ORDER BY ordinal),'[]'::jsonb) INTO hashes FROM comparison_input WHERE job_id=j.id;
 IF j.checkpoint<>0 OR NEW.header_hash<>i.header_hash
  OR j.build_fingerprint IS DISTINCT FROM i.header#>>'{plan,build_fingerprint}'
  OR NEW.content->>'schema_hash' IS DISTINCT FROM i.header#>>'{plan,model_schema_hash}'
  OR NEW.content->>'track' IS DISTINCT FROM i.header#>>'{original,configuration,track}'
  OR (NEW.content->>'registered_samples')::int IS DISTINCT FROM i.expected_samples
  OR NEW.content->'input_page_hashes' IS DISTINCT FROM hashes
  OR (SELECT array_agg(k ORDER BY k) FROM jsonb_object_keys(NEW.content->'scales') AS keys(k)) IS DISTINCT FROM ARRAY['B1','B2','B3','B4','B5','B6']
 THEN RAISE EXCEPTION 'comparison training differs from complete input' USING ERRCODE='23514'; END IF;
 FOR model IN SELECT * FROM jsonb_each(NEW.content->'scales') LOOP
  s := model.value->'scaler';
  IF model.value->>'status'='numerical_failure' THEN
   IF model.value#>>'{error,code}' IS DISTINCT FROM 'numerical_failure'
   THEN RAISE EXCEPTION 'invalid comparison scale failure' USING ERRCODE='23514'; END IF;
  ELSIF model.value->>'status'='calculated' THEN
   IF s->>'version' IS DISTINCT FROM 'm4-baseline-training-scale-v1'
    OR s->>'schema_hash' IS DISTINCT FROM NEW.content->>'schema_hash'
    OR s->>'baseline' IS DISTINCT FROM model.key OR s->>'track' IS DISTINCT FROM NEW.content->>'track'
    OR coalesce(s->>'status','') NOT IN ('ready','unsupported','no_training_data')
    OR (s->>'training_samples')::int IS NULL OR (s->>'training_samples')::int NOT BETWEEN 0 AND i.expected_samples
   THEN RAISE EXCEPTION 'invalid complete comparison scale' USING ERRCODE='23514'; END IF;
  ELSE RAISE EXCEPTION 'missing comparison scale state' USING ERRCODE='23514'; END IF;
 END LOOP;
 RETURN NEW;
END; $$;
CREATE TRIGGER comparison_training_guard BEFORE INSERT ON comparison_training
 FOR EACH ROW EXECUTE FUNCTION guard_comparison_training();

CREATE FUNCTION guard_comparison_statistics() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE j m1_job; i comparison_intent; t comparison_training; unit jsonb; hashes jsonb; ids jsonb;
 model record; scale jsonb; s jsonb; moments jsonb; eligible integer;
BEGIN
 j := comparison_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT i FROM comparison_intent WHERE job_id=j.id;
 SELECT * INTO STRICT t FROM comparison_training WHERE job_id=j.id;
 unit := i.header#>'{plan,units}'->NEW.ordinal;
 SELECT jsonb_agg(content_hash ORDER BY ordinal) INTO hashes FROM comparison_input
  WHERE job_id=j.id AND ordinal BETWEEN NEW.ordinal*2 AND NEW.ordinal*2+CASE WHEN NEW.sample_count>128 THEN 1 ELSE 0 END;
 SELECT jsonb_agg(sample_id ORDER BY ordinal) INTO ids FROM research_sample
  WHERE job_id=i.original_job_id AND ordinal>=NEW.ordinal*256 AND ordinal<NEW.ordinal*256+NEW.sample_count;
 IF NEW.ordinal<>j.checkpoint OR NEW.ordinal>=(i.expected_samples+255)/256
  OR j.build_fingerprint IS DISTINCT FROM i.header#>>'{plan,build_fingerprint}'
  OR NEW.header_hash<>i.header_hash OR NEW.training_hash<>t.content_hash
  OR NEW.sample_count<>least(256,i.expected_samples-NEW.ordinal*256)
  OR unit#>>'{work,kind}' IS DISTINCT FROM 'statistics' OR NEW.content->'unit' IS DISTINCT FROM unit
  OR NEW.content->'input_page_hashes' IS DISTINCT FROM hashes
  OR jsonb_array_length(ids) IS DISTINCT FROM NEW.sample_count
  OR (SELECT array_agg(k ORDER BY k) FROM jsonb_object_keys(NEW.content->'models') AS keys(k)) IS DISTINCT FROM ARRAY['B1','B2','B3','B4','B5','B6']
 THEN RAISE EXCEPTION 'comparison statistics differ from fixed unit' USING ERRCODE='23514'; END IF;
 FOR model IN SELECT * FROM jsonb_each(NEW.content->'models') LOOP
  scale := t.content->'scales'->model.key;
  IF scale->>'status'='numerical_failure' THEN
   IF model.value->>'status' IS DISTINCT FROM 'numerical_failure'
    OR model.value->>'stage' IS DISTINCT FROM 'scaling' OR model.value->'error' IS DISTINCT FROM scale->'error'
   THEN RAISE EXCEPTION 'comparison lost scale failure' USING ERRCODE='23514'; END IF;
  ELSIF model.value->>'status'='numerical_failure' THEN
   IF model.value->>'stage' IS DISTINCT FROM 'statistics'
    OR model.value#>>'{error,code}' IS DISTINCT FROM 'numerical_failure'
    OR scale#>>'{scaler,status}' IS DISTINCT FROM 'ready'
   THEN RAISE EXCEPTION 'invalid comparison statistics failure' USING ERRCODE='23514'; END IF;
  ELSIF model.value->>'status'='calculated' THEN
   s := model.value->'statistics';
   IF model.value->>'scale_status' IS DISTINCT FROM scale#>>'{scaler,status}'
    OR (s->>'batch')::int IS DISTINCT FROM NEW.ordinal OR s->'sample_ids' IS DISTINCT FROM ids
    OR coalesce(s->>'content_hash','') !~ '^[0-9a-f]{64}$'
    OR coalesce(s->>'input_hash','') !~ '^[0-9a-f]{64}$'
    OR coalesce(s->>'context_hash','') !~ '^[0-9a-f]{64}$'
   THEN RAISE EXCEPTION 'invalid complete comparison statistics' USING ERRCODE='23514'; END IF;
   eligible := 0;
   FOR moments IN SELECT value FROM jsonb_each(s) WHERE key IN ('training','tuning') LOOP
    IF (moments->>'eligible_samples')::int IS NULL
     OR (moments->>'eligible_samples')::int NOT BETWEEN 0 AND NEW.sample_count
     OR (moments->>'sample_count')::int IS DISTINCT FROM (CASE WHEN model.value->>'scale_status'='ready' THEN (moments->>'eligible_samples')::int ELSE 0 END)
    THEN RAISE EXCEPTION 'invalid statistics denominator' USING ERRCODE='23514'; END IF;
    eligible := eligible+(moments->>'eligible_samples')::int;
   END LOOP;
   IF NOT(s ? 'training' AND s ? 'tuning') OR eligible>NEW.sample_count
   THEN RAISE EXCEPTION 'incomplete statistics moments' USING ERRCODE='23514'; END IF;
  ELSE RAISE EXCEPTION 'missing comparison statistics state' USING ERRCODE='23514'; END IF;
 END LOOP;
 RETURN NEW;
END; $$;
CREATE TRIGGER comparison_statistics_guard BEFORE INSERT ON comparison_statistics_batch
 FOR EACH ROW EXECUTE FUNCTION guard_comparison_statistics();

CREATE FUNCTION check_comparison_progress(selected_job uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE j m1_job; i comparison_intent; statistics integer;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job;
 SELECT * INTO STRICT i FROM comparison_intent WHERE job_id=selected_job;
 statistics := (i.expected_samples+255)/256;
 -- No downstream output exists yet. Its additive migrations extend this gate.
 IF j.checkpoint>statistics OR j.state='succeeded'
  OR (SELECT count(*) FROM comparison_statistics_batch WHERE job_id=j.id)<>j.checkpoint
  OR (SELECT count(*) FROM comparison_training WHERE job_id=j.id)<>(CASE WHEN j.checkpoint>0 THEN 1 ELSE 0 END)
  OR (SELECT count(*) FROM m1_committed_unit WHERE job_id=j.id)<>j.checkpoint
  OR EXISTS(SELECT 1 FROM comparison_statistics_batch b WHERE b.job_id=j.id AND b.ordinal>=j.checkpoint)
  OR EXISTS(SELECT 1 FROM m1_committed_unit u WHERE u.job_id=j.id AND (u.ordinal<0 OR u.ordinal>=j.checkpoint
    OR num_nonnulls(u.input_unit_id,u.news_run_id,u.market_run_id,u.report_id,u.theme_run_id,u.member_run_id,u.episode_run_id,u.state_run_id,u.outcome_run_id)<>0
    OR NOT EXISTS(SELECT 1 FROM comparison_statistics_batch b WHERE b.job_id=j.id AND b.ordinal=u.ordinal AND b.generation=u.generation)))
  OR EXISTS(SELECT 1 FROM comparison_training t WHERE t.job_id=j.id AND NOT EXISTS(
    SELECT 1 FROM comparison_statistics_batch b WHERE b.job_id=t.job_id AND b.ordinal=0
      AND b.training_hash=t.content_hash AND b.generation=t.generation AND b.owner_token=t.owner_token))
 THEN RAISE EXCEPTION 'comparison progress lacks complete statistics' USING ERRCODE='23514'; END IF;
END; $$;
CREATE FUNCTION check_comparison_progress_row() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE selected_job uuid;
BEGIN
 IF TG_TABLE_NAME='m1_job' THEN selected_job:=NEW.id; ELSE selected_job:=NEW.job_id; END IF;
 IF EXISTS(SELECT 1 FROM m1_job WHERE id=selected_job AND kind='research_comparison')
 THEN PERFORM check_comparison_progress(selected_job); END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER comparison_progress_complete AFTER UPDATE ON m1_job
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN(NEW.kind='research_comparison' AND (NEW.checkpoint IS DISTINCT FROM OLD.checkpoint OR NEW.state='succeeded'))
 EXECUTE FUNCTION check_comparison_progress_row();
CREATE CONSTRAINT TRIGGER comparison_receipt_complete AFTER INSERT ON m1_committed_unit
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_comparison_progress_row();
CREATE CONSTRAINT TRIGGER comparison_training_complete AFTER INSERT ON comparison_training
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_comparison_progress_row();
CREATE CONSTRAINT TRIGGER comparison_statistics_complete AFTER INSERT ON comparison_statistics_batch
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_comparison_progress_row();

-- A pre-execution registration may be queued/cancelled/failed, never partially
-- executed by the older schema. Reject inconsistent legacy progress atomically.
DO $$ DECLARE selected_job uuid; BEGIN
 FOR selected_job IN SELECT id FROM m1_job WHERE kind='research_comparison' LOOP
  PERFORM check_comparison_progress(selected_job);
 END LOOP;
END; $$;
