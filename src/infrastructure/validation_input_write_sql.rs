//! Fixed single-original write queries. All business values are bound parameters.
pub(super) const SOURCE: &str = "INSERT INTO validation_evaluation_source
 (job_id,source_ordinal,scenario_id,comparison_job_id,identity,comparison_context,registered_samples,expected_pages)
 SELECT job_id,source_ordinal,scenario_id,comparison_job_id,identity,comparison_context,registered_samples,expected_pages
 FROM jsonb_to_record($1::text::jsonb) AS s(job_id uuid,source_ordinal int,scenario_id text,comparison_job_id uuid,
 identity jsonb,comparison_context jsonb,registered_samples int,expected_pages int)";
pub(super) const PAGE: &str = "INSERT INTO validation_evaluation_page
 (job_id,source_ordinal,ordinal,comparison_job_id,first_sample,sample_count,content_hash,canonical_bytes,content)
 SELECT job_id,source_ordinal,$3,comparison_job_id,$4,$5,$6,$7,$8::text::jsonb FROM validation_evaluation_source
 WHERE job_id=$1 AND source_ordinal=$2";
pub(super) const SCAN: &str = "INSERT INTO validation_evaluation_scan
 (job_id,source_ordinal,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5::text::jsonb)";
pub(super) const ANCHOR: &str = "INSERT INTO validation_evaluation_publication_source
 (job_id,source_ordinal,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes)
 VALUES($1,$2,$3,$4,$5,$6,$7)";
pub(super) const RECEIPT: &str = "INSERT INTO validation_statistics_receipt
 (job_id,ordinal,unit_hash,result_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes)
 VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)";
pub(super) const PAGE_PUBLICATION: &str = "INSERT INTO validation_evaluation_page_publication
 (job_id,source_ordinal,page_ordinal,unit_ordinal,unit_hash,content_hash,generation,owner_token)
 VALUES($1,$2,$3,$4,$5,$6,$7,$8)";
pub(super) const SCAN_PUBLICATION: &str = "INSERT INTO validation_evaluation_scan_publication
 (job_id,source_ordinal,content_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes)
 VALUES($1,$2,$3,$4,$5,$6,$7,$8)";
