-- History keeps M1 checkpoints in trading days; bounded micro-steps have their
-- own durable receipts. Existing kinds and immutable results retain their ABI.
ALTER TABLE m1_job DROP CONSTRAINT m1_job_kind_check;
ALTER TABLE m1_job ADD CONSTRAINT m1_job_kind_check CHECK(kind IN
 ('capture_inputs','candidate_report','theme_evidence','theme_members','theme_episodes','theme_states','theme_outcomes','theme_history'));
ALTER TABLE m1_job DROP CONSTRAINT m1_job_state_check;
ALTER TABLE m1_job ADD CONSTRAINT m1_job_state_check CHECK(state IN
 ('queued','running','retry_wait','waiting','succeeded','failed','cancelled'));
ALTER TABLE m1_job ADD CONSTRAINT m1_history_waiting CHECK(state<>'waiting' OR kind='theme_history');
ALTER TABLE m1_attempt DROP CONSTRAINT m1_attempt_outcome_check;
ALTER TABLE m1_attempt ADD CONSTRAINT m1_attempt_outcome_check CHECK(outcome IN
 ('succeeded','failed','retry_wait','waiting','cancelled','released','lease_expired'));
CREATE INDEX m1_history_waiting ON m1_job(created_at,id) WHERE state='waiting';

CREATE TABLE theme_history_intent (
 job_id uuid PRIMARY KEY REFERENCES m1_job(id),
 business_hash text NOT NULL CHECK(business_hash ~ '^[0-9a-f]{64}$'),
 payload jsonb NOT NULL,
 frozen_input jsonb NOT NULL,
 input_hash text NOT NULL CHECK(input_hash ~ '^[0-9a-f]{64}$'),
 CHECK(octet_length(payload::text)<=16777216),
 CHECK(octet_length(frozen_input::text)<=268435456)
);
CREATE TRIGGER theme_history_intent_immutable BEFORE UPDATE OR DELETE ON theme_history_intent
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

-- One immutable namespace arbitrates ordinary creation versus history ownership.
-- ON CONFLICT DO NOTHING waits for a concurrent first reservation without taking
-- an UPDATE lock on an existing reservation before the parent lock is acquired.
CREATE TABLE m1_intent_reservation (
 intent_key text PRIMARY KEY CHECK(length(intent_key) BETWEEN 1 AND 128),
 history_parent_id uuid REFERENCES theme_history_intent(job_id)
);
INSERT INTO m1_intent_reservation(intent_key) SELECT intent_key FROM m1_job;
CREATE TRIGGER m1_intent_reservation_immutable BEFORE UPDATE OR DELETE ON m1_intent_reservation
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();
ALTER TABLE m1_job ADD CONSTRAINT m1_job_intent_reservation
 FOREIGN KEY(intent_key) REFERENCES m1_intent_reservation(intent_key);

CREATE TABLE theme_history_source (
 job_id uuid NOT NULL REFERENCES theme_history_intent(job_id),
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 62),
 evidence_run_id uuid NOT NULL REFERENCES theme_evidence_run(id),
 report_id uuid NOT NULL REFERENCES candidate_report(id),
 as_of timestamptz NOT NULL,
 content jsonb NOT NULL,
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(job_id,ordinal), UNIQUE(job_id,evidence_run_id), UNIQUE(job_id,as_of)
);
CREATE TRIGGER theme_history_source_immutable BEFORE UPDATE OR DELETE ON theme_history_source
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE theme_history_progress (
 job_id uuid PRIMARY KEY REFERENCES theme_history_intent(job_id),
 micro_steps bigint NOT NULL DEFAULT 0 CHECK(micro_steps BETWEEN 0 AND 2000000),
 day_index integer NOT NULL DEFAULT 0 CHECK(day_index BETWEEN 0 AND 63),
 phase text NOT NULL DEFAULT 'episode' CHECK(phase IN ('episode','states','outcomes','seal')),
 after_key text CHECK(length(after_key) BETWEEN 1 AND 128),
 trigger_count bigint NOT NULL DEFAULT 0 CHECK(trigger_count BETWEEN 0 AND 200000),
 waiting_child_id uuid REFERENCES m1_job(id),
 active_started_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

CREATE TABLE theme_history_work (
 parent_id uuid NOT NULL REFERENCES theme_history_intent(job_id),
 work_key text NOT NULL CHECK(work_key ~ '^[0-9a-f]{64}$'),
 day_index integer NOT NULL CHECK(day_index BETWEEN 0 AND 62),
 kind text NOT NULL CHECK(kind IN ('theme_episodes','theme_states','theme_outcomes')),
 episode_id text CHECK(episode_id ~ '^[0-9a-f]{64}$'),
 trigger_day integer CHECK(trigger_day BETWEEN 0 AND day_index),
 child_intent_key text NOT NULL UNIQUE REFERENCES m1_intent_reservation(intent_key)
  CHECK(length(child_intent_key) BETWEEN 1 AND 128),
 request_hash text NOT NULL CHECK(request_hash ~ '^[0-9a-f]{64}$'),
 content jsonb NOT NULL,
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(parent_id,work_key),
 CHECK((kind='theme_episodes')=(episode_id IS NULL)),
 CHECK((kind='theme_outcomes')=(trigger_day IS NOT NULL)),
 CHECK(octet_length(content::text)<=16777216)
);
CREATE UNIQUE INDEX theme_history_episode_work ON theme_history_work(parent_id,day_index) WHERE kind='theme_episodes';
CREATE UNIQUE INDEX theme_history_state_work ON theme_history_work(parent_id,day_index,episode_id) WHERE kind='theme_states';
CREATE UNIQUE INDEX theme_history_outcome_work ON theme_history_work(parent_id,day_index,trigger_day,episode_id) WHERE kind='theme_outcomes';
CREATE INDEX theme_history_work_order ON theme_history_work(parent_id,day_index,kind,work_key);
CREATE TRIGGER theme_history_work_immutable BEFORE UPDATE OR DELETE ON theme_history_work
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE theme_history_child (
 parent_id uuid NOT NULL,
 work_key text NOT NULL,
 child_id uuid NOT NULL UNIQUE REFERENCES m1_job(id),
 PRIMARY KEY(parent_id,work_key),
 FOREIGN KEY(parent_id,work_key) REFERENCES theme_history_work(parent_id,work_key),
 UNIQUE(parent_id,work_key,child_id)
);
CREATE TRIGGER theme_history_child_immutable BEFORE UPDATE OR DELETE ON theme_history_child
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TABLE theme_history_child_result (
 parent_id uuid NOT NULL,
 work_key text NOT NULL,
 child_id uuid NOT NULL,
 result_hash text NOT NULL CHECK(result_hash ~ '^[0-9a-f]{64}$'),
 snapshot_hash text CHECK(snapshot_hash ~ '^[0-9a-f]{64}$'),
 plan_hash text CHECK(plan_hash ~ '^[0-9a-f]{64}$'),
 PRIMARY KEY(parent_id,work_key),
 FOREIGN KEY(parent_id,work_key,child_id) REFERENCES theme_history_child(parent_id,work_key,child_id)
);
CREATE TRIGGER theme_history_child_result_immutable BEFORE UPDATE OR DELETE ON theme_history_child_result
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE theme_history_day_plan (
 parent_id uuid NOT NULL REFERENCES theme_history_intent(job_id),
 day_index integer NOT NULL CHECK(day_index BETWEEN 0 AND 62),
 episode_run_id uuid NOT NULL REFERENCES episode_run(id),
 episode_hash text NOT NULL CHECK(episode_hash ~ '^[0-9a-f]{64}$'),
 content jsonb NOT NULL,
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 retirement_count integer GENERATED ALWAYS AS (jsonb_array_length(content#>'{targets,retirements}')) STORED NOT NULL,
 PRIMARY KEY(parent_id,day_index),
 CHECK(octet_length(content::text)<=33554432)
);
CREATE TRIGGER theme_history_day_plan_immutable BEFORE UPDATE OR DELETE ON theme_history_day_plan
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE theme_history_day (
 parent_id uuid NOT NULL REFERENCES theme_history_intent(job_id),
 day_index integer NOT NULL CHECK(day_index BETWEEN 0 AND 62),
 content jsonb NOT NULL,
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 state_count integer GENERATED ALWAYS AS (jsonb_array_length(content->'states')) STORED NOT NULL,
 outcome_count integer GENERATED ALWAYS AS (jsonb_array_length(content->'outcomes')) STORED NOT NULL,
 PRIMARY KEY(parent_id,day_index),
 FOREIGN KEY(parent_id,day_index) REFERENCES m1_committed_unit(job_id,ordinal) DEFERRABLE INITIALLY DEFERRED,
 CHECK(octet_length(content::text)<=33554432)
);
CREATE TRIGGER theme_history_day_immutable BEFORE UPDATE OR DELETE ON theme_history_day
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE theme_history_micro_receipt (
 parent_id uuid NOT NULL REFERENCES theme_history_intent(job_id),
 sequence bigint NOT NULL CHECK(sequence BETWEEN 1 AND 2000000),
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 before_cursor jsonb NOT NULL,
 after_cursor jsonb NOT NULL,
 action_hash text NOT NULL CHECK(action_hash ~ '^[0-9a-f]{64}$'),
 committed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(parent_id,sequence),
 FOREIGN KEY(parent_id,generation) REFERENCES m1_attempt(job_id,generation)
);
CREATE TRIGGER theme_history_micro_immutable BEFORE UPDATE OR DELETE ON theme_history_micro_receipt
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE FUNCTION check_theme_history_intent() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i theme_history_intent; j m1_job; n integer;
BEGIN
 SELECT * INTO STRICT i FROM theme_history_intent WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT j FROM m1_job WHERE id=NEW.job_id;
 n := jsonb_array_length(i.payload->'sources');
 IF j.kind<>'theme_history' OR n NOT BETWEEN 1 AND 63 OR j.total_units<>n
  OR i.payload#>>'{rules,version}' IS DISTINCT FROM 'm3-history-v1'
  OR i.payload#>>'{state_rules,version}' IS DISTINCT FROM 'm3-state-v2'
  OR i.payload->>'intent_key' IS DISTINCT FROM j.intent_key
  OR i.payload->'retry' IS DISTINCT FROM j.retry
  OR i.frozen_input->>'build_fingerprint' IS DISTINCT FROM j.build_fingerprint
  OR (i.frozen_input->>'input_manifest_id')::uuid IS DISTINCT FROM j.manifest_id
  OR i.frozen_input->>'mode' IS DISTINCT FROM 'exploratory'
  OR i.frozen_input->>'provenance' IS DISTINCT FROM 'source'
  OR jsonb_array_length(i.frozen_input->'days') IS DISTINCT FROM n
  OR (SELECT count(*) FROM theme_history_source WHERE job_id=j.id)<>n
  OR NOT EXISTS(SELECT 1 FROM theme_history_progress WHERE job_id=j.id)
  OR EXISTS(SELECT 1 FROM theme_history_source s WHERE s.job_id=j.id AND
    (s.ordinal>=n OR s.content IS DISTINCT FROM i.frozen_input->'days'->s.ordinal
     OR s.evidence_run_id IS DISTINCT FROM (i.payload->'sources'->s.ordinal->>'evidence_run_id')::uuid
     OR s.as_of IS DISTINCT FROM (i.payload->'sources'->s.ordinal->>'as_of')::timestamptz
     OR NOT EXISTS(SELECT 1 FROM theme_evidence_run e JOIN candidate_report r ON r.id=e.report_id
       WHERE e.id=s.evidence_run_id AND e.sealed AND r.sealed AND r.id=s.report_id
        AND e.content_hash=s.content->>'evidence_hash' AND r.content_hash=s.content->>'report_hash')))
 THEN RAISE EXCEPTION 'history intent or complete source inventory differs' USING ERRCODE='23514'; END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER theme_history_intent_complete AFTER INSERT ON theme_history_intent
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_theme_history_intent();
CREATE CONSTRAINT TRIGGER theme_history_source_complete AFTER INSERT ON theme_history_source
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_theme_history_intent();

-- A child may be created before its parent acknowledges the id. Its immutable
-- intent key already proves exclusive ownership and closes cancellation races.
CREATE FUNCTION guard_history_owned_job() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE w theme_history_work; p m1_job; reserved_parent uuid;
BEGIN
 INSERT INTO m1_intent_reservation(intent_key) VALUES(NEW.intent_key) ON CONFLICT(intent_key) DO NOTHING;
 SELECT history_parent_id INTO STRICT reserved_parent FROM m1_intent_reservation WHERE intent_key=NEW.intent_key;
 IF reserved_parent IS NULL THEN RETURN NEW; END IF;
 SELECT * INTO w FROM theme_history_work WHERE child_intent_key=NEW.intent_key;
 IF NOT FOUND OR w.parent_id IS DISTINCT FROM reserved_parent THEN
  RAISE EXCEPTION 'history child has no matching reserved work' USING ERRCODE='23514'; END IF;
 SELECT * INTO STRICT p FROM m1_job WHERE id=w.parent_id FOR UPDATE;
 IF p.kind<>'theme_history' OR p.state<>'running' OR p.lease_until<=clock_timestamp()
  OR p.deadline_at<=clock_timestamp() OR NEW.kind<>w.kind
  OR NEW.request_hash<>w.request_hash OR NEW.build_fingerprint<>p.build_fingerprint THEN
  RAISE EXCEPTION 'history child owner or frozen request differs' USING ERRCODE='23514';
 END IF;
 IF EXISTS(SELECT 1 FROM theme_history_work other JOIN m1_job child ON child.intent_key=other.child_intent_key
   WHERE other.parent_id=p.id AND other.work_key<>w.work_key AND child.state NOT IN ('succeeded','failed','cancelled')) THEN
  RAISE EXCEPTION 'history allows one unfinished child' USING ERRCODE='23514';
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER history_owned_job_guard BEFORE INSERT ON m1_job FOR EACH ROW EXECUTE FUNCTION guard_history_owned_job();

CREATE FUNCTION guard_theme_history_child() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE w theme_history_work; j m1_job;
BEGIN
 SELECT * INTO STRICT w FROM theme_history_work WHERE parent_id=NEW.parent_id AND work_key=NEW.work_key;
 PERFORM history_running_day(NEW.parent_id,w.day_index);
 SELECT * INTO STRICT j FROM m1_job WHERE id=NEW.child_id;
 IF j.intent_key<>w.child_intent_key OR j.kind<>w.kind OR j.request_hash<>w.request_hash THEN
  RAISE EXCEPTION 'history child differs from registered work' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER theme_history_child_guard BEFORE INSERT ON theme_history_child
 FOR EACH ROW EXECUTE FUNCTION guard_theme_history_child();

CREATE FUNCTION guard_theme_history_child_result() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE w theme_history_work; j m1_job;
BEGIN
 SELECT * INTO STRICT w FROM theme_history_work WHERE parent_id=NEW.parent_id AND work_key=NEW.work_key;
 PERFORM history_running_day(NEW.parent_id,w.day_index);
 SELECT * INTO STRICT j FROM m1_job WHERE id=NEW.child_id;
 IF j.state<>'succeeded' OR NOT EXISTS(SELECT 1 FROM m1_committed_unit WHERE job_id=j.id AND ordinal=0)
  OR (w.kind='theme_episodes' AND (NEW.snapshot_hash IS NOT NULL OR NEW.plan_hash IS NOT NULL
    OR NOT EXISTS(SELECT 1 FROM episode_run WHERE id=j.id AND sealed AND content_hash=NEW.result_hash)))
  OR (w.kind='theme_states' AND (NEW.plan_hash IS NOT NULL OR NEW.snapshot_hash IS NULL
    OR NOT EXISTS(SELECT 1 FROM theme_state_run r JOIN theme_state_snapshot s ON s.run_id=r.id
      JOIN theme_history_source d ON d.job_id=w.parent_id AND d.ordinal=w.day_index
      WHERE r.id=j.id AND r.sealed AND r.content_hash=NEW.result_hash AND s.content_hash=NEW.snapshot_hash AND s.as_of=d.as_of)))
  OR (w.kind='theme_outcomes' AND (NEW.snapshot_hash IS NOT NULL OR NEW.plan_hash IS NULL
    OR NOT EXISTS(SELECT 1 FROM theme_outcome_run WHERE id=j.id AND sealed AND content_hash=NEW.result_hash AND plan_hash=NEW.plan_hash)))
 THEN RAISE EXCEPTION 'history child result is not the sealed selected result' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER theme_history_child_result_guard BEFORE INSERT ON theme_history_child_result
 FOR EACH ROW EXECUTE FUNCTION guard_theme_history_child_result();

-- All business mutations serialize on the parent before reading its cursor.
-- The micro receipt additionally proves the caller's owner and generation.
CREATE FUNCTION history_running_day(selected_parent uuid, selected_day integer)
RETURNS void LANGUAGE plpgsql AS $$
DECLARE j m1_job; p theme_history_progress;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_parent FOR UPDATE;
 SELECT * INTO STRICT p FROM theme_history_progress WHERE job_id=selected_parent;
 IF j.kind<>'theme_history' OR j.state<>'running'
  OR j.lease_until<=clock_timestamp() OR j.deadline_at<=clock_timestamp()
  OR j.checkpoint<>selected_day OR p.day_index<>selected_day OR selected_day>=j.total_units THEN
  RAISE EXCEPTION 'history parent is not running this day' USING ERRCODE='23514'; END IF;
END; $$;

CREATE FUNCTION guard_theme_history_work() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE h theme_history_intent; d theme_history_source; p theme_history_progress;
 c jsonb; q jsonb; s jsonb; state_window jsonb; source_ordinal bigint; previous_id uuid; expected_previous uuid;
 first_state_day integer; expected_window integer; expected_start integer; old_window jsonb; reserved_parent uuid;
BEGIN
 PERFORM history_running_day(NEW.parent_id,NEW.day_index);
 INSERT INTO m1_intent_reservation(intent_key,history_parent_id) VALUES(NEW.child_intent_key,NEW.parent_id)
  ON CONFLICT(intent_key) DO NOTHING;
 SELECT history_parent_id INTO STRICT reserved_parent FROM m1_intent_reservation WHERE intent_key=NEW.child_intent_key;
 IF reserved_parent IS DISTINCT FROM NEW.parent_id
  OR EXISTS(SELECT 1 FROM m1_job WHERE intent_key=NEW.child_intent_key) THEN
  RAISE EXCEPTION 'history cannot take ownership of an existing task intent' USING ERRCODE='23514'; END IF;
 SELECT * INTO STRICT h FROM theme_history_intent WHERE job_id=NEW.parent_id;
 SELECT * INTO STRICT d FROM theme_history_source WHERE job_id=NEW.parent_id AND ordinal=NEW.day_index;
 SELECT * INTO STRICT p FROM theme_history_progress WHERE job_id=NEW.parent_id;
 c := NEW.content->'child';
 q := CASE WHEN NEW.kind='theme_episodes' THEN c->'request' ELSE c#>'{plan,request}' END;
 IF NEW.content->>'work_key' IS DISTINCT FROM NEW.work_key
  OR (NEW.content->>'day_index')::integer IS DISTINCT FROM NEW.day_index
  OR NEW.content->>'content_hash' IS DISTINCT FROM NEW.content_hash
  OR c->>'kind' IS DISTINCT FROM (CASE NEW.kind WHEN 'theme_episodes' THEN 'episode' WHEN 'theme_states' THEN 'state' ELSE 'outcome' END)
  OR q->>'intent_key' IS DISTINCT FROM NEW.child_intent_key
  OR q->'retry' IS DISTINCT FROM h.payload->'retry'
  OR p.phase IS DISTINCT FROM (CASE NEW.kind WHEN 'theme_episodes' THEN 'episode' WHEN 'theme_states' THEN 'states' ELSE 'outcomes' END)
  OR (NEW.kind<>'theme_episodes' AND q->>'episode_id' IS DISTINCT FROM NEW.episode_id)
  OR (NEW.kind<>'theme_episodes' AND (c#>>'{plan,day_index}')::integer IS DISTINCT FROM NEW.day_index)
 THEN RAISE EXCEPTION 'history work envelope differs' USING ERRCODE='23514'; END IF;
 IF NEW.kind='theme_episodes' THEN
  SELECT r.child_id INTO expected_previous FROM theme_history_work w
   JOIN theme_history_child_result r USING(parent_id,work_key)
   WHERE w.parent_id=NEW.parent_id AND w.day_index=NEW.day_index-1 AND w.kind='theme_episodes';
  IF NEW.day_index=0 THEN expected_previous := (h.payload->>'previous_episode_run_id')::uuid; END IF;
  IF (q->>'evidence_run_id')::uuid IS DISTINCT FROM d.evidence_run_id
   OR (q#>>'{context,input_manifest_id}')::uuid IS DISTINCT FROM (d.content->>'input_manifest_id')::uuid
   OR (q#>>'{context,as_of}')::timestamptz IS DISTINCT FROM d.as_of
   OR q#>>'{context,mode}' IS DISTINCT FROM d.content->>'mode'
   OR (q->>'previous_run_id')::uuid IS DISTINCT FROM expected_previous
   OR q->'rules' IS DISTINCT FROM h.payload->'episode_rules'
   OR c->'relation_hashes' IS DISTINCT FROM d.content->'relation_hashes' THEN
   RAISE EXCEPTION 'history episode work differs from frozen source' USING ERRCODE='23514'; END IF;
 ELSIF NEW.kind='theme_states' THEN
  state_window := c#>'{plan,window}';
  SELECT coalesce(min(w.day_index),NEW.day_index) INTO first_state_day FROM theme_history_work w
   WHERE w.parent_id=NEW.parent_id AND w.kind='theme_states' AND w.episode_id=NEW.episode_id;
  expected_window := (NEW.day_index-first_state_day)/21;
  expected_start := first_state_day+expected_window*21;
  SELECT w.content#>'{child,plan,window}' INTO old_window FROM theme_history_work w
   WHERE w.parent_id=NEW.parent_id AND w.kind='theme_states' AND w.episode_id=NEW.episode_id
    AND w.day_index BETWEEN expected_start AND NEW.day_index-1 ORDER BY w.day_index DESC LIMIT 1;
  IF q->'rules' IS DISTINCT FROM h.payload->'state_rules'
   OR (state_window->>'parent_id')::uuid IS DISTINCT FROM NEW.parent_id
   OR state_window->>'episode_id' IS DISTINCT FROM NEW.episode_id
   OR (state_window->>'first_day_index')::integer IS DISTINCT FROM first_state_day
   OR (state_window->>'window_index')::integer IS DISTINCT FROM expected_window
   OR (state_window->>'window_start_index')::integer IS DISTINCT FROM expected_start
   OR (old_window IS NOT NULL AND state_window IS DISTINCT FROM old_window)
   OR c#>>'{target,episode_id}' IS DISTINCT FROM NEW.episode_id
   OR NOT EXISTS(SELECT 1 FROM theme_history_day_plan dp,
     LATERAL jsonb_array_elements(dp.content#>'{targets,targets}') target
     WHERE dp.parent_id=NEW.parent_id AND dp.day_index=NEW.day_index AND target=c->'target')
   OR NOT EXISTS(SELECT 1 FROM theme_history_day_plan dp
     CROSS JOIN LATERAL (
      SELECT snapshot_run_id,snapshot_id FROM episode_frontier
       WHERE run_id=dp.episode_run_id AND episode_id=NEW.episode_id
      UNION ALL SELECT snapshot_run_id,snapshot_id FROM episode_expiry
       WHERE run_id=dp.episode_run_id AND episode_id=NEW.episode_id
     ) selected
     JOIN episode_snapshot snapshot ON snapshot.run_id=selected.snapshot_run_id AND snapshot.snapshot_id=selected.snapshot_id
     WHERE dp.parent_id=NEW.parent_id AND dp.day_index=NEW.day_index
      AND selected.snapshot_id=c#>>'{target,snapshot_id}' AND snapshot.content#>'{observation,origin}'=c->'origin')
   OR jsonb_typeof(q->'sources') IS DISTINCT FROM 'array'
   OR jsonb_array_length(q->'sources') IS DISTINCT FROM NEW.day_index-(state_window->>'window_start_index')::integer+1
   OR jsonb_array_length(q->'sources') NOT BETWEEN 1 AND 21
   OR q->'prior_member_run_id' IS DISTINCT FROM state_window->'prior_member_run_id'
   OR NOT EXISTS(SELECT 1 FROM theme_history_source source
     WHERE source.job_id=NEW.parent_id AND source.ordinal=(state_window->>'window_start_index')::integer
       AND source.as_of=(state_window->>'window_start')::timestamptz) THEN
   RAISE EXCEPTION 'history state work differs from complete day plan' USING ERRCODE='23514'; END IF;
  IF (q->>'prior_member_run_id' IS NOT NULL AND NOT EXISTS(
    SELECT 1 FROM jsonb_array_elements(h.frozen_input->'prior_members') member
     WHERE member->>'run_id'=q->>'prior_member_run_id'
    UNION ALL SELECT 1 FROM theme_history_source source, LATERAL jsonb_array_elements(source.content->'members') member
     WHERE source.job_id=NEW.parent_id AND source.ordinal<expected_start AND member->>'run_id'=q->>'prior_member_run_id'))
   OR (expected_window=0 AND (q->'previous' IS DISTINCT FROM 'null'::jsonb
      OR state_window->'previous_snapshot' IS DISTINCT FROM 'null'::jsonb))
   OR (expected_window>0 AND NOT EXISTS(SELECT 1 FROM theme_history_work previous_work
     JOIN theme_history_child_result receipt USING(parent_id,work_key)
     JOIN theme_history_source source ON source.job_id=previous_work.parent_id AND source.ordinal=previous_work.day_index
     WHERE previous_work.parent_id=NEW.parent_id AND previous_work.kind='theme_states'
      AND previous_work.episode_id=NEW.episode_id AND previous_work.day_index=expected_start-1
      AND receipt.child_id=(q#>>'{previous,run_id}')::uuid
      AND source.as_of=(q#>>'{previous,snapshot_as_of}')::timestamptz
      AND receipt.child_id=(state_window#>>'{previous_snapshot,run_id}')::uuid
      AND source.as_of=(state_window#>>'{previous_snapshot,snapshot_as_of}')::timestamptz
      AND receipt.snapshot_hash=state_window#>>'{previous_snapshot,content_hash}')) THEN
   RAISE EXCEPTION 'history state window changes its prior pool or confirmed predecessor' USING ERRCODE='23514'; END IF;
  FOR s,source_ordinal IN SELECT value,ordinal FROM jsonb_array_elements(q->'sources') WITH ORDINALITY input(value,ordinal) ORDER BY ordinal LOOP
   IF NOT EXISTS(SELECT 1 FROM theme_history_source source
     JOIN theme_history_work ew ON ew.parent_id=source.job_id AND ew.day_index=source.ordinal AND ew.kind='theme_episodes'
     JOIN theme_history_child_result er ON er.parent_id=ew.parent_id AND er.work_key=ew.work_key
     WHERE source.job_id=NEW.parent_id AND source.ordinal=(state_window->>'window_start_index')::integer+source_ordinal-1
      AND source.as_of=(s->>'as_of')::timestamptz AND er.child_id=(s->>'episode_run_id')::uuid
      AND (s->>'member_run_id' IS NULL OR EXISTS(SELECT 1 FROM jsonb_array_elements(source.content->'members') member
        WHERE (member->>'run_id')::uuid=(s->>'member_run_id')::uuid))) THEN
    RAISE EXCEPTION 'history state source is not an owned frozen day' USING ERRCODE='23514'; END IF;
  END LOOP;
 ELSE
  IF (c#>>'{plan,trigger_day}')::integer IS DISTINCT FROM NEW.trigger_day
   OR NOT history_outcome_due(NEW.parent_id,NEW.trigger_day,NEW.day_index,NEW.episode_id)
   OR q->'rules' IS DISTINCT FROM h.payload->'outcome_rules' OR q->'calendar' IS DISTINCT FROM h.payload->'calendar'
   OR (q->>'evaluation_as_of')::timestamptz IS DISTINCT FROM d.as_of
   OR jsonb_typeof(q->'sources') IS DISTINCT FROM 'array'
   OR jsonb_array_length(q->'sources') NOT BETWEEN 1 AND 12
   OR NOT EXISTS(SELECT 1 FROM theme_history_work sw
     JOIN theme_history_child_result sr ON sr.parent_id=sw.parent_id AND sr.work_key=sw.work_key
     JOIN theme_history_day_plan dp ON dp.parent_id=sw.parent_id AND dp.day_index=sw.day_index
     JOIN theme_history_source source ON source.job_id=sw.parent_id AND source.ordinal=sw.day_index
     WHERE sw.parent_id=NEW.parent_id AND sw.day_index=NEW.trigger_day AND sw.kind='theme_states'
      AND sw.episode_id=NEW.episode_id AND sw.content#>'{child,target,candidate}'='true'::jsonb
      AND dp.episode_run_id=(q->>'episode_run_id')::uuid AND source.as_of=(q->>'trigger_as_of')::timestamptz)
   OR (q->>'core_member_run_id' IS NOT NULL AND NOT EXISTS(
     SELECT 1 FROM jsonb_array_elements(h.frozen_input->'prior_members') member
      WHERE member->>'run_id'=q->>'core_member_run_id'
     UNION ALL SELECT 1 FROM theme_history_source source, LATERAL jsonb_array_elements(source.content->'members') member
      WHERE source.job_id=NEW.parent_id AND source.ordinal<=NEW.trigger_day AND member->>'run_id'=q->>'core_member_run_id')) THEN
   RAISE EXCEPTION 'history outcome trigger or frozen source differs' USING ERRCODE='23514'; END IF;
  FOR s IN SELECT value FROM jsonb_array_elements(q->'sources') LOOP
   IF NOT EXISTS(SELECT 1 FROM theme_history_source source
     JOIN theme_history_day_plan dp ON dp.parent_id=source.job_id AND dp.day_index=source.ordinal
     WHERE source.job_id=NEW.parent_id AND source.ordinal BETWEEN NEW.trigger_day AND NEW.day_index
      AND source.report_id=(s->>'report_id')::uuid AND source.as_of=(s->>'as_of')::timestamptz
      AND dp.episode_run_id=(s->>'episode_run_id')::uuid
      AND (s->>'member_run_id' IS NULL OR EXISTS(SELECT 1 FROM jsonb_array_elements(source.content->'members') member
        WHERE member->>'run_id'=s->>'member_run_id'))
      AND (s->>'state_run_id' IS NULL OR EXISTS(SELECT 1 FROM theme_history_work sw
        JOIN theme_history_child_result sr ON sr.parent_id=sw.parent_id AND sr.work_key=sw.work_key
        WHERE sw.parent_id=NEW.parent_id AND sw.day_index=source.ordinal AND sw.kind='theme_states'
          AND sw.episode_id=NEW.episode_id AND sr.child_id=(s->>'state_run_id')::uuid))) THEN
    RAISE EXCEPTION 'history outcome source is not an owned frozen day' USING ERRCODE='23514'; END IF;
  END LOOP;
  IF NEW.trigger_day=NEW.day_index THEN
   IF q->'previous' IS DISTINCT FROM 'null'::jsonb OR c#>'{plan,previous}' IS DISTINCT FROM 'null'::jsonb
    OR c#>'{plan,plan_hash}' IS DISTINCT FROM 'null'::jsonb OR jsonb_array_length(q->'sources')<>1 THEN
    RAISE EXCEPTION 'history initial outcome has a previous version' USING ERRCODE='23514'; END IF;
  ELSE
   previous_id := (q#>>'{previous,run_id}')::uuid;
   SELECT r.child_id INTO expected_previous FROM theme_history_work w
    JOIN theme_history_child_result r USING(parent_id,work_key)
    WHERE w.parent_id=NEW.parent_id AND w.kind='theme_outcomes' AND w.trigger_day=NEW.trigger_day
      AND w.episode_id=NEW.episode_id AND w.day_index<NEW.day_index ORDER BY w.day_index DESC LIMIT 1;
   IF previous_id IS NULL OR previous_id IS DISTINCT FROM expected_previous
    OR q#>>'{previous,kind}' IS DISTINCT FROM 'completion'
    OR NOT EXISTS(SELECT 1 FROM theme_outcome_run r JOIN theme_outcome_plan plan USING(plan_hash)
      WHERE r.id=previous_id AND r.sealed AND r.correction_floor IS NULL
       AND r.plan_hash=c#>>'{plan,plan_hash}' AND r.content_hash=c#>>'{plan,previous,result_hash}'
       AND r.id=(c#>>'{plan,previous,run_id}')::uuid AND r.plan_hash=c#>>'{plan,previous,plan_hash}'
       AND r.evaluation_as_of=(c#>>'{plan,previous,evaluation_as_of}')::timestamptz
       AND r.visible_from=(c#>>'{plan,previous,visible_from}')::timestamptz
       AND c#>'{plan,previous,correction_floor}'='null'::jsonb
       AND r.evaluation_as_of<d.as_of AND r.visible_from=r.evaluation_as_of
       AND plan.content#>>'{candidate,core,member_run_id}' IS NOT DISTINCT FROM q->>'core_member_run_id') THEN
    RAISE EXCEPTION 'history completion is not the latest owned plan version' USING ERRCODE='23514'; END IF;
  END IF;
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER theme_history_work_guard BEFORE INSERT ON theme_history_work
 FOR EACH ROW EXECUTE FUNCTION guard_theme_history_work();

CREATE FUNCTION guard_theme_history_day_plan() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE r episode_run; expected_targets jsonb; expected_retirements jsonb;
BEGIN
 PERFORM history_running_day(NEW.parent_id,NEW.day_index);
 SELECT * INTO STRICT r FROM episode_run WHERE id=NEW.episode_run_id AND sealed;
 IF NEW.content->>'content_hash' IS DISTINCT FROM NEW.content_hash
  OR (NEW.content->>'day_index')::integer IS DISTINCT FROM NEW.day_index
  OR (NEW.content->>'episode_run_id')::uuid IS DISTINCT FROM NEW.episode_run_id
  OR NEW.content->>'episode_hash' IS DISTINCT FROM NEW.episode_hash OR r.content_hash<>NEW.episode_hash
  OR NOT EXISTS(SELECT 1 FROM theme_history_work w JOIN theme_history_child_result receipt USING(parent_id,work_key)
    WHERE w.parent_id=NEW.parent_id AND w.day_index=NEW.day_index AND w.kind='theme_episodes'
      AND receipt.child_id=r.id AND receipt.result_hash=r.content_hash) THEN
  RAISE EXCEPTION 'history day plan has no confirmed episode' USING ERRCODE='23514'; END IF;
 SELECT coalesce(jsonb_agg(target ORDER BY target->>'episode_id'),'[]'::jsonb) INTO expected_targets FROM (
  SELECT jsonb_build_object('episode_id',s->'episode_id','snapshot_id',s->'snapshot_id','candidate',true,'retired',false) target
   FROM jsonb_array_elements(r.step->'snapshots') s
  UNION ALL
  SELECT jsonb_build_object('episode_id',a->'episode_id','snapshot_id',a->'last_snapshot_id',
    'candidate',CASE WHEN a->>'coverage'='complete' THEN 'false'::jsonb ELSE 'null'::jsonb END,
    'retired',a->'continuation_expired') FROM jsonb_array_elements(r.step->'absences') a
 ) expected;
 SELECT coalesce(jsonb_agg(retirement ORDER BY retirement->>'episode_id'),'[]'::jsonb) INTO expected_retirements FROM (
  SELECT jsonb_build_object('episode_id',id,'reason','structurally_replaced') retirement
   FROM jsonb_array_elements(r.step->'replaced_episode_ids') id
  UNION ALL
  SELECT jsonb_build_object('episode_id',a->'episode_id','reason','continuation_expired')
   FROM jsonb_array_elements(r.step->'absences') a WHERE a->'continuation_expired'='true'::jsonb
 ) expected;
 IF NEW.content->'targets' IS DISTINCT FROM jsonb_build_object('targets',expected_targets,'retirements',expected_retirements) THEN
  RAISE EXCEPTION 'history day plan omits or changes episode candidates or retirements' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER theme_history_day_plan_guard BEFORE INSERT ON theme_history_day_plan
 FOR EACH ROW EXECUTE FUNCTION guard_theme_history_day_plan();

CREATE FUNCTION history_progress_cursor(p theme_history_progress) RETURNS jsonb
LANGUAGE sql IMMUTABLE AS $$
 SELECT jsonb_build_object('day_index',p.day_index,'phase',p.phase,'after_key',p.after_key,
   'micro_steps',p.micro_steps,'trigger_count',p.trigger_count)
$$;

-- At most 63 day-advance receipts per parent; the index also makes deferred
-- day/checkpoint verification independent of the total micro-step count.
CREATE UNIQUE INDEX theme_history_micro_day ON theme_history_micro_receipt
 (parent_id,((before_cursor->>'day_index')::integer))
 INCLUDE(generation)
 WHERE before_cursor->>'day_index' IS DISTINCT FROM after_cursor->>'day_index';

CREATE FUNCTION guard_theme_history_micro() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE j m1_job; p theme_history_progress; a jsonb; next_day integer; next_phase integer; old_phase integer;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=NEW.parent_id FOR UPDATE;
 SELECT * INTO STRICT p FROM theme_history_progress WHERE job_id=NEW.parent_id;
 a := NEW.after_cursor;
 next_day := (a->>'day_index')::integer;
 old_phase := array_position(ARRAY['episode','states','outcomes','seal'],p.phase);
 next_phase := array_position(ARRAY['episode','states','outcomes','seal'],a->>'phase');
 IF j.kind<>'theme_history' OR j.state<>'running' OR j.owner_token IS DISTINCT FROM NEW.owner_token
  OR j.generation<>NEW.generation OR j.lease_until<=clock_timestamp() OR j.deadline_at<=clock_timestamp()
  OR j.checkpoint<>p.day_index OR p.day_index>=j.total_units
  OR NEW.sequence<>p.micro_steps+1 OR NEW.before_cursor IS DISTINCT FROM history_progress_cursor(p)
  OR NOT EXISTS(SELECT 1 FROM m1_attempt attempt WHERE attempt.job_id=j.id AND attempt.generation=NEW.generation
    AND attempt.owner_token=NEW.owner_token AND attempt.ended_at IS NULL)
  OR (a->>'micro_steps')::bigint IS DISTINCT FROM NEW.sequence
  OR next_day IS NULL OR next_day NOT BETWEEN p.day_index AND p.day_index+1 OR next_day>j.total_units
  OR next_phase IS NULL OR (a->>'trigger_count')::bigint IS NULL
  OR (a->>'trigger_count')::bigint NOT BETWEEN p.trigger_count AND 200000
  OR (a->>'after_key' IS NOT NULL AND length(a->>'after_key') NOT BETWEEN 1 AND 128)
  OR a IS DISTINCT FROM jsonb_build_object('day_index',next_day,'phase',a->>'phase','after_key',a->>'after_key',
    'micro_steps',NEW.sequence,'trigger_count',(a->>'trigger_count')::bigint)
  OR (next_day=p.day_index AND (next_phase<old_phase OR next_phase>old_phase+1
    OR (next_phase=old_phase AND p.after_key IS NOT NULL AND (a->>'after_key' IS NULL OR a->>'after_key'<p.after_key))))
  OR (next_day=p.day_index+1 AND (p.phase<>'seal' OR a->>'after_key' IS NOT NULL
    OR a->>'phase' IS DISTINCT FROM (CASE WHEN next_day=j.total_units THEN 'seal' ELSE 'episode' END)
    OR NOT EXISTS(SELECT 1 FROM theme_history_day WHERE parent_id=j.id AND day_index=p.day_index))) THEN
  RAISE EXCEPTION 'history micro receipt is unfenced or skips its complete cursor' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER theme_history_micro_guard BEFORE INSERT ON theme_history_micro_receipt
 FOR EACH ROW EXECUTE FUNCTION guard_theme_history_micro();

CREATE FUNCTION guard_theme_history_progress() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_OP='DELETE' THEN RAISE EXCEPTION 'persistent history progress' USING ERRCODE='55000'; END IF;
 IF TG_OP='INSERT' THEN
  IF NEW.micro_steps<>0 OR NEW.day_index<>0 OR NEW.phase<>'episode' OR NEW.after_key IS NOT NULL
   OR NEW.trigger_count<>0 OR NEW.waiting_child_id IS NOT NULL THEN
   RAISE EXCEPTION 'history progress must begin at its initial cursor' USING ERRCODE='23514'; END IF;
  RETURN NEW;
 END IF;
 IF NEW.job_id<>OLD.job_id OR NEW.micro_steps<OLD.micro_steps OR NEW.day_index<OLD.day_index
  OR NEW.trigger_count<OLD.trigger_count
  OR (history_progress_cursor(NEW) IS DISTINCT FROM history_progress_cursor(OLD) AND NOT EXISTS(
    SELECT 1 FROM theme_history_micro_receipt r WHERE r.parent_id=NEW.job_id AND r.sequence=NEW.micro_steps
     AND r.sequence=OLD.micro_steps+1 AND r.before_cursor=history_progress_cursor(OLD)
     AND r.after_cursor=history_progress_cursor(NEW))) THEN
  RAISE EXCEPTION 'history cursor changes require the exact micro receipt' USING ERRCODE='23514'; END IF;
 -- Waiting/resume clocks are lifecycle metadata, not fabricated business progress.
 IF NEW.waiting_child_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM theme_history_child child
   WHERE child.parent_id=NEW.job_id AND child.child_id=NEW.waiting_child_id) THEN
  RAISE EXCEPTION 'history wait is not an owned registered child' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER theme_history_progress_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_history_progress
 FOR EACH ROW EXECUTE FUNCTION guard_theme_history_progress();

CREATE INDEX theme_history_outcome_versions ON theme_history_work(parent_id,trigger_day,episode_id,day_index)
 WHERE kind='theme_outcomes';

CREATE FUNCTION history_outcome_due(selected_parent uuid, selected_trigger_day integer, selected_day integer, selected_episode text)
RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT selected_trigger_day=selected_day
  OR selected_day=(SELECT total_units-1 FROM m1_job WHERE id=selected_parent)
  OR EXISTS(SELECT 1 FROM theme_history_work initial
    JOIN theme_history_child_result receipt USING(parent_id,work_key)
    JOIN theme_outcome_run run ON run.id=receipt.child_id AND run.sealed
    JOIN theme_outcome_plan plan ON plan.plan_hash=run.plan_hash
    JOIN theme_history_source source ON source.job_id=initial.parent_id AND source.ordinal=selected_day,
    LATERAL jsonb_array_elements(plan.content->'windows') horizon_window
    WHERE initial.parent_id=selected_parent AND initial.kind='theme_outcomes'
      AND initial.day_index=selected_trigger_day AND initial.trigger_day=selected_trigger_day AND initial.episode_id=selected_episode
      AND horizon_window->>'end_date'=source.content->>'session_date')
$$;

CREATE FUNCTION history_child_reference(w theme_history_work, r theme_history_child_result)
RETURNS jsonb LANGUAGE sql IMMUTABLE AS $$
 SELECT jsonb_build_object('work_key',w.work_key,'episode_id',w.episode_id,'trigger_day',w.trigger_day,
  'receipt',jsonb_build_object('child_id',r.child_id,'result_hash',r.result_hash,
    'snapshot_hash',r.snapshot_hash,'plan_hash',r.plan_hash),
  'state_window',CASE WHEN w.kind='theme_states' THEN w.content#>'{child,plan,window}' ELSE 'null'::jsonb END)
$$;

CREATE FUNCTION guard_theme_history_day() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE p theme_history_progress; dp theme_history_day_plan; d theme_history_source;
 expected_episode jsonb; expected_states jsonb; expected_outcomes jsonb; actual_states jsonb; actual_outcomes jsonb;
BEGIN
 PERFORM history_running_day(NEW.parent_id,NEW.day_index);
 SELECT * INTO STRICT p FROM theme_history_progress WHERE job_id=NEW.parent_id;
 SELECT * INTO STRICT dp FROM theme_history_day_plan WHERE parent_id=NEW.parent_id AND day_index=NEW.day_index;
 SELECT * INTO STRICT d FROM theme_history_source WHERE job_id=NEW.parent_id AND ordinal=NEW.day_index;
 IF p.phase<>'seal' OR (NEW.content->>'parent_id')::uuid IS DISTINCT FROM NEW.parent_id
  OR (NEW.content->>'day_index')::integer IS DISTINCT FROM NEW.day_index
  OR NEW.content->>'content_hash' IS DISTINCT FROM NEW.content_hash
  OR NEW.content->>'source_hash' IS DISTINCT FROM d.content_hash
  OR NEW.content->>'day_plan_hash' IS DISTINCT FROM dp.content_hash
  OR jsonb_typeof(NEW.content->'states') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.content->'outcomes') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.content->'limitations') IS DISTINCT FROM 'array'
  OR EXISTS(SELECT 1 FROM theme_history_work w LEFT JOIN theme_history_child_result receipt USING(parent_id,work_key)
    WHERE w.parent_id=NEW.parent_id AND w.day_index=NEW.day_index AND receipt.child_id IS NULL)
  OR (SELECT count(*) FROM theme_history_work w WHERE w.parent_id=NEW.parent_id
      AND w.day_index=NEW.day_index AND w.kind='theme_states')<>jsonb_array_length(dp.content#>'{targets,targets}')
 THEN RAISE EXCEPTION 'history day is not complete or differs from its source' USING ERRCODE='23514'; END IF;
 -- Every observed candidate is retained, including unmapped/insufficient rows.
 -- Initial plans, not trigger-date arithmetic, determine the later horizon days.
 IF EXISTS(SELECT 1 FROM theme_history_work trigger
   WHERE trigger.parent_id=NEW.parent_id AND trigger.kind='theme_states' AND trigger.day_index<=NEW.day_index
    AND trigger.content#>'{child,target,candidate}'='true'::jsonb
    AND history_outcome_due(NEW.parent_id,trigger.day_index,NEW.day_index,trigger.episode_id)
    AND NOT EXISTS(SELECT 1 FROM theme_history_work outcome WHERE outcome.parent_id=NEW.parent_id
      AND outcome.kind='theme_outcomes' AND outcome.day_index=NEW.day_index
      AND outcome.trigger_day=trigger.day_index AND outcome.episode_id=trigger.episode_id))
  OR EXISTS(SELECT 1 FROM theme_history_work outcome WHERE outcome.parent_id=NEW.parent_id
    AND outcome.kind='theme_outcomes' AND outcome.day_index=NEW.day_index
    AND NOT history_outcome_due(NEW.parent_id,outcome.trigger_day,NEW.day_index,outcome.episode_id)) THEN
  RAISE EXCEPTION 'history day omits a due outcome or adds an unscheduled version' USING ERRCODE='23514'; END IF;
 SELECT history_child_reference(w,r) INTO STRICT expected_episode FROM theme_history_work w
  JOIN theme_history_child_result r USING(parent_id,work_key)
  WHERE w.parent_id=NEW.parent_id AND w.day_index=NEW.day_index AND w.kind='theme_episodes';
 SELECT coalesce(jsonb_agg(history_child_reference(w,r) ORDER BY w.work_key),'[]'::jsonb) INTO expected_states
  FROM theme_history_work w JOIN theme_history_child_result r USING(parent_id,work_key)
  WHERE w.parent_id=NEW.parent_id AND w.day_index=NEW.day_index AND w.kind='theme_states';
 SELECT coalesce(jsonb_agg(history_child_reference(w,r) ORDER BY w.work_key),'[]'::jsonb) INTO expected_outcomes
  FROM theme_history_work w JOIN theme_history_child_result r USING(parent_id,work_key)
  WHERE w.parent_id=NEW.parent_id AND w.day_index=NEW.day_index AND w.kind='theme_outcomes';
 SELECT coalesce(jsonb_agg(value ORDER BY value->>'work_key'),'[]'::jsonb) INTO actual_states
  FROM jsonb_array_elements(NEW.content->'states');
 SELECT coalesce(jsonb_agg(value ORDER BY value->>'work_key'),'[]'::jsonb) INTO actual_outcomes
  FROM jsonb_array_elements(NEW.content->'outcomes');
 IF NEW.content->'episode' IS DISTINCT FROM expected_episode OR actual_states<>expected_states OR actual_outcomes<>expected_outcomes THEN
  RAISE EXCEPTION 'history day child references differ from complete work receipts' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER theme_history_day_guard BEFORE INSERT ON theme_history_day
 FOR EACH ROW EXECUTE FUNCTION guard_theme_history_day();

CREATE FUNCTION check_theme_history_completion(selected_parent uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE j m1_job; p theme_history_progress; latest theme_history_micro_receipt; day_count bigint;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_parent;
 IF j.kind<>'theme_history' THEN RETURN; END IF;
 SELECT * INTO p FROM theme_history_progress WHERE job_id=selected_parent;
 IF NOT FOUND OR NOT EXISTS(SELECT 1 FROM theme_history_intent WHERE job_id=selected_parent) THEN
  RAISE EXCEPTION 'history job has no frozen intent or progress' USING ERRCODE='23514'; END IF;
 SELECT * INTO latest FROM theme_history_micro_receipt WHERE parent_id=selected_parent ORDER BY sequence DESC LIMIT 1;
 -- Receipts can only append at old progress + 1; progress cannot skip or delete
 -- one. The indexed maximum therefore proves the count without rescanning up
 -- to two million immutable rows on every heartbeat.
 IF (p.micro_steps=0 AND latest.sequence IS NOT NULL)
  OR (p.micro_steps>0 AND (latest.sequence IS DISTINCT FROM p.micro_steps
    OR latest.after_cursor IS DISTINCT FROM history_progress_cursor(p))) THEN
  RAISE EXCEPTION 'history micro receipts and committed cursor differ' USING ERRCODE='23514'; END IF;
 SELECT count(*) INTO day_count FROM theme_history_day WHERE parent_id=selected_parent;
 IF j.checkpoint<>day_count OR p.day_index<>day_count
  OR (j.state='succeeded') IS DISTINCT FROM (day_count=j.total_units)
  OR (day_count=j.total_units AND (p.phase<>'seal' OR p.after_key IS NOT NULL))
  OR (SELECT count(*) FROM m1_committed_unit WHERE job_id=selected_parent)<>day_count
  OR EXISTS(SELECT 1 FROM theme_history_day d WHERE d.parent_id=selected_parent AND
    (d.day_index>=day_count OR NOT EXISTS(SELECT 1 FROM m1_committed_unit unit
      JOIN theme_history_micro_receipt receipt ON receipt.parent_id=unit.job_id
       AND (receipt.before_cursor->>'day_index')::integer=unit.ordinal
       AND receipt.before_cursor->>'day_index' IS DISTINCT FROM receipt.after_cursor->>'day_index'
      WHERE unit.job_id=selected_parent AND unit.ordinal=d.day_index
       AND receipt.generation=unit.generation AND (receipt.after_cursor->>'day_index')::integer=d.day_index+1)))
  OR EXISTS(SELECT 1 FROM m1_committed_unit unit WHERE unit.job_id=selected_parent AND
    (unit.ordinal<0 OR unit.ordinal>=day_count
      OR num_nonnulls(unit.input_unit_id,unit.news_run_id,unit.market_run_id,unit.report_id,unit.theme_run_id,
        unit.member_run_id,unit.episode_run_id,unit.state_run_id,unit.outcome_run_id)<>0))
  OR (SELECT count(*) FROM theme_history_micro_receipt receipt WHERE receipt.parent_id=selected_parent
    AND receipt.before_cursor->>'day_index' IS DISTINCT FROM receipt.after_cursor->>'day_index')<>day_count THEN
  RAISE EXCEPTION 'history checkpoint, sealed days and completion receipts differ' USING ERRCODE='23514'; END IF;
END; $$;

CREATE FUNCTION check_theme_history_parent_row() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 PERFORM check_theme_history_completion(NEW.parent_id);
 RETURN NULL;
END; $$;
CREATE FUNCTION check_theme_history_job_row() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_OP='UPDATE' AND TG_TABLE_NAME='theme_history_progress' THEN
  IF history_progress_cursor(NEW) IS NOT DISTINCT FROM history_progress_cursor(OLD) THEN RETURN NULL; END IF;
 END IF;
 PERFORM check_theme_history_completion(NEW.job_id);
 RETURN NULL;
END; $$;
CREATE FUNCTION check_theme_history_m1_row() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_OP='UPDATE' THEN
  IF NEW.checkpoint=OLD.checkpoint AND NEW.state<>'succeeded' THEN RETURN NULL; END IF;
 END IF;
 IF NEW.kind='theme_history' THEN PERFORM check_theme_history_completion(NEW.id); END IF;
 RETURN NULL;
END; $$;

CREATE CONSTRAINT TRIGGER theme_history_micro_complete AFTER INSERT ON theme_history_micro_receipt
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_theme_history_parent_row();
CREATE CONSTRAINT TRIGGER theme_history_day_complete AFTER INSERT ON theme_history_day
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_theme_history_parent_row();
CREATE CONSTRAINT TRIGGER theme_history_progress_complete AFTER INSERT OR UPDATE ON theme_history_progress
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_theme_history_job_row();
CREATE CONSTRAINT TRIGGER theme_history_m1_insert_complete AFTER INSERT ON m1_job
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN(NEW.kind='theme_history')
 EXECUTE FUNCTION check_theme_history_m1_row();
CREATE CONSTRAINT TRIGGER theme_history_m1_complete AFTER UPDATE ON m1_job
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
 WHEN(NEW.kind='theme_history' AND (NEW.checkpoint IS DISTINCT FROM OLD.checkpoint OR NEW.state='succeeded'))
 EXECUTE FUNCTION check_theme_history_m1_row();
CREATE CONSTRAINT TRIGGER theme_history_unit_complete AFTER INSERT ON m1_committed_unit
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_theme_history_job_row();
