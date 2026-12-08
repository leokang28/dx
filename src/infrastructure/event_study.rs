//! PostgreSQL persistence & read-only upstream loader for Historical News x K-Line Event Studies.
//! Uses existing v2 40-table schema (`fact_version`, `daily_snapshot`, `post_close_change`,
//! `research_experiment`, `research_sample`, `research_baseline_result`, `holdout_exposure`).
use super::{
    facts::PgStore,
    security_source::exchange_for_code,
    source_database::{market_options, news_options},
};
use crate::{
    application::{
        error::{AppError, Result},
        m4_research::M4Repository,
    },
    domain::{
        error::DomainError,
        event_study::{
            CompactDailyBar, EVENT_STUDY_VERSION, EventStudyCase, EventStudySummary, SecurityMeta,
            SourceArticleRow, StudyEventKind, TimingBucket, build_event_study, event_study_hash,
        },
        m4_splits::BaselineId,
        m4_validation::BaselineFitStatus,
        m5_changes::diff_snapshots,
        policy::raw_hash,
    },
};
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{
    PgPool, Postgres, QueryBuilder, Row,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use uuid::Uuid;

pub const EVENT_STUDY_SOURCE_PREFIX: &str = "dx.event_study:";

fn study_source(study_key: &str) -> String {
    format!("{EVENT_STUDY_SOURCE_PREFIX}{study_key}")
}

async fn connect_readonly_bulk(options: PgConnectOptions) -> Result<PgPool> {
    Ok(PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(15))
        .after_connect(|connection, _| {
            Box::pin(async move {
                sqlx::query("SET default_transaction_read_only=on")
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("SET statement_timeout='60s'")
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("SET lock_timeout='2s'")
                    .execute(&mut *connection)
                    .await?;
                Ok(())
            })
        })
        .connect_with(options)
        .await?)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventStudyRunResult {
    pub study_key: String,
    pub from_date: NaiveDate,
    pub to_date: NaiveDate,
    pub trading_days: usize,
    pub total_articles_scanned: usize,
    pub total_cases: usize,
    pub experiment_id: Uuid,
    pub snapshots_inserted: usize,
    pub changes_inserted: usize,
    pub findings_bullets: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventStudyListItem {
    pub study_key: String,
    pub from_date: NaiveDate,
    pub to_date: NaiveDate,
    pub trading_days: usize,
    pub total_cases: usize,
    pub experiment_id: Option<Uuid>,
    pub generated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BaselineOverviewRow {
    pub baseline: String,
    pub baseline_label: String,
    pub target_key: String,
    pub model_kind: String,
    pub status: String,
    pub selected_lambda: Option<f64>,
    pub metrics: serde_json::Value,
    pub bootstrap: serde_json::Value,
    pub paired_tests: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventStudyOverviewResponse {
    pub summary: EventStudySummary,
    pub experiment_status: Option<String>,
    pub release_gate_status: Option<String>,
    pub experiment_summary: Option<serde_json::Value>,
    pub baselines: Vec<BaselineOverviewRow>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct EventStudyCaseQuery {
    pub study_key: Option<String>,
    pub q: Option<String>,
    pub timing: Option<String>,
    pub kind: Option<String>,
    pub outcome: Option<String>,
    pub pre_runup: Option<String>,
    pub date_from: Option<NaiveDate>,
    pub date_to: Option<NaiveDate>,
    pub sort: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventStudyCaseListItem {
    pub case_key: String,
    pub effective_session: NaiveDate,
    pub published_at_shanghai: String,
    pub timing_bucket: TimingBucket,
    pub security_id: String,
    pub security_name: String,
    pub industry: String,
    pub event_kind: StudyEventKind,
    pub outcome_tag: String,
    pub article_count: usize,
    pub title: String,
    pub pre_ret_3d: Option<f64>,
    pub t0_gap_ret: Option<f64>,
    pub t0_excess_ret: Option<f64>,
    pub t0_amount_ratio: Option<f64>,
    pub fwd_1d_excess: Option<f64>,
    pub fwd_3d_excess: Option<f64>,
    pub fwd_5d_excess: Option<f64>,
    pub fwd_10d_excess: Option<f64>,
    pub industry_anomaly_breadth: usize,
    pub industry_streak_days: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventStudyCasePage {
    pub study_key: String,
    pub total: usize,
    pub limit: usize,
    pub offset: usize,
    pub items: Vec<EventStudyCaseListItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventStudyCaseDetail {
    pub study_key: String,
    pub case: EventStudyCase,
    pub contrasting_peers: Vec<EventStudyCaseListItem>,
}

fn baseline_label_zh(id: &str) -> &'static str {
    match id {
        "B0" => "B0 常数基准 (无区分率)",
        "B1" => "B1 纯K线量价基线 (不含新闻)",
        "B2" => "B2 纯新闻特征基线 (不含K线)",
        "B4" => "B4 新闻 + K线联合模型",
        "B6" => "B6 完整热点逻辑 (新闻+K线+板块共振/连板)",
        _ => "其他基线",
    }
}

fn case_to_list_item(c: &EventStudyCase) -> EventStudyCaseListItem {
    EventStudyCaseListItem {
        case_key: c.case_key.clone(),
        effective_session: c.effective_session,
        published_at_shanghai: c.published_at_shanghai.clone(),
        timing_bucket: c.timing_bucket,
        security_id: c.security_id.clone(),
        security_name: c.security_name.clone(),
        industry: c.industry.clone(),
        event_kind: c.event_kind,
        outcome_tag: c.outcome_tag.as_str().into(),
        article_count: c.article_count,
        title: c.title.clone(),
        pre_ret_3d: c.pre_ret_3d,
        t0_gap_ret: c.t0_gap_ret,
        t0_excess_ret: c.t0_excess_ret,
        t0_amount_ratio: c.t0_amount_ratio,
        fwd_1d_excess: c.fwd_1d_excess,
        fwd_3d_excess: c.fwd_3d_excess,
        fwd_5d_excess: c.fwd_5d_excess,
        fwd_10d_excess: c.fwd_10d_excess,
        industry_anomaly_breadth: c.industry_anomaly_breadth,
        industry_streak_days: c.industry_streak_days,
    }
}

impl PgStore {
    /// End-to-end strictly read-only upstream fetch + News x K-Line Event Study computation
    /// + persistence into `dx_v2` (`fact_version`, `research_experiment`, `daily_snapshot`, `post_close_change`).
    pub async fn run_historical_event_study(
        &self,
        env_file: &Path,
        study_key: &str,
        from_date: NaiveDate,
        to_date: NaiveDate,
    ) -> Result<EventStudyRunResult> {
        if study_key.trim().is_empty() || study_key.len() > 80 || from_date > to_date {
            return Err(DomainError::invalid(
                "event_study",
                "nonempty study_key (<=80 chars) and from_date <= to_date required",
            )
            .into());
        }

        let news_pool = connect_readonly_bulk(news_options(env_file)?).await?;
        let mkt_pool = connect_readonly_bulk(market_options(env_file)?).await?;

        let cal_start = from_date - Duration::days(75);
        let cal_end = to_date + Duration::days(35);

        eprintln!("[event-study] 1/5 读取交易日历与证券主表 ({cal_start} ~ {cal_end})...");
        let open_days: Vec<NaiveDate> = sqlx::query_scalar(
            "SELECT days FROM public.tradingdays
             WHERE days >= $1 AND days <= $2 AND days = tradingdays
             ORDER BY days",
        )
        .bind(cal_start)
        .bind(cal_end)
        .fetch_all(&mkt_pool)
        .await?;
        if open_days.is_empty() {
            return Err(
                DomainError::invalid("tradingdays", "no open trading days in range").into(),
            );
        }

        let sec_rows = sqlx::query(
            "SELECT code, coalesce(name,'') AS name, coalesce(exchange,'') AS exchange,
                    coalesce(industry,'') AS industry, coalesce(status,'') AS status,
                    list_date, delist_date
             FROM public.stock_info
             ORDER BY code",
        )
        .fetch_all(&mkt_pool)
        .await?;
        let mut securities = Vec::with_capacity(sec_rows.len());
        let mut valid_codes: HashSet<String> = HashSet::with_capacity(sec_rows.len());
        for row in sec_rows {
            let code: String = row.try_get("code")?;
            if exchange_for_code(&code).is_err() {
                continue;
            }
            valid_codes.insert(code.clone());
            securities.push(SecurityMeta {
                code,
                name: row.try_get("name")?,
                exchange: row.try_get("exchange")?,
                industry: row.try_get("industry")?,
                status: row.try_get("status")?,
                list_date: row.try_get("list_date")?,
                delist_date: row.try_get("delist_date")?,
            });
        }
        eprintln!(
            "[event-study] 交易日 {} 天（含前后缓冲），A股标的 {} 只。",
            open_days.len(),
            securities.len()
        );

        // 2. Fetch daily K-lines in 15-day chunks (single pass over upstream stock_daily).
        let bar_start = *open_days.first().expect("nonempty");
        let bar_end = *open_days.last().expect("nonempty") + Duration::days(1);
        eprintln!("[event-study] 2/5 分块只读拉取历史日K线 ({bar_start} ~ {bar_end})...");
        let mut bars_by_sec: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> =
            HashMap::with_capacity(valid_codes.len());
        let mut total_bars = 0usize;
        let mut cursor_day = bar_start;
        while cursor_day < bar_end {
            let next_day = (cursor_day + Duration::days(20)).min(bar_end);
            let rows = sqlx::query(
                "SELECT time::date AS d, code,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 0.0)::float8 AS adj_factor,
                        coalesce(volume, 0)::bigint AS volume,
                        coalesce(amount, 0.0)::float8 AS amount,
                        turnover::float8 AS turnover
                 FROM public.stock_daily
                 WHERE time >= $1::timestamp AND time < $2::timestamp",
            )
            .bind(cursor_day)
            .bind(next_day)
            .fetch_all(&mkt_pool)
            .await?;
            for row in rows {
                let code: String = row.try_get("code")?;
                if !valid_codes.contains(&code) {
                    continue;
                }
                let d: NaiveDate = row.try_get("d")?;
                let bar = CompactDailyBar {
                    open: row.try_get("open")?,
                    high: row.try_get("high")?,
                    low: row.try_get("low")?,
                    close: row.try_get("close")?,
                    adj_factor: row.try_get("adj_factor")?,
                    volume: row.try_get("volume")?,
                    amount: row.try_get("amount")?,
                    turnover: row.try_get("turnover")?,
                };
                bars_by_sec.entry(code).or_default().insert(d, bar);
                total_bars += 1;
            }
            cursor_day = next_day;
        }
        eprintln!("[event-study] 日K线拉取完成：共 {total_bars} 条。");

        // 3. Fetch CLS final news articles in 20-day chunks covering [from - 5d, to + 1d].
        let news_start_dt = chrono_tz::Asia::Shanghai
            .from_local_datetime(
                &(from_date - Duration::days(5))
                    .and_hms_opt(0, 0, 0)
                    .expect("valid"),
            )
            .single()
            .expect("shanghai")
            .with_timezone(&Utc);
        let news_end_dt = chrono_tz::Asia::Shanghai
            .from_local_datetime(
                &(to_date + Duration::days(1))
                    .and_hms_opt(0, 0, 0)
                    .expect("valid"),
            )
            .single()
            .expect("shanghai")
            .with_timezone(&Utc);

        eprintln!("[event-study] 3/5 分块只读拉取历史新闻 ({from_date} ~ {to_date})...");
        let mut articles = Vec::new();
        let mut ncur = news_start_dt;
        while ncur < news_end_dt {
            let nnext = (ncur + Duration::days(20)).min(news_end_dt);
            let rows = sqlx::query(
                "SELECT public_id, source, published_at,
                        coalesce(title, '') AS title,
                        coalesce(content, '') AS content,
                        source_url
                 FROM public.news_article
                 WHERE published_at >= $1 AND published_at < $2
                 ORDER BY published_at, public_id",
            )
            .bind(ncur)
            .bind(nnext)
            .fetch_all(&news_pool)
            .await?;
            for row in rows {
                articles.push(SourceArticleRow {
                    public_id: row.try_get("public_id")?,
                    source: row.try_get("source")?,
                    published_at: row.try_get("published_at")?,
                    title: row.try_get("title")?,
                    content: row.try_get("content")?,
                    source_url: row.try_get("source_url")?,
                });
            }
            ncur = nnext;
        }
        eprintln!(
            "[event-study] 新闻拉取完成：共 {} 条。开始执行时点对齐与事件研究计算...",
            articles.len()
        );

        let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&self.pool)
            .await?;
        let mut built = build_event_study(
            study_key,
            from_date,
            to_date,
            &open_days,
            securities,
            &bars_by_sec,
            &articles,
            now,
        )?;
        eprintln!(
            "[event-study] 4/5 计算完成：{} 个交易日，{} 条个股-交易日事件案例；开始执行 M4 样本外检验与持久化...",
            built.summary.trading_days,
            built.cases.len()
        );

        // 4. Run & seal M4 out-of-sample experiment.
        let experiment = self
            .run_research_experiment(&built.experiment_request)
            .await?;
        built.summary.experiment_id = Some(experiment.id);

        // 5. Persist Event Study summary & cases into `fact_version` and M5 `daily_snapshot` + `post_close_change`.
        let source_name = study_source(study_key);
        let mut tx = self.pool.begin().await?;

        // 5a. Insert study summary row (fact_kind = 'calendar').
        let sum_json = serde_json::to_value(&built.summary).unwrap();
        let sum_raw = serde_json::to_string(&sum_json).unwrap();
        let sum_raw_hash = raw_hash(sum_raw.as_bytes());
        let sum_content_hash = event_study_hash(&sum_json)?;
        sqlx::query(
            "INSERT INTO fact_version(
                id, source_version_id, source, fact_kind, logical_fact_id, source_revision_key,
                parser_version, provenance_kind, raw_media_type, raw_payload, raw_hash, content_hash,
                source_order, source_order_evidence, operation, retraction_reason,
                version_published_at, publication_trusted, version_first_seen_at, first_seen_trusted,
                ingested_at, normalized_evidence
             ) VALUES(
                $1, $2, $3, 'calendar', $4, $5, $6, 'source', 'application/json', '{}', $7, $8,
                0, 'event_study_summary', 'upsert', NULL,
                $9, true, $9, true, $9, $10
             )
             ON CONFLICT (source, fact_kind, logical_fact_id, source_revision_key, parser_version)
             DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .bind(&source_name)
        .bind(format!("study_summary:{study_key}"))
        .bind(EVENT_STUDY_VERSION)
        .bind(EVENT_STUDY_VERSION)
        .bind(&sum_raw_hash)
        .bind(&sum_content_hash)
        .bind(now)
        .bind(&sum_json)
        .execute(&mut *tx)
        .await?;

        // 5b. Batch-insert all EventStudyCase rows into `fact_version` (fact_kind = 'news').
        for (chunk_idx, chunk) in built.cases.chunks(500).enumerate() {
            let ids: Vec<Uuid> = (0..chunk.len()).map(|_| Uuid::new_v4()).collect();
            let src_ver_ids: Vec<Uuid> = (0..chunk.len()).map(|_| Uuid::new_v4()).collect();
            let logical_ids: Vec<&str> = chunk.iter().map(|c| c.case_key.as_str()).collect();
            let mut raw_hashes = Vec::with_capacity(chunk.len());
            let mut content_hashes = Vec::with_capacity(chunk.len());
            let mut orders = Vec::with_capacity(chunk.len());
            let mut pub_ats = Vec::with_capacity(chunk.len());
            let mut payloads = Vec::with_capacity(chunk.len());
            for (j, c) in chunk.iter().enumerate() {
                let v = serde_json::to_value(c).unwrap();
                let s = serde_json::to_string(&v).unwrap();
                raw_hashes.push(raw_hash(s.as_bytes()));
                content_hashes.push(event_study_hash(&v)?);
                orders.push((chunk_idx * 500 + j) as i64);
                pub_ats.push(c.published_at);
                payloads.push(v);
            }

            sqlx::query(
                "INSERT INTO fact_version(
                    id, source_version_id, source, fact_kind, logical_fact_id, source_revision_key,
                    parser_version, provenance_kind, raw_media_type, raw_payload, raw_hash, content_hash,
                    source_order, source_order_evidence, operation, retraction_reason,
                    version_published_at, publication_trusted, version_first_seen_at, first_seen_trusted,
                    ingested_at, normalized_evidence
                 )
                 SELECT u.id, u.svid, $1, 'news', u.lid, $2, $2, 'source',
                        'application/json', '{}', u.rhash, u.chash,
                        u.ord, 'event_study_case', 'upsert', NULL,
                        u.pub_at, true, u.pub_at, true, $3, u.ev
                 FROM UNNEST(
                    $4::uuid[], $5::uuid[], $6::text[], $7::text[], $8::text[],
                    $9::int8[], $10::timestamptz[], $11::jsonb[]
                 ) AS u(id, svid, lid, rhash, chash, ord, pub_at, ev)
                 ON CONFLICT (source, fact_kind, logical_fact_id, source_revision_key, parser_version)
                 DO NOTHING",
            )
            .bind(&source_name)
            .bind(EVENT_STUDY_VERSION)
            .bind(now)
            .bind(&ids)
            .bind(&src_ver_ids)
            .bind(&logical_ids)
            .bind(&raw_hashes)
            .bind(&content_hashes)
            .bind(&orders)
            .bind(&pub_ats)
            .bind(&payloads)
            .execute(&mut *tx)
            .await?;
        }

        // 5c. Persist M5 DailySnapshot rows & consecutive-day post_close_change alerts.
        let mut snapshots_inserted = 0usize;
        let mut changes_inserted = 0usize;
        let mut prev_snap: Option<&crate::domain::m5_snapshot::DailySnapshot> = None;
        for snap in &built.daily_snapshots {
            let res = sqlx::query(
                "INSERT INTO daily_snapshot(
                    id, trade_date, as_of, mode, snapshot_version, status, data_quality,
                    pipeline_job_id, input_manifest_id, report_id, evidence_run_id, episode_run_id,
                    state_run_ids, outcome_run_ids, market_summary, themes_summary,
                    explanations_cache, roles_cache, quality_notes, content_hash, sealed, published_at
                 ) VALUES(
                    $1,$2,$3,'exploratory',$4,$5,$6,
                    NULL,NULL,NULL,NULL,NULL,
                    '{}','{}',$7,$8,$9,$10,$11,$12,true,$13
                 )
                 ON CONFLICT (trade_date, mode, snapshot_version) DO NOTHING",
            )
            .bind(snap.id)
            .bind(snap.trade_date)
            .bind(snap.as_of)
            .bind(snap.snapshot_version)
            .bind(snap.status.as_str())
            .bind(snap.data_quality.as_str())
            .bind(serde_json::to_value(&snap.market_summary).unwrap())
            .bind(serde_json::to_value(&snap.themes_summary).unwrap())
            .bind(serde_json::to_value(&snap.explanations_cache).unwrap())
            .bind(serde_json::to_value(&snap.roles_cache).unwrap())
            .bind(serde_json::to_value(&snap.quality_notes).unwrap())
            .bind(&snap.content_hash)
            .bind(snap.published_at)
            .execute(&mut *tx)
            .await?;
            if res.rows_affected() > 0 {
                snapshots_inserted += 1;
                if let Some(prev) = prev_snap {
                    let changes = diff_snapshots(Some(prev), snap, &[], now)?;
                    for ch in changes.into_iter().take(25) {
                        let cr = sqlx::query(
                            "INSERT INTO post_close_change(
                                id, snapshot_id, previous_snapshot_id, trade_date, change_kind,
                                entity_kind, entity_id, severity, dedup_key, title, detail, created_at
                             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
                             ON CONFLICT (dedup_key) DO NOTHING",
                        )
                        .bind(ch.id)
                        .bind(ch.snapshot_id)
                        .bind(ch.previous_snapshot_id)
                        .bind(ch.trade_date)
                        .bind(ch.change_kind.as_str())
                        .bind(ch.entity_kind.as_str())
                        .bind(&ch.entity_id)
                        .bind(ch.severity.as_str())
                        .bind(&ch.dedup_key)
                        .bind(&ch.title)
                        .bind(&ch.detail)
                        .bind(ch.created_at)
                        .execute(&mut *tx)
                        .await?;
                        if cr.rows_affected() > 0 {
                            changes_inserted += 1;
                        }
                    }
                }
            }
            prev_snap = Some(snap);
        }

        tx.commit().await?;
        eprintln!(
            "[event-study] 5/5 全部封存完毕！M4实验ID={}，写入每日快照 {} 天，变化提醒 {} 条。",
            experiment.id, snapshots_inserted, changes_inserted
        );

        Ok(EventStudyRunResult {
            study_key: study_key.into(),
            from_date,
            to_date,
            trading_days: built.summary.trading_days,
            total_articles_scanned: built.summary.total_articles_scanned,
            total_cases: built.summary.total_cases,
            experiment_id: experiment.id,
            snapshots_inserted,
            changes_inserted,
            findings_bullets: built.summary.findings_bullets,
        })
    }

    pub async fn list_event_studies(&self) -> Result<Vec<EventStudyListItem>> {
        let rows = sqlx::query(
            "SELECT normalized_evidence
             FROM fact_version
             WHERE source LIKE 'dx.event_study:%' AND fact_kind='calendar'
             ORDER BY ingested_at DESC
             LIMIT 50",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let v: serde_json::Value = row.try_get("normalized_evidence")?;
            let sum: EventStudySummary = serde_json::from_value(v).map_err(|_| {
                DomainError::new("invariant_violation", "event_study", "invalid summary JSON")
            })?;
            out.push(EventStudyListItem {
                study_key: sum.study_key,
                from_date: sum.from_date,
                to_date: sum.to_date,
                trading_days: sum.trading_days,
                total_cases: sum.total_cases,
                experiment_id: sum.experiment_id,
                generated_at: sum.generated_at,
            });
        }
        Ok(out)
    }

    async fn resolve_study_key(&self, requested: Option<&str>) -> Result<String> {
        if let Some(k) = requested.filter(|s| !s.trim().is_empty()) {
            return Ok(k.trim().to_string());
        }
        let src: Option<String> = sqlx::query_scalar(
            "SELECT source FROM fact_version
             WHERE source LIKE 'dx.event_study:%' AND fact_kind='calendar'
             ORDER BY ingested_at DESC LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        src.and_then(|s| {
            s.strip_prefix(EVENT_STUDY_SOURCE_PREFIX)
                .map(str::to_string)
        })
        .ok_or(AppError::NotFound)
    }

    pub async fn get_event_study_overview(
        &self,
        study_key: Option<&str>,
    ) -> Result<EventStudyOverviewResponse> {
        let key = self.resolve_study_key(study_key).await?;
        let row = sqlx::query(
            "SELECT normalized_evidence FROM fact_version
             WHERE source=$1 AND fact_kind='calendar' AND logical_fact_id=$2
             ORDER BY ingested_at DESC LIMIT 1",
        )
        .bind(study_source(&key))
        .bind(format!("study_summary:{key}"))
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;

        let sum: EventStudySummary = serde_json::from_value(row.try_get("normalized_evidence")?)
            .map_err(|_| {
                DomainError::new("invariant_violation", "event_study", "invalid summary JSON")
            })?;

        let mut experiment_status = None;
        let mut release_gate_status = None;
        let mut experiment_summary = None;
        let mut baselines = Vec::new();

        if let Some(exp_id) = sum.experiment_id
            && let Some(erow) = sqlx::query(
                "SELECT status, release_gate_status, summary
                 FROM research_experiment WHERE id=$1",
            )
            .bind(exp_id)
            .fetch_optional(&self.pool)
            .await?
        {
            experiment_status = Some(erow.try_get("status")?);
            release_gate_status = Some(erow.try_get("release_gate_status")?);
            experiment_summary = Some(erow.try_get("summary")?);

            let brows = sqlx::query(
                "SELECT baseline, target_key, model_kind, status, selected_lambda,
                        metrics, bootstrap, paired_tests
                 FROM research_baseline_result
                 WHERE experiment_id=$1
                 ORDER BY target_key, baseline",
            )
            .bind(exp_id)
            .fetch_all(&self.pool)
            .await?;
            for br in brows {
                let b_str: String = br.try_get("baseline")?;
                let _ = BaselineId::parse(&b_str)?;
                let st_str: String = br.try_get("status")?;
                let _ = BaselineFitStatus::parse(&st_str)?;
                baselines.push(BaselineOverviewRow {
                    baseline_label: baseline_label_zh(&b_str).into(),
                    baseline: b_str,
                    target_key: br.try_get("target_key")?,
                    model_kind: br.try_get("model_kind")?,
                    status: st_str,
                    selected_lambda: br.try_get("selected_lambda")?,
                    metrics: br.try_get("metrics")?,
                    bootstrap: br.try_get("bootstrap")?,
                    paired_tests: br.try_get("paired_tests")?,
                });
            }
        }

        Ok(EventStudyOverviewResponse {
            summary: sum,
            experiment_status,
            release_gate_status,
            experiment_summary,
            baselines,
        })
    }

    pub async fn query_event_study_cases(
        &self,
        q: &EventStudyCaseQuery,
    ) -> Result<EventStudyCasePage> {
        let key = self.resolve_study_key(q.study_key.as_deref()).await?;
        let src = study_source(&key);
        let limit = q.limit.unwrap_or(30).clamp(1, 200) as i64;
        let offset = q.offset.unwrap_or(0) as i64;
        let q_like =
            q.q.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| format!("%{s}%"));
        let timing = q.timing.as_deref().filter(|s| !s.is_empty());
        let kind = q.kind.as_deref().filter(|s| !s.is_empty());
        let outcome = q.outcome.as_deref().filter(|s| !s.is_empty());
        let pre_runup = q.pre_runup.as_deref().filter(|s| !s.is_empty());
        let date_from = q.date_from.map(|d| d.to_string());
        let date_to = q.date_to.map(|d| d.to_string());

        let sort_key = match q.sort.as_deref() {
            Some("t0_desc") => "t0_desc",
            Some("t0_asc") => "t0_asc",
            Some("fwd5_desc") => "fwd5_desc",
            Some("fwd5_asc") => "fwd5_asc",
            Some("date_asc") => "date_asc",
            _ => "date_desc",
        };

        let push_filters = |qb: &mut QueryBuilder<Postgres>| {
            qb.push(
                " WHERE fact_kind = 'news' AND (normalized_evidence ? 'case_key') AND source = ",
            )
            .push_bind(src.clone());
            if let Some(o) = outcome {
                qb.push(" AND (normalized_evidence->>'outcome_tag') = ")
                    .push_bind(o.to_owned());
            }
            if let Some(tm) = timing {
                qb.push(" AND (normalized_evidence->>'timing_bucket') = ")
                    .push_bind(tm.to_owned());
            }
            if let Some(k) = kind {
                qb.push(" AND (normalized_evidence->>'event_kind') = ")
                    .push_bind(k.to_owned());
            }
            if let Some(ref df) = date_from {
                qb.push(" AND (normalized_evidence->>'effective_session') >= ")
                    .push_bind(df.clone());
            }
            if let Some(ref dt) = date_to {
                qb.push(" AND (normalized_evidence->>'effective_session') <= ")
                    .push_bind(dt.clone());
            }
            if let Some(pr) = pre_runup {
                match pr {
                    "pullback_lt_neg3" => {
                        qb.push(" AND (normalized_evidence->>'pre_ret_3d') IS NOT NULL AND (normalized_evidence->>'pre_ret_3d')::float8 < -0.03");
                    }
                    "flat_neg3_to_pos3" => {
                        qb.push(" AND (normalized_evidence->>'pre_ret_3d') IS NOT NULL AND (normalized_evidence->>'pre_ret_3d')::float8 >= -0.03 AND (normalized_evidence->>'pre_ret_3d')::float8 < 0.03");
                    }
                    "early_move_pos3_to_10" => {
                        qb.push(" AND (normalized_evidence->>'pre_ret_3d') IS NOT NULL AND (normalized_evidence->>'pre_ret_3d')::float8 >= 0.03 AND (normalized_evidence->>'pre_ret_3d')::float8 < 0.10");
                    }
                    "front_run_ge_10" => {
                        qb.push(" AND (normalized_evidence->>'pre_ret_3d') IS NOT NULL AND (normalized_evidence->>'pre_ret_3d')::float8 >= 0.10");
                    }
                    _ => {}
                }
            }
            if let Some(ref like) = q_like {
                qb.push(" AND ((normalized_evidence->>'security_id') ILIKE ")
                    .push_bind(like.clone())
                    .push(" OR (normalized_evidence->>'security_name') ILIKE ")
                    .push_bind(like.clone())
                    .push(" OR (normalized_evidence->>'industry') ILIKE ")
                    .push_bind(like.clone())
                    .push(" OR (normalized_evidence->>'title') ILIKE ")
                    .push_bind(like.clone())
                    .push(")");
            }
        };

        let mut count_qb =
            QueryBuilder::<Postgres>::new("SELECT count(*)::bigint FROM fact_version");
        push_filters(&mut count_qb);
        let total: i64 = count_qb.build_query_scalar().fetch_one(&self.pool).await?;

        let mut data_qb =
            QueryBuilder::<Postgres>::new("SELECT normalized_evidence FROM fact_version");
        push_filters(&mut data_qb);
        match sort_key {
            "t0_desc" => {
                data_qb.push(
                    " ORDER BY coalesce((normalized_evidence->>'t0_excess_ret')::float8, -999) DESC, \
                     (normalized_evidence->>'effective_session') DESC, logical_fact_id DESC",
                );
            }
            "t0_asc" => {
                data_qb.push(
                    " ORDER BY coalesce((normalized_evidence->>'t0_excess_ret')::float8, 999) ASC, \
                     (normalized_evidence->>'effective_session') DESC, logical_fact_id DESC",
                );
            }
            "fwd5_desc" => {
                data_qb.push(
                    " ORDER BY coalesce((normalized_evidence->>'fwd_5d_excess')::float8, -999) DESC, \
                     (normalized_evidence->>'effective_session') DESC, logical_fact_id DESC",
                );
            }
            "fwd5_asc" => {
                data_qb.push(
                    " ORDER BY coalesce((normalized_evidence->>'fwd_5d_excess')::float8, 999) ASC, \
                     (normalized_evidence->>'effective_session') DESC, logical_fact_id DESC",
                );
            }
            "date_asc" => {
                data_qb.push(
                    " ORDER BY (normalized_evidence->>'effective_session') ASC, logical_fact_id ASC",
                );
            }
            _ => {
                data_qb.push(
                    " ORDER BY (normalized_evidence->>'effective_session') DESC, logical_fact_id DESC",
                );
            }
        }
        data_qb.push(" LIMIT ").push_bind(limit);
        data_qb.push(" OFFSET ").push_bind(offset);
        let rows = data_qb.build().fetch_all(&self.pool).await?;

        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            let c: EventStudyCase = serde_json::from_value(row.try_get("normalized_evidence")?)
                .map_err(|_| {
                    DomainError::new("invariant_violation", "event_study", "invalid case JSON")
                })?;
            items.push(case_to_list_item(&c));
        }

        Ok(EventStudyCasePage {
            study_key: key,
            total: total as usize,
            limit: limit as usize,
            offset: offset as usize,
            items,
        })
    }

    pub async fn get_event_study_case_detail(
        &self,
        study_key: Option<&str>,
        case_key: &str,
    ) -> Result<EventStudyCaseDetail> {
        let key = self.resolve_study_key(study_key).await?;
        let src = study_source(&key);
        let row = sqlx::query(
            "SELECT normalized_evidence FROM fact_version
             WHERE source=$1 AND fact_kind='news' AND logical_fact_id=$2
             LIMIT 1",
        )
        .bind(&src)
        .bind(case_key)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;

        let case: EventStudyCase = serde_json::from_value(row.try_get("normalized_evidence")?)
            .map_err(|_| {
                DomainError::new("invariant_violation", "event_study", "invalid case JSON")
            })?;

        // Fetch up to 6 contrasting peer cases from the same event_kind within +-20 days
        // so winners are always shown alongside silent/fade failures and vice-versa.
        let d_from = (case.effective_session - Duration::days(20)).to_string();
        let d_to = (case.effective_session + Duration::days(20)).to_string();
        let prefer_failure = case.outcome_tag.as_str() == "sustained_rally";
        let peer_rows = sqlx::query(
            "SELECT normalized_evidence FROM fact_version
             WHERE source=$1 AND fact_kind='news'
               AND logical_fact_id <> $2
               AND normalized_evidence->>'event_kind' = $3
               AND normalized_evidence->>'outcome_tag' <> $4
               AND normalized_evidence->>'effective_session' BETWEEN $5 AND $6
             ORDER BY
               CASE WHEN $7 AND normalized_evidence->>'outcome_tag' IN ('fade_trap','silent_no_reaction') THEN 0
                    WHEN (NOT $7) AND normalized_evidence->>'outcome_tag' = 'sustained_rally' THEN 0
                    ELSE 1 END,
               abs((normalized_evidence->>'effective_session')::date - $8::date),
               logical_fact_id
             LIMIT 6",
        )
        .bind(&src)
        .bind(case_key)
        .bind(case.event_kind.as_str())
        .bind(case.outcome_tag.as_str())
        .bind(&d_from)
        .bind(&d_to)
        .bind(prefer_failure)
        .bind(case.effective_session)
        .fetch_all(&self.pool)
        .await?;

        let mut contrasting_peers = Vec::with_capacity(peer_rows.len());
        for pr in peer_rows {
            let pc: EventStudyCase = serde_json::from_value(pr.try_get("normalized_evidence")?)
                .map_err(|_| {
                    DomainError::new("invariant_violation", "event_study", "invalid peer JSON")
                })?;
            contrasting_peers.push(case_to_list_item(&pc));
        }

        Ok(EventStudyCaseDetail {
            study_key: key,
            case,
            contrasting_peers,
        })
    }
}
