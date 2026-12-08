//! PostgreSQL persistence (`dx_v2.daily_brief`), fast live upstream loader, Markdown export,
//! and 21:00 Asia/Shanghai scheduled daemon for Daily Post-Close Linkage Briefs.
use super::{
    knowledge_gateway::{DEFAULT_NEWS_FEED_URL, NewsFeedClient},
    source_database::{market_options, news_options},
    store::PgStore,
};
use crate::{
    application::error::{AppError, Result},
    domain::{
        daily_brief::{
            DAILY_BRIEF_VERSION, DailyLinkageBrief, build_daily_linkage_brief, compute_brief_hash,
            next_shanghai_trigger, render_daily_brief_markdown,
        },
        error::DomainError,
        market_catalog::{
            CompactDailyBar, ConceptBoardDef, ConceptMemberInfo, EnrichedNewsArticle,
            IndexDailyBar, SectorTrack, SecurityMeta, exchange_for_code,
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
    #[serde(default)]
    pub max_limit_up_streak: Option<usize>,
    #[serde(default)]
    pub broken_limit_up_count: Option<usize>,
    #[serde(default)]
    pub broken_board_rate: Option<f64>,
    #[serde(default)]
    pub big_loss_count: Option<usize>,
    #[serde(default)]
    pub prev_limit_up_open_premium: Option<f64>,
    #[serde(default)]
    pub prev_limit_up_close_ret: Option<f64>,
    #[serde(default)]
    pub prev_continuous_close_ret: Option<f64>,
    #[serde(default)]
    pub first_to_second_rate: Option<f64>,
    #[serde(default)]
    pub top30_amount_avg_ret: Option<f64>,
    #[serde(default)]
    pub sentiment_stage: Option<String>,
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
    #[serde(default)]
    pub trap_verdict: Option<String>,
    #[serde(default)]
    pub trap_label: Option<String>,
    pub leaders: Vec<RotationLeaderChip>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RotationBoardRow {
    pub board_code: String,
    pub board_name: String,
    pub active_days: usize,
    pub top10_days: usize,
    pub top3_days: usize,
    pub one_day_trip_count: usize,
    pub one_day_trip_rate: Option<f64>,
    pub trap_days: usize,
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

/// Build compact multi-day rotation & stock-hit projection stored inline on `daily_brief`
/// so list, rotation matrix, and stock X-Ray queries never decompress the full `brief_json`.
pub fn build_rotation_summary(brief: &DailyLinkageBrief) -> serde_json::Value {
    let items: Vec<serde_json::Value> = brief
        .top_hot_concepts
        .iter()
        .map(|b| {
            let mut sorted_stocks = b.top_stocks.clone();
            sorted_stocks.sort_by(|a, c| {
                c.ret_5d
                    .unwrap_or(-99.0)
                    .total_cmp(&a.ret_5d.unwrap_or(-99.0))
                    .then_with(|| c.amount_billion_cny.total_cmp(&a.amount_billion_cny))
            });
            let leaders: Vec<serde_json::Value> = sorted_stocks
                .into_iter()
                .take(3)
                .map(|s| {
                    serde_json::json!({
                        "security_id": s.security_id,
                        "security_name": s.security_name,
                        "daily_ret": s.daily_ret,
                        "ret_5d": s.ret_5d,
                        "amount_billion_cny": s.amount_billion_cny,
                        "is_limit_up": s.is_limit_up_approx,
                    })
                })
                .collect();
            let compact_stocks: Vec<serde_json::Value> = b
                .top_stocks
                .iter()
                .map(|s| {
                    serde_json::json!({
                        "security_id": s.security_id,
                        "daily_ret": s.daily_ret,
                        "ret_5d": s.ret_5d,
                        "amount_billion_cny": s.amount_billion_cny,
                    })
                })
                .collect();
            serde_json::json!({
                "board_code": b.board_code,
                "board_name": b.board_name,
                "rank": b.rank,
                "heat_score": b.heat.as_ref().map(|h| h.composite_score).unwrap_or(0.0),
                "weighted_excess_ret": b.heat.as_ref().and_then(|h| h.weighted_excess_ret),
                "board_ret": b.board_ret,
                "amount_billion_cny": b.board_amount_billion_cny,
                "amount_ratio_20d": b.board_amount_ratio_20d,
                "limit_up_count": b.limit_up_count,
                "news_count": b.daytime_news_count + b.evening_news_count,
                "top3_ret_5d": b.heat.as_ref().and_then(|h| h.top3_ret_5d),
                "trap_verdict": b.trap.as_ref().map(|t| t.verdict.as_str()),
                "trap_label": b.trap.as_ref().map(|t| t.label.as_str()),
                "leaders": leaders,
                "top_stocks": compact_stocks,
            })
        })
        .collect();
    serde_json::Value::Array(items)
}

/// Build compact scalar sentiment pulse stored inline on `daily_brief.sentiment_summary`.
pub fn build_sentiment_summary(brief: &DailyLinkageBrief) -> serde_json::Value {
    match &brief.sentiment {
        Some(s) => serde_json::json!({
            "max_limit_up_streak": s.max_limit_up_streak,
            "first_board_count": s.first_board_count,
            "continuous_board_count": s.continuous_board_count,
            "broken_limit_up_count": s.broken_limit_up_count,
            "broken_board_rate": s.broken_board_rate,
            "big_loss_count": s.big_loss_count,
            "prev_limit_up_open_premium": s.prev_limit_up_open_premium,
            "prev_limit_up_close_ret": s.prev_limit_up_close_ret,
            "prev_continuous_close_ret": s.prev_continuous_close_ret,
            "first_to_second_rate": s.first_to_second_rate,
            "top30_amount_avg_ret": s.top30_amount_avg_ret,
            "sentiment_stage": s.sentiment_stage,
        }),
        None => serde_json::json!({}),
    }
}

impl PgStore {
    /// Persist an immutable sealed `DailyLinkageBrief` revision into `dx_v2.daily_brief`.
    pub async fn persist_daily_brief(&self, brief: &DailyLinkageBrief) -> Result<()> {
        let json_val = serde_json::to_value(brief).unwrap();
        let rotation_summary = build_rotation_summary(brief);
        let sentiment_summary = build_sentiment_summary(brief);
        let hash_prefix: String = brief.content_hash.chars().take(12).collect();
        let rev_key = format!("asof-{}-{hash_prefix}", brief.as_of.format("%Y%m%dT%H%M%S"));
        let top_concept = brief
            .top_hot_concepts
            .first()
            .or_else(|| brief.top_strong_concepts.first())
            .map(|c| c.board_name.as_str());

        sqlx::query(
            "INSERT INTO daily_brief(
                id, report_date, market_session_date, is_trading_day, as_of, as_of_shanghai,
                revision_key, brief_version, up_count, down_count, limit_up_approx_count,
                total_amount_billion_cny, equal_weight_mean_ret, top_concept, evening_news_total,
                rotation_summary, sentiment_summary, brief_json, content_hash, ingested_at
             ) VALUES(
                $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, clock_timestamp()
             )
             ON CONFLICT (report_date, revision_key, brief_version) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(brief.report_date)
        .bind(brief.market_session_date)
        .bind(brief.is_trading_day)
        .bind(brief.as_of)
        .bind(&brief.as_of_shanghai)
        .bind(&rev_key)
        .bind(DAILY_BRIEF_VERSION)
        .bind(brief.market_pulse.up_count as i32)
        .bind(brief.market_pulse.down_count as i32)
        .bind(brief.market_pulse.limit_up_approx_count as i32)
        .bind(brief.market_pulse.total_amount_billion_cny)
        .bind(brief.market_pulse.equal_weight_mean_ret)
        .bind(top_concept)
        .bind(brief.evening_news_total as i32)
        .bind(&rotation_summary)
        .bind(&sentiment_summary)
        .bind(&json_val)
        .bind(&brief.content_hash)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Fetch latest ~30 trading days of K-lines + 48h CLS news (strictly read-only),
    /// compute today's Stock-Sector-News linkage brief, persist into `dx_v2.daily_brief`,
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

        // 1. Load fine-grained CLS concepts stored in `dx_v2.cls_concept_board`.
        let cls_rows = sqlx::query(
            "SELECT board_code, board_name, members
             FROM cls_concept_board
             WHERE is_thematic_concept AND member_count BETWEEN 3 AND 400
             ORDER BY board_code",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut cls_boards = Vec::with_capacity(cls_rows.len());
        for row in cls_rows {
            let members: Vec<ConceptMemberInfo> = serde_json::from_value(row.try_get("members")?)
                .map_err(|_| {
                DomainError::new(
                    "invariant_violation",
                    "cls_concept_board",
                    "invalid stored CLS concept members JSON",
                )
            })?;
            cls_boards.push(ConceptBoardDef {
                board_code: row.try_get("board_code")?,
                board_name: row.try_get("board_name")?,
                track: SectorTrack::ClsConcept,
                members,
                official_index_code: None,
            });
        }

        let mkt_pool = connect_readonly_fast(market_options(env_file)?).await?;

        // 2. Find latest completed market session <= report_date that actually has stock_daily bars.
        let cal_start = report_date - Duration::days(85);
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
        // Keep last 36 trading days (enough for 30-day severe anomaly deviation + 20-day MA/volume + streak).
        let keep_start = open_days.len().saturating_sub(36);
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
            "000680.SH",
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

        // 4b. Load pre-computed async CDC RAG enrichments from local `dx_v2.news_enrichment` (0ms RAG call!).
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

        // 5. Persist immutable revision into `dx_v2.daily_brief`.
        self.persist_daily_brief(&brief).await?;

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
        // Pure scalar scan on `daily_brief` — ZERO JSONB / TOAST decompression (< 2ms)!
        let rows = sqlx::query(
            "SELECT DISTINCT ON (report_date)
                    report_date,
                    market_session_date,
                    is_trading_day,
                    as_of_shanghai,
                    up_count,
                    down_count,
                    limit_up_approx_count,
                    total_amount_billion_cny,
                    top_concept,
                    evening_news_total,
                    ingested_at
             FROM daily_brief
             ORDER BY report_date DESC, ingested_at DESC
             LIMIT $1",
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
                up_count: row.try_get::<i32, _>("up_count")?.max(0) as usize,
                down_count: row.try_get::<i32, _>("down_count")?.max(0) as usize,
                limit_up_approx_count: row.try_get::<i32, _>("limit_up_approx_count")?.max(0)
                    as usize,
                total_amount_billion_cny: row.try_get("total_amount_billion_cny")?,
                top_concept: row.try_get("top_concept")?,
                evening_news_total: row.try_get::<i32, _>("evening_news_total")?.max(0) as usize,
                generated_at: row.try_get("ingested_at")?,
            });
        }
        Ok(out)
    }

    /// Build a compact multi-day Mainline Rotation matrix across recent sealed `daily_brief` dates.
    /// Reads pre-projected `rotation_summary` without touching `brief_json` TOAST (< 5ms).
    pub async fn get_mainline_rotation(&self, days: usize) -> Result<MainlineRotationResponse> {
        let cap = days.clamp(5, 60) as i64;
        let rows = sqlx::query(
            "WITH latest AS (
                SELECT DISTINCT ON (report_date)
                       report_date,
                       up_count,
                       down_count,
                       limit_up_approx_count,
                       equal_weight_mean_ret,
                       total_amount_billion_cny,
                       top_concept,
                       rotation_summary,
                       sentiment_summary
                FROM daily_brief
                ORDER BY report_date DESC, ingested_at DESC
                LIMIT $1
             )
             SELECT report_date,
                    up_count,
                    down_count,
                    limit_up_approx_count AS limit_up_count,
                    equal_weight_mean_ret AS eq_ret,
                    total_amount_billion_cny AS total_amt,
                    top_concept,
                    rotation_summary AS compact_hots,
                    sentiment_summary
             FROM latest
             ORDER BY report_date ASC",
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
            trap_verdict: Option<String>,
            #[serde(default)]
            trap_label: Option<String>,
            #[serde(default)]
            leaders: Vec<RotationLeaderChip>,
        }

        #[derive(Deserialize, Default)]
        struct RawSentimentSummary {
            max_limit_up_streak: Option<usize>,
            broken_limit_up_count: Option<usize>,
            broken_board_rate: Option<f64>,
            big_loss_count: Option<usize>,
            prev_limit_up_open_premium: Option<f64>,
            prev_limit_up_close_ret: Option<f64>,
            prev_continuous_close_ret: Option<f64>,
            first_to_second_rate: Option<f64>,
            top30_amount_avg_ret: Option<f64>,
            sentiment_stage: Option<String>,
        }

        let n_days = rows.len();
        let mut dates = Vec::with_capacity(n_days);
        let mut board_map: HashMap<String, (String, Vec<Option<RotationDayCell>>)> = HashMap::new();

        for (day_idx, row) in rows.into_iter().enumerate() {
            let date: NaiveDate = row.try_get("report_date")?;
            let sent_val: serde_json::Value = row.try_get("sentiment_summary")?;
            let sent: RawSentimentSummary = serde_json::from_value(sent_val).unwrap_or_default();
            dates.push(RotationDayPulse {
                date,
                up_count: row.try_get::<i32, _>("up_count")?.max(0) as usize,
                down_count: row.try_get::<i32, _>("down_count")?.max(0) as usize,
                limit_up_count: row.try_get::<i32, _>("limit_up_count")?.max(0) as usize,
                equal_weight_ret: row.try_get("eq_ret")?,
                total_amount_billion_cny: row.try_get("total_amt")?,
                top_concept: row.try_get("top_concept")?,
                max_limit_up_streak: sent.max_limit_up_streak,
                broken_limit_up_count: sent.broken_limit_up_count,
                broken_board_rate: sent.broken_board_rate,
                big_loss_count: sent.big_loss_count,
                prev_limit_up_open_premium: sent.prev_limit_up_open_premium,
                prev_limit_up_close_ret: sent.prev_limit_up_close_ret,
                prev_continuous_close_ret: sent.prev_continuous_close_ret,
                first_to_second_rate: sent.first_to_second_rate,
                top30_amount_avg_ret: sent.top30_amount_avg_ret,
                sentiment_stage: sent.sentiment_stage,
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
                    trap_verdict: b.trap_verdict,
                    trap_label: b.trap_label,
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
                let mut trap_days = 0usize;
                let mut one_day_trip_count = 0usize;
                let mut eligible_entries = 0usize;
                let mut sum_heat = 0.0;
                let mut peak_heat = 0.0_f64;
                for (di, opt) in cells.iter().enumerate() {
                    if let Some(c) = opt {
                        active_days += 1;
                        if c.rank > 0 && c.rank <= 10 {
                            top10_days += 1;
                        }
                        if c.rank > 0 && c.rank <= 3 {
                            top3_days += 1;
                        }
                        if c.trap_verdict.as_deref() == Some("trap_warning") {
                            trap_days += 1;
                        }
                        sum_heat += c.heat_score;
                        if c.heat_score > peak_heat {
                            peak_heat = c.heat_score;
                        }
                        // Count isolated 1-day blip entries (appeared on day di, absent on di-1 and di+1).
                        let prev_on = di > 0 && cells[di - 1].is_some();
                        if !prev_on && di + 1 < cells.len() {
                            eligible_entries += 1;
                            if cells[di + 1].is_none() {
                                one_day_trip_count += 1;
                            }
                        }
                    }
                }
                let one_day_trip_rate = if eligible_entries > 0 {
                    Some(
                        ((one_day_trip_count as f64) / (eligible_entries as f64) * 1000.0).round()
                            / 1000.0,
                    )
                } else {
                    None
                };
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
                    one_day_trip_count,
                    one_day_trip_rate,
                    trap_days,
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
                "SELECT brief_json FROM daily_brief
                 WHERE report_date = $1
                 ORDER BY ingested_at DESC LIMIT 1",
            )
            .bind(d)
            .fetch_optional(&self.pool)
            .await?
        } else {
            sqlx::query(
                "SELECT brief_json FROM daily_brief
                 ORDER BY report_date DESC, ingested_at DESC LIMIT 1",
            )
            .fetch_optional(&self.pool)
            .await?
        }
        .ok_or(AppError::NotFound)?;

        let brief: DailyLinkageBrief =
            serde_json::from_value(row.try_get("brief_json")?).map_err(|_| {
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
