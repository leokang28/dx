// Tab 3: Multi-day mainline rotation matrix, market overview timeline, and dual lifecycle SVGs.
// ==================== TAB 3: 主线轮动 (Live Multi-Day Heat Matrix & Lifecycle) ====================
let rotationReqSeq = 0;
let rotationAbortCtrl = null;
async function loadRotationTab() {
  const seq = ++rotationReqSeq;
  if (rotationAbortCtrl) rotationAbortCtrl.abort();
  const ctrl = new AbortController();
  rotationAbortCtrl = ctrl;
  state.rotationLoaded = true;
  const host = $("#rotation-matrix-host");
  host.innerHTML = `<div class="empty-hint">加载近 ${state.rotationDays} 日主线轮动矩阵...</div>`;
  try {
    const data = await apiJson(`/api/v2/daily-brief/rotation?days=${state.rotationDays}`, {
      signal: ctrl.signal,
    });
    if (seq !== rotationReqSeq) return;
    state.rotationData = data;
    const dates = data.dates || [];
    const boards = data.boards || [];
    if (!dates.length || !boards.length) {
      host.innerHTML = `<div class="empty-hint">暂无多日复盘数据</div>`;
      return;
    }
    $("#rotation-range-meta").textContent = `${dates[0].date} ~ ${dates[dates.length - 1].date}（${dates.length} 交易日）`;
    const topPersist = boards.slice(0, 3).map((b) => `${b.board_name}(${b.active_days}天)`).join(" · ");
    const latestDay = dates[dates.length - 1];
    $("#rotation-kpis").innerHTML = `
      <div class="stat-pair"><span>持续霸榜主线</span><strong>${esc(topPersist)}</strong></div>
      <div class="stat-pair"><span>最新最强 (${esc(latestDay.date.slice(5))})</span><strong class="c-up">${esc(latestDay.top_concept || "—")}</strong></div>
    `;

    if (!state.selectedRotationCode || !boards.some((b) => b.board_code === state.selectedRotationCode)) {
      state.selectedRotationCode = boards[0].board_code;
    }
    renderRotationMarketTimeline(dates);
    renderRotationMatrix();
    renderRotationDetail();
    if (state.activeTab === "sentiment") renderSentimentCycleSvg(dates);
  } catch (err) {
    if (err && err.name === "AbortError") return;
    host.innerHTML = `<div class="empty-hint">加载主线轮动失败: ${esc(err.message)}</div>`;
  }
}

function renderRotationMarketTimeline(dates) {
  const host = $("#rot-market-timeline");
  if (!host) return;
  renderMarketOverviewTimelineSvg(host, dates, { compact: false });
}

function setOverviewVisualMode(mode) {
  state.overviewVisualMode = mode || "trend";
  $$("#overview-chart-tabs .seg").forEach((b) =>
    b.classList.toggle("active", b.dataset.vmode === state.overviewVisualMode)
  );
  renderConceptScatter();
}

/**
 * Shared Dual-Panel Market Overview Trend SVG (clean trend curves + outlier-resistant scale):
 *  - Panel A: Total Market Turnover curve + 5-day MA dashed line + 1万亿/7千亿 reference lines
 *  - Panel B: Same-unit 3-line sentiment trend — Limit-Up (red solid) vs Limit-Down (green solid)
 *    + Broken Boards (amber dashed), with smart P90 cap so a single 500+ burst day never squashes
 *    the remaining 24 sessions (extreme peaks get a crisp `571↑` top badge).
 */
function renderMarketOverviewTimelineSvg(host, dates, opts = {}) {
  if (!host || !dates || !dates.length) {
    if (host) host.innerHTML = `<div class="empty-hint">暂无全市场时间轴数据</div>`;
    return;
  }
  const compact = Boolean(opts.compact);
  const n = dates.length;
  const amts = dates.map((d) => d.total_amount_billion_cny || 0);
  const ma5Amts = amts.map((_, i) => {
    const start = Math.max(0, i - 4);
    let sum = 0;
    let cnt = 0;
    for (let j = start; j <= i; j++) {
      if (amts[j] > 0) {
        sum += amts[j];
        cnt++;
      }
    }
    return cnt > 0 ? sum / cnt : 0;
  });
  const posAmts = amts.filter((v) => v > 0);
  const rawMaxAmt = Math.max(10500, ...posAmts);
  const rawMinAmt = Math.min(...(posAmts.length ? posAmts : [7000]));
  const maxAmt = rawMaxAmt * 1.08;
  const minAmt = Math.max(0, Math.min(rawMinAmt * 0.88, rawMinAmt > 9500 ? 9000 : 6500));

  // Smart outlier-resistant cap for count curves (prevents 1 extreme 500+ day from flattening all other days).
  const allCnts = [];
  dates.forEach((d) => {
    allCnts.push(d.limit_up_count || 0, d.broken_limit_up_count || 0, d.limit_down_count || 0);
  });
  allCnts.sort((a, b) => b - a);
  const trueMaxCnt = Math.max(40, allCnts[0] || 0);
  const p90Idx = Math.min(allCnts.length - 1, Math.max(2, Math.floor(allCnts.length * 0.08)));
  const robustTop = Math.max(100, Math.ceil(((allCnts[p90Idx] || 80) * 1.25) / 20) * 20);
  const yCap = trueMaxCnt > robustTop * 1.35 ? robustTop : Math.max(80, Math.ceil((trueMaxCnt * 1.12) / 20) * 20);

  const fmtWanYi = (v) => (v >= 10000 ? `${(v / 10000).toFixed(2)}万亿` : `${Math.round(v)}亿`);
  const buildTip = (d, i) =>
    esc(
      `<b>${d.date} 全市场趋势</b>${d.sentiment_stage ? ` · ${d.sentiment_stage}` : ""}<br/>` +
        `两市成交 <b>${fmtYi(d.total_amount_billion_cny)}</b>` +
        (ma5Amts[i] > 0 ? ` (5日均 ${fmtYi(ma5Amts[i])})` : "") +
        ` · 全A等权 ${fmtPct(d.equal_weight_ret)}<br/>` +
        `涨停 <b style="color:#f87171;">${d.limit_up_count}</b> · 跌停 <b style="color:#4ade80;">${d.limit_down_count ?? "—"}</b> · 炸板 <b style="color:#fbbf24;">${d.broken_limit_up_count ?? "—"}</b>` +
        (isNum(d.broken_board_rate) ? ` (${(d.broken_board_rate * 100).toFixed(0)}%)` : "") +
        `<br/>涨 ${d.up_count} / 跌 ${d.down_count} · 大面 ${d.big_loss_count ?? "—"} · 最高连板 <b style="color:#fcd34d;">${d.max_limit_up_streak ?? "—"}板</b><br/>` +
        `主线#1: ${d.top_concept || "—"}<br/><span style="color:#a1a1aa;">点击跳转该日复盘</span>`
    );

  const drawTurnoverPanel = (x0, y0, pw, ph, labelStep) => {
    let s = "";
    const step = pw / Math.max(1, n);
    const sy = (v) => y0 + ph - ((Math.max(minAmt, Math.min(maxAmt, v)) - minAmt) / Math.max(1, maxAmt - minAmt)) * ph;

    // Subtle horizontal bounds & adaptive period-average turnover guide (replaces stale 1万亿/7千亿 lines)
    s += `<line x1="${x0}" y1="${y0}" x2="${x0 + pw}" y2="${y0}" stroke="rgba(255,255,255,0.05)" />`;
    s += `<line x1="${x0}" y1="${(y0 + ph).toFixed(1)}" x2="${x0 + pw}" y2="${(y0 + ph).toFixed(1)}" stroke="rgba(255,255,255,0.09)" />`;
    s += `<text x="${x0 - 4}" y="${(y0 + 7).toFixed(1)}" text-anchor="end" fill="#52525b" font-size="8" font-family="ui-monospace,monospace">${fmtWanYi(rawMaxAmt)}</text>`;
    if (posAmts.length >= 2) {
      const avgAmt = posAmts.reduce((a, b) => a + b, 0) / posAmts.length;
      if (avgAmt > minAmt + (maxAmt - minAmt) * 0.06 && avgAmt < maxAmt - (maxAmt - minAmt) * 0.08) {
        const py = sy(avgAmt);
        s += `<line x1="${x0}" y1="${py.toFixed(1)}" x2="${x0 + pw}" y2="${py.toFixed(1)}" stroke="#38bdf8" stroke-opacity="0.32" stroke-dasharray="3 3" />`;
        s += `<text x="${x0 - 4}" y="${(py + 3).toFixed(1)}" text-anchor="end" fill="#38bdf8" fill-opacity="0.80" font-size="7.8" font-family="ui-monospace,monospace">均${fmtWanYi(avgAmt)}</text>`;
      }
    }

    let line = "";
    let maLine = "";
    let area = "";
    let peakIdx = 0;
    for (let i = 1; i < n; i++) {
      if (amts[i] > amts[peakIdx]) peakIdx = i;
    }
    dates.forEach((d, i) => {
      const cx = x0 + i * step + step / 2;
      const ay = sy(amts[i]);
      line += `${line ? " L" : "M"}${cx.toFixed(1)},${ay.toFixed(1)}`;
      area += `${area ? " L" : `M${cx.toFixed(1)},${(y0 + ph).toFixed(1)} L`}${cx.toFixed(1)},${ay.toFixed(1)}`;
      if (i === n - 1) area += ` L${cx.toFixed(1)},${(y0 + ph).toFixed(1)} Z`;
      if (ma5Amts[i] > 0) {
        const my = sy(ma5Amts[i]);
        maLine += `${maLine ? " L" : "M"}${cx.toFixed(1)},${my.toFixed(1)}`;
      }
      if (i === 0 || i === n - 1 || i % labelStep === 0) {
        s += `<text x="${cx.toFixed(1)}" y="${(y0 + ph + 12).toFixed(1)}" text-anchor="middle" fill="#63636e" font-size="8.2" font-family="ui-monospace,monospace">${esc(d.date.slice(5))}</text>`;
      }
    });
    if (area) s += `<path d="${area}" fill="rgba(56,189,248,0.09)" pointer-events="none" />`;
    if (maLine) s += `<path d="${maLine}" fill="none" stroke="rgba(212,212,216,0.42)" stroke-width="1.2" stroke-dasharray="3 2.5" pointer-events="none" />`;
    if (line) s += `<path d="${line}" fill="none" stroke="#38bdf8" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" pointer-events="none" />`;

    // Highlight peak & latest point cleanly
    const lx = x0 + (n - 1) * step + step / 2;
    const ly = sy(amts[n - 1]);
    s += `<circle cx="${lx.toFixed(1)}" cy="${ly.toFixed(1)}" r="3.1" fill="#38bdf8" stroke="#09090b" stroke-width="1" pointer-events="none" />`;
    if (peakIdx > 0 && peakIdx < n - 1 && amts[peakIdx] > amts[n - 1] * 1.15) {
      const px = x0 + peakIdx * step + step / 2;
      const py = sy(amts[peakIdx]);
      s += `<circle cx="${px.toFixed(1)}" cy="${py.toFixed(1)}" r="2.3" fill="#7dd3fc" stroke="#09090b" stroke-width="0.8" pointer-events="none" />`;
      s += `<text x="${px.toFixed(1)}" y="${Math.max(y0 + 8, py - 5).toFixed(1)}" text-anchor="middle" fill="#7dd3fc" font-size="7.8" font-family="ui-monospace,monospace" pointer-events="none">${fmtWanYi(amts[peakIdx])}</text>`;
    }
    dates.forEach((d, i) => {
      s += `<rect x="${(x0 + i * step).toFixed(1)}" y="${y0}" width="${step.toFixed(1)}" height="${ph}" fill="transparent" style="cursor:pointer;" data-tl-jump-date="${esc(d.date)}" data-tip="${buildTip(d, i)}" />`;
    });
    return s;
  };

  const drawBreadthLinesPanel = (x0, y0, pw, ph, labelStep) => {
    let s = "";
    const step = pw / Math.max(1, n);
    const sy = (v) => y0 + ph - (Math.min(yCap, Math.max(0, v)) / yCap) * ph;

    // Clean 0 / mid / cap gridlines
    [yCap, Math.round(yCap / 2), 0].forEach((gv) => {
      const py = sy(gv);
      s += `<line x1="${x0}" y1="${py.toFixed(1)}" x2="${x0 + pw}" y2="${py.toFixed(1)}" stroke="rgba(255,255,255,${gv === 0 ? "0.10" : "0.05"})" />`;
      if (gv > 0) {
        s += `<text x="${x0 - 4}" y="${(py + 3).toFixed(1)}" text-anchor="end" fill="#52525b" font-size="8" font-family="ui-monospace,monospace">${gv}</text>`;
      }
    });

    let luLine = "";
    let luArea = "";
    let ldLine = "";
    let ldArea = "";
    let brkLine = "";
    const outlierBadges = [];

    dates.forEach((d, i) => {
      const cx = x0 + i * step + step / 2;
      const lu = d.limit_up_count || 0;
      const ld = d.limit_down_count || 0;
      const brk = d.broken_limit_up_count || 0;

      const yLu = sy(lu);
      const yLd = sy(ld);
      const yBrk = sy(brk);

      luLine += `${luLine ? " L" : "M"}${cx.toFixed(1)},${yLu.toFixed(1)}`;
      luArea += `${luArea ? " L" : `M${cx.toFixed(1)},${(y0 + ph).toFixed(1)} L`}${cx.toFixed(1)},${yLu.toFixed(1)}`;
      ldLine += `${ldLine ? " L" : "M"}${cx.toFixed(1)},${yLd.toFixed(1)}`;
      ldArea += `${ldArea ? " L" : `M${cx.toFixed(1)},${(y0 + ph).toFixed(1)} L`}${cx.toFixed(1)},${yLd.toFixed(1)}`;
      brkLine += `${brkLine ? " L" : "M"}${cx.toFixed(1)},${yBrk.toFixed(1)}`;
      if (i === n - 1) {
        luArea += ` L${cx.toFixed(1)},${(y0 + ph).toFixed(1)} Z`;
        ldArea += ` L${cx.toFixed(1)},${(y0 + ph).toFixed(1)} Z`;
      }

      if (lu > yCap) outlierBadges.push({ cx, val: lu, color: "#f87171" });
      else if (ld > yCap) outlierBadges.push({ cx, val: ld, color: "#4ade80" });

      if (i === 0 || i === n - 1 || i % labelStep === 0) {
        s += `<text x="${cx.toFixed(1)}" y="${(y0 + ph + 12).toFixed(1)}" text-anchor="middle" fill="#63636e" font-size="8.2" font-family="ui-monospace,monospace">${esc(d.date.slice(5))}</text>`;
      }
    });

    if (luArea) s += `<path d="${luArea}" fill="rgba(239,68,68,0.10)" pointer-events="none" />`;
    if (ldArea) s += `<path d="${ldArea}" fill="rgba(34,197,94,0.09)" pointer-events="none" />`;
    if (brkLine) s += `<path d="${brkLine}" fill="none" stroke="#f59e0b" stroke-opacity="0.72" stroke-width="1.25" stroke-dasharray="3 2.5" stroke-linejoin="round" pointer-events="none" />`;
    if (ldLine) s += `<path d="${ldLine}" fill="none" stroke="#22c55e" stroke-width="1.85" stroke-linejoin="round" stroke-linecap="round" pointer-events="none" />`;
    if (luLine) s += `<path d="${luLine}" fill="none" stroke="#ef4444" stroke-width="2.0" stroke-linejoin="round" stroke-linecap="round" pointer-events="none" />`;

    // Outlier ceiling callout pills (e.g. `571↑`) so extreme bursts stay visible without squashing trend lines
    let lastOutX = -999;
    outlierBadges.forEach((ob) => {
      if (ob.cx - lastOutX < 28) return;
      lastOutX = ob.cx;
      s += `<circle cx="${ob.cx.toFixed(1)}" cy="${(y0 + 1).toFixed(1)}" r="2.8" fill="${ob.color}" stroke="#09090b" stroke-width="0.9" pointer-events="none" />`;
      s += `<text x="${ob.cx.toFixed(1)}" y="${(y0 + 11).toFixed(1)}" text-anchor="middle" fill="${ob.color}" font-size="8" font-weight="700" font-family="ui-monospace,monospace" pointer-events="none">${ob.val}↑</text>`;
    });

    // Latest day endpoint dots + non-overlapping right-edge callouts
    const last = dates[n - 1];
    if (last) {
      const lx = x0 + (n - 1) * step + step / 2;
      const pts = [
        { val: last.limit_up_count || 0, y: sy(last.limit_up_count || 0), col: "#f87171", lbl: `停${last.limit_up_count || 0}` },
        { val: last.limit_down_count || 0, y: sy(last.limit_down_count || 0), col: "#4ade80", lbl: `跌${last.limit_down_count || 0}` },
        { val: last.broken_limit_up_count || 0, y: sy(last.broken_limit_up_count || 0), col: "#fbbf24", lbl: `炸${last.broken_limit_up_count || 0}` },
      ];
      pts.forEach((p) => {
        s += `<circle cx="${lx.toFixed(1)}" cy="${p.y.toFixed(1)}" r="2.7" fill="${p.col}" stroke="#09090b" stroke-width="0.9" pointer-events="none" />`;
      });
      // Sort vertically and separate overlapping endpoint labels by >= 9px
      const lbls = [...pts].sort((a, b) => a.y - b.y);
      for (let i = 1; i < lbls.length; i++) {
        if (lbls[i].y - lbls[i - 1].y < 9.5) {
          lbls[i].y = Math.min(y0 + ph, lbls[i - 1].y + 9.5);
        }
      }
      lbls.forEach((p) => {
        s += `<text x="${(x0 + pw + 3).toFixed(1)}" y="${(p.y + 3).toFixed(1)}" fill="${p.col}" font-size="8" font-weight="600" font-family="ui-monospace,monospace" pointer-events="none">${p.lbl}</text>`;
      });
    }

    dates.forEach((d, i) => {
      s += `<rect x="${(x0 + i * step).toFixed(1)}" y="${y0}" width="${step.toFixed(1)}" height="${ph}" fill="transparent" style="cursor:pointer;" data-tl-jump-date="${esc(d.date)}" data-tip="${buildTip(d, i)}" />`;
    });
    return s;
  };

  const last = dates[n - 1];
  let W, H, svg = "";
  if (compact) {
    W = 460;
    H = 228;
    const m = { l: 38, r: 34, t: 16, b: 16 };
    const pw = W - m.l - m.r;
    const topH = 78;
    const botTop = m.t + topH + 26;
    const botH = H - botTop - m.b;
    const labelStep = Math.max(1, Math.floor(n / 4));
    const amtDiff = last && ma5Amts[n - 1] > 0 ? last.total_amount_billion_cny >= ma5Amts[n - 1] : null;
    const volState = amtDiff === null ? "" : amtDiff ? "放量于5日均" : "缩量于5日均";
    svg += `
      <text x="${m.l}" y="11" fill="#d4d4d8" font-size="9.5" font-weight="600">两市成交额(青) &amp; 5日均量(虚线)</text>
      <text x="${m.l + pw}" y="11" text-anchor="end" fill="${amtDiff ? "#38bdf8" : "#a1a1aa"}" font-size="8.8">${last ? `${fmtWanYi(last.total_amount_billion_cny)} · ${volState}` : ""}</text>
      <text x="${m.l}" y="${botTop - 6}" fill="#d4d4d8" font-size="9.5" font-weight="600">多空剪刀差：涨停(红) vs 跌停(绿) · 炸板(橙虚)</text>
      <text x="${m.l + pw}" y="${botTop - 6}" text-anchor="end" fill="#fcd34d" font-size="8.5" font-family="ui-monospace,monospace">高${last ? (last.max_limit_up_streak ?? "—") : "—"}板</text>
    `;
    svg += drawTurnoverPanel(m.l, m.t, pw, topH, labelStep);
    svg += drawBreadthLinesPanel(m.l, botTop, pw, botH, labelStep);
  } else {
    W = 1180;
    H = 126;
    const m = { l: 46, r: 38, t: 20, b: 18 };
    const gap = 58;
    const panelW = (W - m.l - m.r - gap) / 2;
    const ph = H - m.t - m.b;
    const p1x = m.l;
    const p2x = m.l + panelW + gap;
    const labelStep = Math.max(1, Math.floor(n / 6));
    const amtDiff = last && ma5Amts[n - 1] > 0 ? last.total_amount_billion_cny >= ma5Amts[n - 1] : null;
    const volTag = amtDiff === null ? "" : amtDiff ? "▲高于5日均量" : "▼低于5日均量";
    const bullBear = last && isNum(last.limit_down_count)
      ? last.limit_down_count > last.limit_up_count
        ? "⚠ 跌停高于涨停（退潮警报）"
        : "● 涨停占优"
      : "";
    svg += `
      <text x="${p1x}" y="12" fill="#d4d4d8" font-size="10.5" font-weight="600">全市场两市成交额(青) &amp; 5日均量(虚线)</text>
      <text x="${p1x + panelW}" y="12" text-anchor="end" fill="${amtDiff ? "#38bdf8" : "#a1a1aa"}" font-size="9.2" font-family="ui-monospace,monospace">${last ? `${fmtWanYi(last.total_amount_billion_cny)} · ${volTag}` : ""}</text>
      <text x="${p2x}" y="12" fill="#d4d4d8" font-size="10.5" font-weight="600">全市场多空情绪趋势：涨停(红) vs 跌停(绿) · 炸板(橙虚)</text>
      <text x="${p2x + panelW}" y="12" text-anchor="end" fill="${last && (last.limit_down_count || 0) > (last.limit_up_count || 0) ? "#4ade80" : "#f87171"}" font-size="9.2" font-family="ui-monospace,monospace">${bullBear}${last ? ` · 高${last.max_limit_up_streak ?? 0}板` : ""}</text>
    `;
    svg += drawTurnoverPanel(p1x, m.t, panelW, ph, labelStep);
    svg += drawBreadthLinesPanel(p2x, m.t, panelW, ph, labelStep);
  }

  host.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid meet">${svg}</svg>`;
  host.querySelectorAll("[data-tl-jump-date]").forEach((el) => {
    el.addEventListener("click", () => {
      const dt = el.getAttribute("data-tl-jump-date");
      if (dt) loadDailyTab(dt);
      if (state.activeTab !== "daily") switchTab("daily");
    });
  });
}
