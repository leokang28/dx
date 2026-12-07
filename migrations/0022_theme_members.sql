-- Additive member validation. Sources and earlier sealed products remain immutable.
ALTER TABLE m1_job DROP CONSTRAINT m1_job_kind_check;
ALTER TABLE m1_job ADD CONSTRAINT m1_job_kind_check CHECK(kind IN ('capture_inputs','candidate_report','theme_evidence','theme_members'));

CREATE TABLE theme_member_intent (
    job_id uuid PRIMARY KEY REFERENCES m1_job(id),
    evidence_run_id uuid NOT NULL REFERENCES theme_evidence_run(id),
    theme_id text NOT NULL CHECK(theme_id ~ '^[0-9a-f]{64}$'),
    freeze_report_id uuid NOT NULL REFERENCES candidate_report(id),
    evaluation_report_id uuid NOT NULL REFERENCES candidate_report(id),
    previous_member_run_id uuid,
    business_hash text NOT NULL CHECK(business_hash ~ '^[0-9a-f]{64}$'),
    payload jsonb NOT NULL CHECK(jsonb_typeof(payload)='object' AND octet_length(payload::text)<=65536),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE TRIGGER member_intent_immutable BEFORE UPDATE OR DELETE ON theme_member_intent FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TABLE theme_member_run (
    id uuid PRIMARY KEY REFERENCES theme_member_intent(job_id),
    evidence_run_id uuid NOT NULL REFERENCES theme_evidence_run(id),
    theme_id text NOT NULL CHECK(theme_id ~ '^[0-9a-f]{64}$'),
    freeze_report_id uuid NOT NULL REFERENCES candidate_report(id),
    evaluation_report_id uuid NOT NULL REFERENCES candidate_report(id),
    previous_member_run_id uuid REFERENCES theme_member_run(id),
    input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    as_of timestamptz NOT NULL, mode text NOT NULL CHECK(mode='exploratory'),
    rule_version text NOT NULL CHECK(rule_version='m2-member-v1'),
    rule_hash text NOT NULL CHECK(rule_hash ~ '^[0-9a-f]{64}$'),
    expected_observations integer NOT NULL CHECK(expected_observations BETWEEN 1 AND 21024),
    expected_links integer NOT NULL CHECK(expected_links BETWEEN 0 AND 100000),
    expected_members integer NOT NULL CHECK(expected_members BETWEEN 0 AND 10000),
    frozen_context jsonb NOT NULL CHECK(jsonb_typeof(frozen_context)='object' AND octet_length(frozen_context::text)<=262144),
    prepared_hash text NOT NULL CHECK(prepared_hash ~ '^[0-9a-f]{64}$'),
    summary jsonb CHECK(jsonb_typeof(summary)='object' AND octet_length(summary::text)<=262144),
    content_hash text CHECK(content_hash ~ '^[0-9a-f]{64}$'), sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK((NOT sealed AND summary IS NULL AND content_hash IS NULL)
        OR (sealed AND summary IS NOT NULL AND content_hash=prepared_hash AND content_hash IS NOT NULL))
);
ALTER TABLE theme_member_intent ADD FOREIGN KEY(previous_member_run_id) REFERENCES theme_member_run(id);
CREATE FUNCTION guard_member_intent() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS(SELECT 1 FROM m1_job j JOIN candidate_report e ON e.id=NEW.evaluation_report_id
        JOIN candidate_report f ON f.id=NEW.freeze_report_id JOIN theme_evidence_run s ON s.id=NEW.evidence_run_id
        WHERE j.id=NEW.job_id AND j.kind='theme_members' AND j.manifest_id=e.input_manifest_id AND j.total_units=1
        AND e.sealed AND f.sealed AND s.sealed AND s.as_of<=f.as_of AND f.as_of<=e.as_of
        AND f.session_date<=e.session_date AND e.mode='exploratory' AND f.mode=e.mode AND s.mode=e.mode)
       OR NOT EXISTS(SELECT 1 FROM theme_observation WHERE run_id=NEW.evidence_run_id AND theme_id=NEW.theme_id)
       OR (NEW.previous_member_run_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM theme_member_run p JOIN candidate_report f ON f.id=NEW.freeze_report_id
           WHERE p.id=NEW.previous_member_run_id AND p.sealed AND p.as_of<f.as_of AND p.theme_id=NEW.theme_id AND p.mode=f.mode)) THEN
        RAISE EXCEPTION 'invalid member source context' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER member_intent_guard BEFORE INSERT ON theme_member_intent FOR EACH ROW EXECUTE FUNCTION guard_member_intent();

CREATE TABLE member_source_observation (
    run_id uuid NOT NULL REFERENCES theme_member_run(id),
    observation_id text NOT NULL,
    evidence_run_id uuid NOT NULL,
    theme_id text NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,observation_id),
    FOREIGN KEY(evidence_run_id,observation_id,theme_id) REFERENCES theme_observation(run_id,id,theme_id)
);
CREATE TABLE member_frozen_security (
    run_id uuid NOT NULL REFERENCES theme_member_run(id),
    security_id text NOT NULL CHECK(length(security_id) BETWEEN 1 AND 64),
    discovered boolean NOT NULL,
    previous_member_run_id uuid REFERENCES theme_member_run(id),
    formal_rank smallint CHECK(formal_rank BETWEEN 1 AND 8),
    response_rank smallint CHECK(response_rank BETWEEN 1 AND 8),
    content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=1048576),
    content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,security_id),
    CHECK(discovered OR previous_member_run_id IS NOT NULL),
    CHECK(formal_rank IS NULL OR previous_member_run_id IS NOT NULL)
);
CREATE UNIQUE INDEX member_formal_rank ON member_frozen_security(run_id,formal_rank) WHERE formal_rank IS NOT NULL;
CREATE UNIQUE INDEX member_response_rank ON member_frozen_security(run_id,response_rank) WHERE response_rank IS NOT NULL;
CREATE TABLE member_discovery_link (
    run_id uuid NOT NULL,
    security_id text NOT NULL,
    link_id text NOT NULL,
    observation_id text NOT NULL,
    evidence_run_id uuid NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,link_id),
    FOREIGN KEY(run_id,security_id) REFERENCES member_frozen_security(run_id,security_id),
    FOREIGN KEY(run_id,observation_id) REFERENCES member_source_observation(run_id,observation_id),
    FOREIGN KEY(evidence_run_id,link_id) REFERENCES theme_link(run_id,id)
);
CREATE INDEX member_discovery_by_security ON member_discovery_link(run_id,security_id,link_id);
CREATE TABLE theme_member_result (
    run_id uuid NOT NULL,
    security_id text NOT NULL,
    membership text NOT NULL CHECK(membership IN ('candidate','core','responsive')),
    discovered boolean NOT NULL,
    valid_from timestamptz,
    content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=1048576),
    content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(run_id,security_id),
    FOREIGN KEY(run_id,security_id) REFERENCES member_frozen_security(run_id,security_id),
    CHECK((membership='candidate' AND valid_from IS NULL) OR (membership<>'candidate' AND valid_from IS NOT NULL))
);
ALTER TABLE member_frozen_security ADD FOREIGN KEY(previous_member_run_id,security_id) REFERENCES theme_member_result(run_id,security_id);
CREATE INDEX member_results_by_role ON theme_member_result(run_id,membership,security_id);

CREATE FUNCTION guard_member_child() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE r theme_member_run; p member_frozen_security; l theme_link; c jsonb;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable member evidence' USING ERRCODE='55000'; END IF;
    SELECT * INTO STRICT r FROM theme_member_run WHERE id=NEW.run_id FOR UPDATE;
    IF r.sealed THEN RAISE EXCEPTION 'sealed member run' USING ERRCODE='55000'; END IF;
    IF TG_TABLE_NAME='member_source_observation' THEN
        IF NEW.evidence_run_id<>r.evidence_run_id OR NEW.theme_id<>r.theme_id THEN
            RAISE EXCEPTION 'member observation source mismatch' USING ERRCODE='23514';
        END IF;
    ELSIF TG_TABLE_NAME='member_frozen_security' THEN
        IF NEW.content->>'security_id' IS DISTINCT FROM NEW.security_id
            OR (NEW.content->>'discovered')::boolean IS DISTINCT FROM NEW.discovered
            OR (NEW.previous_member_run_id IS NOT NULL AND NEW.previous_member_run_id IS DISTINCT FROM r.previous_member_run_id)
            OR (NEW.formal_rank IS NOT NULL AND NOT coalesce(jsonb_array_length(NEW.content#>'{prior,active}')>0,false))
            OR (NOT NEW.discovered AND NEW.previous_member_run_id IS NULL) THEN
            RAISE EXCEPTION 'frozen member context mismatch' USING ERRCODE='23514';
        END IF;
        IF NEW.previous_member_run_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM theme_member_result v
            WHERE v.run_id=NEW.previous_member_run_id AND v.security_id=NEW.security_id AND v.membership<>'candidate') THEN
            RAISE EXCEPTION 'prior member was not confirmed' USING ERRCODE='23514';
        END IF;
        FOR c IN SELECT value FROM jsonb_array_elements(coalesce(NEW.content#>'{prior,active}','[]')) LOOP
            IF NOT EXISTS(SELECT 1 FROM theme_member_result v WHERE v.run_id=NEW.previous_member_run_id AND v.security_id=NEW.security_id
                AND (v.content->'confirmations') @> jsonb_build_array(c)) THEN
                RAISE EXCEPTION 'prior confirmation differs' USING ERRCODE='23514';
            END IF;
        END LOOP;
    ELSIF TG_TABLE_NAME='member_discovery_link' THEN
        SELECT * INTO STRICT l FROM theme_link WHERE run_id=NEW.evidence_run_id AND id=NEW.link_id;
        IF NEW.evidence_run_id<>r.evidence_run_id OR l.theme_id<>r.theme_id OR l.security_id<>NEW.security_id OR l.observation_id<>NEW.observation_id
           OR NOT EXISTS(SELECT 1 FROM member_frozen_security WHERE run_id=NEW.run_id AND security_id=NEW.security_id AND discovered) THEN
            RAISE EXCEPTION 'discovery link source mismatch' USING ERRCODE='23514';
        END IF;
    ELSE
        SELECT * INTO STRICT p FROM member_frozen_security WHERE run_id=NEW.run_id AND security_id=NEW.security_id;
        IF NEW.discovered<>p.discovered OR NEW.content->>'security_id' IS DISTINCT FROM NEW.security_id
            OR NEW.content->>'membership' IS DISTINCT FROM NEW.membership
            OR (NEW.content->>'discovered')::boolean IS DISTINCT FROM NEW.discovered
            OR (NEW.content->>'valid_from')::timestamptz IS DISTINCT FROM NEW.valid_from
            OR NEW.valid_from>r.as_of OR NOT coalesce(jsonb_typeof(NEW.content->'confirmations')='array',false)
            OR (NEW.membership='candidate') IS DISTINCT FROM (jsonb_array_length(NEW.content->'confirmations')=0) THEN
            RAISE EXCEPTION 'member result context mismatch' USING ERRCODE='23514';
        END IF;
        FOR c IN SELECT value FROM jsonb_array_elements(NEW.content->'confirmations') LOOP
            IF (c->>'confirmed_at')::timestamptz=r.as_of THEN
                IF c#>>'{basis,kind}' IN ('core_business','core_news') THEN
                    IF NOT EXISTS(SELECT 1 FROM member_discovery_link d WHERE d.run_id=NEW.run_id AND d.security_id=NEW.security_id AND d.link_id=c#>>'{basis,link_id}') THEN
                        RAISE EXCEPTION 'core confirmation needs original link' USING ERRCODE='23514';
                    END IF;
                ELSIF c#>>'{basis,kind}'='responsive' THEN
                    IF NOT coalesce((NEW.content#>>'{response,passed}')::boolean,false) THEN
                        RAISE EXCEPTION 'responsive confirmation needs completed test' USING ERRCODE='23514';
                    END IF;
                ELSE RAISE EXCEPTION 'unknown confirmation basis' USING ERRCODE='23514'; END IF;
            ELSIF NOT EXISTS(SELECT 1 FROM theme_member_result v WHERE v.run_id=p.previous_member_run_id AND v.security_id=NEW.security_id
                AND (v.content->'confirmations') @> jsonb_build_array(c)) THEN
                RAISE EXCEPTION 'confirmation cannot be backfilled or invented' USING ERRCODE='23514';
            END IF;
        END LOOP;
        IF NEW.membership<>'candidate' AND (
            (NEW.membership='core') IS DISTINCT FROM EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content->'confirmations') x WHERE x#>>'{basis,kind}' IN ('core_business','core_news'))
            OR NEW.valid_from IS DISTINCT FROM (SELECT min((x->>'confirmed_at')::timestamptz) FROM jsonb_array_elements(NEW.content->'confirmations') x
                WHERE NEW.membership<>'core' OR x#>>'{basis,kind}' IN ('core_business','core_news'))) THEN
            RAISE EXCEPTION 'member role and effective time differ from confirmations' USING ERRCODE='23514';
        END IF;
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER member_source_guard BEFORE INSERT OR UPDATE OR DELETE ON member_source_observation FOR EACH ROW EXECUTE FUNCTION guard_member_child();
CREATE TRIGGER member_pool_guard BEFORE INSERT OR UPDATE OR DELETE ON member_frozen_security FOR EACH ROW EXECUTE FUNCTION guard_member_child();
CREATE TRIGGER member_link_guard BEFORE INSERT OR UPDATE OR DELETE ON member_discovery_link FOR EACH ROW EXECUTE FUNCTION guard_member_child();
CREATE TRIGGER member_result_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_member_result FOR EACH ROW EXECUTE FUNCTION guard_member_child();

CREATE FUNCTION guard_member_run() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='INSERT' THEN
        IF NEW.sealed OR NOT EXISTS(SELECT 1 FROM theme_member_intent i JOIN candidate_report e ON e.id=i.evaluation_report_id
            WHERE i.job_id=NEW.id AND i.evidence_run_id=NEW.evidence_run_id AND i.theme_id=NEW.theme_id AND i.freeze_report_id=NEW.freeze_report_id
            AND i.evaluation_report_id=NEW.evaluation_report_id AND i.previous_member_run_id IS NOT DISTINCT FROM NEW.previous_member_run_id
            AND e.input_manifest_id=NEW.input_manifest_id AND e.as_of=NEW.as_of AND e.mode=NEW.mode)
            OR NEW.expected_observations<>(SELECT count(*) FROM theme_observation WHERE run_id=NEW.evidence_run_id AND theme_id=NEW.theme_id)
            OR NEW.expected_links<>(SELECT count(*) FROM theme_link WHERE run_id=NEW.evidence_run_id AND theme_id=NEW.theme_id)
            OR NEW.expected_members<>(SELECT count(*) FROM (
                SELECT security_id FROM theme_link WHERE run_id=NEW.evidence_run_id AND theme_id=NEW.theme_id
                UNION SELECT security_id FROM theme_member_result WHERE run_id=NEW.previous_member_run_id AND membership<>'candidate') members) THEN
            RAISE EXCEPTION 'member run context mismatch' USING ERRCODE='23514';
        END IF;
        RETURN NEW;
    END IF;
    IF TG_OP='DELETE' OR OLD.sealed OR NOT NEW.sealed
        OR (to_jsonb(NEW)-'sealed'-'summary'-'content_hash')<>(to_jsonb(OLD)-'sealed'-'summary'-'content_hash') THEN
        RAISE EXCEPTION 'immutable member run' USING ERRCODE='55000';
    END IF;
    IF (SELECT count(*) FROM member_source_observation WHERE run_id=NEW.id)<>NEW.expected_observations
        OR (SELECT count(*) FROM member_discovery_link WHERE run_id=NEW.id)<>NEW.expected_links
        OR (SELECT count(*) FROM member_frozen_security WHERE run_id=NEW.id)<>NEW.expected_members
        OR (SELECT count(*) FROM theme_member_result WHERE run_id=NEW.id)<>NEW.expected_members
        OR EXISTS(SELECT 1 FROM member_frozen_security p WHERE p.run_id=NEW.id AND p.discovered
            AND NOT EXISTS(SELECT 1 FROM member_discovery_link l WHERE l.run_id=p.run_id AND l.security_id=p.security_id))
        OR EXISTS(SELECT 1 FROM theme_member_result v WHERE v.run_id=NEW.id AND coalesce((v.content#>>'{response,passed}')::boolean,false)
            -- An unquoted null in a PostgreSQL text[] path is an SQL NULL element.
            -- Access the literal JSON key directly so completed responses can seal.
            AND (NEW.summary->'null'->>'status' IS DISTINCT FROM 'complete' OR NEW.summary->'null'->>'completed' IS DISTINCT FROM '999')) THEN
        RAISE EXCEPTION 'incomplete member output' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER member_run_guard BEFORE INSERT OR UPDATE OR DELETE ON theme_member_run FOR EACH ROW EXECUTE FUNCTION guard_member_run();
ALTER TABLE m1_committed_unit ADD COLUMN member_run_id uuid REFERENCES theme_member_run(id);
ALTER TABLE m1_committed_unit DROP CONSTRAINT m1_result_kind;
ALTER TABLE m1_committed_unit ADD CONSTRAINT m1_result_kind CHECK(num_nonnulls(input_unit_id,news_run_id,market_run_id,report_id,theme_run_id,member_run_id)<=1);
