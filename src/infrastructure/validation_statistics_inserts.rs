//! One complete original upload; relational rows are selected from that exact stored body.
pub(super) const PLAN: &str = "INSERT INTO validation_statistics_plan
 (job_id,storage_version,content_hash,plan_hash,canonical_bytes,content,source_count,unit_count,
 coordination_units,source_bytes,reference_visits,workspace_peak_bytes,generation,owner_token)
 VALUES($1,$2,$3,$4,$5,$6::text::jsonb,$7,$8,$9,$10,$11,$12,$13,$14)";

pub(super) const SOURCES: &str = "INSERT INTO validation_statistics_source
 (job_id,ordinal,outcome,source_job_id,research_job_id,comparison_job_id,content_hash,content)
 SELECT p.job_id,(s.n-1)::int,s.value->>'kind',
 CASE WHEN s.value->>'kind'='published' THEN (s.value#>>'{source,comparison,job_id}')::uuid
      ELSE (s.value#>>'{source,job,id}')::uuid END,
 CASE WHEN s.value->>'kind'='published' OR s.value#>>'{source,kind}'='comparison'
      THEN (s.value#>>'{source,original,job_id}')::uuid ELSE (s.value#>>'{source,job,id}')::uuid END,
 CASE WHEN s.value->>'kind'='published' THEN (s.value#>>'{source,comparison,job_id}')::uuid
      WHEN s.value#>>'{source,kind}'='comparison' THEN (s.value#>>'{source,job,id}')::uuid ELSE NULL END,
 s.value#>>'{source,content_hash}',s.value
 FROM validation_statistics_plan p, jsonb_array_elements(p.content#>'{inventory,sources}') WITH ORDINALITY s(value,n)
 WHERE p.job_id=$1 ORDER BY s.n";

pub(super) const UNITS: &str =
    "INSERT INTO validation_statistics_unit(job_id,ordinal,content_hash,content)
 SELECT p.job_id,(u.value->>'ordinal')::int,u.value->>'content_hash',u.value
 FROM validation_statistics_plan p,jsonb_array_elements(p.content#>'{plan,contents,units}') u(value)
 WHERE p.job_id=$1 ORDER BY (u.value->>'ordinal')::int";

pub(crate) const EXISTING: &str =
    "SELECT p.storage_version,p.content_hash,p.plan_hash,p.canonical_bytes,
 p.source_count,p.unit_count,p.coordination_units,p.content=$2::text::jsonb AS body_matches,
 r.source_bytes,r.reference_visits,r.workspace_peak_bytes,
 (SELECT count(*) FROM validation_evaluation_publication_source WHERE job_id=p.job_id)
 +(SELECT count(*) FROM validation_evaluation_scan_publication WHERE job_id=p.job_id)
 +(SELECT count(*) FROM validation_evaluation_page_publication WHERE job_id=p.job_id) AS publication_rows,
 (SELECT coalesce(sum(octet_length(to_jsonb(v)::text)),0)::bigint FROM validation_evaluation_publication_source v WHERE job_id=p.job_id)
 +(SELECT coalesce(sum(octet_length(to_jsonb(v)::text)),0)::bigint FROM validation_evaluation_scan_publication v WHERE job_id=p.job_id)
 +(SELECT coalesce(sum(octet_length(to_jsonb(v)::text)),0)::bigint FROM validation_evaluation_page_publication v WHERE job_id=p.job_id) AS publication_bytes,
 (SELECT count(*) FROM validation_statistics_receipt WHERE job_id=p.job_id) AS receipts
 FROM validation_statistics_plan p CROSS JOIN LATERAL validation_statistics_publication_usage(p.job_id) r WHERE p.job_id=$1";
