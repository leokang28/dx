//! Set-based writes from the complete, bounded encoding prepared before locks.
pub(super) const SOURCES: &str = r#"
INSERT INTO validation_observation_source(job_id,ordinal,source_index_hash,purpose_counts,observations,scope_hash)
SELECT $1,e.n-1,e.v->>'source_index_hash',
 ARRAY(SELECT value::int FROM jsonb_array_elements_text(e.v->'purpose_counts')),
 jsonb_array_length(e.v#>'{test,observations}'),e.v#>>'{test,observation_scope_hash}'
FROM jsonb_array_elements(($2::text::jsonb)->'sources') WITH ORDINALITY e(v,n)
"#;
pub(super) const OBSERVATIONS: &str = r#"
INSERT INTO validation_observation(job_id,source_ordinal,ordinal,session_date,observation_id)
SELECT $1,e.n-1,k.n-1,(k.v->>'session_date')::date,k.v->>'observation_id'
FROM jsonb_array_elements(($2::text::jsonb)->'sources') WITH ORDINALITY e(v,n)
CROSS JOIN LATERAL jsonb_array_elements(e.v#>'{test,observations}') WITH ORDINALITY k(v,n)
"#;
pub(super) const INVENTORY: &str = r#"
INSERT INTO validation_observation_inventory(job_id,storage_version,content_hash,canonical_bytes,content)
VALUES($1,'m4-validation-observation-storage-v1',($2::text::jsonb)->>'content_hash',$3,$2::text::jsonb)
"#;
pub(super) const SCAN: &str = r#"
WITH input AS (SELECT $2::text::jsonb b)
INSERT INTO validation_holdout_scan(job_id,storage_version,content_hash,protocol_hash,scope_hash,inventory_hash,
 ledger_hash,producer_version,producer_build_fingerprint,snapshot_revision,snapshot_read_at,canonical_bytes,content)
SELECT $1,'m4-validation-history-scan-storage-v1',b->>'content_hash',b#>>'{identity,protocol_hash}',
 b#>>'{identity,scope_hash}',b->>'inventory_hash',b->>'ledger_hash',b->>'producer_version',
 b->>'producer_build_fingerprint',(b->>'snapshot_revision')::bigint,(b->>'snapshot_read_at')::timestamptz,$3,b
FROM input
"#;
pub(super) const EXPOSURE_SOURCES: &str = r#"
INSERT INTO validation_exposure_source(job_id,ordinal,evidence_job_id,content)
SELECT $1,e.n-1,(e.v->>'job_id')::uuid,e.v
FROM jsonb_array_elements(($2::text::jsonb)->'sources') WITH ORDINALITY e(v,n)
"#;
pub(super) const USES: &str = r#"
WITH input AS (SELECT $2::text::jsonb b)
INSERT INTO validation_exposure_use(job_id,ordinal,source_ordinal,evidence_job_id,evidence_unit,
 reservation_job_id,owner_job_id,evidence_hash,kind,original_stage,used_at,shared_observations,content,owner_child_id)
SELECT $1,e.n-1,(e.v->>'source_index')::int,
 (b->'sources'->((e.v->>'source_index')::int)->>'job_id')::uuid,
 (e.v->>'evidence_unit')::int,(e.v->>'reservation_job_id')::uuid,
 (e.v#>>'{facts,owner,identity,protocol_id}')::uuid,e.v#>>'{facts,evidence_hash}',e.v#>>'{facts,kind}',
 e.v#>>'{facts,original_stage}',(e.v#>>'{facts,used_at}')::timestamptz,
 (e.v#>>'{facts,shared_observations}')::int,e.v,(e.v#>>'{facts,owner,child_job_id}')::uuid
FROM input CROSS JOIN LATERAL jsonb_array_elements(b->'uses') WITH ORDINALITY e(v,n)
"#;
pub(super) const OVERLAPS: &str = r#"
INSERT INTO validation_exposure_overlap(job_id,use_ordinal,ordinal,scope_source,session_date,observation_id)
SELECT $1,e.n-1,k.n-1,
 (SELECT min(o.source_ordinal) FROM validation_observation o WHERE o.job_id=$1
  AND o.session_date=(k.v->>'session_date')::date AND o.observation_id=k.v->>'observation_id'),
 (k.v->>'session_date')::date,k.v->>'observation_id'
FROM jsonb_array_elements(($2::text::jsonb)->'uses') WITH ORDINALITY e(v,n)
CROSS JOIN LATERAL jsonb_array_elements(e.v->'observations') WITH ORDINALITY k(v,n)
"#;
pub(super) const CHILDREN: &str = r#"
INSERT INTO validation_holdout_child(job_id,source_ordinal,kind,intent_key,original_reserved_at)
SELECT $1,(e.v->>'source_ordinal')::int,e.v->>'kind',e.v->>'intent_key',
 (e.v->>'original_reserved_at')::timestamptz
FROM jsonb_array_elements(($2::text::jsonb)->'children') e(v)
"#;
pub(super) const START: &str = r#"
WITH input AS (SELECT $2::text::jsonb b)
INSERT INTO validation_holdout_start(job_id,storage_version,protocol_hash,scope_hash,inventory_hash,content_hash,
 expected_sources,expected_uses,expected_children,canonical_bytes,content,scan_hash)
SELECT $1,'m4-validation-holdout-storage-v1',b#>>'{identity,protocol_hash}',b#>>'{identity,scope_hash}',
 b->>'inventory_hash',b->>'content_hash',jsonb_array_length(b->'sources'),jsonb_array_length(b->'uses'),
 jsonb_array_length(b->'children'),$3,b,$4
FROM input
"#;
