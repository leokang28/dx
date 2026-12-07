-- Expand content/producer versions without changing any original row or clock.
ALTER TABLE validation_holdout_scan DROP CONSTRAINT validation_holdout_scan_producer_version_check;
ALTER TABLE validation_holdout_scan ADD CONSTRAINT validation_holdout_scan_producer_version_check
 CHECK(producer_version IN ('m4-validation-holdout-encoding-v1','m4-validation-holdout-encoding-v2'));

CREATE OR REPLACE FUNCTION guard_validation_holdout_scan() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 -- Same order as the future atomic writer. The original token is never replaced.
 PERFORM 1 FROM m1_job WHERE id=NEW.job_id AND kind='research_validation' FOR UPDATE;
 IF NOT FOUND THEN RAISE EXCEPTION 'scan has no original validation parent' USING ERRCODE='23514'; END IF;
 PERFORM lock_validation_history(NEW.snapshot_revision);
 IF EXISTS(SELECT 1 FROM validation_holdout_start WHERE job_id=NEW.job_id)
 THEN RAISE EXCEPTION 'cannot append a scan to an existing first evaluation' USING ERRCODE='23514'; END IF;
 IF NOT coalesce((NEW.content->>'version'='m4-validation-history-scan-v1' AND NEW.producer_version='m4-validation-holdout-encoding-v1') OR (NEW.content->>'version'='m4-validation-history-scan-v2' AND NEW.producer_version='m4-validation-holdout-encoding-v2'),false)
  OR (NEW.content->>'version'='m4-validation-history-scan-v2' AND jsonb_typeof(NEW.content->'prior_scans') IS DISTINCT FROM 'array')
  OR (NEW.content->>'version'='m4-validation-history-scan-v1' AND NEW.content ? 'prior_scans')
  OR NEW.content->>'content_hash' IS DISTINCT FROM NEW.content_hash
  OR NEW.content->>'producer_version' IS DISTINCT FROM NEW.producer_version
  OR NEW.content->>'producer_build_fingerprint' IS DISTINCT FROM NEW.producer_build_fingerprint
  OR (NEW.content#>>'{identity,protocol_id}')::uuid IS DISTINCT FROM NEW.job_id
  OR NEW.content#>>'{identity,protocol_hash}' IS DISTINCT FROM NEW.protocol_hash
  OR NEW.content#>>'{identity,scope_hash}' IS DISTINCT FROM NEW.scope_hash
  OR NEW.content->>'inventory_hash' IS DISTINCT FROM NEW.inventory_hash
  OR NEW.content->>'ledger_hash' IS DISTINCT FROM NEW.ledger_hash
  OR (NEW.content->>'snapshot_revision')::bigint IS DISTINCT FROM NEW.snapshot_revision
  OR (NEW.content->>'snapshot_read_at')::timestamptz IS DISTINCT FROM NEW.snapshot_read_at
  OR NOT coalesce(NEW.content->>'history_hash' ~ '^[0-9a-f]{64}$',false)
  OR NOT coalesce(NEW.content->>'source_history_hash' ~ '^[0-9a-f]{64}$',false)
  OR NEW.content->'internal_scan_complete' IS DISTINCT FROM 'true'::jsonb
  OR NEW.content->'external_access_attested' IS DISTINCT FROM 'false'::jsonb
  OR jsonb_typeof(NEW.content->'source_counts') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.content->'use_counts') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.content->'source_states') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.content->'records') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.content->'children') IS DISTINCT FROM 'object'
  OR jsonb_typeof(NEW.content->'child_relations') IS DISTINCT FROM 'array'
  OR jsonb_typeof(NEW.content->'prior_ledgers') IS DISTINCT FROM 'array'
 THEN RAISE EXCEPTION 'scan differs from its original identity or complete versioned document' USING ERRCODE='23514'; END IF;
 NEW.recorded_at:=clock_timestamp();
 IF NEW.snapshot_read_at>NEW.recorded_at
 THEN RAISE EXCEPTION 'scan snapshot is later than its actual storage' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;

CREATE FUNCTION check_validation_scan_references() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.content->>'version'<>'m4-validation-history-scan-v2' THEN RETURN NEW; END IF;
 IF jsonb_array_length(NEW.content->'prior_scans')<>jsonb_array_length(NEW.content->'prior_ledgers')
  OR jsonb_array_length(NEW.content->'prior_scans')>262144
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content->'prior_scans') WITH ORDINALITY ref(r,n)
   LEFT JOIN jsonb_array_elements(NEW.content->'prior_ledgers') WITH ORDINALITY prior(p,m) ON m=n
   LEFT JOIN validation_holdout_start h ON h.job_id=(r->>'job_id')::uuid
   LEFT JOIN validation_holdout_scan s ON s.job_id=h.job_id
   WHERE jsonb_typeof(r) IS DISTINCT FROM 'object'
    OR NOT (r ?& ARRAY['job_id','protocol_hash','inventory_hash','ledger_hash','first_evaluation_at','scan'])
    OR (r-ARRAY['job_id','protocol_hash','inventory_hash','ledger_hash','first_evaluation_at','scan'])<>'{}'::jsonb
    OR p IS NULL OR r->>'job_id' IS DISTINCT FROM p->>'job_id' OR r->>'ledger_hash' IS DISTINCT FROM p->>'content_hash'
    OR h.job_id IS NULL OR h.protocol_hash IS DISTINCT FROM r->>'protocol_hash'
    OR h.inventory_hash IS DISTINCT FROM r->>'inventory_hash' OR h.content_hash IS DISTINCT FROM r->>'ledger_hash'
    OR h.reserved_at IS DISTINCT FROM (r->>'first_evaluation_at')::timestamptz OR h.reserved_at>NEW.snapshot_read_at
    OR h.scan_hash IS DISTINCT FROM r#>>'{scan,content_hash}' OR s.content_hash IS DISTINCT FROM r#>>'{scan,content_hash}'
    OR s.producer_version IS DISTINCT FROM r#>>'{scan,producer_version}'
    OR s.producer_build_fingerprint IS DISTINCT FROM r#>>'{scan,producer_build_fingerprint}'
    OR s.snapshot_revision IS DISTINCT FROM (r#>>'{scan,snapshot_revision}')::bigint
    OR s.snapshot_read_at IS DISTINCT FROM (r#>>'{scan,snapshot_read_at}')::timestamptz
    OR s.recorded_at IS DISTINCT FROM (r#>>'{scan,recorded_at}')::timestamptz
    OR CASE WHEN h.scan_hash IS NULL THEN r->'scan' IS DISTINCT FROM 'null'::jsonb ELSE
       jsonb_typeof(r->'scan') IS DISTINCT FROM 'object'
       OR NOT ((r->'scan') ?& ARRAY['content_hash','producer_version','producer_build_fingerprint','snapshot_revision','snapshot_read_at','recorded_at'])
       OR ((r->'scan')-ARRAY['content_hash','producer_version','producer_build_fingerprint','snapshot_revision','snapshot_read_at','recorded_at'])<>'{}'::jsonb
       OR s.snapshot_revision>=NEW.snapshot_revision OR s.snapshot_read_at>s.recorded_at OR s.recorded_at>h.reserved_at
       OR h.content->'incomplete_reasons' IS DISTINCT FROM '[]'::jsonb END)
 THEN RAISE EXCEPTION 'scan lacks complete original physical scan references' USING ERRCODE='23514'; END IF;

 -- Compare multisets, preserving every legacy claim/reason and rejecting duplicate
 -- transcriptions of scans. Physical/current sources and reservations remain separate.
 IF EXISTS (
  WITH legacy AS (
   SELECT n-1 reservation_index,h.content FROM jsonb_array_elements(NEW.content->'prior_scans') WITH ORDINALITY ref(r,n)
   JOIN validation_holdout_start h ON h.job_id=(r->>'job_id')::uuid WHERE r->'scan'='null'::jsonb
  ), expected AS (
   SELECT reservation_index,'unverified_recorded_use'::text kind,n-1 item_index,
    u#>'{facts,original_stage}' stage,coalesce(u->>'unknown_reason','recorded_use_is_not_certified_by_physical_restoration') reason,
    'unknown'::text certainty,'unknown_use'::text use_kind,'null'::jsonb used_at,'null'::jsonb owner
   FROM legacy CROSS JOIN LATERAL jsonb_array_elements(content->'uses') WITH ORDINALITY item(u,n)
   UNION ALL
   SELECT reservation_index,'recorded_incomplete_reason',n-1,'null'::jsonb,u#>>'{}','unknown','unknown_use','null'::jsonb,'null'::jsonb
   FROM legacy CROSS JOIN LATERAL jsonb_array_elements(content->'incomplete_reasons') WITH ORDINALITY item(u,n)
  ), actual AS (
   SELECT (r#>>'{origin,origin,reservation_index}')::bigint,r#>>'{origin,origin,kind}',
    coalesce(r#>>'{origin,origin,use_index}',r#>>'{origin,origin,reason_index}')::bigint,
    r#>'{facts,original_stage}',r->>'unknown_reason',r->>'certainty',r#>>'{facts,kind}',r#>'{facts,used_at}',r#>'{facts,owner}'
   FROM jsonb_array_elements(NEW.content->'records') r WHERE r#>>'{origin,kind}'='gap'
    AND r#>>'{origin,origin,kind}' IN ('unverified_recorded_use','recorded_incomplete_reason')
  )
  (SELECT * FROM expected EXCEPT ALL SELECT * FROM actual)
  UNION ALL (SELECT * FROM actual EXCEPT ALL SELECT * FROM expected)
 ) THEN RAISE EXCEPTION 'scan changed complete legacy unknown declarations' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE CONSTRAINT TRIGGER validation_scan_references_complete AFTER INSERT ON validation_holdout_scan
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_scan_references();
