//! Post-close daily brief generation, backfill, persistence, and 21:00 scheduler daemon.
mod backfill;
mod daemon;
mod persist;

use super::{
    TradingDayBriefOutcome, TradingSessionGate, connect_readonly_pool,
    evaluate_trading_session_gate, loaders::*, write_brief_markdown,
};
use crate::{
    application::error::Result,
    domain::{
        daily_brief::{
            DailyLinkageBrief, build_daily_linkage_brief_with_policy, compute_brief_hash,
        },
        error::DomainError,
        market_catalog::EnrichedNewsArticle,
        microstructure::StockMicrostructure,
        news_scoring::POLICY_BACKING_LOOKBACK_DAYS,
    },
    infrastructure::{
        ports::CapabilityId,
        source_database::{market_options_with_escape, news_options},
        store::PgStore,
    },
};
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};
use sqlx::Row;
use std::{collections::HashMap, path::Path};

impl PgStore {
    /// stale `is_trading_day = false` placeholder.
    pub async fn run_daily_linkage_brief(
        &self,
        env_file: &Path,
        target_date: Option<NaiveDate>,
        out_dir: Option<&Path>,
    ) -> Result<DailyLinkageBrief> {
        match self
            .try_run_trading_day_brief(env_file, target_date, out_dir)
            .await?
        {
            TradingDayBriefOutcome::Generated(brief) => Ok(*brief),
            TradingDayBriefOutcome::SkippedNonTradingDay { report_date } => Err(
                DomainError::invalid(
                    "report_date",
                    &format!(
                        "{report_date} is a non-trading day (weekend/holiday); pass an open trading date via --date"
                    ),
                )
                .into(),
            ),
            TradingDayBriefOutcome::AwaitingMarketBars {
                report_date,
                latest_bar_day,
            } => Err(DomainError::new(
                "capability_missing",
                "stock_daily",
                &format!(
                    "post-close daily bars for {report_date} have not landed yet (latest available session: {latest_bar_day})"
                ),
            )
            .into()),
        }
    }

    /// Trading-day-only generator used by both `run_daily_linkage_brief` and the 21:00 scheduler.
    /// Never persists `is_trading_day = false` placeholders on weekends, holidays, or pre-close runs.
    pub async fn try_run_trading_day_brief(
        &self,
        env_file: &Path,
        target_date: Option<NaiveDate>,
        out_dir: Option<&Path>,
    ) -> Result<TradingDayBriefOutcome> {
        let now_utc = DateTime::from_timestamp_micros(Utc::now().timestamp_micros())
            .expect("valid system clock");
        let sh_today = now_utc
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        let report_date = target_date.unwrap_or(sh_today);

        // Fast-path skip for Sat/Sun (A-share exchanges never open on weekends, even on 调休 days).
        if matches!(
            report_date.weekday(),
            chrono::Weekday::Sat | chrono::Weekday::Sun
        ) {
            return Ok(TradingDayBriefOutcome::SkippedNonTradingDay { report_date });
        }

        let as_of = if report_date < sh_today {
            chrono_tz::Asia::Shanghai
                .from_local_datetime(&report_date.and_hms_opt(21, 0, 0).expect("valid"))
                .single()
                .expect("shanghai")
                .with_timezone(&Utc)
        } else {
            now_utc
        };

        let mkt_binding = self.deploy_config().binding(CapabilityId::MarketDaily);
        let mkt_profile = self.market_sql_profile();
        let mkt_pool = connect_readonly_pool(
            market_options_with_escape(env_file, mkt_binding.legacy_dollar_escape)?,
            4,
            "SET statement_timeout='45s'",
        )
        .await?;

        // 1. Verify `report_date` is an open trading day and has landed bars concurrently.
        let cal_start = report_date - Duration::days(85);
        let open_days_fut =
            sqlx::query_scalar::<_, NaiveDate>(mkt_profile.trading_days_range_sql())
                .bind(cal_start)
                .bind(report_date)
                .fetch_all(&mkt_pool);

        let latest_bar_fut =
            sqlx::query_scalar::<_, Option<NaiveDate>>(mkt_profile.latest_bar_date_sql())
                .bind(report_date - Duration::days(15))
                .bind(report_date + Duration::days(1))
                .fetch_one(&mkt_pool);

        let (open_days_res, latest_bar_res) = tokio::join!(open_days_fut, latest_bar_fut);
        let open_days_all = match open_days_res {
            Ok(v) => v,
            Err(e) => {
                mkt_pool.close().await;
                return Err(e.into());
            }
        };
        if open_days_all.is_empty() {
            mkt_pool.close().await;
            return Err(DomainError::invalid("tradingdays", "no trading days found").into());
        }
        if open_days_all.last().copied() != Some(report_date) {
            mkt_pool.close().await;
            return Ok(TradingDayBriefOutcome::SkippedNonTradingDay { report_date });
        }

        let latest_bar_day = match latest_bar_res {
            Ok(v) => v,
            Err(e) => {
                mkt_pool.close().await;
                return Err(e.into());
            }
        };
        let Some(latest_bar_day) = latest_bar_day else {
            mkt_pool.close().await;
            return Err(DomainError::new(
                "capability_missing",
                "stock_daily",
                "no daily market bars available near report_date",
            )
            .into());
        };
        match evaluate_trading_session_gate(report_date, &open_days_all, latest_bar_day) {
            TradingSessionGate::SkippedNonTradingDay => {
                mkt_pool.close().await;
                return Ok(TradingDayBriefOutcome::SkippedNonTradingDay { report_date });
            }
            TradingSessionGate::AwaitingMarketBars { latest_bar_day } => {
                mkt_pool.close().await;
                return Ok(TradingDayBriefOutcome::AwaitingMarketBars {
                    report_date,
                    latest_bar_day,
                });
            }
            TradingSessionGate::Ready => {}
        }

        let market_session_date = report_date;
        let open_days: Vec<NaiveDate> = open_days_all
            .into_iter()
            .filter(|&d| d <= market_session_date)
            .collect();
        // Keep last 36 trading days (enough for 30-day severe anomaly deviation + 20-day MA/volume + streak).
        let keep_start = open_days.len().saturating_sub(36);
        let open_days = open_days[keep_start..].to_vec();
        let bar_start = *open_days.first().expect("nonempty");
        let bar_end = market_session_date + Duration::days(1);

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
        let darkline_day = if open_days.len() >= 4 {
            open_days[open_days.len() - 4]
        } else if let Some(&first_d) = open_days.first() {
            first_d
        } else {
            market_session_date - Duration::days(7)
        };
        let news_fetch_from = chrono_tz::Asia::Shanghai
            .from_local_datetime(&darkline_day.and_hms_opt(14, 59, 0).expect("valid"))
            .single()
            .expect("shanghai")
            .with_timezone(&Utc)
            .min(news_from);
        let policy_from = {
            let lookback_day = if open_days.len() > POLICY_BACKING_LOOKBACK_DAYS + 1 {
                open_days[open_days.len() - 1 - POLICY_BACKING_LOOKBACK_DAYS - 1]
            } else if let Some(&first_d) = open_days.first() {
                first_d
            } else {
                market_session_date - Duration::days(20)
            };
            let dt = chrono_tz::Asia::Shanghai
                .from_local_datetime(&lookback_day.and_hms_opt(0, 0, 0).expect("valid"))
                .single()
                .expect("shanghai")
                .with_timezone(&Utc);
            dt.min(news_from)
        };

        // 2-4. Load CLS concepts, securities+indices, news-feed/NEWS_DB, and CDC enrichments concurrently!
        let news_binding = self
            .deploy_config
            .binding(crate::infrastructure::ports::CapabilityId::NewsFeedWindow);
        let news_fut = async {
            if news_binding.mode == crate::infrastructure::deploy_config::CapabilityMode::Disabled {
                tracing::info!(
                    "news_feed_window disabled by deploy_config (L0 mode); skipping news load"
                );
                return Ok::<Vec<EnrichedNewsArticle>, crate::application::error::AppError>(
                    Vec::new(),
                );
            }
            let mut articles = Vec::new();
            let mut loaded_from_feed = false;
            if let Some(feed_client) = self.news_feed_client() {
                match feed_client
                    .fetch_articles_in_window(news_fetch_from, as_of)
                    .await
                {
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
                            count = articles.len(),
                            "loaded authoritative daily news from shared news_feed_client"
                        );
                    }
                    Ok(_) => {
                        tracing::warn!(
                            "news-feed-service returned 0 articles in window; checking NEWS_DB fallback"
                        );
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "news-feed-service unavailable; checking NEWS_DB fallback");
                    }
                }
            }
            if !loaded_from_feed && news_binding.fallback_news_db {
                let news_pool = {
                    let mut guard = self.news_readonly_pool.lock().await;
                    if let Some(existing) = guard.as_ref() {
                        existing.clone()
                    } else {
                        let fresh = connect_readonly_pool(
                            news_options(env_file)?,
                            2,
                            "SET statement_timeout='45s'",
                        )
                        .await?;
                        *guard = Some(fresh.clone());
                        fresh
                    }
                };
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
                .bind(news_fetch_from)
                .bind(as_of)
                .fetch_all(&news_pool)
                .await?;
                news_pool.close().await;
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
            Ok::<Vec<EnrichedNewsArticle>, crate::application::error::AppError>(articles)
        };

        let (cls_res, sec_res, news_res, enrichments_res) = tokio::join!(
            self.load_cls_concept_boards(Some(as_of)),
            load_securities_and_indices(&mkt_pool, mkt_profile, bar_start, bar_end),
            news_fut,
            self.load_news_enrichments_in_window(policy_from, as_of),
        );
        let (cls_boards, concept_catalog_updated_at) = cls_res?;
        let (securities, valid_codes, index_bars) = sec_res?;
        let articles = news_res?;
        let enrichments = enrichments_res.unwrap_or_default();

        let bars_by_sec =
            load_stock_daily_range(&mkt_pool, mkt_profile, &valid_codes, bar_start, bar_end)
                .await?;

        // 3b. P1-1: Bounded strictly-post-close `stock_minute` microstructure extraction.
        let microstructures: HashMap<String, StockMicrostructure> = if open_days.len() >= 2 {
            let prev_session = open_days[open_days.len() - 2];
            load_day_microstructures(
                &mkt_pool,
                mkt_profile,
                self.market_read_http_client(),
                market_session_date,
                prev_session,
                &securities,
                &bars_by_sec,
            )
            .await
        } else {
            HashMap::new()
        };
        mkt_pool.close().await;

        let policy_cfg = self.loaded_policy().policy.clone();
        let brief = tokio::task::spawn_blocking(move || -> Result<DailyLinkageBrief> {
            let mut brief = build_daily_linkage_brief_with_policy(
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
                &microstructures,
                &policy_cfg,
            )?;
            if concept_catalog_updated_at.is_some() {
                brief.concept_catalog_updated_at = concept_catalog_updated_at;
                brief.content_hash = compute_brief_hash(&brief)?;
            }
            Ok(brief)
        })
        .await
        .map_err(|_| DomainError::new("internal", "daily_brief", "brief build worker failed"))??;

        // 5. Persist immutable revision into `dx_v2.daily_brief`.
        self.persist_daily_brief(&brief).await?;

        // 6. Optional Markdown export for archiving / local reading.
        if let Some(dir) = out_dir {
            write_brief_markdown(dir, &brief, true)?;
        }

        Ok(TradingDayBriefOutcome::Generated(Box::new(brief)))
    }
}
