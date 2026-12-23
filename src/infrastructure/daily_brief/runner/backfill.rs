//! Chunked historical daily brief backfill runner (strictly PIT).
use crate::{
    application::error::Result,
    domain::{
        daily_brief::{build_daily_linkage_brief_with_policy, compute_brief_hash},
        error::DomainError,
        market_catalog::EnrichedNewsArticle,
        news_scoring::POLICY_BACKING_LOOKBACK_DAYS,
    },
    infrastructure::{
        daily_brief::{
            DailyBriefBackfillReport, connect_readonly_pool, loaders::*, write_brief_markdown,
        },
        ports::CapabilityId,
        source_database::{market_options_with_escape, news_options},
        store::PgStore,
    },
};
use chrono::{Duration, NaiveDate, TimeZone, Utc};
use sqlx::Row;
use std::collections::{HashMap, HashSet};
use std::path::Path;

impl PgStore {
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
                        self.market_read_http_client(),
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
}
