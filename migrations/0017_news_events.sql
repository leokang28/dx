CREATE TABLE news_discovery_run (
    id uuid PRIMARY KEY,intent_key text NOT NULL UNIQUE,request_hash text NOT NULL,
    input_manifest_id uuid NOT NULL REFERENCES direct_input_manifest(id),
    as_of timestamptz NOT NULL,mode text NOT NULL CHECK(mode IN ('strict_live','historical_public','exploratory')),
    rule_kind text NOT NULL DEFAULT 'm1_news_rules' CHECK(rule_kind='m1_news_rules'),rule_version text NOT NULL,rule_hash text NOT NULL,
    dictionary_kind text NOT NULL DEFAULT 'm1_entity_dictionary' CHECK(dictionary_kind='m1_entity_dictionary'),dictionary_version text NOT NULL,dictionary_hash text NOT NULL,
    expected_articles integer NOT NULL CHECK(expected_articles BETWEEN 0 AND 700000),
    candidate_count integer CHECK(candidate_count BETWEEN 0 AND 3500000),
    similarities jsonb,content_hash text,sealed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY(rule_kind,rule_version) REFERENCES frozen_policy(kind,version),
    FOREIGN KEY(dictionary_kind,dictionary_version) REFERENCES frozen_policy(kind,version),
    CHECK(sealed=(content_hash IS NOT NULL AND candidate_count IS NOT NULL AND similarities IS NOT NULL))
);
CREATE TABLE article_evidence (
    id uuid PRIMARY KEY,input_unit_id uuid NOT NULL,member_ordinal integer NOT NULL,
    source text NOT NULL,public_id text NOT NULL,source_content_hash text NOT NULL,
    published_at timestamptz NOT NULL,first_read_at timestamptz NOT NULL,
    title_only boolean NOT NULL,title_excerpt text NOT NULL CHECK(length(title_excerpt)<=512),source_url text,
    UNIQUE(input_unit_id,member_ordinal),
    FOREIGN KEY(input_unit_id,member_ordinal) REFERENCES direct_input_member(unit_id,ordinal)
);
CREATE TABLE news_run_article (
    run_id uuid NOT NULL REFERENCES news_discovery_run(id),evidence_id uuid NOT NULL REFERENCES article_evidence(id),
    PRIMARY KEY(run_id,evidence_id)
);
CREATE TABLE news_event (
    id text PRIMARY KEY CHECK(id ~ '^[0-9a-f]{64}$'),kind text NOT NULL,
    rule_hash text NOT NULL,group_fingerprint text NOT NULL,
    anchor_evidence_id uuid NOT NULL REFERENCES article_evidence(id),
    first_known_at timestamptz NOT NULL,created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX news_event_group_lookup ON news_event(rule_hash,kind,group_fingerprint);
-- Append-only reservations keep concurrent/late membership inside one dedup window.
CREATE TABLE news_event_extent (
    event_id text NOT NULL REFERENCES news_event(id),run_id uuid NOT NULL REFERENCES news_discovery_run(id),
    first_publication timestamptz NOT NULL,last_publication timestamptz NOT NULL,
    CHECK(last_publication>=first_publication AND last_publication-first_publication<interval '7 days'),
    PRIMARY KEY(event_id,run_id)
);
CREATE TRIGGER news_event_extent_immutable BEFORE UPDATE OR DELETE ON news_event_extent FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TABLE event_evidence (
    event_id text NOT NULL REFERENCES news_event(id),evidence_id uuid NOT NULL REFERENCES article_evidence(id),
    known_at timestamptz NOT NULL,PRIMARY KEY(event_id,evidence_id)
);
CREATE TABLE news_run_candidate (
    run_id uuid NOT NULL REFERENCES news_discovery_run(id),ordinal integer NOT NULL CHECK(ordinal>=0 AND ordinal<3500000),
    event_id text NOT NULL REFERENCES news_event(id),anchor_evidence_id uuid NOT NULL REFERENCES article_evidence(id),
    expected_members integer NOT NULL CHECK(expected_members BETWEEN 1 AND 700000),
    content jsonb NOT NULL CHECK(octet_length(content::text)<=2097152),content_hash text NOT NULL,
    members_hash text NOT NULL,
    PRIMARY KEY(run_id,ordinal)
);
CREATE TABLE news_candidate_evidence (
    run_id uuid NOT NULL,ordinal integer NOT NULL,evidence_id uuid NOT NULL,
    PRIMARY KEY(run_id,ordinal,evidence_id),
    FOREIGN KEY(run_id,ordinal) REFERENCES news_run_candidate(run_id,ordinal),
    FOREIGN KEY(run_id,evidence_id) REFERENCES news_run_article(run_id,evidence_id)
);
CREATE INDEX news_candidate_article_lookup ON news_candidate_evidence(run_id,evidence_id);
CREATE TABLE event_relation (
    id uuid PRIMARY KEY,content_hash text NOT NULL UNIQUE,
    from_event text NOT NULL REFERENCES news_event(id),to_event text NOT NULL REFERENCES news_event(id),
    kind text NOT NULL CHECK(kind IN ('merge','split','updates','refutes')),
    evidence_id uuid NOT NULL REFERENCES article_evidence(id),effective_at timestamptz NOT NULL,known_at timestamptz NOT NULL,
    reason text NOT NULL CHECK(length(reason) BETWEEN 1 AND 1024),recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK(from_event<>to_event)
);
CREATE INDEX event_relation_history ON event_relation(from_event,known_at,effective_at,id);
CREATE TRIGGER article_evidence_immutable BEFORE UPDATE OR DELETE ON article_evidence FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER news_event_immutable BEFORE UPDATE OR DELETE ON news_event FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER event_evidence_immutable BEFORE UPDATE OR DELETE ON event_evidence FOR EACH ROW EXECUTE FUNCTION reject_mutation();
CREATE TRIGGER event_relation_immutable BEFORE UPDATE OR DELETE ON event_relation FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE FUNCTION guard_article_reference() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS(SELECT 1 FROM direct_input_member m JOIN direct_input_unit u ON u.id=m.unit_id
      WHERE m.unit_id=NEW.input_unit_id AND m.ordinal=NEW.member_ordinal AND m.accepted AND u.state='sealed'
      AND m.source_content_hash=NEW.source_content_hash AND m.source_key->>'kind'='news'
      AND m.source_key->'key'->>'public_id'=NEW.public_id
      AND (m.source_key->'key'->>'published_at')::timestamptz=NEW.published_at
      AND (u.metadata->>'first_read_at')::timestamptz=NEW.first_read_at) THEN
      RAISE EXCEPTION 'article reference conflicts with input' USING ERRCODE='23514';
    END IF; RETURN NEW;
END; $$;
CREATE TRIGGER article_reference_guard BEFORE INSERT ON article_evidence FOR EACH ROW EXECUTE FUNCTION guard_article_reference();

CREATE FUNCTION guard_news_run_child() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE is_sealed boolean;
BEGIN
    IF TG_OP<>'INSERT' THEN RAISE EXCEPTION 'immutable discovery member' USING ERRCODE='55000'; END IF;
    SELECT sealed INTO STRICT is_sealed FROM news_discovery_run WHERE id=NEW.run_id FOR UPDATE;
    IF is_sealed THEN RAISE EXCEPTION 'sealed discovery run' USING ERRCODE='55000'; END IF;
    IF TG_TABLE_NAME='news_run_article' THEN
      IF NOT EXISTS(
        SELECT 1 FROM article_evidence a JOIN direct_input_unit u ON u.id=a.input_unit_id
        JOIN news_discovery_run r ON r.id=NEW.run_id AND r.input_manifest_id=u.manifest_id
        WHERE a.id=NEW.evidence_id AND a.published_at<=r.as_of AND (r.mode<>'strict_live' OR a.first_read_at<=r.as_of)
      ) THEN RAISE EXCEPTION 'article outside discovery context' USING ERRCODE='23514'; END IF;
    END IF;
    RETURN NEW;
END; $$;
CREATE TRIGGER news_run_article_guard BEFORE INSERT OR UPDATE OR DELETE ON news_run_article FOR EACH ROW EXECUTE FUNCTION guard_news_run_child();
CREATE TRIGGER news_candidate_guard BEFORE INSERT OR UPDATE OR DELETE ON news_run_candidate FOR EACH ROW EXECUTE FUNCTION guard_news_run_child();
CREATE TRIGGER news_candidate_evidence_guard BEFORE INSERT OR UPDATE OR DELETE ON news_candidate_evidence FOR EACH ROW EXECUTE FUNCTION guard_news_run_child();
CREATE FUNCTION guard_news_run() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE input_sealed boolean;
BEGIN
    IF TG_OP='INSERT' THEN
        SELECT sealed INTO STRICT input_sealed FROM direct_input_manifest WHERE id=NEW.input_manifest_id;
        IF NEW.sealed OR NOT input_sealed OR NOT EXISTS(
            SELECT 1 FROM direct_input_manifest m
            JOIN frozen_policy p ON p.kind=NEW.rule_kind AND p.version=NEW.rule_version AND p.content_hash=NEW.rule_hash
            JOIN frozen_policy d ON d.kind=NEW.dictionary_kind AND d.version=NEW.dictionary_version AND d.content_hash=NEW.dictionary_hash
            WHERE m.id=NEW.input_manifest_id AND (m.plan->>'as_of')::timestamptz=NEW.as_of AND m.plan->>'mode'=NEW.mode
        ) THEN RAISE EXCEPTION 'unsealed input or invalid new discovery run' USING ERRCODE='55000'; END IF;
        RETURN NEW;
    END IF;
    IF TG_OP='DELETE' OR OLD.sealed OR NOT NEW.sealed OR (to_jsonb(NEW)-'sealed'-'candidate_count'-'similarities'-'content_hash')<>(to_jsonb(OLD)-'sealed'-'candidate_count'-'similarities'-'content_hash') THEN RAISE EXCEPTION 'immutable discovery run' USING ERRCODE='55000'; END IF;
    IF (SELECT count(*) FROM news_run_article WHERE run_id=NEW.id)<>NEW.expected_articles
      OR (SELECT count(*) FROM news_run_candidate WHERE run_id=NEW.id)<>NEW.candidate_count
      OR EXISTS(SELECT 1 FROM news_run_candidate c WHERE c.run_id=NEW.id AND (c.ordinal>=NEW.candidate_count OR c.expected_members<>(SELECT count(*) FROM news_candidate_evidence e WHERE e.run_id=c.run_id AND e.ordinal=c.ordinal)))
      OR EXISTS(SELECT 1 FROM news_run_article a WHERE a.run_id=NEW.id AND NOT EXISTS(SELECT 1 FROM news_candidate_evidence c WHERE c.run_id=a.run_id AND c.evidence_id=a.evidence_id)) THEN
        RAISE EXCEPTION 'incomplete discovery output' USING ERRCODE='23514';
    END IF;RETURN NEW;
END; $$;
CREATE TRIGGER news_run_guard BEFORE INSERT OR UPDATE OR DELETE ON news_discovery_run FOR EACH ROW EXECUTE FUNCTION guard_news_run();
