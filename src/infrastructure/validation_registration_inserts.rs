//! Fixed bounded set inserts. Database guards compare each full row and deferred inventory.
pub(super) const INTENT: &str = r#"
    INSERT INTO validation_intent(job_id,protocol_hash,payload,parent_plan,plan_hash,expected_scenarios,expected_sources,coordination_units,statistics_capacity)
    SELECT $1,p->>'protocol_hash',r,p,p->>'content_hash',jsonb_array_length(r#>'{manifest,scenarios}'),
        jsonb_array_length(p->'stages')-1,(p->>'coordination_units_upper_bound')::int,(p->>'statistics_unit_capacity')::int
    FROM (SELECT $2::text::jsonb AS r,$3::text::jsonb AS p) input"#;
pub(super) const DECLARATIONS: &[&str] = &[
    r#"INSERT INTO validation_scenario(job_id,ordinal,scenario_id,fold_id,kind,binding,source_ordinal,main_scenario_id,declaration)
        SELECT i.job_id,(e.n-1)::int,e.v->>'scenario_id',e.v->>'fold_id',e.v#>>'{evaluation,kind}',
            i.parent_plan->'scenarios'->(e.n-1)::int#>>'{binding,kind}',
            (i.parent_plan->'scenarios'->(e.n-1)::int#>>'{binding,source_index}')::int,
            e.v#>>'{evaluation,main_scenario_id}',e.v
        FROM validation_intent i,jsonb_array_elements(i.payload#>'{manifest,scenarios}') WITH ORDINALITY e(v,n)
        WHERE i.job_id=$1 ORDER BY e.n"#,
    r#"INSERT INTO validation_stage(job_id,ordinal,kind,scenario_id,source_mode,referenced_comparison_id,content_hash,content)
        SELECT i.job_id,(e.n-1)::int,e.v#>>'{work,kind}',e.v#>>'{work,scenario_id}',e.v#>>'{work,coordination,mode}',
            (e.v#>>'{work,coordination,comparison,job_id}')::uuid,e.v->>'content_hash',e.v
        FROM validation_intent i,jsonb_array_elements(i.parent_plan->'stages') WITH ORDINALITY e(v,n)
        WHERE i.job_id=$1 ORDER BY e.n"#,
    r#"INSERT INTO validation_child_reservation(job_id,source_ordinal,kind,intent_key,build_fingerprint,declaration)
        SELECT i.job_id,s.ordinal,k.kind,source.v->k.field->>'intent_key',source.v->>(k.field||'_build_fingerprint'),source.v->k.field
        FROM validation_intent i JOIN validation_stage s ON s.job_id=i.job_id
        JOIN validation_scenario c ON c.job_id=i.job_id AND c.scenario_id=s.scenario_id
        CROSS JOIN LATERAL (SELECT CASE WHEN c.kind='model_version' THEN c.declaration#>'{evaluation,alternative,source}'
            ELSE c.declaration#>'{evaluation,source}' END AS v) source
        CROSS JOIN (VALUES('research_experiment','research'),('research_comparison','comparison')) k(kind,field)
        WHERE i.job_id=$1 AND s.source_mode='registered_run' ORDER BY s.ordinal,k.kind"#,
];
pub(super) const ANCHORS: &str = r#"
    INSERT INTO validation_preparation_source(job_id,ordinal,first_manifest_id,source_index_hash)
    SELECT p.job_id,(e.n-1)::int,(e.v->>'first_manifest_id')::uuid,e.v->>'source_index_hash'
    FROM validation_preparation p,jsonb_array_elements(p.content->'sources') WITH ORDINALITY e(v,n)
    WHERE p.job_id=$1 ORDER BY e.n"#;
