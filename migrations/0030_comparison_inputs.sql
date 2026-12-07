-- Additive immutable inputs. Rollback keeps these rows; execution follows separately.
ALTER TABLE m1_job DROP CONSTRAINT m1_job_kind_check;
ALTER TABLE m1_job ADD CONSTRAINT m1_job_kind_check CHECK(kind IN
 ('capture_inputs','candidate_report','theme_evidence','theme_members','theme_episodes',
  'theme_states','theme_outcomes','theme_history','research_experiment','research_comparison'));

CREATE TABLE comparison_intent (
 job_id uuid PRIMARY KEY REFERENCES m1_job(id),
 original_job_id uuid NOT NULL REFERENCES research_result(job_id),
 original_result_hash text NOT NULL CHECK(original_result_hash ~ '^[0-9a-f]{64}$'),
 business_hash text NOT NULL CHECK(business_hash ~ '^[0-9a-f]{64}$'),
 payload jsonb NOT NULL CHECK(jsonb_typeof(payload)='object' AND octet_length(payload::text)<=16777216),
 header jsonb NOT NULL CHECK(jsonb_typeof(header)='object' AND octet_length(header::text)<=268435456),
 header_hash text NOT NULL CHECK(header_hash ~ '^[0-9a-f]{64}$'),
 header_bytes integer NOT NULL CHECK(header_bytes BETWEEN 1 AND 134217728),
 frozen_bytes integer NOT NULL CHECK(frozen_bytes BETWEEN header_bytes AND 134217728),
 expected_samples integer NOT NULL CHECK(expected_samples BETWEEN 0 AND 65536),
 expected_pages integer NOT NULL CHECK(expected_pages BETWEEN 0 AND 512),
 UNIQUE(job_id,original_job_id),
 CHECK(expected_pages=(expected_samples+127)/128),
 CHECK(header->>'content_hash' IS NOT DISTINCT FROM header_hash),
 CHECK(header->>'version' IS NOT DISTINCT FROM 'm4-comparison-frozen-input-v1'),
 CHECK(header#>'{original,context}' IS NOT DISTINCT FROM payload->'original'),
 CHECK((payload#>>'{original,job_id}')::uuid IS NOT DISTINCT FROM original_job_id),
 CHECK(payload#>>'{original,result_hash}' IS NOT DISTINCT FROM original_result_hash)
);
CREATE TRIGGER comparison_intent_immutable BEFORE UPDATE OR DELETE ON comparison_intent
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE TABLE comparison_input (
 job_id uuid NOT NULL,
 ordinal integer NOT NULL CHECK(ordinal BETWEEN 0 AND 511),
 original_job_id uuid NOT NULL,
 first_sample integer NOT NULL CHECK(first_sample=ordinal*128),
 sample_count integer NOT NULL CHECK(sample_count BETWEEN 1 AND 128),
 original_page_hash text NOT NULL CHECK(original_page_hash ~ '^[0-9a-f]{64}$'),
 content_hash text NOT NULL CHECK(content_hash ~ '^[0-9a-f]{64}$'),
 canonical_bytes integer NOT NULL CHECK(canonical_bytes BETWEEN 1 AND 8388608),
 content jsonb NOT NULL CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=16777216),
 PRIMARY KEY(job_id,ordinal),
 FOREIGN KEY(job_id,original_job_id) REFERENCES comparison_intent(job_id,original_job_id),
 FOREIGN KEY(original_job_id,ordinal) REFERENCES research_batch(job_id,ordinal),
 CHECK(content->>'content_hash' IS NOT DISTINCT FROM content_hash),
 CHECK((content->>'ordinal')::int IS NOT DISTINCT FROM ordinal),
 CHECK(content->>'original_page_hash' IS NOT DISTINCT FROM original_page_hash),
 CHECK(content->>'version' IS NOT DISTINCT FROM 'm4-comparison-frozen-input-v1'),
 CHECK(jsonb_array_length(content->'features') IS NOT DISTINCT FROM sample_count),
 CHECK(jsonb_array_length(content->'cohorts') IS NOT DISTINCT FROM sample_count)
);
CREATE TRIGGER comparison_input_immutable BEFORE UPDATE OR DELETE ON comparison_input
 FOR EACH ROW EXECUTE FUNCTION reject_mutation();

CREATE FUNCTION guard_comparison_input() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i comparison_intent; p jsonb;
BEGIN
 SELECT * INTO STRICT i FROM comparison_intent WHERE job_id=NEW.job_id;
 p := i.header#>'{plan,input_pages}'->NEW.ordinal;
 IF NEW.ordinal>=i.expected_pages OR p IS NULL
  OR NEW.content->>'header_hash' IS DISTINCT FROM i.header_hash
  OR NEW.first_sample IS DISTINCT FROM (p->>'first_sample')::int
  OR NEW.sample_count IS DISTINCT FROM (p->>'samples')::int
  OR NOT EXISTS(SELECT 1 FROM research_batch b WHERE b.job_id=NEW.original_job_id
    AND b.ordinal=NEW.ordinal AND b.first_sample=NEW.first_sample
    AND b.sample_count=NEW.sample_count AND b.content_hash=NEW.original_page_hash)
  OR EXISTS(SELECT 1 FROM jsonb_array_elements(NEW.content->'features') WITH ORDINALITY f(v,n)
    LEFT JOIN research_sample s ON s.job_id=NEW.original_job_id AND s.ordinal=NEW.first_sample+f.n-1
    WHERE s.ordinal IS NULL OR f.v#>>'{original,original_sample_hash}' IS DISTINCT FROM s.content_hash
     OR (f.v#>>'{original,ordinal}')::int IS DISTINCT FROM s.ordinal
     OR f.v#>>'{original,sample_id}' IS DISTINCT FROM s.sample_id
     OR NEW.content->'cohorts'->(f.n-1)::int->>'original_sample_hash' IS DISTINCT FROM s.content_hash
     OR NEW.content->'cohorts'->(f.n-1)::int->>'feature_row_hash' IS DISTINCT FROM f.v->>'content_hash')
 THEN RAISE EXCEPTION 'comparison input differs from original batch' USING ERRCODE='23514'; END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER comparison_input_guard BEFORE INSERT ON comparison_input
 FOR EACH ROW EXECUTE FUNCTION guard_comparison_input();

CREATE FUNCTION check_comparison_registration(selected_job uuid) RETURNS void LANGUAGE plpgsql AS $$
DECLARE i comparison_intent; j m1_job;
BEGIN
 SELECT * INTO STRICT j FROM m1_job WHERE id=selected_job;
 SELECT * INTO i FROM comparison_intent WHERE job_id=selected_job;
 IF NOT FOUND THEN RAISE EXCEPTION 'comparison intent missing' USING ERRCODE='23514'; END IF;
 IF j.kind<>'research_comparison'
  OR i.payload->>'intent_key' IS DISTINCT FROM j.intent_key
  OR i.payload->'retry' IS DISTINCT FROM j.retry
  OR i.header#>>'{plan,build_fingerprint}' IS DISTINCT FROM j.build_fingerprint
  OR i.header#>>'{plan,request_hash}' IS DISTINCT FROM i.business_hash
  OR (i.header#>>'{plan,registered_samples}')::int IS DISTINCT FROM i.expected_samples
  OR jsonb_array_length(i.header#>'{plan,input_pages}') IS DISTINCT FROM i.expected_pages
  OR jsonb_array_length(i.header#>'{plan,units}') IS DISTINCT FROM j.total_units
  OR j.total_units<>(i.expected_pages+1)/2+7+i.expected_pages+1
  OR (i.header#>>'{original,partial}')::boolean IS DISTINCT FROM false
  OR (i.header#>>'{original,committed_samples}')::int IS DISTINCT FROM i.expected_samples
  OR (i.header#>>'{original,context,through_batches}')::int IS DISTINCT FROM i.expected_pages
  OR NOT EXISTS(SELECT 1 FROM research_result r JOIN m1_job origin ON origin.id=r.job_id
    WHERE r.job_id=i.original_job_id AND r.content_hash=i.original_result_hash
     AND r.content=i.header#>'{original,result,content}'
     AND r.sealed_at<=(i.payload#>>'{original,read_as_of}')::timestamptz
     AND origin.state='succeeded' AND origin.manifest_id=j.manifest_id)
  OR (SELECT count(*) FROM comparison_input WHERE job_id=selected_job)<>i.expected_pages
  OR (SELECT COALESCE(sum(sample_count),0) FROM comparison_input WHERE job_id=selected_job)<>i.expected_samples
  OR i.header_bytes+(SELECT COALESCE(sum(canonical_bytes),0) FROM comparison_input WHERE job_id=selected_job)<>i.frozen_bytes
 THEN RAISE EXCEPTION 'incomplete comparison registration' USING ERRCODE='23514'; END IF;
END; $$;
CREATE FUNCTION check_comparison_registration_row() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF TG_TABLE_NAME='m1_job' THEN PERFORM check_comparison_registration(NEW.id);
 ELSE PERFORM check_comparison_registration(NEW.job_id); END IF;
 RETURN NULL;
END; $$;
CREATE CONSTRAINT TRIGGER comparison_job_complete AFTER INSERT ON m1_job
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN(NEW.kind='research_comparison')
 EXECUTE FUNCTION check_comparison_registration_row();
CREATE CONSTRAINT TRIGGER comparison_intent_complete AFTER INSERT ON comparison_intent
 DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_comparison_registration_row();
