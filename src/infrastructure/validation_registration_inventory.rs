//! Full row comparisons against the verified document in the same read-only snapshot.
//! Counts reject extras; ordinal joins reject missing, reordered or changed facts.
pub(super) const CHECKS: &[&str] = &[
    r#"SELECT coalesce(
        (to_jsonb(i)-'job_id') = jsonb_build_object(
            'protocol_hash',p.content#>'{parent,protocol_hash}',
            'payload',p.content->'request','parent_plan',p.content->'parent',
            'plan_hash',p.content#>'{parent,content_hash}',
            'expected_scenarios',jsonb_array_length(p.content#>'{request,manifest,scenarios}'),
            'expected_sources',jsonb_array_length(p.content->'sources'),
            'coordination_units',p.content#>'{parent,coordination_units_upper_bound}',
            'statistics_capacity',p.content#>'{parent,statistics_unit_capacity}')
        AND j.intent_key=p.content#>>'{request,intent_key}'
        AND j.request_hash=i.protocol_hash AND j.retry=p.content#>'{request,retry}'
        AND j.build_fingerprint=p.content#>>'{parent,build_fingerprint}'
        AND j.total_units=jsonb_array_length(p.content#>'{parent,stages}')
        AND j.manifest_id=(p.content#>>'{sources,0,first_manifest_id}')::uuid
        AND p.recorded_at>=j.created_at
        AND EXISTS(SELECT 1 FROM m1_intent_reservation r WHERE r.intent_key=j.intent_key AND r.history_parent_id IS NULL),false)
        FROM validation_preparation p JOIN validation_intent i USING(job_id)
        JOIN m1_job j ON j.id=p.job_id WHERE p.job_id=$1"#,
    r#"SELECT (SELECT count(*) FROM validation_scenario WHERE job_id=$1)=jsonb_array_length(p.content#>'{request,manifest,scenarios}')
        AND NOT EXISTS(
            SELECT 1 FROM jsonb_array_elements(p.content#>'{request,manifest,scenarios}') WITH ORDINALITY e(value,n)
            LEFT JOIN validation_scenario s ON s.job_id=p.job_id AND s.ordinal=e.n-1
            WHERE (to_jsonb(s)-'job_id') IS DISTINCT FROM jsonb_build_object(
                'ordinal',e.n-1,'scenario_id',e.value->'scenario_id','fold_id',e.value->'fold_id',
                'kind',e.value#>'{evaluation,kind}','binding',p.content->'parent'->'scenarios'->(e.n-1)::int#>'{binding,kind}',
                'source_ordinal',p.content->'parent'->'scenarios'->(e.n-1)::int#>'{binding,source_index}',
                'source_kind','source','main_scenario_id',e.value#>'{evaluation,main_scenario_id}','declaration',e.value))
        FROM validation_preparation p WHERE p.job_id=$1"#,
    r#"SELECT (SELECT count(*) FROM validation_stage WHERE job_id=$1)=jsonb_array_length(p.content#>'{parent,stages}')
        AND NOT EXISTS(
            SELECT 1 FROM jsonb_array_elements(p.content#>'{parent,stages}') WITH ORDINALITY e(value,n)
            LEFT JOIN validation_stage s ON s.job_id=p.job_id AND s.ordinal=e.n-1
            WHERE (to_jsonb(s)-'job_id') IS DISTINCT FROM jsonb_build_object(
                'ordinal',e.n-1,'kind',e.value#>'{work,kind}','scenario_id',e.value#>'{work,scenario_id}',
                'source_mode',e.value#>'{work,coordination,mode}',
                'referenced_comparison_id',e.value#>'{work,coordination,comparison,job_id}',
                'content_hash',e.value->'content_hash','content',e.value)
            OR (s.source_mode='retrospective_review' AND NOT EXISTS(SELECT 1 FROM comparison_intent c WHERE c.job_id=s.referenced_comparison_id)))
        FROM validation_preparation p WHERE p.job_id=$1"#,
    r#"WITH original AS (
        SELECT p.job_id,j.created_at,p.recorded_at,p.content,p.source_mode,
            CASE WHEN e.value#>>'{evaluation,kind}'='model_version' THEN e.value#>'{evaluation,alternative,source}'
                ELSE e.value#>'{evaluation,source}' END AS selected,
            p.content->'parent'->'scenarios'->(e.n-1)::int#>'{binding,source_index}' AS source_ordinal
        FROM validation_preparation p JOIN m1_job j ON j.id=p.job_id,
            jsonb_array_elements(p.content#>'{request,manifest,scenarios}') WITH ORDINALITY e(value,n)
        WHERE p.job_id=$1 AND p.source_mode='registered_run'
            AND p.content->'parent'->'scenarios'->(e.n-1)::int#>>'{binding,kind}'='actual'
    ), expected AS (
        SELECT o.job_id,o.created_at,o.recorded_at,o.source_ordinal,k.kind,
            jsonb_build_object('source_ordinal',o.source_ordinal,'source_kind','source','kind',k.kind,
                'intent_key',o.selected->k.field->'intent_key','build_fingerprint',o.selected->(k.field||'_build_fingerprint'),
                'declaration',o.selected->k.field) AS body
        FROM original o CROSS JOIN (VALUES('research_experiment','research'),('research_comparison','comparison')) k(kind,field)
    ) SELECT (SELECT count(*) FROM validation_child_reservation WHERE job_id=$1)=(SELECT count(*) FROM expected)
        AND NOT EXISTS(SELECT 1 FROM expected e LEFT JOIN validation_child_reservation c
            ON c.job_id=e.job_id AND to_jsonb(c.source_ordinal)=e.source_ordinal AND c.kind=e.kind
            WHERE (to_jsonb(c)-'job_id'-'reserved_at') IS DISTINCT FROM e.body
                OR c.reserved_at<e.created_at)"#,
    r#"SELECT (SELECT count(*) FROM validation_preparation_source WHERE job_id=$1)=jsonb_array_length(p.content->'sources')
        AND NOT EXISTS(SELECT 1 FROM jsonb_array_elements(p.content->'sources') WITH ORDINALITY e(value,n)
            LEFT JOIN validation_preparation_source a ON a.job_id=p.job_id AND a.ordinal=e.n-1
            WHERE (to_jsonb(a)-'job_id') IS DISTINCT FROM jsonb_build_object(
                'ordinal',e.n-1,'source_kind','source','first_manifest_id',e.value->'first_manifest_id',
                'source_index_hash',e.value->'source_index_hash')
                OR NOT EXISTS(SELECT 1 FROM direct_input_manifest m WHERE m.id=a.first_manifest_id))
        FROM validation_preparation p WHERE p.job_id=$1"#,
];
