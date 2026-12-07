-- Additive complete planning facts and fine-step receipts. Existing stages and facts stay intact.
-- A receipt records an owned step; typed result/publication constraints are added with each writer.
CREATE TABLE validation_statistics_plan (
 job_id uuid PRIMARY KEY REFERENCES validation_intent(job_id),
 storage_version text NOT NULL CHECK(storage_version='m4-validation-statistics-storage-v1'),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 plan_hash text NOT NULL CHECK(plan_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 source_count integer NOT NULL CHECK(source_count BETWEEN 1 AND 16),
 unit_count integer NOT NULL CHECK(unit_count BETWEEN 1 AND 1022),
 coordination_units integer NOT NULL CHECK(coordination_units BETWEEN 2 AND 65),
 source_bytes bigint NOT NULL CHECK(source_bytes BETWEEN 0 AND 2147483648),
 reference_visits bigint NOT NULL CHECK(reference_visits BETWEEN 0 AND 268435456),
 workspace_peak_bytes integer NOT NULL CHECK(workspace_peak_bytes BETWEEN 1 AND 134217728),
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation),
 CHECK(coordination_units+unit_count<=1024),
 CHECK(workspace_peak_bytes>=canonical_bytes)
);
CREATE TRIGGER validation_statistics_plan_immutable BEFORE UPDATE OR DELETE ON validation_statistics_plan
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_statistics_source (
 job_id uuid NOT NULL REFERENCES validation_statistics_plan(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 15),
 stage_kind text NOT NULL DEFAULT 'source' CHECK(stage_kind='source'),
 outcome text NOT NULL CHECK(outcome IN ('published','failed')),
 source_job_id uuid NOT NULL REFERENCES m1_job(id),
 research_job_id uuid NOT NULL REFERENCES research_intent(job_id),
 comparison_job_id uuid REFERENCES comparison_intent(job_id),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 PRIMARY KEY(job_id,ordinal),
 FOREIGN KEY(job_id,ordinal,stage_kind) REFERENCES validation_stage(job_id,ordinal,kind),
 FOREIGN KEY(comparison_job_id,research_job_id) REFERENCES comparison_intent(job_id,original_job_id),
 CHECK((outcome='published' AND source_job_id=comparison_job_id) OR outcome='failed')
);
CREATE INDEX validation_statistics_source_job ON validation_statistics_source(source_job_id);
CREATE TRIGGER validation_statistics_source_immutable BEFORE UPDATE OR DELETE ON validation_statistics_source
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_statistics_unit (
 job_id uuid NOT NULL REFERENCES validation_statistics_plan(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 1021),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=16777216),
 PRIMARY KEY(job_id,ordinal),
 UNIQUE(job_id,ordinal,content_hash),
 UNIQUE(job_id,content_hash),
 CHECK((content->>'ordinal')::int IS NOT DISTINCT FROM ordinal),
 CHECK(content->>'content_hash' IS NOT DISTINCT FROM content_hash)
);
CREATE TRIGGER validation_statistics_unit_immutable BEFORE UPDATE OR DELETE ON validation_statistics_unit
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_statistics_receipt (
 job_id uuid NOT NULL,
 ordinal integer NOT NULL,
 unit_hash text NOT NULL,
 result_hash text NOT NULL CHECK(result_hash ~ '^[0-9a-f]{64}$'),
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 source_bytes bigint NOT NULL CHECK(source_bytes BETWEEN 0 AND 2147483648),
 reference_visits bigint NOT NULL CHECK(reference_visits BETWEEN 0 AND 268435456),
 workspace_peak_bytes integer NOT NULL CHECK(workspace_peak_bytes BETWEEN 1 AND 134217728),
 committed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,ordinal),
 FOREIGN KEY(job_id,ordinal,unit_hash) REFERENCES validation_statistics_unit(job_id,ordinal,content_hash),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation)
);
CREATE TRIGGER validation_statistics_receipt_immutable BEFORE UPDATE OR DELETE ON validation_statistics_receipt
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

-- Parent row lock serializes plan/receipt writers. No JSON declaration grants ownership.
CREATE FUNCTION validation_statistics_owner(selected_job uuid, selected_generation bigint, selected_owner uuid)
 RETURNS void LANGUAGE plpgsql AS $$
DECLARE j m1_job; sources integer; checked_at timestamptz;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job FOR UPDATE;
 SELECT expected_sources INTO STRICT sources FROM validation_intent WHERE job_id=j.id;
 checked_at:=clock_timestamp();
 IF j.kind<>'research_validation' OR j.state<>'running' OR j.checkpoint<>sources
  OR j.total_units<>sources+1 OR j.generation IS DISTINCT FROM selected_generation
  OR j.owner_token IS DISTINCT FROM selected_owner OR j.lease_until<=checked_at OR j.deadline_at<=checked_at
  OR NOT EXISTS(SELECT 1 FROM m1_attempt WHERE job_id=j.id AND generation=selected_generation
      AND owner_token=selected_owner AND ended_at IS NULL AND started_at<=checked_at)
 THEN RAISE EXCEPTION 'statistics requires the live original parent statistics owner' USING ERRCODE='23514'; END IF;
END; $$;

CREATE FUNCTION guard_validation_statistics_plan() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE v validation_intent; b jsonb; p jsonb; inventory jsonb; catalog jsonb; strata jsonb;
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT v FROM validation_intent WHERE job_id=NEW.job_id;
 b:=NEW.content; p:=b->'plan'; inventory:=b->'inventory'; catalog:=b->'catalog'; strata:=b->'strata';
 IF (SELECT count(*) FROM jsonb_object_keys(b))<>5
  OR b->>'version' IS DISTINCT FROM NEW.storage_version
  OR inventory->>'version' IS DISTINCT FROM 'm4-validation-planning-inventory-v1'
  OR inventory->'parent' IS DISTINCT FROM v.parent_plan
  OR catalog->>'version' IS DISTINCT FROM 'm4-validation-product-catalog-v1'
  OR catalog->'request' IS DISTINCT FROM v.payload
  OR catalog->>'inventory_hash' IS DISTINCT FROM inventory->>'content_hash'
  OR strata->>'catalog_hash' IS DISTINCT FROM catalog->>'content_hash'
  OR strata->>'version' IS DISTINCT FROM 'm4-validation-strata-inventory-v1'
  OR p->>'version' IS DISTINCT FROM 'm4-validation-work-plan-v2'
  OR p->>'packet_version' IS DISTINCT FROM 'm4-validation-resampling-packet-v2'
  OR p->>'protocol_hash' IS DISTINCT FROM v.protocol_hash
  OR p->>'parent_hash' IS DISTINCT FROM v.plan_hash
  OR p->>'catalog_hash' IS DISTINCT FROM catalog->>'content_hash'
  OR p->>'strata_hash' IS DISTINCT FROM strata->>'content_hash'
  OR p->'dependency_graph_hash' IS DISTINCT FROM strata->'dependency_graph_hash'
  OR p->'failed_dependency_sources' IS DISTINCT FROM strata->'failed_dependency_sources'
  OR p->'failed_dependency_sources' IS DISTINCT FROM catalog#>'{contents,failed_dependency_sources}'
  OR p->>'content_hash' IS DISTINCT FROM NEW.plan_hash OR p->'retry' IS DISTINCT FROM v.payload->'retry'
  OR NEW.source_count<>v.expected_sources OR NEW.coordination_units<>v.coordination_units
  OR NEW.unit_count>v.statistics_capacity
  OR (p->>'coordination_units_upper_bound')::int IS DISTINCT FROM NEW.coordination_units
  OR (p->>'total_work_units_upper_bound')::int IS DISTINCT FROM NEW.coordination_units+NEW.unit_count
  OR jsonb_typeof(inventory->'sources') IS DISTINCT FROM 'array'
  OR jsonb_typeof(strata->'sources') IS DISTINCT FROM 'array'
  OR jsonb_typeof(p#>'{contents,units}') IS DISTINCT FROM 'array'
  OR jsonb_typeof(p#>'{contents,product_units}') IS DISTINCT FROM 'array'
  OR jsonb_typeof(catalog#>'{contents,products}') IS DISTINCT FROM 'array'
 THEN RAISE EXCEPTION 'statistics plan lost original protocol or complete planning identities' USING ERRCODE='23514'; END IF;
 IF jsonb_array_length(inventory->'sources')<>NEW.source_count
  OR jsonb_array_length(strata->'sources')<>NEW.source_count
  OR jsonb_array_length(p#>'{contents,units}')<>NEW.unit_count
  OR jsonb_array_length(p#>'{contents,product_units}')<>jsonb_array_length(catalog#>'{contents,products}')
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(strata->'sources') WITH ORDINALITY s(value,n)
      WHERE s.value->'outcome' IS DISTINCT FROM inventory->'sources'->(s.n-1)::int)
 THEN RAISE EXCEPTION 'statistics plan omitted original sources, units or products' USING ERRCODE='23514'; END IF;
 NEW.recorded_at:=clock_timestamp();
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_statistics_plan_guard BEFORE INSERT ON validation_statistics_plan
 FOR EACH ROW EXECUTE FUNCTION guard_validation_statistics_plan();

CREATE FUNCTION guard_validation_statistics_source() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE p validation_statistics_plan; stage validation_stage; v validation_intent;
 s jsonb; declared jsonb; selected jsonb; c comparison_intent; r research_intent;
 j m1_job; research_job m1_job; result comparison_result; receipt m1_committed_unit; expected_job jsonb; wanted jsonb;
BEGIN
 SELECT * INTO STRICT p FROM validation_statistics_plan WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT v FROM validation_intent WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT stage FROM validation_stage WHERE job_id=NEW.job_id AND ordinal=NEW.ordinal;
 s:=NEW.content->'source';
 IF NEW.ordinal>=p.source_count OR NEW.content IS DISTINCT FROM p.content#>'{inventory,sources}'->NEW.ordinal
  OR NEW.outcome IS DISTINCT FROM NEW.content->>'kind' OR NEW.content_hash IS DISTINCT FROM s->>'content_hash'
  OR s->>'scenario_id' IS DISTINCT FROM stage.scenario_id
  OR s->>'manifest_hash' IS DISTINCT FROM p.content#>>'{inventory,manifest_hash}'
 THEN RAISE EXCEPTION 'statistics source differs from complete original inventory' USING ERRCODE='23514'; END IF;
 SELECT value INTO STRICT declared FROM jsonb_array_elements(v.payload#>'{manifest,scenarios}')
  WHERE value->>'scenario_id'=stage.scenario_id;
 selected:=CASE declared#>>'{evaluation,kind}' WHEN 'model_version'
  THEN declared#>'{evaluation,alternative,source}' ELSE declared#>'{evaluation,source}' END;
 SELECT * INTO STRICT j FROM m1_job WHERE id=NEW.source_job_id;
 IF j.created_at>p.recorded_at THEN RAISE EXCEPTION 'statistics source registered after the plan' USING ERRCODE='23514'; END IF;
 SELECT * INTO STRICT r FROM research_intent WHERE job_id=NEW.research_job_id;
 SELECT * INTO STRICT research_job FROM m1_job WHERE id=r.job_id;
 IF NEW.comparison_job_id IS NOT NULL THEN
  SELECT * INTO STRICT c FROM comparison_intent WHERE job_id=NEW.comparison_job_id;
  IF c.original_job_id<>r.job_id OR j.id<>c.job_id
   THEN RAISE EXCEPTION 'statistics source changed original research relation' USING ERRCODE='23514'; END IF;
 ELSE
  IF NEW.outcome<>'failed' OR j.id<>r.job_id OR s->>'kind' IS DISTINCT FROM 'research'
   THEN RAISE EXCEPTION 'only a failed original research has no comparison' USING ERRCODE='23514'; END IF;
 END IF;
 IF stage.source_mode='registered_run' THEN
  IF selected->'research' IS DISTINCT FROM r.payload
   OR selected->>'research_build_fingerprint' IS DISTINCT FROM research_job.build_fingerprint
   OR NOT EXISTS(SELECT 1 FROM validation_child_reservation WHERE job_id=NEW.job_id AND source_ordinal=NEW.ordinal
       AND kind=j.kind AND intent_key=j.intent_key AND build_fingerprint=j.build_fingerprint)
  THEN RAISE EXCEPTION 'statistics source is not the declared original child' USING ERRCODE='23514'; END IF;
  IF NEW.comparison_job_id IS NOT NULL THEN
   wanted:=jsonb_build_object('intent_key',j.intent_key,'score_threshold',c.payload->'score_threshold',
    'outcome_event',c.payload->'outcome_event','rules',c.payload->'rules','retry',j.retry);
   IF selected->'comparison' IS DISTINCT FROM wanted
    OR selected->>'comparison_build_fingerprint' IS DISTINCT FROM j.build_fingerprint
    THEN RAISE EXCEPTION 'statistics source changed the original comparison template' USING ERRCODE='23514'; END IF;
  END IF;
 ELSE
  IF NEW.outcome<>'published' OR NEW.comparison_job_id IS DISTINCT FROM stage.referenced_comparison_id
   OR s->'comparison' IS DISTINCT FROM selected->'comparison'
   THEN RAISE EXCEPTION 'statistics review changed its fixed original publication' USING ERRCODE='23514'; END IF;
 END IF;
 IF NEW.outcome='failed' THEN
  expected_job:=jsonb_build_object('id',j.id,'kind',j.kind,'manifest_id',j.manifest_id,'state',j.state,
   'checkpoint',j.checkpoint,'total_units',j.total_units,'generation',j.generation,'attempt_count',j.attempt_count,
   'retry',j.retry,'build_fingerprint',j.build_fingerprint,'last_error',j.last_error);
  IF s->>'version' IS DISTINCT FROM 'm4-validation-planning-failure-v1' OR j.state NOT IN ('failed','cancelled')
   OR (s->'job')-'deadline_at' IS DISTINCT FROM expected_job
   OR (s#>>'{job,deadline_at}')::timestamptz IS DISTINCT FROM j.deadline_at
   OR (s->>'registered_at')::timestamptz IS DISTINCT FROM j.created_at
   OR s->>'registration_root' IS DISTINCT FROM (CASE WHEN c.job_id IS NULL THEN r.input_hash ELSE c.header_hash END)
   OR (c.job_id IS NULL AND (s->'original' IS DISTINCT FROM 'null'::jsonb OR s->>'kind' IS DISTINCT FROM 'research'))
   OR (c.job_id IS NOT NULL AND (s->'original' IS DISTINCT FROM c.payload->'original' OR s->>'kind' IS DISTINCT FROM 'comparison'))
  THEN RAISE EXCEPTION 'statistics failure lost the actual original terminal fact' USING ERRCODE='23514'; END IF;
 ELSE
  SELECT * INTO STRICT result FROM comparison_result WHERE job_id=c.job_id;
  SELECT * INTO STRICT receipt FROM m1_committed_unit WHERE job_id=c.job_id AND ordinal=result.ordinal;
  IF s->>'version' IS DISTINCT FROM 'm4-validation-planning-source-v1' OR j.state<>'succeeded'
   OR (s#>>'{comparison,job_id}')::uuid IS DISTINCT FROM c.job_id
   OR (s#>>'{comparison,registered_at}')::timestamptz IS DISTINCT FROM j.created_at
   OR s#>>'{comparison,build_fingerprint}' IS DISTINCT FROM j.build_fingerprint
   OR s#>>'{comparison,business_hash}' IS DISTINCT FROM c.business_hash
   OR s#>>'{comparison,header_hash}' IS DISTINCT FROM c.header_hash
   OR (s#>>'{comparison,through_units}')::int IS DISTINCT FROM result.ordinal+1
   OR (s#>>'{comparison,read_as_of}')::timestamptz IS NULL
   OR (SELECT count(*) FROM jsonb_object_keys(s->'comparison'))<>9
   OR receipt.generation<>result.generation OR receipt.committed_at<result.committed_at
   OR (s#>>'{comparison,read_as_of}')::timestamptz<greatest(j.created_at,result.committed_at,receipt.committed_at)
   OR (s#>>'{comparison,read_as_of}')::timestamptz>p.recorded_at
   OR s->'original' IS DISTINCT FROM c.payload->'original'
   OR s->'original_counts' IS DISTINCT FROM result.content->'original_counts'
   OR s->>'comparison_plan_hash' IS DISTINCT FROM c.header#>>'{plan,content_hash}'
   OR s->>'model_set_hash' IS DISTINCT FROM result.model_set_hash
   OR s->'days' IS DISTINCT FROM c.header->'days'
   OR s#>'{directory,summary,unit}' IS DISTINCT FROM result.content->'unit'
   OR s#>>'{directory,summary,content_hash}' IS DISTINCT FROM result.content_hash
   OR (s#>>'{directory,summary,available_at}')::timestamptz IS DISTINCT FROM greatest(result.committed_at,receipt.committed_at)
   OR jsonb_array_length(s#>'{directory,models}') IS DISTINCT FROM 7
   OR jsonb_array_length(s#>'{directory,pages}') IS DISTINCT FROM c.expected_pages
  THEN RAISE EXCEPTION 'statistics publication lost its complete original source' USING ERRCODE='23514'; END IF;
  IF EXISTS(SELECT 1 FROM jsonb_array_elements(s#>'{directory,models}') WITH ORDINALITY d(value,n)
     LEFT JOIN comparison_model m ON m.job_id=c.job_id AND m.baseline='B'||(d.n-1)::text
     LEFT JOIN m1_committed_unit u ON u.job_id=m.job_id AND u.ordinal=m.ordinal
    WHERE m.job_id IS NULL OR u.job_id IS NULL OR u.generation IS DISTINCT FROM m.generation
     OR u.committed_at<m.committed_at OR u.committed_at>(s#>>'{comparison,read_as_of}')::timestamptz
     OR d.value->>'content_hash' IS DISTINCT FROM m.content_hash
     OR d.value->'unit' IS DISTINCT FROM m.content->'unit'
     OR (d.value->>'available_at')::timestamptz IS DISTINCT FROM greatest(m.committed_at,u.committed_at))
   OR EXISTS(SELECT 1 FROM jsonb_array_elements(s#>'{directory,pages}') WITH ORDINALITY d(value,n)
     LEFT JOIN comparison_input i ON i.job_id=c.job_id AND i.ordinal=d.n-1
     LEFT JOIN comparison_prediction_batch b ON b.job_id=i.job_id AND b.input_page=i.ordinal
     LEFT JOIN m1_committed_unit u ON u.job_id=b.job_id AND u.ordinal=b.ordinal
    WHERE i.job_id IS NULL OR b.job_id IS NULL OR u.job_id IS NULL OR u.generation IS DISTINCT FROM b.generation
     OR u.committed_at<b.committed_at OR u.committed_at>(s#>>'{comparison,read_as_of}')::timestamptz
     OR d.value->'input' IS DISTINCT FROM c.header#>'{plan,input_pages}'->i.ordinal
     OR (d.value#>>'{input,first_sample}')::int IS DISTINCT FROM i.first_sample
     OR (d.value#>>'{input,samples}')::int IS DISTINCT FROM i.sample_count
     OR b.content->>'input_page_hash' IS DISTINCT FROM i.content_hash
     OR d.value#>'{prediction,unit}' IS DISTINCT FROM b.content->'unit'
     OR d.value#>>'{prediction,content_hash}' IS DISTINCT FROM b.content_hash
     OR (d.value#>>'{prediction,available_at}')::timestamptz IS DISTINCT FROM greatest(b.committed_at,u.committed_at))
  THEN RAISE EXCEPTION 'statistics source lost an original model, page or publication receipt' USING ERRCODE='23514'; END IF;
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_statistics_source_guard BEFORE INSERT ON validation_statistics_source
 FOR EACH ROW EXECUTE FUNCTION guard_validation_statistics_source();

CREATE FUNCTION guard_validation_statistics_unit() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE total integer;
BEGIN
 SELECT unit_count INTO STRICT total FROM validation_statistics_plan WHERE job_id=NEW.job_id;
 IF NEW.ordinal>=total THEN RAISE EXCEPTION 'statistics unit outside the complete frozen plan' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_statistics_unit_guard BEFORE INSERT ON validation_statistics_unit
 FOR EACH ROW EXECUTE FUNCTION guard_validation_statistics_unit();

-- One deferred full check, not a repeated complete JSON scan for every fine-step row.
-- Every ordinal is present at commit; immutability/unique keys then prohibit late replacement/addition.
CREATE FUNCTION check_validation_statistics_plan() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE units jsonb; sources jsonb; stored_bytes bigint;
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 -- Reject an overlarge physical inventory before building the complete comparison arrays.
 SELECT octet_length(NEW.content::text)::bigint
  +coalesce((SELECT sum(octet_length(content::text)) FROM validation_statistics_source WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(content::text)) FROM validation_statistics_unit WHERE job_id=NEW.job_id),0)
 INTO stored_bytes;
 IF stored_bytes>268435456 THEN RAISE EXCEPTION 'complete statistics storage exceeds shared bound' USING ERRCODE='23514'; END IF;
 SELECT jsonb_agg(content ORDER BY ordinal) INTO units FROM validation_statistics_unit WHERE job_id=NEW.job_id;
 SELECT jsonb_agg(content ORDER BY ordinal) INTO sources FROM validation_statistics_source WHERE job_id=NEW.job_id;
 IF units IS DISTINCT FROM NEW.content#>'{plan,contents,units}'
  OR sources IS DISTINCT FROM NEW.content#>'{inventory,sources}'
 THEN RAISE EXCEPTION 'complete statistics plan, sources and all units must commit together' USING ERRCODE='23514'; END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_statistics_plan_complete AFTER INSERT ON validation_statistics_plan
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_statistics_plan();

CREATE FUNCTION guard_validation_statistics_receipt() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE p validation_statistics_plan; previous validation_statistics_receipt; n integer;
 minimum_bytes bigint; minimum_visits bigint; minimum_peak integer; minimum_time timestamptz;
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT p FROM validation_statistics_plan WHERE job_id=NEW.job_id;
 SELECT count(*) INTO n FROM validation_statistics_receipt WHERE job_id=NEW.job_id;
 IF NEW.ordinal<>n OR n>=p.unit_count OR NEW.generation<p.generation
  THEN RAISE EXCEPTION 'statistics receipt must extend the complete original prefix' USING ERRCODE='23514'; END IF;
 minimum_bytes:=p.source_bytes; minimum_visits:=p.reference_visits;
 minimum_peak:=p.workspace_peak_bytes; minimum_time:=p.recorded_at;
 IF n>0 THEN
  SELECT * INTO STRICT previous FROM validation_statistics_receipt WHERE job_id=NEW.job_id AND ordinal=n-1;
  minimum_bytes:=previous.source_bytes; minimum_visits:=previous.reference_visits;
  minimum_peak:=previous.workspace_peak_bytes; minimum_time:=previous.committed_at;
  IF NEW.generation<previous.generation THEN RAISE EXCEPTION 'statistics receipt generation regressed' USING ERRCODE='23514'; END IF;
 END IF;
 IF NEW.source_bytes<minimum_bytes OR NEW.reference_visits<minimum_visits OR NEW.workspace_peak_bytes<minimum_peak
  THEN RAISE EXCEPTION 'statistics cumulative budget cannot reset' USING ERRCODE='23514'; END IF;
 NEW.committed_at:=clock_timestamp();
 IF NEW.committed_at<minimum_time THEN RAISE EXCEPTION 'statistics receipt clock regressed' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_statistics_receipt_guard BEFORE INSERT ON validation_statistics_receipt
 FOR EACH ROW EXECUTE FUNCTION guard_validation_statistics_receipt();
