//! Guardian finishing pass and `SignalScorecardResponse` assembly.
use super::{
    guardian::{BucketAcc, GuardianFinishCtx},
    types::{
        RecentSignalCase, ScorecardDaySummary, ScorecardRegimeFilter, SignalScorecardResponse,
    },
};

pub(super) struct ScorecardAccBundle<'a> {
    pub window_days: usize,
    pub regime: ScorecardRegimeFilter,
    pub days_asc: &'a [ScorecardDaySummary],
    pub base_disclosure: &'static str,
    pub price_outcomes_available: bool,
    pub total_board_signals: usize,
    pub total_carrier_signals: usize,
    pub matched_sessions: usize,
    pub matched_minute_sessions: usize,
    pub recent_sessions_matched: usize,
    pub recent_minute_matched: usize,
    pub baseline_sessions_matched: usize,
    pub recent_cases: Vec<RecentSignalCase>,
    pub m_clean_startup: BucketAcc,
    pub m_all: BucketAcc,
    pub m_startup: BucketAcc,
    pub m_late: BucketAcc,
    pub m_clean: BucketAcc,
    pub m_hdiv: BucketAcc,
    pub m_trap: BucketAcc,
    pub m_big: BucketAcc,
    pub m_small: BucketAcc,
    pub e_t12: BucketAcc,
    pub e_t34: BucketAcc,
    pub e_low: BucketAcc,
    pub e_front: BucketAcc,
    pub c_startup_2b_core: BucketAcc,
    pub c_anchor_turn: BucketAcc,
    pub c_early_turn: BucketAcc,
    pub c_mid_turn: BucketAcc,
    pub c_late_raid: BucketAcc,
    pub c_one_word: BucketAcc,
    pub c_20cm: BucketAcc,
    pub c_streak_safe: BucketAcc,
    pub c_streak_anom: BucketAcc,
}

pub(super) fn finalize_scorecard_response(b: ScorecardAccBundle<'_>) -> SignalScorecardResponse {
    let ScorecardAccBundle {
        window_days,
        regime,
        days_asc,
        base_disclosure,
        price_outcomes_available,
        total_board_signals,
        total_carrier_signals,
        matched_sessions,
        matched_minute_sessions,
        recent_sessions_matched,
        recent_minute_matched,
        baseline_sessions_matched,
        mut recent_cases,
        m_clean_startup,
        m_all,
        m_startup,
        m_late,
        m_clean,
        m_hdiv,
        m_trap,
        m_big,
        m_small,
        e_t12,
        e_t34,
        e_low,
        e_front,
        c_startup_2b_core,
        c_anchor_turn,
        c_early_turn,
        c_mid_turn,
        c_late_raid,
        c_one_word,
        c_20cm,
        c_streak_safe,
        c_streak_anom,
    } = b;

    recent_cases.reverse();
    let static_catalog_note = "概念成员归属沿用最新财联社细分概念快照（存在概念词典静态回溯偏差），价格/连板/异动/情绪与收益兑现严格时点无未来函数。";
    let disclosure = if matched_minute_sessions < matched_sessions {
        format!(
            "{base_disclosure} 分钟线首封/尾盘识别覆盖 {matched_minute_sessions}/{matched_sessions} 个交易日（缺失年份保持未知不补0，且不纳入需分钟验证的精选载体桶）；{static_catalog_note}"
        )
    } else {
        format!("{base_disclosure} {static_catalog_note}")
    };

    let board_g_ctx = GuardianFinishCtx {
        recent_sessions: recent_sessions_matched,
        baseline_sessions: baseline_sessions_matched,
        incomplete_data: !price_outcomes_available,
    };
    let carrier_g_ctx = GuardianFinishCtx {
        recent_sessions: recent_sessions_matched,
        baseline_sessions: baseline_sessions_matched,
        incomplete_data: !price_outcomes_available
            || (recent_sessions_matched > 0 && recent_minute_matched < recent_sessions_matched),
    };

    SignalScorecardResponse {
        window_days,
        regime_filter: regime.as_str().to_string(),
        evaluated_sessions: matched_sessions,
        minute_sessions: matched_minute_sessions,
        date_from: days_asc.first().map(|b| b.market_session_date),
        date_to: days_asc.last().map(|b| b.market_session_date),
        price_outcomes_available,
        total_board_signals,
        total_carrier_signals,
        mainline_buckets: vec![
            m_clean_startup.finish(
                "mainline_clean_startup",
                "首选方向：启动初期 + 排雷稳健",
                "前第2日未入前10且承接稳健的新启动核心主线",
                board_g_ctx,
            ),
            m_all.finish(
                "mainline_all",
                "主线 Top5（全量基准）",
                "全部前5热度板块",
                board_g_ctx,
            ),
            m_startup.finish(
                "mainline_startup",
                "启动初期（首日/第2日新晋）",
                "前第2日未入前10的新启动主线",
                board_g_ctx,
            ),
            m_late.finish(
                "mainline_late",
                "高位连榜（连续≥3日）",
                "已连续2日以上在前10的高位主线",
                board_g_ctx,
            ),
            m_clean.finish(
                "mainline_clean",
                "排雷：承接稳健",
                "trap=clean",
                board_g_ctx,
            ),
            m_hdiv.finish(
                "mainline_hdiv",
                "排雷：主线健康分歧",
                "trap=healthy_divergence",
                board_g_ctx,
            ),
            m_trap.finish(
                "mainline_trap",
                "排雷：脉冲证伪警示",
                "trap=trap_warning",
                board_g_ctx,
            ),
            m_big.finish(
                "mainline_big",
                "容量：核心主线 (≥150亿)",
                "大资金容量方向",
                board_g_ctx,
            ),
            m_small.finish(
                "mainline_small",
                "容量：中小支线 (<150亿)",
                "小微支线参照",
                board_g_ctx,
            ),
        ],
        evening_buckets: vec![
            e_front.finish(
                "eve_front",
                "晚间催化：叠盘面先动 (3日≥6%)",
                "盘面已有资金先动+晚间催化共振（2年实证优于纯冷门）",
                board_g_ctx,
            ),
            e_low.finish(
                "eve_low",
                "晚间催化：纯低位冷门 (<6%)",
                "脱离盘面资金的纯晚间消息（需次日竞价验证，勿盲追）",
                board_g_ctx,
            ),
            e_t12.finish(
                "eve_t12",
                "晚间催化：T1/T2 顶层部委",
                "权威政策消息（需配合盘面资金与次日竞价确认）",
                board_g_ctx,
            ),
            e_t34.finish(
                "eve_t34",
                "晚间催化：T3/T4 常规消息",
                "常规产业/公司快讯（参照组）",
                board_g_ctx,
            ),
        ],
        carrier_buckets: vec![
            c_startup_2b_core.finish(
                "carrier_startup_2b_core",
                "首选载体：启动稳健主线·2板换手",
                "启动初期且排雷稳健主线内，异动安全的可买2板换手核心",
                carrier_g_ctx,
            ),
            c_anchor_turn.finish(
                "carrier_anchor_turnover",
                "≥2板一字锚·早盘/连板次强换手",
                "同板块有≥2板一字高度锚时，早盘(≤10:00)或≥2板安全换手次强（剔除1板一字与盘中后排）",
                carrier_g_ctx,
            ),
            c_early_turn.finish(
                "carrier_early_turnover",
                "早盘硬封换手 (≤10:00)",
                "早盘半小时内换手封板（剔除一字与尾盘）",
                carrier_g_ctx,
            ),
            c_mid_turn.finish(
                "carrier_mid_steady",
                "盘中稳封 (10:01–14:14)",
                "盘中正常时段换手封板",
                carrier_g_ctx,
            ),
            c_late_raid.finish(
                "carrier_late_raid",
                "尾盘偷袭 (≥14:15)",
                "尾盘拉板脉冲（防次日低开兑现）",
                carrier_g_ctx,
            ),
            c_one_word.finish(
                "carrier_one_word",
                "一字顶板（买不到·情绪锚）",
                "全天缩量顶一字，仅作板块强度参照",
                board_g_ctx,
            ),
            c_20cm.finish(
                "carrier_20cm",
                "20cm/30cm 换手弹性先锋",
                "创业板/科创板/北交所换手涨停标的",
                board_g_ctx,
            ),
            c_streak_safe.finish(
                "carrier_streak_safe",
                "连板载体：异动安全空间",
                "2板+且距10日/30日严重异动红线安全",
                board_g_ctx,
            ),
            c_streak_anom.finish(
                "carrier_streak_anom",
                "连板载体：临近/已触异动",
                "2板+且临近或触发严重异动红线",
                board_g_ctx,
            ),
        ],
        recent_cases,
        disclosure,
    }
}
