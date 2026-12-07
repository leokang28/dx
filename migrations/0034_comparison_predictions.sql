-- Additive immutable prediction units. Rollback retains all facts; summary is still unavailable.
CREATE TABLE comparison_prediction_batch (
 job_id uuid NOT NULL REFERENCES comparison_intent(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 7 AND 774),
 input_page integer NOT NULL CHECK(input_page BETWEEN 0 AND 511),
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 first_sample integer NOT NULL CHECK(first_sample=input_page*128),
 sample_count integer NOT NULL CHECK(sample_count BETWEEN 1 AND 128),
 registered_samples integer NOT NULL CHECK(registered_samples BETWEEN 1 AND 65536),
 header_hash text NOT NULL CHECK(header_hash ~ '^[0-9a-f]{64}$'),
 input_page_hash text NOT NULL CHECK(input_page_hash ~ '^[0-9a-f]{64}$'),
 model_set_hash text NOT NULL CHECK(model_set_hash ~ '^[0-9a-f]{64}$'),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 committed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,ordinal),
 UNIQUE(job_id,input_page),
 FOREIGN KEY(job_id,input_page) REFERENCES comparison_input(job_id,ordinal),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation),
 FOREIGN KEY(job_id,ordinal) REFERENCES m1_committed_unit(job_id,ordinal) DEFERRABLE INITIALLY DEFERRED,
 CHECK(content->>'version' IS NOT DISTINCT FROM 'm4-comparison-prediction-preparation-v1'),
 CHECK((content->>'job_id')::uuid IS NOT DISTINCT FROM job_id),
 CHECK((content#>>'{unit,ordinal}')::int IS NOT DISTINCT FROM ordinal),
 CHECK((content#>>'{unit,work,input_page}')::int IS NOT DISTINCT FROM input_page),
 CHECK((content->>'first_sample')::int IS NOT DISTINCT FROM first_sample),
 CHECK((content->>'registered_samples')::int IS NOT DISTINCT FROM registered_samples),
 CHECK(content->>'header_hash' IS NOT DISTINCT FROM header_hash),
 CHECK(content->>'input_page_hash' IS NOT DISTINCT FROM input_page_hash),
 CHECK(content->>'model_set_hash' IS NOT DISTINCT FROM model_set_hash),
 CHECK(content->>'content_hash' IS NOT DISTINCT FROM content_hash),
 CHECK(jsonb_typeof(content->'samples') IS NOT DISTINCT FROM 'array'),
 CHECK(jsonb_array_length(content->'samples') IS NOT DISTINCT FROM sample_count)
);
CREATE TABLE comparison_prediction_model (
 job_id uuid NOT NULL,
 prediction_ordinal integer NOT NULL,
 baseline text NOT NULL CHECK(baseline IN ('B0','B1','B2','B3','B4','B5','B6')),
 model_ordinal integer NOT NULL,
 model_hash text NOT NULL CHECK(model_hash ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(job_id,prediction_ordinal,baseline),
 FOREIGN KEY(job_id,prediction_ordinal) REFERENCES comparison_prediction_batch(job_id,ordinal),
 FOREIGN KEY(job_id,model_ordinal) REFERENCES comparison_model(job_id,ordinal)
);
CREATE TRIGGER comparison_prediction_immutable BEFORE UPDATE OR DELETE ON comparison_prediction_batch
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER comparison_prediction_model_immutable BEFORE UPDATE OR DELETE ON comparison_prediction_model
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

-- Validate one stored component against its actual raw prediction. No fitting occurs in SQL.
CREATE FUNCTION comparison_prediction_component_valid(c jsonb, kind jsonb, score jsonb,
 reason text, error_value jsonb, threshold jsonb) RETURNS boolean LANGUAGE plpgsql IMMUTABLE AS $$
DECLARE hit boolean;
BEGIN
 IF jsonb_typeof(c) IS DISTINCT FROM 'object' OR c->'kind' IS DISTINCT FROM kind
  OR c->'score' IS DISTINCT FROM score OR c->'error' IS DISTINCT FROM error_value
  OR c->'unknown_reason' IS DISTINCT FROM to_jsonb(reason)::jsonb AND reason IS NOT NULL
 THEN RETURN false; END IF;
 IF reason IS NOT NULL THEN
  RETURN score='null'::jsonb AND c->>'state'='unknown';
 END IF;
 IF c->'unknown_reason' IS DISTINCT FROM 'null'::jsonb OR error_value IS DISTINCT FROM 'null'::jsonb
  OR jsonb_typeof(score) IS DISTINCT FROM 'string' OR (score#>>'{}') !~ '^-?[0-9]+(\.[0-9]+)?$'
 THEN RETURN false; END IF;
 hit := CASE threshold->>'comparison'
  WHEN 'gt' THEN (score#>>'{}')::numeric > (threshold->>'threshold')::numeric
  WHEN 'ge' THEN (score#>>'{}')::numeric >= (threshold->>'threshold')::numeric
  WHEN 'lt' THEN (score#>>'{}')::numeric < (threshold->>'threshold')::numeric
  WHEN 'le' THEN (score#>>'{}')::numeric <= (threshold->>'threshold')::numeric END;
 RETURN hit IS NOT NULL AND c->>'state'=CASE WHEN hit THEN 'triggered' ELSE 'not_triggered' END;
END; $$;

CREATE FUNCTION guard_comparison_prediction() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE j m1_job; i comparison_intent; p comparison_input; unit jsonb; policy jsonb; models jsonb;
 entry record; t record; f jsonb; cohort jsonb; origin research_sample; m jsonb; prediction jsonb;
 raw_prediction jsonb; selected jsonb; control jsonb; component jsonb; reason text; score jsonb;
 error_value jsonb; baseline text; b integer; k integer; stat_count integer;
BEGIN
 j := comparison_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT i FROM comparison_intent WHERE job_id=j.id;
 SELECT * INTO STRICT p FROM comparison_input WHERE job_id=j.id AND ordinal=NEW.input_page;
 stat_count := (i.expected_samples+255)/256; unit := i.header#>'{plan,units}'->NEW.ordinal;
 policy := NEW.content->'policy';
 SELECT jsonb_object_agg(m.baseline,m.content) INTO models FROM comparison_model m WHERE m.job_id=j.id;
 IF NEW.ordinal<>j.checkpoint OR NEW.ordinal<>stat_count+7+NEW.input_page OR NEW.input_page>=i.expected_pages
  OR NEW.registered_samples<>i.expected_samples OR NEW.header_hash<>i.header_hash
  OR NEW.sample_count<>p.sample_count OR NEW.first_sample<>p.first_sample OR NEW.input_page_hash<>p.content_hash
  OR NEW.content->>'original_page_hash' IS DISTINCT FROM p.original_page_hash
  OR NEW.content->'unit' IS DISTINCT FROM unit OR unit#>>'{work,kind}' IS DISTINCT FROM 'prediction'
  OR unit#>'{work,models}' IS DISTINCT FROM '["B0","B1","B2","B3","B4","B5","B6"]'::jsonb
  OR NEW.content->>'schema_hash' IS DISTINCT FROM i.header#>>'{plan,model_schema_hash}'
  OR policy->>'version' IS DISTINCT FROM 'm4-baseline-trigger-v1'
  OR policy->'target' IS DISTINCT FROM i.header#>'{original,configuration,target}'
  OR policy->'score_threshold' IS DISTINCT FROM i.payload->'score_threshold'
  OR policy->'outcome_event' IS DISTINCT FROM i.payload->'outcome_event'
  OR policy->>'rules_hash' IS DISTINCT FROM models#>>'{B0,model,prepared,model,rules_hash}'
  OR coalesce(policy->>'content_hash','') !~ '^[0-9a-f]{64}$'
  OR (SELECT array_agg(key ORDER BY key) FROM jsonb_object_keys(NEW.content->'model_publications') AS keys(key))
      IS DISTINCT FROM ARRAY['B0','B1','B2','B3','B4','B5','B6']
  OR (SELECT count(*) FROM comparison_model WHERE job_id=j.id)<>7
  OR EXISTS(SELECT 1 FROM comparison_prediction_batch WHERE job_id=j.id AND model_set_hash<>NEW.model_set_hash)
  OR NEW.committed_at>clock_timestamp()
  OR NOT EXISTS(SELECT 1 FROM m1_attempt WHERE job_id=j.id AND generation=NEW.generation AND started_at<=NEW.committed_at)
  OR EXISTS(SELECT 1 FROM comparison_model m WHERE m.job_id=j.id AND
    (m.committed_at>NEW.committed_at OR comparison_model_publication_matches(NEW.content->'model_publications'->m.baseline,j,i.header_hash,m.ordinal,m.content_hash,m.generation,m.owner_token,m.committed_at) IS DISTINCT FROM true))
 THEN RAISE EXCEPTION 'prediction differs from original complete unit or model publications' USING ERRCODE='23514'; END IF;
 FOR entry IN SELECT value,ordinality-1 AS pos FROM jsonb_array_elements(NEW.content->'samples') WITH ORDINALITY LOOP
  f := p.content->'features'->entry.pos::int; cohort := p.content->'cohorts'->entry.pos::int;
  SELECT * INTO STRICT origin FROM research_sample WHERE job_id=i.original_job_id AND ordinal=NEW.first_sample+entry.pos;
  IF (entry.value->>'ordinal')::int IS DISTINCT FROM origin.ordinal
   OR entry.value->>'original_sample_hash' IS DISTINCT FROM origin.content_hash
   OR entry.value->>'original_sample_hash' IS DISTINCT FROM f#>>'{original,original_sample_hash}'
   OR entry.value->>'feature_row_hash' IS DISTINCT FROM f->>'content_hash'
   OR entry.value->>'snapshot_id' IS DISTINCT FROM f#>>'{original,snapshot_id}'
   OR entry.value->>'episode_id' IS DISTINCT FROM f#>>'{original,episode_id}'
   OR jsonb_typeof(entry.value->'triggers') IS DISTINCT FROM 'array'
   OR jsonb_array_length(entry.value->'triggers') IS DISTINCT FROM 7
  THEN RAISE EXCEPTION 'prediction lost original sample' USING ERRCODE='23514'; END IF;
  FOR t IN SELECT value,ordinality-1 AS pos FROM jsonb_array_elements(entry.value->'triggers') WITH ORDINALITY LOOP
   b := t.pos; baseline := 'B'||b; m := models->baseline; prediction := t.value->'prediction'; raw_prediction := prediction->'prediction';
   IF t.value->>'version' IS DISTINCT FROM 'm4-baseline-trigger-v1'
    OR t.value->>'baseline' IS DISTINCT FROM baseline OR t.value->>'policy_hash' IS DISTINCT FROM policy->>'content_hash'
    OR t.value->>'track' IS DISTINCT FROM i.header#>>'{original,configuration,track}'
    OR t.value->'context' IS DISTINCT FROM f#>'{original,context}'
    OR t.value->'original_isolation' IS DISTINCT FROM f#>'{original,isolation}'
    OR t.value->'original_isolation' IS DISTINCT FROM origin.content->'isolation'
    OR t.value->'original_label' IS DISTINCT FROM f#>'{original,outcome,label}'
    OR t.value->'original_label' IS DISTINCT FROM origin.content#>'{outcome,label}'
    OR t.value->'cohort' IS DISTINCT FROM cohort#>ARRAY['selection','models',baseline]
    OR t.value->'outcome' IS DISTINCT FROM entry.value#>'{triggers,0,outcome}'
    OR coalesce(t.value#>>'{outcome,state}','') NOT IN ('positive','negative','unknown','not_applicable')
    OR jsonb_typeof(t.value#>'{outcome,evaluation_eligible}') IS DISTINCT FROM 'boolean'
    OR jsonb_typeof(t.value#>'{outcome,exclusions}') IS DISTINCT FROM 'array'
    OR jsonb_typeof(t.value->'components') IS DISTINCT FROM 'array'
    OR jsonb_array_length(t.value->'components') IS DISTINCT FROM (CASE WHEN b=0 THEN 2 ELSE 1 END)
    OR coalesce(t.value->>'content_hash','') !~ '^[0-9a-f]{64}$'
   THEN RAISE EXCEPTION 'prediction lost original context or model denominator' USING ERRCODE='23514'; END IF;
   IF b=0 THEN
    IF prediction->>'kind' IS DISTINCT FROM 'b0'
     OR raw_prediction->>'model_hash' IS DISTINCT FROM m#>>'{model,prepared,model,content_hash}'
     OR raw_prediction->'training_state' IS DISTINCT FROM m#>'{model,prepared,model,training_state}'
     OR raw_prediction#>'{historical,kind}' IS DISTINCT FROM m#>'{model,prepared,model,historical,kind}'
     OR raw_prediction#>>'{random,kind}' IS DISTINCT FROM (CASE WHEN policy#>>'{target,response,kind}'='binary' THEN 'seeded_uniform_score' ELSE 'seeded_training_response' END)
    THEN RAISE EXCEPTION 'prediction changed original B0' USING ERRCODE='23514'; END IF;
    FOR k IN 0..1 LOOP
     control := raw_prediction->CASE WHEN k=0 THEN 'historical' ELSE 'random' END;
     IF coalesce(control->>'status','') NOT IN ('available','no_training_data','numerical_failure','input_excluded')
     THEN RAISE EXCEPTION 'invalid B0 prediction status' USING ERRCODE='23514'; END IF;
     reason := CASE WHEN control->>'status'='available' THEN NULL ELSE control->>'status' END;
     IF comparison_prediction_component_valid(t.value->'components'->k,jsonb_build_object('kind','b0','control',control->'kind'),control->'value',reason,control->'error',policy->'score_threshold') IS DISTINCT FROM true
     THEN RAISE EXCEPTION 'B0 component differs from original raw score' USING ERRCODE='23514'; END IF;
    END LOOP;
   ELSIF m#>>'{model,candidates,result,status}'='numerical_failure' THEN
    IF prediction->>'kind' IS DISTINCT FROM 'preparation_failure'
     OR prediction->>'model_hash' IS DISTINCT FROM m#>>'{model,candidates,content_hash}'
     OR prediction->>'tuning_hash' IS DISTINCT FROM m#>>'{model,tuning,content_hash}'
     OR prediction->'failure' IS DISTINCT FROM m#>'{model,candidates,result,failure}'
     OR comparison_prediction_component_valid(t.value#>'{components,0}','{"kind":"selected_linear"}'::jsonb,'null'::jsonb,'preparation_numerical_failure',prediction#>'{failure,error}',policy->'score_threshold') IS DISTINCT FROM true
    THEN RAISE EXCEPTION 'prediction lost original preparation failure' USING ERRCODE='23514'; END IF;
   ELSE
    selected := m#>'{model,tuning,result,selection}';
    IF prediction->>'kind' IS DISTINCT FROM 'linear'
     OR raw_prediction->>'model_hash' IS DISTINCT FROM m#>>'{model,candidates,result,candidates,content_hash}'
     OR prediction->>'tuning_hash' IS DISTINCT FROM selected->>'content_hash'
     OR prediction->'tuning_exclusions' IS DISTINCT FROM selected->'exclusions'
     OR prediction->'selected_penalty' IS DISTINCT FROM selected->'selected_penalty'
     OR jsonb_typeof(raw_prediction->'scores') IS DISTINCT FROM 'array'
     OR (SELECT jsonb_agg(value->'penalty' ORDER BY ordinality) FROM jsonb_array_elements(raw_prediction->'scores') WITH ORDINALITY) IS DISTINCT FROM i.payload#>'{rules,penalties}'
     OR EXISTS(SELECT 1 FROM jsonb_array_elements(raw_prediction->'scores') WHERE coalesce(value->>'status','') NOT IN ('available','training_unavailable','fit_numerical_failure','input_excluded','numerical_failure'))
    THEN RAISE EXCEPTION 'prediction changed original linear candidates or Tune' USING ERRCODE='23514'; END IF;
    IF selected->'selected_penalty'='null'::jsonb THEN
     score := 'null'::jsonb; error_value := 'null'::jsonb; reason := 'model_not_selected';
    ELSE
     SELECT value INTO STRICT control FROM jsonb_array_elements(raw_prediction->'scores') WHERE value->'penalty'=selected->'selected_penalty';
     score := control->'value'; error_value := control->'error'; reason := CASE WHEN control->>'status'='available' THEN NULL ELSE control->>'status' END;
    END IF;
    IF comparison_prediction_component_valid(t.value#>'{components,0}','{"kind":"selected_linear"}'::jsonb,score,reason,error_value,policy->'score_threshold') IS DISTINCT FROM true
    THEN RAISE EXCEPTION 'linear component differs from selected score' USING ERRCODE='23514'; END IF;
   END IF;
   IF prediction->>'kind'<>'preparation_failure' AND (
     raw_prediction->>'sample_id' IS DISTINCT FROM f#>>'{original,sample_id}'
     OR raw_prediction->>'selection_hash' IS DISTINCT FROM cohort#>>'{selection,content_hash}'
     OR raw_prediction->'in_sample' IS DISTINCT FROM t.value#>'{cohort,in_sample}'
     OR raw_prediction->'label_use_eligible' IS DISTINCT FROM t.value#>'{cohort,label_use_eligible}'
     OR raw_prediction->'input_exclusions' IS DISTINCT FROM t.value#>'{cohort,prediction_exclusions}'
     OR coalesce(raw_prediction->>'content_hash','') !~ '^[0-9a-f]{64}$')
   THEN RAISE EXCEPTION 'raw prediction lost original cohort' USING ERRCODE='23514'; END IF;
  END LOOP;
 END LOOP;
 RETURN NEW;
END; $$;
CREATE TRIGGER comparison_prediction_guard BEFORE INSERT ON comparison_prediction_batch
 FOR EACH ROW EXECUTE FUNCTION guard_comparison_prediction();

CREATE FUNCTION guard_comparison_prediction_model() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE p comparison_prediction_batch; m comparison_model; j m1_job;
BEGIN
 SELECT * INTO STRICT p FROM comparison_prediction_batch WHERE job_id=NEW.job_id AND ordinal=NEW.prediction_ordinal;
 j := comparison_owner(p.job_id,p.generation,p.owner_token);
 SELECT * INTO STRICT m FROM comparison_model WHERE job_id=NEW.job_id AND ordinal=NEW.model_ordinal;
 IF j.checkpoint<>p.ordinal OR m.baseline<>NEW.baseline OR m.content_hash<>NEW.model_hash
  OR comparison_model_publication_matches(p.content->'model_publications'->NEW.baseline,j,p.header_hash,m.ordinal,m.content_hash,m.generation,m.owner_token,m.committed_at) IS DISTINCT FROM true
 THEN RAISE EXCEPTION 'prediction model link differs from original publication' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER comparison_prediction_model_guard BEFORE INSERT ON comparison_prediction_model
 FOR EACH ROW EXECUTE FUNCTION guard_comparison_prediction_model();

CREATE OR REPLACE FUNCTION check_comparison_progress(selected_job uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE j m1_job; i comparison_intent; statistics integer; models integer; predictions integer;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job;
 SELECT * INTO STRICT i FROM comparison_intent WHERE job_id=selected_job;
 statistics := (i.expected_samples+255)/256;
 models := least(7,greatest(0,j.checkpoint-statistics)); predictions := greatest(0,j.checkpoint-statistics-7);
 IF j.checkpoint>statistics+7+i.expected_pages OR j.state='succeeded'
  OR (SELECT count(*) FROM comparison_statistics_batch WHERE job_id=j.id)<>least(statistics,j.checkpoint)
  OR (SELECT count(*) FROM comparison_model WHERE job_id=j.id)<>models
  OR (SELECT count(*) FROM comparison_prediction_batch WHERE job_id=j.id)<>predictions
  OR (SELECT count(*) FROM comparison_prediction_model WHERE job_id=j.id)<>predictions*7
  OR (SELECT count(*) FROM comparison_training WHERE job_id=j.id)<>(CASE WHEN j.checkpoint>0 THEN 1 ELSE 0 END)
  OR (SELECT count(*) FROM m1_committed_unit WHERE job_id=j.id)<>j.checkpoint
  OR EXISTS(SELECT 1 FROM comparison_statistics_batch b WHERE b.job_id=j.id AND b.ordinal>=least(statistics,j.checkpoint))
  OR EXISTS(SELECT 1 FROM comparison_model m WHERE m.job_id=j.id AND (m.ordinal<statistics OR m.ordinal>=least(j.checkpoint,statistics+7)
    OR m.ordinal<>statistics+substring(m.baseline FROM 2)::int))
  OR EXISTS(SELECT 1 FROM comparison_prediction_batch p WHERE p.job_id=j.id AND
    (p.ordinal<>statistics+7+p.input_page OR p.input_page>=predictions OR p.ordinal>=j.checkpoint))
  OR EXISTS(SELECT 1 FROM comparison_prediction_model r JOIN comparison_model m ON m.job_id=r.job_id AND m.ordinal=r.model_ordinal
    WHERE r.job_id=j.id AND (r.baseline<>m.baseline OR r.model_hash<>m.content_hash))
  OR EXISTS(SELECT 1 FROM m1_committed_unit u WHERE u.job_id=j.id AND (u.ordinal<0 OR u.ordinal>=j.checkpoint
    OR num_nonnulls(u.input_unit_id,u.news_run_id,u.market_run_id,u.report_id,u.theme_run_id,u.member_run_id,u.episode_run_id,u.state_run_id,u.outcome_run_id)<>0
    OR (u.ordinal<statistics AND NOT EXISTS(SELECT 1 FROM comparison_statistics_batch b WHERE b.job_id=j.id AND b.ordinal=u.ordinal AND b.generation=u.generation))
    OR (u.ordinal>=statistics AND u.ordinal<statistics+7 AND NOT EXISTS(SELECT 1 FROM comparison_model m WHERE m.job_id=j.id AND m.ordinal=u.ordinal AND m.generation=u.generation))
    OR (u.ordinal>=statistics+7 AND NOT EXISTS(SELECT 1 FROM comparison_prediction_batch p WHERE p.job_id=j.id AND p.ordinal=u.ordinal AND p.generation=u.generation))))
  OR EXISTS(SELECT 1 FROM comparison_training t WHERE t.job_id=j.id AND (
    (statistics>0 AND NOT EXISTS(SELECT 1 FROM comparison_statistics_batch b WHERE b.job_id=t.job_id AND b.ordinal=0 AND b.training_hash=t.content_hash AND b.generation=t.generation AND b.owner_token=t.owner_token))
    OR (statistics=0 AND NOT EXISTS(SELECT 1 FROM comparison_model m WHERE m.job_id=t.job_id AND m.ordinal=0 AND m.baseline='B0' AND m.training_hash=t.content_hash AND m.generation=t.generation AND m.owner_token=t.owner_token))))
 THEN RAISE EXCEPTION 'comparison progress lacks complete statistics, models or predictions' USING ERRCODE='23514'; END IF;
END; $$;
CREATE CONSTRAINT TRIGGER comparison_prediction_complete AFTER INSERT ON comparison_prediction_batch
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_comparison_progress_row();
CREATE CONSTRAINT TRIGGER comparison_prediction_model_complete AFTER INSERT ON comparison_prediction_model
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_comparison_progress_row();

-- Validate every existing prefix without rewriting original facts or migration records.
DO $$ DECLARE selected_job uuid; BEGIN
 FOR selected_job IN SELECT id FROM m1_job WHERE kind='research_comparison' LOOP
  PERFORM check_comparison_progress(selected_job);
 END LOOP;
END; $$;
