-- Additive M2 evidence storage. Existing M0/M1 identities and rows are preserved.
ALTER TABLE m1_job DROP CONSTRAINT m1_job_kind_check;
ALTER TABLE m1_job ADD CONSTRAINT m1_job_kind_check CHECK(kind IN ('capture_inputs','candidate_report','theme_evidence'));

CREATE TABLE theme_evidence_intent (
    job_id uuid PRIMARY KEY REFERENCES m1_job(id),
    report_id uuid NOT NULL REFERENCES candidate_report(id),
    dataset_id uuid REFERENCES dataset_manifest(id),
    business_hash text NOT NULL CHECK(business_hash ~ '^[0-9a-f]{64}$'),
    payload jsonb NOT NULL CHECK(jsonb_typeof(payload)='object' AND octet_length(payload::text)<=65536),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE TRIGGER theme_intent_immutable BEFORE UPDATE OR DELETE ON theme_evidence_intent FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE FUNCTION guard_theme_intent() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS(SELECT 1 FROM m1_job j JOIN candidate_report r ON r.id=NEW.report_id
        WHERE j.id=NEW.job_id AND j.kind='theme_evidence' AND j.manifest_id=r.input_manifest_id
        AND j.total_units=1 AND r.sealed)
       OR (NEW.dataset_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM dataset_manifest WHERE id=NEW.dataset_id AND sealed)) THEN
        RAISE EXCEPTION 'invalid theme input context' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_intent_insert BEFORE INSERT ON theme_evidence_intent FOR EACH ROW EXECUTE FUNCTION guard_theme_intent();

CREATE TABLE theme_evidence_run (
    id uuid PRIMARY KEY REFERENCES theme_evidence_intent(job_id),
    report_id uuid NOT NULL REFERENCES candidate_report(id),
    dataset_id uuid REFERENCES dataset_manifest(id),
    input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    as_of timestamptz NOT NULL, mode text NOT NULL CHECK(mode='exploratory'),
    rule_version text NOT NULL CHECK(rule_version='m2-evidence-v1'),
    rule_hash text NOT NULL CHECK(rule_hash ~ '^[0-9a-f]{64}$'),
    expected_observations integer NOT NULL CHECK(expected_observations BETWEEN 0 AND 21024),
    expected_links integer NOT NULL CHECK(expected_links BETWEEN 0 AND 100000),
    prepared_hash text NOT NULL CHECK(prepared_hash ~ '^[0-9a-f]{64}$'),
    summary jsonb CHECK(jsonb_typeof(summary)='object' AND octet_length(summary::text)<=65536),
    content_hash text CHECK(content_hash ~ '^[0-9a-f]{64}$'), sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK((NOT sealed AND summary IS NULL AND content_hash IS NULL)
        OR (sealed AND summary IS NOT NULL AND content_hash IS NOT NULL AND content_hash=prepared_hash))
);
CREATE TABLE theme_observation (
    run_id uuid NOT NULL REFERENCES theme_evidence_run(id),
    id text NOT NULL CHECK(id ~ '^[0-9a-f]{64}$'),
    theme_id text NOT NULL CHECK(theme_id ~ '^[0-9a-f]{64}$'),
    origin jsonb NOT NULL CHECK(jsonb_typeof(origin)='object'),
    source_kind text NOT NULL CHECK(source_kind IN ('news','group','business')),
    news_run_id uuid, candidate_ordinal integer, anchor_evidence_id uuid REFERENCES article_evidence(id),
    market_run_id uuid, group_id text,
    dataset_id uuid, revision_id uuid,
    content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=16384),
    content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,id), UNIQUE(run_id,id,theme_id),
    FOREIGN KEY(news_run_id,candidate_ordinal) REFERENCES news_run_candidate(run_id,ordinal),
    FOREIGN KEY(market_run_id,group_id) REFERENCES candidate_group(run_id,id),
    FOREIGN KEY(dataset_id,revision_id) REFERENCES dataset_member(dataset_id,revision_id),
    CHECK((source_kind='news' AND news_run_id IS NOT NULL AND candidate_ordinal IS NOT NULL AND candidate_ordinal BETWEEN 0 AND 9999
            AND anchor_evidence_id IS NOT NULL AND num_nonnulls(market_run_id,group_id,dataset_id,revision_id)=0)
       OR (source_kind='group' AND market_run_id IS NOT NULL AND group_id IS NOT NULL
            AND num_nonnulls(news_run_id,candidate_ordinal,anchor_evidence_id,dataset_id,revision_id)=0)
       OR (source_kind='business' AND dataset_id IS NOT NULL AND revision_id IS NOT NULL
            AND num_nonnulls(news_run_id,candidate_ordinal,anchor_evidence_id,market_run_id,group_id)=0))
);
CREATE UNIQUE INDEX theme_news_observation ON theme_observation(run_id,news_run_id,candidate_ordinal) WHERE source_kind='news';
CREATE UNIQUE INDEX theme_group_observation ON theme_observation(run_id,market_run_id,group_id) WHERE source_kind='group';
CREATE UNIQUE INDEX theme_business_observation ON theme_observation(run_id,dataset_id,revision_id) WHERE source_kind='business';
CREATE INDEX theme_observation_by_theme ON theme_observation(run_id,theme_id,id);

CREATE TABLE theme_link (
    run_id uuid NOT NULL, id text NOT NULL CHECK(id ~ '^[0-9a-f]{64}$'),
    observation_id text NOT NULL, theme_id text NOT NULL,
    security_id text NOT NULL CHECK(length(security_id) BETWEEN 1 AND 64),
    link_kind text NOT NULL CHECK(link_kind IN ('fundamental_link','news_link','trading_link')),
    support text NOT NULL CHECK(support IN ('supports','refutes','uncertain')),
    quality text NOT NULL CHECK(quality IN ('business_source_fact','explicit_security_code','verified_historical_name','current_name_hint','unvalidated_group','passed_registered_null')),
    valid_from timestamptz NOT NULL,valid_to timestamptz CHECK(valid_to>valid_from),
    known_at timestamptz,observed_at timestamptz NOT NULL,
    entity_index integer CHECK(entity_index BETWEEN 0 AND 99999),fact_index integer CHECK(fact_index BETWEEN 0 AND 99999),
    content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=16384),
    content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,id),
    FOREIGN KEY(run_id,observation_id,theme_id) REFERENCES theme_observation(run_id,id,theme_id),
    CHECK((link_kind='news_link' AND entity_index IS NOT NULL AND quality IN ('explicit_security_code','verified_historical_name','current_name_hint'))
       OR (link_kind='trading_link' AND entity_index IS NULL AND fact_index IS NULL AND quality IN ('unvalidated_group','passed_registered_null'))
       OR (link_kind='fundamental_link' AND entity_index IS NULL AND fact_index IS NULL AND quality='business_source_fact'))
);
CREATE INDEX theme_links_by_theme ON theme_link(run_id,theme_id,id);
CREATE INDEX theme_links_by_security ON theme_link(run_id,security_id,id);

CREATE FUNCTION guard_theme_observation() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE r theme_evidence_run; report candidate_report;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable theme observation' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT r FROM theme_evidence_run WHERE id=NEW.run_id FOR UPDATE;
    IF r.sealed THEN RAISE EXCEPTION 'sealed theme run' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT report FROM candidate_report WHERE id=r.report_id;
    IF NEW.source_kind='news' THEN
        IF NEW.news_run_id<>report.news_run_id OR NOT EXISTS(SELECT 1 FROM news_run_candidate c
            JOIN article_evidence a ON a.id=c.anchor_evidence_id
            WHERE c.run_id=NEW.news_run_id AND c.ordinal=NEW.candidate_ordinal AND c.anchor_evidence_id=NEW.anchor_evidence_id
            AND a.published_at<=r.as_of AND NEW.origin=jsonb_build_object('kind','news_event','event_id',c.event_id)) THEN
            RAISE EXCEPTION 'news observation source mismatch' USING ERRCODE='23514';
        END IF;
    ELSIF NEW.source_kind='group' THEN
        IF NEW.market_run_id<>report.market_run_id OR NEW.origin IS DISTINCT FROM jsonb_build_object('kind','market_group','group_id',NEW.group_id) THEN
            RAISE EXCEPTION 'group observation source mismatch' USING ERRCODE='23514';
        END IF;
    ELSE
        IF NEW.dataset_id IS DISTINCT FROM r.dataset_id OR NOT EXISTS(SELECT 1 FROM security_relation_version v
            JOIN fact_revision f ON f.id=v.revision_id JOIN source_fact_version s ON s.id=f.source_version_id
            WHERE v.revision_id=NEW.revision_id AND v.relation_type='business' AND f.operation='upsert'
            AND v.valid_from<=r.as_of AND (v.valid_to IS NULL OR r.as_of<v.valid_to)
            AND coalesce(f.version_published_at,s.ingested_at)<=r.as_of
            AND NEW.origin=jsonb_build_object('kind','business_target','namespace',s.source,'target',v.target)) THEN
            RAISE EXCEPTION 'business observation source mismatch' USING ERRCODE='23514';
        END IF;
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_observation_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_observation FOR EACH ROW EXECUTE FUNCTION guard_theme_observation();

CREATE FUNCTION guard_theme_link() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE r theme_evidence_run; o theme_observation; candidate jsonb;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable theme link' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT r FROM theme_evidence_run WHERE id=NEW.run_id FOR UPDATE;
    IF r.sealed THEN RAISE EXCEPTION 'sealed theme run' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT o FROM theme_observation WHERE run_id=NEW.run_id AND id=NEW.observation_id;
    IF NEW.valid_from>r.as_of OR (NEW.valid_to IS NOT NULL AND r.as_of>=NEW.valid_to)
       OR coalesce(NEW.known_at,NEW.observed_at)>r.as_of
       OR NEW.content->'origin' IS DISTINCT FROM o.origin
       OR NEW.content->>'security_id' IS DISTINCT FROM NEW.security_id
       OR NEW.content->>'link_kind' IS DISTINCT FROM NEW.link_kind
       OR NEW.content->>'quality' IS DISTINCT FROM NEW.quality
       OR NEW.content->>'support' IS DISTINCT FROM NEW.support
       OR (NEW.content#>>'{validity,valid_from}')::timestamptz IS DISTINCT FROM NEW.valid_from
       OR (NEW.content#>>'{validity,valid_to}')::timestamptz IS DISTINCT FROM NEW.valid_to
       OR (NEW.content#>>'{known_at,at}')::timestamptz IS DISTINCT FROM NEW.known_at
       OR (NEW.content->>'observed_at')::timestamptz IS DISTINCT FROM NEW.observed_at THEN
        RAISE EXCEPTION 'theme link context mismatch' USING ERRCODE='23514';
    END IF;
    IF o.source_kind='news' THEN
        SELECT content INTO STRICT candidate FROM news_run_candidate WHERE run_id=o.news_run_id AND ordinal=o.candidate_ordinal;
        IF NEW.link_kind<>'news_link' OR NOT coalesce((candidate->'entities'->NEW.entity_index->'securities') ? NEW.security_id,false)
           OR (NEW.fact_index IS NOT NULL AND NOT coalesce(NEW.fact_index<jsonb_array_length(candidate->'facts'),false))
           OR NEW.content->'evidence' IS DISTINCT FROM jsonb_build_object('kind','news','report_id',r.report_id,
               'candidate_ordinal',o.candidate_ordinal,'anchor_evidence_id',o.anchor_evidence_id,
               'entity_index',NEW.entity_index,'fact_index',NEW.fact_index) THEN
            RAISE EXCEPTION 'news link source mismatch' USING ERRCODE='23514';
        END IF;
    ELSIF o.source_kind='group' THEN
        IF NEW.link_kind<>'trading_link' OR NOT EXISTS(SELECT 1 FROM candidate_member
            WHERE run_id=o.market_run_id AND group_id=o.group_id AND security_id=NEW.security_id)
           OR NEW.content->'evidence' IS DISTINCT FROM jsonb_build_object('kind','group','report_id',r.report_id,'group_id',o.group_id) THEN
            RAISE EXCEPTION 'group link source mismatch' USING ERRCODE='23514';
        END IF;
    ELSE
        IF NEW.link_kind<>'fundamental_link' OR NOT EXISTS(SELECT 1 FROM security_relation_version
            WHERE revision_id=o.revision_id AND security_id=NEW.security_id)
           OR NEW.content->'evidence' IS DISTINCT FROM jsonb_build_object('kind','business_fact','dataset_id',o.dataset_id,'revision_id',o.revision_id) THEN
            RAISE EXCEPTION 'business link source mismatch' USING ERRCODE='23514';
        END IF;
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_link_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_link FOR EACH ROW EXECUTE FUNCTION guard_theme_link();

CREATE FUNCTION guard_theme_run() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='INSERT' THEN
        IF NEW.sealed OR NOT EXISTS(SELECT 1 FROM theme_evidence_intent i JOIN candidate_report r ON r.id=i.report_id
            WHERE i.job_id=NEW.id AND r.sealed AND r.id=NEW.report_id AND i.dataset_id IS NOT DISTINCT FROM NEW.dataset_id
            AND r.input_manifest_id=NEW.input_manifest_id AND r.as_of=NEW.as_of AND r.mode=NEW.mode) THEN
            RAISE EXCEPTION 'theme run context mismatch' USING ERRCODE='23514';
        END IF;
        RETURN NEW;
    END IF;
    IF TG_OP='DELETE' OR OLD.sealed OR NOT NEW.sealed
       OR (to_jsonb(NEW)-'sealed'-'summary'-'content_hash')<>(to_jsonb(OLD)-'sealed'-'summary'-'content_hash') THEN
        RAISE EXCEPTION 'immutable theme run' USING ERRCODE='55000';
    END IF;
    IF (SELECT count(*) FROM theme_observation WHERE run_id=NEW.id)<>NEW.expected_observations
       OR (SELECT count(*) FROM theme_link WHERE run_id=NEW.id)<>NEW.expected_links THEN
        RAISE EXCEPTION 'incomplete theme output' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER theme_run_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_evidence_run FOR EACH ROW EXECUTE FUNCTION guard_theme_run();

ALTER TABLE m1_committed_unit ADD COLUMN theme_run_id uuid REFERENCES theme_evidence_run(id);
ALTER TABLE m1_committed_unit DROP CONSTRAINT m1_result_kind;
ALTER TABLE m1_committed_unit ADD CONSTRAINT m1_result_kind CHECK(num_nonnulls(input_unit_id,news_run_id,market_run_id,report_id,theme_run_id)<=1);
