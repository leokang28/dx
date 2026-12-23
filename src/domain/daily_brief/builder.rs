//! Point-in-time daily post-close linkage brief assembly engine.
use super::*;
use crate::domain::{
    anomaly::{
        approx_limit_threshold_on, benchmark_for_stock, classify_news_catalyst_quality,
        compute_stock_anomaly, is_registration_ipo_no_limit, is_unopened_approval_ipo,
    },
    darkline::{
        DarkLineCandidate, EmergingClueStock, EmergingDarkLineClue, detect_emerging_dark_lines,
    },
    error::{DomainError, Result},
    market_catalog::{
        BoardKeywordIndex, CompactDailyBar, ConceptBoardDef, ConceptMemberInfo,
        EnrichedNewsArticle, EntityIndex, IndexDailyBar, SectorTrack, SecurityMeta,
        official_sw_industry_specs,
    },
    microstructure::{StockMicrostructure, classify_stock_role, classify_turnover_health},
    news_enrichment::{MatchMethod, NewsEnrichmentRecord, is_recap_or_digest_title},
    news_scoring::{
        AuthorityTier, NoticeFlag, classify_news_signal, diminishing_weighted_sum,
        effective_board_news_weight, normalize_news_level, policy_backing_decayed_weight,
    },
    policy_config::DxPolicyConfig,
};
use chrono::{DateTime, NaiveDate, Timelike, Utc};
use std::collections::{BTreeSet, HashMap};

#[allow(clippy::too_many_arguments)]
pub fn build_daily_linkage_brief(
    report_date: NaiveDate,
    market_session_date: NaiveDate,
    as_of: DateTime<Utc>,
    open_days: &[NaiveDate],
    securities: Vec<SecurityMeta>,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    index_bars: &HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
    cls_boards: Vec<ConceptBoardDef>,
    articles: &[EnrichedNewsArticle],
    enrichments: &HashMap<String, NewsEnrichmentRecord>,
) -> Result<DailyLinkageBrief> {
    build_daily_linkage_brief_with_microstructure(
        report_date,
        market_session_date,
        as_of,
        open_days,
        securities,
        bars_by_sec,
        index_bars,
        cls_boards,
        articles,
        enrichments,
        &HashMap::new(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_daily_linkage_brief_with_microstructure(
    report_date: NaiveDate,
    market_session_date: NaiveDate,
    as_of: DateTime<Utc>,
    open_days: &[NaiveDate],
    securities: Vec<SecurityMeta>,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    index_bars: &HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
    cls_boards: Vec<ConceptBoardDef>,
    articles: &[EnrichedNewsArticle],
    enrichments: &HashMap<String, NewsEnrichmentRecord>,
    microstructures: &HashMap<String, StockMicrostructure>,
) -> Result<DailyLinkageBrief> {
    build_daily_linkage_brief_with_policy(
        report_date,
        market_session_date,
        as_of,
        open_days,
        securities,
        bars_by_sec,
        index_bars,
        cls_boards,
        articles,
        enrichments,
        microstructures,
        &DxPolicyConfig::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_daily_linkage_brief_with_policy(
    report_date: NaiveDate,
    market_session_date: NaiveDate,
    as_of: DateTime<Utc>,
    open_days: &[NaiveDate],
    securities: Vec<SecurityMeta>,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    index_bars: &HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
    cls_boards: Vec<ConceptBoardDef>,
    articles: &[EnrichedNewsArticle],
    enrichments: &HashMap<String, NewsEnrichmentRecord>,
    microstructures: &HashMap<String, StockMicrostructure>,
    policy: &DxPolicyConfig,
) -> Result<DailyLinkageBrief> {
    let Some(t0_pos) = open_days.iter().position(|&d| d == market_session_date) else {
        return Err(DomainError::invalid(
            "market_session_date",
            "market_session_date not present in open_days",
        ));
    };
    let is_trading_day = report_date == market_session_date;
    let as_of_sh = as_of.with_timezone(&chrono_tz::Asia::Shanghai);
    let as_of_shanghai = as_of_sh.format("%Y-%m-%d %H:%M:%S").to_string();

    // Time boundary separating daytime catalysis vs post-close evening news:
    //   daytime_catalyst: (prev_trading_day 15:00 Shanghai) .. (market_session_date 15:00 Shanghai)
    //   evening_after_close: (market_session_date 15:00 Shanghai) .. as_of
    let market_close_cutoff = chrono_tz::Asia::Shanghai
        .from_local_datetime(
            &market_session_date
                .and_hms_opt(15, 0, 0)
                .expect("valid close time"),
        )
        .single()
        .expect("shanghai")
        .with_timezone(&Utc);
    let prev_close_start = if t0_pos > 0 {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(
                &open_days[t0_pos - 1]
                    .and_hms_opt(15, 0, 0)
                    .expect("valid close time"),
            )
            .single()
            .expect("shanghai")
            .with_timezone(&Utc)
    } else {
        market_close_cutoff - chrono::Duration::hours(24)
    };
    // Rolling 3-session PIT lookback strictly for emerging dark-line news co-mention memory
    // (preserves T-1/T-2 theme identity when stocks lock one-word limit-up on T with no intraday flash).
    let darkline_news_start = if t0_pos >= 3 {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(
                &open_days[t0_pos - 3]
                    .and_hms_opt(15, 0, 0)
                    .expect("valid close time"),
            )
            .single()
            .expect("shanghai")
            .with_timezone(&Utc)
    } else if let Some(&first_d) = open_days.first() {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(&first_d.and_hms_opt(0, 0, 0).expect("valid"))
            .single()
            .expect("shanghai")
            .with_timezone(&Utc)
            .min(prev_close_start)
    } else {
        prev_close_start - chrono::Duration::days(4)
    };

    // 1. Compute stock-level snapshots on `market_session_date` & full-market MarketPulse.
    let mut stock_snaps: HashMap<String, StockSnapshot> = HashMap::with_capacity(securities.len());
    let mut all_rets: Vec<f64> = Vec::with_capacity(securities.len());
    let mut all_rets_5d: Vec<f64> = Vec::with_capacity(securities.len());
    let recent5_start = t0_pos.saturating_sub(4);
    let mut recent5_day_rets: Vec<(NaiveDate, Vec<f64>)> = open_days[recent5_start..=t0_pos]
        .iter()
        .map(|&d| (d, Vec::with_capacity(securities.len())))
        .collect();
    let mut up_count = 0usize;
    let mut down_count = 0usize;
    let mut flat_count = 0usize;
    let mut limit_up_approx_count = 0usize;
    let mut limit_down_approx_count = 0usize;
    let mut strong_5pct_count = 0usize;
    let mut weak_5pct_count = 0usize;
    let mut total_amount_cny = 0.0;

    for m in &securities {
        if m.list_date.is_some_and(|ld| ld > market_session_date)
            || m.delist_date.is_some_and(|dd| dd < market_session_date)
        {
            continue;
        }
        let Some(bars) = bars_by_sec.get(&m.code) else {
            continue;
        };
        // Collect recent 5-session equal-weight market daily returns (strictly PIT <= market_session_date).
        for (slot_idx, (d, bucket)) in recent5_day_rets.iter_mut().enumerate() {
            let pos = recent5_start + slot_idx;
            if pos > 0
                && let Some(b_now) = bars.get(d).filter(|b| b.is_traded())
                && let Some(c_now) = b_now.adj_close()
                && let Some(c_prev) = bars.get(&open_days[pos - 1]).and_then(|b| b.adj_close())
            {
                let r = (c_now / c_prev) - 1.0;
                if r.is_finite() && r > -0.5 && r < 2.0 {
                    bucket.push(r);
                }
            }
        }
        let Some(cur) = bars.get(&market_session_date) else {
            continue;
        };
        if !cur.is_traded() {
            continue;
        }
        let Some(ac_now) = cur.adj_close() else {
            continue;
        };
        let amt = if cur.amount.is_finite() && cur.amount > 0.0 {
            cur.amount
        } else {
            0.0
        };
        total_amount_cny += amt;

        let prev_ac = if t0_pos > 0 {
            bars.get(&open_days[t0_pos - 1]).and_then(|b| b.adj_close())
        } else {
            None
        };
        let daily_ret = prev_ac
            .map(|c0| (ac_now / c0) - 1.0)
            .filter(|r| r.is_finite() && *r > -0.5 && *r < 2.0);
        let ret_k = |k: usize| -> Option<f64> {
            if t0_pos < k {
                return None;
            }
            let base = bars.get(&open_days[t0_pos - k])?.adj_close()?;
            let r = (ac_now / base) - 1.0;
            if r.is_finite() { Some(r) } else { None }
        };
        let ret_3d = ret_k(3);
        let ret_5d = ret_k(5);
        let ret_20d = ret_k(20);
        if let Some(r5) = ret_5d {
            all_rets_5d.push(r5);
        }

        // 20-day amount ratio, MA20 position & 20-day closing-high breakout check
        let start = t0_pos.saturating_sub(20);
        let mut hist_amt = Vec::with_capacity(20);
        let mut hist_max_ac = 0.0_f64;
        let mut hist_ac_cnt = 0usize;
        let mut ma20_sum = ac_now;
        let mut ma20_cnt = 1usize;
        for &d in &open_days[start..t0_pos] {
            if let Some(b) = bars.get(&d)
                && b.is_traded()
            {
                if b.amount.is_finite() && b.amount > 0.0 {
                    hist_amt.push(b.amount);
                }
                if let Some(ac) = b.adj_close() {
                    if ac > hist_max_ac {
                        hist_max_ac = ac;
                    }
                    hist_ac_cnt += 1;
                    ma20_sum += ac;
                    ma20_cnt += 1;
                }
            }
        }
        let amount_ratio_20d = if hist_amt.len() >= 10 {
            finite_median(&hist_amt)
                .filter(|&med| med > 0.0)
                .map(|med| amt / med)
        } else {
            None
        };
        let is_20d_high = if hist_ac_cnt >= 10 && hist_max_ac > 0.0 {
            Some(ac_now >= 0.99 * hist_max_ac)
        } else {
            None
        };
        let above_ma20 = if ma20_cnt >= 12 {
            Some(ac_now >= (ma20_sum / (ma20_cnt as f64)))
        } else {
            None
        };
        let close_pos = if cur.high.is_finite() && cur.low.is_finite() && cur.close.is_finite() {
            if cur.high > cur.low {
                Some(((cur.close - cur.low) / (cur.high - cur.low)).clamp(0.0, 1.0))
            } else {
                daily_ret.map(|r| {
                    if r > 0.001 {
                        1.0
                    } else if r < -0.001 {
                        0.0
                    } else {
                        0.5
                    }
                })
            }
        } else {
            None
        };

        let is_st = m.name.contains("ST");
        let td_since_list = m.list_date.map(|ld| {
            open_days[..=t0_pos]
                .iter()
                .rev()
                .take_while(|&&d| d >= ld)
                .count()
        });
        let ipo_no_lim =
            is_registration_ipo_no_limit(&m.code, m.list_date, market_session_date, td_since_list)
                || is_unopened_approval_ipo(&m.code, &m.name, m.list_date, open_days, t0_pos, bars);
        let lim_th = approx_limit_threshold_on(&m.code, &m.name, market_session_date);
        let open_ret = prev_ac
            .zip(cur.adj_open())
            .map(|(c0, o1)| (o1 / c0) - 1.0)
            .filter(|r| r.is_finite() && *r > -0.5 && *r < 2.0);
        let intraday_drawdown = if cur.high.is_finite() && cur.high > 0.0 && cur.close.is_finite() {
            Some(((cur.close / cur.high) - 1.0).min(0.0))
        } else {
            None
        };
        let mut is_lu = false;
        let touched_limit_up = !ipo_no_lim
            && prev_ac.is_some_and(|c0| {
                cur.high.is_finite()
                    && cur.high > 0.0
                    && cur.adj_factor.is_finite()
                    && cur.adj_factor > 0.0
                    && ((cur.high * cur.adj_factor / c0) - 1.0) >= lim_th
            });
        if let Some(r) = daily_ret {
            all_rets.push(r);
            if r > 0.0001 {
                up_count += 1;
            } else if r < -0.0001 {
                down_count += 1;
            } else {
                flat_count += 1;
            }
            if !ipo_no_lim && r >= lim_th {
                is_lu = true;
                limit_up_approx_count += 1;
            } else if !ipo_no_lim && r <= -lim_th {
                limit_down_approx_count += 1;
            }
            if r >= 0.05 {
                strong_5pct_count += 1;
            } else if r <= -0.05 {
                weak_5pct_count += 1;
            }
        }
        let touched_limit_up_broken = touched_limit_up && !is_lu;
        let is_one_word_lu = is_lu
            && !is_st
            && prev_ac.is_some_and(|c0| {
                open_ret.is_some_and(|o| o >= lim_th - 0.005)
                    && cur.low.is_finite()
                    && cur.low > 0.0
                    && cur.adj_factor.is_finite()
                    && cur.adj_factor > 0.0
                    && ((cur.low * cur.adj_factor / c0) - 1.0) >= lim_th - 0.015
            });
        let is_fade_stock = touched_limit_up_broken
            || intraday_drawdown.is_some_and(|dd| dd <= -0.04)
            || (open_ret.is_some_and(|o| o >= 0.03) && cur.close < cur.open);
        let is_big_loss = daily_ret.is_some_and(|r| r <= -0.07)
            || intraday_drawdown.is_some_and(|dd| dd <= -0.07)
            || (open_ret.is_some_and(|o| o >= 0.03) && daily_ret.is_some_and(|r| r <= -0.03))
            || (touched_limit_up_broken && intraday_drawdown.is_some_and(|dd| dd <= -0.045));

        // Consecutive limit-up streak today & ending yesterday (for ladder & promotion rate)
        let count_streak_at = |end_pos: usize| -> usize {
            let mut st = 0usize;
            let mut p = end_pos;
            while p > 0 {
                let d_p = open_days[p];
                let td_p = m.list_date.map(|ld| {
                    open_days[..=p]
                        .iter()
                        .rev()
                        .take_while(|&&d| d >= ld)
                        .count()
                });
                if is_registration_ipo_no_limit(&m.code, m.list_date, d_p, td_p)
                    || is_unopened_approval_ipo(&m.code, &m.name, m.list_date, open_days, p, bars)
                {
                    break;
                }
                let day_lim = approx_limit_threshold_on(&m.code, &m.name, d_p);
                let cur_b = bars.get(&d_p).filter(|b| b.is_traded());
                let prev_b = bars.get(&open_days[p - 1]);
                let hit = match (
                    cur_b.and_then(|b| b.adj_close()),
                    prev_b.and_then(|b| b.adj_close()),
                ) {
                    (Some(c1), Some(c0)) => ((c1 / c0) - 1.0) >= day_lim,
                    _ => false,
                };
                if hit {
                    st += 1;
                    p -= 1;
                } else {
                    break;
                }
            }
            st
        };
        let streak_days = if is_lu { count_streak_at(t0_pos) } else { 0 };
        let prev_streak_days = if t0_pos > 0 {
            count_streak_at(t0_pos - 1)
        } else {
            0
        };
        let prev_bar = (t0_pos > 0)
            .then(|| bars.get(&open_days[t0_pos - 1]))
            .flatten();
        let amount_vs_prev = prev_bar
            .filter(|pb| pb.is_traded() && pb.amount.is_finite() && pb.amount > 0.0 && amt > 0.0)
            .map(|pb| amt / pb.amount);
        let turnover_pct = cur.turnover.filter(|t| t.is_finite() && *t >= 0.0);
        let float_cap_yi = cur
            .float_cap_cny
            .filter(|fc| fc.is_finite() && *fc > 0.0)
            .map(|fc| fc / 1e8);
        let prev2_ac = (t0_pos >= 2)
            .then(|| bars.get(&open_days[t0_pos - 2]).and_then(|b| b.adj_close()))
            .flatten();
        let prev_lim_th = if t0_pos > 0 {
            approx_limit_threshold_on(&m.code, &m.name, open_days[t0_pos - 1])
        } else {
            lim_th
        };
        let prev_ipo_exempt = t0_pos > 0
            && (is_unopened_approval_ipo(
                &m.code,
                &m.name,
                m.list_date,
                open_days,
                t0_pos - 1,
                bars,
            ) || is_registration_ipo_no_limit(
                &m.code,
                m.list_date,
                open_days[t0_pos - 1],
                m.list_date.map(|ld| {
                    open_days[..t0_pos]
                        .iter()
                        .rev()
                        .take_while(|&&d| d >= ld)
                        .count()
                }),
            ));
        let prev_touched_limit_up_broken = !is_st
            && !prev_ipo_exempt
            && prev_streak_days == 0
            && prev_bar.zip(prev2_ac).is_some_and(|(pb, c0)| {
                pb.is_traded()
                    && pb.high.is_finite()
                    && pb.high > 0.0
                    && pb.adj_factor.is_finite()
                    && pb.adj_factor > 0.0
                    && ((pb.high * pb.adj_factor / c0) - 1.0) >= prev_lim_th
            });
        let prev_was_high_broken =
            !is_st && prev_streak_days == 0 && t0_pos >= 2 && count_streak_at(t0_pos - 2) >= 2;
        let microstructure = microstructures.get(&m.code).cloned();

        // Official 10-day (+100%) / 30-day (+200%) severe abnormal fluctuation monitor
        let (bench_code, _) = benchmark_for_stock(&m.code);
        let b_map = index_bars.get(bench_code);
        let stock_at = |k: usize| -> Option<f64> {
            if t0_pos < k {
                return None;
            }
            bars.get(&open_days[t0_pos - k])?.adj_close()
        };
        let bench_at = |k: usize| -> Option<f64> {
            if t0_pos < k {
                return None;
            }
            b_map?.get(&open_days[t0_pos - k])?.valid_close()
        };
        let anomaly = compute_stock_anomaly(
            &m.code,
            &m.name,
            ac_now,
            stock_at(9),
            stock_at(10),
            stock_at(29),
            stock_at(30),
            bench_at(0),
            bench_at(9),
            bench_at(10),
            bench_at(29),
            bench_at(30),
        );

        stock_snaps.insert(
            m.code.clone(),
            StockSnapshot {
                code: m.code.clone(),
                name: m.name.clone(),
                sw_industry: m.industry.clone(),
                is_st,
                lim_th,
                close: round6(cur.close),
                daily_ret,
                open_ret,
                intraday_drawdown,
                excess_ret: None,
                ret_3d,
                ret_5d,
                ret_20d,
                above_ma20,
                amount_cny: amt,
                amount_vs_prev,
                amount_ratio_20d,
                turnover_pct,
                float_cap_yi,
                close_pos,
                is_20d_high,
                is_limit_up: is_lu,
                is_one_word_lu,
                touched_limit_up_broken,
                prev_touched_limit_up_broken,
                prev_was_high_broken,
                is_fade_stock,
                is_big_loss,
                streak_days,
                prev_streak_days,
                anomaly,
                microstructure,
            },
        );
    }

    let eq_mean = finite_mean(&all_rets);
    let med_ret = finite_median(&all_rets);
    let eq_mean_5d = finite_mean(&all_rets_5d);
    let bench_day_rets: HashMap<NaiveDate, f64> = recent5_day_rets
        .into_iter()
        .filter_map(|(d, vals)| finite_mean(&vals).map(|m| (d, m)))
        .collect();
    if let Some(bm) = eq_mean {
        for snap in stock_snaps.values_mut() {
            snap.excess_ret = snap.daily_ret.map(|r| r - bm);
        }
    }

    // Major broad-market & style-compass index quotes
    let major_specs = [
        ("000001.SH", "上证指数"),
        ("000300.SH", "沪深300"),
        ("399006.SZ", "创业板指"),
        ("000688.SH", "科创50"),
        ("000852.SH", "中证1000"),
        ("399303.SZ", "国证2000"),
        ("000922.CSI", "中证红利"),
        ("000985.CSI", "中证全指"),
    ];
    let mut major_indices = Vec::new();
    let mut csi_all_ret = eq_mean;
    let mut csi300_ret = None;
    let mut gz2000_ret = None;
    let mut dividend_ret = None;
    for (code, name) in major_specs {
        if let Some(imap) = index_bars.get(code)
            && let Some(cur) = imap.get(&market_session_date)
            && let Some(c1) = cur.valid_close()
        {
            let dret = if t0_pos > 0 {
                imap.get(&open_days[t0_pos - 1])
                    .and_then(|p| p.valid_close())
                    .map(|c0| (c1 / c0) - 1.0)
            } else {
                None
            };
            if code == "000985.CSI" && dret.is_some() {
                csi_all_ret = dret;
            }
            if code == "000300.SH" {
                csi300_ret = dret;
            }
            if code == "399303.SZ" {
                gz2000_ret = dret;
            }
            if code == "000922.CSI" {
                dividend_ret = dret;
            }
            major_indices.push(MajorIndexQuote {
                code: code.into(),
                name: name.into(),
                close: round6(c1),
                daily_ret: round_opt(dret),
                amount_billion_cny: if cur.amount.is_finite() && cur.amount > 0.0 {
                    Some(round6(cur.amount / 1e8))
                } else {
                    None
                },
            });
        }
    }

    // Evaluate yesterday's lightweight PIT stage before `securities` is moved into `EntityIndex`.
    let previous_stage_opt = (t0_pos >= 2)
        .then(|| eval_historical_stage_at(t0_pos - 1, open_days, &securities, bars_by_sec))
        .flatten();

    let market_pulse = MarketPulse {
        traded_stocks: stock_snaps.len(),
        up_count,
        down_count,
        flat_count,
        limit_up_approx_count,
        limit_down_approx_count,
        strong_5pct_count,
        weak_5pct_count,
        equal_weight_mean_ret: round_opt(eq_mean),
        median_ret: round_opt(med_ret),
        total_amount_billion_cny: round6(total_amount_cny / 1e8),
        major_indices,
    };

    // 2. Build Shenwan 31 official industry board definitions & keyword indices.
    let mut sw_boards = Vec::new();
    let mut sw_kw_map: HashMap<String, Vec<String>> = HashMap::new();
    for (idx_code, ind_name, kws) in official_sw_industry_specs() {
        let members: Vec<ConceptMemberInfo> = securities
            .iter()
            .filter(|m| m.industry == ind_name)
            .map(|m| ConceptMemberInfo {
                code: m.code.clone(),
                name: m.name.clone(),
                is_core: false,
                weight: 1,
                assoc_desc: format!("申万一级行业: {ind_name}"),
            })
            .collect();
        if !members.is_empty() {
            sw_kw_map.insert(
                idx_code.to_string(),
                kws.iter().map(|s| (*s).to_string()).collect(),
            );
            sw_boards.push(ConceptBoardDef {
                board_code: idx_code.into(),
                board_name: ind_name.into(),
                track: SectorTrack::SwIndustry,
                members,
                official_index_code: Some(idx_code.into()),
            });
        }
    }

    let cls_index = BoardKeywordIndex::build(cls_boards, None);
    // Map each stock -> its CLS concept memberships `(b_idx, is_core, member_count)` for O(1) lookup
    // during Tier-1 news co-occurrence scanning and Tier-2 peer-resonance dynamic theme attribution.
    let mut stock_cls_memberships: HashMap<String, Vec<(usize, bool, usize)>> = HashMap::new();
    for (b_idx, b) in cls_index.boards.iter().enumerate() {
        let mcnt = b.members.len();
        for m in &b.members {
            stock_cls_memberships
                .entry(m.code.clone())
                .or_default()
                .push((b_idx, m.is_core, mcnt));
        }
    }
    let cls_code_to_idx: HashMap<String, usize> = cls_index
        .boards
        .iter()
        .enumerate()
        .map(|(i, b)| (b.board_code.clone(), i))
        .collect();
    let sw_index = BoardKeywordIndex::build(sw_boards, Some(&sw_kw_map));
    let entity_index = EntityIndex::build(securities);

    // 3. Scan strictly PIT news (`prev_close_start <= published_at <= as_of`), split daytime vs evening!
    let mut cls_news_map: HashMap<usize, Vec<BoardNewsItem>> = HashMap::new();
    let mut sw_news_map: HashMap<usize, Vec<BoardNewsItem>> = HashMap::new();
    // (board_code, security_id) -> (best_relevance_score, matched_news_title)
    let mut stock_relevance_map: HashMap<(String, String), (f64, String)> = HashMap::new();
    // Tier-1 Dynamic Attribution: (security_id, board_code) -> (co_occurrence_score, best_title)
    let mut stock_board_news_co: HashMap<(String, String), (f64, String)> = HashMap::new();
    let mut stock_news_titles_today: HashMap<String, Vec<String>> = HashMap::new();
    let mut stock_news_titles_recent: HashMap<String, Vec<String>> = HashMap::new();
    let mut mentioned_stocks_today: BTreeSet<String> = BTreeSet::new();
    let mut daytime_news_total = 0usize;
    let mut evening_news_total = 0usize;
    let mut total_news_scanned = 0usize;

    for art in articles {
        if art.published_at < darkline_news_start || art.published_at > as_of {
            continue;
        }
        if art.published_at < prev_close_start {
            // Prior 2-session dark-line co-mention memory only; never alters today's news counts or heat.
            let title_trim: String = art.title.trim().chars().take(160).collect();
            if is_recap_or_digest_title(&title_trim) {
                continue;
            }
            let content_trim: String = art.content.trim().chars().take(320).collect();
            let level_norm = normalize_news_level(&art.level);
            let cat_quality =
                classify_news_catalyst_quality(&title_trim, &content_trim, level_norm);
            if cat_quality == "risk" {
                continue;
            }
            let combined_sec = format!(
                "{}\n{}",
                art.title,
                art.content.chars().take(600).collect::<String>()
            );
            for (si, _) in entity_index.match_text(&combined_sec, market_session_date) {
                let code = &entity_index.meta(si).code;
                let list = stock_news_titles_recent.entry(code.clone()).or_default();
                if list.len() < 4 && !list.contains(&title_trim) {
                    list.push(title_trim.clone());
                }
            }
            continue;
        }
        total_news_scanned += 1;
        let is_evening = art.published_at >= market_close_cutoff;
        if is_evening {
            evening_news_total += 1;
        } else {
            daytime_news_total += 1;
        }
        let phase = if is_evening {
            "evening_after_close"
        } else {
            "daytime_catalyst"
        };
        let level_norm = normalize_news_level(&art.level);
        let is_b = matches!(level_norm, "A" | "B");
        let scan_text = if is_b {
            format!(
                "{}\n{}",
                art.title,
                art.content.chars().take(280).collect::<String>()
            )
        } else {
            art.title.clone()
        };
        let pub_sh = art
            .published_at
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let combined_sec = format!(
            "{}\n{}",
            art.title,
            art.content.chars().take(600).collect::<String>()
        );
        let sec_hits_pairs: Vec<(String, String)> = entity_index
            .match_text(&combined_sec, market_session_date)
            .into_iter()
            .map(|(si, _)| {
                let m = entity_index.meta(si);
                mentioned_stocks_today.insert(m.code.clone());
                (m.code.clone(), m.name.clone())
            })
            .collect();
        let sec_hits: Vec<String> = sec_hits_pairs
            .iter()
            .take(6)
            .map(|(code, name)| format!("{name}({code})"))
            .collect();

        let title_trim: String = art.title.trim().chars().take(160).collect();
        let content_trim: String = art.content.trim().chars().take(320).collect();
        let cat_quality = classify_news_catalyst_quality(&title_trim, &content_trim, level_norm);
        let signal = enrichments
            .get(&art.public_id)
            .and_then(|e| e.signal.clone())
            .unwrap_or_else(|| {
                classify_news_signal(&title_trim, &content_trim, level_norm, &art.source)
            });

        // Single/dual-stock notices that explicitly cite the market's speculation label
        // (e.g. `针对市场关注公司为“DeepSeek概念股”的情况`) keep their original `cat_quality`
        // for catalyst scoring, while preserving the theme mention snippet strictly for dark-line clustering.
        if !sec_hits_pairs.is_empty()
            && sec_hits_pairs.len() <= 2
            && !is_recap_or_digest_title(&title_trim)
            && (content_trim.contains("概念股")
                || (cat_quality == "risk" && title_trim.contains("概念")))
        {
            let clue_text = format!("{title_trim} {content_trim}");
            for (code, _) in &sec_hits_pairs {
                let list = stock_news_titles_today.entry(code.clone()).or_default();
                if list.len() < 4 && !list.contains(&clue_text) {
                    list.push(clue_text.clone());
                }
            }
        }

        // Record Tier-1 direct news co-occurrence (`stock + member_board` in title or <=24 chars apart).
        // Excludes risk/denial notices so denial announcements don't forge positive theme links.
        if !sec_hits_pairs.is_empty() && cat_quality != "risk" {
            if !is_recap_or_digest_title(&title_trim) {
                for (code, _) in &sec_hits_pairs {
                    let list = stock_news_titles_today.entry(code.clone()).or_default();
                    if list.len() < 4 && !list.contains(&title_trim) {
                        list.push(title_trim.clone());
                    }
                }
            }
            let cls_hits_full = cls_index.match_text(&combined_sec);
            if !cls_hits_full.is_empty() {
                for (code, name) in &sec_hits_pairs {
                    let Some(mems) = stock_cls_memberships.get(code) else {
                        continue;
                    };
                    for (b_idx, kw) in &cls_hits_full {
                        if !mems.iter().any(|(idx, _, _)| idx == b_idx) {
                            continue;
                        }
                        let b_def = &cls_index.boards[*b_idx];
                        let in_title = title_trim.contains(name.as_str())
                            && (title_trim.contains(kw.as_str())
                                || title_trim.contains(b_def.board_name.as_str()));
                        let delta = if in_title {
                            3.0
                        } else {
                            let d_kw = min_char_distance(&combined_sec, name, kw);
                            let d_bn = min_char_distance(&combined_sec, name, &b_def.board_name);
                            let min_d = match (d_kw, d_bn) {
                                (Some(a), Some(b)) => Some(a.min(b)),
                                (Some(a), None) => Some(a),
                                (None, Some(b)) => Some(b),
                                (None, None) => None,
                            };
                            if min_d.is_some_and(|d| d <= 24) {
                                1.8
                            } else {
                                0.0
                            }
                        };
                        if delta > 0.0 {
                            let key = (code.clone(), b_def.board_code.clone());
                            let entry = stock_board_news_co
                                .entry(key)
                                .or_insert_with(|| (0.0, title_trim.clone()));
                            entry.0 += delta;
                            if in_title {
                                entry.1 = title_trim.clone();
                            }
                        }
                    }
                }
            }
        }

        let cls_hits = cls_index.match_text(&scan_text);
        let mut exact_cls_boards = BTreeSet::new();
        let mut pending_cls_items: Vec<(usize, String, &'static str, Option<f64>, f64)> =
            Vec::new();
        if !cls_hits.is_empty() && cls_hits.len() <= 6 {
            for (b_idx, kw) in cls_hits {
                if exact_cls_boards.insert(b_idx) {
                    pending_cls_items.push((b_idx, kw, "exact_rule", None, 1.0));
                }
            }
        }
        // Merge pre-computed async CDC RAG semantic enrichments (0ms sync RAG overhead!).
        if let Some(enr) = enrichments.get(&art.public_id) {
            for tl in &enr.theme_links {
                if tl.match_method != MatchMethod::RagHybridRerank {
                    continue;
                }
                if let Some(&b_idx) = cls_code_to_idx.get(&tl.board_code)
                    && exact_cls_boards.insert(b_idx)
                {
                    let conf = 0.6 + 0.4 * tl.relevance_score.unwrap_or(0.5).clamp(0.0, 1.0);
                    pending_cls_items.push((
                        b_idx,
                        tl.matched_evidence.clone(),
                        "rag_hybrid_rerank",
                        round_opt(tl.relevance_score),
                        conf,
                    ));
                }
            }
            for sl in &enr.stock_links {
                if let Some(score) = sl.relevance_score.filter(|s| s.is_finite()) {
                    let key = (sl.board_code.clone(), sl.security_id.clone());
                    let replace = stock_relevance_map
                        .get(&key)
                        .is_none_or(|(prev, _)| score > *prev);
                    if replace {
                        stock_relevance_map.insert(key, (round6(score), title_trim.clone()));
                    }
                }
            }
        }
        let cls_hit_count = pending_cls_items.len().max(1);
        for (b_idx, kw, method, match_score, match_conf) in pending_cls_items {
            let eff_w = effective_board_news_weight(signal.base_weight, match_conf, cls_hit_count);
            cls_news_map.entry(b_idx).or_default().push(BoardNewsItem {
                public_id: art.public_id.clone(),
                published_at: art.published_at,
                published_at_shanghai: pub_sh.clone(),
                session_phase: phase.into(),
                level: level_norm.into(),
                primary_topic: art.primary_topic.clone(),
                matched_keyword: kw,
                title: title_trim.clone(),
                content_excerpt: content_trim.clone(),
                mentioned_stocks: sec_hits.clone(),
                match_method: Some(method.into()),
                match_score,
                catalyst_quality: Some(cat_quality.into()),
                authority_tier: Some(signal.authority_tier),
                horizon: Some(signal.horizon),
                novelty: Some(signal.novelty),
                notice_flag: Some(signal.notice_flag),
                effective_weight: Some(eff_w),
                signal_reason: signal.reason.clone(),
            });
        }
        let sw_hits = sw_index.match_text(&scan_text);
        if !sw_hits.is_empty() && sw_hits.len() <= 5 {
            let sw_hit_count = sw_hits.len().max(1);
            let eff_w = effective_board_news_weight(signal.base_weight, 1.0, sw_hit_count);
            for (b_idx, kw) in sw_hits {
                sw_news_map.entry(b_idx).or_default().push(BoardNewsItem {
                    public_id: art.public_id.clone(),
                    published_at: art.published_at,
                    published_at_shanghai: pub_sh.clone(),
                    session_phase: phase.into(),
                    level: level_norm.into(),
                    primary_topic: art.primary_topic.clone(),
                    matched_keyword: kw,
                    title: title_trim.clone(),
                    content_excerpt: content_trim.clone(),
                    mentioned_stocks: sec_hits.clone(),
                    match_method: Some("exact_rule".into()),
                    match_score: None,
                    catalyst_quality: Some(cat_quality.into()),
                    authority_tier: Some(signal.authority_tier),
                    horizon: Some(signal.horizon),
                    novelty: Some(signal.novelty),
                    notice_flag: Some(signal.notice_flag),
                    effective_weight: Some(eff_w),
                    signal_reason: signal.reason.clone(),
                });
            }
        }
    }

    // 3b. Cross-day structural policy backing from historical `news_enrichment` records strictly
    //     `< prev_close_start` (up to `POLICY_BACKING_LOOKBACK_DAYS` trading sessions back,
    //     half-life = 5 trading days) so T1/T2 long-term plans do not vanish overnight.
    let policy_backing_by_board: HashMap<String, (f64, String, AuthorityTier)> = {
        let mut weights_by_board: HashMap<String, Vec<f64>> = HashMap::new();
        // Best backing badge per board: prioritize higher tier, then fresher trading-day distance.
        let mut best_badge_by_board: HashMap<String, (AuthorityTier, usize)> = HashMap::new();
        for rec in enrichments.values() {
            if rec.published_at >= prev_close_start || rec.theme_links.is_empty() {
                continue;
            }
            let Some(days_ago) =
                trading_days_since_publication(rec.published_at, open_days, t0_pos)
            else {
                continue;
            };
            let sig = rec
                .signal
                .clone()
                .unwrap_or_else(|| classify_news_signal(&rec.title, "", &rec.level, &rec.source));
            if !sig.authority_tier.is_policy_backing_eligible() || !sig.horizon.is_structural() {
                continue;
            }
            let hit_boards = rec.theme_links.len().max(1);
            for tl in &rec.theme_links {
                let conf = match tl.match_method {
                    MatchMethod::ExactRule => 1.0,
                    MatchMethod::RagHybridRerank => {
                        0.6 + 0.4 * tl.relevance_score.unwrap_or(0.5).clamp(0.0, 1.0)
                    }
                };
                let ew = effective_board_news_weight(sig.base_weight, conf, hit_boards);
                let decayed = policy_backing_decayed_weight(ew, days_ago);
                if decayed > 0.0 {
                    weights_by_board
                        .entry(tl.board_code.clone())
                        .or_default()
                        .push(decayed);
                    let replace = best_badge_by_board.get(&tl.board_code).is_none_or(
                        |&(prev_tier, prev_days)| {
                            sig.authority_tier > prev_tier
                                || (sig.authority_tier == prev_tier && days_ago < prev_days)
                        },
                    );
                    if replace {
                        best_badge_by_board
                            .insert(tl.board_code.clone(), (sig.authority_tier, days_ago));
                    }
                }
            }
        }
        let mut out = HashMap::with_capacity(weights_by_board.len());
        for (bc, ws) in weights_by_board {
            let score = diminishing_weighted_sum(&ws);
            if score > 0.0
                && let Some(&(tier, days_ago)) = best_badge_by_board.get(&bc)
            {
                let label = format!("{}·D+{days_ago}", tier.short_label());
                out.insert(bc, (score, label, tier));
            }
        }
        out
    };

    // 4. Score & build complete linkage snapshots for every board in both tracks.
    let build_board_snaps = |b_index: &BoardKeywordIndex,
                             news_map: &HashMap<usize, Vec<BoardNewsItem>>,
                             bench_ret: Option<f64>|
     -> Vec<BoardLinkageSnapshot> {
        let mut out = Vec::with_capacity(b_index.boards.len());
        let mut raw_heat = Vec::with_capacity(b_index.boards.len());
        for (b_idx, b) in b_index.boards.iter().enumerate() {
            let mut active_mems: Vec<(&ConceptMemberInfo, &StockSnapshot)> = Vec::new();
            let mut sum_ret = 0.0;
            let mut cnt_ret = 0usize;
            let mut sum_3d = 0.0;
            let mut cnt_3d = 0usize;
            let mut sum_5d = 0.0;
            let mut cnt_5d = 0usize;
            let mut sum_20d = 0.0;
            let mut cnt_20d = 0usize;
            let mut above_ma20_n = 0usize;
            let mut ma20_obs_n = 0usize;
            let mut up_n = 0usize;
            let mut lu_n = 0usize;
            let mut lu_non_st_n = 0usize;
            let mut one_word_lu_n = 0usize;
            let mut cont_lu_non_st_n = 0usize;
            let mut max_streak_in_board = 0usize;
            let mut lu_amts_yi: Vec<f64> = Vec::new();
            let mut traded_lu_amts_yi: Vec<f64> = Vec::new();
            let mut broken_lu_n = 0usize;
            let mut s3_n = 0usize;
            let mut s5_n = 0usize;
            let mut amt_sum = 0.0;
            let mut active_big_cap_count = 0usize;
            let mut late_raid_lu_n = 0usize;
            let mut minute_obs_lu_n = 0usize;
            let mut high_20d_amt = 0.0;
            let mut high_20d_obs_amt = 0.0;
            let mut high_pos_sup_amt = 0.0;
            let mut fade_amt = 0.0;
            let mut big_loss_amt = 0.0;

            for m in &b.members {
                let Some(st) = stock_snaps.get(&m.code) else {
                    continue;
                };
                amt_sum += st.amount_cny;
                if let Some(r) = st.daily_ret {
                    sum_ret += r;
                    cnt_ret += 1;
                    if r > 0.0001 {
                        up_n += 1;
                    }
                    if r >= 0.03 {
                        s3_n += 1;
                    }
                    if r >= 0.05 {
                        s5_n += 1;
                    }
                }
                if st.is_limit_up {
                    lu_n += 1;
                    if !st.is_st {
                        lu_non_st_n += 1;
                        lu_amts_yi.push(st.amount_cny / 1e8);
                        if st.is_one_word_lu {
                            one_word_lu_n += 1;
                        } else {
                            traded_lu_amts_yi.push(st.amount_cny / 1e8);
                            if let Some(ms) = st.microstructure.as_ref() {
                                minute_obs_lu_n += 1;
                                if ms.seal_quality.as_deref() == Some("late_raid")
                                    || ms.late_session_amt_ratio.is_some_and(|r| r >= 0.30)
                                {
                                    late_raid_lu_n += 1;
                                }
                            }
                        }
                        if st.streak_days >= 2 {
                            cont_lu_non_st_n += 1;
                        }
                        if st.streak_days > max_streak_in_board {
                            max_streak_in_board = st.streak_days;
                        }
                    }
                } else if !st.is_st && st.touched_limit_up_broken {
                    broken_lu_n += 1;
                }
                let is_real_big_cap = match st.float_cap_yi {
                    Some(fc) => fc >= 120.0 && st.amount_cny >= 1_500_000_000.0,
                    None => st.amount_cny >= 2_000_000_000.0,
                };
                if is_real_big_cap
                    && (st.daily_ret.is_some_and(|r| r > -0.02)
                        || st.close_pos.is_some_and(|p| p >= 0.50))
                {
                    active_big_cap_count += 1;
                }
                if let Some(is_h20) = st.is_20d_high {
                    high_20d_obs_amt += st.amount_cny;
                    if is_h20 {
                        high_20d_amt += st.amount_cny;
                    }
                }
                if let Some(ab) = st.above_ma20 {
                    ma20_obs_n += 1;
                    if ab {
                        above_ma20_n += 1;
                    }
                }
                if st.ret_5d.is_some_and(|r5| r5 >= 0.10)
                    && st.amount_ratio_20d.is_some_and(|ar| ar >= 1.2)
                    && (st.close_pos.is_some_and(|p| p >= 0.45)
                        || st.daily_ret.is_some_and(|r| r >= -0.03))
                {
                    high_pos_sup_amt += st.amount_cny;
                }
                if st.is_fade_stock {
                    fade_amt += st.amount_cny;
                }
                if st.is_big_loss {
                    big_loss_amt += st.amount_cny;
                }
                if let Some(r3) = st.ret_3d {
                    sum_3d += r3;
                    cnt_3d += 1;
                }
                if let Some(r5) = st.ret_5d {
                    sum_5d += r5;
                    cnt_5d += 1;
                }
                if let Some(r20) = st.ret_20d {
                    sum_20d += r20;
                    cnt_20d += 1;
                }
                active_mems.push((m, st));
            }
            if active_mems.len() < 3 {
                continue;
            }

            // Capped turnover-weighted board metrics: tighten single-stock weight cap to 18%
            // on >=8-member boards (25% on 6..8) so 1-2 hot stocks cannot hijack a broadly red board.
            let cap_w = if active_mems.len() >= 8 && amt_sum > 0.0 {
                0.18 * amt_sum
            } else if active_mems.len() >= 6 && amt_sum > 0.0 {
                0.25 * amt_sum
            } else {
                f64::INFINITY
            };
            let mut w_ret_num = 0.0;
            let mut w_ret_den = 0.0;
            let mut w_5d_num = 0.0;
            let mut w_5d_den = 0.0;
            let mut w_cpos_num = 0.0;
            let mut w_cpos_den = 0.0;
            for (_, st) in &active_mems {
                if st.amount_cny <= 0.0 {
                    continue;
                }
                let w = st.amount_cny.min(cap_w);
                if let Some(r) = st.daily_ret {
                    w_ret_num += w * r;
                    w_ret_den += w;
                }
                if let Some(r5) = st.ret_5d {
                    w_5d_num += w * r5;
                    w_5d_den += w;
                }
                if let Some(cp) = st.close_pos {
                    w_cpos_num += w * cp;
                    w_cpos_den += w;
                }
            }
            let weighted_board_ret = if w_ret_den > 0.0 {
                Some(w_ret_num / w_ret_den)
            } else {
                None
            };
            let weighted_ret_5d = if w_5d_den > 0.0 {
                Some(w_5d_num / w_5d_den)
            } else {
                None
            };
            let core_close_pos = if w_cpos_den > 0.0 {
                Some((w_cpos_num / w_cpos_den).clamp(0.0, 1.0))
            } else {
                None
            };

            // Use official index return & amount ratio if available (SW 31 industries), else constituent mean.
            let mut board_ret = if cnt_ret > 0 {
                Some(sum_ret / (cnt_ret as f64))
            } else {
                None
            };
            let mut pre_ret_3d = if cnt_3d > 0 {
                Some(sum_3d / (cnt_3d as f64))
            } else {
                None
            };
            let mut pre_ret_5d = if cnt_5d > 0 {
                Some(sum_5d / (cnt_5d as f64))
            } else {
                None
            };
            let mut board_amt_ratio = None;
            let mut amount_ratio_3d_avg = None;

            if let Some(idx_code) = b.official_index_code.as_deref()
                && let Some(imap) = index_bars.get(idx_code)
                && let Some(cur) = imap.get(&market_session_date)
                && let Some(c1) = cur.valid_close()
            {
                if t0_pos > 0
                    && let Some(c0) = imap
                        .get(&open_days[t0_pos - 1])
                        .and_then(|p| p.valid_close())
                {
                    board_ret = Some((c1 / c0) - 1.0);
                }
                if t0_pos >= 3
                    && let Some(c3) = imap
                        .get(&open_days[t0_pos - 3])
                        .and_then(|p| p.valid_close())
                {
                    pre_ret_3d = Some((c1 / c3) - 1.0);
                }
                if t0_pos >= 5
                    && let Some(c5) = imap
                        .get(&open_days[t0_pos - 5])
                        .and_then(|p| p.valid_close())
                {
                    pre_ret_5d = Some((c1 / c5) - 1.0);
                }
                let start = t0_pos.saturating_sub(20);
                let hist: Vec<f64> = open_days[start..t0_pos]
                    .iter()
                    .filter_map(|d| {
                        imap.get(d)
                            .map(|x| x.amount)
                            .filter(|&a| a.is_finite() && a > 0.0)
                    })
                    .collect();
                if hist.len() >= 10
                    && cur.amount.is_finite()
                    && cur.amount > 0.0
                    && let Some(med) = finite_median(&hist)
                    && med > 0.0
                {
                    board_amt_ratio = Some(cur.amount / med);
                    let mut r3 = vec![cur.amount / med];
                    for &prev_a in hist.iter().rev().take(2) {
                        r3.push(prev_a / med);
                    }
                    amount_ratio_3d_avg = finite_mean(&r3);
                }
            } else {
                // Compute 20d constituent total amount ratio & 3d sustained volume ratio for CLS concepts.
                let start = t0_pos.saturating_sub(20);
                let mut hist_totals = Vec::with_capacity(20);
                for &d in &open_days[start..t0_pos] {
                    let mut day_sum = 0.0;
                    for m in &b.members {
                        if let Some(bar) = bars_by_sec.get(&m.code).and_then(|mp| mp.get(&d))
                            && bar.is_traded()
                            && bar.amount.is_finite()
                            && bar.amount > 0.0
                        {
                            day_sum += bar.amount;
                        }
                    }
                    if day_sum > 0.0 {
                        hist_totals.push(day_sum);
                    }
                }
                if hist_totals.len() >= 10
                    && amt_sum > 0.0
                    && let Some(med) = finite_median(&hist_totals)
                    && med > 0.0
                {
                    board_amt_ratio = Some(amt_sum / med);
                    let mut r3 = vec![amt_sum / med];
                    for &prev_a in hist_totals.iter().rev().take(2) {
                        r3.push(prev_a / med);
                    }
                    amount_ratio_3d_avg = finite_mean(&r3);
                }
            }

            // Down-market resilience alpha over recent 5 sessions (`bench_ret < -0.2%`).
            let mut down_alphas = Vec::new();
            for pos in recent5_start..=t0_pos {
                let d = open_days[pos];
                let Some(&bm_d) = bench_day_rets.get(&d) else {
                    continue;
                };
                if bm_d >= -0.002 || pos == 0 {
                    continue;
                }
                let prev_d = open_days[pos - 1];
                let mut day_rows: Vec<(f64, f64)> = Vec::new();
                let mut day_amt = 0.0;
                for m in &b.members {
                    if let Some(mp) = bars_by_sec.get(&m.code)
                        && let Some(b_now) = mp.get(&d).filter(|x| x.is_traded())
                        && let Some(c_now) = b_now.adj_close()
                        && let Some(c_prev) = mp.get(&prev_d).and_then(|x| x.adj_close())
                        && b_now.amount.is_finite()
                        && b_now.amount > 0.0
                    {
                        let r = (c_now / c_prev) - 1.0;
                        if r.is_finite() && r > -0.5 && r < 2.0 {
                            day_amt += b_now.amount;
                            day_rows.push((b_now.amount, r));
                        }
                    }
                }
                if day_rows.len() >= 3 && day_amt > 0.0 {
                    let cap_d = if day_rows.len() >= 6 {
                        0.25 * day_amt
                    } else {
                        f64::INFINITY
                    };
                    let mut num = 0.0;
                    let mut den = 0.0;
                    for (a, r) in day_rows {
                        let w = a.min(cap_d);
                        num += w * r;
                        den += w;
                    }
                    if den > 0.0 {
                        down_alphas.push((num / den) - bm_d);
                    }
                }
            }
            let down_day_alpha_5d = finite_mean(&down_alphas);

            let excess_ret = board_ret.zip(bench_ret).map(|(r, bm)| r - bm);
            let weighted_excess_ret = weighted_board_ret.zip(bench_ret).map(|(r, bm)| r - bm);
            let excess_ret_5d = weighted_ret_5d
                .or(pre_ret_5d)
                .zip(eq_mean_5d)
                .map(|(r5, bm5)| r5 - bm5);
            let market_amount_share = if total_amount_cny > 0.0 {
                (amt_sum / total_amount_cny).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let high_20d_amt_ratio = if high_20d_obs_amt > 0.0 {
                Some((high_20d_amt / high_20d_obs_amt).clamp(0.0, 1.0))
            } else {
                None
            };
            let high_pos_support_ratio = if cnt_5d * 2 >= active_mems.len() && amt_sum > 0.0 {
                Some((high_pos_sup_amt / amt_sum).clamp(0.0, 1.0))
            } else {
                None
            };
            let big_loss_amt_ratio = if amt_sum > 0.0 {
                (big_loss_amt / amt_sum).clamp(0.0, 1.0)
            } else {
                0.0
            };

            let mut r5_vals: Vec<f64> =
                active_mems.iter().filter_map(|(_, st)| st.ret_5d).collect();
            r5_vals.sort_by(|a, c| c.total_cmp(a));
            let top3_ret_5d = finite_mean(&r5_vals[..r5_vals.len().min(3)]);
            let limit_up_strength = (lu_n as f64) + 0.25 * (s5_n as f64);
            let streak_strength = if max_streak_in_board >= 2 {
                ((max_streak_in_board - 1) as f64) * 1.5 + (cont_lu_non_st_n as f64) * 0.75
            } else {
                0.0
            };

            let up_ratio = if cnt_ret > 0 {
                Some((up_n as f64) / (cnt_ret as f64))
            } else {
                None
            };
            let breadth_raw = if cnt_ret > 0 {
                let u = (up_n as f64) / (cnt_ret as f64);
                let s3 = (s3_n as f64) / (cnt_ret as f64);
                Some(0.65 * u + 0.35 * s3)
            } else {
                None
            };

            let mut news_list = news_map.get(&b_idx).cloned().unwrap_or_default();
            let daytime_news_count = news_list
                .iter()
                .filter(|n| n.session_phase == "daytime_catalyst")
                .count();
            let daytime_b_count = news_list
                .iter()
                .filter(|n| {
                    n.session_phase == "daytime_catalyst" && matches!(n.level.as_str(), "A" | "B")
                })
                .count();
            let evening_news_count = news_list
                .iter()
                .filter(|n| n.session_phase == "evening_after_close")
                .count();
            let evening_b_count = news_list
                .iter()
                .filter(|n| {
                    n.session_phase == "evening_after_close"
                        && matches!(n.level.as_str(), "A" | "B")
                })
                .count();
            let item_weight = |n: &BoardNewsItem| -> f64 {
                n.effective_weight.unwrap_or_else(|| {
                    n.authority_tier.map(AuthorityTier::weight).unwrap_or(
                        if matches!(n.level.as_str(), "A" | "B") {
                            1.8
                        } else {
                            0.5
                        },
                    )
                })
            };
            let daytime_weights: Vec<f64> = news_list
                .iter()
                .filter(|n| n.session_phase == "daytime_catalyst")
                .map(item_weight)
                .collect();
            let evening_weights: Vec<f64> = news_list
                .iter()
                .filter(|n| n.session_phase == "evening_after_close")
                .map(item_weight)
                .collect();
            let all_weights: Vec<f64> = news_list.iter().map(item_weight).collect();
            let daytime_catalyst_weight = diminishing_weighted_sum(&daytime_weights);
            let evening_catalyst_weight = diminishing_weighted_sum(&evening_weights);
            let instant_catalyst = diminishing_weighted_sum(&all_weights);

            let (policy_backing_score, policy_backing_label, policy_backing_tier) =
                match policy_backing_by_board.get(&b.board_code) {
                    Some((sc, lbl, tier)) => (*sc, Some(lbl.clone()), Some(*tier)),
                    None => (0.0, None, None),
                };
            // Pure upward authority weighting (all baselines positive) + cross-day structural policy backing.
            // Feeds into the 10% `catalyst_score` slot (90% market-driven heat split remains unchanged).
            let catalyst_raw = round6(instant_catalyst + 0.35 * policy_backing_score);

            let clarification_count = news_list
                .iter()
                .filter(|n| n.notice_flag == Some(NoticeFlag::Clarification))
                .count();
            let notice_risk_count = news_list
                .iter()
                .filter(|n| {
                    matches!(
                        n.notice_flag,
                        Some(NoticeFlag::RegulatoryRisk | NoticeFlag::ExternalHeadwind)
                    )
                })
                .count();
            let top_authority_tier = news_list
                .iter()
                .filter_map(|n| n.authority_tier)
                .filter(|t| *t != AuthorityTier::Digest)
                .max()
                .or(policy_backing_tier)
                .or_else(|| news_list.iter().filter_map(|n| n.authority_tier).max());

            // Sort latest news: non-digest before omnibus digests, evening before daytime,
            // higher authority tier first (T1 > T2 > T3 > T4 > Digest), then effective weight,
            // then raw level (A > B > C), then latest published_at.
            let level_rank = |lvl: &str| match lvl {
                "A" => 0u8,
                "B" => 1,
                _ => 2,
            };
            news_list.sort_by(|a, b| {
                let da = usize::from(
                    a.authority_tier == Some(AuthorityTier::Digest)
                        || is_recap_or_digest_title(&a.title),
                );
                let db = usize::from(
                    b.authority_tier == Some(AuthorityTier::Digest)
                        || is_recap_or_digest_title(&b.title),
                );
                let pa = usize::from(a.session_phase != "evening_after_close");
                let pb = usize::from(b.session_phase != "evening_after_close");
                let ta = a.authority_tier.unwrap_or(AuthorityTier::T4);
                let tb = b.authority_tier.unwrap_or(AuthorityTier::T4);
                da.cmp(&db)
                    .then_with(|| pa.cmp(&pb))
                    .then_with(|| tb.cmp(&ta))
                    .then_with(|| item_weight(b).total_cmp(&item_weight(a)))
                    .then_with(|| level_rank(&a.level).cmp(&level_rank(&b.level)))
                    .then_with(|| b.published_at.cmp(&a.published_at))
            });
            news_list.truncate(10);

            // Rank stocks inside this board by Hot-Money Echelon priority (P0-2 + P1-1):
            //   Tier 0: Non-ST continuous limit-ups (streak DESC -> earliest seal -> amount DESC)
            //   Tier 1: Non-ST 20cm/30cm limit-ups (earliest seal -> daily_ret DESC -> amount DESC)
            //   Tier 2: Non-ST 10cm first-board limit-ups (earliest seal -> amount DESC)
            //   Tier 3: Non-limit-up or ST stocks (daily_ret DESC -> amount DESC)
            let echelon_tier = |st: &StockSnapshot| -> u8 {
                if !st.is_st && st.is_limit_up {
                    if st.streak_days >= 2 {
                        0
                    } else if st.lim_th >= 0.19 {
                        1
                    } else {
                        2
                    }
                } else {
                    3
                }
            };
            fn seal_key(st: &StockSnapshot) -> &str {
                st.microstructure
                    .as_ref()
                    .and_then(|ms| ms.first_seal_time.as_deref())
                    .unwrap_or("99:99")
            }
            active_mems.sort_by(|a, b| {
                let ta = echelon_tier(a.1);
                let tb = echelon_tier(b.1);
                ta.cmp(&tb)
                    .then_with(|| {
                        if ta == 0 {
                            b.1.streak_days.cmp(&a.1.streak_days)
                        } else {
                            std::cmp::Ordering::Equal
                        }
                    })
                    .then_with(|| {
                        if ta <= 2 {
                            seal_key(a.1).cmp(seal_key(b.1))
                        } else {
                            std::cmp::Ordering::Equal
                        }
                    })
                    .then_with(|| {
                        if ta == 3 {
                            b.1.daily_ret
                                .unwrap_or(-99.0)
                                .total_cmp(&a.1.daily_ret.unwrap_or(-99.0))
                        } else {
                            std::cmp::Ordering::Equal
                        }
                    })
                    .then_with(|| b.1.amount_cny.total_cmp(&a.1.amount_cny))
                    .then_with(|| a.1.code.cmp(&b.1.code))
            });

            // Build chronological intraday ignition sequence (earliest sealed limit-ups in board).
            let ignition_leaders: Vec<String> = {
                let mut sealed_mems: Vec<(&str, &str, usize, f64)> = active_mems
                    .iter()
                    .filter(|(_, st)| !st.is_st && st.is_limit_up)
                    .filter_map(|(_, st)| {
                        let ft = st
                            .microstructure
                            .as_ref()
                            .and_then(|ms| ms.first_seal_time.as_deref())?;
                        Some((ft, st.name.as_str(), st.streak_days, st.amount_cny))
                    })
                    .collect();
                sealed_mems.sort_by(|a, b| a.0.cmp(b.0).then_with(|| b.3.total_cmp(&a.3)));
                sealed_mems
                    .into_iter()
                    .take(3)
                    .map(|(ft, name, st, _)| {
                        if st >= 2 {
                            format!("{name}({ft}·{st}板)")
                        } else {
                            format!("{name}({ft})")
                        }
                    })
                    .collect()
            };

            let max_one_word_streak: usize = active_mems
                .iter()
                .filter(|(_, st)| !st.is_st && st.is_one_word_lu)
                .map(|(_, st)| st.streak_days)
                .max()
                .unwrap_or(0);

            let to_rank_row = |rank: usize, m: &ConceptMemberInfo, st: &StockSnapshot| {
                let rel = stock_relevance_map.get(&(b.board_code.clone(), st.code.clone()));
                let anom_active = st.anomaly.status != "safe";
                let ms = st.microstructure.as_ref();
                let first_seal = ms.and_then(|x| x.first_seal_time.as_deref());
                let role_tag = classify_stock_role(
                    st.is_st,
                    st.streak_days,
                    max_streak_in_board,
                    st.is_limit_up,
                    st.lim_th,
                    st.daily_ret,
                    st.ret_5d,
                    st.float_cap_yi,
                    st.amount_cny / 1e8,
                    first_seal,
                )
                .map(str::to_string);
                let turnover_health = classify_turnover_health(
                    st.is_one_word_lu,
                    st.is_limit_up,
                    st.turnover_pct,
                    st.amount_vs_prev,
                )
                .map(str::to_string);
                let seal_quality = ms.and_then(|x| x.seal_quality.clone());
                let is_late_seal = seal_quality.as_deref() == Some("late_raid")
                    || first_seal.is_some_and(|t| t >= "14:15");
                let is_early_seal = first_seal.is_some_and(|t| t <= "10:00") && !is_late_seal;
                let is_safe_streak = st.streak_days >= 2
                    && !matches!(st.anomaly.status.as_str(), "imminent" | "triggered");
                // Only >=2-board one-word stocks establish true height-setting anchor guidance
                // (isolated 1-board announcement one-words do NOT anchor a sector).
                // Runner-up turnover carriers must be genuinely early-buyable (<=10:00) or >=2-board safe cores.
                let carrier_note = if !st.is_st && st.is_limit_up {
                    if max_one_word_streak >= 2 {
                        if st.is_one_word_lu {
                            if st.streak_days >= 3 {
                                Some("高位一字锚·防一致".to_string())
                            } else if st.streak_days >= 2 {
                                Some("2板一字锚·仅观望".to_string())
                            } else {
                                None
                            }
                        } else if !is_late_seal && (is_early_seal || is_safe_streak) {
                            Some("一字锚·次强换手".to_string())
                        } else {
                            None
                        }
                    } else if !st.is_one_word_lu && is_early_seal && is_safe_streak {
                        Some("早盘核心换手".to_string())
                    } else {
                        None
                    }
                } else {
                    None
                };
                BoardStockRankRow {
                    rank,
                    security_id: st.code.clone(),
                    security_name: st.name.clone(),
                    is_core: m.is_core,
                    close: st.close,
                    daily_ret: round_opt(st.daily_ret),
                    excess_ret: round_opt(st.excess_ret),
                    ret_3d: round_opt(st.ret_3d),
                    ret_5d: round_opt(st.ret_5d),
                    amount_billion_cny: round6(st.amount_cny / 1e8),
                    amount_ratio_20d: round_opt(st.amount_ratio_20d),
                    is_limit_up_approx: st.is_limit_up,
                    news_mentioned_today: mentioned_stocks_today.contains(&st.code),
                    assoc_desc: m.assoc_desc.clone(),
                    news_relevance_score: rel.map(|(s, _)| *s),
                    matched_news_title: rel.map(|(_, t)| t.clone()),
                    streak_days: (st.streak_days >= 2).then_some(st.streak_days),
                    is_one_word: st.is_one_word_lu,
                    touched_limit_up_broken: st.touched_limit_up_broken,
                    anomaly_10d_dev: anom_active.then_some(st.anomaly.dev_10d).flatten(),
                    anomaly_30d_dev: anom_active.then_some(st.anomaly.dev_30d).flatten(),
                    anomaly_next_headroom: anom_active
                        .then_some(st.anomaly.next_day_min_headroom)
                        .flatten(),
                    anomaly_status: anom_active.then(|| st.anomaly.status.clone()),
                    float_cap_yi: round_opt(st.float_cap_yi),
                    turnover_pct: round_opt(st.turnover_pct),
                    amount_vs_prev: round_opt(st.amount_vs_prev),
                    role_tag,
                    turnover_health,
                    first_seal_time: ms.and_then(|x| x.first_seal_time.clone()),
                    last_seal_time: ms.and_then(|x| x.last_seal_time.clone()),
                    open_board_count: ms.map(|x| x.open_board_count),
                    late_session_amt_ratio: ms.and_then(|x| x.late_session_amt_ratio),
                    intraday_rebound_amp: ms.and_then(|x| x.intraday_rebound_amp),
                    vwap_support_ratio: ms.and_then(|x| x.vwap_support_ratio),
                    underwater_time_ratio: ms.and_then(|x| x.underwater_time_ratio),
                    seal_quality,
                    carrier_note,
                    primary_theme: None,
                    primary_theme_code: None,
                    co_themes: Vec::new(),
                    theme_evidence: None,
                    theme_evidence_detail: None,
                }
            };
            // 5-way union candidate pool per board (prevents oversized intraday spikes or non-core
            // cross-theme mega-caps from hiding 5-day trend leaders, genuine sector core capacity,
            // low-position core volume ignitions, or RAG-matched stocks):
            //   1) Intraday echelon Top 12
            //   2) 5-day trend leaders Top 6 (`ret_5d`)
            //   3) High-turnover institutional cores Top 6 (`amount_cny`)
            //   4) Semantically business-relevant stocks Top 4 (`news_relevance_score`)
            //   5) Sector-core (`is_core`) capacity Top 4 + low-position volume-ignition Top 3
            let mut picked_indices: Vec<usize> = Vec::with_capacity(34);
            let mut seen_idx: BTreeSet<usize> = BTreeSet::new();
            let mut push_idx = |idx: usize| {
                if seen_idx.insert(idx) {
                    picked_indices.push(idx);
                }
            };
            for i in 0..active_mems.len().min(12) {
                push_idx(i);
            }
            // 2) 5-day trend leaders Top 6
            let mut by_5d: Vec<(usize, f64)> = active_mems
                .iter()
                .enumerate()
                .filter_map(|(i, (_, st))| st.ret_5d.map(|r| (i, r)))
                .collect();
            by_5d.sort_by(|a, c| c.1.total_cmp(&a.1));
            for (i, _) in by_5d.into_iter().take(6) {
                push_idx(i);
            }
            // 3) High-turnover institutional cores Top 6
            let mut by_amt: Vec<(usize, f64)> = active_mems
                .iter()
                .enumerate()
                .map(|(i, (_, st))| (i, st.amount_cny))
                .collect();
            by_amt.sort_by(|a, c| c.1.total_cmp(&a.1));
            for (i, _) in by_amt.into_iter().take(6) {
                push_idx(i);
            }
            // 4) Semantically business-relevant stocks Top 4
            let mut by_rel: Vec<(usize, f64)> = active_mems
                .iter()
                .enumerate()
                .filter_map(|(i, (_, st))| {
                    stock_relevance_map
                        .get(&(b.board_code.clone(), st.code.clone()))
                        .map(|(sc, _)| (i, *sc))
                })
                .collect();
            by_rel.sort_by(|a, c| c.1.total_cmp(&a.1));
            for (i, _) in by_rel.into_iter().take(4) {
                push_idx(i);
            }
            // 5a) Genuine sector-core (`is_core`) capacity leaders Top 4 not yet picked (prevents
            //     non-core cross-theme giants from crowding out core robotics/auto/chip bellwethers).
            let mut core_cap: Vec<(usize, f64)> = active_mems
                .iter()
                .enumerate()
                .filter(|(i, (m, st))| {
                    !seen_idx.contains(i)
                        && !st.is_st
                        && m.is_core
                        && st.amount_cny >= 3e8
                        && st.daily_ret.is_some_and(|r| r > -0.02)
                })
                .map(|(i, (_, st))| (i, st.amount_cny))
                .collect();
            core_cap.sort_by(|a, c| c.1.total_cmp(&a.1));
            for (i, _) in core_cap.into_iter().take(4) {
                if seen_idx.insert(i) {
                    picked_indices.push(i);
                }
            }
            // 5b) Sector-core low-position volume-ignition sleepers Top 3 not yet picked (once
            //     clearing the >=5亿 capacity floor, rank by actual ignition strength `daily_ret`
            //     rather than duplicating 5a's raw turnover sort).
            let mut core_ignite: Vec<(usize, bool, f64, f64)> = active_mems
                .iter()
                .enumerate()
                .filter_map(|(i, (m, st))| {
                    if seen_idx.contains(&i) || st.is_st || !m.is_core || st.amount_cny < 3e8 {
                        return None;
                    }
                    let dr = st.daily_ret?;
                    let r5 = st.ret_5d.unwrap_or(dr);
                    let vol_exp = st.amount_vs_prev.is_some_and(|v| v >= 1.25)
                        || st.amount_ratio_20d.is_some_and(|v| v >= 1.15);
                    if dr >= 0.015 && r5 <= 0.16 && vol_exp {
                        Some((i, st.amount_cny >= 5e8, dr, st.amount_cny))
                    } else {
                        None
                    }
                })
                .collect();
            core_ignite.sort_by(|a, c| {
                c.1.cmp(&a.1)
                    .then_with(|| c.2.total_cmp(&a.2))
                    .then_with(|| c.3.total_cmp(&a.3))
            });
            for (i, _, _, _) in core_ignite.into_iter().take(3) {
                if seen_idx.insert(i) {
                    picked_indices.push(i);
                }
            }
            // Keep canonical intraday rank order in JSON; frontend supports instant 5-mode sorting.
            picked_indices.sort_unstable();
            let top_stocks: Vec<BoardStockRankRow> = picked_indices
                .into_iter()
                .map(|i| {
                    let (m, st) = active_mems[i];
                    to_rank_row(i + 1, m, st)
                })
                .collect();
            let weak_stocks: Vec<BoardStockRankRow> = if active_mems.len() > 15 {
                let total_m = active_mems.len();
                active_mems
                    .iter()
                    .rev()
                    .take(3)
                    .enumerate()
                    .map(|(i, (m, st))| to_rank_row(total_m - i, m, st))
                    .collect()
            } else {
                Vec::new()
            };

            let bret = board_ret.unwrap_or(0.0);
            let ex = excess_ret.unwrap_or(0.0);
            let linkage_type = if bret >= 0.015 && daytime_news_count > 0 {
                "news_and_price_resonance"
            } else if bret >= 0.015 && daytime_news_count == 0 {
                "pure_capital_surge"
            } else if daytime_b_count > 0 && ex <= 0.003 {
                "news_without_price_lift"
            } else if evening_b_count > 0 || evening_news_count >= 2 {
                "evening_fermenting"
            } else if bret <= -0.015 {
                "fading_pullback"
            } else {
                "neutral"
            };

            // White-box One-Day-Trip / Intraday Fade / Non-Mainline Trap Detector
            let broken_board_rate = if lu_non_st_n + broken_lu_n > 0 {
                Some((broken_lu_n as f64) / ((lu_non_st_n + broken_lu_n) as f64))
            } else {
                None
            };
            let fade_amt_ratio = if amt_sum > 0.0 {
                (fade_amt / amt_sum).clamp(0.0, 1.0)
            } else {
                0.0
            };
            // Exclude one-word sealed limit-ups from microcap turnover median (low volume on a
            // pinned one-word lock reflects unmet buy queues, not lack of capital interest).
            let traded_lu_median_amt_yi = finite_median(&traded_lu_amts_yi);
            let limit_up_median_amt_yi =
                traded_lu_median_amt_yi.or_else(|| finite_median(&lu_amts_yi));
            let ret_20d_board = if cnt_20d > 0 {
                Some(sum_20d / (cnt_20d as f64))
            } else {
                None
            };
            let above_ma20_ratio = if ma20_obs_n > 0 {
                Some((above_ma20_n as f64) / (ma20_obs_n as f64))
            } else {
                None
            };
            let has_afternoon_surprise_news = news_list.iter().any(|n| {
                if n.session_phase != "daytime_catalyst" {
                    return false;
                }
                let sh = n.published_at.with_timezone(&chrono_tz::Asia::Shanghai);
                sh.date_naive() == market_session_date && (sh.hour() == 13 || sh.hour() == 14)
            });
            let soft_news_only = !news_list.is_empty()
                && daytime_b_count == 0
                && evening_b_count == 0
                && news_list
                    .iter()
                    .all(|n| n.catalyst_quality.as_deref() != Some("hard"));

            let mut trap_flags = Vec::new();
            if (broken_lu_n >= 2 && broken_board_rate.is_some_and(|r| r >= 0.50))
                || (broken_lu_n >= 1 && lu_non_st_n == 0)
            {
                trap_flags.push(TrapFlag {
                    code: "broken_leaders".into(),
                    label: "核心炸板".into(),
                    severity: "high".into(),
                    detail: format!(
                        "盘中触板{broken_lu_n}家但未封死（非ST封板{lu_non_st_n}家，炸板率{:.0}%），核心承接证伪",
                        broken_board_rate.unwrap_or(1.0) * 100.0
                    ),
                });
            }
            if core_close_pos.is_some_and(|cp| cp <= 0.48)
                && (fade_amt_ratio >= 0.25 || big_loss_amt_ratio >= 0.12)
            {
                let suffix = if has_afternoon_surprise_news {
                    "（叠加午后突发消息脉冲）"
                } else {
                    ""
                };
                trap_flags.push(TrapFlag {
                    code: "intraday_fade".into(),
                    label: "冲高回落".into(),
                    severity: "high".into(),
                    detail: format!(
                        "核心加权收盘位仅{:.0}%，冲高回落资金占比{:.0}%、大面占比{:.1}%{suffix}",
                        core_close_pos.unwrap_or(0.0) * 100.0,
                        fade_amt_ratio * 100.0,
                        big_loss_amt_ratio * 100.0
                    ),
                });
            }
            // Keep only empirically grounded, objective intraday/microstructure trap flags;
            // removed `front_run_dump` (misflagged normal 3d mainlines) and `bear_bounce`
            // (misflagged bottom-reversal first-wave mainlines).
            let board_amt_yi = amt_sum / 1e8;
            if active_big_cap_count == 0
                && ((traded_lu_amts_yi.len() >= 2
                    && traded_lu_median_amt_yi.is_some_and(|m| m < 3.0))
                    || (bret >= 0.015 && board_amt_yi < 80.0 && one_word_lu_n == 0))
            {
                trap_flags.push(TrapFlag {
                    code: "microcap_only".into(),
                    label: "微盘轮动".into(),
                    severity: "medium".into(),
                    detail: format!(
                        "缺少真实大容量领涨（流通≥120亿且成交≥15亿，或无流通数据时成交≥20亿），换手涨停中位成交额仅{}，大资金未明显切入",
                        traded_lu_median_amt_yi
                            .map(|v| format!("{v:.1}亿"))
                            .unwrap_or_else(|| format!("总成交{board_amt_yi:.0}亿"))
                    ),
                });
            }
            if soft_news_only && bret >= 0.005 {
                trap_flags.push(TrapFlag {
                    code: "soft_catalyst".into(),
                    label: "软催化".into(),
                    severity: "medium".into(),
                    detail: "匹配新闻以研报转述/互动易/异动快讯为主，缺乏硬事实催化".into(),
                });
            }
            if minute_obs_lu_n >= 1 && late_raid_lu_n * 2 >= minute_obs_lu_n {
                trap_flags.push(TrapFlag {
                    code: "late_raid_pulse".into(),
                    label: "尾盘偷袭".into(),
                    severity: "high".into(),
                    detail: format!(
                        "换手涨停中 {late_raid_lu_n}/{minute_obs_lu_n} 家在14:15后封板或尾盘放量偷袭，谨防量化套利次日低开"
                    ),
                });
            }
            let has_code = |c: &str| trap_flags.iter().any(|f| f.code == c);
            let high_cnt = trap_flags.iter().filter(|f| f.severity == "high").count();
            let med_cnt = trap_flags.iter().filter(|f| f.severity == "medium").count();
            // P0-5: Distinguish high-capacity mainline turnover divergence ("买在分歧")
            // using relative market turnover share (>=2.0%, regime-invariant across 2023-2026)
            // instead of a stale 150亿 absolute threshold.
            let is_core_mainline_divergence = market_amount_share >= 0.020
                && (max_streak_in_board >= 2 || lu_non_st_n >= 4)
                && !has_code("broken_leaders")
                && !has_code("microcap_only")
                && !has_code("late_raid_pulse")
                && has_code("intraday_fade")
                && core_close_pos.is_none_or(|cp| cp >= 0.35);
            let (trap_verdict, trap_label) = if is_core_mainline_divergence {
                ("healthy_divergence", "主线分歧·盯承接")
            } else if high_cnt >= 2 || (high_cnt >= 1 && med_cnt >= 1) {
                ("trap_warning", "脉冲证伪·防一日游")
            } else if high_cnt == 1 || med_cnt >= 2 {
                ("caution", "分歧预警")
            } else {
                ("clean", "承接稳健")
            };
            let high_streak_divergence = trap_verdict != "clean" && max_streak_in_board >= 3;
            let capacity_tier = if market_amount_share >= 0.020 {
                Some("core_mainline".to_string())
            } else if market_amount_share >= 0.010 {
                Some("mid_branch".to_string())
            } else {
                Some("micro_branch".to_string())
            };
            let trap = BoardTrapAnalysis {
                verdict: trap_verdict.into(),
                label: trap_label.into(),
                broken_limit_up_count: broken_lu_n,
                broken_board_rate: round_opt(broken_board_rate),
                fade_amt_ratio: round6(fade_amt_ratio),
                limit_up_median_amt_yi: round_opt(limit_up_median_amt_yi),
                ret_20d: round_opt(ret_20d_board),
                above_ma20_ratio: round_opt(above_ma20_ratio),
                has_afternoon_surprise_news,
                soft_news_only,
                one_word_limit_up_count: one_word_lu_n,
                max_streak_in_board,
                high_streak_divergence,
                flags: trap_flags,
            };

            out.push(BoardLinkageSnapshot {
                rank: 0,
                track: b.track,
                board_code: b.board_code.clone(),
                board_name: b.board_name.clone(),
                linkage_type: linkage_type.into(),
                traded_members: active_mems.len(),
                up_count: up_n,
                up_ratio: round_opt(up_ratio),
                limit_up_count: lu_n,
                strong_5pct_count: s5_n,
                board_ret: round_opt(board_ret),
                excess_ret: round_opt(excess_ret),
                pre_ret_3d: round_opt(pre_ret_3d),
                pre_ret_5d: round_opt(pre_ret_5d),
                board_amount_billion_cny: round6(amt_sum / 1e8),
                board_amount_ratio_20d: round_opt(board_amt_ratio),
                front_run_risk: pre_ret_3d.is_some_and(|v| v >= 0.06),
                daytime_news_count,
                daytime_b_count,
                evening_news_count,
                evening_b_count,
                daytime_catalyst_weight: (daytime_catalyst_weight > 0.0)
                    .then_some(daytime_catalyst_weight),
                evening_catalyst_weight: (evening_catalyst_weight > 0.0)
                    .then_some(evening_catalyst_weight),
                policy_backing_score: (policy_backing_score > 0.0).then_some(policy_backing_score),
                policy_backing_label,
                top_authority_tier,
                clarification_count,
                notice_risk_count,
                heat: None,
                trap: Some(trap),
                capacity_tier,
                ignition_leaders,
                top_stocks,
                weak_stocks,
                latest_news: news_list,
            });
            raw_heat.push(RawHeatMetrics {
                weighted_board_ret,
                weighted_excess_ret,
                excess_ret_5d,
                down_day_alpha_5d,
                breadth_raw,
                amount_ratio_20d: board_amt_ratio,
                amount_ratio_3d_avg,
                market_amount_share,
                cont_lu_non_st_n,
                active_big_cap_count,
                top3_ret_5d,
                limit_up_strength,
                streak_strength,
                high_20d_amt_ratio,
                core_close_pos,
                high_pos_support_ratio,
                big_loss_amt_ratio,
                catalyst_raw,
                policy_backing_score,
            });
        }
        attach_heat_scores_with_policy(
            &mut out,
            &raw_heat,
            total_amount_cny / 1e8,
            &policy.heat_weights,
        );
        out
    };

    let mut cls_all = build_board_snaps(&cls_index, &cls_news_map, eq_mean);
    let mut sw_all = build_board_snaps(&sw_index, &sw_news_map, csi_all_ret);

    // 4a. White-box 5-dimension dynamic stock-to-theme attribution (strictly PIT & self-excluded):
    //   Dim 1: Intraday temporal causality (`first_seal_time` trading-minute neighbors [-25, +10] &
    //          causal predecessors, rejecting late-only afternoon raids as false resonance) + >=2-board
    //          / one-word peer anchors
    //   Dim 2: Self-excluded peer resonance & limit-up density (anti-bootstrap) + pure non-overlapping
    //          peer disambiguation (prevents umbrella/contaminated boards from stealing credit)
    //   Dim 3: Same-day news title / <=24-char proximity co-mention (`快讯直证`)
    //   Dim 4: Genuine dual-line resonance detection (`co_themes`, requires >=2 independent pure peers
    //          in the secondary rising board with causal alignment)
    //   Dim 5: Broad-bucket exclusion (<=340 thematic members) + honest `"独立逻辑"` fallback
    #[derive(Clone)]
    struct DynamicAttribution {
        primary_theme: String,
        primary_theme_code: Option<String>,
        co_themes: Vec<String>,
        evidence: String,
        evidence_detail: String,
        concepts: Vec<String>,
    }

    let parse_trading_minute = |hhmm: &str| -> Option<u16> {
        let (hh, mm) = hhmm.split_once(':')?;
        let h: u16 = hh.parse().ok()?;
        let m: u16 = mm.parse().ok()?;
        let abs = h.checked_mul(60)?.checked_add(m)?;
        if !(565..=905).contains(&abs) {
            return None;
        }
        if abs <= 690 {
            Some(abs.saturating_sub(570))
        } else if abs < 780 {
            Some(120)
        } else {
            Some(120 + (abs - 780))
        }
    };

    let stock_attr_map: HashMap<String, DynamicAttribution> = {
        let cls_snap_by_code: HashMap<&str, &BoardLinkageSnapshot> =
            cls_all.iter().map(|b| (b.board_code.as_str(), b)).collect();

        // Precompute non-ST limit-up peer metadata per CLS board for O(1) temporal & pure-peer checks.
        struct PeerLuEntry<'a> {
            code: &'a str,
            seal_tmin: Option<u16>,
            streak: usize,
            is_one_word: bool,
        }
        let mut cls_peer_lus_by_code: HashMap<&str, Vec<PeerLuEntry<'_>>> =
            HashMap::with_capacity(cls_index.boards.len());
        let mut stock_cls_code_set: HashMap<&str, std::collections::HashSet<&str>> =
            HashMap::with_capacity(stock_cls_memberships.len());
        for (code, mems) in &stock_cls_memberships {
            let set: std::collections::HashSet<&str> = mems
                .iter()
                .map(|&(b_idx, _, _)| cls_index.boards[b_idx].board_code.as_str())
                .collect();
            stock_cls_code_set.insert(code.as_str(), set);
        }
        for b in &cls_index.boards {
            let mut entries = Vec::new();
            for m in &b.members {
                if let Some(st) = stock_snaps.get(&m.code)
                    && st.is_limit_up
                    && !st.is_st
                {
                    let seal_tmin = st
                        .microstructure
                        .as_ref()
                        .and_then(|ms| ms.first_seal_time.as_deref())
                        .and_then(parse_trading_minute);
                    entries.push(PeerLuEntry {
                        code: st.code.as_str(),
                        seal_tmin,
                        streak: st.streak_days.max(1),
                        is_one_word: st.is_one_word_lu,
                    });
                }
            }
            cls_peer_lus_by_code.insert(b.board_code.as_str(), entries);
        }

        let pure_peer_lu_count = |board_a: &str, board_b: &str, self_code: &str| -> usize {
            let Some(entries) = cls_peer_lus_by_code.get(board_a) else {
                return 0;
            };
            entries
                .iter()
                .filter(|p| {
                    p.code != self_code
                        && !stock_cls_code_set
                            .get(p.code)
                            .is_some_and(|s| s.contains(board_b))
                })
                .count()
        };

        let resolve_dynamic_theme = |st: &StockSnapshot| -> DynamicAttribution {
            let Some(mems) = stock_cls_memberships.get(&st.code) else {
                let ind = if st.sw_industry.is_empty() {
                    "未分类"
                } else {
                    st.sw_industry.as_str()
                };
                return DynamicAttribution {
                    primary_theme: "独立逻辑".into(),
                    primary_theme_code: None,
                    co_themes: Vec::new(),
                    evidence: "independent".into(),
                    evidence_detail: format!("独立逻辑·无细分概念归属（申万主营：{ind}）"),
                    concepts: Vec::new(),
                };
            };

            let all_cands: Vec<(usize, bool, usize, &BoardLinkageSnapshot)> = mems
                .iter()
                .filter_map(|&(b_idx, is_core, mcnt)| {
                    let bc = cls_index.boards[b_idx].board_code.as_str();
                    cls_snap_by_code
                        .get(bc)
                        .map(|&snap| (b_idx, is_core, mcnt, snap))
                })
                .collect();
            // Keep thematic concepts up to 340 active members (preserving core 270-300 stock mainlines
            // like 人形机器人 / 5G概念 / 智能驾驶 while excluding oversized generic mega-buckets).
            let fine_cands: Vec<_> = all_cands
                .iter()
                .copied()
                .filter(|(_, _, _, snap)| snap.traded_members <= 340)
                .collect();
            let pool = if !fine_cands.is_empty() {
                fine_cands
            } else {
                all_cands
            };

            struct ScoredBoard<'a> {
                snap: &'a BoardLinkageSnapshot,
                tier: u8, // 2 = Tier-1 news, 1 = Tier-2 causal/peer resonance, 0 = weak/unconfirmed
                peer_resonant: bool,
                peer_lu_n: usize,
                time_neighbor_lu_n: usize,
                prior_peer_lu_n: usize,
                peer_max_streak: usize,
                peer_has_ow_anchor: bool,
                peer_lu_density: f64,
                peer_up_ratio: f64,
                peer_mean_ret: f64,
                heat_sc: f64,
                base_score: f64,
                score: f64,
                is_core: bool,
                mcnt: usize,
            }

            let self_s5 = usize::from(st.daily_ret.is_some_and(|r| r >= 0.05));
            let self_up = usize::from(st.daily_ret.is_some_and(|r| r > 0.0001));
            let self_ret = st.daily_ret.unwrap_or(0.0);
            let self_tmin = if st.is_limit_up {
                st.microstructure
                    .as_ref()
                    .and_then(|ms| ms.first_seal_time.as_deref())
                    .and_then(parse_trading_minute)
            } else {
                None
            };

            let mut scored: Vec<ScoredBoard<'_>> = Vec::with_capacity(pool.len());
            for (_, is_core, mcnt, snap) in pool {
                let n_peers = snap.traded_members.saturating_sub(1);
                if n_peers == 0 {
                    continue;
                }
                let mut peer_lu_n = 0usize;
                let mut time_neighbor_lu_n = 0usize;
                let mut prior_peer_lu_n = 0usize;
                let mut peer_max_streak = 0usize;
                let mut peer_has_ow_anchor = false;
                let mut known_peer_times = 0usize;
                let mut late_peer_times = 0usize;

                if let Some(entries) = cls_peer_lus_by_code.get(snap.board_code.as_str()) {
                    for p in entries {
                        if p.code == st.code {
                            continue;
                        }
                        peer_lu_n += 1;
                        if p.streak > peer_max_streak {
                            peer_max_streak = p.streak;
                        }
                        if p.is_one_word && p.streak >= 2 {
                            peer_has_ow_anchor = true;
                        }
                        if let (Some(sm), Some(pm)) = (self_tmin, p.seal_tmin) {
                            known_peer_times += 1;
                            if pm + 25 >= sm && pm <= sm + 10 {
                                time_neighbor_lu_n += 1;
                            }
                            if pm <= sm {
                                prior_peer_lu_n += 1;
                            }
                            if pm > sm + 30 {
                                late_peer_times += 1;
                            }
                        }
                    }
                }

                // Causal guard: if this stock sealed early and EVERY peer limit-up with known seal
                // time happened >30 trading minutes later, those afternoon raids did not drive it.
                let late_only_peers = self_tmin.is_some()
                    && peer_lu_n > 0
                    && known_peer_times > 0
                    && late_peer_times == known_peer_times;
                let effective_peer_lu = if late_only_peers { 0 } else { peer_lu_n };

                let peer_strong_n = snap.strong_5pct_count.saturating_sub(self_s5);
                let peer_up_n = snap.up_count.saturating_sub(self_up);
                let peer_up_ratio = (peer_up_n as f64) / (n_peers as f64);
                let peer_mean_ret = (snap.board_ret.unwrap_or(0.0) * (snap.traded_members as f64)
                    - self_ret)
                    / (n_peers as f64);
                let peer_lu_density =
                    ((effective_peer_lu as f64) / (n_peers as f64)).clamp(0.0, 1.0);
                let heat_sc = snap
                    .heat
                    .as_ref()
                    .map(|h| h.composite_score)
                    .unwrap_or(50.0);
                let peer_resonant = effective_peer_lu >= 1
                    || (peer_strong_n >= 2 && peer_up_ratio >= 0.45 && peer_mean_ret >= 0.003);

                let news_sc = stock_board_news_co
                    .get(&(st.code.clone(), snap.board_code.clone()))
                    .map(|(sc, _)| *sc)
                    .unwrap_or(0.0);
                // Only grant Tier-2 news override when the named board is actually net-positive
                // (or has time-aligned peer limit-ups), preventing falling boards with generic
                // news mentions from overriding a rising time-neighbor mainline.
                let is_tier1 = news_sc >= 1.5
                    && (peer_mean_ret >= 0.0
                        || (peer_resonant && (time_neighbor_lu_n >= 1 || self_tmin.is_none())));

                let specificity = 1.0 / ((snap.traded_members.max(5) as f64).ln());
                let ret3_bonus = snap.pre_ret_3d.unwrap_or(0.0).clamp(-0.05, 0.12) * 50.0;
                let density_bonus = 45.0 * peer_lu_density.min(0.40);
                let time_bonus = 18.0 * ((time_neighbor_lu_n.min(6) as f64).ln_1p())
                    + 8.0 * ((prior_peer_lu_n.min(6) as f64).ln_1p());
                let anchor_bonus = if peer_has_ow_anchor {
                    12.0
                } else if peer_max_streak >= 3 {
                    9.0
                } else if peer_max_streak == 2 {
                    5.0
                } else {
                    0.0
                };
                let base_score = 0.35 * heat_sc
                    + 20.0 * ((effective_peer_lu.min(10) as f64).ln_1p())
                    + 18.0 * peer_up_ratio
                    + density_bonus
                    + time_bonus
                    + anchor_bonus
                    + 14.0 * specificity
                    + ret3_bonus
                    + (news_sc * 6.0).min(18.0)
                    + if is_core { 4.0 } else { 0.0 };

                let (tier, score) = if is_tier1 {
                    (
                        2u8,
                        200.0
                            + news_sc * 20.0
                            + 0.45 * heat_sc
                            + 12.0 * ((effective_peer_lu.min(10) as f64).ln_1p())
                            + 0.5 * time_bonus
                            + 0.5 * density_bonus,
                    )
                } else if peer_resonant {
                    (1u8, base_score)
                } else {
                    (0u8, base_score)
                };

                scored.push(ScoredBoard {
                    snap,
                    tier,
                    peer_resonant,
                    peer_lu_n: effective_peer_lu,
                    time_neighbor_lu_n,
                    prior_peer_lu_n,
                    peer_max_streak,
                    peer_has_ow_anchor,
                    peer_lu_density,
                    peer_up_ratio,
                    peer_mean_ret,
                    heat_sc,
                    base_score,
                    score,
                    is_core,
                    mcnt,
                });
            }

            scored.sort_by(|a, b| {
                b.tier
                    .cmp(&a.tier)
                    .then_with(|| b.score.total_cmp(&a.score))
                    .then_with(|| b.time_neighbor_lu_n.cmp(&a.time_neighbor_lu_n))
                    .then_with(|| b.peer_lu_n.cmp(&a.peer_lu_n))
                    .then_with(|| b.is_core.cmp(&a.is_core))
                    .then_with(|| a.mcnt.cmp(&b.mcnt))
                    .then_with(|| a.snap.board_code.cmp(&b.snap.board_code))
            });

            // Pure-peer anti-contamination check: if slot 0 is a Tier-1 peer board whose limit-up
            // peers are 100% subsets of a runner-up board that has >=2 independent pure limit-up peers,
            // promote the purer root theme.
            if scored.len() >= 2 && scored[0].tier == 1 {
                let mut promote_idx: Option<usize> = None;
                let top_code = scored[0].snap.board_code.as_str();
                for (j, cand) in scored.iter().enumerate().skip(1) {
                    if cand.tier < 1 {
                        break;
                    }
                    let pure_top =
                        pure_peer_lu_count(top_code, cand.snap.board_code.as_str(), &st.code);
                    let pure_cand =
                        pure_peer_lu_count(cand.snap.board_code.as_str(), top_code, &st.code);
                    if pure_top == 0 && pure_cand >= 2 {
                        promote_idx = Some(j);
                        break;
                    }
                }
                if let Some(j) = promote_idx {
                    let winner = scored.remove(j);
                    scored.insert(0, winner);
                }
            }

            // Detect genuine dual-line resonance (`co_themes`): secondary board must carry >=2
            // independent non-overlapping limit-up peers, broad intraday strength, competitive score,
            // and causal seal alignment when minute data exists.
            let mut co_themes = Vec::new();
            let mut co_detail: Option<String> = None;
            if let Some(best) = scored.first().filter(|x| x.tier >= 1) {
                for cand in scored.iter().skip(1) {
                    if cand.tier < 1 {
                        break;
                    }
                    let pure_cand = pure_peer_lu_count(
                        cand.snap.board_code.as_str(),
                        best.snap.board_code.as_str(),
                        &st.code,
                    );
                    let pure_best = pure_peer_lu_count(
                        best.snap.board_code.as_str(),
                        cand.snap.board_code.as_str(),
                        &st.code,
                    );
                    let causal_ok = self_tmin.is_none()
                        || cand.time_neighbor_lu_n >= 1
                        || cand.prior_peer_lu_n >= 1;
                    // Compare pure market/peer `base_score` on the same scale so a Tier-2 news
                    // primary can still surface a genuine Tier-1 co-resonating mainline.
                    let score_ok = cand.tier == 2 || cand.base_score >= 0.65 * best.base_score;
                    let compact_hot_neighbor = pure_cand >= 1
                        && cand.time_neighbor_lu_n >= 1
                        && cand.peer_lu_density >= 0.05
                        && cand.heat_sc >= 72.0;
                    if (pure_cand >= 2 || compact_hot_neighbor)
                        && pure_best >= 1
                        && cand.peer_up_ratio >= 0.50
                        && cand.peer_mean_ret >= 0.005
                        && score_ok
                        && causal_ok
                    {
                        co_themes.push(cand.snap.board_name.clone());
                        co_detail = Some(format!(
                            "{}(独立同伴{}停·红盘{:.0}%)",
                            cand.snap.board_name,
                            pure_cand,
                            cand.peer_up_ratio * 100.0
                        ));
                        break;
                    }
                }
            }

            let mut concepts = Vec::new();
            if let Some(best) = scored.first() {
                concepts.push(best.snap.board_name.clone());
            }
            for ct in &co_themes {
                if !concepts.contains(ct) && concepts.len() < 2 {
                    concepts.push(ct.clone());
                }
            }
            for item in &scored {
                if !concepts.contains(&item.snap.board_name) && concepts.len() < 2 {
                    concepts.push(item.snap.board_name.clone());
                }
            }

            if let Some(best) = scored.first().filter(|x| x.tier >= 1) {
                let anchor_txt = if best.peer_has_ow_anchor {
                    format!("·{}板一字锚", best.peer_max_streak)
                } else if best.peer_max_streak >= 2 {
                    format!("·{}板锚", best.peer_max_streak)
                } else {
                    String::new()
                };
                let (ev, detail) = if best.tier == 2 {
                    if best.peer_resonant {
                        let co_bit = co_detail
                            .as_deref()
                            .map(|c| format!(" + 共振{c}"))
                            .unwrap_or_default();
                        (
                            "news_peer".to_string(),
                            format!(
                                "快讯直证+同伴共振（除自身{}停·同窗{}停·热度{:.0}{anchor_txt}{co_bit}）",
                                best.peer_lu_n, best.time_neighbor_lu_n, best.heat_sc
                            ),
                        )
                    } else {
                        (
                            "news_direct".to_string(),
                            format!("盘中/复盘快讯直接点名归属（板块热度{:.0}）", best.heat_sc),
                        )
                    }
                } else if let Some(co_s) = co_detail {
                    (
                        "dual_resonance".to_string(),
                        format!(
                            "双线共振：{}(除自身{}停·同窗{}停{anchor_txt}) + {co_s}",
                            best.snap.board_name, best.peer_lu_n, best.time_neighbor_lu_n
                        ),
                    )
                } else if best.time_neighbor_lu_n >= 2 {
                    (
                        "time_peer".to_string(),
                        format!(
                            "时间邻居{}停·除自身{}停(密度{:.0}%)·红盘{:.0}%{anchor_txt}",
                            best.time_neighbor_lu_n,
                            best.peer_lu_n,
                            best.peer_lu_density * 100.0,
                            best.peer_up_ratio * 100.0
                        ),
                    )
                } else {
                    (
                        "peer_resonance".to_string(),
                        format!(
                            "同伴共振：除自身外{}停(密度{:.0}%)·红盘{:.0}%·热度{:.0}{anchor_txt}",
                            best.peer_lu_n,
                            best.peer_lu_density * 100.0,
                            best.peer_up_ratio * 100.0,
                            best.heat_sc
                        ),
                    )
                };
                DynamicAttribution {
                    primary_theme: best.snap.board_name.clone(),
                    primary_theme_code: Some(best.snap.board_code.clone()),
                    co_themes,
                    evidence: ev,
                    evidence_detail: detail,
                    concepts,
                }
            } else {
                let ind = if st.sw_industry.is_empty() {
                    "未分类"
                } else {
                    st.sw_industry.as_str()
                };
                DynamicAttribution {
                    primary_theme: "独立逻辑".into(),
                    primary_theme_code: None,
                    co_themes: Vec::new(),
                    evidence: "independent".into(),
                    evidence_detail: format!(
                        "独立逻辑·关联细分板块同伴无涨停共振（申万主营：{ind}）"
                    ),
                    concepts,
                }
            }
        };

        let mut map = HashMap::new();
        for st in stock_snaps.values() {
            if st.is_st {
                continue;
            }
            let needs_attr = st.is_limit_up
                || st.touched_limit_up_broken
                || st.streak_days >= 2
                || st.prev_streak_days >= 2
                || st.is_big_loss
                || st.anomaly.status != "safe"
                || st.daily_ret.is_some_and(|r| r >= 0.05);
            if needs_attr {
                map.insert(st.code.clone(), resolve_dynamic_theme(st));
            }
        }
        map
    };

    // Attach 5-dimension dynamic attribution onto every active/limit-up/strong stock row inside
    // CLS concepts and SW industries BEFORE cloning into top_hot/top_strong/evening views.
    let attach_board_row_attributions = |boards: &mut [BoardLinkageSnapshot]| {
        for b in boards {
            for row in &mut b.top_stocks {
                let active_row = row.is_limit_up_approx
                    || row.touched_limit_up_broken
                    || row.streak_days.is_some_and(|n| n >= 2)
                    || row.daily_ret.is_some_and(|r| r >= 0.05);
                if active_row && let Some(attr) = stock_attr_map.get(&row.security_id) {
                    row.primary_theme = Some(attr.primary_theme.clone());
                    row.primary_theme_code = attr.primary_theme_code.clone();
                    row.co_themes = attr.co_themes.clone();
                    row.theme_evidence = Some(attr.evidence.clone());
                    row.theme_evidence_detail = Some(attr.evidence_detail.clone());
                }
            }
        }
    };
    attach_board_row_attributions(&mut cls_all);
    attach_board_row_attributions(&mut sw_all);

    // 4b. Compute MarketSentiment reusing the precomputed 5-dimension dynamic attributions.
    let sentiment = {
        let cls_snap_by_code: HashMap<&str, &BoardLinkageSnapshot> =
            cls_all.iter().map(|b| (b.board_code.as_str(), b)).collect();
        let resolve_dynamic_theme = |st: &StockSnapshot| -> DynamicAttribution {
            stock_attr_map.get(&st.code).cloned().unwrap_or_else(|| {
                let ind = if st.sw_industry.is_empty() {
                    "未分类"
                } else {
                    st.sw_industry.as_str()
                };
                DynamicAttribution {
                    primary_theme: "独立逻辑".into(),
                    primary_theme_code: None,
                    co_themes: Vec::new(),
                    evidence: "independent".into(),
                    evidence_detail: format!("独立逻辑·无细分概念归属（申万主营：{ind}）"),
                    concepts: Vec::new(),
                }
            })
        };

        let mut max_streak = 0usize;
        let mut first_board_count = 0usize;
        let mut continuous_board_count = 0usize;
        let mut broken_limit_up_count = 0usize;
        let mut big_loss_count = 0usize;

        let mut prev_lu_open = Vec::new();
        let mut prev_lu_close = Vec::new();
        let mut prev_lu_win = 0usize;
        let mut prev_first_total = 0usize;
        let mut prev_first_upgraded = 0usize;
        let mut prev_cont_close = Vec::new();
        let mut prev_cont_upgraded = 0usize;
        let mut broken_high_rets = Vec::new();

        let mut ladder_stocks = Vec::new();
        let mut broken_high_stocks = Vec::new();
        let mut big_loss_stocks = Vec::new();
        let mut anomaly_watch = Vec::new();
        let mut all_by_amt: Vec<&StockSnapshot> = stock_snaps.values().collect();
        all_by_amt.sort_by(|a, b| {
            b.amount_cny
                .total_cmp(&a.amount_cny)
                .then_with(|| a.code.cmp(&b.code))
        });
        let top30_slice = &all_by_amt[..all_by_amt.len().min(30)];
        let top30_rets: Vec<f64> = top30_slice.iter().filter_map(|s| s.daily_ret).collect();
        let top30_amount_avg_ret = finite_mean(&top30_rets);
        let top30_amount_win_rate = if !top30_rets.is_empty() {
            Some(
                (top30_rets.iter().filter(|&&r| r > 0.0001).count() as f64)
                    / (top30_rets.len() as f64),
            )
        } else {
            None
        };

        // P0-4: Cluster Top-30 highest-turnover stocks by Shenwan L1 industry (capacity-core map).
        let top30_clusters: Vec<Top30IndustryCluster> = {
            let mut by_ind: HashMap<&str, Vec<&StockSnapshot>> = HashMap::new();
            for &s in top30_slice {
                let ind = if s.sw_industry.is_empty() {
                    "其他"
                } else {
                    s.sw_industry.as_str()
                };
                by_ind.entry(ind).or_default().push(s);
            }
            let mut out: Vec<Top30IndustryCluster> = by_ind
                .into_iter()
                .map(|(ind, items)| {
                    let tot_yi: f64 = items.iter().map(|s| s.amount_cny / 1e8).sum();
                    let rets: Vec<f64> = items.iter().filter_map(|s| s.daily_ret).collect();
                    let up_c = rets.iter().filter(|&&r| r > 0.0001).count();
                    let top_stocks: Vec<String> = items
                        .iter()
                        .take(3)
                        .map(|s| {
                            let r_str = s
                                .daily_ret
                                .map(|r| format!("{:+.1}%", r * 100.0))
                                .unwrap_or_else(|| "-".into());
                            format!("{}({r_str})", s.name)
                        })
                        .collect();
                    Top30IndustryCluster {
                        industry: ind.to_string(),
                        count: items.len(),
                        up_count: up_c,
                        total_amount_yi: round6(tot_yi),
                        avg_ret: round_opt(finite_mean(&rets)),
                        top_stocks,
                    }
                })
                .collect();
            out.sort_by(|a, b| {
                b.total_amount_yi
                    .total_cmp(&a.total_amount_yi)
                    .then_with(|| b.count.cmp(&a.count))
                    .then_with(|| a.industry.cmp(&b.industry))
            });
            out.truncate(8);
            out
        };

        let mut b10_lu = 0usize;
        let mut b20_lu = 0usize;
        let mut b30_lu = 0usize;
        let mut b10_rets = Vec::new();
        let mut b20_rets = Vec::new();
        let mut b30_rets = Vec::new();
        let mut prev_broken_rets = Vec::new();
        let mut prev_broken_wins = 0usize;
        let mut prev_high_broken_total = 0usize;
        let mut prev_high_broken_rebound = 0usize;

        for st in stock_snaps.values() {
            if st.is_st {
                continue;
            }
            if st.code.ends_with(".BJ") {
                if let Some(r) = st.daily_ret {
                    b30_rets.push(r);
                }
                if st.is_limit_up {
                    b30_lu += 1;
                }
            } else if st.lim_th >= 0.19 {
                if let Some(r) = st.daily_ret {
                    b20_rets.push(r);
                }
                if st.is_limit_up {
                    b20_lu += 1;
                }
            } else {
                if let Some(r) = st.daily_ret {
                    b10_rets.push(r);
                }
                if st.is_limit_up {
                    b10_lu += 1;
                }
            }

            if st.prev_touched_limit_up_broken
                && let Some(r) = st.daily_ret
            {
                prev_broken_rets.push(r);
                if r > 0.0001 {
                    prev_broken_wins += 1;
                }
            }
            if st.prev_was_high_broken {
                prev_high_broken_total += 1;
                if st.is_limit_up || st.daily_ret.is_some_and(|r| r >= 0.03) {
                    prev_high_broken_rebound += 1;
                }
            }

            if st.is_limit_up {
                if st.streak_days >= 2 {
                    continuous_board_count += 1;
                    if st.streak_days > max_streak {
                        max_streak = st.streak_days;
                    }
                    let attr = resolve_dynamic_theme(st);
                    let ms = st.microstructure.as_ref();
                    let th = classify_turnover_health(
                        st.is_one_word_lu,
                        st.is_limit_up,
                        st.turnover_pct,
                        st.amount_vs_prev,
                    )
                    .map(str::to_string);
                    ladder_stocks.push(ConsecutiveBoardStock {
                        security_id: st.code.clone(),
                        security_name: st.name.clone(),
                        streak_days: st.streak_days,
                        daily_ret: round_opt(st.daily_ret),
                        amount_billion_cny: round6(st.amount_cny / 1e8),
                        concepts: attr.concepts,
                        is_broken_today: false,
                        is_one_word: st.is_one_word_lu,
                        sw_industry: (!st.sw_industry.is_empty()).then(|| st.sw_industry.clone()),
                        primary_theme: Some(attr.primary_theme),
                        primary_theme_code: attr.primary_theme_code,
                        co_themes: attr.co_themes,
                        theme_evidence: Some(attr.evidence),
                        theme_evidence_detail: Some(attr.evidence_detail),
                        dev_10d: st.anomaly.dev_10d,
                        dev_30d: st.anomaly.dev_30d,
                        next_day_headroom_10d: st.anomaly.next_day_headroom_10d,
                        next_day_headroom_30d: st.anomaly.next_day_headroom_30d,
                        anomaly_status: st.anomaly.status.clone(),
                        float_cap_yi: round_opt(st.float_cap_yi),
                        turnover_pct: round_opt(st.turnover_pct),
                        turnover_health: th,
                        first_seal_time: ms.and_then(|x| x.first_seal_time.clone()),
                        open_board_count: ms.map(|x| x.open_board_count),
                        seal_quality: ms.and_then(|x| x.seal_quality.clone()),
                    });
                } else {
                    first_board_count += 1;
                    if max_streak == 0 {
                        max_streak = 1;
                    }
                }
            } else if st.touched_limit_up_broken {
                broken_limit_up_count += 1;
            }

            if st.is_big_loss {
                big_loss_count += 1;
                if let Some(dd) = st.intraday_drawdown {
                    let attr = resolve_dynamic_theme(st);
                    big_loss_stocks.push(BigLossStockItem {
                        security_id: st.code.clone(),
                        security_name: st.name.clone(),
                        daily_ret: round_opt(st.daily_ret),
                        intraday_drawdown: round6(dd),
                        open_ret: round_opt(st.open_ret),
                        amount_billion_cny: round6(st.amount_cny / 1e8),
                        touched_limit_up: st.touched_limit_up_broken,
                        concepts: attr.concepts,
                        primary_theme: Some(attr.primary_theme),
                        theme_evidence: Some(attr.evidence),
                    });
                }
            }

            if st.prev_streak_days >= 1 {
                if let Some(o) = st.open_ret {
                    prev_lu_open.push(o);
                }
                if let Some(r) = st.daily_ret {
                    prev_lu_close.push(r);
                    if r > 0.0001 {
                        prev_lu_win += 1;
                    }
                }
                if st.prev_streak_days == 1 {
                    prev_first_total += 1;
                    if st.is_limit_up {
                        prev_first_upgraded += 1;
                    }
                } else {
                    if let Some(r) = st.daily_ret {
                        prev_cont_close.push(r);
                    }
                    if st.is_limit_up {
                        prev_cont_upgraded += 1;
                    } else {
                        if let Some(r) = st.daily_ret {
                            broken_high_rets.push(r);
                        }
                        let attr = resolve_dynamic_theme(st);
                        let ms = st.microstructure.as_ref();
                        let th = classify_turnover_health(
                            false,
                            false,
                            st.turnover_pct,
                            st.amount_vs_prev,
                        )
                        .map(str::to_string);
                        broken_high_stocks.push(ConsecutiveBoardStock {
                            security_id: st.code.clone(),
                            security_name: st.name.clone(),
                            streak_days: st.prev_streak_days,
                            daily_ret: round_opt(st.daily_ret),
                            amount_billion_cny: round6(st.amount_cny / 1e8),
                            concepts: attr.concepts,
                            is_broken_today: true,
                            is_one_word: false,
                            sw_industry: (!st.sw_industry.is_empty())
                                .then(|| st.sw_industry.clone()),
                            primary_theme: Some(attr.primary_theme),
                            primary_theme_code: attr.primary_theme_code,
                            co_themes: attr.co_themes,
                            theme_evidence: Some(attr.evidence),
                            theme_evidence_detail: Some(attr.evidence_detail),
                            dev_10d: st.anomaly.dev_10d,
                            dev_30d: st.anomaly.dev_30d,
                            next_day_headroom_10d: st.anomaly.next_day_headroom_10d,
                            next_day_headroom_30d: st.anomaly.next_day_headroom_30d,
                            anomaly_status: st.anomaly.status.clone(),
                            float_cap_yi: round_opt(st.float_cap_yi),
                            turnover_pct: round_opt(st.turnover_pct),
                            turnover_health: th,
                            first_seal_time: ms.and_then(|x| x.first_seal_time.clone()),
                            open_board_count: ms.map(|x| x.open_board_count),
                            seal_quality: None,
                        });
                    }
                }
            }

            if st.anomaly.status != "safe" {
                let attr = resolve_dynamic_theme(st);
                anomaly_watch.push(AnomalyWatchItem {
                    security_id: st.code.clone(),
                    security_name: st.name.clone(),
                    close: st.close,
                    daily_ret: round_opt(st.daily_ret),
                    amount_billion_cny: round6(st.amount_cny / 1e8),
                    streak_days: st.streak_days,
                    concepts: attr.concepts,
                    primary_theme: Some(attr.primary_theme),
                    theme_evidence: Some(attr.evidence),
                    anomaly: st.anomaly.clone(),
                });
            }
        }

        ladder_stocks.sort_by(|a, b| {
            b.streak_days
                .cmp(&a.streak_days)
                .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                .then_with(|| a.security_id.cmp(&b.security_id))
        });

        let total_2plus = ladder_stocks.len();
        let total_3plus = ladder_stocks.iter().filter(|s| s.streak_days >= 3).count();

        // Cluster ALL full-market non-ST >=2-board stocks by unique dynamic primary theme (Plan C).
        let theme_clusters: Vec<DynamicThemeCluster> = {
            let mut by_theme: HashMap<(String, Option<String>, bool), Vec<&ConsecutiveBoardStock>> =
                HashMap::new();
            for s in &ladder_stocks {
                let is_indep = s.theme_evidence.as_deref() == Some("independent")
                    || s.primary_theme_code.is_none();
                let tname = if is_indep {
                    "独立逻辑".to_string()
                } else {
                    s.primary_theme
                        .clone()
                        .unwrap_or_else(|| "独立逻辑".to_string())
                };
                let bcode = if is_indep {
                    None
                } else {
                    s.primary_theme_code.clone()
                };
                by_theme
                    .entry((tname, bcode, is_indep))
                    .or_default()
                    .push(s);
            }
            let mut clusters: Vec<DynamicThemeCluster> = by_theme
                .into_iter()
                .map(|((theme_name, board_code, is_independent), mut items)| {
                    items.sort_by(|a, b| {
                        b.streak_days
                            .cmp(&a.streak_days)
                            .then_with(|| b.is_one_word.cmp(&a.is_one_word))
                            .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                            .then_with(|| a.security_id.cmp(&b.security_id))
                    });
                    let count_2plus = items.len();
                    let count_3plus = items.iter().filter(|s| s.streak_days >= 3).count();
                    let max_streak = items.iter().map(|s| s.streak_days).max().unwrap_or(0);
                    let safe_high_count = items
                        .iter()
                        .filter(|s| s.streak_days >= 3 && s.anomaly_status == "safe")
                        .count();
                    let one_word_count = items.iter().filter(|s| s.is_one_word).count();
                    let total_amount_yi: f64 = items.iter().map(|s| s.amount_billion_cny).sum();
                    let snap = board_code
                        .as_deref()
                        .and_then(|bc| cls_snap_by_code.get(bc).copied());
                    let top_leaders = items
                        .iter()
                        .take(4)
                        .map(|s| {
                            if s.is_one_word {
                                format!("{}({}板·一字)", s.security_name, s.streak_days)
                            } else {
                                format!("{}({}板)", s.security_name, s.streak_days)
                            }
                        })
                        .collect();
                    DynamicThemeCluster {
                        theme_name,
                        board_code,
                        is_independent,
                        count_2plus,
                        count_3plus,
                        share_2plus: if total_2plus > 0 {
                            round6((count_2plus as f64) / (total_2plus as f64))
                        } else {
                            0.0
                        },
                        share_3plus: (total_3plus > 0)
                            .then(|| round6((count_3plus as f64) / (total_3plus as f64))),
                        max_streak,
                        safe_high_count,
                        one_word_count,
                        board_limit_up_count: snap.map(|b| b.limit_up_count).unwrap_or(count_2plus),
                        board_heat_score: snap
                            .and_then(|b| b.heat.as_ref())
                            .map(|h| h.composite_score),
                        board_ret: snap.and_then(|b| b.board_ret),
                        total_amount_yi: round6(total_amount_yi),
                        top_leaders,
                    }
                })
                .collect();
            clusters.sort_by(|a, b| {
                a.is_independent
                    .cmp(&b.is_independent)
                    .then_with(|| b.count_3plus.cmp(&a.count_3plus))
                    .then_with(|| b.max_streak.cmp(&a.max_streak))
                    .then_with(|| b.count_2plus.cmp(&a.count_2plus))
                    .then_with(|| b.board_limit_up_count.cmp(&a.board_limit_up_count))
                    .then_with(|| {
                        b.board_heat_score
                            .unwrap_or(-1.0)
                            .total_cmp(&a.board_heat_score.unwrap_or(-1.0))
                    })
                    .then_with(|| b.total_amount_yi.total_cmp(&a.total_amount_yi))
                    .then_with(|| a.theme_name.cmp(&b.theme_name))
            });
            clusters
        };

        // Also keep official Shenwan L1 macro camps as secondary reference view.
        let ladder_camps: Vec<LadderCampSummary> = {
            let mut by_camp: HashMap<&'static str, Vec<&ConsecutiveBoardStock>> = HashMap::new();
            for s in &ladder_stocks {
                let camp = macro_camp_for_sw_industry(s.sw_industry.as_deref().unwrap_or(""));
                by_camp.entry(camp).or_default().push(s);
            }
            let mut camps: Vec<LadderCampSummary> = by_camp
                .into_iter()
                .map(|(camp_name, mut items)| {
                    items.sort_by(|a, b| {
                        b.streak_days
                            .cmp(&a.streak_days)
                            .then_with(|| b.is_one_word.cmp(&a.is_one_word))
                            .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                            .then_with(|| a.security_id.cmp(&b.security_id))
                    });
                    let count_2plus = items.len();
                    let count_3plus = items.iter().filter(|s| s.streak_days >= 3).count();
                    let max_streak = items.iter().map(|s| s.streak_days).max().unwrap_or(0);
                    let safe_high_count = items
                        .iter()
                        .filter(|s| s.streak_days >= 3 && s.anomaly_status == "safe")
                        .count();
                    let one_word_count = items.iter().filter(|s| s.is_one_word).count();
                    let total_amount_yi: f64 = items.iter().map(|s| s.amount_billion_cny).sum();
                    let top_leaders = items
                        .iter()
                        .take(4)
                        .map(|s| {
                            if s.is_one_word {
                                format!("{}({}板·一字)", s.security_name, s.streak_days)
                            } else {
                                format!("{}({}板)", s.security_name, s.streak_days)
                            }
                        })
                        .collect();
                    LadderCampSummary {
                        camp_name: camp_name.into(),
                        count_2plus,
                        count_3plus,
                        share_2plus: if total_2plus > 0 {
                            round6((count_2plus as f64) / (total_2plus as f64))
                        } else {
                            0.0
                        },
                        share_3plus: (total_3plus > 0)
                            .then(|| round6((count_3plus as f64) / (total_3plus as f64))),
                        max_streak,
                        safe_high_count,
                        one_word_count,
                        total_amount_yi: round6(total_amount_yi),
                        top_leaders,
                    }
                })
                .collect();
            camps.sort_by(|a, b| {
                b.count_3plus
                    .cmp(&a.count_3plus)
                    .then_with(|| b.max_streak.cmp(&a.max_streak))
                    .then_with(|| b.count_2plus.cmp(&a.count_2plus))
                    .then_with(|| b.total_amount_yi.total_cmp(&a.total_amount_yi))
                    .then_with(|| a.camp_name.cmp(&b.camp_name))
            });
            camps
        };
        ladder_stocks.truncate(30);

        broken_high_stocks.sort_by(|a, b| {
            b.streak_days
                .cmp(&a.streak_days)
                .then_with(|| {
                    a.daily_ret
                        .unwrap_or(0.0)
                        .total_cmp(&b.daily_ret.unwrap_or(0.0))
                })
                .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
        });
        broken_high_stocks.truncate(15);

        big_loss_stocks.sort_by(|a, b| {
            b.touched_limit_up
                .cmp(&a.touched_limit_up)
                .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                .then_with(|| a.intraday_drawdown.total_cmp(&b.intraday_drawdown))
        });
        big_loss_stocks.truncate(18);

        let status_rank = |s: &str| match s {
            "triggered" => 0u8,
            "imminent" => 1,
            "watch" => 2,
            _ => 3,
        };
        anomaly_watch.sort_by(|a, b| {
            status_rank(&a.anomaly.status)
                .cmp(&status_rank(&b.anomaly.status))
                .then_with(|| {
                    a.anomaly
                        .next_day_min_headroom
                        .unwrap_or(9.0)
                        .total_cmp(&b.anomaly.next_day_min_headroom.unwrap_or(9.0))
                })
                .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
        });
        anomaly_watch.truncate(20);

        let non_st_lu = first_board_count + continuous_board_count;
        let broken_board_rate = if non_st_lu + broken_limit_up_count > 0 {
            Some((broken_limit_up_count as f64) / ((non_st_lu + broken_limit_up_count) as f64))
        } else {
            None
        };
        let prev_limit_up_count = prev_lu_close.len();
        let prev_limit_up_open_premium = finite_mean(&prev_lu_open);
        let prev_limit_up_close_ret = finite_mean(&prev_lu_close);
        let prev_limit_up_win_rate = if prev_limit_up_count > 0 {
            Some((prev_lu_win as f64) / (prev_limit_up_count as f64))
        } else {
            None
        };
        let prev_continuous_count = prev_cont_close.len();
        let prev_continuous_close_ret = finite_mean(&prev_cont_close);
        let prev_continuous_upgrade_rate = if prev_continuous_count > 0 {
            Some((prev_cont_upgraded as f64) / (prev_continuous_count as f64))
        } else {
            None
        };
        let first_to_second_rate = if prev_first_total > 0 {
            Some((prev_first_upgraded as f64) / (prev_first_total as f64))
        } else {
            None
        };
        let broken_high_streak_avg_ret = finite_mean(&broken_high_rets);
        let prev_broken_avg_ret = finite_mean(&prev_broken_rets);
        let prev_broken_repair_rate = if !prev_broken_rets.is_empty() {
            Some((prev_broken_wins as f64) / (prev_broken_rets.len() as f64))
        } else {
            None
        };
        let prev_high_broken_rebound_rate = if prev_high_broken_total > 0 {
            Some((prev_high_broken_rebound as f64) / (prev_high_broken_total as f64))
        } else {
            None
        };

        let (stage, reason) = classify_sentiment_stage(
            stock_snaps.len(),
            up_count,
            non_st_lu,
            max_streak,
            broken_board_rate,
            big_loss_count,
            prev_limit_up_close_ret,
            prev_continuous_close_ret,
            broken_high_streak_avg_ret,
            first_to_second_rate,
        );

        let inflection_node = match (previous_stage_opt, stage) {
            (_, "冰点") => Some("极致冰点·盯破局".to_string()),
            (Some("冰点" | "退潮核按钮"), "修复升温" | "主升活跃" | "高潮分歧") => {
                Some("冰点首日修复·破局节点".to_string())
            }
            (Some("主升活跃"), "高潮分歧") => Some("主升首次分歧".to_string()),
            (Some("主升活跃"), "主升活跃")
                if non_st_lu >= 90 || first_to_second_rate.is_some_and(|r| r >= 0.30) =>
            {
                Some("高潮加速警惕".to_string())
            }
            (Some("主升活跃" | "高潮分歧" | "修复升温"), "退潮核按钮") => {
                Some("退潮确认·防守".to_string())
            }
            (Some("退潮核按钮"), "退潮核按钮") => Some("持续退潮寻底".to_string()),
            _ => None,
        };

        let breakout_candidates: Vec<String> = if matches!(
            inflection_node.as_deref(),
            Some("极致冰点·盯破局" | "冰点首日修复·破局节点")
        ) {
            ladder_stocks
                .iter()
                .filter(|s| {
                    s.streak_days >= 2 && s.theme_evidence.as_deref() != Some("independent")
                })
                .take(3)
                .map(|s| {
                    let seal = s
                        .first_seal_time
                        .as_deref()
                        .map(|t| format!("·{t}"))
                        .unwrap_or_default();
                    let th = s.primary_theme.as_deref().unwrap_or("");
                    format!("{}({}板{seal}·{th})", s.security_name, s.streak_days)
                })
                .collect()
        } else {
            Vec::new()
        };

        let b10_mean = finite_mean(&b10_rets);
        let b20_mean = finite_mean(&b20_rets);
        let b30_mean = finite_mean(&b30_rets);
        let (style_regime, style_reason) = {
            let plu = prev_limit_up_close_ret.unwrap_or(0.0);
            let t30 = top30_amount_avg_ret.unwrap_or(0.0);
            let div_r = dividend_ret.unwrap_or(0.0);
            let m10 = b10_mean.unwrap_or(0.0);
            let m20 = b20_mean.unwrap_or(0.0);
            if plu >= 0.01 && t30 <= -0.015 {
                (
                    "大小撕裂·小盘连板强/容量崩",
                    format!(
                        "昨涨停{:+.1}%但成交Top30均跌{:+.1}%（10cm涨停{b10_lu} vs 20cm涨停{b20_lu}）",
                        plu * 100.0,
                        t30 * 100.0
                    ),
                )
            } else if t30 >= 0.015 && plu <= -0.005 {
                (
                    "大小撕裂·容量抱团/连板弱",
                    format!(
                        "成交Top30均涨{:+.1}%但昨涨停{:+.1}%，资金集中大票趋势中军",
                        t30 * 100.0,
                        plu * 100.0
                    ),
                )
            } else if t30 >= 0.015 && plu >= 0.01 {
                (
                    "大小共振·主线全面活跃",
                    format!(
                        "成交Top30({:+.1}%)与连板({:+.1}%)双双走强，容量与情绪共振",
                        t30 * 100.0,
                        plu * 100.0
                    ),
                )
            } else if b20_lu >= 12 || (m20 - m10 >= 0.008 && b20_lu >= 6) {
                (
                    "20cm弹性主导",
                    format!(
                        "20cm涨停{b20_lu}家、均值{:+.2}%显著跑赢10cm({:+.2}%)",
                        m20 * 100.0,
                        m10 * 100.0
                    ),
                )
            } else if dividend_ret.is_some()
                && div_r >= 0.005
                && gz2000_ret.is_some_and(|g| div_r - g >= 0.012)
            {
                (
                    "红利防御避险",
                    format!(
                        "中证红利{:+.2}%明显跑赢国证2000({:+.2}%)，风险偏好收缩",
                        div_r * 100.0,
                        gz2000_ret.unwrap_or(0.0) * 100.0
                    ),
                )
            } else if b10_lu >= 35 && b20_lu <= 5 && m10 > m20 + 0.004 {
                (
                    "10cm主板连板主导",
                    format!(
                        "主板10cm涨停{b10_lu}家(均{:+.2}%)远强于20cm({b20_lu}家,均{:+.2}%)",
                        m10 * 100.0,
                        m20 * 100.0
                    ),
                )
            } else {
                (
                    "风格均衡轮动",
                    format!(
                        "Top30均值{:+.1}% · 10cm涨停{b10_lu} / 20cm涨停{b20_lu}",
                        t30 * 100.0
                    ),
                )
            }
        };
        let style_split = Some(StyleSplitMetrics {
            board_10cm_lu_count: b10_lu,
            board_20cm_lu_count: b20_lu,
            board_30cm_lu_count: b30_lu,
            board_10cm_mean_ret: round_opt(b10_mean),
            board_20cm_mean_ret: round_opt(b20_mean),
            board_30cm_mean_ret: round_opt(b30_mean),
            csi300_ret: round_opt(csi300_ret),
            gz2000_ret: round_opt(gz2000_ret),
            dividend_ret: round_opt(dividend_ret),
            style_regime: style_regime.into(),
            style_reason,
        });

        MarketSentiment {
            max_limit_up_streak: max_streak,
            first_board_count,
            continuous_board_count,
            broken_limit_up_count,
            broken_board_rate: round_opt(broken_board_rate),
            big_loss_count,
            prev_limit_up_count,
            prev_limit_up_open_premium: round_opt(prev_limit_up_open_premium),
            prev_limit_up_close_ret: round_opt(prev_limit_up_close_ret),
            prev_limit_up_win_rate: round_opt(prev_limit_up_win_rate),
            prev_continuous_count,
            prev_continuous_close_ret: round_opt(prev_continuous_close_ret),
            prev_continuous_upgrade_rate: round_opt(prev_continuous_upgrade_rate),
            first_to_second_rate: round_opt(first_to_second_rate),
            broken_high_streak_avg_ret: round_opt(broken_high_streak_avg_ret),
            top30_amount_avg_ret: round_opt(top30_amount_avg_ret),
            top30_amount_win_rate: round_opt(top30_amount_win_rate),
            sentiment_stage: stage.into(),
            sentiment_stage_reason: reason,
            previous_stage: previous_stage_opt.map(str::to_string),
            inflection_node,
            prev_broken_repair_rate: round_opt(prev_broken_repair_rate),
            prev_broken_avg_ret: round_opt(prev_broken_avg_ret),
            prev_high_broken_rebound_rate: round_opt(prev_high_broken_rebound_rate),
            breakout_candidates,
            style_split,
            top30_clusters,
            ladder_stocks,
            theme_clusters,
            ladder_camps,
            broken_high_stocks,
            big_loss_stocks,
            anomaly_watch,
        }
    };

    // Rank CLS concepts by composite short-term Heat & Strength score (primary short-term view).
    let mut cls_by_heat = cls_all.clone();
    cls_by_heat.sort_by(|a, b| {
        let ha = a.heat.as_ref().map(|h| h.composite_score).unwrap_or(-1.0);
        let hb = b.heat.as_ref().map(|h| h.composite_score).unwrap_or(-1.0);
        let xa = a
            .heat
            .as_ref()
            .and_then(|h| h.weighted_excess_ret)
            .unwrap_or(-99.0);
        let xb = b
            .heat
            .as_ref()
            .and_then(|h| h.weighted_excess_ret)
            .unwrap_or(-99.0);
        hb.total_cmp(&ha)
            .then_with(|| xb.total_cmp(&xa))
            .then_with(|| {
                b.board_amount_billion_cny
                    .total_cmp(&a.board_amount_billion_cny)
            })
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    let top_hot_concepts: Vec<BoardLinkageSnapshot> = cls_by_heat
        .into_iter()
        .take(25)
        .enumerate()
        .map(|(i, mut c)| {
            c.rank = i + 1;
            c
        })
        .collect();
    let mainline_families = build_mainline_families(&top_hot_concepts);

    // P1-3: Detect emerging dark-line clues among strong stocks NOT explained by Top-12 hot concepts.
    let emerging_clues: Vec<EmergingDarkLineClue> = {
        let top12_codes: std::collections::HashSet<&str> = top_hot_concepts
            .iter()
            .take(12)
            .map(|b| b.board_code.as_str())
            .collect();
        let top12_names: std::collections::HashSet<String> = top_hot_concepts
            .iter()
            .take(12)
            .map(|b| b.board_name.clone())
            .collect();
        let mut top12_member_codes: std::collections::HashSet<&str> =
            std::collections::HashSet::new();
        for b in &cls_index.boards {
            if top12_codes.contains(b.board_code.as_str()) {
                for m in &b.members {
                    top12_member_codes.insert(m.code.as_str());
                }
            }
        }
        let indep_ladder_codes: std::collections::HashSet<&str> = sentiment
            .ladder_stocks
            .iter()
            .filter(|s| s.theme_evidence.as_deref() == Some("independent"))
            .map(|s| s.security_id.as_str())
            .collect();

        let mut ordered_snaps: Vec<&StockSnapshot> = stock_snaps.values().collect();
        ordered_snaps.sort_by(|a, b| a.code.cmp(&b.code));
        let mut cands = Vec::new();
        for st in ordered_snaps {
            if st.is_st {
                continue;
            }
            let is_strong = st.is_limit_up || st.daily_ret.is_some_and(|r| r >= 0.07);
            if !is_strong {
                continue;
            }
            let unexplained = !top12_member_codes.contains(st.code.as_str())
                || indep_ladder_codes.contains(st.code.as_str());
            if !unexplained {
                continue;
            }
            let mut niche_concepts = Vec::new();
            let mut assoc_descs = Vec::new();
            if let Some(mems) = stock_cls_memberships.get(&st.code) {
                for &(b_idx, _, _) in mems {
                    let bdef = &cls_index.boards[b_idx];
                    if !top12_codes.contains(bdef.board_code.as_str()) {
                        niche_concepts.push(bdef.board_name.clone());
                    }
                    if let Some(m) = bdef.members.iter().find(|x| x.code == st.code)
                        && !m.assoc_desc.trim().is_empty()
                    {
                        assoc_descs.push(m.assoc_desc.clone());
                    }
                }
            }
            let mut news_titles = stock_news_titles_today
                .get(&st.code)
                .cloned()
                .unwrap_or_default();
            if let Some(recent) = stock_news_titles_recent.get(&st.code) {
                for t in recent {
                    if news_titles.len() >= 6 {
                        break;
                    }
                    if !news_titles.contains(t) {
                        news_titles.push(t.clone());
                    }
                }
            }
            let first_seal_time = st
                .microstructure
                .as_ref()
                .and_then(|ms| ms.first_seal_time.clone());
            cands.push(DarkLineCandidate {
                stock: EmergingClueStock {
                    security_id: st.code.clone(),
                    security_name: st.name.clone(),
                    daily_ret: round_opt(st.daily_ret),
                    streak_days: st.streak_days,
                    is_limit_up: st.is_limit_up,
                    is_one_word: st.is_one_word_lu,
                    first_seal_time,
                    amount_yi: round6(st.amount_cny / 1e8),
                    turnover_pct: round_opt(st.turnover_pct),
                },
                niche_concepts,
                news_titles,
                assoc_descs,
            });
        }
        detect_emerging_dark_lines(&cands, &top12_names, 6)
    };

    // Rank CLS concepts strongest -> weakest by intraday return (kept as secondary toggle).
    cls_all.sort_by(|a, b| {
        b.board_ret
            .unwrap_or(-99.0)
            .total_cmp(&a.board_ret.unwrap_or(-99.0))
            .then_with(|| b.limit_up_count.cmp(&a.limit_up_count))
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    let top_strong_concepts: Vec<BoardLinkageSnapshot> = cls_all
        .iter()
        .take(25)
        .enumerate()
        .map(|(i, b)| {
            let mut c = b.clone();
            c.rank = i + 1;
            c
        })
        .collect();
    let top_weak_concepts: Vec<BoardLinkageSnapshot> = cls_all
        .iter()
        .rev()
        .take(12)
        .enumerate()
        .map(|(i, b)| {
            let mut c = b.clone();
            c.rank = i + 1;
            c
        })
        .collect();

    // Rank evening buzz concepts (15:00..as_of) by authority-weighted evening catalyst score
    // (T1=5.0 / T2=3.0 / T3=1.8 / T4=0.5 / Digest=0.2, with diminishing returns & hit-board dilution).
    // All evening boards stay eligible (positive baselines; clarifications keep presence & factual tags).
    let top_evening_tier = |b: &BoardLinkageSnapshot| -> AuthorityTier {
        b.latest_news
            .iter()
            .filter(|n| n.session_phase == "evening_after_close")
            .filter_map(|n| n.authority_tier)
            .max()
            .unwrap_or(AuthorityTier::Digest)
    };
    let mut evening_candidates: Vec<BoardLinkageSnapshot> = cls_all
        .iter()
        .filter(|b| b.evening_news_count > 0)
        .cloned()
        .collect();
    evening_candidates.sort_by(|a, b| {
        b.evening_catalyst_weight
            .unwrap_or(0.0)
            .total_cmp(&a.evening_catalyst_weight.unwrap_or(0.0))
            .then_with(|| top_evening_tier(b).cmp(&top_evening_tier(a)))
            .then_with(|| b.evening_b_count.cmp(&a.evening_b_count))
            .then_with(|| b.evening_news_count.cmp(&a.evening_news_count))
            .then_with(|| {
                b.board_ret
                    .unwrap_or(-99.0)
                    .total_cmp(&a.board_ret.unwrap_or(-99.0))
            })
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    let evening_buzz_concepts: Vec<BoardLinkageSnapshot> = evening_candidates
        .into_iter()
        .take(15)
        .enumerate()
        .map(|(i, mut b)| {
            b.rank = i + 1;
            b
        })
        .collect();

    // Rank all 31 Shenwan official industries strongest -> weakest
    sw_all.sort_by(|a, b| {
        b.board_ret
            .unwrap_or(-99.0)
            .total_cmp(&a.board_ret.unwrap_or(-99.0))
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    let all_sw_industries: Vec<BoardLinkageSnapshot> = sw_all
        .into_iter()
        .enumerate()
        .map(|(i, mut b)| {
            b.rank = i + 1;
            b
        })
        .collect();

    // Build 4-quadrant linkage summary pills from CLS concepts
    let to_pill = |b: &BoardLinkageSnapshot| -> QuadrantBoardPill {
        let top_stock_summary = b
            .top_stocks
            .iter()
            .take(3)
            .map(|s| {
                let r = s
                    .daily_ret
                    .map(|v| format!("{:+.1}%", v * 100.0))
                    .unwrap_or_else(|| "-".into());
                format!("{}{}", s.security_name, r)
            })
            .collect::<Vec<_>>()
            .join(" / ");
        let headline_excerpt = b
            .latest_news
            .first()
            .map(|n| n.title.clone())
            .unwrap_or_else(|| "当日无直接匹配新闻".into());
        QuadrantBoardPill {
            track: b.track,
            board_code: b.board_code.clone(),
            board_name: b.board_name.clone(),
            board_ret: b.board_ret,
            excess_ret: b.excess_ret,
            pre_ret_3d: b.pre_ret_3d,
            limit_up_count: b.limit_up_count,
            daytime_news_count: b.daytime_news_count,
            evening_news_count: b.evening_news_count,
            evening_b_count: b.evening_b_count,
            evening_catalyst_weight: b.evening_catalyst_weight,
            top_authority_tier: b.top_authority_tier,
            policy_backing_label: b.policy_backing_label.clone(),
            front_run_risk: b.front_run_risk,
            top_stock_summary,
            headline_excerpt,
        }
    };

    let resonance_leaders: Vec<QuadrantBoardPill> = cls_all
        .iter()
        .filter(|b| b.board_ret.is_some_and(|r| r >= 0.015) && b.daytime_news_count > 0)
        .take(8)
        .map(to_pill)
        .collect();
    let pure_capital_movers: Vec<QuadrantBoardPill> = cls_all
        .iter()
        .filter(|b| b.board_ret.is_some_and(|r| r >= 0.015) && b.daytime_news_count == 0)
        .take(8)
        .map(to_pill)
        .collect();
    let mut silent_cands: Vec<&BoardLinkageSnapshot> = cls_all
        .iter()
        .filter(|b| b.daytime_b_count > 0 && b.excess_ret.is_some_and(|e| e <= 0.003))
        .collect();
    silent_cands.sort_by(|a, b| {
        b.daytime_b_count.cmp(&a.daytime_b_count).then_with(|| {
            a.excess_ret
                .unwrap_or(0.0)
                .total_cmp(&b.excess_ret.unwrap_or(0.0))
        })
    });
    let silent_news_concepts: Vec<BoardLinkageSnapshot> = silent_cands
        .iter()
        .take(10)
        .enumerate()
        .map(|(i, b)| {
            let mut c = (*b).clone();
            c.rank = i + 1;
            c
        })
        .collect();
    let news_silent_or_fade: Vec<QuadrantBoardPill> =
        silent_cands.into_iter().take(8).map(to_pill).collect();
    let evening_watch: Vec<QuadrantBoardPill> =
        evening_buzz_concepts.iter().take(8).map(to_pill).collect();

    let quadrants = LinkageQuadrants {
        resonance_leaders,
        pure_capital_movers,
        news_silent_or_fade,
        evening_watch,
    };

    // Synthesize crisp executive summary bullets
    let pct = |v: Option<f64>| match v {
        Some(x) => format!("{:+.2}%", x * 100.0),
        None => "N/A".into(),
    };
    let mut summary_bullets = vec![format!(
        "全市场脉搏（行情日 {}，复盘截止 {}）：上涨 {} / 下跌 {} / 平 {}，近似涨停 {} 家、跌停 {} 家，全A等权均值 {}（中位数 {}），全市场成交额 {:.0} 亿元。",
        market_session_date,
        as_of_shanghai,
        market_pulse.up_count,
        market_pulse.down_count,
        market_pulse.flat_count,
        market_pulse.limit_up_approx_count,
        market_pulse.limit_down_approx_count,
        pct(market_pulse.equal_weight_mean_ret),
        pct(market_pulse.median_ret),
        market_pulse.total_amount_billion_cny,
    )];
    if !top_hot_concepts.is_empty() {
        let hot5: Vec<String> = top_hot_concepts
            .iter()
            .take(5)
            .map(|b| {
                let hs = b
                    .heat
                    .as_ref()
                    .map(|h| format!("{:.1}", h.composite_score))
                    .unwrap_or_else(|| "-".into());
                let wex = b
                    .heat
                    .as_ref()
                    .and_then(|h| h.weighted_excess_ret)
                    .or(b.excess_ret);
                let ar = b
                    .board_amount_ratio_20d
                    .map(|v| format!("量比{v:.1}x"))
                    .unwrap_or_default();
                format!(
                    "{}（热度{}，偏离{}，{}，涨停{}家）",
                    b.board_name,
                    hs,
                    pct(wex),
                    ar,
                    b.limit_up_count
                )
            })
            .collect();
        summary_bullets.push(format!("今日短线主线热度 Top5：{}。", hot5.join("；")));
    }
    if !top_strong_concepts.is_empty() {
        let top5: Vec<String> = top_strong_concepts
            .iter()
            .take(5)
            .map(|b| {
                format!(
                    "{}（{}，涨停{}家，新闻{}条）",
                    b.board_name,
                    pct(b.board_ret),
                    b.limit_up_count,
                    b.daytime_news_count + b.evening_news_count
                )
            })
            .collect();
        summary_bullets.push(format!("今日涨幅居前概念 Top5：{}。", top5.join("；")));
    }
    if !all_sw_industries.is_empty() {
        let sw5: Vec<String> = all_sw_industries
            .iter()
            .take(5)
            .map(|b| format!("{}（{}）", b.board_name, pct(b.board_ret)))
            .collect();
        summary_bullets.push(format!("申万一级行业 Top5：{}。", sw5.join("；")));
    }
    if !evening_buzz_concepts.is_empty() {
        let ev5: Vec<String> = evening_buzz_concepts
            .iter()
            .take(5)
            .map(|b| {
                let warn = if b.front_run_risk {
                    "[已抢跑警戒]"
                } else {
                    ""
                };
                let tier_tag = b
                    .top_authority_tier
                    .filter(|t| *t >= AuthorityTier::T3)
                    .map(|t| format!("[{}]", t.short_label()))
                    .unwrap_or_default();
                let w_str = b
                    .evening_catalyst_weight
                    .map(|w| format!("权重{w:.1}·"))
                    .unwrap_or_default();
                let clar_str = if b.clarification_count > 0 {
                    format!("·含{}澄清", b.clarification_count)
                } else {
                    String::new()
                };
                format!(
                    "{}{}{warn}（{w_str}晚间{}条/{}B{clar_str}，近3日{}）",
                    b.board_name,
                    tier_tag,
                    b.evening_news_count,
                    b.evening_b_count,
                    pct(b.pre_ret_3d)
                )
            })
            .collect();
        summary_bullets.push(format!(
            "盘后 15:00 至 {} 晚间最新发酵板块：{}。",
            as_of_sh.format("%H:%M"),
            ev5.join("；")
        ));
    }

    let node_bit = sentiment
        .inflection_node
        .as_deref()
        .map(|n| format!("·节点[{n}]"))
        .unwrap_or_default();
    let style_bit = sentiment
        .style_split
        .as_ref()
        .map(|sp| {
            format!(
                "；风格【{}】（10cm停{}/20cm停{}）",
                sp.style_regime, sp.board_10cm_lu_count, sp.board_20cm_lu_count
            )
        })
        .unwrap_or_default();
    summary_bullets.push(format!(
        "短线情绪周期【{}{}】：非ST最高 {} 连板（首板 {} / 连板 {}），炸板 {} 家（炸板率 {}），大面 {} 家；昨涨停今日平均 {}（开盘 {}），成交前30核心均值 {}{}。",
        sentiment.sentiment_stage,
        node_bit,
        sentiment.max_limit_up_streak,
        sentiment.first_board_count,
        sentiment.continuous_board_count,
        sentiment.broken_limit_up_count,
        sentiment
            .broken_board_rate
            .map(|r| format!("{:.0}%", r * 100.0))
            .unwrap_or_else(|| "-".into()),
        sentiment.big_loss_count,
        pct(sentiment.prev_limit_up_close_ret),
        pct(sentiment.prev_limit_up_open_premium),
        pct(sentiment.top30_amount_avg_ret),
        style_bit,
    ));
    if !sentiment.top30_clusters.is_empty() {
        let c_bits: Vec<String> = sentiment
            .top30_clusters
            .iter()
            .take(4)
            .map(|c| {
                format!(
                    "{}({}只/{:.0}亿/{})",
                    c.industry,
                    c.count,
                    c.total_amount_yi,
                    pct(c.avg_ret)
                )
            })
            .collect();
        summary_bullets.push(format!("成交前30容量资金聚类：{}。", c_bits.join("；")));
    }
    if !mainline_families.is_empty() {
        let f_bits: Vec<String> = mainline_families
            .iter()
            .take(4)
            .map(|f| {
                let subs = if f.member_boards.len() > 1 {
                    format!("含{}", f.member_boards[1..].join("/"))
                } else {
                    "独立主线".into()
                };
                format!(
                    "{}族（{subs}，去重涨停{}家·高{}板·龙头{}）",
                    f.family_name,
                    f.unique_limit_up_count,
                    f.max_streak,
                    f.top_leaders.first().map(String::as_str).unwrap_or("-")
                )
            })
            .collect();
        summary_bullets.push(format!("独立主线族去重归并：{}。", f_bits.join("；")));
    }
    if !sentiment.theme_clusters.is_empty() {
        let total_3p: usize = sentiment.theme_clusters.iter().map(|c| c.count_3plus).sum();
        let total_2p: usize = sentiment.theme_clusters.iter().map(|c| c.count_2plus).sum();
        let bits: Vec<String> = sentiment
            .theme_clusters
            .iter()
            .take(5)
            .map(|c| {
                if c.is_independent {
                    format!(
                        "独立逻辑（2板+{}家，最高{}板）",
                        c.count_2plus, c.max_streak
                    )
                } else {
                    format!(
                        "{}（{}2板+{}家·高{}板·板块{}涨停）",
                        c.theme_name,
                        if c.count_3plus > 0 {
                            format!("3板+{}家/", c.count_3plus)
                        } else {
                            String::new()
                        },
                        c.count_2plus,
                        c.max_streak,
                        c.board_limit_up_count
                    )
                }
            })
            .collect();
        summary_bullets.push(format!(
            "连板动态题材阵营（三层证据归因，3板+共{}家 / 2板+共{}家）：{}。",
            total_3p,
            total_2p,
            bits.join("；")
        ));
    }

    if !emerging_clues.is_empty() {
        let e_bits: Vec<String> = emerging_clues
            .iter()
            .take(3)
            .map(|c| {
                let cands = if c.actionable_candidates.is_empty() {
                    String::new()
                } else {
                    format!("·载体{}", c.actionable_candidates.join("/"))
                };
                format!(
                    "{}（{}只/停{}{cands}）",
                    c.clue_phrase, c.stock_count, c.limit_up_count
                )
            })
            .collect();
        summary_bullets.push(format!(
            "暗线萌芽线索（探索性·未进主线前12的共振强股）：{}。",
            e_bits.join("；")
        ));
    }

    let mut brief = DailyLinkageBrief {
        version: DAILY_BRIEF_VERSION.into(),
        report_date,
        market_session_date,
        is_trading_day,
        as_of,
        as_of_shanghai,
        total_news_scanned,
        daytime_news_total,
        evening_news_total,
        market_pulse,
        sentiment: Some(sentiment),
        quadrants,
        mainline_families,
        emerging_clues,
        concept_catalog_updated_at: None,
        top_hot_concepts,
        top_strong_concepts,
        top_weak_concepts,
        all_sw_industries,
        evening_buzz_concepts,
        silent_news_concepts,
        summary_bullets,
        disclosures: vec![
            "exploratory_post_close_linkage: 每日盘后联动复盘仅用于客观研究，不构成投资建议。".into(),
            "exploratory_heat_score: 板块主线热度分(0-100)为基于当日截面分位数的探索性盘面热度与强度综合指标（含相对大盘偏离、持续放量资金、龙头高度、高位承接韧性与消息催化5维白盒拆解），尚未完成跨周期样本外统计校准，仅作短线复盘排序参考。".into(),
            "anomaly_monitor_notice: 10日(+100%)/30日(+200%)严重异动监测基于日线收盘与最接近宽基指数计算（科创板使用官方科创综指000680.SH，其余板块为近似基准），实际触发以沪深北交易所官方公告为准。".into(),
            "concept_snapshot: 财联社概念成分基于公开概念快照，申万31行业使用官方历史指数对照。".into(),
        ],
        content_hash: String::new(),
    };
    brief.content_hash = compute_brief_hash(&brief)?;
    Ok(brief)
}
