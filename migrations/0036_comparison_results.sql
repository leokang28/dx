-- Additive final-result contract. Existing prefixes are retained; runtime submission is separate.
CREATE TABLE comparison_result (
 job_id uuid PRIMARY KEY REFERENCES comparison_intent(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 7 AND 775),
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 registered_samples integer NOT NULL CHECK(registered_samples BETWEEN 0 AND 65536),
 header_hash text NOT NULL CHECK(header_hash ~ '^[0-9a-f]{64}$'),
 training_hash text NOT NULL CHECK(training_hash ~ '^[0-9a-f]{64}$'),
 model_set_hash text NOT NULL CHECK(model_set_hash ~ '^[0-9a-f]{64}$'),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 committed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 FOREIGN KEY(job_id,training_hash) REFERENCES comparison_training(job_id,content_hash),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation),
 FOREIGN KEY(job_id,ordinal) REFERENCES m1_committed_unit(job_id,ordinal) DEFERRABLE INITIALLY DEFERRED,
 CHECK(content->>'version' IS NOT DISTINCT FROM 'm4-comparison-summary-preparation-v1'),
 CHECK((content->>'job_id')::uuid IS NOT DISTINCT FROM job_id),
 CHECK((content#>>'{unit,ordinal}')::int IS NOT DISTINCT FROM ordinal),
 CHECK(content#>>'{unit,work,kind}' IS NOT DISTINCT FROM 'summary'),
 CHECK((content#>>'{original_counts,registered}')::int IS NOT DISTINCT FROM registered_samples),
 CHECK(content->>'header_hash' IS NOT DISTINCT FROM header_hash),
 CHECK(content#>>'{training_publication,content_hash}' IS NOT DISTINCT FROM training_hash),
 CHECK(content->>'model_set_hash' IS NOT DISTINCT FROM model_set_hash),
 CHECK(content->>'content_hash' IS NOT DISTINCT FROM content_hash)
);
CREATE TABLE comparison_result_model (
 job_id uuid NOT NULL REFERENCES comparison_result(job_id),
 baseline text NOT NULL CHECK(baseline IN ('B0','B1','B2','B3','B4','B5','B6')),
 model_ordinal integer NOT NULL,
 model_hash text NOT NULL CHECK(model_hash ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(job_id,baseline),
 FOREIGN KEY(job_id,model_ordinal) REFERENCES comparison_model(job_id,ordinal)
);
CREATE TABLE comparison_result_prediction (
 job_id uuid NOT NULL REFERENCES comparison_result(job_id),
 input_page integer NOT NULL CHECK(input_page BETWEEN 0 AND 511),
 prediction_ordinal integer NOT NULL,
 prediction_hash text NOT NULL CHECK(prediction_hash ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(job_id,input_page),
 UNIQUE(job_id,prediction_ordinal),
 FOREIGN KEY(job_id,prediction_ordinal) REFERENCES comparison_prediction_batch(job_id,ordinal)
);
CREATE TRIGGER comparison_result_immutable BEFORE UPDATE OR DELETE ON comparison_result
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER comparison_result_model_immutable BEFORE UPDATE OR DELETE ON comparison_result_model
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER comparison_result_prediction_immutable BEFORE UPDATE OR DELETE ON comparison_result_prediction
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

-- Structural denominators only: numeric learning, detection metrics and delay remain Rust rules.
CREATE FUNCTION comparison_summary_scope_valid(s jsonb, registered integer) RETURNS boolean LANGUAGE sql IMMUTABLE AS $$
 SELECT jsonb_typeof(s)='object'
  AND (s#>>'{all,registered}')::int IS NOT DISTINCT FROM registered
  AND (SELECT array_agg(key ORDER BY key) FROM jsonb_object_keys(s->'stages') AS keys(key))
      IS NOT DISTINCT FROM ARRAY['calibration','test','train','tune']
  AND NOT EXISTS(SELECT 1 FROM jsonb_each(s->'stages') WHERE jsonb_typeof(value->'counts') IS DISTINCT FROM 'object'
    OR (value#>>'{counts,registered}')::int IS NULL OR (value#>>'{counts,registered}')::int<0)
  AND (s#>>'{outside_partitions,registered}')::int>=0
  AND (SELECT sum((value#>>'{counts,registered}')::int) FROM jsonb_each(s->'stages'))
       +(s#>>'{outside_partitions,registered}')::int=registered;
$$;

CREATE FUNCTION guard_comparison_result() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE j m1_job; i comparison_intent; t comparison_training; d jsonb; delay jsonb;
 model_pubs jsonb; prediction_pubs jsonb; expected_dates jsonb; dates text[];
 detector record; episode record; scope record; day record; identities jsonb; n integer;
 model_bodies jsonb; model jsonb; identity jsonb; component jsonb; model_root text; tuning_root jsonb;
BEGIN
 j := comparison_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 PERFORM check_comparison_progress(j.id);
 SELECT * INTO STRICT i FROM comparison_intent WHERE job_id=j.id;
 SELECT * INTO STRICT t FROM comparison_training WHERE job_id=j.id;
 d := NEW.content->'detection'; delay := NEW.content->'delay';
 model_pubs := NEW.content->'model_publications'; prediction_pubs := NEW.content->'prediction_publications';
 SELECT jsonb_object_agg(baseline,content) INTO model_bodies FROM comparison_model WHERE job_id=j.id;
 SELECT coalesce(jsonb_agg(source_days.day ORDER BY source_days.day),'[]'::jsonb),coalesce(array_agg(source_days.day ORDER BY source_days.day),ARRAY[]::text[])
 INTO expected_dates,dates FROM (SELECT DISTINCT ((value->>'as_of')::timestamptz AT TIME ZONE 'Asia/Shanghai')::date::text AS day
  FROM jsonb_array_elements(i.header#>'{original,capabilities,sources}')) AS source_days;
 IF j.checkpoint<>NEW.ordinal OR NEW.ordinal<>j.total_units-1
  OR NEW.ordinal<>(i.expected_samples+255)/256+7+i.expected_pages
  OR NEW.content->'unit' IS DISTINCT FROM i.header#>'{plan,units}'->NEW.ordinal
  OR NEW.header_hash<>i.header_hash OR NEW.registered_samples<>i.expected_samples
  OR NEW.content->'original_counts' IS DISTINCT FROM i.header#>'{original,counts}'
  OR comparison_model_publication_matches(NEW.content->'training_publication',j,i.header_hash,0,t.content_hash,t.generation,t.owner_token,t.committed_at) IS DISTINCT FROM true
  OR (NEW.content#>>'{training_publication,receipt_committed_at}')::timestamptz>NEW.committed_at
  OR (SELECT array_agg(key ORDER BY key) FROM jsonb_object_keys(model_pubs) AS keys(key)) IS DISTINCT FROM ARRAY['B0','B1','B2','B3','B4','B5','B6']
  OR (SELECT count(*) FROM comparison_model WHERE job_id=j.id)<>7
  OR EXISTS(SELECT 1 FROM comparison_model m WHERE m.job_id=j.id AND
    (comparison_model_publication_matches(model_pubs->m.baseline,j,i.header_hash,m.ordinal,m.content_hash,m.generation,m.owner_token,m.committed_at) IS DISTINCT FROM true
     OR (model_pubs#>>ARRAY[m.baseline,'receipt_committed_at'])::timestamptz>NEW.committed_at))
  OR jsonb_typeof(prediction_pubs) IS DISTINCT FROM 'array' OR jsonb_array_length(prediction_pubs) IS DISTINCT FROM i.expected_pages
  OR (SELECT count(*) FROM comparison_prediction_batch WHERE job_id=j.id)<>i.expected_pages
  OR EXISTS(SELECT 1 FROM comparison_prediction_batch p WHERE p.job_id=j.id AND
    (p.model_set_hash<>NEW.model_set_hash
     OR comparison_model_publication_matches(prediction_pubs->p.input_page,j,i.header_hash,p.ordinal,p.content_hash,p.generation,p.owner_token,p.committed_at) IS DISTINCT FROM true
     OR (prediction_pubs->p.input_page->>'receipt_committed_at')::timestamptz>NEW.committed_at))
  OR NEW.committed_at>clock_timestamp()
  OR NOT EXISTS(SELECT 1 FROM m1_attempt WHERE job_id=j.id AND generation=NEW.generation AND started_at<=NEW.committed_at)
  OR jsonb_typeof(d) IS DISTINCT FROM 'object' OR d->>'version' IS DISTINCT FROM 'm4-baseline-detection-counts-v1'
  OR d->>'track' IS DISTINCT FROM i.header#>>'{original,configuration,track}'
  OR d->>'schema_hash' IS DISTINCT FROM i.header#>>'{plan,model_schema_hash}'
  OR d->'source_dates' IS DISTINCT FROM expected_dates
  OR (d->>'declared_sample_count')::int IS DISTINCT FROM i.expected_samples
  OR d->'research_eligible' IS DISTINCT FROM 'false'::jsonb
  OR coalesce(d->>'content_hash','') !~ '^[0-9a-f]{64}$'
  OR jsonb_typeof(d->'detectors') IS DISTINCT FROM 'array' OR jsonb_array_length(d->'detectors') IS DISTINCT FROM 8
  OR jsonb_typeof(delay) IS DISTINCT FROM 'object' OR delay->>'version' IS DISTINCT FROM 'm4-baseline-relative-delay-v1'
  OR delay->>'detection_summary_hash' IS DISTINCT FROM d->>'content_hash'
  OR (delay->>'registered_samples')::int IS DISTINCT FROM i.expected_samples
  OR delay->'research_eligible' IS DISTINCT FROM 'false'::jsonb
  OR delay->'event_lead_lag' IS DISTINCT FROM 'null'::jsonb OR delay->>'event_lead_lag_reason' IS DISTINCT FROM 'no_event_onset_evidence'
  OR coalesce(delay->>'content_hash','') !~ '^[0-9a-f]{64}$'
  OR jsonb_typeof(delay->'episodes') IS DISTINCT FROM 'array'
 THEN RAISE EXCEPTION 'summary differs from complete original inputs or publications' USING ERRCODE='23514'; END IF;
 SELECT jsonb_agg(value->'identity' ORDER BY ordinality) INTO identities FROM jsonb_array_elements(d->'detectors') WITH ORDINALITY;
 IF delay->'detectors' IS DISTINCT FROM identities
  OR (SELECT jsonb_agg(value->>'baseline' ORDER BY ordinality) FROM jsonb_array_elements(identities) WITH ORDINALITY)
    IS DISTINCT FROM '["B0","B0","B1","B2","B3","B4","B5","B6"]'::jsonb
 THEN RAISE EXCEPTION 'summary lost original eight components' USING ERRCODE='23514'; END IF;
 FOR detector IN SELECT value,ordinality FROM jsonb_array_elements(d->'detectors') WITH ORDINALITY LOOP
  identity := detector.value->'identity'; model := model_bodies->(identity->>'baseline');
  IF detector.ordinality<=2 THEN
   model_root := model#>>'{model,prepared,model,content_hash}'; tuning_root := 'null'::jsonb;
   component := jsonb_build_object('kind','b0','control',CASE WHEN detector.ordinality=1 THEN model#>>'{model,prepared,model,historical,kind}'
     WHEN model#>>'{model,prepared,model,target,response,kind}'='binary' THEN 'seeded_uniform_score' ELSE 'seeded_training_response' END);
  ELSE
   component := '{"kind":"selected_linear"}'::jsonb;
   IF model#>>'{model,candidates,result,status}'='numerical_failure' THEN
    model_root := model#>>'{model,candidates,content_hash}'; tuning_root := model#>'{model,tuning,content_hash}';
   ELSE
    model_root := model#>>'{model,candidates,result,candidates,content_hash}'; tuning_root := model#>'{model,tuning,result,selection,content_hash}';
   END IF;
  END IF;
  IF identity->'component' IS DISTINCT FROM component OR identity->>'model_hash' IS DISTINCT FROM model_root
   OR identity->'tuning_hash' IS DISTINCT FROM tuning_root
  THEN RAISE EXCEPTION 'summary component differs from actual model' USING ERRCODE='23514'; END IF;
  IF comparison_summary_scope_valid(detector.value->'total',i.expected_samples) IS DISTINCT FROM true
   OR (SELECT array_agg(key ORDER BY key) FROM jsonb_object_keys(detector.value->'days') AS keys(key)) IS DISTINCT FROM dates
   OR (SELECT sum((value#>>'{all,registered}')::int) FROM jsonb_each(detector.value->'days')) IS DISTINCT FROM i.expected_samples::bigint
  THEN RAISE EXCEPTION 'summary lost original dates or denominators' USING ERRCODE='23514'; END IF;
  FOR day IN SELECT value FROM jsonb_each(detector.value->'days') LOOP
   IF comparison_summary_scope_valid(day.value,(day.value#>>'{all,registered}')::int) IS DISTINCT FROM true
   THEN RAISE EXCEPTION 'summary lost original daily scopes' USING ERRCODE='23514'; END IF;
  END LOOP;
 END LOOP;
 IF coalesce((SELECT sum((value->>'registered')::int) FROM jsonb_array_elements(delay->'episodes')),0)<>i.expected_samples
  OR (SELECT count(DISTINCT value->>'episode_id') FROM jsonb_array_elements(delay->'episodes'))<>jsonb_array_length(delay->'episodes')
 THEN RAISE EXCEPTION 'summary lost complete episode population' USING ERRCODE='23514'; END IF;
 FOR episode IN SELECT value FROM jsonb_array_elements(delay->'episodes') LOOP
  n := (episode.value->>'registered')::int;
  IF n IS NULL OR n<=0 OR jsonb_typeof(episode.value->'scopes') IS DISTINCT FROM 'array'
   OR coalesce((SELECT sum((value#>>'{detectors,0,counts,registered}')::int) FROM jsonb_array_elements(episode.value->'scopes')),0)<>n
  THEN RAISE EXCEPTION 'summary lost complete episode scopes' USING ERRCODE='23514'; END IF;
  FOR scope IN SELECT value FROM jsonb_array_elements(episode.value->'scopes') LOOP
   IF (scope.value->'stage'='null'::jsonb OR scope.value->>'stage' IN ('train','tune','calibration','test')) IS DISTINCT FROM true
    OR jsonb_typeof(scope.value->'detectors') IS DISTINCT FROM 'array' OR jsonb_array_length(scope.value->'detectors') IS DISTINCT FROM 8
    OR EXISTS(SELECT 1 FROM jsonb_array_elements(scope.value->'detectors') WHERE (value#>>'{counts,registered}')::int IS DISTINCT FROM (scope.value#>>'{detectors,0,counts,registered}')::int)
   THEN RAISE EXCEPTION 'summary lost episode component denominators' USING ERRCODE='23514'; END IF;
  END LOOP;
 END LOOP;
 RETURN NEW;
END; $$;
CREATE TRIGGER comparison_result_guard BEFORE INSERT ON comparison_result
 FOR EACH ROW EXECUTE FUNCTION guard_comparison_result();

CREATE FUNCTION guard_comparison_result_reference() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE r comparison_result; j m1_job; m comparison_model; p comparison_prediction_batch;
BEGIN
 SELECT * INTO STRICT r FROM comparison_result WHERE job_id=NEW.job_id;
 j := comparison_owner(r.job_id,r.generation,r.owner_token);
 IF j.checkpoint<>r.ordinal THEN RAISE EXCEPTION 'summary owner advanced' USING ERRCODE='23514'; END IF;
 IF TG_TABLE_NAME='comparison_result_model' THEN
  SELECT * INTO STRICT m FROM comparison_model WHERE job_id=NEW.job_id AND ordinal=NEW.model_ordinal;
  IF m.baseline<>NEW.baseline OR m.content_hash<>NEW.model_hash
   OR comparison_model_publication_matches(r.content->'model_publications'->NEW.baseline,j,r.header_hash,m.ordinal,m.content_hash,m.generation,m.owner_token,m.committed_at) IS DISTINCT FROM true
  THEN RAISE EXCEPTION 'summary model reference differs' USING ERRCODE='23514'; END IF;
 ELSE
  SELECT * INTO STRICT p FROM comparison_prediction_batch WHERE job_id=NEW.job_id AND ordinal=NEW.prediction_ordinal;
  IF p.input_page<>NEW.input_page OR p.content_hash<>NEW.prediction_hash
   OR comparison_model_publication_matches(r.content->'prediction_publications'->NEW.input_page,j,r.header_hash,p.ordinal,p.content_hash,p.generation,p.owner_token,p.committed_at) IS DISTINCT FROM true
  THEN RAISE EXCEPTION 'summary prediction reference differs' USING ERRCODE='23514'; END IF;
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER comparison_result_model_guard BEFORE INSERT ON comparison_result_model
 FOR EACH ROW EXECUTE FUNCTION guard_comparison_result_reference();
CREATE TRIGGER comparison_result_prediction_guard BEFORE INSERT ON comparison_result_prediction
 FOR EACH ROW EXECUTE FUNCTION guard_comparison_result_reference();

CREATE OR REPLACE FUNCTION check_comparison_progress(selected_job uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE j m1_job; i comparison_intent; statistics integer; models integer; predictions integer; last_unit integer; finished boolean;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job;
 SELECT * INTO STRICT i FROM comparison_intent WHERE job_id=selected_job;
 statistics := (i.expected_samples+255)/256; last_unit := statistics+7+i.expected_pages;
 models := least(7,greatest(0,j.checkpoint-statistics)); predictions := least(i.expected_pages,greatest(0,j.checkpoint-statistics-7));
 finished := j.checkpoint=last_unit+1;
 IF j.total_units<>last_unit+1 OR j.checkpoint>last_unit+1 OR (j.state='succeeded') IS DISTINCT FROM finished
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
    OR (u.ordinal>=statistics+7 AND u.ordinal<last_unit AND NOT EXISTS(SELECT 1 FROM comparison_prediction_batch p WHERE p.job_id=j.id AND p.ordinal=u.ordinal AND p.generation=u.generation))
    OR (u.ordinal=last_unit AND NOT EXISTS(SELECT 1 FROM comparison_result r WHERE r.job_id=j.id AND r.ordinal=u.ordinal AND r.generation=u.generation))))
  OR EXISTS(SELECT 1 FROM comparison_training t WHERE t.job_id=j.id AND (
    (statistics>0 AND NOT EXISTS(SELECT 1 FROM comparison_statistics_batch b WHERE b.job_id=t.job_id AND b.ordinal=0 AND b.training_hash=t.content_hash AND b.generation=t.generation AND b.owner_token=t.owner_token))
    OR (statistics=0 AND NOT EXISTS(SELECT 1 FROM comparison_model m WHERE m.job_id=t.job_id AND m.ordinal=0 AND m.baseline='B0' AND m.training_hash=t.content_hash AND m.generation=t.generation AND m.owner_token=t.owner_token))))
  OR (SELECT count(*) FROM comparison_result WHERE job_id=j.id)<>(CASE WHEN finished THEN 1 ELSE 0 END)
  OR (SELECT count(*) FROM comparison_result_model WHERE job_id=j.id)<>(CASE WHEN finished THEN 7 ELSE 0 END)
  OR (SELECT count(*) FROM comparison_result_prediction WHERE job_id=j.id)<>(CASE WHEN finished THEN i.expected_pages ELSE 0 END)
  OR EXISTS(SELECT 1 FROM comparison_result_model r JOIN comparison_model m ON m.job_id=r.job_id AND m.ordinal=r.model_ordinal
    WHERE r.job_id=j.id AND (r.baseline<>m.baseline OR r.model_hash<>m.content_hash))
  OR EXISTS(SELECT 1 FROM comparison_result_prediction r JOIN comparison_prediction_batch p ON p.job_id=r.job_id AND p.ordinal=r.prediction_ordinal
    WHERE r.job_id=j.id AND (r.input_page<>p.input_page OR r.prediction_hash<>p.content_hash))
  OR (finished AND NOT EXISTS(SELECT 1 FROM comparison_result r JOIN m1_committed_unit u ON u.job_id=r.job_id AND u.ordinal=r.ordinal
    JOIN m1_attempt a ON a.job_id=r.job_id AND a.generation=r.generation WHERE r.job_id=j.id AND r.ordinal=last_unit
    AND u.generation=r.generation AND r.generation=j.generation AND a.owner_token=r.owner_token AND a.outcome='succeeded'
    AND a.started_at<=r.committed_at AND r.committed_at<=u.committed_at AND u.committed_at<=a.ended_at AND a.ended_at<=clock_timestamp()))
 THEN RAISE EXCEPTION 'comparison progress lacks complete inputs, publications or atomic final result' USING ERRCODE='23514'; END IF;
END; $$;
CREATE CONSTRAINT TRIGGER comparison_result_complete AFTER INSERT ON comparison_result
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_comparison_progress_row();
CREATE CONSTRAINT TRIGGER comparison_result_model_complete AFTER INSERT ON comparison_result_model
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_comparison_progress_row();
CREATE CONSTRAINT TRIGGER comparison_result_prediction_complete AFTER INSERT ON comparison_result_prediction
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_comparison_progress_row();

DO $$ DECLARE selected_job uuid; BEGIN
 FOR selected_job IN SELECT id FROM m1_job WHERE kind='research_comparison' LOOP
  PERFORM check_comparison_progress(selected_job);
 END LOOP;
END; $$;
