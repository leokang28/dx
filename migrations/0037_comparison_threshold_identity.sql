-- Match canonical prediction thresholds to exact registered decimal meaning.
-- Keep immutable raw requests, operators, object shape and every other guard unchanged.
-- No row rewrite; compatible with original schema36 writers/readers.
CREATE OR REPLACE FUNCTION guard_comparison_prediction() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE j m1_job; i comparison_intent; p comparison_input; unit jsonb; policy jsonb; models jsonb;
 entry record; t record; f jsonb; cohort jsonb; origin research_sample; m jsonb; prediction jsonb;
 raw_prediction jsonb; selected jsonb; control jsonb; component jsonb; reason text; score jsonb;
 error_value jsonb; baseline text; b integer; k integer; stat_count integer; declared_track text; penalties jsonb;
BEGIN
 j := comparison_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT i FROM comparison_intent WHERE job_id=j.id;
 SELECT * INTO STRICT p FROM comparison_input WHERE job_id=j.id AND ordinal=NEW.input_page;
 stat_count := (i.expected_samples+255)/256; unit := i.header#>'{plan,units}'->NEW.ordinal;
 policy := NEW.content->'policy';
 -- Extract small immutable scalars once; the frozen header may exceed 4 MiB.
 declared_track := i.header#>>'{original,configuration,track}';
 penalties := i.payload#>'{rules,penalties}';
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
  OR policy->'score_threshold' IS DISTINCT FROM jsonb_set(i.payload->'score_threshold','{threshold}',to_jsonb(trim_scale((i.payload#>>'{score_threshold,threshold}')::numeric)::text))
  OR policy->'outcome_event' IS DISTINCT FROM (CASE WHEN i.payload->'outcome_event'='null'::jsonb THEN 'null'::jsonb ELSE jsonb_set(i.payload->'outcome_event','{threshold}',to_jsonb(trim_scale((i.payload#>>'{outcome_event,threshold}')::numeric)::text)) END)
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
 -- Zip each bounded array once; mismatched lengths retain NULL rows and fail the original checks.
 FOR entry IN SELECT r.value,r.feature,r.cohort,r.ordinality-1 AS pos FROM ROWS FROM (
   jsonb_array_elements(NEW.content->'samples'),jsonb_array_elements(p.content->'features'),
   jsonb_array_elements(p.content->'cohorts')) WITH ORDINALITY AS r(value,feature,cohort,ordinality) LOOP
  f := entry.feature; cohort := entry.cohort;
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
    OR t.value->>'track' IS DISTINCT FROM declared_track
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
     OR (SELECT jsonb_agg(value->'penalty' ORDER BY ordinality) FROM jsonb_array_elements(raw_prediction->'scores') WITH ORDINALITY) IS DISTINCT FROM penalties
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
