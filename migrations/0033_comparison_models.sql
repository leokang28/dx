-- Complete model facts extend the statistics prefix. Prediction/success remains closed.
CREATE TABLE comparison_model (
 job_id uuid NOT NULL REFERENCES comparison_intent(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 262),
 baseline text NOT NULL CHECK(baseline IN ('B0','B1','B2','B3','B4','B5','B6')),
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 registered_samples integer NOT NULL CHECK(registered_samples BETWEEN 0 AND 65536),
 header_hash text NOT NULL CHECK(header_hash ~ '^[0-9a-f]{64}$'),
 training_hash text NOT NULL CHECK(training_hash ~ '^[0-9a-f]{64}$'),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 committed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,ordinal),
 UNIQUE(job_id,baseline),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation),
 FOREIGN KEY(job_id,ordinal) REFERENCES m1_committed_unit(job_id,ordinal) DEFERRABLE INITIALLY DEFERRED,
 FOREIGN KEY(job_id,training_hash) REFERENCES comparison_training(job_id,content_hash),
 CHECK(content->>'version' IS NOT DISTINCT FROM 'm4-comparison-model-v1'),
 CHECK((content->>'job_id')::uuid IS NOT DISTINCT FROM job_id),
 CHECK(content->>'header_hash' IS NOT DISTINCT FROM header_hash),
 CHECK(content->>'training_hash' IS NOT DISTINCT FROM training_hash),
 CHECK(content->>'content_hash' IS NOT DISTINCT FROM content_hash),
 CHECK(content->>'baseline' IS NOT DISTINCT FROM baseline),
 CHECK((content->>'registered_samples')::int IS NOT DISTINCT FROM registered_samples),
 CHECK((content#>>'{unit,ordinal}')::int IS NOT DISTINCT FROM ordinal)
);
CREATE TRIGGER comparison_model_immutable BEFORE UPDATE OR DELETE ON comparison_model
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

-- Compare physical publication coordinates; JSON clocks are parsed as instants,
-- not compared to PostgreSQL's different timestamp text representation.
CREATE FUNCTION comparison_model_publication_matches(p jsonb, j m1_job, header text,
 unit integer, root text, gen bigint, owner uuid, at_time timestamptz)
 RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT p IS NOT NULL AND jsonb_typeof(p)='object'
  AND (p->>'job_id')::uuid IS NOT DISTINCT FROM j.id
  AND (p->>'ordinal')::int IS NOT DISTINCT FROM unit
  AND p->>'header_hash' IS NOT DISTINCT FROM header
  AND p->>'content_hash' IS NOT DISTINCT FROM root
  AND p->>'build_fingerprint' IS NOT DISTINCT FROM j.build_fingerprint
  AND (p->>'generation')::bigint IS NOT DISTINCT FROM gen
  AND (p->>'owner_token')::uuid IS NOT DISTINCT FROM owner
  AND (p->>'committed_at')::timestamptz IS NOT DISTINCT FROM at_time
  AND EXISTS(SELECT 1 FROM m1_committed_unit u JOIN m1_attempt a ON a.job_id=u.job_id AND a.generation=u.generation
    WHERE u.job_id=j.id AND u.ordinal=unit AND u.generation=gen AND a.owner_token=owner
      AND (p->>'receipt_committed_at')::timestamptz=u.committed_at
      AND a.started_at<=at_time AND at_time<=u.committed_at
      AND (a.ended_at IS NULL OR a.ended_at>=u.committed_at));
$$;

CREATE FUNCTION guard_comparison_model() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE j m1_job; i comparison_intent; t comparison_training; b comparison_statistics_batch;
 unit jsonb; hashes jsonb; prepared jsonb; c jsonb; tune jsonb; model jsonb; selection jsonb;
 aggregate jsonb; batch record; actual jsonb; expected jsonb; roots jsonb; grid jsonb;
 failure jsonb; failed_at integer; n integer; dimensions integer;
BEGIN
 j := comparison_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT i FROM comparison_intent WHERE job_id=j.id;
 SELECT * INTO STRICT t FROM comparison_training WHERE job_id=j.id;
 n := (i.expected_samples+255)/256;
 unit := i.header#>'{plan,units}'->NEW.ordinal;
 SELECT coalesce(jsonb_agg(content_hash ORDER BY ordinal),'[]'::jsonb) INTO hashes FROM comparison_input WHERE job_id=j.id;
 IF NEW.ordinal<>j.checkpoint OR NEW.ordinal<>n+substring(NEW.baseline FROM 2)::int
  OR NEW.registered_samples<>i.expected_samples OR NEW.header_hash<>i.header_hash OR NEW.training_hash<>t.content_hash
  OR j.build_fingerprint IS DISTINCT FROM i.header#>>'{plan,build_fingerprint}'
  OR unit#>>'{work,kind}' IS DISTINCT FROM 'model' OR unit#>>'{work,baseline}' IS DISTINCT FROM NEW.baseline
  OR NEW.content->'unit' IS DISTINCT FROM unit
  OR (SELECT count(*) FROM comparison_statistics_batch WHERE job_id=j.id)<>n
 THEN RAISE EXCEPTION 'comparison model differs from fixed complete unit' USING ERRCODE='23514'; END IF;
 IF NEW.baseline='B0' THEN
  prepared := NEW.content#>'{model,prepared}'; model := prepared->'model';
  IF NEW.content#>>'{model,kind}' IS DISTINCT FROM 'b0'
   OR prepared->>'version' IS DISTINCT FROM 'm4-comparison-b0-preparation-v1'
   OR (prepared->>'job_id')::uuid IS DISTINCT FROM j.id OR prepared->>'header_hash' IS DISTINCT FROM i.header_hash
   OR prepared->'unit' IS DISTINCT FROM unit OR prepared->'input_page_hashes' IS DISTINCT FROM hashes
   OR coalesce(prepared->>'content_hash','') !~ '^[0-9a-f]{64}$'
   OR model->>'version' IS DISTINCT FROM 'm4-baseline-b0-controls-v1'
   OR model->>'schema_hash' IS DISTINCT FROM i.header#>>'{plan,model_schema_hash}'
   OR model->'target' IS DISTINCT FROM i.header#>'{original,configuration,target}'
   OR model->'original_capability' IS DISTINCT FROM i.header#>'{original,capabilities,baselines,B0}'
   OR model->>'track' IS DISTINCT FROM i.header#>>'{original,configuration,track}'
   OR model->>'random_seed' IS DISTINCT FROM i.header#>>'{original,configuration,random_seed}'
   OR (model->>'registered_samples')::int IS DISTINCT FROM i.expected_samples
   OR jsonb_typeof(model->'training_pool') IS DISTINCT FROM 'array'
   OR jsonb_array_length(model->'training_pool')>i.expected_samples
   OR coalesce(model->>'training_state','') NOT IN ('available','single_class','no_training_data')
   OR coalesce(model#>>'{historical,status}','') NOT IN ('available','no_training_data','numerical_failure')
   OR coalesce(model->>'original_input_hash','') !~ '^[0-9a-f]{64}$'
   OR coalesce(model->>'parameter_hash','') !~ '^[0-9a-f]{64}$'
   OR coalesce(model->>'content_hash','') !~ '^[0-9a-f]{64}$'
  THEN RAISE EXCEPTION 'incomplete original B0 model' USING ERRCODE='23514'; END IF;
 ELSE
  c := NEW.content#>'{model,candidates}'; tune := NEW.content#>'{model,tuning}';
  IF NEW.content#>>'{model,kind}' IS DISTINCT FROM 'linear'
   OR c->>'version' IS DISTINCT FROM 'm4-comparison-linear-preparation-v1'
   OR tune->>'version' IS DISTINCT FROM 'm4-comparison-tuning-preparation-v1'
   OR (c->>'job_id')::uuid IS DISTINCT FROM j.id OR (tune->>'job_id')::uuid IS DISTINCT FROM j.id
   OR c->>'header_hash' IS DISTINCT FROM i.header_hash OR tune->>'header_hash' IS DISTINCT FROM i.header_hash
   OR c->>'training_hash' IS DISTINCT FROM t.content_hash OR tune->>'training_hash' IS DISTINCT FROM t.content_hash
   OR c->'unit' IS DISTINCT FROM unit OR tune->'unit' IS DISTINCT FROM unit
   OR (c->>'registered_samples')::int IS DISTINCT FROM i.expected_samples
   OR (tune->>'registered_samples')::int IS DISTINCT FROM i.expected_samples
   OR coalesce(c->>'content_hash','') !~ '^[0-9a-f]{64}$' OR coalesce(tune->>'content_hash','') !~ '^[0-9a-f]{64}$'
   OR tune->>'candidates_hash' IS DISTINCT FROM c->>'content_hash'
   OR tune->'input_page_hashes' IS DISTINCT FROM hashes
   OR jsonb_typeof(c->'batches') IS DISTINCT FROM 'array' OR jsonb_array_length(c->'batches') IS DISTINCT FROM n
  THEN RAISE EXCEPTION 'incomplete original linear model' USING ERRCODE='23514'; END IF;
  IF n=0 THEN
   IF c->'training_publication' IS DISTINCT FROM 'null'::jsonb
   THEN RAISE EXCEPTION 'empty model fabricated statistics publication' USING ERRCODE='23514'; END IF;
  ELSIF comparison_model_publication_matches(c->'training_publication',j,i.header_hash,0,t.content_hash,t.generation,t.owner_token,t.committed_at) IS DISTINCT FROM true
  THEN RAISE EXCEPTION 'model training publication changed' USING ERRCODE='23514'; END IF;
  FOR batch IN SELECT value,ordinality-1 AS ordinal FROM jsonb_array_elements(c->'batches') WITH ORDINALITY LOOP
   SELECT * INTO STRICT b FROM comparison_statistics_batch WHERE job_id=j.id AND ordinal=batch.ordinal;
   actual := b.content->'models'->NEW.baseline; expected := batch.value->'model';
   IF (batch.value->>'samples')::int IS DISTINCT FROM b.sample_count
    OR comparison_model_publication_matches(batch.value->'publication',j,i.header_hash,b.ordinal,b.content_hash,b.generation,b.owner_token,b.committed_at) IS DISTINCT FROM true
    OR expected->>'status' IS DISTINCT FROM actual->>'status'
    OR (actual->>'status'='calculated' AND (expected->>'scale_status' IS DISTINCT FROM actual->>'scale_status'
      OR expected->>'statistics_hash' IS DISTINCT FROM actual#>>'{statistics,content_hash}'))
    OR (actual->>'status'='numerical_failure' AND (expected->>'stage' IS DISTINCT FROM actual->>'stage' OR expected->'error' IS DISTINCT FROM actual->'error'))
   THEN RAISE EXCEPTION 'model statistics publication changed' USING ERRCODE='23514'; END IF;
  END LOOP;
  IF c#>>'{result,status}'='numerical_failure' THEN
   failure := c#>'{result,failure}'; failed_at := (failure->>'batch')::int;
   IF tune#>>'{result,status}' IS DISTINCT FROM 'candidate_numerical_failure'
    OR tune#>'{result,failure}' IS DISTINCT FROM failure OR failure#>>'{error,code}' IS DISTINCT FROM 'numerical_failure'
    OR coalesce(failure->>'stage','') NOT IN ('scaling','statistics','aggregation')
   THEN RAISE EXCEPTION 'model lost original numerical failure' USING ERRCODE='23514'; END IF;
   IF failure->>'stage'='scaling' THEN
    IF failed_at IS NOT NULL OR t.content#>>ARRAY['scales',NEW.baseline,'status'] IS DISTINCT FROM 'numerical_failure'
     OR failure->'error' IS DISTINCT FROM t.content#>ARRAY['scales',NEW.baseline,'error']
    THEN RAISE EXCEPTION 'model scale failure lacks original source' USING ERRCODE='23514'; END IF;
   ELSE
    IF failed_at IS NULL OR failed_at NOT BETWEEN 0 AND n-1
    THEN RAISE EXCEPTION 'model failure lacks original batch' USING ERRCODE='23514'; END IF;
    IF failure->>'stage'='statistics' AND NOT EXISTS(SELECT 1 FROM comparison_statistics_batch WHERE job_id=j.id AND ordinal=failed_at
     AND content#>>ARRAY['models',NEW.baseline,'status']='numerical_failure'
     AND content#>>ARRAY['models',NEW.baseline,'stage']='statistics'
     AND content#>ARRAY['models',NEW.baseline,'error']=failure->'error')
    THEN RAISE EXCEPTION 'model statistics failure differs from source' USING ERRCODE='23514'; END IF;
    IF failure->>'stage'='aggregation' AND (t.content#>>ARRAY['scales',NEW.baseline,'status'] IS DISTINCT FROM 'calculated'
      OR EXISTS(SELECT 1 FROM comparison_statistics_batch WHERE job_id=j.id AND ordinal<=failed_at
        AND content#>>ARRAY['models',NEW.baseline,'status'] IS DISTINCT FROM 'calculated'))
    THEN RAISE EXCEPTION 'model aggregation failure hides earlier failure' USING ERRCODE='23514'; END IF;
   END IF;
  ELSIF c#>>'{result,status}'='calculated' THEN
   aggregate := c#>'{result,statistics}'; model := c#>'{result,candidates}'; selection := tune#>'{result,selection}';
   SELECT coalesce(jsonb_agg(content#>ARRAY['models',NEW.baseline,'statistics','content_hash'] ORDER BY ordinal),'[]'::jsonb)
     INTO roots FROM comparison_statistics_batch WHERE job_id=j.id;
   IF tune#>>'{result,status}' IS DISTINCT FROM 'calculated'
    OR EXISTS(SELECT 1 FROM comparison_statistics_batch WHERE job_id=j.id AND content#>>ARRAY['models',NEW.baseline,'status'] IS DISTINCT FROM 'calculated')
    OR (aggregate->>'registered_samples')::int IS DISTINCT FROM i.expected_samples OR aggregate->'batch_hashes' IS DISTINCT FROM roots
    OR coalesce(aggregate->>'content_hash','') !~ '^[0-9a-f]{64}$'
    OR model->>'version' IS DISTINCT FROM 'm4-baseline-linear-candidates-v1'
    OR model->>'schema_hash' IS DISTINCT FROM i.header#>>'{plan,model_schema_hash}'
    OR model->'original_capability' IS DISTINCT FROM i.header#>ARRAY['original','capabilities','baselines',NEW.baseline]
    OR model->'scaler' IS DISTINCT FROM t.content#>ARRAY['scales',NEW.baseline,'scaler']
    OR model->'target' IS DISTINCT FROM i.header#>'{original,configuration,target}'
    OR (model->>'registered_samples')::int IS DISTINCT FROM i.expected_samples
    OR model->>'statistics_hash' IS DISTINCT FROM aggregate->>'content_hash'
    OR model->>'selection' IS DISTINCT FROM 'not_selected'
    OR coalesce(model->>'parameter_hash','') !~ '^[0-9a-f]{64}$' OR coalesce(model->>'content_hash','') !~ '^[0-9a-f]{64}$'
    OR jsonb_typeof(model->'candidates') IS DISTINCT FROM 'array' OR jsonb_array_length(model->'candidates') IS DISTINCT FROM 3
    OR selection->>'version' IS DISTINCT FROM 'm4-baseline-tune-selection-v1'
    OR selection->>'model_hash' IS DISTINCT FROM model->>'content_hash'
    OR selection->>'statistics_hash' IS DISTINCT FROM aggregate->>'content_hash'
    OR (selection->>'registered_samples')::int IS DISTINCT FROM i.expected_samples
    OR jsonb_typeof(selection->'losses') IS DISTINCT FROM 'array' OR jsonb_array_length(selection->'losses') IS DISTINCT FROM 3
    OR coalesce(selection->>'content_hash','') !~ '^[0-9a-f]{64}$' OR coalesce(selection->>'decision_hash','') !~ '^[0-9a-f]{64}$'
    OR coalesce(selection->>'status','') NOT IN ('selected','not_selected')
   THEN RAISE EXCEPTION 'model candidates or Tune lost complete binding' USING ERRCODE='23514'; END IF;
   SELECT jsonb_agg(value->'penalty' ORDER BY ordinality) INTO grid FROM jsonb_array_elements(model->'candidates') WITH ORDINALITY;
   IF grid IS DISTINCT FROM i.payload#>'{rules,penalties}'
    OR grid IS DISTINCT FROM (SELECT jsonb_agg(value->'penalty' ORDER BY ordinality) FROM jsonb_array_elements(selection->'losses') WITH ORDINALITY)
    OR EXISTS(SELECT 1 FROM jsonb_array_elements(model->'candidates') WHERE coalesce(value->>'status','') NOT IN ('fitted','training_unavailable','numerical_failure')
     OR (value->>'status'='fitted' AND jsonb_typeof(value->'solution') IS DISTINCT FROM 'object')
     OR (value->>'status'='numerical_failure' AND value#>>'{error,code}' IS DISTINCT FROM 'numerical_failure'))
    OR EXISTS(SELECT 1 FROM jsonb_array_elements(selection->'losses') WHERE coalesce(value->>'status','') NOT IN ('scored','no_tuning_data','training_unavailable','fit_numerical_failure','numerical_failure'))
    OR (selection->>'status'='not_selected' AND selection->'selected_penalty' IS DISTINCT FROM 'null'::jsonb)
    OR (selection->>'status'='selected' AND (selection->'exclusions' IS DISTINCT FROM '[]'::jsonb OR NOT EXISTS(
      SELECT 1 FROM jsonb_array_elements(model->'candidates') f JOIN jsonb_array_elements(selection->'losses') l ON f->'penalty'=l->'penalty'
      WHERE f->>'status'='fitted' AND l->>'status'='scored' AND f->'penalty'=selection->'selected_penalty')))
   THEN RAISE EXCEPTION 'model fixed candidate grid or choice changed' USING ERRCODE='23514'; END IF;
   dimensions := jsonb_array_length(model#>'{scaler,columns}');
   FOREACH prepared IN ARRAY ARRAY[aggregate->'training',aggregate->'tuning'] LOOP
    IF jsonb_typeof(prepared) IS DISTINCT FROM 'object'
      OR NOT(prepared ?& ARRAY['eligible_samples','sample_count','positive_samples','combined_groups','sum_x','sum_y','sum_xx','sum_xy','sum_yy'])
      OR jsonb_typeof(prepared->'combined_groups') IS DISTINCT FROM 'array'
      OR jsonb_typeof(prepared->'sum_y') IS DISTINCT FROM 'string' OR jsonb_typeof(prepared->'sum_yy') IS DISTINCT FROM 'string'
      OR jsonb_typeof(prepared->'sum_x') IS DISTINCT FROM 'array' OR jsonb_array_length(prepared->'sum_x') IS DISTINCT FROM dimensions
      OR jsonb_typeof(prepared->'sum_xy') IS DISTINCT FROM 'array' OR jsonb_array_length(prepared->'sum_xy') IS DISTINCT FROM dimensions
      OR jsonb_typeof(prepared->'sum_xx') IS DISTINCT FROM 'array' OR jsonb_array_length(prepared->'sum_xx') IS DISTINCT FROM dimensions
      OR EXISTS(SELECT 1 FROM jsonb_array_elements(prepared->'sum_xx') WHERE jsonb_typeof(value) IS DISTINCT FROM 'array' OR jsonb_array_length(value) IS DISTINCT FROM dimensions)
      OR (prepared->>'eligible_samples')::int IS NULL OR (prepared->>'sample_count')::int IS NULL
      OR (prepared->>'sample_count')::int NOT BETWEEN 0 AND (prepared->>'eligible_samples')::int
      OR (prepared->>'eligible_samples')::int NOT BETWEEN 0 AND i.expected_samples
    THEN RAISE EXCEPTION 'model lost complete statistics denominator' USING ERRCODE='23514'; END IF;
   END LOOP;
   IF (selection->>'eligible_samples')::int IS DISTINCT FROM (aggregate#>>'{tuning,eligible_samples}')::int
    OR (selection->>'used_samples')::int IS DISTINCT FROM (aggregate#>>'{tuning,sample_count}')::int
    OR (selection->>'combined_groups')::int IS DISTINCT FROM jsonb_array_length(aggregate#>'{tuning,combined_groups}')
    OR (model#>>'{training,eligible_samples}')::int IS DISTINCT FROM (aggregate#>>'{training,eligible_samples}')::int
    OR (model#>>'{training,used_samples}')::int IS DISTINCT FROM (aggregate#>>'{training,sample_count}')::int
    OR (model#>>'{training,combined_groups}')::int IS DISTINCT FROM jsonb_array_length(aggregate#>'{training,combined_groups}')
   THEN RAISE EXCEPTION 'model Tune or training denominator changed' USING ERRCODE='23514'; END IF;
  ELSE RAISE EXCEPTION 'missing model outcome' USING ERRCODE='23514'; END IF;
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER comparison_model_guard BEFORE INSERT ON comparison_model
 FOR EACH ROW EXECUTE FUNCTION guard_comparison_model();

CREATE OR REPLACE FUNCTION check_comparison_progress(selected_job uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE j m1_job; i comparison_intent; statistics integer; models integer;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job;
 SELECT * INTO STRICT i FROM comparison_intent WHERE job_id=selected_job;
 statistics := (i.expected_samples+255)/256; models := greatest(0,j.checkpoint-statistics);
 IF j.checkpoint>statistics+7 OR j.state='succeeded'
  OR (SELECT count(*) FROM comparison_statistics_batch WHERE job_id=j.id)<>least(statistics,j.checkpoint)
  OR (SELECT count(*) FROM comparison_model WHERE job_id=j.id)<>models
  OR (SELECT count(*) FROM comparison_training WHERE job_id=j.id)<>(CASE WHEN j.checkpoint>0 THEN 1 ELSE 0 END)
  OR (SELECT count(*) FROM m1_committed_unit WHERE job_id=j.id)<>j.checkpoint
  OR EXISTS(SELECT 1 FROM comparison_statistics_batch b WHERE b.job_id=j.id AND b.ordinal>=least(statistics,j.checkpoint))
  OR EXISTS(SELECT 1 FROM comparison_model m WHERE m.job_id=j.id AND (m.ordinal<statistics OR m.ordinal>=j.checkpoint
    OR m.ordinal<>statistics+substring(m.baseline FROM 2)::int))
  OR EXISTS(SELECT 1 FROM m1_committed_unit u WHERE u.job_id=j.id AND (u.ordinal<0 OR u.ordinal>=j.checkpoint
    OR num_nonnulls(u.input_unit_id,u.news_run_id,u.market_run_id,u.report_id,u.theme_run_id,u.member_run_id,u.episode_run_id,u.state_run_id,u.outcome_run_id)<>0
    OR (u.ordinal<statistics AND NOT EXISTS(SELECT 1 FROM comparison_statistics_batch b WHERE b.job_id=j.id AND b.ordinal=u.ordinal AND b.generation=u.generation))
    OR (u.ordinal>=statistics AND NOT EXISTS(SELECT 1 FROM comparison_model m WHERE m.job_id=j.id AND m.ordinal=u.ordinal AND m.generation=u.generation))))
  OR EXISTS(SELECT 1 FROM comparison_training t WHERE t.job_id=j.id AND (
    (statistics>0 AND NOT EXISTS(SELECT 1 FROM comparison_statistics_batch b WHERE b.job_id=t.job_id AND b.ordinal=0 AND b.training_hash=t.content_hash AND b.generation=t.generation AND b.owner_token=t.owner_token))
    OR (statistics=0 AND NOT EXISTS(SELECT 1 FROM comparison_model m WHERE m.job_id=t.job_id AND m.ordinal=0 AND m.baseline='B0' AND m.training_hash=t.content_hash AND m.generation=t.generation AND m.owner_token=t.owner_token))))
 THEN RAISE EXCEPTION 'comparison progress lacks complete statistics or models' USING ERRCODE='23514'; END IF;
END; $$;
CREATE CONSTRAINT TRIGGER comparison_model_complete AFTER INSERT ON comparison_model
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_comparison_progress_row();

-- Existing complete statistics prefixes remain valid without a rewrite.
DO $$ DECLARE selected_job uuid; BEGIN
 FOR selected_job IN SELECT id FROM m1_job WHERE kind='research_comparison' LOOP
  PERFORM check_comparison_progress(selected_job);
 END LOOP;
END; $$;
