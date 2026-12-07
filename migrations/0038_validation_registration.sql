-- Additive registration facts only. Source qualification and owned child execution follow separately.
ALTER TABLE m1_job DROP CONSTRAINT m1_job_kind_check;
ALTER TABLE m1_job ADD CONSTRAINT m1_job_kind_check CHECK(kind IN
 ('capture_inputs','candidate_report','theme_evidence','theme_members','theme_episodes',
  'theme_states','theme_outcomes','theme_history','research_experiment','research_comparison','research_validation'));

CREATE TABLE validation_intent (
 job_id uuid PRIMARY KEY REFERENCES m1_job(id),
 protocol_hash text NOT NULL CHECK(protocol_hash ~ '^[0-9a-f]{64}$'),
 payload jsonb NOT NULL CHECK(jsonb_typeof(payload)='object'),
 parent_plan jsonb NOT NULL CHECK(jsonb_typeof(parent_plan)='object'),
 plan_hash text NOT NULL CHECK(plan_hash ~ '^[0-9a-f]{64}$'),
 expected_scenarios integer NOT NULL CHECK(expected_scenarios BETWEEN 1 AND 16),
 expected_sources integer NOT NULL CHECK(expected_sources BETWEEN 1 AND 16),
 coordination_units integer NOT NULL CHECK(coordination_units BETWEEN 2 AND 65),
 statistics_capacity integer NOT NULL CHECK(statistics_capacity BETWEEN 1 AND 1022),
 CHECK(expected_sources<=expected_scenarios),
 CHECK(coordination_units+statistics_capacity=1024),
 CHECK(octet_length(payload::text)<=16777216),
 CHECK(octet_length(parent_plan::text)<=268435456)
);
CREATE TRIGGER validation_intent_immutable BEFORE UPDATE OR DELETE ON validation_intent
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_scenario (
 job_id uuid NOT NULL REFERENCES validation_intent(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 15),
 scenario_id text NOT NULL CHECK(scenario_id ~ '^[a-z0-9][a-z0-9_-]{0,63}$'),
 fold_id text NOT NULL CHECK(fold_id ~ '^[a-z0-9][a-z0-9_-]{0,63}$'),
 kind text NOT NULL CHECK(kind IN ('main','threshold','training_window','model_version')),
 binding text NOT NULL CHECK(binding IN ('actual','reused_main','no_alternative_selected')),
 source_ordinal integer CHECK(source_ordinal BETWEEN 0 AND 15),
 source_kind text NOT NULL DEFAULT 'source' CHECK(source_kind='source'),
 main_scenario_id text,
 declaration jsonb NOT NULL CHECK(jsonb_typeof(declaration)='object'),
 PRIMARY KEY(job_id,ordinal), UNIQUE(job_id,scenario_id),
 FOREIGN KEY(job_id,main_scenario_id) REFERENCES validation_scenario(job_id,scenario_id)
  DEFERRABLE INITIALLY DEFERRED,
 CHECK((kind='main')=(main_scenario_id IS NULL)),
 CHECK((binding='no_alternative_selected')=(source_ordinal IS NULL)),
 CHECK((kind IN ('main','training_window') AND binding='actual')
    OR (kind='threshold' AND binding='reused_main')
    OR (kind='model_version' AND binding IN ('actual','no_alternative_selected')))
);
CREATE TRIGGER validation_scenario_immutable BEFORE UPDATE OR DELETE ON validation_scenario
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_stage (
 job_id uuid NOT NULL REFERENCES validation_intent(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 16),
 kind text NOT NULL CHECK(kind IN ('source','statistics')),
 scenario_id text,
 source_mode text CHECK(source_mode IN ('registered_run','retrospective_review')),
 referenced_comparison_id uuid REFERENCES comparison_intent(job_id),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object'),
 PRIMARY KEY(job_id,ordinal), UNIQUE(job_id,ordinal,kind), UNIQUE(job_id,scenario_id),
 FOREIGN KEY(job_id,scenario_id) REFERENCES validation_scenario(job_id,scenario_id)
  DEFERRABLE INITIALLY DEFERRED,
 CHECK((kind='source')=(scenario_id IS NOT NULL)),
 CHECK((kind='source')=(source_mode IS NOT NULL)),
 CHECK((source_mode IS NOT DISTINCT FROM 'retrospective_review')=(referenced_comparison_id IS NOT NULL))
);
ALTER TABLE validation_scenario ADD CONSTRAINT validation_scenario_source_fk
 FOREIGN KEY(job_id,source_ordinal,source_kind) REFERENCES validation_stage(job_id,ordinal,kind)
 DEFERRABLE INITIALLY DEFERRED;
CREATE INDEX validation_stage_comparison_reference ON validation_stage(referenced_comparison_id)
 WHERE referenced_comparison_id IS NOT NULL;
CREATE TRIGGER validation_stage_immutable BEFORE UPDATE OR DELETE ON validation_stage
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_child_reservation (
 job_id uuid NOT NULL REFERENCES validation_intent(job_id),
 source_ordinal integer NOT NULL CHECK(source_ordinal BETWEEN 0 AND 15),
 source_kind text NOT NULL DEFAULT 'source' CHECK(source_kind='source'),
 kind text NOT NULL CHECK(kind IN ('research_experiment','research_comparison')),
 intent_key text NOT NULL UNIQUE CHECK(octet_length(intent_key) BETWEEN 1 AND 128 AND btrim(intent_key)<>''),
 build_fingerprint text NOT NULL CHECK(build_fingerprint ~ '^[0-9a-f]{64}$'),
 declaration jsonb NOT NULL CHECK(jsonb_typeof(declaration)='object'),
 reserved_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,source_ordinal,kind),
 FOREIGN KEY(job_id,source_ordinal,source_kind) REFERENCES validation_stage(job_id,ordinal,kind)
);
CREATE TRIGGER validation_child_reservation_immutable BEFORE UPDATE OR DELETE ON validation_child_reservation
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE FUNCTION guard_validation_intent() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE j m1_job;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=NEW.job_id;
 IF j.kind<>'research_validation' OR j.state<>'queued' OR j.checkpoint<>0 OR j.generation<>0 OR j.attempt_count<>0
  OR NEW.payload->>'protocol_version' IS DISTINCT FROM 'm4-validation-protocol-v1'
  OR NEW.payload#>>'{rules,version}' IS DISTINCT FROM 'm4-research-validation-v1'
  OR NEW.parent_plan->>'version' IS DISTINCT FROM 'm4-validation-parent-plan-v1'
  OR NEW.payload->>'intent_key' IS DISTINCT FROM j.intent_key
  OR NEW.payload->'retry' IS DISTINCT FROM j.retry
  OR NEW.protocol_hash IS DISTINCT FROM j.request_hash
  OR NEW.protocol_hash IS DISTINCT FROM NEW.parent_plan->>'protocol_hash'
  OR NEW.plan_hash IS DISTINCT FROM NEW.parent_plan->>'content_hash'
  OR NEW.parent_plan->>'build_fingerprint' IS DISTINCT FROM j.build_fingerprint
  OR j.build_fingerprint !~ '^[0-9a-f]{64}$'
  OR jsonb_typeof(NEW.payload#>'{manifest,scenarios}') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.parent_plan->'scenarios') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.parent_plan->'stages') IS DISTINCT FROM 'array'
  OR (NEW.payload#>>'{rules,maximum_work_units}')::int IS DISTINCT FROM 1024
 THEN RAISE EXCEPTION 'validation protocol differs from parent job' USING ERRCODE='23514'; END IF;
 IF jsonb_array_length(NEW.payload#>'{manifest,scenarios}')<>NEW.expected_scenarios
  OR jsonb_array_length(NEW.parent_plan->'scenarios')<>NEW.expected_scenarios
  OR jsonb_array_length(NEW.parent_plan->'stages')<>NEW.expected_sources+1
  OR j.total_units<>NEW.expected_sources+1
  OR (NEW.parent_plan->>'coordination_units_upper_bound')::int IS DISTINCT FROM NEW.coordination_units
  OR (NEW.parent_plan->>'statistics_unit_capacity')::int IS DISTINCT FROM NEW.statistics_capacity
  OR NEW.parent_plan#>>'{registration,kind}' IS DISTINCT FROM 'register_protocol'
  OR NOT coalesce(NEW.parent_plan#>>'{registration,work_key}' ~ '^[0-9a-f]{64}$',false)
 THEN RAISE EXCEPTION 'invalid validation parent stages or capacity' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_intent_guard BEFORE INSERT ON validation_intent
 FOR EACH ROW EXECUTE FUNCTION guard_validation_intent();

CREATE FUNCTION guard_validation_scenario() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i validation_intent; original jsonb; mapped jsonb;
BEGIN
 SELECT * INTO STRICT i FROM validation_intent WHERE job_id=NEW.job_id;
 original:=i.payload#>'{manifest,scenarios}'->NEW.ordinal;
 mapped:=i.parent_plan->'scenarios'->NEW.ordinal;
 IF NEW.ordinal>=i.expected_scenarios OR original IS NULL OR mapped IS NULL
  OR NEW.declaration IS DISTINCT FROM original
  OR NEW.scenario_id IS DISTINCT FROM original->>'scenario_id'
  OR NEW.fold_id IS DISTINCT FROM original->>'fold_id'
  OR NEW.kind IS DISTINCT FROM original#>>'{evaluation,kind}'
  OR NEW.main_scenario_id IS DISTINCT FROM original#>>'{evaluation,main_scenario_id}'
  OR NEW.scenario_id IS DISTINCT FROM mapped->>'scenario_id'
  OR NEW.fold_id IS DISTINCT FROM mapped->>'fold_id'
  OR NEW.binding IS DISTINCT FROM mapped#>>'{binding,kind}'
  OR NEW.source_ordinal IS DISTINCT FROM (mapped#>>'{binding,source_index}')::int
  OR (NEW.binding='no_alternative_selected' AND
      original#>>'{evaluation,alternative,kind}' IS DISTINCT FROM 'no_alternative_selected')
  OR (NEW.kind='model_version' AND NEW.binding='actual' AND
      original#>>'{evaluation,alternative,kind}' IS DISTINCT FROM 'selected')
 THEN RAISE EXCEPTION 'validation scenario differs from complete declaration' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_scenario_guard BEFORE INSERT ON validation_scenario
 FOR EACH ROW EXECUTE FUNCTION guard_validation_scenario();

CREATE FUNCTION guard_validation_stage() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i validation_intent; original jsonb; selected jsonb; source jsonb; expected jsonb; actions jsonb;
BEGIN
 SELECT * INTO STRICT i FROM validation_intent WHERE job_id=NEW.job_id;
 original:=i.parent_plan->'stages'->NEW.ordinal;
 IF NEW.ordinal>i.expected_sources OR original IS NULL OR NEW.content IS DISTINCT FROM original
  OR NEW.ordinal IS DISTINCT FROM (original->>'ordinal')::int
  OR NEW.kind IS DISTINCT FROM original#>>'{work,kind}'
  OR NEW.content_hash IS DISTINCT FROM original->>'content_hash'
  OR NEW.scenario_id IS DISTINCT FROM original#>>'{work,scenario_id}'
 THEN RAISE EXCEPTION 'validation stage differs from fixed plan' USING ERRCODE='23514'; END IF;
 IF NEW.kind='statistics' THEN
  IF NEW.ordinal<>i.expected_sources OR original->'work' IS DISTINCT FROM '{"kind":"statistics"}'::jsonb
   THEN RAISE EXCEPTION 'statistics must be the final fixed parent stage' USING ERRCODE='23514'; END IF;
 ELSE
  SELECT v INTO selected FROM jsonb_array_elements(i.payload#>'{manifest,scenarios}') v WHERE v->>'scenario_id'=NEW.scenario_id;
  source:=CASE WHEN selected#>>'{evaluation,kind}'='model_version'
    THEN selected#>'{evaluation,alternative,source}' ELSE selected#>'{evaluation,source}' END;
  IF NEW.ordinal>=i.expected_sources OR NEW.ordinal IS DISTINCT FROM (original#>>'{work,source_index}')::int
   OR jsonb_typeof(source) IS DISTINCT FROM 'object'
   OR original#>>'{work,fold_id}' IS DISTINCT FROM selected->>'fold_id'
   OR NOT coalesce(original#>>'{work,selection_hash}' ~ '^[0-9a-f]{64}$',false)
   OR NEW.source_mode IS DISTINCT FROM source->>'mode'
  THEN RAISE EXCEPTION 'validation source stage differs from declaration' USING ERRCODE='23514'; END IF;
  IF NEW.source_mode='registered_run' THEN
   expected:=jsonb_build_object('mode','registered_run',
    'research_intent_key',source#>>'{research,intent_key}',
    'research_build_fingerprint',source->>'research_build_fingerprint',
    'comparison_intent_key',source#>>'{comparison,intent_key}',
    'comparison_build_fingerprint',source->>'comparison_build_fingerprint');
   actions:='["ensure_research","bind_research_outcome","ensure_comparison","bind_comparison_outcome"]'::jsonb;
  ELSE
   expected:=jsonb_build_object('mode','retrospective_review','comparison',source->'comparison');
   actions:='["bind_original_comparison"]'::jsonb;
   IF NEW.referenced_comparison_id IS DISTINCT FROM (source#>>'{comparison,job_id}')::uuid
    THEN RAISE EXCEPTION 'validation review reference differs from selection' USING ERRCODE='23514'; END IF;
  END IF;
  IF original#>'{work,coordination}' IS DISTINCT FROM expected
   OR jsonb_typeof(original#>'{work,actions}') IS DISTINCT FROM 'array'
   THEN RAISE EXCEPTION 'validation coordination differs from original source' USING ERRCODE='23514'; END IF;
  IF jsonb_array_length(original#>'{work,actions}')<>jsonb_array_length(actions)
   OR EXISTS(SELECT 1 FROM jsonb_array_elements(original#>'{work,actions}') WITH ORDINALITY a(v,n)
     WHERE a.v->>'kind' IS DISTINCT FROM actions->>(a.n-1)::int
      OR NOT coalesce(a.v->>'work_key' ~ '^[0-9a-f]{64}$',false))
   THEN RAISE EXCEPTION 'validation coordination actions differ from fixed plan' USING ERRCODE='23514'; END IF;
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_stage_guard BEFORE INSERT ON validation_stage
 FOR EACH ROW EXECUTE FUNCTION guard_validation_stage();

CREATE FUNCTION guard_validation_child_reservation() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i validation_intent; s validation_stage; original jsonb; selected jsonb; body jsonb; build text; parent_intent text;
BEGIN
 SELECT * INTO STRICT i FROM validation_intent WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT s FROM validation_stage WHERE job_id=NEW.job_id AND ordinal=NEW.source_ordinal;
 SELECT v INTO original FROM jsonb_array_elements(i.payload#>'{manifest,scenarios}') v WHERE v->>'scenario_id'=s.scenario_id;
 selected:=CASE WHEN original#>>'{evaluation,kind}'='model_version'
   THEN original#>'{evaluation,alternative,source}' ELSE original#>'{evaluation,source}' END;
 IF NEW.kind='research_experiment' THEN body:=selected->'research'; build:=selected->>'research_build_fingerprint';
 ELSE body:=selected->'comparison'; build:=selected->>'comparison_build_fingerprint'; END IF;
 SELECT intent_key INTO STRICT parent_intent FROM m1_job WHERE id=NEW.job_id;
 IF s.kind<>'source' OR s.source_mode<>'registered_run' OR jsonb_typeof(body) IS DISTINCT FROM 'object'
  OR NEW.intent_key=parent_intent OR NEW.intent_key IS DISTINCT FROM body->>'intent_key'
  OR NEW.build_fingerprint IS DISTINCT FROM build OR NEW.declaration IS DISTINCT FROM body
 THEN RAISE EXCEPTION 'validation child reservation differs from source declaration' USING ERRCODE='23514'; END IF;
 -- This is the actual database reservation clock, not a user-selected historical timestamp.
 NEW.reserved_at:=clock_timestamp();
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_child_reservation_guard BEFORE INSERT ON validation_child_reservation
 FOR EACH ROW EXECUTE FUNCTION guard_validation_child_reservation();

CREATE FUNCTION check_validation_registration(selected_job uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE i validation_intent; j m1_job; total_actions integer; distinct_actions integer; frozen_bytes bigint;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job;
 SELECT * INTO i FROM validation_intent WHERE job_id=selected_job;
 IF NOT FOUND THEN RAISE EXCEPTION 'validation protocol missing' USING ERRCODE='23514'; END IF;
 IF j.kind<>'research_validation' OR j.total_units<>i.expected_sources+1
  OR (SELECT count(*) FROM validation_scenario WHERE job_id=selected_job)<>i.expected_scenarios
  OR (SELECT count(*) FROM validation_scenario WHERE job_id=selected_job AND binding='actual')<>i.expected_sources
  OR (SELECT count(*) FROM validation_stage WHERE job_id=selected_job)<>i.expected_sources+1
  OR (SELECT count(*) FROM validation_stage WHERE job_id=selected_job AND kind='source')<>i.expected_sources
  OR (SELECT count(*) FROM validation_child_reservation WHERE job_id=selected_job)<>
     2*(SELECT count(*) FROM validation_stage WHERE job_id=selected_job AND source_mode='registered_run')
  OR EXISTS(SELECT 1 FROM validation_scenario s LEFT JOIN validation_stage w
      ON w.job_id=s.job_id AND w.ordinal=s.source_ordinal AND w.kind='source'
    LEFT JOIN validation_scenario main ON main.job_id=s.job_id AND main.scenario_id=s.main_scenario_id
    WHERE s.job_id=selected_job AND (
     (s.binding='actual' AND (w.scenario_id IS DISTINCT FROM s.scenario_id OR w.content#>>'{work,fold_id}' IS DISTINCT FROM s.fold_id))
     OR (s.kind<>'main' AND (main.kind IS DISTINCT FROM 'main' OR main.fold_id IS DISTINCT FROM s.fold_id OR main.ordinal>=s.ordinal))
     OR (s.binding='reused_main' AND s.source_ordinal IS DISTINCT FROM main.source_ordinal)))
  OR EXISTS(SELECT 1 FROM validation_child_reservation c WHERE c.job_id=selected_job AND c.reserved_at<j.created_at)
 THEN RAISE EXCEPTION 'incomplete validation registration or invalid scenario mapping' USING ERRCODE='23514'; END IF;
 SELECT count(*),count(DISTINCT key) INTO total_actions,distinct_actions FROM (
  SELECT i.parent_plan#>>'{registration,work_key}' key
  UNION ALL SELECT a->>'work_key' FROM validation_stage s,
   LATERAL jsonb_array_elements(s.content#>'{work,actions}') a WHERE s.job_id=selected_job AND s.kind='source'
 ) keys;
 IF total_actions<>i.coordination_units OR distinct_actions<>total_actions
  THEN RAISE EXCEPTION 'validation coordination identities or budget differ' USING ERRCODE='23514'; END IF;
 SELECT octet_length(i.payload::text)::bigint+octet_length(i.parent_plan::text)
  +coalesce((SELECT sum(octet_length(declaration::text)) FROM validation_scenario WHERE job_id=selected_job),0)
  +coalesce((SELECT sum(octet_length(content::text)) FROM validation_stage WHERE job_id=selected_job),0)
  +coalesce((SELECT sum(octet_length(declaration::text)) FROM validation_child_reservation WHERE job_id=selected_job),0)
 INTO frozen_bytes;
 IF frozen_bytes>268435456 THEN RAISE EXCEPTION 'validation complete frozen registration exceeds budget' USING ERRCODE='23514'; END IF;
END; $$;
CREATE FUNCTION check_validation_registration_row() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_TABLE_NAME='m1_job' THEN PERFORM check_validation_registration(NEW.id);
 ELSE PERFORM check_validation_registration(NEW.job_id); END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_job_complete AFTER INSERT ON m1_job
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN(NEW.kind='research_validation')
 EXECUTE FUNCTION check_validation_registration_row();
CREATE CONSTRAINT TRIGGER validation_intent_complete AFTER INSERT ON validation_intent
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_registration_row();
CREATE CONSTRAINT TRIGGER validation_scenario_complete AFTER INSERT ON validation_scenario
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_registration_row();
CREATE CONSTRAINT TRIGGER validation_stage_complete AFTER INSERT ON validation_stage
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_registration_row();
CREATE CONSTRAINT TRIGGER validation_child_reservation_complete AFTER INSERT ON validation_child_reservation
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_registration_row();
