CREATE TABLE market_discovery_run (
    id uuid PRIMARY KEY,intent_key text NOT NULL UNIQUE,request_hash text NOT NULL,
    input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),session_date date NOT NULL,as_of timestamptz NOT NULL,
    mode text NOT NULL CHECK(mode='exploratory'),
    rule_kind text NOT NULL DEFAULT 'm1_market_rules' CHECK(rule_kind='m1_market_rules'),rule_version text NOT NULL,rule_hash text NOT NULL,
    return_kind text NOT NULL DEFAULT 'm1_return_policy' CHECK(return_kind='m1_return_policy'),return_version text NOT NULL,return_hash text NOT NULL,
    calendar_kind text NOT NULL DEFAULT 'm1_market_calendar' CHECK(calendar_kind='m1_market_calendar'),calendar_version text NOT NULL,calendar_hash text NOT NULL,
    numeric_environment text NOT NULL,build_fingerprint text NOT NULL,
    expected_securities integer NOT NULL CHECK(expected_securities BETWEEN 0 AND 10000),
    edge_count integer CHECK(edge_count BETWEEN 0 AND 32640),group_count integer CHECK(group_count BETWEEN 0 AND 256),
    feature_summary jsonb,graph_summary jsonb,capabilities jsonb,content_hash text,sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY(rule_kind,rule_version) REFERENCES frozen_policy(kind,version),
    FOREIGN KEY(return_kind,return_version) REFERENCES frozen_policy(kind,version),
    FOREIGN KEY(calendar_kind,calendar_version) REFERENCES frozen_policy(kind,version),
    CHECK(sealed=(content_hash IS NOT NULL AND edge_count IS NOT NULL AND group_count IS NOT NULL AND feature_summary IS NOT NULL AND graph_summary IS NOT NULL AND capabilities IS NOT NULL))
);
CREATE TABLE daily_security_feature (
    run_id uuid NOT NULL REFERENCES market_discovery_run(id),security_id text NOT NULL,
    activity_status text NOT NULL,return_status text NOT NULL,residual_status text NOT NULL,
    current_input_unit uuid,current_member_ordinal integer,
    content jsonb NOT NULL CHECK(octet_length(content::text)<=1048576),content_hash text NOT NULL,
    PRIMARY KEY(run_id,security_id),
    FOREIGN KEY(current_input_unit,current_member_ordinal) REFERENCES direct_input_member(unit_id,ordinal),
    CHECK((current_input_unit IS NULL)=(current_member_ordinal IS NULL))
);
CREATE INDEX daily_feature_activity ON daily_security_feature(run_id,activity_status,security_id);
CREATE INDEX daily_feature_return ON daily_security_feature(run_id,return_status,security_id);
CREATE TABLE candidate_edge (
    run_id uuid NOT NULL,left_security text NOT NULL,right_security text NOT NULL,
    status text NOT NULL,content jsonb NOT NULL CHECK(octet_length(content::text)<=16384),content_hash text NOT NULL,
    PRIMARY KEY(run_id,left_security,right_security),CHECK(left_security<right_security),
    FOREIGN KEY(run_id,left_security) REFERENCES daily_security_feature(run_id,security_id),
    FOREIGN KEY(run_id,right_security) REFERENCES daily_security_feature(run_id,security_id)
);
CREATE TABLE candidate_group (
    run_id uuid NOT NULL REFERENCES market_discovery_run(id),id text NOT NULL,
    status text NOT NULL,expected_members integer NOT NULL CHECK(expected_members BETWEEN 3 AND 256),
    content jsonb NOT NULL CHECK(octet_length(content::text)<=65536),content_hash text NOT NULL,
    PRIMARY KEY(run_id,id)
);
CREATE TABLE candidate_member (
    run_id uuid NOT NULL,group_id text NOT NULL,security_id text NOT NULL,
    PRIMARY KEY(run_id,group_id,security_id),
    FOREIGN KEY(run_id,group_id) REFERENCES candidate_group(run_id,id),
    FOREIGN KEY(run_id,security_id) REFERENCES daily_security_feature(run_id,security_id)
);
CREATE FUNCTION guard_market_child() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE is_sealed boolean;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable market output' USING ERRCODE='55000'; END IF;
    SELECT sealed INTO STRICT is_sealed FROM market_discovery_run WHERE id=NEW.run_id FOR UPDATE;
    IF is_sealed THEN RAISE EXCEPTION 'sealed market output' USING ERRCODE='55000'; END IF;
    IF TG_TABLE_NAME='daily_security_feature' THEN
        IF NEW.current_input_unit IS NOT NULL AND NOT EXISTS(
            SELECT 1 FROM direct_input_member m JOIN direct_input_unit u ON u.id=m.unit_id JOIN market_discovery_run r ON r.input_manifest_id=u.manifest_id
            WHERE r.id=NEW.run_id AND m.unit_id=NEW.current_input_unit AND m.ordinal=NEW.current_member_ordinal AND m.accepted
            AND m.source_key->>'kind'='market' AND m.source_key->'key'->>'code'=NEW.security_id
            AND (m.source_key->'key'->>'time')::date=r.session_date
        ) THEN RAISE EXCEPTION 'feature source reference mismatch' USING ERRCODE='23514'; END IF;
    END IF; RETURN NEW;
END; $$;
CREATE TRIGGER daily_security_feature_guard BEFORE INSERT OR UPDATE OR DELETE ON daily_security_feature FOR EACH ROW EXECUTE FUNCTION guard_market_child();
CREATE TRIGGER candidate_edge_guard BEFORE INSERT OR UPDATE OR DELETE ON candidate_edge FOR EACH ROW EXECUTE FUNCTION guard_market_child();
CREATE TRIGGER candidate_group_guard BEFORE INSERT OR UPDATE OR DELETE ON candidate_group FOR EACH ROW EXECUTE FUNCTION guard_market_child();
CREATE TRIGGER candidate_member_guard BEFORE INSERT OR UPDATE OR DELETE ON candidate_member FOR EACH ROW EXECUTE FUNCTION guard_market_child();
CREATE FUNCTION guard_market_run() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='INSERT' THEN
        IF NEW.sealed OR NOT EXISTS(
            SELECT 1 FROM direct_input_manifest m
            JOIN frozen_policy p ON p.kind=NEW.rule_kind AND p.version=NEW.rule_version AND p.content_hash=NEW.rule_hash
            JOIN frozen_policy r ON r.kind=NEW.return_kind AND r.version=NEW.return_version AND r.content_hash=NEW.return_hash
            JOIN frozen_policy c ON c.kind=NEW.calendar_kind AND c.version=NEW.calendar_version AND c.content_hash=NEW.calendar_hash
            WHERE m.id=NEW.input_manifest_id AND m.sealed AND (m.plan->>'as_of')::timestamptz=NEW.as_of AND m.plan->>'mode'=NEW.mode
        ) THEN RAISE EXCEPTION 'market run context mismatch' USING ERRCODE='23514'; END IF;RETURN NEW;
    END IF;
    IF TG_OP='DELETE' OR OLD.sealed OR NOT NEW.sealed OR
       (to_jsonb(NEW)-'sealed'-'edge_count'-'group_count'-'feature_summary'-'graph_summary'-'capabilities'-'content_hash') <>
       (to_jsonb(OLD)-'sealed'-'edge_count'-'group_count'-'feature_summary'-'graph_summary'-'capabilities'-'content_hash') THEN
       RAISE EXCEPTION 'immutable market run' USING ERRCODE='55000';
    END IF;
    IF (SELECT count(*) FROM daily_security_feature WHERE run_id=NEW.id)<>NEW.expected_securities
      OR (SELECT count(*) FROM candidate_edge WHERE run_id=NEW.id)<>NEW.edge_count
      OR (SELECT count(*) FROM candidate_group WHERE run_id=NEW.id)<>NEW.group_count
      OR EXISTS(SELECT 1 FROM candidate_group g WHERE g.run_id=NEW.id AND g.expected_members<>(SELECT count(*) FROM candidate_member m WHERE m.run_id=g.run_id AND m.group_id=g.id)) THEN
      RAISE EXCEPTION 'incomplete market output' USING ERRCODE='23514';
    END IF;RETURN NEW;
END; $$;
CREATE TRIGGER market_run_guard BEFORE INSERT OR UPDATE OR DELETE ON market_discovery_run FOR EACH ROW EXECUTE FUNCTION guard_market_run();
