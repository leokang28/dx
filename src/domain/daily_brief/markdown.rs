//! Self-contained Chinese Markdown renderer for post-close daily linkage briefs.
use super::*;
use crate::domain::news_scoring::{AuthorityTier, NoticeFlag};
use std::collections::BTreeSet;

/// Render a clean, self-contained Chinese Markdown evening report suitable for archiving or messaging.
pub fn render_daily_brief_markdown(b: &DailyLinkageBrief) -> String {
    let pct = |v: Option<f64>| match v {
        Some(x) => format!("{:+.2}%", x * 100.0),
        None => "-".into(),
    };
    let mut out = String::new();
    out.push_str(&format!(
        "# DX v2 每日盘后个股·板块·消息联动复盘（{}）\n\n",
        b.report_date
    ));
    out.push_str(&format!(
        "- **行情交易日**：`{}`（{}）\n- **复盘截止时点（上海）**：`{}`\n- **扫描终稿新闻**：{} 条（当日盘中催化 {} 条 / 盘后晚间发酵 {} 条）\n\n",
        b.market_session_date,
        if b.is_trading_day { "正常交易日" } else { "休市日·沿用最近交易日行情" },
        b.as_of_shanghai,
        b.total_news_scanned,
        b.daytime_news_total,
        b.evening_news_total
    ));

    out.push_str("## 一、核心摘要\n\n");
    let charter = evaluate_charter_position_tier(b);
    out.push_str(&format!(
        "- **交易宪章 v1.0 仓位档位**：`{}`（{}）— {}；主买窗口 `09:30–10:00`，`10:30–14:30` 只卖不买。\n",
        charter.label, charter.reason, charter.exit_rule
    ));
    for line in &b.summary_bullets {
        out.push_str(&format!("- {line}\n"));
    }

    let global_wl = build_next_day_watchlist(b);
    if !global_wl.is_empty() {
        out.push_str("\n### 明日重点盯盘自选清单（聚焦核心，剔除尾盘偷袭与异动红线）\n\n");
        let mut wl_seen: BTreeSet<&str> = BTreeSet::new();
        let mut wl_boards: Vec<&str> = Vec::new();
        for w in &global_wl {
            wl_seen.insert(w.security_id.as_str());
            if !wl_boards.contains(&w.board_name.as_str()) {
                wl_boards.push(w.board_name.as_str());
            }
            let st_s = if w.streak_days >= 2 {
                format!("·{}板", w.streak_days)
            } else if w.streak_days == 1 {
                "·首板".to_string()
            } else {
                String::new()
            };
            let ft_s = w
                .first_seal_time
                .as_deref()
                .map(|t| format!("·{t}"))
                .unwrap_or_default();
            let r5_s = w
                .ret_5d_bps
                .map(|bps| format!("·5日{:+.1}%", bps as f64 / 100.0))
                .unwrap_or_default();
            out.push_str(&format!(
                "- **[{} · {}]** {} ({}{}{}{}) — {}\n",
                w.board_name,
                w.slot_label,
                w.security_name,
                w.security_id,
                st_s,
                ft_s,
                r5_s,
                w.watch_note
            ));
        }
    }

    if !b.market_pulse.major_indices.is_empty() {
        out.push_str("\n### 主要宽基指数\n\n| 指数 | 收盘 | 涨跌幅 | 成交额(亿元) |\n| --- | ---: | ---: | ---: |\n");
        for idx in &b.market_pulse.major_indices {
            out.push_str(&format!(
                "| {} ({}) | {:.2} | {} | {} |\n",
                idx.name,
                idx.code,
                idx.close,
                pct(idx.daily_ret),
                idx.amount_billion_cny
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "-".into())
            ));
        }
    }

    let primary_list = if !b.top_hot_concepts.is_empty() {
        &b.top_hot_concepts
    } else {
        &b.top_strong_concepts
    };
    out.push_str("\n## 二、今日短线主线热度排名（Top 15）与板块核心标的\n\n");
    out.push_str("| 排名 | 概念板块 | 热度分 | 资金偏离 | 当日涨跌 | 20日量比 | 成交(亿) | 涨停 | 龙头5日 | 盘中/晚间新闻 |\n| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
    for c in primary_list.iter().take(15) {
        let warn = if c.front_run_risk { " ⚠抢跑" } else { "" };
        let hs = c
            .heat
            .as_ref()
            .map(|h| format!("{:.1}", h.composite_score))
            .unwrap_or_else(|| "-".into());
        let wex = c
            .heat
            .as_ref()
            .and_then(|h| h.weighted_excess_ret)
            .or(c.excess_ret);
        let top3_5d = c.heat.as_ref().and_then(|h| h.top3_ret_5d);
        let ar = c
            .board_amount_ratio_20d
            .map(|v| format!("{v:.2}x"))
            .unwrap_or_else(|| "-".into());
        out.push_str(&format!(
            "| {} | {}{} | {} | {} | {} | {} | {:.0} | {} | {} | {}/{} |\n",
            c.rank,
            c.board_name,
            warn,
            hs,
            pct(wex),
            pct(c.board_ret),
            ar,
            c.board_amount_billion_cny,
            c.limit_up_count,
            pct(top3_5d),
            c.daytime_news_count,
            c.evening_news_count,
        ));
    }

    out.push_str("\n## 三、前 5 大主线概念详细联动（板块内核心个股 + 最新相关消息）\n");
    for c in primary_list.iter().take(5) {
        out.push_str(&format!(
            "\n### #{}. {}（今日 {}，超额 {}，近3日 {}，涨停 {} 家{}）\n\n",
            c.rank,
            c.board_name,
            pct(c.board_ret),
            pct(c.excess_ret),
            pct(c.pre_ret_3d),
            c.limit_up_count,
            if !c.ignition_leaders.is_empty() {
                format!("，点火序：{}", c.ignition_leaders.join(" → "))
            } else {
                String::new()
            }
        ));
        let wl = select_board_watchlist(c);
        if !wl.is_empty() {
            out.push_str("**明日重点盯盘（聚焦 3–4 只）**：\n");
            for w in &wl {
                let st_s = if w.streak_days >= 2 {
                    format!("·{}板", w.streak_days)
                } else if w.streak_days == 1 {
                    "·首板".to_string()
                } else {
                    String::new()
                };
                let ft_s = w
                    .first_seal_time
                    .as_deref()
                    .map(|t| format!("·{t}"))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "- **[{}]** {} ({}{}{}) — {}\n",
                    w.slot_label, w.security_name, w.security_id, st_s, ft_s, w.watch_note
                ));
            }
            out.push('\n');
        }
        out.push_str("| 排名 | 股票 | 角色 | 收盘 | 今日涨跌 | 近3日 | 成交/换手 | 首封/流值 |\n| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: |\n");
        for s in c.top_stocks.iter().take(8) {
            let role_base = s
                .role_tag
                .as_deref()
                .or(if s.is_core { Some("★核心") } else { None })
                .unwrap_or("-");
            let drive_bit = if !s.co_themes.is_empty() {
                if s.primary_theme.as_deref() == Some(c.board_name.as_str()) {
                    format!("·双线+{}", s.co_themes[0])
                } else if let Some(pt) = s.primary_theme.as_deref() {
                    format!("·双线(主:{pt})")
                } else {
                    String::new()
                }
            } else if let Some(pt) = s.primary_theme.as_deref() {
                if pt == "独立逻辑" {
                    "·独立".to_string()
                } else if pt != c.board_name {
                    format!("·主:{pt}")
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            let role_txt = if drive_bit.is_empty() {
                role_base.to_string()
            } else if role_base == "-" {
                drive_bit.trim_start_matches('·').to_string()
            } else {
                format!("{role_base}{drive_bit}")
            };
            let amt_to = match s.turnover_pct {
                Some(t) => format!("{:.1}亿/{t:.1}%", s.amount_billion_cny),
                None => format!("{:.2}亿", s.amount_billion_cny),
            };
            let seal_fc = match (s.first_seal_time.as_deref(), s.float_cap_yi) {
                (Some(ft), Some(fc)) => format!("{ft}/{fc:.0}亿"),
                (Some(ft), None) => ft.to_string(),
                (None, Some(fc)) => format!("{fc:.0}亿"),
                (None, None) => s
                    .amount_ratio_20d
                    .map(|v| format!("{v:.2}x"))
                    .unwrap_or_else(|| "-".into()),
            };
            out.push_str(&format!(
                "| {} | {} ({}) | {} | {:.2} | {} | {} | {} | {} |\n",
                s.rank,
                s.security_name,
                s.security_id,
                role_txt,
                s.close,
                pct(s.daily_ret),
                pct(s.ret_3d),
                amt_to,
                seal_fc
            ));
        }
        if c.latest_news.is_empty() {
            out.push_str("\n- *当日无直接关键词匹配的新闻电报（偏向纯资金轮动/暗线异动）*\n");
        } else {
            out.push_str("\n**相关最新消息**：\n");
            for n in c.latest_news.iter().take(4) {
                let ph = if n.session_phase == "evening_after_close" {
                    "晚间"
                } else {
                    "盘中"
                };
                let tier_bit = n
                    .authority_tier
                    .map(|t| format!("|{}", t.short_label()))
                    .unwrap_or_default();
                let notice_bit = n
                    .notice_flag
                    .and_then(NoticeFlag::short_label)
                    .map(|lbl| format!("|{lbl}"))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "- `[{ph}{tier_bit}|{lvl}级{notice_bit}|{ts}]` {}\n",
                    n.title,
                    lvl = n.level,
                    ts = n.published_at_shanghai
                ));
            }
        }
    }

    out.push_str("\n## 四、申万 31 官方一级行业排名（Top 10）\n\n");
    out.push_str("| 排名 | 申万行业 | 指数涨跌 | 相对中证全指 | 上涨比 | 涨停 | 盘中/晚间新闻 | 领涨前2股 |\n| ---: | --- | ---: | ---: | ---: | ---: | ---: | --- |\n");
    for sw in b.all_sw_industries.iter().take(10) {
        let leaders = sw
            .top_stocks
            .iter()
            .take(2)
            .map(|s| format!("{}({})", s.security_name, pct(s.daily_ret)))
            .collect::<Vec<_>>()
            .join("、");
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {}/{} | {} |\n",
            sw.rank,
            sw.board_name,
            pct(sw.board_ret),
            pct(sw.excess_ret),
            sw.up_ratio
                .map(|v| format!("{:.0}%", v * 100.0))
                .unwrap_or_else(|| "-".into()),
            sw.limit_up_count,
            sw.daytime_news_count,
            sw.evening_news_count,
            leaders
        ));
    }

    if !b.evening_buzz_concepts.is_empty() {
        out.push_str(
            "\n## 五、盘后 15:00 至 21:00 晚间最新发酵板块（权威加权排序·次日观察线索）\n\n",
        );
        for ev in b.evening_buzz_concepts.iter().take(8) {
            let warn = if ev.front_run_risk {
                " **[⚠ 近3日已涨>=6%，谨防提前抢跑兑现]**"
            } else {
                ""
            };
            let tier_tag = ev
                .top_authority_tier
                .filter(|t| *t >= AuthorityTier::T3)
                .map(|t| format!(" `{}`", t.short_label()))
                .unwrap_or_default();
            let backing_tag = ev
                .policy_backing_label
                .as_deref()
                .map(|lbl| format!(" `[政策背书:{lbl}]`"))
                .unwrap_or_default();
            let clar_tag = if ev.clarification_count > 0 {
                format!(" · 含{}澄清", ev.clarification_count)
            } else {
                String::new()
            };
            let w_tag = ev
                .evening_catalyst_weight
                .map(|w| format!("权威权重 {w:.1} · "))
                .unwrap_or_default();
            out.push_str(&format!(
                "- **{}**{tier_tag}{backing_tag}{warn}（{w_tag}晚间 {} 条 / {}B{clar_tag}，今日盘面 {}，近3日 {}）：{}\n",
                ev.board_name,
                ev.evening_news_count,
                ev.evening_b_count,
                pct(ev.board_ret),
                pct(ev.pre_ret_3d),
                ev.latest_news
                    .first()
                    .map(|n| n.title.as_str())
                    .unwrap_or("-")
            ));
        }
    }

    if !b.emerging_clues.is_empty() {
        let sec_num = if b.evening_buzz_concepts.is_empty() {
            "五"
        } else {
            "六"
        };
        out.push_str(&format!(
            "\n## {sec_num}、暗线萌芽线索（探索性 · 未上主线前12的强势共振）\n\n"
        ));
        for cl in &b.emerging_clues {
            let src = match cl.clue_source.as_str() {
                "news_co_mention" => "新闻共现",
                "niche_concept" => "细分概念",
                _ => "业务描述",
            };
            let act = if cl.actionable_candidates.is_empty() {
                "无换手载体（全一字）".into()
            } else {
                cl.actionable_candidates.join(" / ")
            };
            out.push_str(&format!(
                "- **{}** `[{}]`：{} 只强股（涨停 {} · 一字 {} · 成交 {:.1} 亿{}）· 可参与载体：{} — {}\n",
                cl.clue_phrase,
                src,
                cl.stock_count,
                cl.limit_up_count,
                cl.one_word_count,
                cl.total_amount_yi,
                cl.earliest_seal_time
                    .as_deref()
                    .map(|t| format!(" · 最早首封 {t}"))
                    .unwrap_or_default(),
                act,
                cl.sample_evidence
            ));
        }
    }

    out.push_str("\n---\n*风险提示：本复盘为严格时点盘后探索性数据分析，不构成任何投资建议。*\n");
    out
}
