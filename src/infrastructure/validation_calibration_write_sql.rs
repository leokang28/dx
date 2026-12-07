//! Bind one opaque preparation to its actual complete input and immutable published unit.
pub(in crate::infrastructure) const INPUT: &str = "WITH wanted AS (SELECT $3::text::jsonb AS b)
 SELECT s.identity=b#>'{input,identity}' AND s.comparison_context=b#>'{input,comparison}'
 AND s.comparison_job_id=(b#>>'{input,comparison,job_id}')::uuid
 AND s.registered_samples=(b#>>'{calibration,scan,original_counts,registered}')::int
 AND s.expected_pages=jsonb_array_length(b#>'{input,pages}')
 AND origin.recorded_at=(b#>>'{input,source_recorded_at}')::timestamptz
 AND scan.content_hash=b#>>'{input,scan_hash}'
 AND scan.generation=(b#>>'{input,scan_generation}')::bigint
 AND scan.recorded_at=(b#>>'{input,scan_recorded_at}')::timestamptz
 AND raw.content=jsonb_build_object('version','m4-validation-frozen-input-scan-v1',
     'identity',s.identity,'scan',b#>'{calibration,scan}','content_hash',scan.content_hash)
 AND s.expected_pages=(SELECT count(*) FROM validation_evaluation_page_publication
     WHERE job_id=s.job_id AND source_ordinal=s.source_ordinal)
 AND s.expected_pages=(SELECT count(*) FROM validation_evaluation_page
     WHERE job_id=s.job_id AND source_ordinal=s.source_ordinal)
 AND NOT EXISTS(SELECT 1 FROM jsonb_array_elements(b#>'{input,pages}') WITH ORDINALITY x(v,n)
   LEFT JOIN validation_evaluation_page_publication p ON p.job_id=s.job_id AND p.source_ordinal=s.source_ordinal AND p.page_ordinal=x.n-1
   LEFT JOIN validation_evaluation_page q ON (q.job_id,q.source_ordinal,q.ordinal)=(p.job_id,p.source_ordinal,p.page_ordinal)
   WHERE p.job_id IS NULL OR q.job_id IS NULL OR x.v->'page_ordinal' IS DISTINCT FROM to_jsonb(p.page_ordinal)
    OR x.v->'unit_ordinal' IS DISTINCT FROM to_jsonb(p.unit_ordinal) OR x.v->>'unit_hash' IS DISTINCT FROM p.unit_hash
    OR x.v->>'content_hash' IS DISTINCT FROM p.content_hash OR x.v->'generation' IS DISTINCT FROM to_jsonb(p.generation)
    OR (x.v->>'recorded_at')::timestamptz IS DISTINCT FROM p.recorded_at
    OR q.comparison_job_id IS DISTINCT FROM s.comparison_job_id OR q.content_hash IS DISTINCT FROM p.content_hash
    OR q.first_sample IS DISTINCT FROM p.page_ordinal*128
    OR q.sample_count IS DISTINCT FROM least(128,s.registered_samples-q.first_sample))
 AND (a.job_id IS NULL OR (a.generation>=scan.generation AND a.recorded_at>=scan.recorded_at
   AND a.generation<=j.generation AND a.recorded_at<=clock_timestamp()
   AND attempt.job_id IS NOT NULL AND attempt.owner_token=a.owner_token
   AND attempt.started_at<=a.recorded_at AND (attempt.ended_at IS NULL OR attempt.ended_at>=a.recorded_at))) AS matches,
 octet_length(to_jsonb(s)::text)::bigint+octet_length(to_jsonb(origin)::text)+octet_length(to_jsonb(scan)::text)
 +coalesce(octet_length(to_jsonb(a)::text),0)+coalesce(octet_length(to_jsonb(attempt)::text),0)
 +(SELECT coalesce(sum(octet_length(to_jsonb(p)::text)),0)::bigint FROM validation_evaluation_page_publication p
   WHERE p.job_id=s.job_id AND p.source_ordinal=s.source_ordinal) AS metadata_bytes
 FROM wanted,validation_evaluation_source s
 JOIN m1_job j ON j.id=s.job_id
 JOIN validation_evaluation_publication_source origin USING(job_id,source_ordinal)
 JOIN validation_evaluation_scan_publication scan USING(job_id,source_ordinal)
 JOIN validation_evaluation_scan raw USING(job_id,source_ordinal)
 LEFT JOIN validation_calibration_source a USING(job_id,source_ordinal)
 LEFT JOIN m1_attempt attempt ON attempt.job_id=a.job_id AND attempt.generation=a.generation
 WHERE s.job_id=$1 AND s.source_ordinal=$2";

pub(in crate::infrastructure) const EXISTING: &str = "WITH wanted AS (SELECT $4::text::jsonb AS b)
 SELECT c.content_hash,c.generation,c.recorded_at AS saved_at,r.committed_at,
 octet_length(c.content::text)::bigint AS body_bytes,
 c.content=b AND c.canonical_bytes=$5 AND c.unit_ordinal=$3
 AND c.component=b#>>'{calibration,component}' AND c.unit_hash=b->>'unit_hash'
 AND c.content_hash=b->>'content_hash' AND c.registered_samples=s.registered_samples
 AND c.expected_pages=s.expected_pages AND c.fit_status=b#>>'{calibration,fitting,numeric,status}'
 AND c.support_status=b#>>'{captured,rule,assessment,status}'
 AND c.generation>=anchor.generation AND c.generation<=$6 AND c.recorded_at>=anchor.recorded_at
 AND a.owner_token=c.owner_token AND a.started_at<=c.recorded_at AND (a.ended_at IS NULL OR a.ended_at>=c.recorded_at)
 AND r.unit_hash=c.unit_hash AND r.result_hash=c.content_hash AND r.generation=c.generation AND r.owner_token=c.owner_token
 AND r.committed_at>=c.recorded_at AND r.committed_at<=clock_timestamp()
 AND r.workspace_peak_bytes>=c.canonical_bytes
 AND c.expected_pages=(SELECT count(*) FROM validation_calibration_page WHERE job_id=c.job_id AND source_ordinal=c.source_ordinal AND component=c.component)
 AND NOT EXISTS(SELECT 1 FROM jsonb_array_elements(b#>'{input,pages}') WITH ORDINALITY x(v,n)
  LEFT JOIN validation_calibration_page p ON p.job_id=c.job_id AND p.source_ordinal=c.source_ordinal AND p.component=c.component AND p.page_ordinal=x.n-1
  WHERE p.job_id IS NULL OR x.v->'page_ordinal' IS DISTINCT FROM to_jsonb(p.page_ordinal)
   OR x.v->'unit_ordinal' IS DISTINCT FROM to_jsonb(p.unit_ordinal) OR x.v->>'unit_hash' IS DISTINCT FROM p.unit_hash
   OR x.v->>'content_hash' IS DISTINCT FROM p.content_hash OR x.v->'generation' IS DISTINCT FROM to_jsonb(p.generation)
   OR (x.v->>'recorded_at')::timestamptz IS DISTINCT FROM p.recorded_at) AS matches
 FROM wanted,validation_calibration c
 LEFT JOIN validation_evaluation_source s USING(job_id,source_ordinal)
 LEFT JOIN validation_calibration_source anchor USING(job_id,source_ordinal)
 LEFT JOIN m1_attempt a ON a.job_id=c.job_id AND a.generation=c.generation
 LEFT JOIN validation_statistics_receipt r ON r.job_id=c.job_id AND r.ordinal=c.unit_ordinal
 WHERE c.job_id=$1 AND c.source_ordinal=$2 AND c.unit_ordinal=$3";

pub(super) const ANCHOR: &str =
    "INSERT INTO validation_calibration_source(job_id,source_ordinal,generation,owner_token)
 VALUES($1,$2,$3,$4)";
pub(super) const BODY: &str = "WITH wanted AS (SELECT $4::text::jsonb AS b)
 INSERT INTO validation_calibration(job_id,source_ordinal,component,unit_ordinal,unit_hash,content_hash,
 canonical_bytes,content,registered_samples,expected_pages,fit_status,support_status,generation,owner_token)
 SELECT $1,$2,b#>>'{calibration,component}',$3,b->>'unit_hash',b->>'content_hash',$5,b,s.registered_samples,s.expected_pages,
 b#>>'{calibration,fitting,numeric,status}',b#>>'{captured,rule,assessment,status}',$6,$7
 FROM wanted,validation_evaluation_source s WHERE s.job_id=$1 AND s.source_ordinal=$2";
pub(super) const PAGES: &str = "INSERT INTO validation_calibration_page
 (job_id,source_ordinal,component,page_ordinal,unit_ordinal,unit_hash,content_hash,generation,recorded_at)
 SELECT c.job_id,c.source_ordinal,c.component,p.page_ordinal,p.unit_ordinal,p.unit_hash,p.content_hash,p.generation,p.recorded_at
 FROM validation_calibration c,jsonb_to_recordset(c.content#>'{input,pages}')
 AS p(page_ordinal int,unit_ordinal int,unit_hash text,content_hash text,generation bigint,recorded_at timestamptz)
 WHERE c.job_id=$1 AND c.source_ordinal=$2 AND c.unit_ordinal=$3 ORDER BY p.page_ordinal";
pub(super) const RECEIPT: &str = "INSERT INTO validation_statistics_receipt
 (job_id,ordinal,unit_hash,result_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes)
 VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)";
