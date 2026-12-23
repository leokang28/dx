// ---- Pane A Top: 4-Quadrant Concept Bubble Map ----
function renderConceptScatter() {
  const b = state.brief;
  const host = $("#chart-concept-scatter");
  const metaEl = $("#overview-chart-meta");
  if (!b || !host) return;

  if (state.overviewVisualMode === "trend" || state.overviewVisualMode === "market") {
    const tl = state.overviewTimelineDate === b.market_session_date ? state.overviewTimeline : null;
    if (!tl || !tl.dates || !tl.dates.length) {
      if (metaEl) metaEl.textContent = state.overviewTimelineLoading ? "加载近15日时间轴..." : "";
      host.innerHTML = `<div class="empty-hint">${state.overviewTimelineLoading ? "加载近 15 个交易日主线走势..." : "暂无多日时间轴数据"}</div>`;
      if (!state.overviewTimelineLoading) ensureOverviewTimeline();
      return;
    }
    if (state.overviewVisualMode === "market") {
      const last = tl.dates[tl.dates.length - 1];
      if (metaEl && last) {
        metaEl.textContent = `${fmtYi(last.total_amount_billion_cny)} · 停${last.limit_up_count}/炸${last.broken_limit_up_count ?? 0}/跌${last.limit_down_count ?? 0}`;
      }
      renderMarketOverviewTimelineSvg(host, tl.dates, { compact: true });
      return;
    }
    const selBoard = getAllBriefBoardsMap().get(state.selectedBoardKey);
    const row = selBoard && (tl.boards || []).find((x) => x.board_code === selBoard.board_code);
    if (!row) {
      if (metaEl) metaEl.textContent = selBoard ? `${selBoard.board_name} · 近15日未入前25` : "";
      host.innerHTML = `<div class="empty-hint" style="text-align:center;">「${esc(selBoard ? selBoard.board_name : "当前板块")}」近 15 日未进入主线前 25<br/><button class="ctrl-btn ctrl-xs" id="btn-fallback-market-tl" style="margin-top:6px;">切看全市场趋势</button> <button class="ctrl-btn ctrl-xs" id="btn-fallback-scatter" style="margin-top:6px;">切看点阵图</button></div>`;
      const fm = $("#btn-fallback-market-tl");
      if (fm) fm.addEventListener("click", () => setOverviewVisualMode("market"));
      const fs = $("#btn-fallback-scatter");
      if (fs) fs.addEventListener("click", () => setOverviewVisualMode("scatter"));
      return;
    }
    const streakTxt = row.current_streak_days >= 2
      ? `当前${row.current_streak_days}连`
      : row.max_consecutive_days >= 3
        ? `高${row.max_consecutive_days}连`
        : `上榜${row.active_days}天`;
    if (metaEl) metaEl.textContent = `${row.board_name} · ${streakTxt}`;
    renderBoardDualTimelineSvg(host, tl.dates, row, { compact: true });
    return;
  }

  if (metaEl) metaEl.textContent = "X:近3日 · Y:今日";

  const poolMap = new Map();
  const sources = state.rankMode === "sw"
    ? [b.all_sw_industries || []]
    : [
        b.top_hot_concepts || [],
        b.top_strong_concepts || [],
        b.evening_buzz_concepts || [],
        b.silent_news_concepts || [],
        b.top_weak_concepts || [],
      ];
  for (const arr of sources) {
    for (const item of arr) {
      if (!isNum(item.board_ret)) continue;
      const k = boardKey(item);
      if (!poolMap.has(k)) poolMap.set(k, item);
    }
  }
  const pts = Array.from(poolMap.values());
  if (!pts.length) {
    host.innerHTML = `<div class="empty-hint">暂无概念分布数据</div>`;
    return;
  }

  const xs = pts.map((p) => (isNum(p.pre_ret_3d) ? p.pre_ret_3d : 0));
  const ys = pts.map((p) => p.board_ret);
  const xMin = Math.min(-0.04, ...xs) - 0.012;
  const xMax = Math.max(0.08, ...xs) + 0.014;
  const yMin = Math.min(-0.025, ...ys) - 0.008;
  const yMax = Math.max(0.032, ...ys) + 0.01;
  const maxAmt = Math.max(10, ...pts.map((p) => p.board_amount_billion_cny || 0));

  const W = 460;
  const H = 228;
  const m = { l: 38, r: 12, t: 12, b: 22 };
  const pw = W - m.l - m.r;
  const ph = H - m.t - m.b;

  const sx = (v) => m.l + ((v - xMin) / Math.max(0.001, xMax - xMin)) * pw;
  const sy = (v) => m.t + ph - ((v - yMin) / Math.max(0.001, yMax - yMin)) * ph;

  const x0 = sx(0);
  const x6 = sx(0.06);
  const y0 = sy(0);

  let svg = `
    <rect x="${m.l}" y="${m.t}" width="${pw}" height="${ph}" fill="#0c0c0f" rx="4" />
    <rect x="${m.l}" y="${m.t}" width="${Math.max(0, Math.min(x6, m.l + pw) - m.l).toFixed(1)}" height="${Math.max(0, y0 - m.t).toFixed(1)}" fill="rgba(239,68,68,0.035)" />
    ${x6 < m.l + pw ? `<rect x="${x6.toFixed(1)}" y="${m.t}" width="${(m.l + pw - x6).toFixed(1)}" height="${ph}" fill="rgba(229,169,60,0.045)" />` : ""}
    <line x1="${m.l}" y1="${y0.toFixed(1)}" x2="${m.l + pw}" y2="${y0.toFixed(1)}" stroke="rgba(255,255,255,0.1)" stroke-dasharray="3 3" />
    <line x1="${x0.toFixed(1)}" y1="${m.t}" x2="${x0.toFixed(1)}" y2="${m.t + ph}" stroke="rgba(255,255,255,0.1)" stroke-dasharray="3 3" />
  `;

  if (x6 > m.l + 10 && x6 < m.l + pw - 10) {
    svg += `<line x1="${x6.toFixed(1)}" y1="${m.t}" x2="${x6.toFixed(1)}" y2="${m.t + ph}" stroke="#e5a93c" stroke-opacity="0.45" stroke-dasharray="2 3" />`;
    svg += `<text x="${(x6 + 3).toFixed(1)}" y="${m.t + 11}" fill="#e5a93c" fill-opacity="0.8" font-size="9">抢跑 +6%</text>`;
  }

  // Subtle corner annotations
  svg += `
    <text x="${m.l + 6}" y="${m.t + 12}" fill="#52525b" font-size="9.5" font-weight="600">低位首动</text>
    <text x="${m.l + pw - 6}" y="${m.t + ph - 6}" text-anchor="end" fill="#3f3f46" font-size="9.5">高位退潮</text>
  `;

  [yMin, 0, yMax].forEach((yv) => {
    svg += `<text x="${m.l - 5}" y="${(sy(yv) + 3).toFixed(1)}" text-anchor="end" fill="#52525b" font-size="9" font-family="ui-monospace,monospace">${(yv * 100).toFixed(1)}%</text>`;
  });
  [xMin, 0, 0.06, xMax]
    .filter((v, i, arr) => i === 0 || Math.abs(v - arr[i - 1]) > 0.018)
    .forEach((xv) => {
      svg += `<text x="${sx(xv).toFixed(1)}" y="${H - 6}" text-anchor="middle" fill="#52525b" font-size="9" font-family="ui-monospace,monospace">${(xv * 100).toFixed(0)}%</text>`;
    });

  const ordered = [...pts].sort((a, c) => (boardKey(a) === state.selectedBoardKey ? 1 : 0) - (boardKey(c) === state.selectedBoardKey ? 1 : 0));
  const coords = [];

  ordered.forEach((p) => {
    const k = boardKey(p);
    const isSel = k === state.selectedBoardKey;
    const cx = sx(isNum(p.pre_ret_3d) ? p.pre_ret_3d : 0);
    const cy = sy(p.board_ret);
    const r = 4.5 + 7 * Math.sqrt(Math.max(0, p.board_amount_billion_cny || 0) / maxAmt);
    const fill = linkageColor(p.linkage_type);
    const h = p.heat;
    const heatLine = h
      ? `主线热度 <b>${h.composite_score.toFixed(1)}</b> · 资金偏离 ${fmtPct(h.weighted_excess_ret)}<br/>`
      : "";
    const tip = esc(
      `<b>${p.board_name}</b><br/>${heatLine}今日等权 ${fmtPct(p.board_ret)} · 超额 ${fmtPct(p.excess_ret)}<br/>` +
        `近3日 ${fmtPct(p.pre_ret_3d)}${p.front_run_risk ? " · 防抢跑" : ""}<br/>` +
        `涨停 ${p.limit_up_count} · 成交 ${fmtYi(p.board_amount_billion_cny)}${isNum(p.board_amount_ratio_20d) ? ` (${p.board_amount_ratio_20d.toFixed(1)}x)` : ""}<br/>` +
        `盘中 ${p.daytime_news_count} 讯 · 晚间 ${p.evening_news_count} 讯`
    );
    if (isSel) {
      svg += `<circle class="scatter-ring" cx="${cx.toFixed(1)}" cy="${cy.toFixed(1)}" r="${(r + 5).toFixed(1)}" fill="none" stroke="#f4f4f5" stroke-width="1.5" />`;
    }
    svg += `<circle class="scatter-dot" data-board-key="${esc(k)}" data-tip="${tip}" cx="${cx.toFixed(1)}" cy="${cy.toFixed(1)}" r="${(isSel ? r + 1.2 : r).toFixed(1)}" fill="${fill}" fill-opacity="${isSel ? 0.98 : 0.7}" stroke="${isSel ? "#ffffff" : "#09090b"}" stroke-width="${isSel ? 1.5 : 0.8}" />`;
    coords.push({ p, k, isSel, cx, cy, r });
  });

  // Collision-free labels
  const labelOrder = [...coords].sort((a, c) => {
    if (a.isSel !== c.isSel) return c.isSel ? 1 : -1;
    const sa = (a.p.heat ? a.p.heat.composite_score : 0) * 1.4 + Math.abs(a.p.board_ret || 0) * 80 + (a.p.limit_up_count || 0) * 1.2;
    const sc = (c.p.heat ? c.p.heat.composite_score : 0) * 1.4 + Math.abs(c.p.board_ret || 0) * 80 + (c.p.limit_up_count || 0) * 1.2;
    return sc - sa;
  });
  const placed = [];
  for (const item of labelOrder) {
    if (placed.length >= 10 && !item.isSel) continue;
    const txt = item.p.board_name.length > 5 ? item.p.board_name.slice(0, 5) : item.p.board_name;
    const lw = txt.length * 9.5 + 6;
    const lh = 12;
    const lx = Math.min(m.l + pw - lw / 2 - 2, Math.max(m.l + lw / 2 + 2, item.cx));
    const ly = item.cy - item.r - 4 < m.t + 12 ? item.cy + item.r + 11 : item.cy - item.r - 4;
    const box = { x1: lx - lw / 2, x2: lx + lw / 2, y1: ly - lh, y2: ly + 2 };
    const hit = placed.some((o) => !(box.x2 < o.x1 || box.x1 > o.x2 || box.y2 < o.y1 || box.y1 > o.y2));
    if (!hit || item.isSel) {
      placed.push(box);
      svg += `<text x="${lx.toFixed(1)}" y="${ly.toFixed(1)}" text-anchor="middle" fill="${item.isSel ? "#ffffff" : "#a1a1aa"}" font-size="${item.isSel ? "10.5" : "9.5"}" font-weight="${item.isSel ? "700" : "500"}" pointer-events="none">${esc(txt)}</text>`;
    }
  }

  host.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid meet">${svg}</svg>`;
  host.querySelectorAll("[data-board-key]").forEach((el) => {
    el.addEventListener("click", () => selectBoard(el.getAttribute("data-board-key")));
  });
}

// ---- Pane A Bottom: Concept Rank Horizontal Bars ----
function renderConceptRank(animateBars = false) {
  const mode = state.rankMode;
  const list = getBoardsForMode(mode);
  const wrap = $("#chart-concept-rank");
  const titles = {
    hot: "短线主线热度排名（探索性 0-100 · 点击联动）",
    strong: "当日涨幅排名（等权涨跌幅 · 点击联动）",
    evening: "晚间发酵概念（15:00-21:00）",
    weak: "领跌退潮概念",
    silent: "消息多但股价哑火概念",
    sw: "申万 31 个官方一级行业对照",
  };
  $("#rank-list-label").textContent = titles[mode] || "概念强度排名";

  if (!list.length) {
    wrap.innerHTML = `<div class="empty-hint">当前分组暂无板块记录</div>`;
    return;
  }

  const shown = mode === "sw" ? list.slice(0, 31) : list.slice(0, 22);
  const isHotMode = mode === "hot" && shown.some((x) => x.heat && isNum(x.heat.composite_score));
  const isEveWeighted = mode === "evening" && shown.some((x) => isNum(x.evening_catalyst_weight) && x.evening_catalyst_weight > 0);
  const isNewsScaled = mode === "evening" || mode === "silent";
  const maxVal = isHotMode
    ? 100
    : isEveWeighted
      ? Math.max(1, ...shown.map((x) => x.evening_catalyst_weight || 0))
      : isNewsScaled
        ? Math.max(1, ...shown.map((x) => (mode === "evening" ? x.evening_news_count : x.daytime_news_count)))
        : Math.max(0.01, ...shown.map((x) => Math.abs(x.board_ret || 0)));

  wrap.innerHTML = shown
    .map((item, idx) => {
      const key = boardKey(item);
      const active = key === state.selectedBoardKey ? "active" : "";
      const ret = isNum(item.board_ret) ? item.board_ret : 0;
      const h = item.heat;
      const wEx = h && isNum(h.weighted_excess_ret) ? h.weighted_excess_ret : item.excess_ret;

      let pctW;
      let barCls;
      let valHtml;
      if (isHotMode && h && isNum(h.composite_score)) {
        pctW = Math.max(6, Math.min(100, h.composite_score));
        barCls = (isNum(wEx) ? wEx : ret) >= 0 ? "hot" : "amber";
        const scoreCls = h.composite_score >= 72 ? "c-up" : h.composite_score >= 58 ? "c-amber" : "c-sub";
        valHtml = `<span class="rank-ret num ${scoreCls}">${h.composite_score.toFixed(1)}</span>`;
      } else {
        const rawW = isEveWeighted
          ? ((item.evening_catalyst_weight || 0) / maxVal) * 100
          : isNewsScaled
            ? ((mode === "evening" ? item.evening_news_count : item.daytime_news_count) / maxVal) * 100
            : (Math.abs(ret) / maxVal) * 100;
        pctW = Math.max(4, Math.min(100, rawW));
        barCls = mode === "evening" ? "amber" : ret >= 0 ? "up" : "down";
        valHtml = `<span class="rank-ret num ${clsPct(item.board_ret)}">${fmtPct(item.board_ret)}</span>`;
      }

      const cues = [];
      if (isHotMode) {
        if (isNum(wEx)) {
          cues.push(`<span class="${clsPct(wEx)}">偏${(wEx * 100 >= 0 ? "+" : "") + (wEx * 100).toFixed(1)}%</span>`);
        }
        if (item.limit_up_count > 0) {
          cues.push(`<span class="c-up">停${item.limit_up_count}</span>`);
        } else if (isNum(item.board_amount_ratio_20d) && item.board_amount_ratio_20d >= 1.5) {
          cues.push(`<span class="c-amber">${item.board_amount_ratio_20d.toFixed(1)}x</span>`);
        }
        if (item.capacity_tier === "micro_branch") {
          cues.push(`<span class="c-muted" title="小微支线（占两市成交<1.0%且无≥3板高标），热度已按容量护栏折减">微</span>`);
        }
        if (item.trap && item.trap.verdict === "trap_warning") {
          cues.push(`<span class="c-amber" title="${esc(item.trap.label)}">⚠</span>`);
        } else if (item.trap && item.trap.verdict === "healthy_divergence") {
          cues.push(`<span class="c-cyan" title="${esc(item.trap.label)}">分</span>`);
        }
      } else {
        if (mode === "evening" && isNum(item.evening_catalyst_weight) && item.evening_catalyst_weight > 0) {
          const tierShort = item.top_authority_tier === "T1" || item.top_authority_tier === "T2" || item.top_authority_tier === "T3"
            ? `${item.top_authority_tier}·`
            : "";
          cues.push(`<span class="c-amber">${tierShort}${item.evening_catalyst_weight.toFixed(1)}</span>`);
        }
        if (item.limit_up_count > 0) cues.push(`<span class="c-up">停${item.limit_up_count}</span>`);
        if (mode !== "evening" && item.evening_news_count > 0) cues.push(`<span class="c-amber">晚${item.evening_news_count}</span>`);
        else if (mode !== "evening" && item.daytime_news_count > 0) cues.push(`<span class="c-sub">讯${item.daytime_news_count}</span>`);
        if (item.clarification_count > 0) cues.push(`<span class="c-muted">澄${item.clarification_count}</span>`);
        if (mode === "evening") {
          if (item.front_run_risk) cues.push(`<span class="c-up" data-tip="近3日已有资金先动(≥6%)+晚间催化共振（2年实证优于纯低位冷门）">共振</span>`);
          else cues.push(`<span class="c-muted" data-tip="盘面尚未启动的纯晚间催化（2年实证无独立超额，需次日早盘竞价确认）">待竞价</span>`);
        } else if (item.trap && item.trap.verdict === "trap_warning") {
          cues.push(`<span class="c-amber">⚠</span>`);
        } else if (item.trap && item.trap.verdict === "healthy_divergence") {
          cues.push(`<span class="c-cyan">分</span>`);
        } else if (mode === "hot" && idx < 5 && (item.board_amount_billion_cny || 0) >= 150) {
          cues.push(`<span class="c-cyan" data-tip="排雷稳健 + 核心容量主线（2年次日跑赢胜率65%）">稳</span>`);
        }
      }

      const delayStyle = animateBars ? `animation-delay:${Math.min(idx * 18, 220)}ms;` : "animation:none;";
      const heatTip = h
        ? `主线热度 <b>${h.composite_score.toFixed(1)}</b>（探索性截面分位）<br/>` +
          `偏离 ${h.deviation_score.toFixed(0)} · 资金 ${h.capital_score.toFixed(0)} · 龙头 ${h.leader_score.toFixed(0)} · 承接 ${h.resilience_score.toFixed(0)} · 催化 ${h.catalyst_score.toFixed(0)}<br/>` +
          `资金偏离 ${fmtPct(h.weighted_excess_ret)} · 龙头5日 ${fmtPct(h.top3_ret_5d)}<br/>`
        : "";
      const trapColor = item.trap && item.trap.verdict === "healthy_divergence" ? "#7dd3fc" : "#fcd34d";
      const trapPrefix = item.trap && item.trap.verdict === "healthy_divergence" ? "● " : "⚠ ";
      const trapTip = item.trap && item.trap.flags && item.trap.flags.length
        ? `<br/><span style="color:${trapColor};">${trapPrefix}${item.trap.label}：${item.trap.flags.map((f) => f.label).join(" / ")}</span>`
        : "";
      const tip = esc(
        `<b>${item.board_name}</b><br/>${heatTip}今日等权 ${fmtPct(item.board_ret)} · 成交 ${fmtYi(item.board_amount_billion_cny)}` +
          `${isNum(item.board_amount_ratio_20d) ? ` (${item.board_amount_ratio_20d.toFixed(2)}x)` : ""} · 涨停 ${item.limit_up_count}家${trapTip}`
      );

      return `
        <div class="rank-row ${active}" data-board-key="${esc(key)}" data-tip="${tip}">
          <span class="rank-no num">${idx + 1}</span>
          <span class="rank-name">${esc(item.board_name)}</span>
          <div class="rank-bar-track">
            <div class="rank-bar-fill ${barCls}" style="width:${pctW.toFixed(1)}%;${delayStyle}"></div>
          </div>
          ${valHtml}
          <span class="rank-meta num">${cues.join(" ")}</span>
        </div>
      `;
    })
    .join("");

  wrap.querySelectorAll(".rank-row").forEach((el) => {
    el.addEventListener("click", () => selectBoard(el.dataset.boardKey));
  });
}

function selectBoard(key) {
  if (!key || key === state.selectedBoardKey) return;
  state.selectedBoardKey = key;
  state.newsPhase = "all";
  $$("#news-phase-tabs .seg").forEach((b) => b.classList.toggle("active", b.dataset.phase === "all"));

  // Update active state smoothly without restarting bar animation in Pane A
  $$("#chart-concept-rank .rank-row").forEach((r) => {
    const on = r.dataset.boardKey === key;
    r.classList.toggle("active", on);
    if (on) r.scrollIntoView({ block: "nearest", behavior: "smooth" });
  });
  $$("#mainline-family-strip .family-chip").forEach((c) => {
    c.classList.toggle("active", c.dataset.famKey === key);
  });
  renderConceptScatter();
  renderDrilldown();
}
