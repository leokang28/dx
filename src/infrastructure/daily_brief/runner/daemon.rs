//! Scheduled 21:00 Asia/Shanghai trading-day brief generation & retry daemon.
use crate::{
    application::error::Result,
    domain::{daily_brief::next_shanghai_trigger, error::DomainError},
    infrastructure::{daily_brief::TradingDayBriefOutcome, store::PgStore},
};
use chrono::{Datelike, Utc};
use std::path::Path;
use tokio::sync::watch;

impl PgStore {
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
