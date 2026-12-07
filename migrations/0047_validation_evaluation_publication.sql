-- Typed publication opts a source into the complete page/receipt contract.
-- Existing preparation facts and structural receipts are not backfilled or reclassified.
CREATE TABLE validation_evaluation_publication_source (
 job_id uuid NOT NULL,
 source_ordinal integer NOT NULL,
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 source_bytes bigint NOT NULL CHECK(source_bytes BETWEEN 0 AND 2147483648),
 reference_visits bigint NOT NULL CHECK(reference_visits BETWEEN 0 AND 268435456),
 workspace_peak_bytes integer NOT NULL CHECK(workspace_peak_bytes BETWEEN 1 AND 134217728),
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,source_ordinal),
 FOREIGN KEY(job_id,source_ordinal) REFERENCES validation_evaluation_source(job_id,source_ordinal),
 FOREIGN KEY(job_id,source_ordinal) REFERENCES validation_statistics_source(job_id,ordinal),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation)
);
CREATE TABLE validation_evaluation_page_publication (
 job_id uuid NOT NULL,
 source_ordinal integer NOT NULL,
 page_ordinal integer NOT NULL,
 unit_ordinal integer NOT NULL,
 unit_hash text NOT NULL,
 content_hash text NOT NULL,
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,source_ordinal,page_ordinal),
 UNIQUE(job_id,unit_ordinal),
 FOREIGN KEY(job_id,source_ordinal) REFERENCES validation_evaluation_publication_source(job_id,source_ordinal),
 FOREIGN KEY(job_id,source_ordinal,page_ordinal) REFERENCES validation_evaluation_page(job_id,source_ordinal,ordinal),
 FOREIGN KEY(job_id,unit_ordinal,unit_hash) REFERENCES validation_statistics_unit(job_id,ordinal,content_hash),
 FOREIGN KEY(job_id,unit_ordinal) REFERENCES validation_statistics_receipt(job_id,ordinal) DEFERRABLE INITIALLY DEFERRED,
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation)
);
CREATE TABLE validation_evaluation_scan_publication (
 job_id uuid NOT NULL,
 source_ordinal integer NOT NULL,
 content_hash text NOT NULL,
 generation bigint NOT NULL,
 owner_token uuid NOT NULL,
 source_bytes bigint NOT NULL CHECK(source_bytes BETWEEN 0 AND 2147483648),
 reference_visits bigint NOT NULL CHECK(reference_visits BETWEEN 0 AND 268435456),
 workspace_peak_bytes integer NOT NULL CHECK(workspace_peak_bytes BETWEEN 1 AND 134217728),
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(job_id,source_ordinal),
 FOREIGN KEY(job_id,source_ordinal) REFERENCES validation_evaluation_publication_source(job_id,source_ordinal),
 FOREIGN KEY(job_id,source_ordinal) REFERENCES validation_evaluation_scan(job_id,source_ordinal),
 FOREIGN KEY(job_id,generation) REFERENCES m1_attempt(job_id,generation)
);
CREATE TRIGGER validation_evaluation_publication_source_immutable BEFORE UPDATE OR DELETE ON validation_evaluation_publication_source
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER validation_evaluation_page_publication_immutable BEFORE UPDATE OR DELETE ON validation_evaluation_page_publication
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER validation_evaluation_scan_publication_immutable BEFORE UPDATE OR DELETE ON validation_evaluation_scan_publication
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

-- All writers hold the original parent lock. VOLATILE sees preceding inserts in the same command.
-- At most 16 source anchors/scans and the original bounded receipt prefix are inspected.
CREATE FUNCTION validation_statistics_publication_usage(selected_job uuid)
 RETURNS TABLE(source_bytes bigint,reference_visits bigint,workspace_peak_bytes integer,generation bigint,recorded_at timestamptz)
 LANGUAGE sql VOLATILE AS $$
 SELECT max(x.source_bytes),max(x.reference_visits),max(x.workspace_peak_bytes),max(x.generation),max(x.recorded_at)
 FROM (
  SELECT source_bytes,reference_visits,workspace_peak_bytes,generation,recorded_at
   FROM validation_statistics_plan WHERE job_id=selected_job
  UNION ALL
  (SELECT source_bytes,reference_visits,workspace_peak_bytes,generation,committed_at
   FROM validation_statistics_receipt WHERE job_id=selected_job ORDER BY ordinal DESC LIMIT 1)
  UNION ALL
  SELECT source_bytes,reference_visits,workspace_peak_bytes,generation,recorded_at
   FROM validation_evaluation_publication_source WHERE job_id=selected_job
  UNION ALL
  SELECT source_bytes,reference_visits,workspace_peak_bytes,generation,recorded_at
   FROM validation_evaluation_scan_publication WHERE job_id=selected_job
  UNION ALL
  SELECT 0::bigint,0::bigint,0,generation,recorded_at
   FROM validation_evaluation_page_publication WHERE job_id=selected_job
 ) x;
$$;
CREATE FUNCTION guard_validation_evaluation_publication_usage() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE previous record;
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT previous FROM validation_statistics_publication_usage(NEW.job_id);
 NEW.recorded_at:=clock_timestamp();
 IF previous.source_bytes IS NULL OR NEW.source_bytes<previous.source_bytes
  OR NEW.reference_visits<previous.reference_visits OR NEW.workspace_peak_bytes<previous.workspace_peak_bytes
  OR NEW.generation<previous.generation OR NEW.recorded_at<previous.recorded_at
 THEN RAISE EXCEPTION 'evaluation publication cannot reset the shared execution budget or clock' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_evaluation_publication_source_usage BEFORE INSERT ON validation_evaluation_publication_source
 FOR EACH ROW EXECUTE FUNCTION guard_validation_evaluation_publication_usage();
CREATE TRIGGER validation_evaluation_scan_publication_usage BEFORE INSERT ON validation_evaluation_scan_publication
 FOR EACH ROW EXECUTE FUNCTION guard_validation_evaluation_publication_usage();

CREATE FUNCTION guard_validation_evaluation_publication_source() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE source validation_evaluation_source; original validation_statistics_source; s jsonb; pages integer;
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT source FROM validation_evaluation_source WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal;
 SELECT * INTO STRICT original FROM validation_statistics_source WHERE job_id=NEW.job_id AND ordinal=NEW.source_ordinal;
 s:=original.content->'source';
 IF original.outcome<>'published' OR original.comparison_job_id<>source.comparison_job_id
  OR s->>'scenario_id' IS DISTINCT FROM source.scenario_id
  OR s->>'source_hash' IS DISTINCT FROM source.identity->>'source_hash'
  OR s->'comparison' IS DISTINCT FROM source.comparison_context
  OR (s#>>'{original_counts,registered}')::integer IS DISTINCT FROM source.registered_samples
  OR jsonb_array_length(s#>'{directory,pages}') IS DISTINCT FROM source.expected_pages
  OR source.recorded_at>clock_timestamp()
 THEN RAISE EXCEPTION 'evaluation publication differs from complete original statistics source' USING ERRCODE='23514'; END IF;
 SELECT count(*) INTO pages FROM validation_statistics_unit WHERE job_id=NEW.job_id
  AND content#>>'{work,kind}'='evaluation_page' AND (content#>>'{work,source_index}')::integer=NEW.source_ordinal;
 IF pages<>source.expected_pages OR EXISTS(
  SELECT 1 FROM validation_statistics_unit WHERE job_id=NEW.job_id
   AND content#>>'{work,kind}'='evaluation_page' AND (content#>>'{work,source_index}')::integer=NEW.source_ordinal
   AND ((content#>>'{work,page_ordinal}')::integer NOT BETWEEN 0 AND source.expected_pages-1
    OR (content#>>'{work,first_sample}')::integer IS DISTINCT FROM (content#>>'{work,page_ordinal}')::integer*128
    OR (content#>>'{work,samples}')::integer IS DISTINCT FROM least(128,source.registered_samples-(content#>>'{work,first_sample}')::integer)))
 THEN RAISE EXCEPTION 'evaluation publication lost the original complete page units' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_evaluation_publication_source_guard BEFORE INSERT ON validation_evaluation_publication_source
 FOR EACH ROW EXECUTE FUNCTION guard_validation_evaluation_publication_source();

CREATE FUNCTION guard_validation_evaluation_page_publication() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE source validation_evaluation_publication_source; page validation_evaluation_page; unit validation_statistics_unit; previous record;
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT source FROM validation_evaluation_publication_source WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal;
 SELECT * INTO STRICT page FROM validation_evaluation_page WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal AND ordinal=NEW.page_ordinal;
 SELECT * INTO STRICT unit FROM validation_statistics_unit WHERE job_id=NEW.job_id AND ordinal=NEW.unit_ordinal;
 IF EXISTS(SELECT 1 FROM validation_evaluation_scan_publication WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal)
  OR NEW.page_ordinal<>(SELECT count(*) FROM validation_evaluation_page_publication WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal)
  OR NEW.unit_hash IS DISTINCT FROM unit.content_hash OR NEW.content_hash IS DISTINCT FROM page.content_hash
  OR unit.content->'work' IS DISTINCT FROM jsonb_build_object('kind','evaluation_page','source_index',NEW.source_ordinal,
      'page_ordinal',NEW.page_ordinal,'first_sample',page.first_sample,'samples',page.sample_count)
 THEN RAISE EXCEPTION 'evaluation publication is not the next original typed page' USING ERRCODE='23514'; END IF;
 NEW.recorded_at:=clock_timestamp();
 SELECT * INTO STRICT previous FROM validation_statistics_publication_usage(NEW.job_id);
 IF NEW.recorded_at<greatest(source.recorded_at,page.recorded_at)
  OR NEW.generation<previous.generation OR NEW.recorded_at<previous.recorded_at
 THEN RAISE EXCEPTION 'evaluation page publication clock or generation regressed' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER validation_evaluation_page_publication_guard BEFORE INSERT ON validation_evaluation_page_publication
 FOR EACH ROW EXECUTE FUNCTION guard_validation_evaluation_page_publication();

-- Bidirectional constraint: an opted-in EvaluationPage receipt and its typed body commit together.
CREATE FUNCTION check_validation_evaluation_receipt(selected_job uuid,selected_ordinal integer)
 RETURNS void LANGUAGE plpgsql AS $$
DECLARE unit validation_statistics_unit; receipt validation_statistics_receipt; page validation_evaluation_page_publication;
 source_index integer; kind text;
BEGIN
 SELECT * INTO STRICT unit FROM validation_statistics_unit WHERE job_id=selected_job AND ordinal=selected_ordinal;
 source_index:=(unit.content#>>'{work,source_index}')::integer; kind:=unit.content#>>'{work,kind}';
 IF NOT EXISTS(SELECT 1 FROM validation_evaluation_publication_source WHERE job_id=selected_job AND source_ordinal=source_index)
  THEN RETURN; END IF;
 IF kind='evaluation_page' THEN
  SELECT * INTO receipt FROM validation_statistics_receipt WHERE job_id=selected_job AND ordinal=selected_ordinal;
  SELECT * INTO page FROM validation_evaluation_page_publication WHERE job_id=selected_job AND unit_ordinal=selected_ordinal;
  IF receipt.job_id IS NULL OR page.job_id IS NULL OR page.source_ordinal<>source_index OR page.unit_hash<>receipt.unit_hash
   OR page.content_hash<>receipt.result_hash OR page.generation<>receipt.generation OR page.owner_token<>receipt.owner_token
   OR page.page_ordinal IS DISTINCT FROM (unit.content#>>'{work,page_ordinal}')::integer
  THEN RAISE EXCEPTION 'evaluation receipt and original typed page must commit together' USING ERRCODE='23514'; END IF;
 ELSIF kind IN ('source_raw_diagnostics','calibration','source_complete') THEN
  IF NOT EXISTS(SELECT 1 FROM validation_evaluation_scan_publication WHERE job_id=selected_job AND source_ordinal=source_index)
   THEN RAISE EXCEPTION 'source statistics require the complete typed evaluation scan' USING ERRCODE='23514'; END IF;
 END IF;
END; $$;
CREATE FUNCTION check_validation_evaluation_publication_source() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE existing record;
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 FOR existing IN SELECT r.ordinal FROM validation_statistics_receipt r JOIN validation_statistics_unit u USING(job_id,ordinal)
  WHERE r.job_id=NEW.job_id AND (u.content#>>'{work,source_index}')::integer=NEW.source_ordinal
 LOOP PERFORM check_validation_evaluation_receipt(NEW.job_id,existing.ordinal); END LOOP;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_evaluation_publication_source_complete AFTER INSERT ON validation_evaluation_publication_source
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_evaluation_publication_source();
CREATE FUNCTION check_validation_evaluation_page_publication() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 PERFORM check_validation_evaluation_receipt(NEW.job_id,NEW.unit_ordinal);
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_evaluation_page_publication_complete AFTER INSERT ON validation_evaluation_page_publication
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_evaluation_page_publication();
CREATE FUNCTION check_validation_evaluation_publication_receipt() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 PERFORM check_validation_evaluation_receipt(NEW.job_id,NEW.ordinal);
 IF EXISTS(SELECT 1 FROM validation_evaluation_publication_source WHERE job_id=NEW.job_id) THEN
  PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_evaluation_publication_receipt_complete AFTER INSERT ON validation_statistics_receipt
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_evaluation_publication_receipt();

-- This trigger runs after the existing receipt guard assigned its actual commit clock.
CREATE FUNCTION guard_validation_evaluation_receipt_usage() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE previous record;
BEGIN
 SELECT * INTO STRICT previous FROM validation_statistics_publication_usage(NEW.job_id);
 IF NEW.source_bytes<previous.source_bytes OR NEW.reference_visits<previous.reference_visits
  OR NEW.workspace_peak_bytes<previous.workspace_peak_bytes OR NEW.generation<previous.generation
  OR NEW.committed_at<previous.recorded_at
 THEN RAISE EXCEPTION 'statistics receipt cannot reset evaluation publication usage or clock' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER zz_validation_evaluation_receipt_usage BEFORE INSERT ON validation_statistics_receipt
 FOR EACH ROW EXECUTE FUNCTION guard_validation_evaluation_receipt_usage();

CREATE FUNCTION check_validation_evaluation_scan_publication() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE source validation_evaluation_source; scan validation_evaluation_scan;
BEGIN
 PERFORM validation_statistics_owner(NEW.job_id,NEW.generation,NEW.owner_token);
 SELECT * INTO STRICT source FROM validation_evaluation_source WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal;
 SELECT * INTO STRICT scan FROM validation_evaluation_scan WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal;
 IF NEW.content_hash IS DISTINCT FROM scan.content_hash OR NEW.recorded_at<scan.recorded_at
  OR source.expected_pages<>(SELECT count(*) FROM validation_evaluation_page_publication WHERE job_id=NEW.job_id AND source_ordinal=NEW.source_ordinal)
  OR EXISTS(SELECT 1 FROM validation_statistics_unit u LEFT JOIN validation_statistics_receipt r USING(job_id,ordinal)
     WHERE u.job_id=NEW.job_id AND (u.content#>>'{work,source_index}')::integer=NEW.source_ordinal
      AND u.content#>>'{work,kind}' IN ('original_day','evaluation_page')
      AND (r.job_id IS NULL OR r.committed_at>NEW.recorded_at))
 THEN RAISE EXCEPTION 'evaluation scan requires all original day/page work and typed page publications' USING ERRCODE='23514'; END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_evaluation_scan_publication_complete AFTER INSERT ON validation_evaluation_scan_publication
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_evaluation_scan_publication();
