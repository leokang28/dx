-- Preserve every legacy value and clock. NULL explicitly means no original scan evidence.
ALTER TABLE validation_holdout_start ADD COLUMN scan_hash text CHECK(scan_hash ~ '^[0-9a-f]{64}$');
ALTER TABLE validation_holdout_start ADD CONSTRAINT validation_start_scan_key UNIQUE(job_id,scan_hash);
CREATE TABLE validation_holdout_scan (
 job_id uuid PRIMARY KEY REFERENCES validation_intent(job_id),
 storage_version text NOT NULL CHECK(storage_version='m4-validation-history-scan-storage-v1'),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 protocol_hash text NOT NULL CHECK(protocol_hash ~ '^[0-9a-f]{64}$'),
 scope_hash text NOT NULL CHECK(scope_hash ~ '^[0-9a-f]{64}$'),
 inventory_hash text NOT NULL CHECK(inventory_hash ~ '^[0-9a-f]{64}$'),
 ledger_hash text NOT NULL CHECK(ledger_hash ~ '^[0-9a-f]{64}$'),
 producer_version text NOT NULL CHECK(producer_version='m4-validation-holdout-encoding-v1'),
 producer_build_fingerprint text NOT NULL CHECK(producer_build_fingerprint ~ '^[0-9a-f]{64}$'),
 snapshot_revision bigint NOT NULL CHECK(snapshot_revision>=0),
 snapshot_read_at timestamptz NOT NULL CHECK(isfinite(snapshot_read_at)),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456),
 recorded_at timestamptz NOT NULL DEFAULT clock_timestamp() CHECK(isfinite(recorded_at)),
 UNIQUE(job_id,content_hash),
 FOREIGN KEY(job_id,content_hash) REFERENCES validation_holdout_start(job_id,scan_hash) DEFERRABLE INITIALLY DEFERRED
);
ALTER TABLE validation_holdout_start ADD CONSTRAINT validation_start_scan_complete
 FOREIGN KEY(job_id,scan_hash) REFERENCES validation_holdout_scan(job_id,content_hash) DEFERRABLE INITIALLY DEFERRED;
CREATE TRIGGER validation_holdout_scan_immutable BEFORE UPDATE OR DELETE ON validation_holdout_scan
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE FUNCTION guard_validation_holdout_scan() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 -- Same order as the future atomic writer. The original token is never replaced.
 PERFORM 1 FROM m1_job WHERE id=NEW.job_id AND kind='research_validation' FOR UPDATE;
 IF NOT FOUND THEN RAISE EXCEPTION 'scan has no original validation parent' USING ERRCODE='23514'; END IF;
 PERFORM lock_validation_history(NEW.snapshot_revision);
 IF EXISTS(SELECT 1 FROM validation_holdout_start WHERE job_id=NEW.job_id)
 THEN RAISE EXCEPTION 'cannot append a scan to an existing first evaluation' USING ERRCODE='23514'; END IF;
 IF NEW.content->>'version' IS DISTINCT FROM 'm4-validation-history-scan-v1'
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
CREATE TRIGGER validation_holdout_scan_guard BEFORE INSERT ON validation_holdout_scan
 FOR EACH ROW EXECUTE FUNCTION guard_validation_holdout_scan();

-- Nullable usize diagnostics: null remains unknown, never silently zero.
CREATE FUNCTION validation_scan_count(v jsonb) RETURNS boolean LANGUAGE sql IMMUTABLE AS $$
 SELECT v='null'::jsonb OR (jsonb_typeof(v)='number' AND v::text ~ '^(0|[1-9][0-9]*)$'
  AND (v#>>'{}')::numeric<=18446744073709551615)
$$;

CREATE FUNCTION check_validation_holdout_scan() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE first_row validation_holdout_start; scope_row validation_observation_inventory;
 intent validation_intent; preparation validation_preparation; child_body jsonb;
 counts integer[]; use_counts integer[]; actual_sources integer[]; actual_uses integer[];
 expected_children bigint; stored_bytes bigint;
BEGIN
 SELECT * INTO STRICT first_row FROM validation_holdout_start WHERE job_id=NEW.job_id;
 -- The original lock excludes other transactions. The final check also rejects this
 -- transaction publishing additional history after preparing the scan. Only this start
 -- may advance the original revision; later transactions remain free to publish.
 IF (SELECT revision FROM validation_history_revision WHERE singleton) IS DISTINCT FROM NEW.snapshot_revision+1
 THEN RAISE EXCEPTION 'history changed within first-evaluation transaction; complete rescan required' USING ERRCODE='40001'; END IF;
 SELECT * INTO STRICT scope_row FROM validation_observation_inventory WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT intent FROM validation_intent WHERE job_id=NEW.job_id;
 SELECT * INTO STRICT preparation FROM validation_preparation WHERE job_id=NEW.job_id;
 IF first_row.scan_hash IS DISTINCT FROM NEW.content_hash
  OR first_row.content_hash IS DISTINCT FROM NEW.ledger_hash
  OR first_row.protocol_hash IS DISTINCT FROM NEW.protocol_hash
  OR first_row.scope_hash IS DISTINCT FROM NEW.scope_hash
  OR first_row.inventory_hash IS DISTINCT FROM NEW.inventory_hash
  OR NEW.recorded_at>first_row.reserved_at
  OR first_row.content->'incomplete_reasons' IS DISTINCT FROM '[]'::jsonb
 THEN RAISE EXCEPTION 'scan and first evaluation have different original roots or clocks' USING ERRCODE='23514'; END IF;
 IF jsonb_array_length(NEW.content->'source_counts')<>3 OR jsonb_array_length(NEW.content->'use_counts')<>4
  OR EXISTS(SELECT 1 FROM jsonb_array_elements((NEW.content->'source_counts')||(NEW.content->'use_counts')) c(v)
   WHERE NOT coalesce(jsonb_typeof(v)='number' AND v::text ~ '^(0|[1-9][0-9]*)$' AND (v#>>'{}')::numeric BETWEEN 0 AND 262144,false))
 THEN RAISE EXCEPTION 'scan lacks bounded complete section counts' USING ERRCODE='23514'; END IF;
 SELECT array_agg(value::int ORDER BY ordinal) INTO counts FROM jsonb_array_elements_text(NEW.content->'source_counts') WITH ORDINALITY a(value,ordinal);
 SELECT array_agg(value::int ORDER BY ordinal) INTO use_counts FROM jsonb_array_elements_text(NEW.content->'use_counts') WITH ORDINALITY a(value,ordinal);
 actual_sources:=ARRAY[(SELECT count(*)::int FROM (SELECT 1 FROM research_intent LIMIT 262145) bounded),
  (SELECT count(*)::int FROM (SELECT 1 FROM comparison_intent LIMIT 262145) bounded),
  (SELECT count(*)::int FROM (SELECT 1 FROM validation_holdout_start WHERE job_id<>NEW.job_id LIMIT 262145) bounded)];
 -- Compare the whole original source set. Unstarted validation parents are not prior uses.
 IF counts IS DISTINCT FROM actual_sources OR counts[1]+counts[2]+counts[3]<>first_row.expected_sources
  OR use_counts[1]+use_counts[2]+use_counts[3]+use_counts[4]<>first_row.expected_uses
  OR jsonb_array_length(NEW.content->'records')<>first_row.expected_uses
  OR jsonb_array_length(NEW.content->'source_states')<>first_row.expected_sources
 THEN RAISE EXCEPTION 'scan lacks bounded complete source or use counts' USING ERRCODE='23514'; END IF;
 -- Only after the bounded counts agree may full source identity checks run.
 IF (SELECT created_at FROM m1_job WHERE id=NEW.job_id)>NEW.snapshot_read_at
  OR EXISTS(SELECT 1 FROM validation_exposure_source s WHERE s.job_id=NEW.job_id
     AND ((s.content->>'registered_at')::timestamptz>NEW.snapshot_read_at
      OR EXISTS(SELECT 1 FROM jsonb_array_elements(s.content->'publications') p WHERE (p->>'committed_at')::timestamptz>NEW.snapshot_read_at)))
  OR EXISTS(SELECT 1 FROM validation_exposure_use WHERE job_id=NEW.job_id AND used_at>NEW.snapshot_read_at)
  OR EXISTS(SELECT 1 FROM validation_child_reservation WHERE job_id=NEW.job_id AND reserved_at>NEW.snapshot_read_at)
  OR EXISTS(WITH expected AS (
     SELECT job_id,0 section FROM research_intent UNION ALL SELECT job_id,1 FROM comparison_intent
     UNION ALL SELECT job_id,2 FROM validation_holdout_start WHERE job_id<>NEW.job_id
    ), ordered AS (SELECT job_id,row_number() OVER(ORDER BY section,job_id)-1 ordinal FROM expected)
    SELECT 1 FROM ordered e LEFT JOIN validation_exposure_source s ON s.job_id=NEW.job_id AND s.ordinal=e.ordinal
    WHERE s.evidence_job_id IS DISTINCT FROM e.job_id)
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content->'source_states') s(v)
   WHERE NOT coalesce(v#>>'{}' IN ('queued','running','retry_wait','succeeded','failed','cancelled') AND jsonb_typeof(v)='string',false))
 THEN RAISE EXCEPTION 'scan lacks the complete original sources or section records' USING ERRCODE='23514'; END IF;
 -- States above are original snapshot diagnostics; they need not equal current mutable state.
 SELECT ARRAY[count(*) FILTER(WHERE r#>>'{origin,kind}'='research'),count(*) FILTER(WHERE r#>>'{origin,kind}'='comparison'),
   count(*) FILTER(WHERE r#>>'{origin,kind}'='reservation'),count(*) FILTER(WHERE r#>>'{origin,kind}'='gap')]::integer[]
 INTO actual_uses FROM jsonb_array_elements(NEW.content->'records') r;
 IF actual_uses IS DISTINCT FROM use_counts
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content->'records') WITH ORDINALITY rec(r,n)
   LEFT JOIN validation_exposure_use u ON u.job_id=NEW.job_id AND u.ordinal=n-1
   LEFT JOIN validation_exposure_source s ON s.job_id=u.job_id AND s.ordinal=u.source_ordinal
   WHERE NOT (r ?& ARRAY['origin','job_id','evidence_unit','certainty','facts','physical_rows','label_counts','eligible_rows','scope_rows','used_rows','overlap_physical_rows','observations','unknown_reason'])
    OR jsonb_typeof(r->'origin') IS DISTINCT FROM 'object'
    OR (r->>'job_id')::uuid IS DISTINCT FROM u.evidence_job_id
    OR r->'evidence_unit' IS DISTINCT FROM u.content->'evidence_unit'
    OR r->'facts' IS DISTINCT FROM u.content->'facts'
    OR r->'observations' IS DISTINCT FROM u.content->'observations'
    OR r->'unknown_reason' IS DISTINCT FROM u.content->'unknown_reason'
    OR NOT coalesce(r->>'certainty' IN ('confirmed','not_executed','possible','unknown'),false)
    OR r#>>'{origin,kind}' IS DISTINCT FROM CASE WHEN n<=use_counts[1] THEN 'research'
      WHEN n<=use_counts[1]+use_counts[2] THEN 'comparison' WHEN n<=use_counts[1]+use_counts[2]+use_counts[3] THEN 'reservation' ELSE 'gap' END
    OR (r#>>'{origin,kind}'='research' AND (r#>>'{origin,use_index}')::bigint IS DISTINCT FROM n-1)
    OR (r#>>'{origin,kind}'='comparison' AND (r#>>'{origin,use_index}')::bigint IS DISTINCT FROM n-1-use_counts[1])
    OR s.content->>'job_kind' IS DISTINCT FROM CASE r#>>'{origin,kind}'
       WHEN 'research' THEN 'research_experiment' WHEN 'comparison' THEN 'research_comparison' WHEN 'reservation' THEN 'research_validation'
       WHEN 'gap' THEN CASE r#>>'{origin,origin,kind}' WHEN 'research_execution_or_read' THEN 'research_experiment'
        WHEN 'comparison_execution_or_read' THEN 'research_comparison' WHEN 'unverified_recorded_use' THEN 'research_validation'
        WHEN 'recorded_incomplete_reason' THEN 'research_validation' END END
    OR CASE r#>>'{origin,kind}'
      WHEN 'research' THEN (r#>>'{origin,source_index}')::int
      WHEN 'comparison' THEN counts[1]+(r#>>'{origin,source_index}')::int
      WHEN 'reservation' THEN counts[1]+counts[2]+(r#>>'{origin,source_index}')::int
      WHEN 'gap' THEN CASE r#>>'{origin,origin,kind}'
       WHEN 'research_execution_or_read' THEN (r#>>'{origin,origin,source_index}')::int
       WHEN 'comparison_execution_or_read' THEN counts[1]+(r#>>'{origin,origin,source_index}')::int
       WHEN 'unverified_recorded_use' THEN counts[1]+counts[2]+(r#>>'{origin,origin,reservation_index}')::int
       WHEN 'recorded_incomplete_reason' THEN counts[1]+counts[2]+(r#>>'{origin,origin,reservation_index}')::int END
     END IS DISTINCT FROM u.source_ordinal
    OR EXISTS(SELECT 1 FROM unnest(ARRAY['physical_rows','eligible_rows','scope_rows','used_rows','overlap_physical_rows']) k
     WHERE NOT coalesce(validation_scan_count(r->k),false))
    OR (r->>'certainty'='not_executed' AND (r->'used_rows' IS DISTINCT FROM '0'::jsonb OR r->'observations' IS DISTINCT FROM '[]'::jsonb))
    OR (r->>'certainty'='confirmed' AND (r#>'{facts,used_at}'='null'::jsonb OR r#>>'{facts,kind}'='unknown_use'))
    OR (r->>'certainty' IN ('possible','unknown') AND (r#>'{facts,used_at}' IS DISTINCT FROM 'null'::jsonb
      OR r#>>'{facts,kind}' IS DISTINCT FROM 'unknown_use' OR r#>'{facts,owner}' IS DISTINCT FROM 'null'::jsonb))
    OR CASE WHEN r->'label_counts'='null'::jsonb THEN false
       WHEN jsonb_typeof(r->'label_counts') IS DISTINCT FROM 'array' THEN true
       ELSE jsonb_array_length(r->'label_counts')<>3 OR EXISTS(SELECT 1 FROM jsonb_array_elements(r->'label_counts') c(v)
         WHERE v='null'::jsonb OR NOT coalesce(validation_scan_count(v),false)) END)
 THEN RAISE EXCEPTION 'scan diagnostics differ from the complete original use ledger' USING ERRCODE='23514'; END IF;
 IF jsonb_array_length(NEW.content->'prior_ledgers')<>counts[3]
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content->'prior_ledgers') WITH ORDINALITY old(p,n)
   LEFT JOIN validation_exposure_source s ON s.job_id=NEW.job_id AND s.ordinal=counts[1]+counts[2]+n-1
   LEFT JOIN validation_holdout_start h ON h.job_id=s.evidence_job_id
   WHERE h.job_id IS NULL OR (p->>'job_id')::uuid IS DISTINCT FROM h.job_id
    OR p->>'content_hash' IS DISTINCT FROM h.content_hash
    OR (p->>'source_index')::int IS DISTINCT FROM s.ordinal)
 THEN RAISE EXCEPTION 'scan lacks the original prior ledger references' USING ERRCODE='23514'; END IF;
 child_body:=NEW.content->'children';
 IF child_body->>'version' IS DISTINCT FROM 'm4-validation-history-children-v1'
  OR (child_body->>'protocol_id')::uuid IS DISTINCT FROM NEW.job_id
  OR child_body->>'protocol_hash' IS DISTINCT FROM NEW.protocol_hash
  OR child_body->>'inventory_hash' IS DISTINCT FROM NEW.inventory_hash
  OR child_body->>'preparation_hash' IS DISTINCT FROM preparation.content_hash
  OR (child_body->>'registered_at')::timestamptz IS DISTINCT FROM (SELECT created_at FROM m1_job WHERE id=NEW.job_id)
  OR NOT coalesce(child_body->>'content_hash' ~ '^[0-9a-f]{64}$',false)
  OR jsonb_typeof(child_body->'declarations') IS DISTINCT FROM 'array'
  OR jsonb_typeof(child_body->'reservations') IS DISTINCT FROM 'array'
 THEN RAISE EXCEPTION 'scan lacks the complete original child declaration' USING ERRCODE='23514'; END IF;
 IF jsonb_array_length(child_body->'declarations')<>intent.expected_sources
  OR jsonb_array_length(child_body->'reservations')<>first_row.expected_children
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(child_body->'declarations') WITH ORDINALITY d(v,n)
   LEFT JOIN validation_preparation_source p ON p.job_id=NEW.job_id AND p.ordinal=n-1
   LEFT JOIN validation_stage st ON st.job_id=p.job_id AND st.ordinal=p.ordinal
   LEFT JOIN validation_scenario sc ON sc.job_id=st.job_id AND sc.scenario_id=st.scenario_id
   WHERE p.ordinal IS NULL OR (v->>'source_index')::int IS DISTINCT FROM p.ordinal
    OR v->>'source_index_hash' IS DISTINCT FROM p.source_index_hash
    OR v->'selection' IS DISTINCT FROM coalesce(sc.declaration#>'{evaluation,source}',sc.declaration#>'{evaluation,alternative,source}'))
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(child_body->'reservations') WITH ORDINALITY d(v,n)
   LEFT JOIN (SELECT *,row_number() OVER(ORDER BY source_ordinal,kind COLLATE "C") n FROM validation_child_reservation WHERE job_id=NEW.job_id) c ON c.n=d.n
   WHERE c.kind IS NULL OR (v->>'source_ordinal')::int IS DISTINCT FROM c.source_ordinal
    OR v->>'kind' IS DISTINCT FROM c.kind OR v->>'intent_key' IS DISTINCT FROM c.intent_key
    OR v->>'build_fingerprint' IS DISTINCT FROM c.build_fingerprint
    OR (v->>'reserved_at')::timestamptz IS DISTINCT FROM c.reserved_at)
 THEN RAISE EXCEPTION 'scan child inventory differs from the original physical declaration' USING ERRCODE='23514'; END IF;
 SELECT count(*) INTO expected_children FROM validation_child_reservation c WHERE c.job_id=NEW.job_id
  OR EXISTS(SELECT 1 FROM validation_exposure_source s WHERE s.job_id=NEW.job_id AND s.evidence_job_id=c.job_id AND s.ordinal>=counts[1]+counts[2]);
 IF jsonb_array_length(NEW.content->'child_relations')<>expected_children
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content->'child_relations') r
   LEFT JOIN validation_child_reservation c ON c.job_id=(r->>'protocol_id')::uuid AND c.source_ordinal=(r->>'source_index')::int AND c.kind=r->>'kind'
   LEFT JOIN m1_job actual ON actual.kind=c.kind AND actual.intent_key=c.intent_key
   LEFT JOIN validation_holdout_start prior ON prior.job_id=c.job_id AND prior.job_id<>NEW.job_id
   WHERE c.kind IS NULL OR c.intent_key IS DISTINCT FROM r->>'intent_key'
    OR NOT (r ?& ARRAY['protocol_id','source_index','kind','intent_key','original_reserved_at','holdout_reserved_at','job_id','registered_at','first_result_at','issues','execution_ownership_attested'])
    OR c.reserved_at IS DISTINCT FROM (r->>'original_reserved_at')::timestamptz
    OR (r->>'holdout_reserved_at')::timestamptz IS DISTINCT FROM prior.reserved_at
    OR (r->>'job_id')::uuid IS DISTINCT FROM actual.id
    OR (r->>'registered_at')::timestamptz IS DISTINCT FROM actual.created_at
    OR (r->>'first_result_at')::timestamptz IS DISTINCT FROM (SELECT committed_at FROM m1_committed_unit WHERE job_id=actual.id AND ordinal=0)
    OR (c.job_id<>NEW.job_id AND NOT EXISTS(SELECT 1 FROM validation_exposure_source s WHERE s.job_id=NEW.job_id AND s.evidence_job_id=c.job_id AND s.ordinal>=counts[1]+counts[2]))
    OR r->'execution_ownership_attested' IS DISTINCT FROM 'false'::jsonb
    OR jsonb_typeof(r->'issues') IS DISTINCT FROM 'array'
    OR CASE WHEN jsonb_typeof(r->'issues')='array' THEN EXISTS(SELECT 1 FROM jsonb_array_elements_text(r->'issues') i(v)
      WHERE v NOT IN ('not_registered','build_mismatch','request_mismatch','source_mismatch','original_research_mismatch','before_child_reservation','before_holdout_reservation','holdout_not_reserved','first_result_unavailable')) ELSE false END)
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content->'child_relations') r GROUP BY r->>'protocol_id',r->>'source_index',r->>'kind' HAVING count(*)<>1)
 THEN RAISE EXCEPTION 'scan lacks all original child relations or invents execution authority' USING ERRCODE='23514'; END IF;
 -- Original combined physical allowance, including the complete new proof and its metadata.
 SELECT octet_length(first_row.content::text)::bigint+octet_length(scope_row.content::text)
  +octet_length(intent.payload::text)+octet_length(intent.parent_plan::text)+octet_length(preparation.content::text)
  +octet_length(to_jsonb(NEW)::text)+octet_length(first_row.scan_hash)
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
 INTO stored_bytes;
 IF stored_bytes>268435456 THEN RAISE EXCEPTION 'scan and complete original holdout exceed shared storage budget' USING ERRCODE='23514'; END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER validation_holdout_scan_complete AFTER INSERT ON validation_holdout_scan
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_validation_holdout_scan();
