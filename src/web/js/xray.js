// Tab 4: Live stock X-ray (60d K-line SVG, concept memberships, and CLS news timeline).
// ==================== TAB 3: 个股透视 (Live 2026 K-Line + Concepts + News) ====================
function renderXrayQuickChips() {
  const host = $("#xray-quick-chips");
  if (!host) return;
  const picks = [];
  const seen = new Set();
  if (state.brief) {
    const hotBoards = state.brief.top_hot_concepts && state.brief.top_hot_concepts.length
      ? state.brief.top_hot_concepts
      : state.brief.top_strong_concepts || [];
    for (const b of hotBoards.slice(0, 4)) {
      const sorted = [...(b.top_stocks || [])].sort(
        (a, c) => (isNum(c.ret_5d) ? c.ret_5d : -99) - (isNum(a.ret_5d) ? a.ret_5d : -99)
      );
      for (const s of sorted.slice(0, 3)) {
        if (!seen.has(s.security_id) && picks.length < 8) {
          seen.add(s.security_id);
          picks.push({ id: s.security_id, name: s.security_name, board: b.board_name, r5: s.ret_5d });
        }
      }
    }
  }
  if (!picks.length) {
    picks.push(
      { id: "000158.SZ", name: "常山北明", board: "华为昇腾", r5: null },
      { id: "002261.SZ", name: "拓维信息", board: "华为昇腾", r5: null },
      { id: "600410.SH", name: "华胜天成", board: "华为昇腾", r5: null }
    );
  }
  host.innerHTML = picks
    .map(
      (p) => `
    <button class="hot-chip ${p.id === state.xraySymbol ? "active" : ""}" data-quick-sym="${esc(p.id)}" data-tip="${esc(`所属主线：${p.board}`)}">
      <span>${esc(p.name)}</span>
      ${isNum(p.r5) ? `<span class="num ${clsPct(p.r5)}">${fmtPct(p.r5, 0)}</span>` : ""}
    </button>
  `
    )
    .join("");
  host.querySelectorAll("[data-quick-sym]").forEach((btn) => {
    btn.addEventListener("click", () => loadStockXray(btn.dataset.quickSym));
  });
}

async function loadXrayTab() {
  state.xrayLoaded = true;
  renderXrayQuickChips();
  if (state.xraySymbol) {
    await loadStockXray(state.xraySymbol);
    return;
  }
  const firstChip = $("#xray-quick-chips [data-quick-sym]");
  const defaultSym = firstChip ? firstChip.getAttribute("data-quick-sym") : "000158.SZ";
  await loadStockXray(defaultSym);
}

let xraySearchTimer = null;
let xraySearchSeq = 0;
let xraySearchAbortCtrl = null;
async function runXraySearch(q) {
  const drop = $("#xray-search-dropdown");
  const trimmed = (q || "").trim();
  const seq = ++xraySearchSeq;
  if (xraySearchAbortCtrl) xraySearchAbortCtrl.abort();
  if (!trimmed) {
    drop.classList.add("hidden");
    drop.innerHTML = "";
    return;
  }
  const ctrl = new AbortController();
  xraySearchAbortCtrl = ctrl;
  try {
    const res = await apiJson(
      `/api/v2/stocks/search?q=${encodeURIComponent(trimmed)}&limit=12`,
      { signal: ctrl.signal }
    );
    if (seq !== xraySearchSeq) return;
    const items = res.items || [];
    if (!items.length) {
      drop.innerHTML = `<div class="empty-hint" style="padding:12px;">未找到匹配股票</div>`;
      drop.classList.remove("hidden");
      return;
    }
    drop.innerHTML = items
      .map(
        (it) => `
      <div class="search-drop-item" data-pick-sym="${esc(it.security_id)}">
        <div>
          <b>${esc(it.security_name)}</b>
          <small class="c-muted num" style="margin-left:5px;">${esc(it.security_id)}</small>
          ${it.industry ? `<span class="tag tag-muted" style="margin-left:5px;">${esc(it.industry)}</span>` : ""}
        </div>
        <span class="c-muted" style="font-size:10.5px;max-width:130px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc((it.core_concepts || []).slice(0, 2).join("·"))}</span>
      </div>
    `
      )
      .join("");
    drop.classList.remove("hidden");
    drop.querySelectorAll("[data-pick-sym]").forEach((el) => {
      el.addEventListener("click", () => {
        drop.classList.add("hidden");
        $("#xray-search-input").value = "";
        loadStockXray(el.dataset.pickSym);
      });
    });
  } catch (err) {
    if (err && err.name === "AbortError") return;
    drop.classList.add("hidden");
  }
}

let xrayLoadSeq = 0;
let xrayLoadAbortCtrl = null;
async function loadStockXray(symbol) {
  if (!symbol) return;
  const seq = ++xrayLoadSeq;
  if (xrayLoadAbortCtrl) xrayLoadAbortCtrl.abort();
  const ctrl = new AbortController();
  xrayLoadAbortCtrl = ctrl;
  state.xraySymbol = symbol;
  state.xrayLoaded = true;
  renderXrayQuickChips();
  $("#xray-kline-chart").innerHTML = `<div class="empty-hint">加载 ${esc(symbol)} 行情、概念与财联社新闻...</div>`;
  try {
    const data = await apiJson(
      `/api/v2/stocks/${encodeURIComponent(symbol)}/xray?days=${state.xrayDays}`,
      { signal: ctrl.signal }
    );
    if (seq !== xrayLoadSeq) return;
    state.xrayData = data;
    renderXrayView();
    renderControlledSlot("xray.panels.extra", $("#slot-xray-panels-extra"), { xray: data, symbol });
    syncUrlHash();
  } catch (err) {
    if (err && err.name === "AbortError") return;
    $("#xray-kline-chart").innerHTML = `<div class="empty-hint">个股透视加载失败: ${esc(err.message)}</div>`;
  }
}

function renderXrayView() {
  const d = state.xrayData;
  if (!d) return;

  const streakTag = d.streak_days >= 2
    ? `<span class="tag tag-up">${d.streak_days}连板</span>`
    : d.touched_limit_up_broken
      ? `<span class="tag tag-down">最近炸板</span>`
      : "";
  const rec = d.recognition_60d;
  const recTag = rec && rec.badge
    ? `<span class="tag ${rec.badge === "高记忆老龙" ? "tag-amber" : rec.badge === "近期熟脸" ? "tag-cyan" : "tag-muted"}" data-tip="${esc(`近20日主线上榜 ${rec.mainline_hits_20d}次 · 近60日上榜 ${rec.mainline_hits_60d}次 · 涨停 ${rec.limit_up_days_60d}日 · 最高 ${rec.max_streak_60d}板`)}">${esc(rec.badge)}</span>`
    : "";
  $("#xray-stock-title").innerHTML = `
    <span class="pane-title" style="font-size:14.5px;">${esc(d.security_name)}</span>
    <span class="pane-meta num">${esc(d.security_id)}</span>
    ${streakTag}
    ${recTag}
    ${d.industry ? `<span class="tag tag-ivory">${esc(d.industry)}</span>` : ""}
    <span class="tag tag-muted">${(d.concepts || []).length} 个细分概念</span>
  `;
  $("#xray-session-meta").textContent = d.latest_session ? `最新盘后 ${d.latest_session}` : "暂无日线";

  $("#xray-kpi-bar").innerHTML = `
    <div class="ckpi"><span>最新收盘</span><strong class="num">${fmtNum(d.latest_close)}<em class="ckpi-sub ${clsPct(d.daily_ret)}">${fmtPct(d.daily_ret, 2)}</em></strong></div>
    <div class="ckpi"><span>近5日涨幅</span><strong class="num ${clsPct(d.ret_5d)}">${fmtPct(d.ret_5d, 1)}</strong></div>
    <div class="ckpi"><span>近20日涨幅</span><strong class="num ${clsPct(d.ret_20d)}">${fmtPct(d.ret_20d, 1)}</strong></div>
    <div class="ckpi"><span>成交 · 量比</span><strong class="num">${fmtYi(d.amount_billion_cny)}<em class="ckpi-sub">${isNum(d.amount_ratio_20d) ? `${d.amount_ratio_20d.toFixed(1)}x` : "—"}</em></strong></div>
    <div class="ckpi"><span>换手率</span><strong class="num">${isNum(d.turnover) ? `${d.turnover.toFixed(2)}%` : "—"}</strong></div>
  `;

  // 10d (+100%) & 30d (+200%) Severe Abnormal Fluctuation Monitor Strip
  const anomEl = $("#xray-anomaly-strip");
  const a = d.anomaly;
  if (anomEl && a) {
    const p10 = isNum(a.dev_10d) ? Math.max(0, Math.min(100, a.dev_10d * 100)) : 0;
    const p30 = isNum(a.dev_30d) ? Math.max(0, Math.min(100, (a.dev_30d / 2.0) * 100)) : 0;
    const c10 = p10 >= 90 ? "#ef4444" : p10 >= 65 ? "#e5a93c" : "#52525b";
    const c30 = p30 >= 90 ? "#ef4444" : p30 >= 65 ? "#e5a93c" : "#52525b";
    const stCls = a.status === "triggered" ? "tag-up" : a.status === "imminent" ? "tag-amber" : a.status === "watch" ? "tag-ivory" : "tag-muted";
    const hr = a.next_day_min_headroom;
    const hrTxt = isNum(hr) ? (hr <= 0 ? "已超线" : fmtPct(hr, 1)) : "—";
    anomEl.className = `xray-anomaly-strip ${esc(a.status)}`;
    anomEl.innerHTML = `
      <div class="ctrl-group">
        <span class="tag ${stCls}">${esc(a.status_label)}</span>
        <span class="num">10日偏离 <b class="${p10 >= 70 ? "c-up" : "c-sub"}">${fmtPct(a.dev_10d, 1)}</b>/100%<span class="anom-bar-mini"><i style="width:${p10.toFixed(0)}%;background:${c10};"></i></span></span>
        <span class="num">30日偏离 <b class="${p30 >= 70 ? "c-up" : "c-sub"}">${fmtPct(a.dev_30d, 1)}</b>/200%<span class="anom-bar-mini"><i style="width:${p30.toFixed(0)}%;background:${c30};"></i></span></span>
      </div>
      <div class="ctrl-group num" data-tip="${esc(`基准指数：${a.benchmark_code}${a.benchmark_approx ? "（近似代理基准，实际以交易所公告为准）" : "（官方基准）"}<br/>明日10日红线空间 ${fmtPct(a.next_day_headroom_10d, 1)} · 30日红线空间 ${fmtPct(a.next_day_headroom_30d, 1)}`)}">
        <span class="c-muted">明日安全空间</span>
        <b class="${isNum(hr) && hr <= 0.12 ? "c-up" : isNum(hr) && hr <= 0.25 ? "c-amber" : "c-sub"}">${hrTxt}</b>
        <span class="c-muted">(${esc(a.benchmark_code)}${a.benchmark_approx ? "·近似" : ""})</span>
      </div>
    `;
  } else if (anomEl) {
    anomEl.className = "xray-anomaly-strip hidden";
    anomEl.innerHTML = "";
  }

  renderXrayKlineSvg(d);

  // Concepts list
  const concepts = d.concepts || [];
  $("#xray-concepts-meta").textContent = `${concepts.filter((c) => c.is_core).length} 个★核心`;
  const cHost = $("#xray-concepts-list");
  cHost.innerHTML = concepts.length
    ? concepts
        .map(
          (c) => `
        <div class="xray-concept-card" data-xray-rot="${esc(c.board_code)}">
          <div class="xray-concept-top">
            <div class="head-title-wrap">
              ${c.is_core ? `<span class="core-star">★</span>` : ""}
              <b style="font-size:12.5px;">${esc(c.board_name)}</b>
              ${c.is_core ? `<span class="tag tag-amber">核心关联</span>` : ""}
            </div>
            <span class="pane-meta num">${c.member_count}只 · 看轮动 →</span>
          </div>
          ${c.assoc_desc ? `<div class="xray-concept-desc">${esc(c.assoc_desc)}</div>` : ""}
        </div>
      `
        )
        .join("")
    : `<div class="empty-hint">该股暂无细分财联社概念映射</div>`;
  cHost.querySelectorAll("[data-xray-rot]").forEach((el) => {
    el.addEventListener("click", () => openMainlineRotation(el.dataset.xrayRot));
  });

  // Mainline hits strip
  const hits = d.mainline_hits || [];
  const hitEl = $("#xray-mainline-hits");
  if (hits.length) {
    hitEl.innerHTML = `<span class="c-muted">近期主线登榜：</span>` + hits
      .slice(0, 6)
      .map(
        (h) => `
      <button class="leader-chip-btn" data-hit-date="${esc(h.report_date)}" data-hit-code="${esc(h.board_code)}">
        <span class="num">${esc(h.report_date.slice(5))}</span>
        <span>${esc(h.board_name)}</span>
        ${isNum(h.heat_score) ? `<b class="c-up num">${h.heat_score.toFixed(0)}</b>` : ""}
      </button>
    `
      )
      .join("");
    hitEl.classList.remove("hidden");
    hitEl.querySelectorAll("[data-hit-date]").forEach((btn) => {
      btn.addEventListener("click", () => jumpToDailyBoard(btn.dataset.hitDate, btn.dataset.hitCode));
    });
  } else {
    hitEl.innerHTML = "";
    hitEl.classList.add("hidden");
  }

  renderXrayNews(d);
}

function renderXrayKlineSvg(d) {
  const host = $("#xray-kline-chart");
  const bars = d.kline_bars || [];
  if (!bars.length) {
    host.innerHTML = `<div class="empty-hint">暂无近期日K线数据</div>`;
    return;
  }
  const W = 640;
  const H = 235;
  const m = { l: 46, r: 12, t: 18, b: 20 };
  const pw = W - m.l - m.r;
  const priceH = 140;
  const volTop = m.t + priceH + 12;
  const volH = H - volTop - m.b;

  const highs = bars.map((b) => b.high);
  const lows = bars.map((b) => b.low);
  const pMax = Math.max(...highs);
  const pMin = Math.min(...lows);
  const pad = Math.max((pMax - pMin) * 0.08, pMax * 0.015);
  const yHi = pMax + pad;
  const yLo = Math.max(0, pMin - pad);
  const maxAmt = Math.max(0.1, ...bars.map((b) => b.amount_billion_cny || 0));

  const step = pw / bars.length;
  const cw = Math.max(2.5, Math.min(10, step * 0.62));
  const syP = (v) => m.t + ((yHi - v) / Math.max(1e-6, yHi - yLo)) * priceH;

  let svg = `
    <text x="${m.l}" y="11" fill="#a1a1aa" font-size="9.5" font-weight="600">${esc(d.security_name)} (${esc(d.security_id)}) 近 ${bars.length} 交易日 K 线 · 黄点=当日有财联社催化新闻</text>
    <text x="${W - m.r}" y="11" text-anchor="end" font-size="9"><tspan fill="#e5a93c">MA5</tspan> <tspan fill="#60a5fa">MA20</tspan></text>
  `;
  [yHi, (yHi + yLo) / 2, yLo].forEach((pv) => {
    const py = syP(pv);
    svg += `<line x1="${m.l}" y1="${py.toFixed(1)}" x2="${m.l + pw}" y2="${py.toFixed(1)}" stroke="rgba(255,255,255,0.05)" />`;
    svg += `<text x="${m.l - 4}" y="${(py + 3).toFixed(1)}" text-anchor="end" fill="#52525b" font-size="8.5" font-family="ui-monospace,monospace">${pv.toFixed(2)}</text>`;
  });

  let ma5Path = "";
  let ma20Path = "";
  bars.forEach((b, i) => {
    const cx = m.l + i * step + step / 2;
    const up = b.close >= b.open;
    const color = b.is_limit_up_approx ? "#dc2626" : up ? "#ef4444" : "#10b981";
    const yTop = syP(Math.max(b.open, b.close));
    const yBot = syP(Math.min(b.open, b.close));
    const bodyH = Math.max(1.4, yBot - yTop);
    const tip = esc(
      `<b>${b.session_date}</b>${b.is_limit_up_approx ? " · 涨停" : ""}<br/>` +
        `开 ${b.open.toFixed(2)} 高 ${b.high.toFixed(2)} 低 ${b.low.toFixed(2)} 收 ${b.close.toFixed(2)}<br/>` +
        `涨跌 ${fmtPct(b.daily_ret)} · 成交 ${fmtYi(b.amount_billion_cny)}${isNum(b.turnover) ? ` · 换手 ${b.turnover.toFixed(1)}%` : ""}` +
        (b.news_count > 0 ? `<br/><span style="color:#fcd34d;">● 当日关联催化新闻 ${b.news_count} 条</span>` : "")
    );
    svg += `<g data-tip="${tip}">`;
    svg += `<line x1="${cx.toFixed(1)}" y1="${syP(b.high).toFixed(1)}" x2="${cx.toFixed(1)}" y2="${syP(b.low).toFixed(1)}" stroke="${color}" stroke-width="1" />`;
    svg += `<rect x="${(cx - cw / 2).toFixed(1)}" y="${yTop.toFixed(1)}" width="${cw.toFixed(1)}" height="${bodyH.toFixed(1)}" fill="${color}" fill-opacity="0.9" rx="0.8" />`;
    const vh = Math.max(1.5, ((b.amount_billion_cny || 0) / maxAmt) * volH);
    svg += `<rect x="${(cx - cw / 2).toFixed(1)}" y="${(volTop + volH - vh).toFixed(1)}" width="${cw.toFixed(1)}" height="${vh.toFixed(1)}" fill="${color}" fill-opacity="0.48" rx="0.8" />`;
    if (b.news_count > 0) {
      svg += `<circle cx="${cx.toFixed(1)}" cy="${Math.max(m.t + 4, syP(b.high) - 5).toFixed(1)}" r="3.2" fill="#e5a93c" stroke="#09090b" stroke-width="0.8" />`;
    }
    svg += `</g>`;

    if (isNum(b.ma5)) ma5Path += `${ma5Path ? " L" : "M"}${cx.toFixed(1)},${syP(b.ma5).toFixed(1)}`;
    if (isNum(b.ma20)) ma20Path += `${ma20Path ? " L" : "M"}${cx.toFixed(1)},${syP(b.ma20).toFixed(1)}`;

    if (i === 0 || i === bars.length - 1 || i % Math.max(1, Math.floor(bars.length / 5)) === 0) {
      svg += `<text x="${cx.toFixed(1)}" y="${H - 5}" text-anchor="middle" fill="#63636e" font-size="8.5" font-family="ui-monospace,monospace">${esc(b.session_date.slice(5))}</text>`;
    }
  });

  if (ma20Path) svg += `<path d="${ma20Path}" fill="none" stroke="#60a5fa" stroke-width="1.2" stroke-opacity="0.75" pointer-events="none" />`;
  if (ma5Path) svg += `<path d="${ma5Path}" fill="none" stroke="#e5a93c" stroke-width="1.3" stroke-opacity="0.9" pointer-events="none" />`;

  host.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid meet">${svg}</svg>`;
}

function renderXrayNews(d) {
  const host = $("#xray-news-list");
  const all = d.news_items || [];
  const shown = state.xrayNewsFilter === "direct" ? all.filter((n) => !n.is_recap) : all;
  $("#xray-news-meta").textContent = `${shown.length}/${all.length} 条`;
  if (!shown.length) {
    host.innerHTML = `<div class="empty-hint">近期暂无${state.xrayNewsFilter === "direct" ? "直接公告/催化" : ""}新闻（可切换「全部」查看复盘汇总）</div>`;
    return;
  }
  host.innerHTML = shown
    .map((n, i) => {
      const lvlCls = n.level === "B" ? "tag-up" : "tag-muted";
      const recapTag = n.is_recap ? `<span class="tag tag-muted">复盘汇总</span>` : `<span class="tag tag-amber">催化</span>`;
      return `
        <article class="news-item" style="animation-delay:${Math.min(i * 18, 220)}ms;">
          <div class="news-top">
            <div class="news-top-left">
              ${recapTag}
              <span class="tag ${lvlCls}">${esc(n.level)}级</span>
              ${n.primary_topic ? `<span class="tag tag-muted">${esc(n.primary_topic)}</span>` : ""}
              <span class="news-time num">${esc(n.published_at_shanghai.slice(5, 16))}</span>
            </div>
            <button class="similar-btn" data-xray-sim-idx="${i}" title="在历史财联社新闻库中检索类似催化">历史类似</button>
          </div>
          <div class="news-title">${esc(n.title)}</div>
          ${n.content_excerpt && n.content_excerpt !== n.title ? `<div class="news-excerpt">${esc(n.content_excerpt)}</div>` : ""}
        </article>
      `;
    })
    .join("");

  host.querySelectorAll("[data-xray-sim-idx]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      const item = shown[Number(btn.dataset.xraySimIdx)];
      if (item) openSimilarNewsModal(item);
    });
  });
}

