//! Historical publication relations/cost only. Full typed body recovery is a separate proof.
use super::{validation_history_snapshot::HistorySnapshot, validation_input_reads::checked};
use crate::application::{
    error::Result,
    validation_registered_sources::RegistrationSourceCheck,
    validation_statistics_registration::{ValidationPublicationCost, ValidationStatisticsUsage},
};
use crate::domain::state_inputs::conflict;
use chrono::{DateTime, Utc};
use sqlx::Row;
use uuid::Uuid;

pub(super) const MEASURE:&str="SELECT
 (SELECT count(*) FROM validation_evaluation_publication_source WHERE job_id=$1) AS sources,
 (SELECT count(*) FROM validation_evaluation_scan_publication WHERE job_id=$1) AS scans,
 (SELECT count(*) FROM validation_evaluation_page_publication WHERE job_id=$1) AS pages,
 (SELECT coalesce(sum(octet_length(to_jsonb(s)::text)),0)::bigint FROM validation_evaluation_publication_source s WHERE job_id=$1)
 +(SELECT coalesce(sum(octet_length(to_jsonb(s)::text)),0)::bigint FROM validation_evaluation_scan_publication s WHERE job_id=$1) AS cost_bytes,
 (SELECT coalesce(sum(octet_length(to_jsonb(p)::text)),0)::bigint FROM validation_evaluation_page_publication p WHERE job_id=$1) AS page_bytes";

pub(super) const COMPLETE:&str="SELECT
 NOT EXISTS(SELECT 1 FROM validation_evaluation_publication_source s
  LEFT JOIN validation_statistics_source o ON (o.job_id,o.ordinal)=(s.job_id,s.source_ordinal)
  LEFT JOIN validation_evaluation_source b ON (b.job_id,b.source_ordinal)=(s.job_id,s.source_ordinal)
  LEFT JOIN m1_attempt a ON (a.job_id,a.generation)=(s.job_id,s.generation)
  WHERE s.job_id=p.job_id AND (o.job_id IS NULL OR b.job_id IS NULL OR o.outcome<>'published'
   OR s.source_ordinal<0 OR s.source_ordinal>=p.source_count
   OR o.comparison_job_id IS DISTINCT FROM b.comparison_job_id
   OR o.content#>>'{source,scenario_id}' IS DISTINCT FROM b.scenario_id
   OR o.content#>>'{source,source_hash}' IS DISTINCT FROM b.identity->>'source_hash'
   OR o.content#>'{source,comparison}' IS DISTINCT FROM b.comparison_context
   OR (o.content#>>'{source,original_counts,registered}')::int IS DISTINCT FROM b.registered_samples
   OR jsonb_array_length(o.content#>'{source,directory,pages}') IS DISTINCT FROM b.expected_pages
   OR s.generation<p.generation OR s.generation>j.generation
   OR s.recorded_at<greatest(p.recorded_at,b.recorded_at) OR s.recorded_at>$2
   OR a.job_id IS NULL OR a.owner_token IS DISTINCT FROM s.owner_token
   OR a.started_at>s.recorded_at OR a.ended_at<s.recorded_at))
 AND NOT EXISTS(SELECT 1 FROM validation_evaluation_page_publication v
  LEFT JOIN validation_evaluation_publication_source s ON (s.job_id,s.source_ordinal)=(v.job_id,v.source_ordinal)
  LEFT JOIN validation_evaluation_page b ON (b.job_id,b.source_ordinal,b.ordinal)=(v.job_id,v.source_ordinal,v.page_ordinal)
  LEFT JOIN validation_statistics_unit u ON (u.job_id,u.ordinal)=(v.job_id,v.unit_ordinal)
  LEFT JOIN validation_statistics_receipt r ON (r.job_id,r.ordinal)=(v.job_id,v.unit_ordinal)
  LEFT JOIN m1_attempt a ON (a.job_id,a.generation)=(v.job_id,v.generation)
  LEFT JOIN validation_evaluation_page_publication prior ON (prior.job_id,prior.source_ordinal,prior.page_ordinal)=(v.job_id,v.source_ordinal,v.page_ordinal-1)
  WHERE v.job_id=p.job_id AND (s.job_id IS NULL OR b.job_id IS NULL OR u.job_id IS NULL OR r.job_id IS NULL
   OR v.page_ordinal<0 OR (v.page_ordinal>0 AND prior.job_id IS NULL)
   OR v.content_hash IS DISTINCT FROM b.content_hash OR v.unit_hash IS DISTINCT FROM u.content_hash
   OR u.content->'work' IS DISTINCT FROM jsonb_build_object('kind','evaluation_page','source_index',v.source_ordinal,
       'page_ordinal',v.page_ordinal,'first_sample',b.first_sample,'samples',b.sample_count)
   OR r.unit_hash IS DISTINCT FROM v.unit_hash OR r.result_hash IS DISTINCT FROM v.content_hash
   OR r.generation IS DISTINCT FROM v.generation OR r.owner_token IS DISTINCT FROM v.owner_token
   OR v.generation<s.generation OR v.generation>j.generation OR v.generation<prior.generation
   OR v.recorded_at<greatest(s.recorded_at,b.recorded_at,prior.recorded_at) OR v.recorded_at>$2
   OR a.job_id IS NULL OR a.owner_token IS DISTINCT FROM v.owner_token
   OR a.started_at>v.recorded_at OR a.ended_at<v.recorded_at))
 AND NOT EXISTS(SELECT 1 FROM validation_evaluation_scan_publication v
  LEFT JOIN validation_evaluation_publication_source s ON (s.job_id,s.source_ordinal)=(v.job_id,v.source_ordinal)
  LEFT JOIN validation_evaluation_scan b ON (b.job_id,b.source_ordinal)=(v.job_id,v.source_ordinal)
  LEFT JOIN validation_evaluation_source raw ON (raw.job_id,raw.source_ordinal)=(v.job_id,v.source_ordinal)
  LEFT JOIN m1_attempt a ON (a.job_id,a.generation)=(v.job_id,v.generation)
  WHERE v.job_id=p.job_id AND (s.job_id IS NULL OR b.job_id IS NULL OR raw.job_id IS NULL
   OR v.content_hash IS DISTINCT FROM b.content_hash
   OR v.generation<s.generation OR v.generation>j.generation
   OR v.recorded_at<greatest(s.recorded_at,b.recorded_at) OR v.recorded_at>$2
   OR a.job_id IS NULL OR a.owner_token IS DISTINCT FROM v.owner_token
   OR a.started_at>v.recorded_at OR a.ended_at<v.recorded_at
   OR raw.expected_pages<>(SELECT count(*) FROM validation_evaluation_page_publication x WHERE x.job_id=v.job_id AND x.source_ordinal=v.source_ordinal)
   OR EXISTS(SELECT 1 FROM validation_evaluation_page_publication x WHERE x.job_id=v.job_id AND x.source_ordinal=v.source_ordinal
      AND (x.recorded_at>v.recorded_at OR x.generation>v.generation))
   OR EXISTS(SELECT 1 FROM validation_statistics_unit u LEFT JOIN validation_statistics_receipt r USING(job_id,ordinal)
      WHERE u.job_id=v.job_id AND (u.content#>>'{work,source_index}')::int=v.source_ordinal
       AND u.content#>>'{work,kind}' IN ('original_day','evaluation_page') AND (r.job_id IS NULL OR r.committed_at>v.recorded_at))))
 AND NOT EXISTS(SELECT 1 FROM validation_statistics_receipt r JOIN validation_statistics_unit u USING(job_id,ordinal)
  JOIN validation_evaluation_publication_source s ON s.job_id=u.job_id AND s.source_ordinal=(u.content#>>'{work,source_index}')::int
  WHERE r.job_id=p.job_id AND ((u.content#>>'{work,kind}'='evaluation_page' AND NOT EXISTS(
    SELECT 1 FROM validation_evaluation_page_publication v WHERE v.job_id=r.job_id AND v.unit_ordinal=r.ordinal))
   OR (u.content#>>'{work,kind}' IN ('source_raw_diagnostics','calibration','source_complete') AND NOT EXISTS(
    SELECT 1 FROM validation_evaluation_scan_publication v WHERE v.job_id=s.job_id AND v.source_ordinal=s.source_ordinal))))
 FROM validation_statistics_plan p JOIN m1_job j ON j.id=p.job_id WHERE p.job_id=$1";

pub(super) async fn costs(
    snapshot: &HistorySnapshot<'_>,
    id: Uuid,
    sources: usize,
    units: usize,
    read_at: DateTime<Utc>,
    check: RegistrationSourceCheck<'_>,
) -> Result<Vec<ValidationPublicationCost>> {
    checked(async {
        let meter=&snapshot.meter;
        let row={let mut tx=snapshot.tx.lock().await;sqlx::query(MEASURE).bind(id).fetch_one(&mut **tx).await?};
        meter.charge(128,1)?;
        let count=|field:&str|->Result<usize>{usize::try_from(row.try_get::<i64,_>(field)?).map_err(|_|conflict("validation_publication_count").into())};
        let (anchors,scans,pages)=(count("sources")?,count("scans")?,count("pages")?);
        if anchors>sources || scans>anchors || pages>units {return Err(conflict("validation_publication_inventory").into());}
        if anchors+scans+pages==0 {return Ok(Vec::new());}
        let (cost_bytes,page_bytes)=(count("cost_bytes")?,count("page_bytes")?);
        meter.preflight(cost_bytes,6)?;
        meter.charge(cost_bytes.checked_add(page_bytes).ok_or_else(||conflict("validation_publication_bytes"))?,anchors+scans+pages)?;
        let _held=meter.retain(cost_bytes.checked_mul(6).ok_or_else(||conflict("validation_publication_space"))?)?;
        let complete:Option<bool>={let mut tx=snapshot.tx.lock().await;sqlx::query_scalar(COMPLETE).bind(id).bind(read_at).fetch_one(&mut **tx).await?};
        if complete!=Some(true) {return Err(conflict("validation_publication_relations").into());}
        let rows={let mut tx=snapshot.tx.lock().await;sqlx::query("SELECT generation,recorded_at,source_bytes,reference_visits,workspace_peak_bytes FROM validation_evaluation_publication_source WHERE job_id=$1 UNION ALL SELECT generation,recorded_at,source_bytes,reference_visits,workspace_peak_bytes FROM validation_evaluation_scan_publication WHERE job_id=$1 LIMIT 33").bind(id).fetch_all(&mut **tx).await?};
        if rows.len()!=anchors+scans {return Err(conflict("validation_publication_cost_inventory").into());}
        let mut result=Vec::with_capacity(rows.len());
        for row in rows {
            check()?;meter.check()?;
            let count=|n:i64|usize::try_from(n).map_err(|_|conflict("validation_publication_cost"));
            result.push(ValidationPublicationCost {
                usage:ValidationStatisticsUsage {
                    source_bytes:count(row.try_get("source_bytes")?)?,reference_visits:count(row.try_get("reference_visits")?)?,
                    workspace_peak_bytes:count(i64::from(row.try_get::<i32,_>("workspace_peak_bytes")?))?,
                },generation:row.try_get("generation")?,recorded_at:row.try_get("recorded_at")?,
            });
        }
        Ok(result)
    },&snapshot.meter,check).await
}
