//! Full relational bodies are compared in the same snapshot, without another JSON tree.
pub(in crate::infrastructure) const COMPLETE: &str = "SELECT
 p.source_count=i.expected_sources AND p.coordination_units=i.coordination_units
 AND p.unit_count+p.coordination_units<=1024 AND p.unit_count<=i.statistics_capacity
 AND p.content#>'{inventory,parent}'=i.parent_plan AND p.content#>'{catalog,request}'=i.payload
 AND p.content#>>'{plan,protocol_hash}'=i.protocol_hash
 AND p.content#>>'{plan,parent_hash}'=i.plan_hash
 AND p.plan_hash=p.content#>>'{plan,content_hash}'
 AND p.source_count=jsonb_array_length(p.content#>'{inventory,sources}')
 AND p.unit_count=jsonb_array_length(p.content#>'{plan,contents,units}')
 AND p.source_count=(SELECT count(*) FROM validation_statistics_source WHERE job_id=p.job_id)
 AND p.unit_count=(SELECT count(*) FROM validation_statistics_unit WHERE job_id=p.job_id)
 AND NOT EXISTS(SELECT 1 FROM validation_statistics_source s
  LEFT JOIN validation_stage st ON (st.job_id,st.ordinal,st.kind)=(s.job_id,s.ordinal,s.stage_kind)
  WHERE s.job_id=p.job_id AND (
   st.job_id IS NULL OR s.stage_kind<>'source' OR s.ordinal<0 OR s.ordinal>=p.source_count
   OR s.content IS DISTINCT FROM p.content#>ARRAY['inventory','sources',s.ordinal::text]
   OR s.outcome IS DISTINCT FROM s.content->>'kind'
   OR s.content_hash IS DISTINCT FROM s.content#>>'{source,content_hash}'
   OR s.content#>>'{source,scenario_id}' IS DISTINCT FROM st.scenario_id
   OR (s.outcome='published' AND (s.content#>>'{source,comparison,read_as_of}')::timestamptz>p.recorded_at)
   OR (s.outcome='failed' AND (s.content#>>'{source,registered_at}')::timestamptz>p.recorded_at)
   OR s.source_job_id IS DISTINCT FROM CASE WHEN s.outcome='published'
       THEN (s.content#>>'{source,comparison,job_id}')::uuid ELSE (s.content#>>'{source,job,id}')::uuid END
   OR s.research_job_id IS DISTINCT FROM CASE WHEN s.outcome='published' OR s.content#>>'{source,kind}'='comparison'
       THEN (s.content#>>'{source,original,job_id}')::uuid ELSE (s.content#>>'{source,job,id}')::uuid END
   OR s.comparison_job_id IS DISTINCT FROM CASE WHEN s.outcome='published'
       THEN (s.content#>>'{source,comparison,job_id}')::uuid WHEN s.content#>>'{source,kind}'='comparison'
       THEN (s.content#>>'{source,job,id}')::uuid ELSE NULL END))
 AND NOT EXISTS(SELECT 1 FROM validation_statistics_unit u WHERE u.job_id=p.job_id AND (
  u.ordinal<0 OR u.ordinal>=p.unit_count
  OR u.content IS DISTINCT FROM p.content#>ARRAY['plan','contents','units',u.ordinal::text]
  OR u.content_hash IS DISTINCT FROM u.content->>'content_hash'
  OR u.ordinal IS DISTINCT FROM (u.content->>'ordinal')::int))
 AND EXISTS(SELECT 1 FROM m1_attempt a WHERE a.job_id=p.job_id AND a.generation=p.generation
  AND a.owner_token=p.owner_token AND a.started_at<=p.recorded_at
  AND (a.ended_at IS NULL OR a.ended_at>=p.recorded_at))
 AND NOT EXISTS(SELECT 1 FROM validation_statistics_receipt r
  LEFT JOIN validation_statistics_unit u ON (u.job_id,u.ordinal)=(r.job_id,r.ordinal)
  LEFT JOIN m1_attempt a ON (a.job_id,a.generation)=(r.job_id,r.generation)
  WHERE r.job_id=p.job_id AND (u.job_id IS NULL OR r.unit_hash IS DISTINCT FROM u.content_hash
   OR a.job_id IS NULL OR a.owner_token IS DISTINCT FROM r.owner_token
   OR a.started_at>r.committed_at OR a.ended_at<r.committed_at))
 FROM validation_statistics_plan p JOIN validation_intent i ON i.job_id=p.job_id WHERE p.job_id=$1";

pub(super) const SIZES: &str = "SELECT clock_timestamp() AS read_at,
 octet_length(p.content::text)::bigint AS body_bytes,
 (SELECT coalesce(sum(octet_length(to_jsonb(s)::text)),0)::bigint FROM validation_statistics_source s WHERE s.job_id=p.job_id) AS source_bytes,
 (SELECT coalesce(sum(octet_length(to_jsonb(u)::text)),0)::bigint FROM validation_statistics_unit u WHERE u.job_id=p.job_id) AS unit_bytes,
 (SELECT coalesce(sum(octet_length(to_jsonb(r)::text)),0)::bigint FROM validation_statistics_receipt r WHERE r.job_id=p.job_id) AS receipt_bytes,
 (SELECT count(*) FROM validation_statistics_receipt WHERE job_id=p.job_id) AS receipts,
 p.storage_version,p.content_hash,p.plan_hash,p.canonical_bytes,p.source_count,p.unit_count,
 p.coordination_units,p.source_bytes AS initial_bytes,p.reference_visits,p.workspace_peak_bytes,
 p.generation,p.recorded_at
 FROM validation_statistics_plan p WHERE p.job_id=$1";
