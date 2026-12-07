//! Compare every physical scope row to the already recovered complete original projection.
//! The server compares the admitted body once; no second untrusted JSON tree is reconstructed.
pub(super) const COMPLETE: &str = r#"
SELECT coalesce(i.storage_version='m4-validation-observation-storage-v1'
 AND i.content_hash=$2 AND i.canonical_bytes=$3 AND i.content=$4::jsonb
 AND (SELECT count(*) FROM validation_observation_source WHERE job_id=i.job_id)=jsonb_array_length(i.content->'sources')
 AND NOT EXISTS (
  SELECT 1 FROM jsonb_array_elements(i.content->'sources') WITH ORDINALITY e(v,n)
  LEFT JOIN validation_observation_source s ON s.job_id=i.job_id AND s.ordinal=e.n-1
  WHERE (to_jsonb(s)-'job_id') IS DISTINCT FROM jsonb_build_object(
   'ordinal',e.n-1,'source_index_hash',e.v->'source_index_hash','purpose_counts',e.v->'purpose_counts',
   'observations',jsonb_array_length(e.v#>'{test,observations}'),'scope_hash',e.v#>'{test,observation_scope_hash}'))
 AND (SELECT count(*) FROM validation_observation WHERE job_id=i.job_id)=
  (SELECT coalesce(sum(jsonb_array_length(e.v#>'{test,observations}')),0) FROM jsonb_array_elements(i.content->'sources') e(v))
 AND NOT EXISTS (
  SELECT 1 FROM jsonb_array_elements(i.content->'sources') WITH ORDINALITY e(v,n)
  CROSS JOIN LATERAL jsonb_array_elements(e.v#>'{test,observations}') WITH ORDINALITY k(v,n)
  LEFT JOIN validation_observation o ON o.job_id=i.job_id AND o.source_ordinal=e.n-1 AND o.ordinal=k.n-1
  WHERE (to_jsonb(o)-'job_id') IS DISTINCT FROM jsonb_build_object(
   'source_ordinal',e.n-1,'ordinal',k.n-1,'session_date',k.v->'session_date','observation_id',k.v->'observation_id'))
 ,false) FROM validation_observation_inventory i WHERE i.job_id=$1
"#;
