// ---- Pane B (News) & Pane C (Stocks) Live Linked Render ----
function renderDrilldown() {
  const board = getAllBriefBoardsMap().get(state.selectedBoardKey);
  const titleEl = $("#drill-concept-title");
  const kpiEl = $("#drill-kpi-bar");
  const heatEl = $("#drill-heat-strip");
  const trapEl = $("#drill-trap-strip");
  const newsEl = $("#drill-news-list");
  const chartEl = $("#chart-board-stocks");
  const tableEl = $("#drill-stocks-table");

  if (!board) {
    titleEl.innerHTML = `<span class="pane-title">概念消息</span>`;
    kpiEl.innerHTML = "";
    if (heatEl) {
      heatEl.innerHTML = "";
      heatEl.classList.add("hidden");
    }
    if (trapEl) {
      trapEl.innerHTML = "";
      trapEl.classList.add("hidden");
    }
    const wlEl = $("#drill-watchlist-strip");
    if (wlEl) {
      wlEl.innerHTML = "";
      wlEl.classList.add("hidden");
    }
    newsEl.innerHTML = `<div class="empty-hint">点选左侧概念即可同屏查看消息与个股</div>`;
    chartEl.innerHTML = "";
    tableEl.innerHTML = "";
    return;
  }

  const tr = board.trap;
  const trapBadge = tr && tr.verdict === "trap_warning"
    ? `<span class="tag tag-up" data-tip="${esc(tr.flags.map((f) => `• ${f.label}: ${f.detail}`).join("<br/>"))}">⚠ ${esc(tr.label)}</span>`
    : tr && tr.verdict === "healthy_divergence"
      ? `<span class="tag tag-cyan" data-tip="${esc(`<b>${tr.label}</b><br/>核心大容量主线正常分歧换手（无炸板潮/无微盘噪音/无尾盘偷袭），重点观察次日龙头承接<br/>${tr.flags.map((f) => `• ${f.label}: ${f.detail}`).join("<br/>")}`)}">${esc(tr.label)}</span>`
      : tr && tr.verdict === "caution"
        ? `<span class="tag tag-amber" data-tip="${esc(tr.flags.map((f) => `• ${f.label}: ${f.detail}`).join("<br/>"))}">${esc(tr.label)}</span>`
        : "";
  const capTag = board.capacity_tier === "micro_branch"
    ? `<span class="tag tag-muted" data-tip="小微支线（占两市成交<1.0%且无≥3板高标深度），主线热度已按容量护栏折减">微支线</span>`
    : "";
  const riskTag = !trapBadge && board.front_run_risk
    ? `<span class="tag tag-up" data-tip="近3日累计涨幅≥6%且有消息共振（2年实证：盘面先动+晚间催化优于纯冷门，仍需次日防追高兑现）">资金共振</span>`
    : "";
  const clarTag = board.clarification_count > 0
    ? `<span class="tag tag-muted" data-tip="当日匹配到澄清/非主营提示公告（保留关注基线，结合情绪周期判别）">含${board.clarification_count}澄清</span>`
    : "";
  const rotBtn = board.track !== "sw_industry"
    ? `<button class="ctrl-btn ctrl-xs" id="btn-drill-to-rot" title="查看该概念近一个月主线热度轮动与龙头接力">轮动</button>`
    : "";
  titleEl.innerHTML = `
    <span class="pane-title">${esc(board.board_name)}</span>
    ${linkageBadge(board.linkage_type)}
    ${capTag}
    ${trapBadge || riskTag}
    ${clarTag}
    ${rotBtn}
  `;
  const drillRot = $("#btn-drill-to-rot");
  if (drillRot) {
    drillRot.addEventListener("click", () => openMainlineRotation(board.board_code));
  }

  if (trapEl) {
    const ignitions = board.ignition_leaders || [];
    const topsAll = board.top_stocks || [];
    const maxOwStreak = Math.max(
      0,
      ...topsAll.filter((s) => s.is_one_word).map((s) => s.streak_days || 1)
    );
    // Board anchor-leader status lamp ("龙头不倒热点不息")
    const sentBroken = (state.brief && state.brief.sentiment && state.brief.sentiment.broken_high_stocks) || [];
    const boardBrokenLeader = sentBroken.find((bs) =>
      (bs.primary_theme_code && bs.primary_theme_code === board.board_code)
      || bs.primary_theme === board.board_name
    );
    const nonStLeader = topsAll
      .filter((s) => !String(s.security_name || "").includes("ST") && (s.streak_days || 0) >= 2)
      .sort((a, b) => (b.streak_days || 0) - (a.streak_days || 0) || (b.amount_billion_cny || 0) - (a.amount_billion_cny || 0))[0];
    const posPills = [];
    const warnPills = [];
    const negPills = [];
    const factPills = [];
    const makePill = (cls, sym, text, tip) =>
      `<span class="trap-pill ${cls}" data-tip="${esc(tip)}">${sym ? `<span class="trap-sym">${sym}</span>` : ""}${text}</span>`;

    if (boardBrokenLeader && isNum(boardBrokenLeader.daily_ret) && boardBrokenLeader.daily_ret <= -0.07) {
      negPills.push(
        makePill(
          "neg",
          "▼",
          `锚标核按钮:${esc(boardBrokenLeader.security_name)}`,
          `<b>负向硬雷 · 锚标核按钮</b><br/>昨日高标 ${esc(boardBrokenLeader.security_name)} 今日大跌 ${fmtPct(boardBrokenLeader.daily_ret, 1)}（负反馈预警），谨慎接力同题材后排`
        )
      );
    } else if (nonStLeader) {
      const st = nonStLeader.streak_days || 2;
      if (nonStLeader.is_one_word) {
        if (st >= 3) {
          warnPills.push(
            makePill(
              "warn",
              "!",
              `锚标:${esc(nonStLeader.security_name)}·${st}板一字`,
              `<b>警惕一致 · 高位一字加速</b><br/>板块最高标 ${esc(nonStLeader.security_name)} (${st}板一字加速)，通道获利盘厚，谨防高位一致后分歧`
            )
          );
        } else {
          posPills.push(
            makePill(
              "pos",
              "▲",
              `锚标:${esc(nonStLeader.security_name)}·一字加速`,
              `<b>正向支撑 · 启动期高度锚</b><br/>板块最高标 ${esc(nonStLeader.security_name)} (${st}板一字加速)，带动前排换手次强`
            )
          );
        }
      } else if (nonStLeader.touched_limit_up_broken && !nonStLeader.is_limit_up_approx) {
        warnPills.push(
          makePill(
            "warn",
            "!",
            `锚标:${esc(nonStLeader.security_name)}·断板分歧`,
            `<b>分歧警示 · 锚标断板</b><br/>板块最高标 ${esc(nonStLeader.security_name)} (${st}板今日断板炸板分歧)，观察次日承接`
          )
        );
      } else if (nonStLeader.is_limit_up_approx && (nonStLeader.open_board_count || 0) >= 1) {
        posPills.push(
          makePill(
            "pos",
            "▲",
            `锚标:${esc(nonStLeader.security_name)}·换手回封`,
            `<b>正向支撑 · 充分换手回封</b><br/>板块最高标 ${esc(nonStLeader.security_name)} (${st}板开板${nonStLeader.open_board_count}次换手回封)`
          )
        );
      } else if (nonStLeader.is_limit_up_approx) {
        posPills.push(
          makePill(
            "pos",
            "▲",
            `锚标:${esc(nonStLeader.security_name)}·换手晋级`,
            `<b>正向支撑 · 锚标换手晋级</b><br/>板块最高标 ${esc(nonStLeader.security_name)} (${st}板换手晋级)`
          )
        );
      }
    }

    const isColdEvening = state.rankMode === "evening" && !board.front_run_risk && (board.limit_up_count || 0) < 2;
    const isHealthyDiv = !!(tr && tr.verdict === "healthy_divergence");

    if (tr && tr.flags && tr.flags.length) {
      for (const f of tr.flags) {
        const isHardNeg = f.severity === "high" && !(isHealthyDiv && f.code === "intraday_fade");
        if (isHardNeg) {
          negPills.push(
            makePill("neg", "▼", esc(f.label), `<b>负向硬雷 · ${esc(f.label)}</b><br/>${esc(f.detail)}`)
          );
        } else {
          warnPills.push(
            makePill("warn", "!", esc(f.label), `<b>警示/分歧 · ${esc(f.label)}</b><br/>${esc(f.detail)}`)
          );
        }
      }
    }
    if (tr && tr.high_streak_divergence) {
      warnPills.push(
        makePill(
          "warn",
          "!",
          `含${tr.max_streak_in_board}板高标·高后撕裂`,
          `<b>分歧警示 · 高标与后排撕裂</b><br/>板块内已走出 ${tr.max_streak_in_board} 板非ST高标，但整体/后排仍存在回落分歧；请分开观察前排连板与后排承接`
        )
      );
    }
    if (maxOwStreak >= 3) {
      warnPills.push(
        makePill(
          "warn",
          "!",
          `${maxOwStreak}板高位一字·防一致`,
          "<b>警示 · 高位一致防回撤</b><br/>板块已有 ≥3板连续一字顶板，通道获利盘厚，警惕高位一致后分歧回撤（实证：≥3板一字板块换手T+3转负）"
        )
      );
    } else if (maxOwStreak === 2) {
      posPills.push(
        makePill(
          "pos",
          "▲",
          "2板一字高度锚",
          "<b>正向支撑 · 启动期2板一字锚</b><br/>板块启动期出现 2板一字高度锚（买不到），优先锁定同方向早盘(≤10:00)或2板可买换手次强"
        )
      );
    } else if (tr && tr.one_word_limit_up_count > 0) {
      factPills.push(
        makePill(
          "fact",
          "",
          `首板一字×${tr.one_word_limit_up_count}`,
          "<b>客观事实</b><br/>仅首板孤立一字（未打出连板高度，不作板块锚定依据）"
        )
      );
    }
    if (isColdEvening) {
      warnPills.push(
        makePill(
          "warn",
          "!",
          "纯晚间催化·待竞价确认",
          "<b>警示 · 纯晚间低位催化</b><br/>大样本实证：脱离盘面资金的纯晚间低位催化次日超额接近0，仅作次日早盘竞价资金认账验证，切勿盲追"
        )
      );
    }
    if (ignitions.length) {
      factPills.push(
        makePill(
          "fact",
          "",
          `点火：${esc(ignitions.slice(0, 3).join(" → "))}`,
          "<b>客观事实 · 点火时序</b><br/>按分钟线首封时间先后排序的板块点火/日内先锋"
        )
      );
    }

    const groups = [posPills, warnPills, negPills, factPills].filter((g) => g.length > 0);
    if (groups.length > 0) {
      trapEl.classList.remove("hidden", "caution", "healthy", "has-neg", "has-warn", "has-pos");
      if (negPills.length > 0) trapEl.classList.add("has-neg");
      else if (warnPills.length > 0) trapEl.classList.add("has-warn");
      else if (posPills.length > 0) trapEl.classList.add("has-pos");

      const prefixLbl = isHealthyDiv
        ? "分歧："
        : negPills.length > 0 && posPills.length === 0
          ? "排雷："
          : "诊断：";
      const prefixTip = esc(
        "<b>色标统一说明（与顶部三灯同源）</b><br/>" +
          "<span style='color:#f87171;'>红 ▲</span> 正向支撑（多头加分）<br/>" +
          "<span style='color:#f1c46b;'>黄 !</span> 分歧/警示（谨慎观察）<br/>" +
          "<span style='color:#34d399;'>绿 ▼</span> 负向硬雷（证伪/高风险）<br/>" +
          "<span style='color:#a1a1aa;'>灰 ·</span> 客观盘面事实（点火序/计数）"
      );
      const prefix = `<span class="c-muted" style="cursor:help;" data-tip="${prefixTip}">${prefixLbl}</span>`;
      const bodyHtml = groups.map((g) => g.join("")).join(`<span class="trap-sep"></span>`);
      trapEl.innerHTML = prefix + bodyHtml +
        (tr && isNum(tr.broken_board_rate) && tr.broken_limit_up_count > 0
          ? `<span class="pane-meta num" style="margin-left:auto;">炸板 ${tr.broken_limit_up_count}家 (${(tr.broken_board_rate * 100).toFixed(0)}%)</span>`
          : "");
    } else {
      trapEl.innerHTML = "";
      trapEl.classList.add("hidden");
    }
    renderBoardIgnitionTimeline(board);
  }

  const h = board.heat;
  if (h && isNum(h.composite_score)) {
    const scoreCls = h.composite_score >= 72 ? "c-up" : h.composite_score >= 58 ? "c-amber" : "c-sub";
    const wEx = isNum(h.weighted_excess_ret) ? h.weighted_excess_ret : board.excess_ret;
    const volRatioStr = isNum(board.board_amount_ratio_20d) ? `${board.board_amount_ratio_20d.toFixed(1)}x` : "—";
    const top3Str = fmtPct(h.top3_ret_5d, 1);
    const cposStr = isNum(h.core_close_pos) ? `${(h.core_close_pos * 100).toFixed(0)}%` : "—";
    kpiEl.innerHTML = `
      <div class="ckpi" data-tip="${esc("<b>短线主线热度分 (0-100)</b><br/>探索性截面分位指标（未做样本外统计校准）：<br/>相对偏离25% + 放量资金25% + 龙头高度25% + 高位承接15% + 消息催化10%")}">
        <span>主线热度</span>
        <strong class="num ${scoreCls}">${h.composite_score.toFixed(1)}<em class="ckpi-sub">/100</em></strong>
      </div>
      <div class="ckpi" data-tip="${esc(`<b>资金加权相对大盘偏离</b>：${fmtPct(wEx)}<br/>成交额加权涨跌 ${fmtPct(h.weighted_board_ret)} · 等权涨跌 ${fmtPct(board.board_ret)}<br/>近5日相对大盘偏离 ${fmtPct(h.excess_ret_5d)}`)}">
        <span>资金偏离 / 等权</span>
        <strong class="num ${clsPct(wEx)}">${fmtPct(wEx, 1)}<em class="ckpi-sub">${fmtPct(board.board_ret, 1)}</em></strong>
      </div>
      <div class="ckpi" data-tip="${esc(`<b>资金吸金与放量</b><br/>今日成交 ${fmtYi(board.board_amount_billion_cny)}（占全A ${(h.market_amount_share * 100).toFixed(1)}%）<br/>20日量比 ${volRatioStr} · 近3日均量比 ${isNum(h.amount_ratio_3d_avg) ? h.amount_ratio_3d_avg.toFixed(2) + "x" : "—"}<br/>≥20亿活跃大票 ${h.active_big_cap_count} 只`)}">
        <span>量比 / 成交</span>
        <strong class="num">${volRatioStr}<em class="ckpi-sub">${fmtYi(board.board_amount_billion_cny)}</em></strong>
      </div>
      <div class="ckpi" data-tip="${esc(`<b>龙头高度与日内承接</b><br/>前3强5日均涨 ${top3Str} · 20日新高成交占比 ${fmtPlainPct(h.high_20d_amt_ratio, 0)}<br/>核心日内收盘位置 ${cposStr} · 高位放量承接比 ${fmtPlainPct(h.high_pos_support_ratio, 0)}<br/>大面/炸板资金占比 ${(h.big_loss_amt_ratio * 100).toFixed(1)}%`)}">
        <span>龙头5日 / 承接</span>
        <strong class="num ${clsPct(h.top3_ret_5d)}">${top3Str}<em class="ckpi-sub">收${cposStr}</em></strong>
      </div>
    `;

    if (heatEl) {
      const dims = [
        {
          lbl: "偏离",
          val: h.deviation_score,
          tip: `<b>相对大盘偏离 (25%)</b><br/>资金加权当日偏离 ${fmtPct(h.weighted_excess_ret)}<br/>近5日累计偏离 ${fmtPct(h.excess_ret_5d)}<br/>大盘跌日抗跌Alpha ${fmtPct(h.down_day_alpha_5d)}`,
        },
        {
          lbl: "资金",
          val: h.capital_score,
          tip: `<b>资金吸金与放量 (25%)</b><br/>近3日均量比 ${isNum(h.amount_ratio_3d_avg) ? h.amount_ratio_3d_avg.toFixed(2) + "x" : "—"} · 今日20日量比 ${volRatioStr}<br/>占两市成交 ${(h.market_amount_share * 100).toFixed(1)}% · ≥20亿活跃大票 ${h.active_big_cap_count}只`,
        },
        {
          lbl: "龙头",
          val: h.leader_score,
          tip: `<b>龙头高度与梯队 (25%)</b><br/>前3强5日均涨 ${top3Str} · 涨停 ${board.limit_up_count}家 / >5% ${board.strong_5pct_count}家<br/>20日新高成交比 ${fmtPlainPct(h.high_20d_amt_ratio, 0)} · 大面占比 ${(h.big_loss_amt_ratio * 100).toFixed(1)}%`,
        },
        {
          lbl: "承接",
          val: h.resilience_score,
          tip: `<b>高位承接韧性 (15%)</b><br/>核心加权日内收盘位 (C-L)/(H-L) = ${cposStr}<br/>高位放量未破位承接比 ${fmtPlainPct(h.high_pos_support_ratio, 0)}`,
        },
        {
          lbl: "催化",
          val: h.catalyst_score,
          tip: `<b>消息催化共识 (10%，权威正向提权)</b><br/>盘中 ${board.daytime_news_count}条(${board.daytime_b_count}B${isNum(board.daytime_catalyst_weight) ? `·权${board.daytime_catalyst_weight.toFixed(1)}` : ""}) · 晚间 ${board.evening_news_count}条(${board.evening_b_count}B${isNum(board.evening_catalyst_weight) ? `·权${board.evening_catalyst_weight.toFixed(1)}` : ""})${board.policy_backing_label ? `<br/>跨日政策背书：${board.policy_backing_label} (权${isNum(board.policy_backing_score) ? board.policy_backing_score.toFixed(1) : "—"})` : ""}<br/>T1顶层5.0 / T2部委3.0 / T3硬事实1.8 / T4常规澄清0.5 / 拼盘0.2`,
        },
      ];
      heatEl.innerHTML = dims
        .map((d) => {
          const fillCls = d.val >= 70 ? "" : d.val >= 45 ? "mid" : "low";
          return `
            <div class="heat-dim" data-tip="${esc(d.tip)}">
              <div class="heat-dim-top">
                <span class="heat-dim-lbl">${d.lbl}</span>
                <span class="heat-dim-val num">${d.val.toFixed(0)}</span>
              </div>
              <div class="heat-dim-track"><div class="heat-dim-fill ${fillCls}" style="width:${Math.max(4, Math.min(100, d.val)).toFixed(0)}%;"></div></div>
            </div>
          `;
        })
        .join("");
      heatEl.classList.remove("hidden");
    }
  } else {
    if (heatEl) {
      heatEl.innerHTML = "";
      heatEl.classList.add("hidden");
    }
    kpiEl.innerHTML = `
      <div class="ckpi"><span>今日涨跌</span><strong class="num ${clsPct(board.board_ret)}">${fmtPct(board.board_ret)}</strong></div>
      <div class="ckpi"><span>相对全A超额</span><strong class="num ${clsPct(board.excess_ret)}">${fmtPct(board.excess_ret)}</strong></div>
      <div class="ckpi"><span>近3日位置</span><strong class="num ${clsPct(board.pre_ret_3d)}">${fmtPct(board.pre_ret_3d)}</strong></div>
      <div class="ckpi"><span>板块成交额</span><strong class="num">${fmtYi(board.board_amount_billion_cny)}</strong></div>
    `;
  }

  $("#drill-stocks-meta").textContent =
    `涨 ${board.up_count}/${board.traded_members} (${fmtPlainPct(board.up_ratio, 0)}) · 停 ${board.limit_up_count}`;

  const allNews = board.latest_news || [];
  const eveCnt = allNews.filter((n) => n.session_phase === "evening_after_close").length;
  const dayCnt = allNews.length - eveCnt;
  $$("#news-phase-tabs .seg").forEach((btn) => {
    if (btn.dataset.phase === "all") btn.textContent = `全部 ${allNews.length}`;
    if (btn.dataset.phase === "evening") btn.textContent = `晚间 ${eveCnt}`;
    if (btn.dataset.phase === "daytime") btn.textContent = `盘中 ${dayCnt}`;
  });

  renderDrillNews(board);
  renderControlledSlot("daily.board.extra", $("#slot-daily-board-extra"), { brief: state.brief, board });
  renderBoardWatchlist(board);
  renderBoardStockChart(board);
  renderBoardStockTable(board);
  syncUrlHash();
}
