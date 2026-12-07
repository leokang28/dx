//! Verify the whole immutable ledger against its physical rows in the caller's snapshot.
pub(super) const SIZES: &str = r#"
SELECT h.content_hash,h.canonical_bytes,h.expected_sources,h.expected_uses,h.expected_children,
 octet_length(h.content::text)::bigint AS body_bytes,
 (SELECT count(*) FROM validation_exposure_source WHERE job_id=h.job_id) AS sources,
 (SELECT count(*) FROM validation_exposure_use WHERE job_id=h.job_id) AS uses,
 (SELECT count(*) FROM validation_exposure_overlap WHERE job_id=h.job_id) AS overlaps,
 (SELECT count(*) FROM validation_holdout_child WHERE job_id=h.job_id) AS children,
 (SELECT coalesce(sum(octet_length(to_jsonb(s)::text)),0)::bigint FROM validation_exposure_source s WHERE job_id=h.job_id)
 +(SELECT coalesce(sum(octet_length(to_jsonb(u)::text)),0)::bigint FROM validation_exposure_use u WHERE job_id=h.job_id)
 +(SELECT coalesce(sum(octet_length(to_jsonb(o)::text)),0)::bigint FROM validation_exposure_overlap o WHERE job_id=h.job_id)
 +(SELECT coalesce(sum(octet_length(to_jsonb(c)::text)),0)::bigint FROM validation_holdout_child c WHERE job_id=h.job_id) AS relation_bytes,
 (SELECT count(*) FROM validation_exposure_source s JOIN m1_committed_unit u ON u.job_id=s.evidence_job_id
   AND u.ordinal<=(s.content#>>'{publications,-1,ordinal}')::int WHERE s.job_id=h.job_id) AS receipts,
 (SELECT coalesce(sum(octet_length(jsonb_build_object('id',j.id,'kind',j.kind,'request_hash',j.request_hash,
   'build_fingerprint',j.build_fingerprint,'created_at',j.created_at)::text)),0)::bigint
   FROM validation_exposure_source s JOIN m1_job j ON j.id=s.evidence_job_id WHERE s.job_id=h.job_id) AS original_bytes
FROM validation_holdout_start h WHERE h.job_id=$1
"#;
pub(super) const CHECKS: &[&str] = &[
    // Parent, whole source bodies and the exact original receipt prefix. A later suffix is valid.
    r#"SELECT
 h.expected_sources=jsonb_array_length(h.content->'sources')
 AND h.expected_uses=jsonb_array_length(h.content->'uses')
 AND h.expected_children=jsonb_array_length(h.content->'children')
 AND h.expected_sources=(SELECT count(*) FROM validation_exposure_source WHERE job_id=h.job_id)
 AND h.expected_uses=(SELECT count(*) FROM validation_exposure_use WHERE job_id=h.job_id)
 AND h.expected_children=(SELECT count(*) FROM validation_holdout_child WHERE job_id=h.job_id)
 AND NOT EXISTS (
  SELECT 1 FROM jsonb_array_elements(h.content->'sources') WITH ORDINALITY d(v,n)
  LEFT JOIN validation_exposure_source s ON s.job_id=h.job_id AND s.ordinal=d.n-1
  LEFT JOIN m1_job j ON j.id=s.evidence_job_id
  WHERE s.ordinal IS NULL OR j.id IS NULL OR s.content IS DISTINCT FROM d.v
   OR s.evidence_job_id IS DISTINCT FROM (d.v->>'job_id')::uuid
   OR j.kind IS DISTINCT FROM d.v->>'job_kind'
   OR j.request_hash IS DISTINCT FROM d.v->>'request_hash'
   OR j.build_fingerprint IS DISTINCT FROM d.v->>'build_fingerprint'
   OR j.created_at IS DISTINCT FROM (d.v->>'registered_at')::timestamptz
   OR (SELECT count(*) FROM m1_committed_unit u WHERE u.job_id=j.id
       AND u.ordinal<=(d.v#>>'{publications,-1,ordinal}')::int) <> jsonb_array_length(d.v->'publications')
   OR EXISTS (SELECT 1 FROM jsonb_array_elements(d.v->'publications') p(v)
    LEFT JOIN m1_committed_unit u ON u.job_id=j.id AND u.ordinal=(p.v->>'ordinal')::int
    WHERE u.ordinal IS NULL OR u.generation IS DISTINCT FROM (p.v->>'generation')::bigint
     OR u.committed_at IS DISTINCT FROM (p.v->>'committed_at')::timestamptz))
 FROM validation_holdout_start h WHERE h.job_id=$1"#,
    // Every use's stored body, scalar fields, original receipt and owner relation.
    r#"SELECT NOT EXISTS (
 SELECT 1 FROM jsonb_array_elements(h.content->'uses') WITH ORDINALITY d(v,n)
 LEFT JOIN validation_exposure_use u ON u.job_id=h.job_id AND u.ordinal=d.n-1
 LEFT JOIN validation_exposure_source s ON s.job_id=u.job_id AND s.ordinal=u.source_ordinal
 LEFT JOIN m1_job j ON j.id=u.evidence_job_id
 LEFT JOIN m1_committed_unit r ON r.job_id=u.evidence_job_id AND r.ordinal=u.evidence_unit
 LEFT JOIN validation_holdout_start previous ON previous.job_id=u.reservation_job_id
 LEFT JOIN validation_holdout_start owner ON owner.job_id=u.owner_job_id
 LEFT JOIN m1_job child ON child.id=u.owner_child_id
 WHERE u.ordinal IS NULL OR u.content IS DISTINCT FROM d.v
  OR u.source_ordinal IS DISTINCT FROM (d.v->>'source_index')::int
  OR u.evidence_unit IS DISTINCT FROM (d.v->>'evidence_unit')::int
  OR u.reservation_job_id IS DISTINCT FROM (d.v->>'reservation_job_id')::uuid
  OR u.evidence_job_id IS DISTINCT FROM s.evidence_job_id
  OR (u.source_ordinal IS NOT NULL AND (s.ordinal IS NULL OR j.id IS NULL))
  OR u.evidence_hash IS DISTINCT FROM d.v#>>'{facts,evidence_hash}'
  OR u.kind IS DISTINCT FROM d.v#>>'{facts,kind}'
  OR u.original_stage IS DISTINCT FROM d.v#>>'{facts,original_stage}'
  OR u.used_at IS DISTINCT FROM (d.v#>>'{facts,used_at}')::timestamptz
  OR u.shared_observations IS DISTINCT FROM (d.v#>>'{facts,shared_observations}')::int
  OR (u.evidence_unit IS NOT NULL AND r.ordinal IS NULL)
  OR (u.reservation_job_id IS NOT NULL AND (previous.job_id IS NULL OR previous.reserved_at>h.reserved_at))
  OR (u.used_at IS NOT NULL AND u.used_at IS DISTINCT FROM
       CASE WHEN u.reservation_job_id IS NOT NULL THEN previous.reserved_at
        WHEN u.evidence_unit IS NOT NULL THEN r.committed_at ELSE j.created_at END)
  OR u.owner_job_id IS DISTINCT FROM (d.v#>>'{facts,owner,identity,protocol_id}')::uuid
  OR u.owner_child_id IS DISTINCT FROM (d.v#>>'{facts,owner,child_job_id}')::uuid
  OR (u.owner_job_id IS NOT NULL AND (owner.job_id IS NULL OR owner.reserved_at>h.reserved_at
       OR owner.protocol_hash IS DISTINCT FROM d.v#>>'{facts,owner,identity,protocol_hash}'
       OR owner.scope_hash IS DISTINCT FROM d.v#>>'{facts,owner,identity,scope_hash}'))
  OR (u.owner_child_id IS NOT NULL AND (child.id IS NULL OR child.id IS DISTINCT FROM u.evidence_job_id
       OR NOT EXISTS(SELECT 1 FROM validation_holdout_child c JOIN validation_child_reservation original
        ON original.job_id=c.job_id AND original.source_ordinal=c.source_ordinal AND original.kind=c.kind
        WHERE c.job_id=owner.job_id AND c.intent_key=child.intent_key AND c.kind=child.kind
         AND original.intent_key=c.intent_key AND original.reserved_at=c.original_reserved_at
         AND original.build_fingerprint=child.build_fingerprint)))
 ) FROM validation_holdout_start h WHERE h.job_id=$1"#,
    // Full physical overlap, including original source membership, with no lossy hash shortcut.
    r#"SELECT
 (SELECT count(*) FROM validation_exposure_overlap WHERE job_id=h.job_id)=
  (SELECT coalesce(sum(jsonb_array_length(d.v->'observations')),0) FROM jsonb_array_elements(h.content->'uses') d(v))
 AND NOT EXISTS (
  SELECT 1 FROM jsonb_array_elements(h.content->'uses') WITH ORDINALITY d(v,n)
  CROSS JOIN LATERAL jsonb_array_elements(d.v->'observations') WITH ORDINALITY k(v,n)
  LEFT JOIN validation_exposure_overlap o ON o.job_id=h.job_id AND o.use_ordinal=d.n-1 AND o.ordinal=k.n-1
  LEFT JOIN validation_observation original ON original.job_id=o.job_id AND original.source_ordinal=o.scope_source
    AND original.session_date=o.session_date AND original.observation_id=o.observation_id
  WHERE o.ordinal IS NULL OR original.ordinal IS NULL OR o.session_date IS DISTINCT FROM (k.v->>'session_date')::date
   OR o.observation_id IS DISTINCT FROM k.v->>'observation_id')
 AND NOT EXISTS (
  SELECT 1 FROM validation_exposure_use u
  JOIN validation_observation_inventory current_scope ON current_scope.job_id=u.job_id
  JOIN validation_observation_inventory prior_scope ON prior_scope.job_id=u.reservation_job_id
  WHERE u.job_id=h.job_id AND u.kind='evaluation_reservation'
   AND u.content->'observations' IS DISTINCT FROM (
     SELECT coalesce(jsonb_agg(v ORDER BY v->>'session_date',v->>'observation_id' COLLATE "C"),'[]'::jsonb)
     FROM (SELECT v FROM jsonb_array_elements(current_scope.content#>'{all_test,observations}') a(v)
       INTERSECT SELECT v FROM jsonb_array_elements(prior_scope.content#>'{all_test,observations}') b(v)) common
     WHERE current_scope.content#>'{all_test,target}'=prior_scope.content#>'{all_test,target}'))
 FROM validation_holdout_start h WHERE h.job_id=$1"#,
    // Complete original child intent inventory; instants are compared as timestamps.
    r#"SELECT NOT EXISTS (
 SELECT 1 FROM jsonb_array_elements(h.content->'children') d(v)
 LEFT JOIN validation_holdout_child c ON c.job_id=h.job_id AND c.source_ordinal=(d.v->>'source_ordinal')::int AND c.kind=d.v->>'kind'
 LEFT JOIN validation_child_reservation original ON original.job_id=c.job_id AND original.source_ordinal=c.source_ordinal AND original.kind=c.kind
 WHERE c.source_ordinal IS NULL OR original.source_ordinal IS NULL
  OR c.intent_key IS DISTINCT FROM d.v->>'intent_key' OR original.intent_key IS DISTINCT FROM c.intent_key
  OR c.original_reserved_at IS DISTINCT FROM (d.v->>'original_reserved_at')::timestamptz
  OR original.reserved_at IS DISTINCT FROM c.original_reserved_at
 ) FROM validation_holdout_start h WHERE h.job_id=$1"#,
];
