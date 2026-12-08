//! PostgreSQL persistence, fast live upstream loader, Markdown export,
//! and 21:00 Asia/Shanghai scheduled daemon for Daily Post-Close Linkage Briefs.
use super::{
    facts::PgStore,
    knowledge_gateway::{DEFAULT_NEWS_FEED_URL, NewsFeedClient},
    security_source::exchange_for_code,
    source_database::{market_options, news_options},
};
use crate::{
    application::error::{AppError, Result},
    domain::{
        daily_brief::{
            DAILY_BRIEF_VERSION, DailyLinkageBrief, build_daily_linkage_brief, compute_brief_hash,
            next_shanghai_trigger, render_daily_brief_markdown,
        },
        error::DomainError,
        event_study::{CompactDailyBar, SecurityMeta},
        policy::raw_hash,
        sector_study::{
            ConceptBoardDef, ConceptMemberInfo, EnrichedNewsArticle, IndexDailyBar, SectorTrack,
            official_sw_industry_specs,
        },
    },
};
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{
    PgPool, Row,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tokio::sync::watch;
use uuid::Uuid;

pub const DAILY_BRIEF_SOURCE: &str = "dx.daily_brief";

async fn connect_readonly_fast(options: PgConnectOptions) -> Result<PgPool> {
    Ok(PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(15))
        .after_connect(|connection, _| {
            Box::pin(async move {
                sqlx::query("SET default_transaction_read_only=on")
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("SET statement_timeout='45s'")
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
pub struct DailyBriefListItem {
    pub report_date: NaiveDate,
    pub market_session_date: NaiveDate,
    pub is_trading_day: bool,
    pub as_of_shanghai: String,
    pub up_count: usize,
    pub down_count: usize,
    pub limit_up_approx_count: usize,
    pub total_amount_billion_cny: f64,
    pub top_concept: Option<String>,
    pub evening_news_total: usize,
    pub generated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RotationDayPulse {
    pub date: NaiveDate,
    pub up_count: usize,
    pub down_count: usize,
    pub limit_up_count: usize,
    pub equal_weight_ret: Option<f64>,
    pub total_amount_billion_cny: f64,
    pub top_concept: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RotationLeaderChip {
    pub security_id: String,
    pub security_name: String,
    pub daily_ret: Option<f64>,
    pub ret_5d: Option<f64>,
    pub amount_billion_cny: f64,
    pub is_limit_up: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RotationDayCell {
    pub rank: usize,
    pub heat_score: f64,
    pub weighted_excess_ret: Option<f64>,
    pub board_ret: Option<f64>,
    pub amount_billion_cny: f64,
    pub amount_ratio_20d: Option<f64>,
    pub limit_up_count: usize,
    pub news_count: usize,
    pub top3_ret_5d: Option<f64>,
    pub leaders: Vec<RotationLeaderChip>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RotationBoardRow {
    pub board_code: String,
    pub board_name: String,
    pub active_days: usize,
    pub top10_days: usize,
    pub top3_days: usize,
    pub latest_rank: Option<usize>,
    pub latest_heat: Option<f64>,
    pub peak_heat: f64,
    pub avg_heat: f64,
    pub cells: Vec<Option<RotationDayCell>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MainlineRotationResponse {
    pub days_requested: usize,
    pub dates: Vec<RotationDayPulse>,
    pub boards: Vec<RotationBoardRow>,
}

#[derive(Deserialize)]
struct StoredClsBoard {
    board_code: String,
    board_name: String,
    #[serde(default)]
    is_thematic_concept: Option<bool>,
    members: Vec<ConceptMemberInfo>,
}

impl PgStore {
    /// Fetch latest ~30 trading days of K-lines + 48h CLS news (strictly read-only),
    /// compute today's Stock-Sector-News linkage brief, persist into `dx_v2.fact_version`,
    /// and optionally export Markdown to `out_dir`.
    pub async fn run_daily_linkage_brief(
        &self,
        env_file: &Path,
        target_date: Option<NaiveDate>,
        out_dir: Option<&Path>,
    ) -> Result<DailyLinkageBrief> {
        let now_utc = DateTime::from_timestamp_micros(Utc::now().timestamp_micros())
            .expect("valid system clock");
        let sh_today = now_utc
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        let report_date = target_date.unwrap_or(sh_today);
        let as_of = if report_date < sh_today {
            chrono_tz::Asia::Shanghai
                .from_local_datetime(&report_date.and_hms_opt(21, 0, 0).expect("valid"))
                .single()
                .expect("shanghai")
                .with_timezone(&Utc)
        } else {
            now_utc
        };

        // 1. Load CLS concepts stored in `dx_v2.fact_version`.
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
                        "invalid stored CLS concept JSON",
                    )
                })?;
            let is_thematic = parsed
                .is_thematic_concept
                .unwrap_or(parsed.members.len() <= 400);
            if is_thematic && parsed.members.len() >= 3 && parsed.members.len() <= 400 {
                cls_boards.push(ConceptBoardDef {
                    board_code: parsed.board_code,
                    board_name: parsed.board_name,
                    track: SectorTrack::ClsConcept,
                    members: parsed.members,
                    official_index_code: None,
                });
            }
        }

        let mkt_pool = connect_readonly_fast(market_options(env_file)?).await?;

        // 2. Find latest completed market session <= report_date that actually has stock_daily bars.
        let cal_start = report_date - Duration::days(60);
        let open_days_all: Vec<NaiveDate> = sqlx::query_scalar(
            "SELECT days FROM public.tradingdays
             WHERE days >= $1 AND days <= $2 AND days = tradingdays
             ORDER BY days",
        )
        .bind(cal_start)
        .bind(report_date)
        .fetch_all(&mkt_pool)
        .await?;
        if open_days_all.is_empty() {
            return Err(DomainError::invalid("tradingdays", "no trading days found").into());
        }

        let latest_bar_day: Option<NaiveDate> = sqlx::query_scalar(
            "SELECT max(time)::date FROM public.stock_daily
             WHERE time >= $1::timestamp AND time < $2::timestamp",
        )
        .bind(report_date - Duration::days(15))
        .bind(report_date + Duration::days(1))
        .fetch_one(&mkt_pool)
        .await?;
        let latest_bar_day = latest_bar_day.ok_or_else(|| {
            DomainError::new(
                "capability_missing",
                "stock_daily",
                "no daily market bars available near report_date",
            )
        })?;
        let market_session_date = open_days_all
            .iter()
            .copied()
            .rev()
            .find(|&d| d <= latest_bar_day)
            .ok_or_else(|| {
                DomainError::invalid("market_session_date", "no open trading session with bars")
            })?;
        let open_days: Vec<NaiveDate> = open_days_all
            .into_iter()
            .filter(|&d| d <= market_session_date)
            .collect();
        // Keep last 26 trading days (enough for 20-day amount ratio + 5-day return).
        let keep_start = open_days.len().saturating_sub(26);
        let open_days = open_days[keep_start..].to_vec();
        let bar_start = *open_days.first().expect("nonempty");
        let bar_end = market_session_date + Duration::days(1);

        // 3. Load stock_info, official indices, and recent 26 trading days of stock_daily.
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

        let mut idx_codes: Vec<String> = official_sw_industry_specs()
            .into_iter()
            .map(|(c, _, _)| c.to_string())
            .collect();
        for major in [
            "000001.SH",
            "000300.SH",
            "399006.SZ",
            "000688.SH",
            "000852.SH",
            "000985.CSI",
        ] {
            idx_codes.push(major.into());
        }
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

        let mut bars_by_sec: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> =
            HashMap::with_capacity(valid_codes.len());
        let mut cur_d = bar_start;
        while cur_d < bar_end {
            let nxt_d = (cur_d + Duration::days(15)).min(bar_end);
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

        // 4. Load recent CLS final news from previous trading session close through `as_of`.
        let prev_day = if open_days.len() >= 2 {
            open_days[open_days.len() - 2]
        } else {
            market_session_date - Duration::days(4)
        };
        let news_from = chrono_tz::Asia::Shanghai
            .from_local_datetime(&prev_day.and_hms_opt(14, 59, 0).expect("valid"))
            .single()
            .expect("shanghai")
            .with_timezone(&Utc);
        let feed_url = std::env::var("DX_NEWS_FEED_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_NEWS_FEED_URL.into());
        let mut articles = Vec::new();
        let mut loaded_from_feed = false;
        if let Ok(feed_client) = NewsFeedClient::from_url(&feed_url) {
            match feed_client.fetch_articles_in_window(news_from, as_of).await {
                Ok(rows) if !rows.is_empty() => {
                    for row in rows {
                        if let Ok(pub_dt) = row.published_at.parse::<DateTime<Utc>>() {
                            articles.push(EnrichedNewsArticle {
                                public_id: row.public_id,
                                source: row.source,
                                published_at: pub_dt,
                                title: row.title,
                                content: row.content,
                                level: if row.level.is_empty() {
                                    "C".into()
                                } else {
                                    row.level
                                },
                                primary_topic: if row.primary_topic.is_empty() {
                                    "其他".into()
                                } else {
                                    row.primary_topic
                                },
                            });
                        }
                    }
                    articles.sort_by(|a, b| {
                        a.published_at
                            .cmp(&b.published_at)
                            .then_with(|| a.public_id.cmp(&b.public_id))
                    });
                    loaded_from_feed = true;
                    tracing::info!(
                        feed_url = %feed_url,
                        count = articles.len(),
                        "loaded authoritative daily news from news-feed-service"
                    );
                }
                Ok(_) => {
                    tracing::warn!(feed_url = %feed_url, "news-feed-service returned 0 articles in window; falling back to NEWS_DB");
                }
                Err(e) => {
                    tracing::warn!(feed_url = %feed_url, error = %e, "news-feed-service unavailable; falling back to NEWS_DB");
                }
            }
        }
        if !loaded_from_feed {
            let news_pool = connect_readonly_fast(news_options(env_file)?).await?;
            let news_rows = sqlx::query(
                "SELECT public_id, source, published_at,
                        coalesce(title,'') AS title,
                        coalesce(content,'') AS content,
                        coalesce(level,'C') AS level,
                        coalesce(primary_topic,'其他') AS primary_topic
                 FROM public.news_article
                 WHERE published_at >= $1 AND published_at <= $2
                 ORDER BY published_at, public_id",
            )
            .bind(news_from)
            .bind(as_of)
            .fetch_all(&news_pool)
            .await?;
            articles.reserve(news_rows.len());
            for row in news_rows {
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
        }

        // 4b. Load pre-computed async CDC RAG enrichments from local `dx_v2.fact_version` (0ms RAG call!).
        let enrichments = self
            .load_news_enrichments_in_window(news_from, as_of)
            .await
            .unwrap_or_default();

        let brief = build_daily_linkage_brief(
            report_date,
            market_session_date,
            as_of,
            &open_days,
            securities,
            &bars_by_sec,
            &index_bars,
            cls_boards,
            &articles,
            &enrichments,
        )?;

        // 5. Persist immutable revision into `dx_v2.fact_version`.
        let json_val = serde_json::to_value(&brief).unwrap();
        let raw_str = serde_json::to_string(&json_val).unwrap();
        let rhash = raw_hash(raw_str.as_bytes());
        let hash_prefix: String = brief.content_hash.chars().take(12).collect();
        let rev_key = format!("asof-{}-{hash_prefix}", brief.as_of.format("%Y%m%dT%H%M%S"));
        let ingested_at: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&self.pool)
            .await?;

        sqlx::query(
            "INSERT INTO fact_version(
                id, source_version_id, source, fact_kind, logical_fact_id, source_revision_key,
                parser_version, provenance_kind, raw_media_type, raw_payload, raw_hash, content_hash,
                source_order, source_order_evidence, operation, retraction_reason,
                version_published_at, publication_trusted, version_first_seen_at, first_seen_trusted,
                ingested_at, normalized_evidence
             ) VALUES(
                $1, $2, $3, 'calendar', $4, $5, $6, 'source', 'application/json', '{}', $7, $8,
                0, 'daily_linkage_brief', 'upsert', NULL, $9, true, $9, true, $10, $11
             )
             ON CONFLICT (source, fact_kind, logical_fact_id, source_revision_key, parser_version)
             DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .bind(DAILY_BRIEF_SOURCE)
        .bind(brief.report_date.to_string())
        .bind(&rev_key)
        .bind(DAILY_BRIEF_VERSION)
        .bind(&rhash)
        .bind(&brief.content_hash)
        .bind(brief.as_of)
        .bind(ingested_at)
        .bind(&json_val)
        .execute(&self.pool)
        .await?;

        // 6. Optional Markdown export for archiving / local reading.
        if let Some(dir) = out_dir {
            std::fs::create_dir_all(dir).map_err(|_| {
                DomainError::new(
                    "storage_io",
                    "out_dir",
                    "cannot create daily brief output dir",
                )
            })?;
            let md = render_daily_brief_markdown(&brief);
            let dated_path = dir.join(format!("{}.md", brief.report_date));
            let latest_path = dir.join("latest.md");
            std::fs::write(&dated_path, &md).map_err(|_| {
                DomainError::new("storage_io", "out_dir", "cannot write dated brief markdown")
            })?;
            std::fs::write(&latest_path, &md).map_err(|_| {
                DomainError::new(
                    "storage_io",
                    "out_dir",
                    "cannot write latest brief markdown",
                )
            })?;
        }

        Ok(brief)
    }

    pub async fn list_daily_briefs(&self, limit: usize) -> Result<Vec<DailyBriefListItem>> {
        let cap = limit.clamp(1, 180) as i64;
        // Pick latest row IDs first via index-only scan, then de-TOAST each 1.5MB JSONB ONCE via jsonb_to_record.
        let rows = sqlx::query(
            "WITH latest AS (
                SELECT DISTINCT ON (logical_fact_id) id, ingested_at
                FROM fact_version
                WHERE source = 'dx.daily_brief' AND fact_kind = 'calendar'
                ORDER BY logical_fact_id DESC, ingested_at DESC
                LIMIT $1
             )
             SELECT x.report_date,
                    x.market_session_date,
                    coalesce(x.is_trading_day, true) AS is_trading_day,
                    coalesce(x.as_of_shanghai, '') AS as_of_shanghai,
                    coalesce((x.market_pulse->>'up_count')::bigint, 0) AS up_count,
                    coalesce((x.market_pulse->>'down_count')::bigint, 0) AS down_count,
                    coalesce((x.market_pulse->>'limit_up_approx_count')::bigint, 0) AS limit_up_approx_count,
                    coalesce((x.market_pulse->>'total_amount_billion_cny')::float8, 0.0) AS total_amount_billion_cny,
                    coalesce(
                        x.top_hot_concepts->0->>'board_name',
                        x.top_strong_concepts->0->>'board_name'
                    ) AS top_concept,
                    coalesce(x.evening_news_total, 0) AS evening_news_total,
                    l.ingested_at
             FROM latest l
             JOIN fact_version f ON f.id = l.id
             CROSS JOIN LATERAL jsonb_to_record(f.normalized_evidence) AS x(
                 report_date date,
                 market_session_date date,
                 is_trading_day bool,
                 as_of_shanghai text,
                 market_pulse jsonb,
                 top_hot_concepts jsonb,
                 top_strong_concepts jsonb,
                 evening_news_total bigint
             )
             ORDER BY x.report_date DESC",
        )
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(DailyBriefListItem {
                report_date: row.try_get("report_date")?,
                market_session_date: row.try_get("market_session_date")?,
                is_trading_day: row.try_get("is_trading_day")?,
                as_of_shanghai: row.try_get("as_of_shanghai")?,
                up_count: row.try_get::<i64, _>("up_count")?.max(0) as usize,
                down_count: row.try_get::<i64, _>("down_count")?.max(0) as usize,
                limit_up_approx_count: row.try_get::<i64, _>("limit_up_approx_count")?.max(0)
                    as usize,
                total_amount_billion_cny: row.try_get("total_amount_billion_cny")?,
                top_concept: row.try_get("top_concept")?,
                evening_news_total: row.try_get::<i64, _>("evening_news_total")?.max(0) as usize,
                generated_at: row.try_get("ingested_at")?,
            });
        }
        Ok(out)
    }

    /// Build a compact multi-day Mainline Rotation matrix across recent sealed `dx.daily_brief` dates.
    /// Projects only summary fields inside SQL so 25+ days load in milliseconds.
    pub async fn get_mainline_rotation(&self, days: usize) -> Result<MainlineRotationResponse> {
        let cap = days.clamp(5, 60) as i64;
        let rows = sqlx::query(
            "WITH latest AS (
                SELECT DISTINCT ON (logical_fact_id) id
                FROM fact_version
                WHERE source = 'dx.daily_brief' AND fact_kind = 'calendar'
                ORDER BY logical_fact_id DESC, ingested_at DESC
                LIMIT $1
             ),
             decoded AS (
                SELECT x.report_date,
                       x.market_pulse,
                       coalesce(x.top_hot_concepts, '[]'::jsonb) AS hots
                FROM latest l
                JOIN fact_version f ON f.id = l.id
                CROSS JOIN LATERAL jsonb_to_record(f.normalized_evidence) AS x(
                    report_date date,
                    market_pulse jsonb,
                    top_hot_concepts jsonb
                )
             )
             SELECT d.report_date,
                    coalesce((d.market_pulse->>'up_count')::bigint, 0) AS up_count,
                    coalesce((d.market_pulse->>'down_count')::bigint, 0) AS down_count,
                    coalesce((d.market_pulse->>'limit_up_approx_count')::bigint, 0) AS limit_up_count,
                    (d.market_pulse->>'equal_weight_mean_ret')::float8 AS eq_ret,
                    coalesce((d.market_pulse->>'total_amount_billion_cny')::float8, 0.0) AS total_amt,
                    d.hots->0->>'board_name' AS top_concept,
                    coalesce((
                        SELECT jsonb_agg(jsonb_build_object(
                            'board_code', b->>'board_code',
                            'board_name', b->>'board_name',
                            'rank', coalesce((b->>'rank')::int, 0),
                            'heat_score', coalesce((b->'heat'->>'composite_score')::float8, 0.0),
                            'weighted_excess_ret', (b->'heat'->>'weighted_excess_ret')::float8,
                            'board_ret', (b->>'board_ret')::float8,
                            'amount_billion_cny', coalesce((b->>'board_amount_billion_cny')::float8, 0.0),
                            'amount_ratio_20d', (b->>'board_amount_ratio_20d')::float8,
                            'limit_up_count', coalesce((b->>'limit_up_count')::int, 0),
                            'news_count', coalesce((b->>'daytime_news_count')::int, 0) + coalesce((b->>'evening_news_count')::int, 0),
                            'top3_ret_5d', (b->'heat'->>'top3_ret_5d')::float8,
                            'leaders', coalesce((
                                SELECT jsonb_agg(jsonb_build_object(
                                    'security_id', s->>'security_id',
                                    'security_name', s->>'security_name',
                                    'daily_ret', (s->>'daily_ret')::float8,
                                    'ret_5d', (s->>'ret_5d')::float8,
                                    'amount_billion_cny', coalesce((s->>'amount_billion_cny')::float8, 0.0),
                                    'is_limit_up', coalesce((s->>'is_limit_up_approx')::bool, false)
                                ))
                                FROM (
                                    SELECT s FROM jsonb_array_elements(coalesce(b->'top_stocks', '[]'::jsonb)) AS s
                                    ORDER BY coalesce((s->>'ret_5d')::float8, -99.0) DESC,
                                             coalesce((s->>'amount_billion_cny')::float8, 0.0) DESC
                                    LIMIT 3
                                ) top3
                            ), '[]'::jsonb)
                        ))
                        FROM jsonb_array_elements(d.hots) AS b
                    ), '[]'::jsonb) AS compact_hots
             FROM decoded d
             ORDER BY d.report_date ASC",
        )
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;

        #[derive(Deserialize)]
        struct RawCompactBoard {
            board_code: String,
            board_name: String,
            rank: usize,
            heat_score: f64,
            weighted_excess_ret: Option<f64>,
            board_ret: Option<f64>,
            amount_billion_cny: f64,
            amount_ratio_20d: Option<f64>,
            limit_up_count: usize,
            news_count: usize,
            top3_ret_5d: Option<f64>,
            #[serde(default)]
            leaders: Vec<RotationLeaderChip>,
        }

        let n_days = rows.len();
        let mut dates = Vec::with_capacity(n_days);
        // board_code -> (board_name, cells[n_days])
        let mut board_map: HashMap<String, (String, Vec<Option<RotationDayCell>>)> = HashMap::new();

        for (day_idx, row) in rows.into_iter().enumerate() {
            let date: NaiveDate = row.try_get("report_date")?;
            dates.push(RotationDayPulse {
                date,
                up_count: row.try_get::<i64, _>("up_count")?.max(0) as usize,
                down_count: row.try_get::<i64, _>("down_count")?.max(0) as usize,
                limit_up_count: row.try_get::<i64, _>("limit_up_count")?.max(0) as usize,
                equal_weight_ret: row.try_get("eq_ret")?,
                total_amount_billion_cny: row.try_get("total_amt")?,
                top_concept: row.try_get("top_concept")?,
            });
            let compact_val: serde_json::Value = row.try_get("compact_hots")?;
            let hots: Vec<RawCompactBoard> =
                serde_json::from_value(compact_val).unwrap_or_default();
            for b in hots {
                let entry = board_map
                    .entry(b.board_code.clone())
                    .or_insert_with(|| (b.board_name.clone(), vec![None; n_days]));
                entry.1[day_idx] = Some(RotationDayCell {
                    rank: b.rank,
                    heat_score: b.heat_score,
                    weighted_excess_ret: b.weighted_excess_ret,
                    board_ret: b.board_ret,
                    amount_billion_cny: b.amount_billion_cny,
                    amount_ratio_20d: b.amount_ratio_20d,
                    limit_up_count: b.limit_up_count,
                    news_count: b.news_count,
                    top3_ret_5d: b.top3_ret_5d,
                    leaders: b.leaders,
                });
            }
        }

        let mut boards: Vec<RotationBoardRow> = board_map
            .into_iter()
            .map(|(board_code, (board_name, cells))| {
                let mut active_days = 0usize;
                let mut top10_days = 0usize;
                let mut top3_days = 0usize;
                let mut sum_heat = 0.0;
                let mut peak_heat = 0.0_f64;
                for c in cells.iter().flatten() {
                    active_days += 1;
                    if c.rank > 0 && c.rank <= 10 {
                        top10_days += 1;
                    }
                    if c.rank > 0 && c.rank <= 3 {
                        top3_days += 1;
                    }
                    sum_heat += c.heat_score;
                    if c.heat_score > peak_heat {
                        peak_heat = c.heat_score;
                    }
                }
                let avg_heat = if active_days > 0 {
                    ((sum_heat / active_days as f64) * 100.0).round() / 100.0
                } else {
                    0.0
                };
                let latest = cells.last().and_then(|c| c.as_ref());
                RotationBoardRow {
                    board_code,
                    board_name,
                    active_days,
                    top10_days,
                    top3_days,
                    latest_rank: latest.map(|c| c.rank),
                    latest_heat: latest.map(|c| c.heat_score),
                    peak_heat: (peak_heat * 100.0).round() / 100.0,
                    avg_heat,
                    cells,
                }
            })
            .collect();

        // Rank persistent mainlines: recent/multi-day Top10 residency + total active days + heat intensity.
        boards.sort_by(|a, b| {
            let recency_a = if a.latest_rank.is_some_and(|r| r <= 10) {
                18.0
            } else if a.latest_rank.is_some() {
                8.0
            } else {
                0.0
            };
            let recency_b = if b.latest_rank.is_some_and(|r| r <= 10) {
                18.0
            } else if b.latest_rank.is_some() {
                8.0
            } else {
                0.0
            };
            let score_a = (a.top3_days as f64) * 14.0
                + (a.top10_days as f64) * 10.0
                + (a.active_days as f64) * 4.5
                + recency_a
                + a.avg_heat * 0.25;
            let score_b = (b.top3_days as f64) * 14.0
                + (b.top10_days as f64) * 10.0
                + (b.active_days as f64) * 4.5
                + recency_b
                + b.avg_heat * 0.25;
            score_b
                .total_cmp(&score_a)
                .then_with(|| b.peak_heat.total_cmp(&a.peak_heat))
                .then_with(|| a.board_code.cmp(&b.board_code))
        });
        boards.truncate(26);

        Ok(MainlineRotationResponse {
            days_requested: cap as usize,
            dates,
            boards,
        })
    }

    pub async fn get_daily_brief(&self, date: Option<NaiveDate>) -> Result<DailyLinkageBrief> {
        let row = if let Some(d) = date {
            sqlx::query(
                "SELECT normalized_evidence FROM fact_version
                 WHERE source=$1 AND fact_kind='calendar' AND logical_fact_id=$2
                 ORDER BY ingested_at DESC LIMIT 1",
            )
            .bind(DAILY_BRIEF_SOURCE)
            .bind(d.to_string())
            .fetch_optional(&self.pool)
            .await?
        } else {
            sqlx::query(
                "SELECT normalized_evidence FROM fact_version
                 WHERE source=$1 AND fact_kind='calendar'
                 ORDER BY logical_fact_id DESC, ingested_at DESC LIMIT 1",
            )
            .bind(DAILY_BRIEF_SOURCE)
            .fetch_optional(&self.pool)
            .await?
        }
        .ok_or(AppError::NotFound)?;

        let brief: DailyLinkageBrief = serde_json::from_value(row.try_get("normalized_evidence")?)
            .map_err(|_| {
                DomainError::new("invariant_violation", "daily_brief", "invalid stored brief")
            })?;
        // Verify stored content hash on read (zero recomputation!)
        let expected = compute_brief_hash(&brief)?;
        if expected != brief.content_hash {
            return Err(DomainError::new(
                "invariant_violation",
                "daily_brief.content_hash",
                "stored daily brief content_hash mismatch",
            )
            .into());
        }
        Ok(brief)
    }

    /// Persistent daily scheduler daemon running at `hour:minute` Asia/Shanghai every day.
    /// Retries gently up to 3 times (5 min interval) if trading-day K-lines haven't landed yet.
    pub async fn run_daily_brief_daemon(
        &self,
        env_file: &Path,
        hour: u32,
        minute: u32,
        run_on_start: bool,
        out_dir: Option<&Path>,
        mut stop: watch::Receiver<bool>,
    ) -> Result<()> {
        if hour > 23 || minute > 59 {
            return Err(
                DomainError::invalid("schedule", "hour must be 0..23 and minute 0..59").into(),
            );
        }

        if run_on_start && !*stop.borrow() {
            tracing::info!("daily-brief-daemon startup catch-up run starting");
            match self.run_daily_linkage_brief(env_file, None, out_dir).await {
                Ok(b) => tracing::info!(
                    report_date = %b.report_date,
                    market_session = %b.market_session_date,
                    top_concept = ?b.top_hot_concepts.first().or_else(|| b.top_strong_concepts.first()).map(|c| &c.board_name),
                    evening_news = b.evening_news_total,
                    "daily linkage brief generated on startup"
                ),
                Err(e) => {
                    tracing::warn!(error = %e, "startup daily brief failed; will retry on schedule")
                }
            }
        }

        loop {
            if *stop.borrow() {
                tracing::info!("daily-brief-daemon stopping gracefully");
                return Ok(());
            }
            let now = Utc::now();
            let next_run = next_shanghai_trigger(now, hour, minute);
            let wait_dur = (next_run - now)
                .to_std()
                .unwrap_or_else(|_| std::time::Duration::from_secs(1));
            let next_sh = next_run
                .with_timezone(&chrono_tz::Asia::Shanghai)
                .format("%Y-%m-%d %H:%M:%S");
            tracing::info!(
                next_run_shanghai = %next_sh,
                sleep_seconds = wait_dur.as_secs(),
                "daily-brief-daemon sleeping until next 21:00 Asia/Shanghai trigger"
            );

            tokio::select! {
                _ = tokio::time::sleep(wait_dur) => {}
                _ = stop.changed() => {
                    if *stop.borrow() {
                        tracing::info!("daily-brief-daemon stopping gracefully");
                        return Ok(());
                    }
                }
            }

            // Triggered at scheduled 21:00 Asia/Shanghai! Try up to 4 attempts (10 min apart)
            // in case upstream RDS daily bars haven't finished landing yet on a trading weekday.
            let target_day = Utc::now()
                .with_timezone(&chrono_tz::Asia::Shanghai)
                .date_naive();
            let is_weekday = target_day.weekday().num_days_from_monday() < 5;
            for attempt in 1..=4u8 {
                if *stop.borrow() {
                    return Ok(());
                }
                match self
                    .run_daily_linkage_brief(env_file, Some(target_day), out_dir)
                    .await
                {
                    Ok(b) => {
                        tracing::info!(
                            attempt,
                            report_date = %b.report_date,
                            market_session = %b.market_session_date,
                            is_trading_day = b.is_trading_day,
                            top_concept = ?b.top_hot_concepts.first().or_else(|| b.top_strong_concepts.first()).map(|c| &c.board_name),
                            evening_news = b.evening_news_total,
                            "scheduled 21:00 daily linkage brief persisted"
                        );
                        if b.is_trading_day || !is_weekday || attempt >= 4 {
                            break;
                        }
                        tracing::info!(
                            attempt,
                            target_day = %target_day,
                            market_session = %b.market_session_date,
                            "weekday daily bars not yet landed in upstream RDS; retrying in 10 minutes"
                        );
                        tokio::select! {
                            _ = tokio::time::sleep(std::time::Duration::from_secs(600)) => {}
                            _ = stop.changed() => { if *stop.borrow() { return Ok(()); } }
                        }
                    }
                    Err(e) => {
                        tracing::error!(attempt, error = %e, "scheduled daily brief attempt failed");
                        if attempt < 4 {
                            tokio::select! {
                                _ = tokio::time::sleep(std::time::Duration::from_secs(300)) => {}
                                _ = stop.changed() => { if *stop.borrow() { return Ok(()); } }
                            }
                        }
                    }
                }
            }
        }
    }
}
