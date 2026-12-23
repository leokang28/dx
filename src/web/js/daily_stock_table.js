// ---- Pane C Bottom: Compact Stock Echelon Table ----
function renderBoardStockTable(board) {
  const el = $("#drill-stocks-table");
  const rawTops = board.top_stocks || [];
  const tops = [...rawTops];
  if (state.stockSort === "ret") {
    tops.sort(
      (a, c) =>
        (isNum(c.daily_ret) ? c.daily_ret : -99) - (isNum(a.daily_ret) ? a.daily_ret : -99) ||
        (c.amount_billion_cny || 0) - (a.amount_billion_cny || 0)
    );
  } else if (state.stockSort === "ret5d") {
    tops.sort(
      (a, c) =>
        (isNum(c.ret_5d) ? c.ret_5d : -99) - (isNum(a.ret_5d) ? a.ret_5d : -99) ||
        (c.amount_billion_cny || 0) - (a.amount_billion_cny || 0)
    );
  } else if (state.stockSort === "rel") {
    tops.sort(
      (a, c) =>
        (isNum(c.news_relevance_score) ? c.news_relevance_score : -1) -
          (isNum(a.news_relevance_score) ? a.news_relevance_score : -1) ||
        (c.is_core ? 1 : 0) - (a.is_core ? 1 : 0) ||
        (c.daily_ret || -99) - (a.daily_ret || -99)
    );
  } else if (state.stockSort === "amt") {
    tops.sort((a, c) => (c.amount_billion_cny || 0) - (a.amount_billion_cny || 0));
  } else if (state.stockSort === "low") {
    // Surface rising low-position sector cores first (e.g. +1.5%~+6% rising core sleepers),
    // ahead of red/falling stocks.
    tops.sort((a, c) => {
      const upA = isNum(a.daily_ret) && a.daily_ret > 0.005 ? 1 : 0;
      const upC = isNum(c.daily_ret) && c.daily_ret > 0.005 ? 1 : 0;
      if (upC !== upA) return upC - upA;
      const coreA = a.is_core ? 1 : 0;
      const coreC = c.is_core ? 1 : 0;
      if (upA === 1 && coreC !== coreA) return coreC - coreA;
      return (isNum(a.ret_3d) ? a.ret_3d : 99) - (isNum(c.ret_3d) ? c.ret_3d : 99);
    });
  }
  // Note: "echelon" preserves canonical backend hot-money echelon order (streak -> 20/30cm -> earliest seal -> amt).
  const weaks = board.weak_stocks || [];
  if (!tops.length && !weaks.length) {
    el.innerHTML = `<div class="empty-hint">暂无成分股行情</div>`;
    return;
  }

  const maxAbs = Math.max(0.05, ...tops.map((s) => Math.abs(s.daily_ret || 0)), ...weaks.map((s) => Math.abs(s.daily_ret || 0)));
  const sealPicks = selectBoardWatchlist(board);
  const wlMap = new Map(sealPicks.map((w) => [w.stock.security_id, w.slot_kind]));
  const maxOwStreak = Math.max(
    0,
    ...rawTops.filter((s) => s.is_one_word).map((s) => s.streak_days || 1)
  );
  const totalMktAmt = (state.brief && state.brief.market_pulse && state.brief.market_pulse.total_amount_billion_cny) || 0;
  const wlPol = getActivePolicy().watchlist;
  const isCleanCoreBoard =
    state.rankMode === "hot" &&
    (!board.trap || board.trap.verdict === "clean") &&
    (board.rank || 99) <= 5 &&
    (totalMktAmt <= 0 || (board.board_amount_billion_cny || 0) / totalMktAmt >= wlPol.minBoardMktShare);
  const customCols = sanitizeCustomColumns(state.customColumns);
  updateCustomColsButtonLabel();

  const renderRow = (s, idxLabel, animIdx) => {
    const r = isNum(s.daily_ret) ? s.daily_ret : 0;
    const w = Math.min(100, (Math.abs(r) / maxAbs) * 100);
    const fill = r >= 0 ? "#ef4444" : "#10b981";
    const star = s.is_core ? `<span class="core-star" data-tip="财联社核心关联标的">★</span>` : "";
    const lim = s.streak_days >= 2
      ? `<span class="tag tag-up">${s.streak_days}板${s.is_one_word ? "·一字" : ""}</span>`
      : s.is_limit_up_approx
        ? `<span class="tag tag-up">${s.is_one_word ? "一字" : "涨停"}</span>`
        : s.touched_limit_up_broken
          ? `<span class="tag tag-down" data-tip="盘中触及涨停但收盘未封死（炸板）">炸板</span>`
          : "";
    const anomTag = s.anomaly_status === "triggered"
      ? `<span class="tag tag-up" data-tip="${esc(`已触及严重异动红线！10日偏离 ${fmtPct(s.anomaly_10d_dev, 1)} · 30日偏离 ${fmtPct(s.anomaly_30d_dev, 1)}`)}">已触异动</span>`
      : s.anomaly_status === "imminent"
        ? `<span class="tag tag-amber" data-tip="${esc(`明日涨停将触及严重异动红线！明日安全空间 ${fmtPct(s.anomaly_next_headroom, 1)} · 10日 ${fmtPct(s.anomaly_10d_dev, 1)} · 30日 ${fmtPct(s.anomaly_30d_dev, 1)}`)}">距异动${fmtPct(s.anomaly_next_headroom, 0)}</span>`
        : "";
    const roleTag = s.role_tag === "空间龙"
      ? `<span class="tag tag-up" data-tip="板块最高连板空间龙">空间龙</span>`
      : s.role_tag === "容量中军"
        ? `<span class="tag tag-cyan" data-tip="${esc(`大容量中军（流通 ${fmtYi(s.float_cap_yi)} · 成交 ${fmtYi(s.amount_billion_cny)}）`)}">中军</span>`
        : s.role_tag === "弹性先锋"
          ? `<span class="tag tag-amber" data-tip="创业板/科创板/北交所20cm-30cm高弹性涨停先锋">弹性</span>`
          : s.role_tag === "尾盘偷袭"
            ? `<span class="tag tag-down" data-tip="${esc(`尾盘偷袭拉板（14:30后成交占比 ${fmtPlainPct(s.late_session_amt_ratio, 0)}）`)}">尾盘</span>`
            : "";
    const isLateSeal = s.seal_quality === "late_raid" || (s.first_seal_time && s.first_seal_time >= wlPol.lateRaidCutoff);
    const isEarlySeal = !isLateSeal && s.first_seal_time && s.first_seal_time <= wlPol.earlySealCutoff;
    const isSafeStreak = (s.streak_days || 0) >= 2 && s.anomaly_status !== "imminent" && s.anomaly_status !== "triggered";
    const carrierTag = s.is_one_word && (s.streak_days || 1) >= 3
      ? `<span class="tag tag-amber" data-tip="≥3板高位一字顶板（买不到且通道获利盘厚，谨防一致过热后分歧回撤）">高位一字</span>`
      : s.is_one_word && s.streak_days === 2
        ? `<span class="tag tag-ivory" data-tip="2板启动期一字高度锚（买不到，仅作板块方向与高度指引）">2板一字锚</span>`
        : !s.is_one_word && s.is_limit_up_approx && !isLateSeal
          ? (maxOwStreak >= 2 && (isEarlySeal || isSafeStreak)
              ? `<span class="tag tag-cyan" data-tip="${esc(`${maxOwStreak}板一字高度锚指引下的同方向早盘/连板可买次强换手载体（已剔除1板孤立一字与盘中后排）`)}">次强换手</span>`
              : isCleanCoreBoard && s.streak_days === 2 && isSafeStreak
                ? `<span class="tag tag-up" data-tip="首选启动载体：排雷稳健主线内的异动安全2板换手（2年实证：T+1 +2.37% · 2进3晋级29% · 3日高+10%）">★2板核心</span>`
                : isCleanCoreBoard && isEarlySeal && isSafeStreak
                  ? `<span class="tag tag-cyan" data-tip="${esc(`排雷稳健主线内的早盘(≤${wlPol.earlySealCutoff})硬封异动安全连板核心`)}">早盘核心</span>`
                  : isCleanCoreBoard && isEarlySeal
                    ? `<span class="tag tag-ivory" data-tip="${esc(`排雷稳健主线内的早盘(≤${wlPol.earlySealCutoff})硬封换手首板`)}">早盘硬封</span>`
                    : "")
          : "";
    const sealTip = esc(
      `首封 ${s.first_seal_time || "—"}` +
        (s.last_seal_time && s.last_seal_time !== s.first_seal_time ? ` · 回封 ${s.last_seal_time}` : "") +
        (isNum(s.open_board_count) ? ` · 开板 ${s.open_board_count}次` : "") +
        (s.seal_quality ? ` · ${sealQualityLabel(s.seal_quality)}` : "") +
        (isNum(s.intraday_rebound_amp) && s.intraday_rebound_amp >= 0.08 ? ` · 盘中低点反拉 +${(s.intraday_rebound_amp * 100).toFixed(1)}%` : "")
    );
    const sealTag = s.first_seal_time
      ? `<span class="seal-tag num" data-tip="${sealTip}">${esc(s.first_seal_time)}${s.open_board_count > 0 ? `·${s.open_board_count}炸` : ""}</span>`
      : "";
    const healthTag = s.turnover_health === "突发爆量"
      ? `<span class="tag tag-amber" data-tip="${esc(`突发爆量（换手 ${isNum(s.turnover_pct) ? s.turnover_pct.toFixed(1) + "%" : "—"} · 较昨日 ${isNum(s.amount_vs_prev) ? s.amount_vs_prev.toFixed(1) + "x" : "—"}）`)}">突发爆量</span>`
      : s.turnover_health === "高位强换手"
        ? `<span class="tag tag-muted" data-tip="${esc(`高位强换手（绝对换手 ${isNum(s.turnover_pct) ? s.turnover_pct.toFixed(1) + "%" : "—"} · 较昨日 ${isNum(s.amount_vs_prev) ? s.amount_vs_prev.toFixed(1) + "x" : "—"}，非单日突发放量）`)}">强换手</span>`
        : s.turnover_health === "爆量分歧"
          ? `<span class="tag tag-amber" data-tip="${esc(`历史归档标签：爆量分歧（换手 ${isNum(s.turnover_pct) ? s.turnover_pct.toFixed(1) + "%" : "—"} · 较昨日 ${isNum(s.amount_vs_prev) ? s.amount_vs_prev.toFixed(1) + "x" : "—"}）`)}">爆量</span>`
          : "";
    const relTag = isNum(s.news_relevance_score)
      ? `<span class="tag tag-amber" data-tip="${esc(`业务逻辑契合度 ${(s.news_relevance_score * 100).toFixed(0)}%${s.matched_news_title ? `<br/>匹配消息：${s.matched_news_title}` : ""}`)}">契合</span>`
      : "";
    const driveTip = esc(
      `<b>当日资金归因：${s.primary_theme || "—"}</b>` +
        (Array.isArray(s.co_themes) && s.co_themes.length ? `<br/>双线共振：${s.co_themes.join(" + ")}` : "") +
        (s.theme_evidence_detail ? `<br/>${s.theme_evidence_detail}` : "")
    );
    const driveTag =
      Array.isArray(s.co_themes) && s.co_themes.length
        ? `<span class="tag tag-cyan" data-tip="${driveTip}">${esc(s.primary_theme === board.board_name ? `双线+${s.co_themes[0]}` : `双线·主${s.primary_theme}`)}</span>`
        : s.primary_theme && s.primary_theme !== board.board_name && s.primary_theme !== "独立逻辑"
          ? `<span class="tag tag-ivory" data-tip="${driveTip}">${esc(`主·${s.primary_theme}`)}</span>`
          : s.primary_theme === "独立逻辑"
            ? `<span class="tag tag-ivory" data-tip="${driveTip}">独立</span>`
            : "";
    const hit = s.news_mentioned_today ? `<span class="tag tag-ivory">提及</span>` : "";
    const tipBtn = s.assoc_desc ? `<span class="logic-tip" data-tip="${esc(s.assoc_desc)}">逻辑</span>` : "";
    const volStr = isNum(s.turnover_pct)
      ? `${fmtYi(s.amount_billion_cny)}·${s.turnover_pct.toFixed(0)}%`
      : `${fmtYi(s.amount_billion_cny)}${isNum(s.amount_ratio_20d) ? `·${s.amount_ratio_20d.toFixed(1)}x` : ""}`;
    const volTip = esc(
      `成交 ${fmtYi(s.amount_billion_cny)}` +
        (isNum(s.float_cap_yi) ? ` · 流通市值 ${fmtYi(s.float_cap_yi)}` : "") +
        (isNum(s.turnover_pct) ? `<br/>换手率 ${s.turnover_pct.toFixed(2)}%` : "") +
        (isNum(s.amount_ratio_20d) ? ` · 20日量比 ${s.amount_ratio_20d.toFixed(2)}x` : "") +
        (isNum(s.amount_vs_prev) ? ` · 较昨日 ${s.amount_vs_prev.toFixed(2)}x` : "") +
        (s.turnover_health ? `<br/>换手结构：<b>${s.turnover_health}</b>` : "")
    );

    const trendVal = state.stockSort === "ret5d" ? s.ret_5d : s.ret_3d;
    const wlKind = wlMap.get(s.security_id);
    const wlRowCls = wlKind === "anchor" ? "wl-row-anchor" : wlKind ? "wl-row-focus" : "";
    const customCells = customCols
      .map((col) => {
        if (col.mode === "template") {
          return `<td class="tr num c-sub" style="font-size:11px;white-space:nowrap;">${formatSyntheticColumn(s, col.template, CUSTOM_COL_TEMPLATE_KEYS)}</td>`;
        }
        const rawNum = s[col.field];
        const evaluated = isNum(rawNum) ? evalDisplayExpr(col.expr, rawNum) : null;
        return `<td class="tr">${formatDisplayTemplate(evaluated, col.template, col.colorMode)}</td>`;
      })
      .join("");
    return `
      <tr class="${wlRowCls}" data-stock-name="${esc(s.security_name)}" style="animation-delay:${Math.min(animIdx * 16, 180)}ms;">
        <td class="num c-muted">${idxLabel}</td>
        <td>
          <div class="stock-cell">
            ${star}
            <span class="stock-name stock-xray-link" data-xray-symbol="${esc(s.security_id)}" title="点击进入「个股透视」查看60日K线、概念逻辑与近期新闻">${esc(s.security_name)}</span>
            <span class="stock-code num stock-xray-link" data-xray-symbol="${esc(s.security_id)}">${esc(s.security_id.slice(0, 6))}</span>
            ${lim}${carrierTag}${roleTag}${driveTag}${sealTag}${healthTag}${anomTag}${relTag}${hit}${tipBtn}
          </div>
        </td>
        <td class="tr">
          <div class="inline-bar-cell">
            <div class="mini-bar-bg"><div class="mini-bar-fill" style="width:${w.toFixed(0)}%;background:${fill};animation-delay:${Math.min(animIdx * 18, 200)}ms;"></div></div>
            <span class="num ${clsPct(s.daily_ret)}" style="min-width:52px;font-weight:600;">${fmtPct(s.daily_ret)}</span>
          </div>
        </td>
        <td class="tr num ${clsPct(trendVal)}">${fmtPct(trendVal, 1)}</td>
        <td class="tr num c-muted" data-tip="${volTip}">${volStr}</td>
        ${customCells}
      </tr>
    `;
  };

  let rowsHtml = tops.map((s, i) => renderRow(s, String(i + 1), i)).join("");
  if (weaks.length) {
    rowsHtml += `<tr class="weak-sep"><td colspan="${5 + customCols.length}">后排掉队参照（保留失败样本）</td></tr>`;
    rowsHtml += weaks.map((s, i) => renderRow(s, "弱", tops.length + i)).join("");
  }

  const trendHdr = state.stockSort === "ret5d" ? "5日" : "3日";
  const customHdrs = customCols
    .map(
      (col) =>
        `<th class="tr" title="${esc(col.mode === "expr" ? `${col.field}: ${col.expr}` : col.template)}">${esc(col.title)}</th>`
    )
    .join("");
  el.innerHTML = `
    <table class="data-table">
      <thead>
        <tr>
          <th style="width:24px;">#</th>
          <th>标的</th>
          <th class="tr">今日涨跌</th>
          <th class="tr">${trendHdr}</th>
          <th class="tr">成交·换手</th>
          ${customHdrs}
        </tr>
      </thead>
      <tbody>${rowsHtml}</tbody>
    </table>
  `;
  el.querySelectorAll("[data-xray-symbol]").forEach((node) => {
    node.addEventListener("click", (e) => {
      e.stopPropagation();
      openStockXray(node.getAttribute("data-xray-symbol"));
    });
  });
}
