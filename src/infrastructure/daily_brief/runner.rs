//! Post-close daily brief generation, backfill, persistence, and 21:00 scheduler daemon.
use super::{
    DailyBriefBackfillReport, TradingDayBriefOutcome, TradingSessionGate, build_rotation_summary,
    build_sentiment_summary, connect_readonly_pool, evaluate_trading_session_gate, loaders::*,
    write_brief_markdown,
};
use crate::{
    application::error::Result,
    domain::{
        daily_brief::{
            DAILY_BRIEF_VERSION, DailyLinkageBrief, NormalizedBriefEnvelope,
            build_daily_linkage_brief_with_policy, compute_brief_hash, next_shanghai_trigger,
        },
        error::DomainError,
        market_catalog::{
            ConceptBoardDef, EnrichedNewsArticle, SectorTrack, StoredConceptMember,
            filter_active_members,
        },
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
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tokio::sync::watch;
use uuid::Uuid;

impl PgStore {
    /// Persist an immutable sealed `DailyLinkageBrief` revision into `dx_v2.daily_brief`.
    /// Honors `DX_NORMALIZED_BRIEF_STORAGE=1` to store deduplicated `boards_by_code` envelopes
    /// (RFC-0009 §3.1) while keeping `content_hash` 100% compatible with legacy readers.
    pub async fn persist_daily_brief(&self, brief: &DailyLinkageBrief) -> Result<()> {
        let normalized = std::env::var("DX_NORMALIZED_BRIEF_STORAGE")
            .ok()
            .is_some_and(|v| {
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
            });
        self.persist_daily_brief_with_mode(brief, normalized).await
    }

    pub async fn persist_daily_brief_with_mode(
        &self,
        brief: &DailyLinkageBrief,
        normalized: bool,
    ) -> Result<()> {
        let json_val = if normalized {
            serde_json::to_value(NormalizedBriefEnvelope::from_brief(brief)).unwrap()
        } else {
            serde_json::to_value(brief).unwrap()
        };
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

    async fn load_cls_concept_boards(
        &self,
        as_of: Option<DateTime<Utc>>,
    ) -> Result<(Vec<ConceptBoardDef>, Option<DateTime<Utc>>)> {
        let cls_rows = sqlx::query(
            "SELECT board_code, board_name, members, updated_at
             FROM cls_concept_board
             WHERE is_thematic_concept AND member_count BETWEEN 3 AND 400
             ORDER BY board_code",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut cls_boards = Vec::with_capacity(cls_rows.len());
        let mut concept_catalog_updated_at: Option<DateTime<Utc>> = None;
        for row in cls_rows {
            let upd: DateTime<Utc> = row.try_get("updated_at")?;
            concept_catalog_updated_at = Some(match concept_catalog_updated_at {
                Some(prev) => prev.max(upd),
                None => upd,
            });
            let stored_members: Vec<StoredConceptMember> =
                serde_json::from_value(row.try_get("members")?).map_err(|_| {
                    DomainError::new(
                        "invariant_violation",
                        "cls_concept_board",
                        "invalid stored CLS concept members JSON",
                    )
                })?;
            let effective_as_of = as_of.and_then(|ts| {
                let earliest_seen = stored_members.iter().filter_map(|m| m.first_seen_at).min();
                match earliest_seen {
                    Some(earliest) if earliest > ts => None,
                    _ => Some(ts),
                }
            });
            let members = filter_active_members(stored_members, effective_as_of);
            if members.is_empty() {
                continue;
            }
            cls_boards.push(ConceptBoardDef {
                board_code: row.try_get("board_code")?,
                board_name: row.try_get("board_name")?,
                track: SectorTrack::ClsConcept,
                members,
                official_index_code: None,
            });
        }
        Ok((cls_boards, concept_catalog_updated_at))
    }

    /// Fetch latest ~30 trading days of K-lines + 48h CLS news (strictly read-only),
    /// compute today's Stock-Sector-News linkage brief, persist into `dx_v2.daily_brief`,
    /// and optionally export Markdown to `out_dir`.
    ///
    /// Strictly refuses non-trading days (weekends/holidays) and pre-close intraday runs whose
    /// `stock_daily` bars have not yet landed, returning an explicit error instead of writing a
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

    /// High-throughput chunked historical backfill across `[from_date ..= to_date]` trading days.
    /// Reuses read-only market/news pools and loads `stock_daily` + `news_article` in 60-trading-day
    /// chunks (with 38-day warmup overlap), running the exact same domain brief engine & persistence.
    pub async fn run_daily_brief_backfill(
        &self,
        env_file: &Path,
        from_date: NaiveDate,
        to_date: NaiveDate,
        skip_existing: bool,
        out_dir: Option<&Path>,
    ) -> Result<DailyBriefBackfillReport> {
        if from_date > to_date {
            return Err(DomainError::invalid("date_range", "from_date must be <= to_date").into());
        }
        let started = std::time::Instant::now();
        let (cls_boards, concept_catalog_updated_at) = self.load_cls_concept_boards(None).await?;
        let mkt_binding = self.deploy_config().binding(CapabilityId::MarketDaily);
        let mkt_profile = self.market_sql_profile();
        let mkt_pool = connect_readonly_pool(
            market_options_with_escape(env_file, mkt_binding.legacy_dollar_escape)?,
            4,
            "SET statement_timeout='90s'",
        )
        .await?;
        let news_pool =
            connect_readonly_pool(news_options(env_file)?, 1, "SET statement_timeout='90s'")
                .await?;

        let cal_start = from_date - Duration::days(105);
        let all_open_days: Vec<NaiveDate> =
            sqlx::query_scalar(mkt_profile.trading_days_range_sql())
                .bind(cal_start)
                .bind(to_date)
                .fetch_all(&mkt_pool)
                .await?;
        if all_open_days.is_empty() {
            mkt_pool.close().await;
            news_pool.close().await;
            return Err(DomainError::invalid("tradingdays", "no trading days found").into());
        }

        let latest_bar_day: Option<NaiveDate> =
            sqlx::query_scalar(mkt_profile.latest_bar_date_sql())
                .bind(to_date - Duration::days(25))
                .bind(to_date + Duration::days(1))
                .fetch_one(&mkt_pool)
                .await?;
        let effective_to = latest_bar_day.map(|d| d.min(to_date)).unwrap_or(to_date);

        let target_days: Vec<NaiveDate> = all_open_days
            .iter()
            .copied()
            .filter(|&d| d >= from_date && d <= effective_to)
            .collect();
        let total_trading_days = target_days.len();
        if target_days.is_empty() {
            mkt_pool.close().await;
            news_pool.close().await;
            return Ok(DailyBriefBackfillReport {
                from_date,
                to_date: effective_to,
                total_trading_days: 0,
                skipped_days: 0,
                generated_days: 0,
                minute_days: 0,
                elapsed_secs: started.elapsed().as_secs_f64(),
            });
        }

        let existing_dates: HashSet<NaiveDate> = if skip_existing {
            sqlx::query_scalar::<_, NaiveDate>(
                "SELECT DISTINCT market_session_date
                 FROM daily_brief
                 WHERE is_trading_day = true
                   AND market_session_date >= $1
                   AND market_session_date <= $2
                   AND sentiment_summary ? 'scorecard'",
            )
            .bind(from_date)
            .bind(effective_to)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .collect()
        } else {
            HashSet::new()
        };

        let pending_days: Vec<NaiveDate> = target_days
            .into_iter()
            .filter(|d| !existing_dates.contains(d))
            .collect();
        let skipped_days = total_trading_days.saturating_sub(pending_days.len());
        if pending_days.is_empty() {
            mkt_pool.close().await;
            news_pool.close().await;
            return Ok(DailyBriefBackfillReport {
                from_date,
                to_date: effective_to,
                total_trading_days,
                skipped_days,
                generated_days: 0,
                minute_days: 0,
                elapsed_secs: started.elapsed().as_secs_f64(),
            });
        }

        // Fast indexed probe for earliest `stock_minute` date so pre-minute years skip empty RDS calls.
        let minute_min_date: Option<NaiveDate> =
            sqlx::query_scalar(mkt_profile.stock_minute_min_date_sql())
                .fetch_one(&mkt_pool)
                .await
                .ok()
                .flatten();

        let day_pos: HashMap<NaiveDate, usize> = all_open_days
            .iter()
            .enumerate()
            .map(|(i, &d)| (d, i))
            .collect();
        let first_pending_idx = day_pos[&pending_days[0]];
        let global_bar_start = all_open_days[first_pending_idx.saturating_sub(38)];
        let global_bar_end = *pending_days.last().expect("nonempty") + Duration::days(1);

        let (securities, valid_codes, index_bars) =
            load_securities_and_indices(&mkt_pool, mkt_profile, global_bar_start, global_bar_end)
                .await?;

        tracing::info!(
            from = %from_date,
            to = %effective_to,
            total_trading_days,
            pending = pending_days.len(),
            skipped_days,
            minute_min_date = ?minute_min_date,
            securities = securities.len(),
            cls_boards = cls_boards.len(),
            "starting chunked daily brief backfill"
        );

        let mut generated_days = 0usize;
        let mut minute_days = 0usize;
        let total_chunks = pending_days.len().div_ceil(60);

        for (ci, chunk) in pending_days.chunks(60).enumerate() {
            let chunk_first = chunk[0];
            let chunk_last = *chunk.last().expect("nonempty");
            let first_idx = day_pos[&chunk_first];
            let warmup_idx = first_idx.saturating_sub(38);
            let bar_start = all_open_days[warmup_idx];
            let bar_end = chunk_last + Duration::days(1);

            let bars_by_sec =
                load_stock_daily_range(&mkt_pool, mkt_profile, &valid_codes, bar_start, bar_end)
                    .await?;

            // Load chunk news from NEWS_DB in <= 30-day slices (include 3 prior sessions for dark-line memory).
            let prev_before_chunk = if first_idx >= 3 {
                all_open_days[first_idx - 3]
            } else if first_idx >= 1 {
                all_open_days[0]
            } else {
                chunk_first - Duration::days(7)
            };
            let news_chunk_from = chrono_tz::Asia::Shanghai
                .from_local_datetime(&prev_before_chunk.and_hms_opt(14, 59, 0).expect("valid"))
                .single()
                .expect("shanghai")
                .with_timezone(&Utc);
            let news_chunk_to = chrono_tz::Asia::Shanghai
                .from_local_datetime(&chunk_last.and_hms_opt(21, 0, 0).expect("valid"))
                .single()
                .expect("shanghai")
                .with_timezone(&Utc);

            let mut chunk_articles: Vec<EnrichedNewsArticle> = Vec::new();
            let mut n_cur = news_chunk_from;
            while n_cur < news_chunk_to {
                let n_nxt = (n_cur + Duration::days(30)).min(news_chunk_to);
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
                .bind(n_cur)
                .bind(n_nxt)
                .fetch_all(&news_pool)
                .await?;
                chunk_articles.reserve(news_rows.len());
                for row in news_rows {
                    chunk_articles.push(EnrichedNewsArticle {
                        public_id: row.try_get("public_id")?,
                        source: row.try_get("source")?,
                        published_at: row.try_get("published_at")?,
                        title: row.try_get("title")?,
                        content: row.try_get("content")?,
                        level: row.try_get("level")?,
                        primary_topic: row.try_get("primary_topic")?,
                    });
                }
                if n_nxt == news_chunk_to {
                    break;
                }
                n_cur = n_nxt + Duration::microseconds(1);
            }
            chunk_articles.sort_by(|a, b| {
                a.published_at
                    .cmp(&b.published_at)
                    .then_with(|| a.public_id.cmp(&b.public_id))
            });

            let policy_chunk_day =
                all_open_days[first_idx.saturating_sub(POLICY_BACKING_LOOKBACK_DAYS + 2)];
            let policy_chunk_from = chrono_tz::Asia::Shanghai
                .from_local_datetime(&policy_chunk_day.and_hms_opt(0, 0, 0).expect("valid"))
                .single()
                .expect("shanghai")
                .with_timezone(&Utc)
                .min(news_chunk_from);
            let chunk_enrichments = self
                .load_news_enrichments_in_window(policy_chunk_from, news_chunk_to)
                .await
                .unwrap_or_default();

            tracing::info!(
                chunk = ci + 1,
                total_chunks,
                chunk_from = %chunk_first,
                chunk_to = %chunk_last,
                chunk_days = chunk.len(),
                chunk_articles = chunk_articles.len(),
                chunk_enrichments = chunk_enrichments.len(),
                "loaded market & news chunk for backfill"
            );

            for &target_day in chunk {
                let d_idx = day_pos[&target_day];
                let slice_start = d_idx.saturating_sub(35);
                let day_open_days = &all_open_days[slice_start..=d_idx];
                let as_of = chrono_tz::Asia::Shanghai
                    .from_local_datetime(&target_day.and_hms_opt(21, 0, 0).expect("valid"))
                    .single()
                    .expect("shanghai")
                    .with_timezone(&Utc);
                let prev_day = if day_open_days.len() >= 2 {
                    day_open_days[day_open_days.len() - 2]
                } else {
                    target_day - Duration::days(4)
                };
                let news_from = chrono_tz::Asia::Shanghai
                    .from_local_datetime(&prev_day.and_hms_opt(14, 59, 0).expect("valid"))
                    .single()
                    .expect("shanghai")
                    .with_timezone(&Utc);
                let darkline_day = if day_open_days.len() >= 4 {
                    day_open_days[day_open_days.len() - 4]
                } else {
                    day_open_days[0]
                };
                let darkline_news_from = chrono_tz::Asia::Shanghai
                    .from_local_datetime(&darkline_day.and_hms_opt(14, 59, 0).expect("valid"))
                    .single()
                    .expect("shanghai")
                    .with_timezone(&Utc)
                    .min(news_from);

                let lo = chunk_articles.partition_point(|a| a.published_at < darkline_news_from);
                let hi = chunk_articles.partition_point(|a| a.published_at <= as_of);
                let day_articles = &chunk_articles[lo..hi];

                let policy_from = {
                    let lookback_day = if day_open_days.len() > POLICY_BACKING_LOOKBACK_DAYS + 1 {
                        day_open_days[day_open_days.len() - 1 - POLICY_BACKING_LOOKBACK_DAYS - 1]
                    } else {
                        day_open_days[0]
                    };
                    chrono_tz::Asia::Shanghai
                        .from_local_datetime(&lookback_day.and_hms_opt(0, 0, 0).expect("valid"))
                        .single()
                        .expect("shanghai")
                        .with_timezone(&Utc)
                        .min(news_from)
                };
                let day_enrichments: HashMap<_, _> = if chunk_enrichments.is_empty() {
                    HashMap::new()
                } else {
                    chunk_enrichments
                        .iter()
                        .filter(|(_, rec)| {
                            rec.published_at >= policy_from && rec.published_at <= as_of
                        })
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect()
                };

                let microstructures = if day_open_days.len() >= 2
                    && minute_min_date.is_some_and(|m| target_day >= m)
                {
                    let ms = load_day_microstructures(
                        &mkt_pool,
                        mkt_profile,
                        target_day,
                        prev_day,
                        &securities,
                        &bars_by_sec,
                    )
                    .await;
                    if !ms.is_empty() {
                        minute_days += 1;
                    }
                    ms
                } else {
                    HashMap::new()
                };

                let mut brief = build_daily_linkage_brief_with_policy(
                    target_day,
                    target_day,
                    as_of,
                    day_open_days,
                    securities.clone(),
                    &bars_by_sec,
                    &index_bars,
                    cls_boards.clone(),
                    day_articles,
                    &day_enrichments,
                    &microstructures,
                    &self.loaded_policy().policy,
                )?;
                if concept_catalog_updated_at.is_some() {
                    brief.concept_catalog_updated_at = concept_catalog_updated_at;
                    brief.content_hash = compute_brief_hash(&brief)?;
                }
                self.persist_daily_brief(&brief).await?;
                if let Some(dir) = out_dir {
                    write_brief_markdown(dir, &brief, false)?;
                }
                generated_days += 1;
                if generated_days.is_multiple_of(20) || generated_days == pending_days.len() {
                    tracing::info!(
                        progress = format!("{generated_days}/{}", pending_days.len()),
                        last_date = %target_day,
                        minute_days,
                        elapsed_secs = (started.elapsed().as_secs_f64() * 10.0).round() / 10.0,
                        "daily brief backfill progress"
                    );
                }
            }
        }

        mkt_pool.close().await;
        news_pool.close().await;

        Ok(DailyBriefBackfillReport {
            from_date,
            to_date: effective_to,
            total_trading_days,
            skipped_days,
            generated_days,
            minute_days,
            elapsed_secs: (started.elapsed().as_secs_f64() * 10.0).round() / 10.0,
        })
    }

    /// Skips weekends and statutory exchange holidays without persisting placeholder rows, and retries
    /// up to 4 times (10 min interval) if trading-day K-lines haven't finished landing yet.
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
            tracing::info!("daily-brief-daemon startup catch-up check starting");
            match self
                .try_run_trading_day_brief(env_file, None, out_dir)
                .await
            {
                Ok(TradingDayBriefOutcome::Generated(b)) => tracing::info!(
                    report_date = %b.report_date,
                    market_session = %b.market_session_date,
                    top_concept = ?b.top_hot_concepts.first().or_else(|| b.top_strong_concepts.first()).map(|c| &c.board_name),
                    evening_news = b.evening_news_total,
                    "daily linkage brief generated on startup"
                ),
                Ok(TradingDayBriefOutcome::SkippedNonTradingDay { report_date }) => tracing::info!(
                    report_date = %report_date,
                    "startup check skipped: non-trading day (weekend/holiday)"
                ),
                Ok(TradingDayBriefOutcome::AwaitingMarketBars {
                    report_date,
                    latest_bar_day,
                }) => tracing::info!(
                    report_date = %report_date,
                    latest_bar_day = %latest_bar_day,
                    "startup check skipped: today's post-close daily bars have not landed yet"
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

            // Triggered at scheduled 21:00 Asia/Shanghai! Skip weekends immediately without DB calls;
            // on weekdays, skip statutory holidays and retry up to 4 attempts (10 min apart) only
            // while waiting for upstream RDS daily bars to land, never persisting a placeholder row.
            let target_day = Utc::now()
                .with_timezone(&chrono_tz::Asia::Shanghai)
                .date_naive();
            if matches!(
                target_day.weekday(),
                chrono::Weekday::Sat | chrono::Weekday::Sun
            ) {
                tracing::info!(
                    target_day = %target_day,
                    "scheduled 21:00 trigger skipped: weekend non-trading day"
                );
                continue;
            }
            for attempt in 1..=4u8 {
                if *stop.borrow() {
                    return Ok(());
                }
                match self
                    .try_run_trading_day_brief(env_file, Some(target_day), out_dir)
                    .await
                {
                    Ok(TradingDayBriefOutcome::Generated(b)) => {
                        tracing::info!(
                            attempt,
                            report_date = %b.report_date,
                            market_session = %b.market_session_date,
                            is_trading_day = b.is_trading_day,
                            top_concept = ?b.top_hot_concepts.first().or_else(|| b.top_strong_concepts.first()).map(|c| &c.board_name),
                            evening_news = b.evening_news_total,
                            "scheduled 21:00 daily linkage brief persisted"
                        );
                        // Off-path non-blocking notification dispatch (RFC-0010 §2.1):
                        // never delays or fails scheduled brief persistence.
                        if self.notification_dispatcher.enabled_channel_count() > 0 {
                            let pol = &self.loaded_policy().policy;
                            let history = self
                                .load_recent_macro_history(b.market_session_date, 121)
                                .await;
                            let lights =
                                crate::domain::daily_brief::evaluate_macro_lights_with_policy(
                                    &b,
                                    &history,
                                    &pol.macro_lights,
                                );
                            let wl =
                                crate::domain::daily_brief::build_next_day_watchlist_with_policy(
                                    &b,
                                    Some(&lights),
                                    pol,
                                );
                            let compact = crate::domain::daily_brief::build_compact_daily_brief_summary_with_policy(
                                &b, &lights, &wl, pol,
                            );
                            let ev =
                                crate::domain::notify::build_daily_brief_ready_event(&compact, &b);
                            self.notification_dispatcher.dispatch_async(ev);
                        }
                        break;
                    }
                    Ok(TradingDayBriefOutcome::SkippedNonTradingDay { report_date }) => {
                        tracing::info!(
                            attempt,
                            report_date = %report_date,
                            "scheduled 21:00 trigger skipped: exchange holiday / non-trading day"
                        );
                        break;
                    }
                    Ok(TradingDayBriefOutcome::AwaitingMarketBars {
                        report_date,
                        latest_bar_day,
                    }) => {
                        if attempt >= 4 {
                            tracing::warn!(
                                attempt,
                                report_date = %report_date,
                                latest_bar_day = %latest_bar_day,
                                "trading-day daily bars still unavailable after 4 attempts; skipping without writing placeholder brief"
                            );
                            break;
                        }
                        tracing::info!(
                            attempt,
                            report_date = %report_date,
                            latest_bar_day = %latest_bar_day,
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
