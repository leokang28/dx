-- Additive complete Calibration bodies and original page references.
-- Existing structural receipts remain unchanged unless their source explicitly opts in.
-- SQL protects stored shape, counts and relations; application replay verifies canonical hashes and fitting.
-- Explicit opt-in preserves old structural receipts without inventing typed calibrations.
CREATE TABLE validation_calibration_source (
 job_id uuid NOT NULL,
 source_ordinal integer NOT NULL,
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,source_ordinal),
 FOREIGN KEY(job_id,source_ordinal)
  REFERENCES validation_evaluation_scan_publication(job_id,source_ordinal),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation)
);

-- The two keys support original source/component reads and original unit retries/order.
-- Full counts, exact score groups, integer block ratios and support reasons stay in content.
CREATE TABLE validation_calibration (
 job_id uuid NOT NULL,
 source_ordinal integer NOT NULL,
 component text NOT NULL CHECK(component IN ('b0_historical','b0_random','b1','b2','b3','b4','b5','b6')),
 unit_ordinal integer NOT NULL,
 unit_hash text NOT NULL,
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 registered_samples integer NOT NULL CHECK(registered_samples BETWEEN 0 AND 65536),
 expected_pages integer NOT NULL CHECK(expected_pages=(registered_samples+127)/128),
 fit_status text NOT NULL CHECK(fit_status IN ('fitted','no_eligible_samples','positive_only','negative_only','not_applicable')),
 support_status text NOT NULL CHECK(support_status IN ('supported','insufficient','not_applicable')),
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,source_ordinal,component),
 UNIQUE(job_id,unit_ordinal),
 FOREIGN KEY(job_id,source_ordinal)
  REFERENCES validation_calibration_source(job_id,source_ordinal),
 FOREIGN KEY(job_id,unit_ordinal,unit_hash)
  REFERENCES validation_statistics_unit(job_id,ordinal,content_hash),
 FOREIGN KEY(job_id,unit_ordinal)
  REFERENCES validation_statistics_receipt(job_id,ordinal) DEFERRABLE INITIALLY DEFERRED,
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation)
);

-- Page generation/time describe the original published page, not a later calibration owner.
-- The primary key supplies deterministic original-page ordering without a second index.
CREATE TABLE validation_calibration_page (
 job_id uuid NOT NULL,
 source_ordinal integer NOT NULL,
 component text NOT NULL,
 page_ordinal integer NOT NULL CHECK(page_ordinal BETWEEN 0 AND 511),
 unit_ordinal integer NOT NULL,
 unit_hash text NOT NULL,
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 generation bigint NOT NULL,
 recorded_at timestamptz NOT NULL,
 PRIMARY KEY(job_id,source_ordinal,component,page_ordinal),
 FOREIGN KEY(job_id,source_ordinal,component)
  REFERENCES validation_calibration(job_id,source_ordinal,component),
 FOREIGN KEY(job_id,source_ordinal,page_ordinal)
  REFERENCES validation_evaluation_page_publication(job_id,source_ordinal,page_ordinal),
 FOREIGN KEY(job_id,unit_ordinal,unit_hash)
  REFERENCES validation_statistics_unit(job_id,ordinal,content_hash),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation)
);

CREATE TRIGGER validation_calibration_source_immutable
 BEFORE UPDATE OR DELETE ON validation_calibration_source
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER validation_calibration_immutable
 BEFORE UPDATE OR DELETE ON validation_calibration
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER validation_calibration_page_immutable
 BEFORE UPDATE OR DELETE ON validation_calibration_page
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

-- Storage shape/count checks. The application owns fitting and canonical hash replay.
-- These functions never infer physical provenance or publication qualification.
CREATE FUNCTION validation_calibration_keys(v jsonb, keys text[]) RETURNS boolean
 LANGUAGE sql IMMUTABLE AS $$
 SELECT CASE WHEN jsonb_typeof(v)='object' THEN
  v ?& keys AND (SELECT count(*) FROM jsonb_object_keys(v))=cardinality(keys)
 ELSE false END;
$$;
CREATE FUNCTION validation_calibration_count(v jsonb) RETURNS boolean
 LANGUAGE sql IMMUTABLE AS $$
 SELECT CASE WHEN jsonb_typeof(v)='number' AND v::text ~ '^(0|[1-9][0-9]{0,4})$'
  THEN v::text::integer<=65536 ELSE false END;
$$;

CREATE FUNCTION check_validation_calibration_numeric(fit jsonb) RETURNS void LANGUAGE plpgsql AS $$
DECLARE policy jsonb; direction text; expected_status text; g jsonb; b jsonb;
 n bigint; pos bigint; neg bigint; samples bigint:=0; positives bigint:=0;
 original numeric; oriented numeric; previous_score numeric; previous_samples bigint:=1; previous_positive bigint:=0;
 i integer:=0; bi integer:=0; bs bigint:=0; bp bigint:=0; group_count integer; block_count integer; field text;
BEGIN
 IF NOT validation_calibration_keys(fit,ARRAY['version','calibration_policy','original_policy','direction','status',
    'eligible_samples','positive_samples','negative_samples','input_hash','groups','blocks','content_hash'])
  OR fit->>'version' IS DISTINCT FROM 'm4-validation-pav-numeric-v1'
  OR fit->>'calibration_policy' IS DISTINCT FROM 'equal_score_weighted_pav_left_step_v1'
  OR NOT validation_calibration_count(fit->'eligible_samples')
  OR NOT validation_calibration_count(fit->'positive_samples')
  OR NOT validation_calibration_count(fit->'negative_samples')
  OR NOT coalesce(fit->>'input_hash' ~ '^[0-9a-f]{64}$',false)
  OR NOT coalesce(fit->>'content_hash' ~ '^[0-9a-f]{64}$',false)
  OR jsonb_typeof(fit->'groups') IS DISTINCT FROM 'array'
  OR jsonb_typeof(fit->'blocks') IS DISTINCT FROM 'array'
 THEN RAISE EXCEPTION 'calibration numeric body is incomplete' USING ERRCODE='23514'; END IF;
 policy:=fit->'original_policy';
 IF NOT validation_calibration_keys(policy,ARRAY['version','rules_hash','target','score_threshold','outcome_event','content_hash'])
  OR policy->>'version' IS DISTINCT FROM 'm4-baseline-trigger-v1'
  OR NOT coalesce(policy->>'rules_hash' ~ '^[0-9a-f]{64}$',false)
  OR NOT coalesce(policy->>'content_hash' ~ '^[0-9a-f]{64}$',false)
 THEN RAISE EXCEPTION 'calibration original policy is incomplete' USING ERRCODE='23514'; END IF;
 IF policy#>>'{target,response,kind}'='binary' AND policy->'outcome_event'='null'::jsonb THEN
  direction:='higher_positive';
 ELSIF policy#>>'{target,response,kind}'='continuous' THEN
  IF policy->'outcome_event'='null'::jsonb THEN direction:=NULL;
  ELSIF policy#>>'{outcome_event,comparison}' IN ('gt','ge') THEN direction:='higher_positive';
  ELSIF policy#>>'{outcome_event,comparison}' IN ('lt','le') THEN direction:='lower_positive';
  ELSE RAISE EXCEPTION 'calibration original event is invalid' USING ERRCODE='23514'; END IF;
 ELSE RAISE EXCEPTION 'calibration original response is invalid' USING ERRCODE='23514'; END IF;
 n:=(fit->>'eligible_samples')::bigint; pos:=(fit->>'positive_samples')::bigint; neg:=(fit->>'negative_samples')::bigint;
 group_count:=jsonb_array_length(fit->'groups'); block_count:=jsonb_array_length(fit->'blocks');
 expected_status:=CASE WHEN direction IS NULL THEN 'not_applicable' WHEN n=0 THEN 'no_eligible_samples'
  WHEN pos=0 THEN 'negative_only' WHEN neg=0 THEN 'positive_only' ELSE 'fitted' END;
 IF fit->'direction' IS DISTINCT FROM coalesce(to_jsonb(direction),'null'::jsonb)
  OR fit->>'status' IS DISTINCT FROM expected_status OR pos+neg<>n OR group_count>n
  OR (n=0)<>(group_count=0) OR (direction IS NULL AND n<>0)
  OR (expected_status='fitted' AND (block_count=0 OR block_count>group_count))
  OR (expected_status<>'fitted' AND block_count<>0)
 THEN RAISE EXCEPTION 'calibration status or class counts disagree' USING ERRCODE='23514'; END IF;
 -- One ordered traversal: no block repeatedly scans the complete group array.
 FOR g IN SELECT value FROM jsonb_array_elements(fit->'groups') LOOP
  IF NOT validation_calibration_keys(g,ARRAY['original_score','oriented_score','samples','positive'])
   OR NOT validation_calibration_count(g->'samples') OR NOT validation_calibration_count(g->'positive')
   OR (g->>'samples')::bigint=0 OR (g->>'positive')::bigint>(g->>'samples')::bigint
  THEN RAISE EXCEPTION 'calibration score group counts invalid' USING ERRCODE='23514'; END IF;
  FOREACH field IN ARRAY ARRAY['original_score','oriented_score'] LOOP
   IF jsonb_typeof(g->field) IS DISTINCT FROM 'string'
    OR NOT coalesce(g->>field ~ '^-?[0-9]{1,29}(\.[0-9]{1,28})?$',false)
    OR abs(replace(g->>field,'.','')::numeric)>79228162514264337593543950335
   THEN RAISE EXCEPTION 'calibration score must retain exact decimal representation' USING ERRCODE='23514'; END IF;
  END LOOP;
  original:=(g->>'original_score')::numeric; oriented:=(g->>'oriented_score')::numeric;
  IF oriented<>(CASE WHEN direction='lower_positive' THEN -original ELSE original END)
   OR (previous_score IS NOT NULL AND oriented<=previous_score)
  THEN RAISE EXCEPTION 'calibration original score order or direction changed' USING ERRCODE='23514'; END IF;
  previous_score:=oriented; samples:=samples+(g->>'samples')::bigint; positives:=positives+(g->>'positive')::bigint;
  IF expected_status='fitted' THEN
   IF bs=0 THEN
    b:=fit->'blocks'->bi;
    IF NOT validation_calibration_keys(b,ARRAY['first_group','through_group','samples','positive'])
     OR NOT validation_calibration_count(b->'first_group') OR NOT validation_calibration_count(b->'through_group')
     OR NOT validation_calibration_count(b->'samples') OR NOT validation_calibration_count(b->'positive')
     OR (b->>'first_group')::int<>i OR (b->>'through_group')::int<=i OR (b->>'through_group')::int>group_count
    THEN RAISE EXCEPTION 'calibration blocks must partition the complete original groups' USING ERRCODE='23514'; END IF;
   END IF;
   bs:=bs+(g->>'samples')::bigint; bp:=bp+(g->>'positive')::bigint;
   IF i+1=(b->>'through_group')::int THEN
    IF bs<>(b->>'samples')::bigint OR bp<>(b->>'positive')::bigint
     OR previous_positive*bs>bp*previous_samples
    THEN RAISE EXCEPTION 'calibration block counts or exact ratios disagree' USING ERRCODE='23514'; END IF;
    previous_samples:=bs; previous_positive:=bp; bs:=0; bp:=0; bi:=bi+1;
   END IF;
  END IF;
  i:=i+1;
 END LOOP;
 IF samples<>n OR positives<>pos OR (expected_status='fitted' AND (bs<>0 OR bi<>block_count))
 THEN RAISE EXCEPTION 'calibration groups or blocks lost original counts' USING ERRCODE='23514'; END IF;
END; $$;

CREATE FUNCTION check_validation_calibration_counts(cal jsonb, captured jsonb, thresholds jsonb, registered integer)
 RETURNS void LANGUAGE plpgsql AS $$
DECLARE fit jsonb:=cal#>'{fitting,numeric}'; purposes jsonb:=cal->'purposes'; assessment jsonb:=captured#>'{rule,assessment}';
 counts jsonb; g record; v record; k text; total bigint:=0; group_total bigint:=0; group_positive bigint:=0;
 groups integer:=0; shortfalls jsonb:='[]'::jsonb; status text; actual bigint; minimum bigint;
 dimensions text[]:=ARRAY['samples','combined_groups','positive_samples','negative_samples'];
 fields text[]:=ARRAY['minimum_samples','minimum_groups','minimum_positive_samples','minimum_negative_samples']; i integer;
BEGIN
 PERFORM check_validation_calibration_numeric(fit);
 IF NOT validation_calibration_keys(purposes,ARRAY['train_diagnostic','tune_diagnostic','calibration_fit','test_evaluation','outside_registered_intervals'])
  OR purposes IS DISTINCT FROM captured->'purposes'
  OR NOT validation_calibration_keys(cal->'fitting',ARRAY['input_hash','combined_groups','numeric'])
  OR jsonb_typeof(cal#>'{fitting,combined_groups}') IS DISTINCT FROM 'object'
 THEN RAISE EXCEPTION 'calibration must retain all five purposes and dependency groups' USING ERRCODE='23514'; END IF;
 FOR counts IN SELECT value FROM jsonb_each(purposes) LOOP
  IF NOT validation_calibration_keys(counts,ARRAY['registered','population','population_known_labels','population_unknown_labels',
    'known_labels','unknown_labels','prediction_inputs','eligible_labels','predictions','missing_predictions',
    'eligible_labels_without_prediction','eligible_responses','eligible_events','triggered','not_triggered','unknown_trigger',
    'eligible_triggered_responses','eligible_nontriggered_responses'])
  THEN RAISE EXCEPTION 'calibration purpose counts are incomplete' USING ERRCODE='23514'; END IF;
  FOR v IN SELECT * FROM jsonb_each(counts) LOOP
   IF NOT validation_calibration_count(v.value) OR v.value::text::bigint>(counts->>'registered')::bigint
   THEN RAISE EXCEPTION 'calibration purpose counts outside original population' USING ERRCODE='23514'; END IF;
  END LOOP;
  IF (counts->>'known_labels')::bigint+(counts->>'unknown_labels')::bigint<>(counts->>'registered')::bigint
   OR (counts->>'population_known_labels')::bigint+(counts->>'population_unknown_labels')::bigint<>(counts->>'population')::bigint
   OR (counts->>'population_known_labels')::bigint>(counts->>'known_labels')::bigint
   OR (counts->>'population_unknown_labels')::bigint>(counts->>'unknown_labels')::bigint
   OR (counts->>'predictions')::bigint+(counts->>'missing_predictions')::bigint<>(counts->>'registered')::bigint
   OR (counts->>'triggered')::bigint+(counts->>'not_triggered')::bigint+(counts->>'unknown_trigger')::bigint<>(counts->>'registered')::bigint
   OR (counts->>'eligible_responses')::bigint+(counts->>'eligible_labels_without_prediction')::bigint<>(counts->>'eligible_labels')::bigint
   OR (counts->>'eligible_events')::bigint>(counts->>'eligible_responses')::bigint
   OR (counts->>'eligible_responses')::bigint>(counts->>'predictions')::bigint
   OR (counts->>'eligible_labels')::bigint>(counts->>'known_labels')::bigint
   OR (counts->>'eligible_triggered_responses')::bigint>(counts->>'triggered')::bigint
   OR (counts->>'eligible_nontriggered_responses')::bigint>(counts->>'not_triggered')::bigint
   OR (counts->>'eligible_triggered_responses')::bigint+(counts->>'eligible_nontriggered_responses')::bigint>(counts->>'eligible_responses')::bigint
  THEN RAISE EXCEPTION 'calibration purpose denominators disagree' USING ERRCODE='23514'; END IF;
  total:=total+(counts->>'registered')::bigint;
 END LOOP;
 IF total<>registered OR purposes#>'{calibration_fit,eligible_events}' IS DISTINCT FROM fit->'eligible_samples'
 THEN RAISE EXCEPTION 'calibration fitting count is not the original Calibration subset' USING ERRCODE='23514'; END IF;
 FOR g IN SELECT * FROM jsonb_each(cal#>'{fitting,combined_groups}') LOOP
  IF length(g.key)=0 OR length(g.key)>4096 OR NOT validation_calibration_keys(g.value,ARRAY['samples','positive'])
   OR NOT validation_calibration_count(g.value->'samples') OR NOT validation_calibration_count(g.value->'positive')
   OR (g.value->>'samples')::bigint=0 OR (g.value->>'positive')::bigint>(g.value->>'samples')::bigint
  THEN RAISE EXCEPTION 'calibration dependency group counts invalid' USING ERRCODE='23514'; END IF;
  groups:=groups+1; group_total:=group_total+(g.value->>'samples')::bigint;
  group_positive:=group_positive+(g.value->>'positive')::bigint;
 END LOOP;
 IF group_total<>(fit->>'eligible_samples')::bigint OR group_positive<>(fit->>'positive_samples')::bigint
  OR NOT validation_calibration_keys(assessment,ARRAY['status','fit_status','thresholds','eligible_samples','combined_groups','positive_samples','negative_samples','shortfalls'])
  OR assessment->'thresholds' IS DISTINCT FROM thresholds
  OR assessment->'fit_status' IS DISTINCT FROM fit->'status'
  OR assessment->'eligible_samples' IS DISTINCT FROM fit->'eligible_samples'
  OR assessment->'positive_samples' IS DISTINCT FROM fit->'positive_samples'
  OR assessment->'negative_samples' IS DISTINCT FROM fit->'negative_samples'
  OR assessment->'combined_groups' IS DISTINCT FROM to_jsonb(groups)
 THEN RAISE EXCEPTION 'calibration support changed original groups, classes or thresholds' USING ERRCODE='23514'; END IF;
 IF fit->>'status'='not_applicable' THEN status:='not_applicable';
 ELSE
  FOR i IN 1..4 LOOP
   actual:=CASE i WHEN 1 THEN (fit->>'eligible_samples')::bigint WHEN 2 THEN groups
    WHEN 3 THEN (fit->>'positive_samples')::bigint ELSE (fit->>'negative_samples')::bigint END;
   minimum:=(thresholds->>fields[i])::bigint;
   IF minimum IS NULL THEN RAISE EXCEPTION 'calibration support threshold missing' USING ERRCODE='23514'; END IF;
   IF actual<minimum THEN shortfalls:=shortfalls||jsonb_build_array(jsonb_build_object('dimension',dimensions[i],'actual',actual,'minimum',minimum)); END IF;
  END LOOP;
  status:=CASE WHEN fit->>'status'='fitted' AND shortfalls='[]'::jsonb THEN 'supported' ELSE 'insufficient' END;
 END IF;
 IF assessment->'shortfalls' IS DISTINCT FROM shortfalls OR assessment->>'status' IS DISTINCT FROM status
 THEN RAISE EXCEPTION 'calibration support must preserve every original shortfall' USING ERRCODE='23514'; END IF;
END; $$;

CREATE FUNCTION guard_validation_calibration_source() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE scan validation_evaluation_scan_publication;
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT scan FROM validation_evaluation_scan_publication WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal;
 NEW.recorded_at:=clock_timestamp();
 IF NEW.generation<scan.generation OR NEW.recorded_at<scan.recorded_at
 THEN RAISE EXCEPTION 'calibration source must follow original complete scan' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_calibration_source_guard BEFORE INSERT ON validation_calibration_source
 FOR EACH ROW EXECUTE FUNCTION guard_validation_calibration_source();

CREATE FUNCTION guard_validation_calibration() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE source validation_evaluation_source; anchor validation_calibration_source;
 publication validation_evaluation_publication_source; scan validation_evaluation_scan_publication;
 plan validation_statistics_plan; unit validation_statistics_unit; comparison comparison_intent;
 b jsonb:=NEW.content; input jsonb:=b->'input'; cal jsonb:=b->'calibration'; captured jsonb:=b->'captured';
 fit jsonb:=cal#>'{fitting,numeric}'; rule jsonb:=captured->'rule'; policy jsonb:=fit->'original_policy';
 original_scan jsonb; original_models text; thresholds jsonb; v text;
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT source FROM validation_evaluation_source WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal;
 SELECT * INTO STRICT anchor FROM validation_calibration_source WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal;
 SELECT * INTO STRICT publication FROM validation_evaluation_publication_source WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal;
 SELECT * INTO STRICT scan FROM validation_evaluation_scan_publication WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal;
 SELECT * INTO STRICT plan FROM validation_statistics_plan WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT unit FROM validation_statistics_unit WHERE job_id=NEW.job_id AND ordinal=NEW.unit_ordinal;
 SELECT * INTO STRICT comparison FROM comparison_intent WHERE job_id=source.comparison_job_id;
 SELECT content->'scan' INTO STRICT original_scan FROM validation_evaluation_scan WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal;
 SELECT content#>>'{source,model_set_hash}' INTO STRICT original_models FROM validation_statistics_source WHERE job_id=NEW.job_id AND ordinal=NEW.source_ordinal;
 SELECT payload#>'{release,calibration}' INTO STRICT thresholds FROM validation_intent WHERE job_id=NEW.job_id;
 NEW.recorded_at:=clock_timestamp();
 IF NEW.generation<greatest(anchor.generation,scan.generation) OR NEW.recorded_at<greatest(anchor.recorded_at,scan.recorded_at)
  OR NEW.registered_samples<>source.registered_samples OR NEW.expected_pages<>source.expected_pages
  OR NEW.unit_hash IS DISTINCT FROM unit.content_hash
  OR unit.content->'work' IS DISTINCT FROM jsonb_build_object('kind','calibration','source_index',NEW.source_ordinal,'component',NEW.component)
  OR NOT validation_calibration_keys(b,ARRAY['version','protocol_id','source_index','statistics_hash','plan_hash','unit_ordinal','unit_hash','input','calibration','captured','content_hash'])
  OR b->>'version' IS DISTINCT FROM 'm4-validation-calibration-preparation-v1'
  OR b->>'content_hash' IS DISTINCT FROM NEW.content_hash
  OR b->'protocol_id' IS DISTINCT FROM to_jsonb(NEW.job_id)
  OR b->'source_index' IS DISTINCT FROM to_jsonb(NEW.source_ordinal)
  OR b->>'statistics_hash' IS DISTINCT FROM plan.content_hash OR b->>'plan_hash' IS DISTINCT FROM plan.plan_hash
  OR b->'unit_ordinal' IS DISTINCT FROM to_jsonb(NEW.unit_ordinal) OR b->>'unit_hash' IS DISTINCT FROM unit.content_hash
 THEN RAISE EXCEPTION 'calibration body differs from original source or fixed unit' USING ERRCODE='23514'; END IF;
 IF NOT validation_calibration_keys(input,ARRAY['identity','comparison','source_recorded_at','pages','scan_hash','scan_generation','scan_recorded_at'])
  OR input->'identity' IS DISTINCT FROM source.identity OR input->'comparison' IS DISTINCT FROM source.comparison_context
  OR (input->>'source_recorded_at')::timestamptz IS DISTINCT FROM publication.recorded_at
  OR input->>'scan_hash' IS DISTINCT FROM scan.content_hash
  OR input->'scan_generation' IS DISTINCT FROM to_jsonb(scan.generation)
  OR (input->>'scan_recorded_at')::timestamptz IS DISTINCT FROM scan.recorded_at
  OR jsonb_typeof(input->'pages') IS DISTINCT FROM 'array' OR jsonb_array_length(input->'pages') IS DISTINCT FROM source.expected_pages
  OR NOT validation_calibration_keys(cal,ARRAY['version','scan','original_models_hash','track','component','purposes','fitting','content_hash'])
  OR cal->>'version' IS DISTINCT FROM 'm4-validation-calibration-population-v1'
  OR cal->'scan' IS DISTINCT FROM original_scan OR cal->>'original_models_hash' IS DISTINCT FROM original_models
  OR cal->'track' IS DISTINCT FROM comparison.header#>'{original,configuration,track}'
  OR cal->>'component' IS DISTINCT FROM NEW.component OR fit->>'status' IS DISTINCT FROM NEW.fit_status
 THEN RAISE EXCEPTION 'calibration lost original full input, scan or model identity' USING ERRCODE='23514'; END IF;
 IF NOT validation_calibration_keys(captured,ARRAY['version','scan','original_models_hash','track','component','rule','calibration_hash',
    'calibration_input_hash','mapping_hash','purposes','score_groups','pav_blocks','content_hash'])
  OR captured->>'version' IS DISTINCT FROM 'm4-validation-captured-calibration-v2'
  OR captured->'scan' IS DISTINCT FROM original_scan OR captured->>'original_models_hash' IS DISTINCT FROM original_models
  OR captured->'track' IS DISTINCT FROM cal->'track' OR captured->'component' IS DISTINCT FROM cal->'component'
  OR captured->'calibration_hash' IS DISTINCT FROM cal->'content_hash'
  OR captured->'calibration_input_hash' IS DISTINCT FROM cal#>'{fitting,input_hash}'
  OR captured->'score_groups' IS DISTINCT FROM to_jsonb(jsonb_array_length(fit->'groups'))
  OR captured->'pav_blocks' IS DISTINCT FROM to_jsonb(jsonb_array_length(fit->'blocks'))
  OR NOT validation_calibration_keys(rule,ARRAY['version','policy','numeric_fit_hash','assessment','content_hash'])
  OR rule->>'version' IS DISTINCT FROM 'm4-validation-calibration-rule-v1'
  OR rule->'policy' IS DISTINCT FROM policy OR rule->'numeric_fit_hash' IS DISTINCT FROM fit->'content_hash'
  OR rule#>>'{assessment,status}' IS DISTINCT FROM NEW.support_status
  OR policy->>'rules_hash' IS DISTINCT FROM source.comparison_context->>'rule_hash'
  OR policy->'target' IS DISTINCT FROM comparison.header#>'{original,configuration,target}'
  OR policy->'score_threshold' IS DISTINCT FROM comparison.payload->'score_threshold'
  OR policy->'outcome_event' IS DISTINCT FROM comparison.payload->'outcome_event'
 THEN RAISE EXCEPTION 'calibration captured rule differs from complete original fit' USING ERRCODE='23514'; END IF;
 FOREACH v IN ARRAY ARRAY[cal->>'content_hash',cal#>>'{fitting,input_hash}',captured->>'content_hash',captured->>'mapping_hash',rule->>'content_hash'] LOOP
  IF NOT coalesce(v ~ '^[0-9a-f]{64}$',false) THEN RAISE EXCEPTION 'calibration complete roots required' USING ERRCODE='23514'; END IF;
 END LOOP;
 PERFORM check_validation_calibration_counts(cal,captured,thresholds,source.registered_samples);
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_calibration_guard BEFORE INSERT ON validation_calibration
 FOR EACH ROW EXECUTE FUNCTION guard_validation_calibration();

-- Scalar reads avoid detoasting the full fit once for every original page reference.
CREATE FUNCTION guard_validation_calibration_page() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE parent record; page validation_evaluation_page_publication;
BEGIN
 SELECT generation,owner_token,expected_pages INTO STRICT parent FROM validation_calibration
  WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal AND component=NEW.component;
 PERFORM validation_statistics_owner(NEW.job_id,parent.generation,parent.owner_token);
 SELECT * INTO STRICT page FROM validation_evaluation_page_publication
  WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal AND page_ordinal=NEW.page_ordinal;
 IF NEW.page_ordinal>=parent.expected_pages OR NEW.unit_ordinal<>page.unit_ordinal OR NEW.unit_hash<>page.unit_hash
  OR NEW.content_hash<>page.content_hash OR NEW.generation<>page.generation OR NEW.recorded_at<>page.recorded_at
 THEN RAISE EXCEPTION 'calibration reference changed original page identity or first clock' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_calibration_page_guard BEFORE INSERT ON validation_calibration_page
 FOR EACH ROW EXECUTE FUNCTION guard_validation_calibration_page();

CREATE FUNCTION check_validation_calibration_receipt(selected_job uuid, selected_ordinal integer)
 RETURNS void LANGUAGE plpgsql AS $$
DECLARE unit validation_statistics_unit; receipt validation_statistics_receipt; body record; source_index integer;
BEGIN
 SELECT * INTO STRICT unit FROM validation_statistics_unit WHERE job_id=selected_job AND ordinal=selected_ordinal;
 IF unit.content#>>'{work,kind}' IS DISTINCT FROM 'calibration' THEN RETURN; END IF;
 source_index:=(unit.content#>>'{work,source_index}')::integer;
 IF NOT EXISTS(SELECT 1 FROM validation_calibration_source WHERE job_id=selected_job AND source_ordinal=source_index) THEN RETURN; END IF;
 SELECT * INTO receipt FROM validation_statistics_receipt WHERE job_id=selected_job AND ordinal=selected_ordinal;
 SELECT source_ordinal,component,unit_hash,content_hash,canonical_bytes,generation,owner_token,recorded_at INTO body
  FROM validation_calibration WHERE job_id=selected_job AND unit_ordinal=selected_ordinal;
 IF receipt.job_id IS NULL OR body.source_ordinal IS NULL OR body.source_ordinal<>source_index
  OR body.component IS DISTINCT FROM unit.content#>>'{work,component}' OR body.unit_hash<>receipt.unit_hash
  OR body.content_hash<>receipt.result_hash OR body.generation<>receipt.generation OR body.owner_token<>receipt.owner_token
  OR receipt.committed_at<body.recorded_at OR receipt.workspace_peak_bytes<body.canonical_bytes
 THEN RAISE EXCEPTION 'calibration complete body and original receipt must commit together' USING ERRCODE='23514'; END IF;
END; $$;
CREATE FUNCTION check_validation_calibration_source() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE r record;
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 FOR r IN SELECT receipt.ordinal FROM validation_statistics_receipt receipt JOIN validation_statistics_unit u USING(job_id,ordinal)
  WHERE receipt.job_id=NEW.job_id AND u.content#>>'{work,kind}'='calibration'
   AND (u.content#>>'{work,source_index}')::integer=NEW.source_ordinal
 LOOP PERFORM check_validation_calibration_receipt(NEW.job_id,r.ordinal); END LOOP;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_calibration_source_complete AFTER INSERT ON validation_calibration_source
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_calibration_source();

CREATE FUNCTION check_validation_calibration_complete() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 PERFORM check_validation_calibration_receipt(NEW.job_id,NEW.unit_ordinal);
 IF NEW.expected_pages<>(SELECT count(*) FROM validation_calibration_page
   WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal AND component=NEW.component)
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content#>'{input,pages}') WITH ORDINALITY r(value,n)
    LEFT JOIN validation_calibration_page page ON page.job_id=NEW.job_id AND page.source_ordinal=NEW.source_ordinal
     AND page.component=NEW.component AND page.page_ordinal=r.n-1
   WHERE page.job_id IS NULL
    OR NOT validation_calibration_keys(r.value,ARRAY['page_ordinal','unit_ordinal','unit_hash','content_hash','generation','recorded_at'])
    OR r.value->'page_ordinal' IS DISTINCT FROM to_jsonb(page.page_ordinal)
    OR r.value->'unit_ordinal' IS DISTINCT FROM to_jsonb(page.unit_ordinal)
    OR r.value->>'unit_hash' IS DISTINCT FROM page.unit_hash OR r.value->>'content_hash' IS DISTINCT FROM page.content_hash
    OR r.value->'generation' IS DISTINCT FROM to_jsonb(page.generation)
    OR (r.value->>'recorded_at')::timestamptz IS DISTINCT FROM page.recorded_at)
 THEN RAISE EXCEPTION 'calibration must commit every complete original page reference' USING ERRCODE='23514'; END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_calibration_complete AFTER INSERT ON validation_calibration
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_calibration_complete();

CREATE FUNCTION check_validation_calibration_receipt_insert() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 PERFORM check_validation_calibration_receipt(NEW.job_id,NEW.ordinal);
 IF EXISTS(SELECT 1 FROM validation_calibration_source WHERE job_id=NEW.job_id) THEN
  PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_calibration_receipt_complete AFTER INSERT ON validation_statistics_receipt
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_calibration_receipt_insert();
