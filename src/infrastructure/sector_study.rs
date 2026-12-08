//! PostgreSQL persistence & read-only upstream loader for Two-Stage Sector/Concept Event Studies.
//! Reads CLS public concepts from `dx_v2.fact_version` (`source='cls.public.concept'`),
//! official Shenwan 31 industry indices (`801xxx.SL` + `000985.CSI`) and A-share daily K-lines
//! from read-only `EXTERNAL_DB`, and CLS news (with `level` & `primary_topic`) from read-only `NEWS_DB`.
use super::{
    event_study::BaselineOverviewRow,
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
        event_study::{CompactDailyBar, SecurityMeta, TimingBucket},
        m4_splits::BaselineId,
        m4_validation::BaselineFitStatus,
        policy::raw_hash,
        sector_study::{
            ConceptBoardDef, ConceptMemberInfo, EnrichedNewsArticle, IndexDailyBar,
            SECTOR_STUDY_VERSION, SectorCatalystEvent, SectorStudySummary, SectorTrack,
            build_sector_study, official_sw_industry_specs, sector_study_hash,
        },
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

pub const SECTOR_STUDY_SOURCE_PREFIX: &str = "dx.sector_study:";

fn sector_source(study_key: &str) -> String {
    format!("{SECTOR_STUDY_SOURCE_PREFIX}{study_key}")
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
pub struct SectorStudyRunResult {
    pub study_key: String,
    pub from_date: NaiveDate,
    pub to_date: NaiveDate,
    pub trading_days: usize,
    pub cls_boards_loaded: usize,
    pub cls_events: usize,
    pub sw_events: usize,
    pub experiment_id: Uuid,
    pub findings_bullets: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SectorStudyListItem {
    pub study_key: String,
    pub from_date: NaiveDate,
    pub to_date: NaiveDate,
    pub trading_days: usize,
    pub cls_events: usize,
    pub sw_events: usize,
    pub experiment_id: Option<Uuid>,
    pub generated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SectorStudyOverviewResponse {
    pub summary: SectorStudySummary,
    pub experiment_status: Option<String>,
    pub release_gate_status: Option<String>,
    pub baselines: Vec<BaselineOverviewRow>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SectorEventQuery {
    pub study_key: Option<String>,
    pub track: Option<String>,
    pub q: Option<String>,
    pub level: Option<String>,
    pub timing: Option<String>,
    pub outcome: Option<String>,
    pub sort: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SectorEventListItem {
    pub event_key: String,
    pub track: SectorTrack,
    pub board_code: String,
    pub board_name: String,
    pub effective_session: NaiveDate,
    pub published_at_shanghai: String,
    pub timing_bucket: TimingBucket,
    pub news_level: String,
    pub primary_topic: String,
    pub outcome_tag: String,
    pub article_count: usize,
    pub matched_keyword: String,
    pub title: String,
    pub member_count_traded: usize,
    pub pre_ret_3d: Option<f64>,
    pub t0_excess_ret: Option<f64>,
    pub fwd_5d_excess: Option<f64>,
    pub leaders_5d_excess: Option<f64>,
    pub low_pos_5d_excess: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SectorEventPage {
    pub study_key: String,
    pub total: usize,
    pub limit: usize,
    pub offset: usize,
    pub items: Vec<SectorEventListItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SectorEventDetail {
    pub study_key: String,
    pub event: SectorCatalystEvent,
    pub contrasting_peers: Vec<SectorEventListItem>,
}

fn baseline_label(id: &str) -> &'static str {
    match id {
        "B0" => "B0 常数基准",
        "B1" => "B1 纯板块K线量价基线",
        "B2" => "B2 纯新闻级别/频道/热度基线",
        "B4" => "B4 新闻 + 板块K线联合模型",
        "B6" => "B6 完整板块逻辑 (新闻+K线+扩散广度/连续天数)",
        _ => "其他基线",
    }
}

fn event_to_list_item(e: &SectorCatalystEvent) -> SectorEventListItem {
    SectorEventListItem {
        event_key: e.event_key.clone(),
        track: e.track,
        board_code: e.board_code.clone(),
        board_name: e.board_name.clone(),
        effective_session: e.effective_session,
        published_at_shanghai: e.published_at_shanghai.clone(),
        timing_bucket: e.timing_bucket,
        news_level: e.news_level.clone(),
        primary_topic: e.primary_topic.clone(),
        outcome_tag: e.outcome_tag.as_str().into(),
        article_count: e.article_count,
        matched_keyword: e.matched_keyword.clone(),
        title: e.title.clone(),
        member_count_traded: e.member_count_traded,
        pre_ret_3d: e.pre_ret_3d,
        t0_excess_ret: e.t0_excess_ret,
        fwd_5d_excess: e.fwd_5d_excess,
        leaders_5d_excess: e
            .tier_outcomes
            .get("t0_leaders_top3")
            .and_then(|m| m.fwd_5d_excess),
        low_pos_5d_excess: e
            .tier_outcomes
            .get("low_pos_catchup_top3")
            .and_then(|m| m.fwd_5d_excess),
    }
}

#[derive(Deserialize)]
struct StoredClsBoard {
    board_code: String,
    board_name: String,
    members: Vec<ConceptMemberInfo>,
}

impl PgStore {
    /// End-to-end two-stage Sector/Concept catalysis + 6-tier stock-selection study runner.
    pub async fn run_historical_sector_study(
        &self,
        env_file: &Path,
        study_key: &str,
        from_date: NaiveDate,
        to_date: NaiveDate,
    ) -> Result<SectorStudyRunResult> {
        if study_key.trim().is_empty() || study_key.len() > 80 || from_date > to_date {
            return Err(DomainError::invalid(
                "sector_study",
                "nonempty study_key (<=80 chars) and from_date <= to_date required",
            )
            .into());
        }

        // 1. Load public CLS concept boards stored in `dx_v2.fact_version`.
        eprintln!("[sector-study] 1/6 从 dx_v2 加载财联社公开概念板块与成分股...");
        let cls_rows = sqlx::query(
            "SELECT normalized_evidence FROM fact_version
             WHERE source='cls.public.concept' AND fact_kind='security_relation'
             ORDER BY logical_fact_id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut cls_boards = Vec::with_capacity(cls_rows.len());
        for row in cls_rows {
            let parsed: StoredClsBoard =
                serde_json::from_value(row.try_get("normalized_evidence")?).map_err(|_| {
                    DomainError::new(
                        "invariant_violation",
                        "cls_concept",
                        "invalid stored concept JSON",
                    )
                })?;
            if parsed.members.len() >= 3 {
                cls_boards.push(ConceptBoardDef {
                    board_code: parsed.board_code,
                    board_name: parsed.board_name,
                    track: SectorTrack::ClsConcept,
                    members: parsed.members,
                    official_index_code: None,
                });
            }
        }
        eprintln!(
            "[sector-study] 已加载 {} 个财联社概念板块（含核心股与关联权重）。",
            cls_boards.len()
        );

        let news_pool = connect_readonly_bulk(news_options(env_file)?).await?;
        let mkt_pool = connect_readonly_bulk(market_options(env_file)?).await?;

        let cal_start = from_date - Duration::days(75);
        let cal_end = to_date + Duration::days(35);

        eprintln!("[sector-study] 2/6 读取交易日历、证券主表与官方申万31行业指数K线...");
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
            return Err(DomainError::invalid("tradingdays", "no open trading days").into());
        }

        let sec_rows = sqlx::query(
            "SELECT code, coalesce(name,'') AS name, coalesce(exchange,'') AS exchange,
                    coalesce(industry,'') AS industry, coalesce(status,'') AS status,
                    list_date, delist_date
             FROM public.stock_info ORDER BY code",
        )
        .fetch_all(&mkt_pool)
        .await?;
        let mut securities = Vec::with_capacity(sec_rows.len());
        let mut valid_codes = HashSet::with_capacity(sec_rows.len());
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

        let bar_start = *open_days.first().expect("nonempty");
        let bar_end = *open_days.last().expect("nonempty") + Duration::days(1);

        // Fetch official Shenwan 31 industry indices + 000985.CSI broad market index.
        let mut idx_codes: Vec<String> = official_sw_industry_specs()
            .into_iter()
            .map(|(c, _, _)| c.to_string())
            .collect();
        idx_codes.push("000985.CSI".into());
        let idx_rows = sqlx::query(
            "SELECT time::date AS d, code,
                    coalesce(open, 0.0)::float8 AS open,
                    coalesce(high, 0.0)::float8 AS high,
                    coalesce(low, 0.0)::float8 AS low,
                    coalesce(close, 0.0)::float8 AS close,
                    coalesce(volume, 0)::bigint AS volume,
                    coalesce(amount, 0.0)::float8 AS amount
             FROM public.index_daily
             WHERE code = ANY($1) AND time >= $2::timestamp AND time < $3::timestamp",
        )
        .bind(&idx_codes)
        .bind(bar_start)
        .bind(bar_end)
        .fetch_all(&mkt_pool)
        .await?;
        let mut index_bars: HashMap<String, HashMap<NaiveDate, IndexDailyBar>> = HashMap::new();
        for row in idx_rows {
            let code: String = row.try_get("code")?;
            let d: NaiveDate = row.try_get("d")?;
            index_bars.entry(code).or_default().insert(
                d,
                IndexDailyBar {
                    open: row.try_get("open")?,
                    high: row.try_get("high")?,
                    low: row.try_get("low")?,
                    close: row.try_get("close")?,
                    volume: row.try_get("volume")?,
                    amount: row.try_get("amount")?,
                },
            );
        }
        eprintln!(
            "[sector-study] 官方指数加载完成：{} 只指数。",
            index_bars.len()
        );

        // 3. Fetch A-share daily K-lines in 20-day chunks.
        eprintln!("[sector-study] 3/6 分块只读拉取全A股日K线 ({bar_start} ~ {bar_end})...");
        let mut bars_by_sec: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> =
            HashMap::with_capacity(valid_codes.len());
        let mut cur_d = bar_start;
        while cur_d < bar_end {
            let nxt_d = (cur_d + Duration::days(20)).min(bar_end);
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
            .bind(cur_d)
            .bind(nxt_d)
            .fetch_all(&mkt_pool)
            .await?;
            for row in rows {
                let code: String = row.try_get("code")?;
                if !valid_codes.contains(&code) {
                    continue;
                }
                let d: NaiveDate = row.try_get("d")?;
                bars_by_sec.entry(code).or_default().insert(
                    d,
                    CompactDailyBar {
                        open: row.try_get("open")?,
                        high: row.try_get("high")?,
                        low: row.try_get("low")?,
                        close: row.try_get("close")?,
                        adj_factor: row.try_get("adj_factor")?,
                        volume: row.try_get("volume")?,
                        amount: row.try_get("amount")?,
                        turnover: row.try_get("turnover")?,
                    },
                );
            }
            cur_d = nxt_d;
        }

        // 4. Fetch enriched CLS news articles (including `level` & `primary_topic`).
        let news_start = chrono_tz::Asia::Shanghai
            .from_local_datetime(
                &(from_date - Duration::days(5))
                    .and_hms_opt(0, 0, 0)
                    .expect("valid"),
            )
            .single()
            .expect("shanghai")
            .with_timezone(&Utc);
        let news_end = chrono_tz::Asia::Shanghai
            .from_local_datetime(
                &(to_date + Duration::days(1))
                    .and_hms_opt(0, 0, 0)
                    .expect("valid"),
            )
            .single()
            .expect("shanghai")
            .with_timezone(&Utc);

        eprintln!("[sector-study] 4/6 分块只读拉取财联社终稿新闻（含 B/C 级别与频道）...");
        let mut articles = Vec::new();
        let mut ncur = news_start;
        while ncur < news_end {
            let nnext = (ncur + Duration::days(20)).min(news_end);
            let rows = sqlx::query(
                "SELECT public_id, source, published_at,
                        coalesce(title,'') AS title,
                        coalesce(content,'') AS content,
                        coalesce(level,'C') AS level,
                        coalesce(primary_topic,'其他') AS primary_topic
                 FROM public.news_article
                 WHERE published_at >= $1 AND published_at < $2
                 ORDER BY published_at, public_id",
            )
            .bind(ncur)
            .bind(nnext)
            .fetch_all(&news_pool)
            .await?;
            for row in rows {
                articles.push(EnrichedNewsArticle {
                    public_id: row.try_get("public_id")?,
                    source: row.try_get("source")?,
                    published_at: row.try_get("published_at")?,
                    title: row.try_get("title")?,
                    content: row.try_get("content")?,
                    level: row.try_get("level")?,
                    primary_topic: row.try_get("primary_topic")?,
                });
            }
            ncur = nnext;
        }
        eprintln!(
            "[sector-study] 5/6 开始执行两段式板块催化与 6 梯队选股计算（新闻 {} 条）...",
            articles.len()
        );

        let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&self.pool)
            .await?;
        let cls_boards_loaded = cls_boards.len();
        let mut built = build_sector_study(
            study_key,
            from_date,
            to_date,
            &open_days,
            securities,
            &bars_by_sec,
            &index_bars,
            cls_boards,
            &articles,
            now,
        )?;
        eprintln!(
            "[sector-study] 计算完成：财联社概念事件 {} 条，申万行业事件 {} 条；开始 M4 样本外检验与持久化...",
            built.summary.cls_concept_track.total_events,
            built.summary.sw_industry_track.total_events
        );

        let experiment = self
            .run_research_experiment(&built.experiment_request)
            .await?;
        built.summary.experiment_id = Some(experiment.id);

        let src_name = sector_source(study_key);
        let mut tx = self.pool.begin().await?;

        let sum_json = serde_json::to_value(&built.summary).unwrap();
        let sum_raw = serde_json::to_string(&sum_json).unwrap();
        let sum_rhash = raw_hash(sum_raw.as_bytes());
        let sum_chash = sector_study_hash(&sum_json)?;
        sqlx::query(
            "INSERT INTO fact_version(
                id, source_version_id, source, fact_kind, logical_fact_id, source_revision_key,
                parser_version, provenance_kind, raw_media_type, raw_payload, raw_hash, content_hash,
                source_order, source_order_evidence, operation, retraction_reason,
                version_published_at, publication_trusted, version_first_seen_at, first_seen_trusted,
                ingested_at, normalized_evidence
             ) VALUES(
                $1, $2, $3, 'calendar', $4, $5, $5, 'source', 'application/json', '{}', $6, $7,
                0, 'sector_study_summary', 'upsert', NULL, $8, true, $8, true, $8, $9
             )
             ON CONFLICT (source, fact_kind, logical_fact_id, source_revision_key, parser_version)
             DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .bind(&src_name)
        .bind(format!("sector_summary:{study_key}"))
        .bind(SECTOR_STUDY_VERSION)
        .bind(&sum_rhash)
        .bind(&sum_chash)
        .bind(now)
        .bind(&sum_json)
        .execute(&mut *tx)
        .await?;

        for (cidx, chunk) in built.events.chunks(400).enumerate() {
            let ids: Vec<Uuid> = (0..chunk.len()).map(|_| Uuid::new_v4()).collect();
            let svids: Vec<Uuid> = (0..chunk.len()).map(|_| Uuid::new_v4()).collect();
            let lids: Vec<&str> = chunk.iter().map(|e| e.event_key.as_str()).collect();
            let mut rhashes = Vec::with_capacity(chunk.len());
            let mut chashes = Vec::with_capacity(chunk.len());
            let mut ords = Vec::with_capacity(chunk.len());
            let mut pubs = Vec::with_capacity(chunk.len());
            let mut vals = Vec::with_capacity(chunk.len());
            for (j, e) in chunk.iter().enumerate() {
                let v = serde_json::to_value(e).unwrap();
                let s = serde_json::to_string(&v).unwrap();
                rhashes.push(raw_hash(s.as_bytes()));
                chashes.push(sector_study_hash(&v)?);
                ords.push((cidx * 400 + j) as i64);
                pubs.push(e.published_at);
                vals.push(v);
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
                        u.ord, 'sector_study_event', 'upsert', NULL,
                        u.pub_at, true, u.pub_at, true, $3, u.ev
                 FROM UNNEST(
                    $4::uuid[], $5::uuid[], $6::text[], $7::text[], $8::text[],
                    $9::int8[], $10::timestamptz[], $11::jsonb[]
                 ) AS u(id, svid, lid, rhash, chash, ord, pub_at, ev)
                 ON CONFLICT (source, fact_kind, logical_fact_id, source_revision_key, parser_version)
                 DO NOTHING",
            )
            .bind(&src_name)
            .bind(SECTOR_STUDY_VERSION)
            .bind(now)
            .bind(&ids)
            .bind(&svids)
            .bind(&lids)
            .bind(&rhashes)
            .bind(&chashes)
            .bind(&ords)
            .bind(&pubs)
            .bind(&vals)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;

        eprintln!(
            "[sector-study] 6/6 全部封存完毕！M4实验ID={}",
            experiment.id
        );

        Ok(SectorStudyRunResult {
            study_key: study_key.into(),
            from_date,
            to_date,
            trading_days: built.summary.trading_days,
            cls_boards_loaded,
            cls_events: built.summary.cls_concept_track.total_events,
            sw_events: built.summary.sw_industry_track.total_events,
            experiment_id: experiment.id,
            findings_bullets: built.summary.findings_bullets,
        })
    }

    pub async fn list_sector_studies(&self) -> Result<Vec<SectorStudyListItem>> {
        let rows = sqlx::query(
            "SELECT normalized_evidence FROM fact_version
             WHERE source LIKE 'dx.sector_study:%' AND fact_kind='calendar'
             ORDER BY ingested_at DESC LIMIT 50",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let sum: SectorStudySummary =
                serde_json::from_value(row.try_get("normalized_evidence")?).map_err(|_| {
                    DomainError::new(
                        "invariant_violation",
                        "sector_study",
                        "invalid summary JSON",
                    )
                })?;
            out.push(SectorStudyListItem {
                study_key: sum.study_key,
                from_date: sum.from_date,
                to_date: sum.to_date,
                trading_days: sum.trading_days,
                cls_events: sum.cls_concept_track.total_events,
                sw_events: sum.sw_industry_track.total_events,
                experiment_id: sum.experiment_id,
                generated_at: sum.generated_at,
            });
        }
        Ok(out)
    }

    async fn resolve_sector_study_key(&self, requested: Option<&str>) -> Result<String> {
        if let Some(k) = requested.filter(|s| !s.trim().is_empty()) {
            return Ok(k.trim().to_string());
        }
        let src: Option<String> = sqlx::query_scalar(
            "SELECT source FROM fact_version
             WHERE source LIKE 'dx.sector_study:%' AND fact_kind='calendar'
             ORDER BY ingested_at DESC LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        src.and_then(|s| {
            s.strip_prefix(SECTOR_STUDY_SOURCE_PREFIX)
                .map(str::to_string)
        })
        .ok_or(AppError::NotFound)
    }

    pub async fn get_sector_study_overview(
        &self,
        study_key: Option<&str>,
    ) -> Result<SectorStudyOverviewResponse> {
        let key = self.resolve_sector_study_key(study_key).await?;
        let row = sqlx::query(
            "SELECT normalized_evidence FROM fact_version
             WHERE source=$1 AND fact_kind='calendar' AND logical_fact_id=$2
             ORDER BY ingested_at DESC LIMIT 1",
        )
        .bind(sector_source(&key))
        .bind(format!("sector_summary:{key}"))
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;

        let sum: SectorStudySummary = serde_json::from_value(row.try_get("normalized_evidence")?)
            .map_err(|_| {
            DomainError::new(
                "invariant_violation",
                "sector_study",
                "invalid summary JSON",
            )
        })?;

        let mut experiment_status = None;
        let mut release_gate_status = None;
        let mut baselines = Vec::new();
        if let Some(exp_id) = sum.experiment_id
            && let Some(erow) = sqlx::query(
                "SELECT status, release_gate_status FROM research_experiment WHERE id=$1",
            )
            .bind(exp_id)
            .fetch_optional(&self.pool)
            .await?
        {
            experiment_status = Some(erow.try_get("status")?);
            release_gate_status = Some(erow.try_get("release_gate_status")?);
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
                    baseline_label: baseline_label(&b_str).into(),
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

        Ok(SectorStudyOverviewResponse {
            summary: sum,
            experiment_status,
            release_gate_status,
            baselines,
        })
    }

    pub async fn query_sector_study_events(&self, q: &SectorEventQuery) -> Result<SectorEventPage> {
        let key = self
            .resolve_sector_study_key(q.study_key.as_deref())
            .await?;
        let src = sector_source(&key);
        let limit = q.limit.unwrap_or(25).clamp(1, 200) as i64;
        let offset = q.offset.unwrap_or(0) as i64;
        let track = q.track.as_deref().filter(|s| !s.is_empty());
        let q_like =
            q.q.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| format!("%{s}%"));
        let level = q.level.as_deref().filter(|s| !s.is_empty());
        let timing = q.timing.as_deref().filter(|s| !s.is_empty());
        let outcome = q.outcome.as_deref().filter(|s| !s.is_empty());
        let sort_key = match q.sort.as_deref() {
            Some("t0_desc") => "t0_desc",
            Some("fwd5_desc") => "fwd5_desc",
            Some("fwd5_asc") => "fwd5_asc",
            Some("heat_desc") => "heat_desc",
            _ => "date_desc",
        };

        let push_filters = |qb: &mut QueryBuilder<Postgres>| {
            qb.push(" WHERE fact_kind = 'news' AND (normalized_evidence ? 'track') AND source = ")
                .push_bind(src.clone());
            if let Some(t) = track {
                qb.push(" AND (normalized_evidence->>'track') = ")
                    .push_bind(t.to_owned());
            }
            if let Some(o) = outcome {
                qb.push(" AND (normalized_evidence->>'outcome_tag') = ")
                    .push_bind(o.to_owned());
            }
            if let Some(lv) = level {
                qb.push(" AND (normalized_evidence->>'news_level') = ")
                    .push_bind(lv.to_owned());
            }
            if let Some(tm) = timing {
                qb.push(" AND (normalized_evidence->>'timing_bucket') = ")
                    .push_bind(tm.to_owned());
            }
            if let Some(ref like) = q_like {
                qb.push(" AND ((normalized_evidence->>'board_name') ILIKE ")
                    .push_bind(like.clone())
                    .push(" OR (normalized_evidence->>'matched_keyword') ILIKE ")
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
            "heat_desc" => {
                data_qb.push(
                    " ORDER BY coalesce((normalized_evidence->>'article_count')::int, 0) DESC, \
                     (normalized_evidence->>'effective_session') DESC, logical_fact_id DESC",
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
            let e: SectorCatalystEvent =
                serde_json::from_value(row.try_get("normalized_evidence")?).map_err(|_| {
                    DomainError::new("invariant_violation", "sector_study", "invalid event JSON")
                })?;
            items.push(event_to_list_item(&e));
        }

        Ok(SectorEventPage {
            study_key: key,
            total: total as usize,
            limit: limit as usize,
            offset: offset as usize,
            items,
        })
    }

    pub async fn get_sector_study_event_detail(
        &self,
        study_key: Option<&str>,
        event_key: &str,
    ) -> Result<SectorEventDetail> {
        let key = self.resolve_sector_study_key(study_key).await?;
        let src = sector_source(&key);
        let row = sqlx::query(
            "SELECT normalized_evidence FROM fact_version
             WHERE source=$1 AND fact_kind='news' AND logical_fact_id=$2
             LIMIT 1",
        )
        .bind(&src)
        .bind(event_key)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;

        let event: SectorCatalystEvent =
            serde_json::from_value(row.try_get("normalized_evidence")?).map_err(|_| {
                DomainError::new("invariant_violation", "sector_study", "invalid event JSON")
            })?;

        // Contrasting peer events from the same track within +-20 days.
        let d_from = (event.effective_session - Duration::days(20)).to_string();
        let d_to = (event.effective_session + Duration::days(20)).to_string();
        let prefer_fail = event.outcome_tag.as_str() == "sustained_theme";
        let peer_rows = sqlx::query(
            "SELECT normalized_evidence FROM fact_version
             WHERE source=$1 AND fact_kind='news'
               AND logical_fact_id <> $2
               AND normalized_evidence->>'track' = $3
               AND normalized_evidence->>'outcome_tag' <> $4
               AND normalized_evidence->>'effective_session' BETWEEN $5 AND $6
             ORDER BY
               CASE WHEN $7 AND normalized_evidence->>'outcome_tag' IN ('one_day_fade_trap','silent_board') THEN 0
                    WHEN (NOT $7) AND normalized_evidence->>'outcome_tag' = 'sustained_theme' THEN 0
                    ELSE 1 END,
               abs((normalized_evidence->>'effective_session')::date - $8::date),
               logical_fact_id
             LIMIT 6",
        )
        .bind(&src)
        .bind(event_key)
        .bind(event.track.as_str())
        .bind(event.outcome_tag.as_str())
        .bind(&d_from)
        .bind(&d_to)
        .bind(prefer_fail)
        .bind(event.effective_session)
        .fetch_all(&self.pool)
        .await?;

        let mut contrasting_peers = Vec::with_capacity(peer_rows.len());
        for pr in peer_rows {
            let pe: SectorCatalystEvent =
                serde_json::from_value(pr.try_get("normalized_evidence")?).map_err(|_| {
                    DomainError::new("invariant_violation", "sector_study", "invalid peer JSON")
                })?;
            contrasting_peers.push(event_to_list_item(&pe));
        }

        Ok(SectorEventDetail {
            study_key: key,
            event,
            contrasting_peers,
        })
    }
}
