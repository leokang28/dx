-- One immutable first-evaluation identity and its complete history snapshot.
-- These storage facts do not prove a complete scan or grant worker ownership.
CREATE TABLE validation_holdout_start (
 job_id uuid PRIMARY KEY REFERENCES validation_observation_inventory(job_id),
 storage_version text NOT NULL CHECK(storage_version='m4-validation-holdout-storage-v1'),
 protocol_hash text NOT NULL CHECK(protocol_hash ~ '^[0-9a-f]{64}$'),
 scope_hash text NOT NULL CHECK(scope_hash ~ '^[0-9a-f]{64}$'),
 inventory_hash text NOT NULL CHECK(inventory_hash ~ '^[0-9a-f]{64}$'),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 expected_sources integer NOT NULL CHECK(expected_sources BETWEEN 0 AND 262144),
 expected_uses integer NOT NULL CHECK(expected_uses BETWEEN 0 AND 262144),
 expected_children integer NOT NULL CHECK(expected_children BETWEEN 0 AND 32),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 reserved_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 checked_through timestamptz NOT NULL DEFAULT clock_timestamp(),
 started_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 CHECK(isfinite(reserved_at) AND checked_through=reserved_at AND started_at=reserved_at)
);
CREATE TRIGGER validation_holdout_start_immutable BEFORE UPDATE OR DELETE ON validation_holdout_start
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_exposure_source (
 job_id uuid NOT NULL REFERENCES validation_holdout_start(job_id) DEFERRABLE INITIALLY DEFERRED,
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 262143),
 evidence_job_id uuid NOT NULL REFERENCES m1_job(id),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 PRIMARY KEY(job_id,ordinal), UNIQUE(job_id,evidence_job_id), UNIQUE(job_id,ordinal,evidence_job_id)
);
CREATE TRIGGER validation_exposure_source_immutable BEFORE UPDATE OR DELETE ON validation_exposure_source
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_exposure_use (
 job_id uuid NOT NULL REFERENCES validation_holdout_start(job_id) DEFERRABLE INITIALLY DEFERRED,
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 262143),
 source_ordinal integer,
 evidence_job_id uuid,
 evidence_unit integer,
 reservation_job_id uuid REFERENCES validation_holdout_start(job_id),
 owner_job_id uuid REFERENCES validation_holdout_start(job_id),
 owner_child_id uuid REFERENCES m1_job(id),
 evidence_hash text NOT NULL CHECK(evidence_hash ~ '^[0-9a-f]{64}$'),
 kind text NOT NULL CHECK(kind IN ('visible_label','model_fit','parameter_selection','published_result','evaluation_reservation','unknown_use')),
 original_stage text CHECK(original_stage IN ('train','tune','calibration','test')),
 used_at timestamptz CHECK(isfinite(used_at)),
 shared_observations integer NOT NULL CHECK(shared_observations BETWEEN 0 AND 262144),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 PRIMARY KEY(job_id,ordinal), UNIQUE(job_id,evidence_hash),
 FOREIGN KEY(job_id,source_ordinal,evidence_job_id) REFERENCES validation_exposure_source(job_id,ordinal,evidence_job_id),
 FOREIGN KEY(evidence_job_id,evidence_unit) REFERENCES m1_committed_unit(job_id,ordinal),
 CHECK((source_ordinal IS NULL)=(evidence_job_id IS NULL)),
 CHECK(source_ordinal IS NOT NULL OR kind='unknown_use'),
 CHECK(evidence_unit IS NULL OR evidence_job_id IS NOT NULL),
 CHECK(kind NOT IN ('model_fit','parameter_selection','published_result') OR evidence_unit IS NOT NULL),
 CHECK((kind='evaluation_reservation')=(reservation_job_id IS NOT NULL)),
 CHECK(reservation_job_id IS NULL OR (reservation_job_id=evidence_job_id AND evidence_unit IS NULL)),
 CHECK(owner_child_id IS NULL OR owner_job_id IS NOT NULL)
);
CREATE TRIGGER validation_exposure_use_immutable BEFORE UPDATE OR DELETE ON validation_exposure_use
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_exposure_overlap (
 job_id uuid NOT NULL,
 use_ordinal integer NOT NULL,
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 262143),
 scope_source integer NOT NULL,
 session_date date NOT NULL CHECK(isfinite(session_date)),
 observation_id text NOT NULL CHECK(observation_id ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(job_id,use_ordinal,ordinal),
 UNIQUE(job_id,use_ordinal,session_date,observation_id),
 FOREIGN KEY(job_id,use_ordinal) REFERENCES validation_exposure_use(job_id,ordinal),
 FOREIGN KEY(job_id,scope_source,session_date,observation_id)
  REFERENCES validation_observation(job_id,source_ordinal,session_date,observation_id)
);
CREATE TRIGGER validation_exposure_overlap_immutable BEFORE UPDATE OR DELETE ON validation_exposure_overlap
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE validation_holdout_child (
 job_id uuid NOT NULL REFERENCES validation_holdout_start(job_id) DEFERRABLE INITIALLY DEFERRED,
 source_ordinal integer NOT NULL,
 kind text NOT NULL CHECK(kind IN ('research_experiment','research_comparison')),
 intent_key text NOT NULL,
 original_reserved_at timestamptz NOT NULL CHECK(isfinite(original_reserved_at)),
 PRIMARY KEY(job_id,source_ordinal,kind),
 FOREIGN KEY(job_id,source_ordinal) REFERENCES validation_observation_source(job_id,ordinal),
 FOREIGN KEY(job_id,source_ordinal,kind) REFERENCES validation_child_reservation(job_id,source_ordinal,kind)
);
CREATE TRIGGER validation_holdout_child_immutable BEFORE UPDATE OR DELETE ON validation_holdout_child
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

-- Reject normal late appends before any large reads. Deferred ordinal checks below also
-- protect against an older repeatable-read snapshot that cannot see an already sealed row.
CREATE FUNCTION guard_validation_exposure_append() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF EXISTS(SELECT 1 FROM validation_holdout_start WHERE job_id=NEW.job_id)
 THEN RAISE EXCEPTION 'holdout history already sealed' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_exposure_source_append BEFORE INSERT ON validation_exposure_source
 FOR EACH ROW EXECUTE FUNCTION guard_validation_exposure_append();
CREATE TRIGGER validation_exposure_use_append BEFORE INSERT ON validation_exposure_use
 FOR EACH ROW EXECUTE FUNCTION guard_validation_exposure_append();
CREATE TRIGGER validation_exposure_overlap_append BEFORE INSERT ON validation_exposure_overlap
 FOR EACH ROW EXECUTE FUNCTION guard_validation_exposure_append();
CREATE TRIGGER validation_holdout_child_append BEFORE INSERT ON validation_holdout_child
 FOR EACH ROW EXECUTE FUNCTION guard_validation_exposure_append();

CREATE FUNCTION guard_validation_exposure_source() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE original_job m1_job;
BEGIN
 SELECT * INTO STRICT original_job FROM m1_job WHERE id=NEW.evidence_job_id;
 IF (NEW.content->>'source_index')::int IS DISTINCT FROM NEW.ordinal
  OR (NEW.content->>'job_id')::uuid IS DISTINCT FROM NEW.evidence_job_id
  OR NEW.content->>'job_kind' IS DISTINCT FROM original_job.kind
  OR NEW.content->>'request_hash' IS DISTINCT FROM original_job.request_hash
  OR NEW.content->>'build_fingerprint' IS DISTINCT FROM original_job.build_fingerprint
  OR (NEW.content->>'registered_at')::timestamptz IS DISTINCT FROM original_job.created_at
  OR jsonb_typeof(NEW.content->'publications') IS DISTINCT FROM 'array' 
 THEN RAISE EXCEPTION 'history source differs from physical registration or full receipts' USING ERRCODE='23514'; END IF;
 IF jsonb_array_length(NEW.content->'publications')<>(SELECT count(*) FROM m1_committed_unit WHERE job_id=NEW.evidence_job_id)
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content->'publications') WITH ORDINALITY declared(v,n)
   LEFT JOIN (SELECT ordinal,generation,committed_at,row_number() OVER(ORDER BY ordinal) n
    FROM m1_committed_unit WHERE job_id=NEW.evidence_job_id) actual ON actual.n=declared.n
   WHERE actual.ordinal IS NULL OR (declared.v->>'ordinal')::int IS DISTINCT FROM actual.ordinal
    OR (declared.v->>'generation')::bigint IS DISTINCT FROM actual.generation
    OR (declared.v->>'committed_at')::timestamptz IS DISTINCT FROM actual.committed_at)
 THEN RAISE EXCEPTION 'history source full receipt inventory differs' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_exposure_source_guard BEFORE INSERT ON validation_exposure_source
 FOR EACH ROW EXECUTE FUNCTION guard_validation_exposure_source();

CREATE FUNCTION guard_validation_holdout_child() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE original validation_child_reservation;
BEGIN
 SELECT * INTO original FROM validation_child_reservation WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal AND kind=NEW.kind;
 IF FOUND AND (NEW.intent_key IS DISTINCT FROM original.intent_key OR NEW.original_reserved_at IS DISTINCT FROM original.reserved_at)
 THEN RAISE EXCEPTION 'holdout child differs from original intent reservation' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_holdout_child_guard BEFORE INSERT ON validation_holdout_child
 FOR EACH ROW EXECUTE FUNCTION guard_validation_holdout_child();

CREATE FUNCTION guard_validation_exposure_use() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE physical_time timestamptz; owner_row validation_holdout_start; owner_child m1_job; previous validation_holdout_start;
BEGIN
 IF jsonb_typeof(NEW.content->'facts') IS DISTINCT FROM 'object'
  OR NOT coalesce((NEW.content->'facts') ?& ARRAY['evidence_hash','shared_observations','original_stage','kind','used_at','owner'],false)
  OR NEW.content->'source_index' IS DISTINCT FROM coalesce(to_jsonb(NEW.source_ordinal),'null'::jsonb)
  OR NEW.content->'evidence_unit' IS DISTINCT FROM coalesce(to_jsonb(NEW.evidence_unit),'null'::jsonb)
  OR NEW.content->'reservation_job_id' IS DISTINCT FROM coalesce(to_jsonb(NEW.reservation_job_id),'null'::jsonb)
  OR NEW.content#>>'{facts,evidence_hash}' IS DISTINCT FROM NEW.evidence_hash
  OR NEW.content#>>'{facts,kind}' IS DISTINCT FROM NEW.kind
  OR NEW.content#>'{facts,original_stage}' IS DISTINCT FROM coalesce(to_jsonb(NEW.original_stage),'null'::jsonb)
  OR (NEW.content#>>'{facts,used_at}')::timestamptz IS DISTINCT FROM NEW.used_at
  OR (NEW.content#>>'{facts,shared_observations}')::int IS DISTINCT FROM NEW.shared_observations
  OR jsonb_typeof(NEW.content->'observations') IS DISTINCT FROM 'array'
  OR ((NEW.kind='unknown_use' OR NEW.used_at IS NULL) AND nullif(btrim(NEW.content->>'unknown_reason'),'') IS NULL)
 THEN RAISE EXCEPTION 'history use differs from complete stored facts' USING ERRCODE='23514'; END IF;
 IF NEW.reservation_job_id IS NOT NULL THEN
  SELECT * INTO STRICT previous FROM validation_holdout_start WHERE job_id=NEW.reservation_job_id;
  physical_time:=previous.reserved_at;
  IF NEW.owner_job_id IS DISTINCT FROM NEW.reservation_job_id OR NEW.owner_child_id IS NOT NULL
  THEN RAISE EXCEPTION 'competing reservation owner differs' USING ERRCODE='23514'; END IF;
 ELSIF NEW.evidence_unit IS NOT NULL THEN
  SELECT committed_at INTO physical_time FROM m1_committed_unit WHERE job_id=NEW.evidence_job_id AND ordinal=NEW.evidence_unit;
 ELSE
  SELECT created_at INTO physical_time FROM m1_job WHERE id=NEW.evidence_job_id;
 END IF;
 IF NEW.used_at IS NOT NULL AND NEW.used_at IS DISTINCT FROM physical_time
 THEN RAISE EXCEPTION 'history use clock differs from physical registration or receipt' USING ERRCODE='23514'; END IF;
 IF NEW.owner_job_id IS NULL THEN
  IF NEW.content#>'{facts,owner}' IS DISTINCT FROM 'null'::jsonb
  THEN RAISE EXCEPTION 'history use has unanchored owner' USING ERRCODE='23514'; END IF;
 ELSE
  SELECT * INTO STRICT owner_row FROM validation_holdout_start WHERE job_id=NEW.owner_job_id;
  IF (NEW.content#>>'{facts,owner,identity,protocol_id}')::uuid IS DISTINCT FROM NEW.owner_job_id
   OR NEW.content#>>'{facts,owner,identity,protocol_hash}' IS DISTINCT FROM owner_row.protocol_hash
   OR NEW.content#>>'{facts,owner,identity,scope_hash}' IS DISTINCT FROM owner_row.scope_hash
   OR NEW.content#>'{facts,owner,child_job_id}' IS DISTINCT FROM coalesce(to_jsonb(NEW.owner_child_id),'null'::jsonb)
  THEN RAISE EXCEPTION 'history use owner differs from original first evaluation' USING ERRCODE='23514'; END IF;
  IF NEW.owner_child_id IS NOT NULL THEN
   SELECT * INTO STRICT owner_child FROM m1_job WHERE id=NEW.owner_child_id;
   IF NEW.evidence_job_id IS DISTINCT FROM NEW.owner_child_id OR NOT EXISTS(
     SELECT 1 FROM validation_holdout_child c JOIN validation_child_reservation r
      ON r.job_id=c.job_id AND r.source_ordinal=c.source_ordinal AND r.kind=c.kind
     WHERE c.job_id=NEW.owner_job_id AND c.intent_key=owner_child.intent_key AND c.kind=owner_child.kind
      AND r.build_fingerprint=owner_child.build_fingerprint)
   THEN RAISE EXCEPTION 'history child is not in original scope intent inventory' USING ERRCODE='23514'; END IF;
  END IF;
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_exposure_use_guard BEFORE INSERT ON validation_exposure_use
 FOR EACH ROW EXECUTE FUNCTION guard_validation_exposure_use();

CREATE FUNCTION guard_validation_exposure_overlap() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE expected integer;
BEGIN
 SELECT shared_observations INTO expected FROM validation_exposure_use WHERE job_id=NEW.job_id AND ordinal=NEW.use_ordinal;
 IF expected IS NOT NULL AND NEW.ordinal>=expected
 THEN RAISE EXCEPTION 'overlap outside complete original use' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_exposure_overlap_guard BEFORE INSERT ON validation_exposure_overlap
 FOR EACH ROW EXECUTE FUNCTION guard_validation_exposure_overlap();

CREATE FUNCTION check_validation_exposure_ordinal() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE expected integer;
BEGIN
 IF TG_TABLE_NAME='validation_exposure_source' THEN
  SELECT expected_sources INTO STRICT expected FROM validation_holdout_start WHERE job_id=NEW.job_id;
 ELSE
  SELECT expected_uses INTO STRICT expected FROM validation_holdout_start WHERE job_id=NEW.job_id;
 END IF;
 IF NEW.ordinal>=expected THEN RAISE EXCEPTION 'history ordinal outside sealed inventory' USING ERRCODE='23514'; END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_exposure_source_complete AFTER INSERT ON validation_exposure_source
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_exposure_ordinal();
CREATE CONSTRAINT TRIGGER validation_exposure_use_complete AFTER INSERT ON validation_exposure_use
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_exposure_ordinal();

CREATE FUNCTION guard_validation_holdout_start() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE original_intent validation_intent; original_scope validation_observation_inventory;
 use_row validation_exposure_use; observed jsonb; source_bodies jsonb; use_bodies jsonb;
 expected_children integer; frozen_bytes bigint; actual_time timestamptz;
BEGIN
 SELECT * INTO STRICT original_intent FROM validation_intent WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT original_scope FROM validation_observation_inventory WHERE job_id=NEW.job_id;
 SELECT count(*) INTO expected_children FROM validation_child_reservation WHERE job_id=NEW.job_id;
 IF NEW.protocol_hash IS DISTINCT FROM original_intent.protocol_hash
  OR NEW.scope_hash IS DISTINCT FROM original_scope.content#>>'{all_test,observation_scope_hash}'
  OR NEW.inventory_hash IS DISTINCT FROM original_scope.content_hash
  OR NEW.expected_children<>expected_children
  OR NEW.content->>'version' IS DISTINCT FROM 'm4-validation-exposure-history-v1'
  OR (NEW.content#>>'{identity,protocol_id}')::uuid IS DISTINCT FROM NEW.job_id
  OR NEW.content#>>'{identity,protocol_hash}' IS DISTINCT FROM NEW.protocol_hash
  OR NEW.content#>>'{identity,scope_hash}' IS DISTINCT FROM NEW.scope_hash
  OR NEW.content->>'inventory_hash' IS DISTINCT FROM NEW.inventory_hash
  OR NEW.content->>'content_hash' IS DISTINCT FROM NEW.content_hash
  OR jsonb_typeof(NEW.content->'incomplete_reasons') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.content->'sources') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.content->'uses') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.content->'children') IS DISTINCT FROM 'array'
 THEN RAISE EXCEPTION 'holdout history differs from complete original scope' USING ERRCODE='23514'; END IF;
 IF EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content->'incomplete_reasons') reason(value)
     WHERE jsonb_typeof(reason.value) IS DISTINCT FROM 'string' OR btrim(reason.value#>>'{}')='')
  OR jsonb_array_length(NEW.content->'sources')<>NEW.expected_sources
  OR jsonb_array_length(NEW.content->'uses')<>NEW.expected_uses
  OR jsonb_array_length(NEW.content->'children')<>NEW.expected_children
  OR (SELECT count(*) FROM validation_exposure_source WHERE job_id=NEW.job_id)<>NEW.expected_sources
  OR (SELECT count(*) FROM validation_exposure_use WHERE job_id=NEW.job_id)<>NEW.expected_uses
  OR (SELECT count(*) FROM validation_holdout_child WHERE job_id=NEW.job_id)<>NEW.expected_children
 THEN RAISE EXCEPTION 'holdout history lacks complete facts or has invalid gaps' USING ERRCODE='23514'; END IF;
 SELECT coalesce(jsonb_agg(content ORDER BY ordinal),'[]'::jsonb) INTO source_bodies
   FROM validation_exposure_source WHERE job_id=NEW.job_id;
 SELECT coalesce(jsonb_agg(content ORDER BY ordinal),'[]'::jsonb) INTO use_bodies
   FROM validation_exposure_use WHERE job_id=NEW.job_id;
 IF NEW.content->'sources' IS DISTINCT FROM source_bodies OR NEW.content->'uses' IS DISTINCT FROM use_bodies
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content->'children') WITH ORDINALITY declared(v,n)
   LEFT JOIN (SELECT *,row_number() OVER(ORDER BY source_ordinal,kind COLLATE "C") n
    FROM validation_holdout_child WHERE job_id=NEW.job_id) actual ON actual.n=declared.n
   WHERE actual.source_ordinal IS NULL OR (declared.v->>'source_ordinal')::int IS DISTINCT FROM actual.source_ordinal
    OR declared.v->>'kind' IS DISTINCT FROM actual.kind OR declared.v->>'intent_key' IS DISTINCT FROM actual.intent_key
    OR (declared.v->>'original_reserved_at')::timestamptz IS DISTINCT FROM actual.original_reserved_at)
 THEN RAISE EXCEPTION 'holdout history body and original relation inventory differ' USING ERRCODE='23514'; END IF;
 FOR use_row IN SELECT * FROM validation_exposure_use WHERE job_id=NEW.job_id ORDER BY ordinal LOOP
  SELECT coalesce(jsonb_agg(jsonb_build_object('session_date',session_date,'observation_id',observation_id) ORDER BY ordinal),'[]'::jsonb)
   INTO observed FROM validation_exposure_overlap WHERE job_id=NEW.job_id AND use_ordinal=use_row.ordinal;
  IF observed IS DISTINCT FROM use_row.content->'observations'
   OR jsonb_array_length(observed)<>use_row.shared_observations
   OR use_row.shared_observations>jsonb_array_length(original_scope.content#>'{all_test,observations}')
   OR EXISTS(SELECT 1 FROM (
      SELECT session_date,observation_id,lag(session_date) OVER(ORDER BY ordinal) prior_date,
       lag(observation_id) OVER(ORDER BY ordinal) prior_key FROM validation_exposure_overlap
      WHERE job_id=NEW.job_id AND use_ordinal=use_row.ordinal
     ) ordered WHERE (session_date,observation_id COLLATE "C")<=(prior_date,prior_key COLLATE "C"))
  THEN RAISE EXCEPTION 'holdout use lacks its complete canonical overlap' USING ERRCODE='23514'; END IF;
 END LOOP;
 SELECT octet_length(NEW.content::text)::bigint+octet_length(original_scope.content::text)
  +octet_length(original_intent.payload::text)+octet_length(original_intent.parent_plan::text)
  +(SELECT octet_length(content::text) FROM validation_preparation WHERE job_id=NEW.job_id)
  +coalesce((SELECT sum(octet_length(declaration::text)) FROM validation_scenario WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(content::text)) FROM validation_stage WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(declaration::text)) FROM validation_child_reservation WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(to_jsonb(a)::text)) FROM validation_preparation_source a WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(to_jsonb(a)::text)) FROM validation_observation_source a WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(to_jsonb(a)::text)) FROM validation_observation a WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(to_jsonb(a)::text)) FROM validation_exposure_source a WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(to_jsonb(a)::text)) FROM validation_exposure_use a WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(to_jsonb(a)::text)) FROM validation_exposure_overlap a WHERE job_id=NEW.job_id),0)
  +coalesce((SELECT sum(octet_length(to_jsonb(a)::text)) FROM validation_holdout_child a WHERE job_id=NEW.job_id),0)
 INTO frozen_bytes;
 IF frozen_bytes>268435456 THEN RAISE EXCEPTION 'complete holdout and original scope exceed shared storage budget' USING ERRCODE='23514'; END IF;
 -- Application c/d must hold the actual scan/publication barrier through this insertion.
 -- SQL stores the real instant; it cannot certify that the adapter performed that scan.
 actual_time:=clock_timestamp();
 IF original_scope.recorded_at>actual_time
  OR EXISTS(SELECT 1 FROM validation_exposure_source WHERE job_id=NEW.job_id AND (content->>'registered_at')::timestamptz>actual_time)
  OR EXISTS(SELECT 1 FROM validation_exposure_source source_row
    CROSS JOIN LATERAL jsonb_array_elements(source_row.content->'publications') publication(value)
    WHERE source_row.job_id=NEW.job_id AND (publication.value->>'committed_at')::timestamptz>actual_time)
  OR EXISTS(SELECT 1 FROM validation_exposure_use WHERE job_id=NEW.job_id AND used_at>actual_time)
  OR EXISTS(SELECT 1 FROM validation_holdout_child WHERE job_id=NEW.job_id AND original_reserved_at>actual_time)
 THEN RAISE EXCEPTION 'holdout original facts are later than first evaluation' USING ERRCODE='23514'; END IF;
 NEW.reserved_at:=actual_time; NEW.checked_through:=actual_time; NEW.started_at:=actual_time;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_holdout_start_guard BEFORE INSERT ON validation_holdout_start
 FOR EACH ROW EXECUTE FUNCTION guard_validation_holdout_start();
