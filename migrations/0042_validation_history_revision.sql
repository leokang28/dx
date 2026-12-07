-- A consistency token for immutable, system-internal research-use evidence.
-- Zero is an upgrade baseline, never a statement that old history is empty.
CREATE TABLE validation_history_revision (
 singleton boolean PRIMARY KEY CHECK(singleton),
 revision bigint NOT NULL CHECK(revision>=0)
);
INSERT INTO validation_history_revision VALUES(true,0);

CREATE FUNCTION guard_validation_history_revision() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_OP<>'UPDATE' THEN
  RAISE EXCEPTION 'persistent validation history revision' USING ERRCODE='55000';
 END IF;
 IF NEW.singleton IS DISTINCT FROM OLD.singleton OR NEW.revision IS DISTINCT FROM OLD.revision+1
 THEN RAISE EXCEPTION 'validation history revision must advance once' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_history_revision_guard BEFORE INSERT OR UPDATE OR DELETE ON validation_history_revision
 FOR EACH ROW EXECUTE FUNCTION guard_validation_history_revision();

-- One increment per nonempty statement, in the original writer transaction.
-- Heartbeats and M0-M3 receipts do not invalidate an immutable history scan.
CREATE FUNCTION advance_validation_history_revision() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE changed boolean;
BEGIN
 IF TG_TABLE_NAME='m1_committed_unit' THEN
  SELECT EXISTS(SELECT 1 FROM history_inserted n JOIN m1_job j ON j.id=n.job_id
   WHERE j.kind IN ('research_experiment','research_comparison','research_validation')) INTO changed;
 ELSE
  SELECT EXISTS(SELECT 1 FROM history_inserted) INTO changed;
 END IF;
 IF changed THEN
  UPDATE validation_history_revision SET revision=revision+1 WHERE singleton;
  IF NOT FOUND THEN RAISE EXCEPTION 'validation history revision missing' USING ERRCODE='23514'; END IF;
 END IF;
 RETURN NULL;
END; $$;
CREATE TRIGGER research_registration_history_revision AFTER INSERT ON research_intent
 REFERENCING NEW TABLE AS history_inserted FOR EACH STATEMENT EXECUTE FUNCTION advance_validation_history_revision();
CREATE TRIGGER comparison_registration_history_revision AFTER INSERT ON comparison_intent
 REFERENCING NEW TABLE AS history_inserted FOR EACH STATEMENT EXECUTE FUNCTION advance_validation_history_revision();
CREATE TRIGGER research_publication_history_revision AFTER INSERT ON m1_committed_unit
 REFERENCING NEW TABLE AS history_inserted FOR EACH STATEMENT EXECUTE FUNCTION advance_validation_history_revision();
CREATE TRIGGER validation_reservation_history_revision AFTER INSERT ON validation_holdout_start
 REFERENCING NEW TABLE AS history_inserted FOR EACH STATEMENT EXECUTE FUNCTION advance_validation_history_revision();

-- The caller reads the token and all history in ONE repeatable-read snapshot,
-- performs bounded preparation without this lock, then fences in its SHORT
-- final write transaction. The row lock lasts through commit/rollback. A changed
-- token (including a writer that was uncommitted during the scan) requires a new
-- complete scan; reusing old evidence with the latest token is invalid.
-- This function proves consistency only, not that its caller scanned history.
CREATE FUNCTION lock_validation_history(expected_revision bigint) RETURNS bigint LANGUAGE plpgsql AS $$
DECLARE actual bigint;
BEGIN
 IF expected_revision IS NULL OR expected_revision<0
 THEN RAISE EXCEPTION 'invalid validation history revision' USING ERRCODE='22023'; END IF;
 SELECT revision INTO STRICT actual FROM validation_history_revision WHERE singleton FOR UPDATE;
 IF actual<>expected_revision
 THEN RAISE EXCEPTION 'validation history changed; complete rescan required' USING ERRCODE='40001'; END IF;
 RETURN actual;
END; $$;
