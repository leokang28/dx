//! Live Stock Search & Single-Stock X-Ray (60d K-line, Fine-Grained CLS Concepts,
//! Recent Authoritative CLS News Timeline, and Mainline Brief Appearances).
mod catalog;
mod kline;
mod types;

pub use types::{
    StockConceptMembership, StockKlinePoint, StockMainlineHit, StockNewsItem, StockSearchHit,
    StockXrayResponse,
};

use self::{
    kline::{ComputedKlineMetrics, compute_xray_kline_metrics},
    types::{round_opt, round6},
};
use crate::{
    application::error::{AppError, Result},
    domain::{
        anomaly::benchmark_for_stock, daily_brief::RecognitionProfile, error::DomainError,
        market_catalog::CompactDailyBar, news_enrichment::is_recap_or_digest_title,
    },
    infrastructure::store::PgStore,
};
use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use sqlx::Row;
use std::collections::{HashMap, HashSet};

impl PgStore {
    /// Single-stock X-Ray: 30-120d live post-close K-lines + fine-grained CLS concepts + recent CLS news + mainline hits.
    pub async fn get_stock_xray(
        &self,
        symbol_or_name: &str,
        days: usize,
    ) -> Result<StockXrayResponse> {
        let raw = symbol_or_name.trim();
        if raw.is_empty() {
            return Err(DomainError::invalid("symbol", "symbol cannot be empty").into());
        }
        let window_days = days.clamp(20, 120);
        let raw_upper = raw.to_ascii_uppercase();

        // Load cached CLS catalog & upstream `stock_info` catalog in parallel (<1ms warm).
        let (cls_res, up_cat) = tokio::join!(
            self.get_cls_board_catalog(),
            self.get_upstream_stock_info_catalog(),
        );
        let cls_cat = cls_res?;

        // Resolve canonical `code` + `name` + `industry` purely from RAM catalogs (0ms RDS!).
        let mut resolved_code: Option<String> = None;
        let mut resolved_name = String::new();
        let mut resolved_industry = String::new();

        if cls_cat.by_code.contains_key(&raw_upper) {
            resolved_code = Some(raw_upper.clone());
        } else if let Some(c) = cls_cat.code_by_prefix6.get(&raw_upper) {
            resolved_code = Some(c.clone());
        } else if let Some(c) = cls_cat.code_by_name.get(raw) {
            resolved_code = Some(c.clone());
        }

        if let Some(ref up) = up_cat {
            let meta_opt = resolved_code
                .as_deref()
                .and_then(|c| {
                    up.by_code
                        .get(&c.to_ascii_uppercase())
                        .map(|&i| &up.items[i])
                })
                .or_else(|| up.by_code.get(&raw_upper).map(|&i| &up.items[i]))
                .or_else(|| up.by_name.get(raw).map(|&i| &up.items[i]))
                .or_else(|| {
                    up.items.iter().find(|m| {
                        m.code_upper.starts_with(&format!("{raw_upper}."))
                            || m.code_upper.contains(&raw_upper)
                            || m.name.contains(raw)
                    })
                });
            if let Some(meta) = meta_opt {
                if resolved_code.is_none() {
                    resolved_code = Some(meta.code.clone());
                }
                if !meta.name.is_empty() {
                    resolved_name = meta.name.clone();
                }
                resolved_industry = meta.industry.clone();
            }
        }

        let security_id = resolved_code.ok_or(AppError::NotFound)?;
        let exchange = security_id
            .rsplit_once('.')
            .map(|(_, ex)| ex.to_string())
            .unwrap_or_default();

        // 1. Collect all fine-grained CLS concept memberships in O(k) via inverted index.
        let mut concepts = Vec::new();
        if let Some(refs) = cls_cat.by_code.get(&security_id) {
            concepts.reserve(refs.len());
            for r in refs {
                let b = &cls_cat.boards[r.board_idx];
                let m = &b.members[r.member_idx];
                if resolved_name.is_empty() {
                    resolved_name = m.name.clone();
                }
                concepts.push(StockConceptMembership {
                    board_code: b.board_code.clone(),
                    board_name: b.board_name.clone(),
                    is_core: m.is_core,
                    weight: m.weight,
                    assoc_desc: m.assoc_desc.clone(),
                    member_count: b.members.len(),
                });
            }
        }
        concepts.sort_by(|a, b| {
            b.is_core
                .cmp(&a.is_core)
                .then_with(|| b.weight.cmp(&a.weight))
                .then_with(|| a.member_count.cmp(&b.member_count))
                .then_with(|| a.board_name.cmp(&b.board_name))
        });

        // 2-4. Run news-feed-service lookup, RDS K-line/benchmark/calendar (sharing 8-conn RDS pool!),
        //      and local mainline_hits TRULY IN PARALLEL!
        let mkt_pool = self.get_market_readonly_pool().await;
        let now_utc = Utc::now();
        let today_sh = now_utc
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        let news_from = now_utc - Duration::days((window_days as i64).max(60) * 2);

        let news_fut = async {
            let mut out = Vec::new();
            if !resolved_name.is_empty()
                && let Some(feed) = self.news_feed_client()
                && let Ok(raw_news) = feed
                    .search_by_keyword(&resolved_name, news_from, now_utc, 50)
                    .await
            {
                let mut seen_pub = HashSet::new();
                for art in raw_news {
                    if !seen_pub.insert(art.public_id.clone()) {
                        continue;
                    }
                    let Ok(pub_dt) = art.published_at.parse::<DateTime<Utc>>() else {
                        continue;
                    };
                    let pub_sh = pub_dt.with_timezone(&chrono_tz::Asia::Shanghai);
                    let session_date = pub_sh.date_naive();
                    let title_trim: String = art.title.trim().chars().take(160).collect();
                    let excerpt: String = art.content.trim().chars().take(260).collect();
                    let is_recap = is_recap_or_digest_title(&title_trim);
                    let lvl = if art.level.eq_ignore_ascii_case("A") {
                        "A".to_string()
                    } else if art.level.eq_ignore_ascii_case("B") {
                        "B".to_string()
                    } else {
                        "C".to_string()
                    };
                    // Guard against generic substring noise on short stock names (e.g. "机器人" / "太平洋")
                    let is_generic_hit = resolved_name.chars().count() <= 3
                        && !title_trim.contains(&resolved_name)
                        && (excerpt.contains("行业") || excerpt.contains("板块") || is_recap);
                    if is_generic_hit {
                        continue;
                    }
                    out.push(StockNewsItem {
                        public_id: art.public_id,
                        published_at: pub_dt,
                        published_at_shanghai: pub_sh.format("%Y-%m-%d %H:%M:%S").to_string(),
                        session_date,
                        level: lvl,
                        primary_topic: art.primary_topic,
                        title: title_trim,
                        content_excerpt: excerpt,
                        is_recap,
                    });
                }
                out.sort_by(|a, b| {
                    a.is_recap
                        .cmp(&b.is_recap)
                        .then_with(|| b.published_at.cmp(&a.published_at))
                });
                out.truncate(35);
            }
            out
        };

        let kline_fut = async {
            let fetch_calendar_days = (window_days as i64) * 2 + 50;
            let start_d = today_sh - Duration::days(fetch_calendar_days);
            let end_d = today_sh + Duration::days(1);
            if let Some(http) = self.market_read_http_client() {
                let mut pairs: Vec<(NaiveDate, CompactDailyBar)> = http
                    .fetch_daily_bars(std::slice::from_ref(&security_id), start_d, today_sh)
                    .await
                    .ok()
                    .and_then(|mut mp| mp.remove(&security_id))
                    .map(|m| m.into_iter().collect())
                    .unwrap_or_default();
                pairs.sort_by_key(|(d, _)| *d);
                return pairs;
            }
            let Some(ref mkt) = mkt_pool else {
                return Vec::new();
            };
            let rows = sqlx::query(self.market_sql_profile().single_stock_daily_sql())
                .bind(&security_id)
                .bind(start_d)
                .bind(end_d)
                .fetch_all(mkt)
                .await
                .unwrap_or_default();
            let mut pairs = Vec::with_capacity(rows.len());
            for r in rows {
                if let (Ok(d), Ok(open), Ok(high), Ok(low), Ok(close), Ok(af), Ok(vol), Ok(amt)) = (
                    r.try_get::<NaiveDate, _>("d"),
                    r.try_get::<f64, _>("open"),
                    r.try_get::<f64, _>("high"),
                    r.try_get::<f64, _>("low"),
                    r.try_get::<f64, _>("close"),
                    r.try_get::<f64, _>("adj_factor"),
                    r.try_get::<i64, _>("volume"),
                    r.try_get::<f64, _>("amount"),
                ) {
                    pairs.push((
                        d,
                        CompactDailyBar {
                            open,
                            high,
                            low,
                            close,
                            adj_factor: af,
                            volume: vol,
                            amount: amt,
                            turnover: r.try_get::<Option<f64>, _>("turnover").ok().flatten(),
                            float_cap_cny: None,
                        },
                    ));
                }
            }
            pairs
        };

        let hits_limit = (window_days as i64).clamp(30, 240);
        let hits_fut = async {
            sqlx::query(
                "WITH latest AS (
                    SELECT DISTINCT ON (market_session_date) market_session_date AS report_date, rotation_summary
                    FROM daily_brief
                    WHERE is_trading_day = true
                    ORDER BY market_session_date DESC, ingested_at DESC
                    LIMIT $2
                 )
                 SELECT l.report_date,
                        b->>'board_code' AS board_code,
                        b->>'board_name' AS board_name,
                        coalesce((b->>'rank')::int, 0) AS board_rank,
                        (b->>'heat_score')::float8 AS heat_score,
                        (s->>'daily_ret')::float8 AS daily_ret,
                        (s->>'ret_5d')::float8 AS ret_5d,
                        coalesce((s->>'amount_billion_cny')::float8, 0.0) AS amount_billion_cny
                 FROM latest l,
                      jsonb_array_elements(l.rotation_summary) AS b,
                      jsonb_array_elements(coalesce(b->'top_stocks', '[]'::jsonb)) AS s
                 WHERE s->>'security_id' = $1
                 ORDER BY l.report_date DESC, board_rank ASC
                 LIMIT 24",
            )
            .bind(&security_id)
            .bind(hits_limit)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default()
        };

        let open_days_fut = async {
            let fetch_calendar_days = (window_days as i64) * 2 + 65;
            let start_d = today_sh - Duration::days(fetch_calendar_days);
            let end_d = today_sh + Duration::days(1);
            if let Some(http) = self.market_read_http_client() {
                return http
                    .fetch_trading_days(start_d, today_sh)
                    .await
                    .unwrap_or_default();
            }
            let Some(ref mkt) = mkt_pool else {
                return Vec::new();
            };
            sqlx::query_scalar::<_, NaiveDate>(self.market_sql_profile().trading_days_range_sql())
                .bind(start_d)
                .bind(end_d)
                .fetch_all(mkt)
                .await
                .unwrap_or_default()
        };

        let (bench_code, _) = benchmark_for_stock(&security_id);
        let bench_fut = async {
            let fetch_calendar_days = (window_days as i64) * 2 + 65;
            let start_d = today_sh - Duration::days(fetch_calendar_days);
            let end_d = today_sh + Duration::days(1);
            if let Some(http) = self.market_read_http_client() {
                return http.fetch_index_closes(bench_code, start_d, today_sh).await;
            }
            let Some(ref mkt) = mkt_pool else {
                return HashMap::new();
            };
            let rows = sqlx::query(self.market_sql_profile().single_index_close_sql())
                .bind(bench_code)
                .bind(start_d)
                .bind(end_d)
                .fetch_all(mkt)
                .await
                .unwrap_or_default();
            let mut mp = HashMap::with_capacity(rows.len());
            for r in rows {
                if let (Ok(d), Ok(c)) =
                    (r.try_get::<NaiveDate, _>("d"), r.try_get::<f64, _>("close"))
                    && c.is_finite()
                    && c > 0.0
                {
                    mp.insert(d, c);
                }
            }
            mp
        };

        let (news_items, kline_rows, bench_map, hit_rows, open_days) =
            tokio::join!(news_fut, kline_fut, bench_fut, hits_fut, open_days_fut);

        let ComputedKlineMetrics {
            mut kline_bars,
            kline_available,
            streak_days,
            touched_limit_up_broken,
            anomaly,
            latest_session,
            latest_close,
            latest_daily_ret,
            latest_ret_5d,
            latest_ret_20d,
            latest_amt_yi,
            latest_ar20,
            latest_turnover,
        } = compute_xray_kline_metrics(
            &security_id,
            &resolved_name,
            window_days,
            kline_rows,
            &bench_map,
            &open_days,
        );

        let mut mainline_hits = Vec::with_capacity(hit_rows.len());
        for r in hit_rows {
            if let (Ok(report_date), Ok(board_code), Ok(board_name)) = (
                r.try_get::<NaiveDate, _>("report_date"),
                r.try_get::<String, _>("board_code"),
                r.try_get::<String, _>("board_name"),
            ) {
                mainline_hits.push(StockMainlineHit {
                    report_date,
                    board_code,
                    board_name,
                    board_rank: r.try_get::<i32, _>("board_rank").unwrap_or(0).max(0) as usize,
                    heat_score: round_opt(r.try_get::<Option<f64>, _>("heat_score").ok().flatten()),
                    daily_ret: round_opt(r.try_get::<Option<f64>, _>("daily_ret").ok().flatten()),
                    ret_5d: round_opt(r.try_get::<Option<f64>, _>("ret_5d").ok().flatten()),
                    amount_billion_cny: round6(
                        r.try_get::<f64, _>("amount_billion_cny").unwrap_or(0.0),
                    ),
                });
            }
        }

        // Attach post-15:00 news markers onto the next available trading session date if needed
        if !kline_bars.is_empty() {
            let kline_dates: Vec<NaiveDate> = kline_bars.iter().map(|b| b.session_date).collect();
            let mut pin_counts: HashMap<NaiveDate, usize> = HashMap::new();
            for n in &news_items {
                if n.is_recap {
                    continue;
                }
                let pub_sh = n.published_at.with_timezone(&chrono_tz::Asia::Shanghai);
                let target_d = if pub_sh.hour() >= 15 {
                    kline_dates
                        .iter()
                        .copied()
                        .find(|&d| d > n.session_date)
                        .unwrap_or(n.session_date)
                } else {
                    kline_dates
                        .iter()
                        .copied()
                        .find(|&d| d >= n.session_date)
                        .unwrap_or(n.session_date)
                };
                *pin_counts.entry(target_d).or_insert(0) += 1;
            }
            for bar in &mut kline_bars {
                bar.news_count = pin_counts.get(&bar.session_date).copied().unwrap_or(0);
            }
        }

        let recognition_60d = {
            let today_d = latest_session.unwrap_or(today_sh);
            let mut hit_days_60 = HashSet::new();
            let mut hit_days_20 = HashSet::new();
            for h in &mainline_hits {
                let age = (today_d - h.report_date).num_days();
                if age <= 95 {
                    hit_days_60.insert(h.report_date);
                }
                if age <= 32 {
                    hit_days_20.insert(h.report_date);
                }
            }
            let tail60 = if kline_bars.len() > 60 {
                &kline_bars[kline_bars.len() - 60..]
            } else {
                &kline_bars[..]
            };
            let mut lu_days = 0usize;
            let mut cur_run = 0usize;
            let mut max_run = 0usize;
            for b in tail60 {
                if b.is_limit_up_approx {
                    lu_days += 1;
                    cur_run += 1;
                    if cur_run > max_run {
                        max_run = cur_run;
                    }
                } else {
                    cur_run = 0;
                }
            }
            (!kline_bars.is_empty() || !mainline_hits.is_empty()).then(|| {
                RecognitionProfile::from_counts(
                    security_id.clone(),
                    hit_days_20.len(),
                    hit_days_60.len(),
                    lu_days,
                    max_run,
                )
            })
        };

        Ok(StockXrayResponse {
            security_id,
            security_name: resolved_name,
            industry: resolved_industry,
            exchange,
            latest_session,
            latest_close,
            daily_ret: latest_daily_ret,
            ret_5d: latest_ret_5d,
            ret_20d: latest_ret_20d,
            amount_billion_cny: latest_amt_yi,
            amount_ratio_20d: latest_ar20,
            turnover: latest_turnover,
            kline_available,
            streak_days,
            touched_limit_up_broken,
            anomaly,
            kline_bars,
            concepts,
            news_items,
            mainline_hits,
            recognition_60d,
        })
    }
}
