//! Stage 5 (part 2): Executive summary synthesis and final hash-sealed `DailyLinkageBrief` assembly.
use super::rankings_and_clues::RankedViewsOutput;
use crate::domain::{
    daily_brief::{
        DAILY_BRIEF_VERSION, DailyLinkageBrief, MarketPulse, MarketSentiment, compute_brief_hash,
    },
    error::Result,
    news_scoring::AuthorityTier,
};
use chrono::{DateTime, NaiveDate, Utc};

#[allow(clippy::too_many_arguments)]
pub(super) fn synthesize_summary_and_seal_brief(
    report_date: NaiveDate,
    market_session_date: NaiveDate,
    is_trading_day: bool,
    as_of: DateTime<Utc>,
    as_of_shanghai: String,
    total_news_scanned: usize,
    daytime_news_total: usize,
    evening_news_total: usize,
    market_pulse: MarketPulse,
    sentiment: MarketSentiment,
    views: RankedViewsOutput,
) -> Result<DailyLinkageBrief> {
    let RankedViewsOutput {
        mainline_families,
        emerging_clues,
        top_hot_concepts,
        top_strong_concepts,
        top_weak_concepts,
        all_sw_industries,
        evening_buzz_concepts,
        silent_news_concepts,
        quadrants,
    } = views;
    let as_of_sh = as_of.with_timezone(&chrono_tz::Asia::Shanghai);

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
