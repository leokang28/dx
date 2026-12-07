ALTER TABLE m1_job ADD CONSTRAINT m1_owner_pair CHECK((owner_token IS NULL)=(lease_until IS NULL));
CREATE FUNCTION guard_new_m1_job() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.state<>'queued' OR NEW.checkpoint<>0 OR NEW.generation<>0 OR NEW.attempt_count<>0
    OR NEW.owner_token IS NOT NULL OR NEW.lease_until IS NOT NULL OR NEW.last_error IS NOT NULL THEN
    RAISE EXCEPTION 'invalid initial M1 job state' USING ERRCODE='23514';
 END IF;RETURN NEW;
END; $$;
CREATE TRIGGER m1_job_insert_guard BEFORE INSERT ON m1_job FOR EACH ROW EXECUTE FUNCTION guard_new_m1_job();
CREATE TABLE candidate_report_intent (
    job_id uuid PRIMARY KEY REFERENCES m1_job(id),business_hash text NOT NULL,
    payload jsonb NOT NULL CHECK(octet_length(payload::text)<=12582912),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE TRIGGER report_intent_immutable BEFORE UPDATE OR DELETE ON candidate_report_intent FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TABLE candidate_report (
    id uuid PRIMARY KEY REFERENCES candidate_report_intent(job_id),input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    news_run_id uuid NOT NULL REFERENCES news_discovery_run(id),market_run_id uuid NOT NULL REFERENCES market_discovery_run(id),
    session_date date NOT NULL,as_of timestamptz NOT NULL,mode text NOT NULL CHECK(mode='exploratory'),
    expected_news integer NOT NULL CHECK(expected_news BETWEEN 0 AND 3500000),
    summary jsonb,content_hash text,sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK(sealed=(summary IS NOT NULL AND content_hash IS NOT NULL))
);
CREATE TABLE report_news_context (
    report_id uuid NOT NULL REFERENCES candidate_report(id),ordinal integer NOT NULL,
    news_run_id uuid NOT NULL,event_id text NOT NULL REFERENCES news_event(id),
    response_status text NOT NULL,content jsonb NOT NULL CHECK(octet_length(content::text)<=2097152),content_hash text NOT NULL,
    PRIMARY KEY(report_id,ordinal),FOREIGN KEY(news_run_id,ordinal) REFERENCES news_run_candidate(run_id,ordinal)
);
CREATE INDEX report_news_response ON report_news_context(report_id,response_status,ordinal);
ALTER TABLE m1_committed_unit ADD COLUMN news_run_id uuid REFERENCES news_discovery_run(id);
ALTER TABLE m1_committed_unit ADD COLUMN market_run_id uuid REFERENCES market_discovery_run(id);
ALTER TABLE m1_committed_unit ADD COLUMN report_id uuid REFERENCES candidate_report(id);
ALTER TABLE m1_committed_unit ADD CONSTRAINT m1_result_kind CHECK(num_nonnulls(input_unit_id,news_run_id,market_run_id,report_id)<=1);
CREATE FUNCTION guard_report_context() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE r candidate_report;
BEGIN
 IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable report context' USING ERRCODE='55000'; END IF;
 SELECT * INTO STRICT r FROM candidate_report WHERE id=NEW.report_id FOR UPDATE;
 IF r.sealed OR NEW.news_run_id<>r.news_run_id OR NOT EXISTS(SELECT 1 FROM news_run_candidate n WHERE n.run_id=NEW.news_run_id AND n.ordinal=NEW.ordinal AND n.event_id=NEW.event_id) THEN
    RAISE EXCEPTION 'invalid report news context' USING ERRCODE='23514';
 END IF;RETURN NEW;
END; $$;
CREATE TRIGGER report_context_guard BEFORE INSERT OR UPDATE OR DELETE ON report_news_context FOR EACH ROW EXECUTE FUNCTION guard_report_context();
CREATE FUNCTION guard_candidate_report() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_OP='INSERT' THEN
    IF NEW.sealed OR NOT EXISTS(
        SELECT 1 FROM candidate_report_intent i JOIN m1_job j ON j.id=i.job_id
        JOIN news_discovery_run n ON n.id=NEW.news_run_id JOIN market_discovery_run m ON m.id=NEW.market_run_id
        WHERE i.job_id=NEW.id AND j.kind='candidate_report' AND j.manifest_id=NEW.input_manifest_id
        AND n.sealed AND m.sealed AND n.input_manifest_id=NEW.input_manifest_id AND m.input_manifest_id=NEW.input_manifest_id
        AND n.as_of=NEW.as_of AND m.as_of=NEW.as_of AND m.session_date=NEW.session_date AND n.mode=NEW.mode AND m.mode=NEW.mode
        AND NEW.expected_news=n.candidate_count
    ) THEN RAISE EXCEPTION 'invalid report components' USING ERRCODE='23514'; END IF;RETURN NEW;
 END IF;
 IF TG_OP='DELETE' OR OLD.sealed OR NOT NEW.sealed OR
    (to_jsonb(NEW)-'sealed'-'summary'-'content_hash')<>(to_jsonb(OLD)-'sealed'-'summary'-'content_hash') THEN
    RAISE EXCEPTION 'immutable report' USING ERRCODE='55000';
 END IF;
 IF (SELECT count(*) FROM report_news_context WHERE report_id=NEW.id)<>NEW.expected_news THEN
    RAISE EXCEPTION 'incomplete report context' USING ERRCODE='23514';
 END IF;RETURN NEW;
END; $$;
CREATE TRIGGER candidate_report_guard BEFORE INSERT OR UPDATE OR DELETE ON candidate_report FOR EACH ROW EXECUTE FUNCTION guard_candidate_report();
