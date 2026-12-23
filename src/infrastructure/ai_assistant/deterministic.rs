//! Deterministic white-box fallback renderers when external LLM is unconfigured or fails.
use super::hitl::DesensitizedLedgerSummary;
use crate::domain::daily_brief::CompactDailyBriefSummary;

pub fn render_deterministic_brief_commentary(summary: &CompactDailyBriefSummary) -> Vec<String> {
    let mp = &summary.market_pulse;
    let ml = &summary.macro_lights;
    let mean_pct = mp
        .equal_weight_mean_ret
        .map(|r| format!("{:+.2}%", r * 100.0))
        .unwrap_or_else(|| "—".into());

    let mut chunks = Vec::new();
    chunks.push(format!(
        "### 一、宏观三灯与仓位边界（{}）\n\
         - 全市场涨跌家数：**{} 涨 / {} 跌**，等权均涨 **{}**，两市成交 **{:.1} 亿**，涨停 **{}** 家 / 跌停 **{}** 家。\n\
         - 情绪阶段：**{}**（最高连板 **{} 板**）；三灯状态：量能【{}】· 情绪【{}】· 主线【{}】。\n\
         - 交易宪章仓位上限：**{}**（最高仓位上限 **{}%**，仅供纪律约束，不构成买卖建议）。\n\n",
        summary.report_date,
        mp.up_count,
        mp.down_count,
        mean_pct,
        mp.total_amount_billion_cny,
        mp.limit_up_count,
        mp.limit_down_count,
        summary.sentiment_stage,
        summary.max_limit_up_streak,
        ml.volume_label,
        ml.emotion_label,
        ml.mainline_label,
        ml.charter_tier,
        ml.position_cap_pct,
    ));

    let mut ml_lines = String::from("### 二、核心主线热度与排雷结构\n");
    if summary.top_mainlines.is_empty() {
        ml_lines.push_str("- 当日无满足前排热度阈值的概念主线。\n\n");
    } else {
        for m in summary.top_mainlines.iter().take(5) {
            let ret_s = m
                .board_ret
                .map(|r| format!("{:+.2}%", r * 100.0))
                .unwrap_or_else(|| "—".into());
            let trap_tag = match m.trap_verdict.as_str() {
                "clean" => "排雷稳健",
                "watch" => "留意分歧",
                other => other,
            };
            let leaders = if m.leaders.is_empty() {
                "—".into()
            } else {
                m.leaders.join(" / ")
            };
            ml_lines.push_str(&format!(
                "- **#{} {}**（热度 {:.1} · 涨幅 {} · 涨停 {} 家 · 成交 {:.1} 亿 · {}）：核心载体 {}\n",
                m.rank,
                m.board_name,
                m.heat_score,
                ret_s,
                m.limit_up_count,
                m.amount_billion_cny,
                trap_tag,
                leaders
            ));
        }
        ml_lines.push('\n');
    }
    chunks.push(ml_lines);

    let mut wl_lines = String::from("### 三、明日观察清单与暗线萌芽\n");
    if summary.next_day_watchlist.is_empty() {
        wl_lines
            .push_str("- 当前三灯或主线门禁下无观察载体（防守/无主线期严守空仓或观察纪律）。\n");
    } else {
        for w in summary.next_day_watchlist.iter().take(6) {
            let seal = w
                .first_seal_time
                .as_deref()
                .map(|t| format!(" · 首封 {t}"))
                .unwrap_or_default();
            wl_lines.push_str(&format!(
                "- [{}] **{} ({})** · 所属 {} · {}板{}：{}\n",
                w.slot_label,
                w.security_name,
                w.security_id,
                w.board_name,
                w.streak_days,
                seal,
                w.watch_note
            ));
        }
    }
    if !summary.emerging_clues.is_empty() {
        wl_lines.push_str("\n**探索性暗线萌芽（未校准，仅观察追踪）**：\n");
        for c in summary.emerging_clues.iter().take(4) {
            let cands = if c.actionable_candidates.is_empty() {
                "待观察换手载体".into()
            } else {
                c.actionable_candidates.join(" / ")
            };
            wl_lines.push_str(&format!(
                "- {}（{} · 强股 {} / 涨停 {}）：{}\n",
                c.clue_phrase, c.clue_source, c.stock_count, c.limit_up_count, cands
            ));
        }
    }
    wl_lines.push('\n');
    chunks.push(wl_lines);

    let mut disc_lines = String::from("### 四、合规边界与口径披露\n");
    for d in summary.disclosures.iter().take(4) {
        disc_lines.push_str(&format!("- {d}\n"));
    }
    disc_lines.push_str(
        "- 本讲评严格基于盘后白盒封存事实生成（离线确定性摘要模式），不构成次日涨跌预测、目标价或任何买卖推荐。\n",
    );
    chunks.push(disc_lines);
    chunks
}

pub fn render_deterministic_ledger_coach(summary: &DesensitizedLedgerSummary) -> Vec<String> {
    let mut chunks = Vec::new();
    let comp_wr = summary
        .compliant_win_rate
        .map(|v| format!("{:.1}%", v * 100.0))
        .unwrap_or_else(|| "—".into());
    let comp_pf = summary
        .compliant_profit_factor
        .map(|v| format!("{v:.2}"))
        .unwrap_or_else(|| "—".into());
    let vio_wr = summary
        .violated_win_rate
        .map(|v| format!("{:.1}%", v * 100.0))
        .unwrap_or_else(|| "—".into());
    let vio_pf = summary
        .violated_profit_factor
        .map(|v| format!("{v:.2}"))
        .unwrap_or_else(|| "—".into());

    chunks.push(format!(
        "### 一、交易宪章阶段体检结论（{}）\n\
         - 统计区间：**{}** · 闭环交易 **{}** 笔 · 晋级裁决：**{}**（{}）。\n\
         - 合规 vs 破戒结构：完全合规 **{}** 笔（胜率 **{}** · PF **{}**） vs 破戒 **{}** 笔（胜率 **{}** · PF **{}**），严重破戒 **{}** 笔（占比 **{:.1}%**）。\n\n",
        summary.stage_name,
        summary.date_range,
        summary.closed_trade_count,
        if summary.all_gates_passed {
            "晋级达标"
        } else {
            "留在当前档"
        },
        summary.verdict,
        summary.compliant_count,
        comp_wr,
        comp_pf,
        summary.violated_count,
        vio_wr,
        vio_pf,
        summary.severe_violation_trades,
        summary.severe_violation_rate * 100.0,
    ));

    let mut gate_lines = String::from("### 二、晋级闸门与高频破戒项\n");
    for g in &summary.gate_summaries {
        gate_lines.push_str(&format!(
            "- [{}] **{}**：当前 {}（门槛：{}）\n",
            if g.passed { "PASS" } else { "FAIL" },
            g.label,
            g.value_text,
            g.threshold_text
        ));
    }
    if summary.top_violations.is_empty() {
        gate_lines.push_str("- 本区间未出现严重/中度破戒记录，请继续保持执行一致性。\n\n");
    } else {
        gate_lines.push_str("\n**主要破戒分布（按频次）**：\n");
        for v in summary.top_violations.iter().take(6) {
            let sev = if v.severity == "severe" {
                "严重禁令"
            } else {
                "中度偏差"
            };
            gate_lines.push_str(&format!(
                "- [{}] {}：触发 **{}** 笔\n",
                sev, v.category, v.count
            ));
        }
        gate_lines.push('\n');
    }
    chunks.push(gate_lines);

    let mut struct_lines = String::from("### 三、时段与买点执行结构提示\n");
    for tw in summary.time_window_stats.iter().take(5) {
        let wr = tw
            .win_rate
            .map(|v| format!("{:.1}%", v * 100.0))
            .unwrap_or_else(|| "—".into());
        let ar = tw
            .avg_ret
            .map(|v| format!("{:+.2}%", v * 100.0))
            .unwrap_or_else(|| "—".into());
        struct_lines.push_str(&format!(
            "- 时段 **{}**：{} 笔 · 胜率 {} · 均收益 {}\n",
            tw.label, tw.count, wr, ar
        ));
    }
    for es in summary.entry_style_stats.iter().take(5) {
        let wr = es
            .win_rate
            .map(|v| format!("{:.1}%", v * 100.0))
            .unwrap_or_else(|| "—".into());
        let ar = es
            .avg_ret
            .map(|v| format!("{:+.2}%", v * 100.0))
            .unwrap_or_else(|| "—".into());
        struct_lines.push_str(&format!(
            "- 买点 **{}**：{} 笔 · 胜率 {} · 均收益 {}\n",
            es.label, es.count, wr, ar
        ));
    }
    struct_lines.push_str(
        "\n### 四、隐私与合规声明\n\
         - 本分析仅依据脱敏汇总指标生成（未记录个股流水与资金数额），严格用于个人交易行为与风控纪律复盘，不构成任何选股或买卖建议。\n",
    );
    chunks.push(struct_lines);
    chunks
}

// ==================== Real-Time NDJSON Stream & OpenAI SSE Client ====================
