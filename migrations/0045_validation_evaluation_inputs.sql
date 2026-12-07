-- Immutable preparation facts. Execution ownership and publication receipts are separate.
-- Old schemas, rows and publication clocks are retained without backfill.
CREATE TABLE validation_evaluation_source (
 job_id uuid NOT NULL,
 source_ordinal integer NOT NULL CHECK(source_ordinal BETWEEN 0 AND 15),
 scenario_id text NOT NULL,
 comparison_job_id uuid NOT NULL REFERENCES comparison_result(job_id),
 identity jsonb NOT NULL CHECK(jsonb_typeof(identity)='object'),
 comparison_context jsonb NOT NULL CHECK(jsonb_typeof(comparison_context)='object'),
 registered_samples integer NOT NULL CHECK(registered_samples BETWEEN 0 AND 65536),
 expected_pages integer NOT NULL CHECK(expected_pages=(registered_samples+127)/128),
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,source_ordinal),
 UNIQUE(job_id,source_ordinal,comparison_job_id),
 FOREIGN KEY(job_id,source_ordinal) REFERENCES validation_preparation_source(job_id,ordinal),
 FOREIGN KEY(job_id,scenario_id) REFERENCES validation_scenario(job_id,scenario_id),
 CHECK(octet_length(identity::text)+octet_length(comparison_context::text)<=16777216)
);
CREATE INDEX validation_evaluation_source_comparison ON validation_evaluation_source(comparison_job_id);
CREATE TRIGGER validation_evaluation_source_immutable BEFORE UPDATE OR DELETE ON validation_evaluation_source
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_evaluation_page (
 job_id uuid NOT NULL,
 source_ordinal integer NOT NULL,
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 511),
 comparison_job_id uuid NOT NULL,
 first_sample integer NOT NULL CHECK(first_sample=ordinal*128),
 sample_count integer NOT NULL CHECK(sample_count BETWEEN 1 AND 128),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,source_ordinal,ordinal),
 FOREIGN KEY(job_id,source_ordinal,comparison_job_id)
  REFERENCES validation_evaluation_source(job_id,source_ordinal,comparison_job_id),
 FOREIGN KEY(comparison_job_id,ordinal) REFERENCES comparison_input(job_id,ordinal),
 FOREIGN KEY(comparison_job_id,ordinal) REFERENCES comparison_prediction_batch(job_id,input_page)
);
CREATE TRIGGER validation_evaluation_page_immutable BEFORE UPDATE OR DELETE ON validation_evaluation_page
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_evaluation_scan (
 job_id uuid NOT NULL,
 source_ordinal integer NOT NULL,
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,source_ordinal),
 FOREIGN KEY(job_id,source_ordinal) REFERENCES validation_evaluation_source(job_id,source_ordinal)
);
CREATE TRIGGER validation_evaluation_scan_immutable BEFORE UPDATE OR DELETE ON validation_evaluation_scan
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE FUNCTION guard_validation_evaluation_source() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE v validation_intent; s validation_stage; a validation_preparation_source; c comparison_intent;
 r research_intent; j m1_job; research_job m1_job; summary comparison_result; receipt m1_committed_unit;
 selected jsonb; original jsonb; wanted jsonb; read_at timestamptz;
BEGIN
 -- Serialize the shared protocol population/capacity check, without changing the parent.
 PERFORM 1 FROM m1_job WHERE id=NEW.job_id FOR UPDATE;
 SELECT * INTO STRICT v FROM validation_intent WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT s FROM validation_stage WHERE job_id=NEW.job_id AND ordinal=NEW.source_ordinal;
 SELECT * INTO STRICT a FROM validation_preparation_source WHERE job_id=NEW.job_id AND ordinal=NEW.source_ordinal;
 SELECT * INTO STRICT c FROM comparison_intent WHERE job_id=NEW.comparison_job_id;
 SELECT * INTO STRICT j FROM m1_job WHERE id=c.job_id;
 SELECT * INTO STRICT r FROM research_intent WHERE job_id=c.original_job_id;
 SELECT * INTO STRICT research_job FROM m1_job WHERE id=r.job_id;
 SELECT * INTO STRICT summary FROM comparison_result WHERE job_id=c.job_id;
 SELECT * INTO STRICT receipt FROM m1_committed_unit WHERE job_id=c.job_id AND ordinal=summary.ordinal;
 IF s.kind<>'source' OR s.scenario_id IS DISTINCT FROM NEW.scenario_id
  OR NOT EXISTS(SELECT 1 FROM validation_scenario WHERE job_id=NEW.job_id AND scenario_id=NEW.scenario_id
      AND binding='actual' AND source_ordinal=NEW.source_ordinal)
  OR NEW.registered_samples<>c.expected_samples OR NEW.expected_pages<>c.expected_pages
  OR a.source_index_hash IS DISTINCT FROM r.frozen_input#>>'{source,content_hash}'
  OR a.source_index_hash IS DISTINCT FROM c.header#>>'{original,context,source_index_hash}'
  OR a.first_manifest_id IS DISTINCT FROM (r.frozen_input#>>'{source,day_sources,0,input_manifest_id}')::uuid
  OR NEW.identity IS DISTINCT FROM jsonb_build_object('protocol_id',NEW.job_id,'protocol_hash',v.protocol_hash,
      'parent_plan_hash',v.plan_hash,'source_index',NEW.source_ordinal,'scenario_id',NEW.scenario_id,
      'source_hash',NEW.identity->'source_hash','dependency_hash',NEW.identity->'dependency_hash')
  OR NOT coalesce(NEW.identity->>'source_hash' ~ '^[0-9a-f]{64}$',false)
  OR NOT coalesce(NEW.identity->>'dependency_hash' ~ '^[0-9a-f]{64}$',false)
 THEN RAISE EXCEPTION 'frozen evaluation source differs from actual protocol or original research' USING ERRCODE='23514'; END IF;
 read_at:=(NEW.comparison_context->>'read_as_of')::timestamptz;
 IF (NEW.comparison_context->>'job_id')::uuid IS DISTINCT FROM c.job_id
  OR (NEW.comparison_context->>'registered_at')::timestamptz IS DISTINCT FROM j.created_at
  OR NEW.comparison_context->>'build_fingerprint' IS DISTINCT FROM j.build_fingerprint
  OR NEW.comparison_context->>'business_hash' IS DISTINCT FROM c.business_hash
  OR NEW.comparison_context->>'header_hash' IS DISTINCT FROM c.header_hash
  OR NEW.comparison_context->>'rule_hash' IS DISTINCT FROM (SELECT content#>>'{model,prepared,model,rules_hash}' FROM comparison_model WHERE job_id=c.job_id AND baseline='B0')
  OR (NEW.comparison_context->>'through_units')::int IS DISTINCT FROM summary.ordinal+1
  OR NOT coalesce(NEW.comparison_context->>'view_hash' ~ '^[0-9a-f]{64}$',false)
  OR read_at IS NULL OR read_at<greatest(j.created_at,summary.committed_at,receipt.committed_at)
  OR (SELECT count(*) FROM jsonb_object_keys(NEW.comparison_context))<>9
 THEN RAISE EXCEPTION 'frozen evaluation source lost original complete read context' USING ERRCODE='23514'; END IF;
 SELECT value INTO STRICT original FROM jsonb_array_elements(v.payload#>'{manifest,scenarios}')
  WHERE value->>'scenario_id'=NEW.scenario_id;
 selected:=CASE original#>>'{evaluation,kind}' WHEN 'model_version'
  THEN original#>'{evaluation,alternative,source}' ELSE original#>'{evaluation,source}' END;
 IF s.source_mode='retrospective_review' THEN
  IF NEW.comparison_context IS DISTINCT FROM selected->'comparison'
   THEN RAISE EXCEPTION 'frozen evaluation changed original review context' USING ERRCODE='23514'; END IF;
 ELSE
  wanted:=jsonb_build_object('intent_key',j.intent_key,'score_threshold',c.payload->'score_threshold',
    'outcome_event',c.payload->'outcome_event','rules',c.payload->'rules','retry',j.retry);
  IF selected->>'research_build_fingerprint' IS DISTINCT FROM research_job.build_fingerprint
   OR selected->>'comparison_build_fingerprint' IS DISTINCT FROM j.build_fingerprint
   OR selected->'research' IS DISTINCT FROM r.payload OR selected->'comparison' IS DISTINCT FROM wanted
   OR NOT EXISTS(SELECT 1 FROM validation_child_reservation WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal
       AND kind='research_experiment' AND intent_key=research_job.intent_key AND build_fingerprint=research_job.build_fingerprint)
   OR NOT EXISTS(SELECT 1 FROM validation_child_reservation WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal
       AND kind='research_comparison' AND intent_key=j.intent_key AND build_fingerprint=j.build_fingerprint)
  THEN RAISE EXCEPTION 'frozen evaluation replaced declared original children' USING ERRCODE='23514'; END IF;
 END IF;
 IF NEW.registered_samples+coalesce((SELECT sum(registered_samples) FROM validation_evaluation_source WHERE job_id=NEW.job_id),0)>262144
  OR NEW.expected_pages+coalesce((SELECT sum(expected_pages) FROM validation_evaluation_source WHERE job_id=NEW.job_id),0)>v.statistics_capacity
 THEN RAISE EXCEPTION 'frozen evaluation source inventory exceeds protocol capacity' USING ERRCODE='23514'; END IF;
 NEW.recorded_at:=clock_timestamp();
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_evaluation_source_guard BEFORE INSERT ON validation_evaluation_source
 FOR EACH ROW EXECUTE FUNCTION guard_validation_evaluation_source();

CREATE FUNCTION guard_validation_evaluation_page() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE source validation_evaluation_source; input comparison_input; prediction comparison_prediction_batch;
 j m1_job; e jsonb; row_value record; feature jsonb; cohort jsonb; raw jsonb;
BEGIN
 SELECT * INTO STRICT source FROM validation_evaluation_source
  WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal FOR UPDATE;
 IF EXISTS(SELECT 1 FROM validation_evaluation_scan WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal)
  OR NEW.ordinal<> (SELECT count(*) FROM validation_evaluation_page WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal)
  OR NEW.ordinal>=source.expected_pages OR NEW.comparison_job_id<>source.comparison_job_id
 THEN RAISE EXCEPTION 'frozen evaluation page is not the original open prefix' USING ERRCODE='23514'; END IF;
 SELECT * INTO STRICT input FROM comparison_input WHERE job_id=source.comparison_job_id AND ordinal=NEW.ordinal;
 SELECT * INTO STRICT prediction FROM comparison_prediction_batch WHERE job_id=source.comparison_job_id AND input_page=NEW.ordinal;
 SELECT * INTO STRICT j FROM m1_job WHERE id=source.comparison_job_id;
 e:=NEW.content->'evaluation';
 IF NEW.sample_count<>input.sample_count OR NEW.first_sample<>input.first_sample
  OR NEW.content->>'version' IS DISTINCT FROM 'm4-validation-frozen-input-v1'
  OR NEW.content->'identity' IS DISTINCT FROM source.identity
  OR (NEW.content->>'first_sample')::int IS DISTINCT FROM NEW.first_sample
  OR NEW.content->>'content_hash' IS DISTINCT FROM NEW.content_hash
  OR e->>'version' IS DISTINCT FROM 'm4-validation-evaluation-page-v1'
  OR e->>'source_hash' IS DISTINCT FROM source.identity->>'source_hash'
  OR (e->>'ordinal')::int IS DISTINCT FROM NEW.ordinal
  OR e->>'input_page_hash' IS DISTINCT FROM input.content_hash
  OR e->>'prediction_hash' IS DISTINCT FROM prediction.content_hash
  OR NOT coalesce(e->>'content_hash' ~ '^[0-9a-f]{64}$',false)
  OR jsonb_typeof(e->'rows') IS DISTINCT FROM 'array'
  OR jsonb_array_length(e->'rows') IS DISTINCT FROM input.sample_count
  OR comparison_model_publication_matches(e->'prediction_publication',j,prediction.header_hash,
      prediction.ordinal,prediction.content_hash,prediction.generation,prediction.owner_token,prediction.committed_at) IS DISTINCT FROM true
 THEN RAISE EXCEPTION 'frozen evaluation page differs from original input or physical publication' USING ERRCODE='23514'; END IF;
 -- Compare whole original values, including all unknowns/exclusions and all seven model rows.
 FOR row_value IN SELECT * FROM ROWS FROM (jsonb_array_elements(e->'rows'),
    jsonb_array_elements(input.content->'features'),jsonb_array_elements(input.content->'cohorts'),
    jsonb_array_elements(prediction.content->'samples')) WITH ORDINALITY AS p(value,feature,cohort,raw,n) LOOP
  feature:=row_value.feature; cohort:=row_value.cohort; raw:=row_value.raw;
  IF row_value.value->>'version' IS DISTINCT FROM 'm4-validation-evaluation-row-v1'
   OR row_value.value->'original' IS DISTINCT FROM feature->'original'
   OR row_value.value->>'feature_row_hash' IS DISTINCT FROM feature->>'content_hash'
   OR row_value.value->'selection' IS DISTINCT FROM cohort->'selection'
   OR row_value.value->'policy' IS DISTINCT FROM prediction.content->'policy'
   OR row_value.value->'model_rows' IS DISTINCT FROM raw->'triggers'
   OR NOT coalesce(row_value.value->>'content_hash' ~ '^[0-9a-f]{64}$',false)
  THEN RAISE EXCEPTION 'frozen evaluation row lost original body or model denominator' USING ERRCODE='23514'; END IF;
 END LOOP;
 NEW.recorded_at:=clock_timestamp();
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_evaluation_page_guard BEFORE INSERT ON validation_evaluation_page
 FOR EACH ROW EXECUTE FUNCTION guard_validation_evaluation_page();

CREATE FUNCTION guard_validation_evaluation_scan() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE source validation_evaluation_source; counts jsonb; scan jsonb;
BEGIN
 SELECT * INTO STRICT source FROM validation_evaluation_source
  WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal FOR UPDATE;
 SELECT content->'original_counts' INTO STRICT counts FROM comparison_result WHERE job_id=source.comparison_job_id;
 scan:=NEW.content->'scan';
 IF (SELECT count(*) FROM validation_evaluation_page WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal)<>source.expected_pages
  OR coalesce((SELECT sum(sample_count) FROM validation_evaluation_page WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal),0)<>source.registered_samples
  OR NEW.content->>'version' IS DISTINCT FROM 'm4-validation-frozen-input-scan-v1'
  OR NEW.content->'identity' IS DISTINCT FROM source.identity
  OR NEW.content->>'content_hash' IS DISTINCT FROM NEW.content_hash
  OR scan->>'source_hash' IS DISTINCT FROM source.identity->>'source_hash'
  OR scan->'original_counts' IS DISTINCT FROM counts
  OR (scan->>'pages')::int IS DISTINCT FROM source.expected_pages
  OR (scan->>'model_rows')::int IS DISTINCT FROM source.registered_samples*7
  OR (scan->>'components')::int IS DISTINCT FROM source.registered_samples*8
  OR NOT coalesce(scan->>'page_chain_hash' ~ '^[0-9a-f]{64}$',false)
 THEN RAISE EXCEPTION 'frozen evaluation complete scan lacks original full population' USING ERRCODE='23514'; END IF;
 NEW.recorded_at:=clock_timestamp();
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_evaluation_scan_guard BEFORE INSERT ON validation_evaluation_scan
 FOR EACH ROW EXECUTE FUNCTION guard_validation_evaluation_scan();
