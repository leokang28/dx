// Tab 6: Stateless in-memory Trading Charter v1.0 ledger audit & application bootstrap.
// ==================== TAB 6: TRADING CHARTER LEDGER AUDIT ====================
function fmtCny(v) {
  if (!isNum(v)) return "—";
  const sign = v > 0 ? "+" : "";
  return `${sign}${Math.round(v).toLocaleString("zh-CN")}`;
}

async function decodeBrokerLedgerFile(file) {
  const buf = await file.arrayBuffer();
  const looksValid = (txt) => txt.includes("成交日期") || txt.includes("证券代码") || txt.includes("发生日期");
  try {
    const u8 = new TextDecoder("utf-8", { fatal: true }).decode(buf);
    if (looksValid(u8)) return { text: u8, encoding: "UTF-8" };
  } catch (_) {
    // Fall through to GB18030
  }
  try {
    const gb = new TextDecoder("gb18030").decode(buf);
    if (looksValid(gb)) return { text: gb, encoding: "GB18030" };
  } catch (_) {
    // Fall through to UTF-16LE
  }
  try {
    const u16 = new TextDecoder("utf-16le").decode(buf);
    if (looksValid(u16)) return { text: u16, encoding: "UTF-16LE" };
  } catch (_) {
    // Fall through
  }
  return { text: new TextDecoder("gb18030").decode(buf), encoding: "GB18030" };
}

async function handleAuditFilePicked(file) {
  if (!file) return;
  if (file.size > 10 * 1024 * 1024) {
    $("#audit-file-meta").textContent = "文件超过 10MB 限制，请分段导出后再上传";
    return;
  }
  $("#audit-file-meta").textContent = `正在解析 ${file.name}...`;
  try {
    const { text, encoding } = await decodeBrokerLedgerFile(file);
    const utf8Bytes = new TextEncoder().encode(text).length;
    if (utf8Bytes > 7.5 * 1024 * 1024) {
      $("#audit-file-meta").textContent = "转码 UTF-8 后超过 7.5MB 限制，请按季度分段导出后再上传";
      return;
    }
    state.auditFilename = file.name;
    state.auditLedgerText = text;
    const rowEst = Math.max(0, text.split(/\r?\n/).filter((l) => l.trim()).length - 1);
    $("#audit-file-meta").textContent = `${file.name} (${encoding} · ${rowEst}行)`;
    await runLedgerAudit();
  } catch (err) {
    $("#audit-file-meta").textContent = `读取失败: ${err.message}`;
  }
}

let auditAbort = null;
let auditReqSeq = 0;

async function runLedgerAudit() {
  if (!state.auditLedgerText) return;
  if (auditAbort) auditAbort.abort();
  const ac = new AbortController();
  auditAbort = ac;
  const seq = ++auditReqSeq;
  const btn = $("#btn-audit-run");
  const prevTxt = btn ? btn.textContent : "重算";
  if (btn) {
    btn.disabled = true;
    btn.textContent = "评测中...";
  }
  try {
    const capWan = Number(state.auditCapitalWan);
    const payload = {
      ledger_text: state.auditLedgerText,
      since: state.auditSince || null,
      until: null,
      stage: state.auditStage || 1,
      capital: Number.isFinite(capWan) && capWan > 0 ? capWan * 10000 : null,
      enrich_market: true,
    };
    const data = await apiJson("/api/v2/charter/audit-ledger", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
      signal: ac.signal,
    });
    if (seq !== auditReqSeq) return;
    state.auditData = data;
    renderAuditReport(data);
  } catch (err) {
    if (err && err.name === "AbortError") return;
    if (seq !== auditReqSeq) return;
    $("#audit-file-meta").textContent = `评测失败: ${err.message}`;
  } finally {
    if (seq === auditReqSeq && btn) {
      btn.disabled = false;
      btn.textContent = prevTxt;
    }
  }
}

function renderAuditReport(data) {
  if (!data) return;
  $("#audit-empty-state").classList.add("hidden");
  $("#audit-cockpit").classList.remove("hidden");

  $("#audit-stage-title").textContent = data.stage_name || `Stage ${data.stage}`;
  const rngTxt = data.range_start && data.range_end
    ? `${data.range_start} ~ ${data.range_end} · 闭环 ${data.closed_trade_count}笔`
    : `闭环 ${data.closed_trade_count}笔`;
  $("#audit-range-meta").textContent = rngTxt;

  const mktBadge = $("#audit-mkt-badge");
  if (mktBadge) {
    mktBadge.className = data.market_enriched ? "tag tag-cyan" : "tag tag-amber";
    mktBadge.textContent = data.market_enriched ? "已对齐K线·买点" : "离线模式(无K线)";
  }

  const vBar = $("#audit-verdict-bar");
  vBar.className = `audit-verdict-bar ${data.all_gates_passed ? "pass" : "fail"}`;
  const pnlDiff = (data.compliant_net_pnl || 0) - (data.total_net_pnl || 0);
  vBar.innerHTML = `
    <div>
      <span class="tag ${data.all_gates_passed ? "audit-badge-pass" : "tag-amber"}">${data.all_gates_passed ? "晋级达标" : "留在当前档"}</span>
      <strong style="margin-left:6px;">${esc(data.verdict)}</strong>
    </div>
    <div class="num c-sub">
      实盘净利 <b class="${clsPct(data.total_net_pnl)}">${fmtCny(data.total_net_pnl)}</b> · 合规单 <b class="${clsPct(data.compliant_net_pnl)}">${fmtCny(data.compliant_net_pnl)}</b> · 破戒拖累 <b class="${clsPct(-pnlDiff)}">${fmtCny(data.violated_net_pnl)}</b>
    </div>
  `;

  const gatesEl = $("#audit-gates-grid");
  const checks = data.gate_checks || [];
  if (!checks.length) {
    gatesEl.innerHTML = `<div class="empty-hint" style="grid-column:1/-1;padding:12px;">当前日期筛选区间内无完整闭环交易（可点击上方「全部」查看历史区间）</div>`;
  } else {
    gatesEl.innerHTML = checks
      .map(
        (g) => `
        <div class="audit-gate-card ${g.passed ? "pass" : "fail"}">
          <div class="audit-gate-top">
            <span>${esc(g.label)}</span>
            <span class="tag ${g.passed ? "audit-badge-pass" : "audit-badge-fail"}">${g.passed ? "PASS" : "FAIL"}</span>
          </div>
          <div class="audit-gate-val num">${esc(g.value_text)}</div>
          <div class="audit-gate-thr">${esc(g.threshold_text)}</div>
        </div>
      `
      )
      .join("");
  }

  const fr = data.friction || {};
  $("#audit-friction-meta").textContent = fr.total_orders
    ? `总费 ${fmtNum(fr.total_fees, 0)}元 · 5元低消 ${fmtPlainPct(fr.min5_commission_rate, 0)} · <5千碎单 ${fmtPlainPct(fr.small_5k_rate, 0)}`
    : "";

  renderAuditEquityChart(data.equity_curve || []);
  renderAuditDimTable(data);
  renderAuditTradesTable(data);
  renderAuditOpenPositions(data.open_positions || []);
}

function renderAuditEquityChart(points) {
  const host = $("#audit-equity-chart");
  if (!host) return;
  if (!points.length) {
    host.innerHTML = `<div class="empty-hint">暂无闭环净值曲线</div>`;
    return;
  }
  const W = 540;
  const H = 144;
  const m = { l: 54, r: 12, t: 10, b: 22 };
  const pw = W - m.l - m.r;
  const ph = H - m.t - m.b;

  const allVals = [0];
  for (const p of points) {
    allVals.push(p.cum_actual_pnl, p.cum_compliant_pnl);
  }
  let minV = Math.min(...allVals);
  let maxV = Math.max(...allVals);
  if (Math.abs(maxV - minV) < 1) {
    minV -= 1000;
    maxV += 1000;
  }
  const pad = (maxV - minV) * 0.08;
  minV -= pad;
  maxV += pad;

  const xOf = (i) => m.l + (points.length === 1 ? pw / 2 : (i / (points.length - 1)) * pw);
  const yOf = (v) => m.t + ((maxV - v) / (maxV - minV)) * ph;

  const y0 = yOf(0);
  const actPts = points.map((p, i) => `${xOf(i).toFixed(1)},${yOf(p.cum_actual_pnl).toFixed(1)}`).join(" ");
  const compPts = points.map((p, i) => `${xOf(i).toFixed(1)},${yOf(p.cum_compliant_pnl).toFixed(1)}`).join(" ");

  const yTicks = [maxV, 0, minV].filter((v, idx, arr) => idx === 0 || Math.abs(v - arr[idx - 1]) > (maxV - minV) * 0.15);
  const grid = yTicks
    .map((v) => {
      const y = yOf(v);
      const lbl = Math.abs(v) >= 10000 ? `${(v / 10000).toFixed(1)}万` : `${Math.round(v)}`;
      return `
        <line x1="${m.l}" y1="${y.toFixed(1)}" x2="${W - m.r}" y2="${y.toFixed(1)}" stroke="${Math.abs(v) < 1e-6 ? "rgba(255,255,255,0.22)" : "rgba(255,255,255,0.06)"}" stroke-dasharray="${Math.abs(v) < 1e-6 ? "3,3" : "none"}" />
        <text x="${m.l - 5}" y="${(y + 3).toFixed(1)}" text-anchor="end" fill="#71717a" font-size="9.5" font-family="ui-monospace,monospace">${esc(lbl)}</text>
      `;
    })
    .join("");

  // Sample interactive dots (all points if <= 60, else stride)
  const step = Math.max(1, Math.ceil(points.length / 55));
  let dots = "";
  for (let i = 0; i < points.length; i += step) {
    const p = points[i];
    const cx = xOf(i).toFixed(1);
    const cy = yOf(p.cum_actual_pnl).toFixed(1);
    const tip = esc(
      `<b>第 ${p.seq} 笔 · ${p.sell_date} · ${p.security_name}</b><br/>` +
        `单笔净利：<b>${fmtCny(p.trade_net_pnl)} 元</b>（${p.compliant ? "完全合规" : "触发破戒"}）<br/>` +
        `实盘累计：${fmtCny(p.cum_actual_pnl)} 元<br/>` +
        `仅合规累计：${fmtCny(p.cum_compliant_pnl)} 元`
    );
    dots += `<circle cx="${cx}" cy="${cy}" r="3" fill="${p.compliant ? "#38bdf8" : "#e5a93c"}" fill-opacity="0.85" data-tip="${tip}" />`;
  }
  const firstDt = points[0].sell_date;
  const lastDt = points[points.length - 1].sell_date;

  host.innerHTML = `
    <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none">
      ${grid}
      <line x1="${m.l}" y1="${y0.toFixed(1)}" x2="${W - m.r}" y2="${y0.toFixed(1)}" stroke="rgba(255,255,255,0.18)" stroke-dasharray="3,3" />
      <polyline fill="none" stroke="#e4e4e7" stroke-width="1.6" stroke-opacity="0.85" points="${actPts}" />
      <polyline fill="none" stroke="#38bdf8" stroke-width="1.9" points="${compPts}" />
      ${dots}
      <text x="${m.l}" y="${H - 5}" fill="#71717a" font-size="9.5" font-family="ui-monospace,monospace">${esc(firstDt)}</text>
      <text x="${W - m.r}" y="${H - 5}" text-anchor="end" fill="#71717a" font-size="9.5" font-family="ui-monospace,monospace">${esc(lastDt)} (${points.length}笔)</text>
    </svg>
  `;
}

function renderAuditMetricRows(groups) {
  if (!groups || !groups.length) {
    return `<div class="empty-hint">当前维度暂无数据</div>`;
  }
  const body = groups
    .map((g) => {
      const pfTxt = isNum(g.profit_factor) ? g.profit_factor.toFixed(2) : g.net_pnl > 0 ? "∞" : "—";
      const plTxt = isNum(g.payoff_ratio) ? g.payoff_ratio.toFixed(2) : "—";
      return `
        <tr>
          <td>${esc(g.label)}</td>
          <td class="tr num">${g.count}</td>
          <td class="tr num">${fmtPlainPct(g.win_rate, 1)}</td>
          <td class="tr num ${clsPct(g.net_pnl)}" style="font-weight:600;">${fmtCny(g.net_pnl)}</td>
          <td class="tr num ${clsPct(g.avg_ret)}">${fmtPct(g.avg_ret, 2)}</td>
          <td class="tr num">${plTxt}</td>
          <td class="tr num">${pfTxt}</td>
          <td class="tr num ${clsPct(g.t1_close_avg_ret)}">${fmtPct(g.t1_close_avg_ret, 2)}</td>
        </tr>
      `;
    })
    .join("");
  return `
    <table class="data-table">
      <thead>
        <tr>
          <th>维度分组</th>
          <th class="tr">笔数</th>
          <th class="tr">胜率</th>
          <th class="tr">净利(元)</th>
          <th class="tr">均收益</th>
          <th class="tr">盈亏比</th>
          <th class="tr">PF</th>
          <th class="tr">T+1收</th>
        </tr>
      </thead>
      <tbody>${body}</tbody>
    </table>
  `;
}

function renderAuditDimTable(data) {
  const host = $("#audit-dim-table");
  if (!host) return;
  if (state.auditDimTab === "compliance") {
    host.innerHTML = renderAuditMetricRows(data.compliance_groups || []);
  } else if (state.auditDimTab === "focus") {
    const fp = data.by_focus_pool || [];
    if (!fp.length) {
      host.innerHTML = `<div class="empty-hint">该区间暂无对应的昨日 DX 复盘归档（需 dx_v2.daily_brief 覆盖买入日前一交易日）</div>`;
      return;
    }
    host.innerHTML = renderAuditMetricRows(fp);
  } else if (state.auditDimTab === "violations") {
    const vios = data.violation_counts || [];
    if (!vios.length) {
      host.innerHTML = `<div class="empty-hint">零严重/中度破戒，纪律执行极佳！</div>`;
      return;
    }
    const rows = vios
      .map(
        (v) => `
        <tr>
          <td><span class="tag ${v.severity === "severe" ? "audit-badge-fail" : "tag-amber"}">${v.severity === "severe" ? "严重" : "中度"}</span></td>
          <td>${esc(v.category)}</td>
          <td class="tr num">${v.count} 笔</td>
          <td class="tr num ${clsPct(v.total_net_pnl)}" style="font-weight:600;">${fmtCny(v.total_net_pnl)}</td>
        </tr>
      `
      )
      .join("");
    host.innerHTML = `
      <table class="data-table">
        <thead>
          <tr>
            <th style="width:62px;">级别</th>
            <th>破戒类型</th>
            <th class="tr">触发频次</th>
            <th class="tr">对应单净利合计(元)</th>
          </tr>
        </thead>
        <tbody>${rows}</tbody>
      </table>
    `;
  } else if (state.auditDimTab === "time") {
    const merged = [...(data.by_time_window || []), ...(data.by_board || [])].filter((g) => g.count > 0);
    host.innerHTML = renderAuditMetricRows(merged);
  } else {
    const merged = [...(data.by_entry_style || []), ...(data.by_scale_type || [])].filter((g) => g.count > 0);
    host.innerHTML = renderAuditMetricRows(merged);
  }
}

function renderAuditTradesTable(data) {
  const host = $("#audit-trades-table");
  if (!host) return;
  let list = [...(data.trades || [])];
  if (state.auditTradeFilter === "violated") {
    list = list.filter((x) => !x.compliant);
  } else if (state.auditTradeFilter === "severe") {
    list = list.filter((x) => (x.severe_flags || []).length > 0);
  } else if (state.auditTradeFilter === "compliant") {
    list = list.filter((x) => x.compliant);
  }

  if (state.auditTradeSort === "loss") {
    list.sort((a, b) => a.net_pnl - b.net_pnl);
  } else if (state.auditTradeSort === "profit") {
    list.sort((a, b) => b.net_pnl - a.net_pnl);
  } else {
    list.sort((a, b) => (b.buy_date + b.buy_time).localeCompare(a.buy_date + a.buy_time));
  }

  $("#audit-trade-count").textContent = `${list.length} 笔`;
  if (!list.length) {
    host.innerHTML = `<div class="empty-hint">当前筛选条件下无交易记录</div>`;
    return;
  }

  const rows = list
    .map((t) => {
      const heldTxt = t.trading_days_held !== null && t.trading_days_held !== undefined
        ? `${t.trading_days_held}T`
        : `${t.calendar_days_held}d`;
      const flagBadges = t.compliant
        ? `<span class="tag audit-badge-pass">合规</span>`
        : [
            ...(t.severe_flags || []).map((f) => `<span class="tag audit-badge-fail">${esc(f)}</span>`),
            ...(t.moderate_flags || []).map((f) => `<span class="tag tag-amber">${esc(f)}</span>`),
          ].join("");
      const minorTag = (t.minor_flags || []).length
        ? `<span class="tag tag-muted">${esc(t.minor_flags[0])}</span>`
        : "";
      const styleMeta = [t.entry_style !== "离线未标定" ? t.entry_style : "", t.scale_type]
        .filter(Boolean)
        .join("·");
      const tip = esc(
        `<b>${t.security_name} (${t.security_id})</b> · ${t.board_label}<br/>` +
          `建仓：${t.buy_date} ${t.buy_time} → 清仓：${t.sell_date} ${t.sell_time}（持 ${heldTxt}）<br/>` +
          `峰值投入：${Math.round(t.peak_cost).toLocaleString("zh-CN")} 元 · 费用：${t.fees.toFixed(1)} 元<br/>` +
          (isNum(t.buy_pct) ? `买入涨幅：${fmtPct(t.buy_pct, 1)} · 前5日：${fmtPct(t.ret_5d, 1)} · T+1收盘：${fmtPct(t.t1_close_ret, 1)}<br/>` : "") +
          `<span style="color:#7dd3fc;">点击标的名称进入「个股透视」查看历史 K 线</span>`
      );
      const focusBadge = t.prev_day_charter_tier === "0成空仓"
        ? `<span class="tag audit-badge-fail">0成破戒</span>`
        : t.in_dx_watchlist === true
          ? `<span class="tag tag-cyan">盯盘池内</span>`
          : t.in_dx_mainline === true
            ? `<span class="tag tag-ivory">主线内</span>`
            : t.in_dx_mainline === false
              ? `<span class="tag tag-amber">池外杂毛</span>`
              : "";
      return `
        <tr data-tip="${tip}">
          <td class="num c-muted" style="white-space:nowrap;">${esc(t.buy_date.slice(2))} ${esc(t.buy_time.slice(0, 5))}</td>
          <td>
            <span class="stock-name stock-xray-link" data-audit-xray="${esc(t.security_id)}">${esc(t.security_name)}</span>
            <span class="stock-code num">${esc(t.code)}</span>${focusBadge ? ` ${focusBadge}` : ""}
          </td>
          <td class="c-sub" style="font-size:11px;">${esc(styleMeta)}</td>
          <td class="tr num">${esc(heldTxt)}</td>
          <td class="tr num c-muted">${(t.peak_cost / 10000).toFixed(1)}万</td>
          <td class="tr num ${clsPct(t.net_pnl)}" style="white-space:nowrap;font-weight:600;">${fmtCny(t.net_pnl)} <span class="c-sub" style="font-weight:400;">(${fmtPct(t.ret, 1)})</span></td>
          <td><div class="audit-flag-wrap">${flagBadges}${minorTag}</div></td>
        </tr>
      `;
    })
    .join("");

  host.innerHTML = `
    <table class="data-table">
      <thead>
        <tr>
          <th style="width:94px;">开仓时点</th>
          <th style="width:128px;">标的</th>
          <th style="width:136px;">买点·方式</th>
          <th class="tr" style="width:38px;">持</th>
          <th class="tr" style="width:52px;">投入</th>
          <th class="tr" style="width:118px;">净利 (收益率)</th>
          <th>宪章审计标记</th>
        </tr>
      </thead>
      <tbody>${rows}</tbody>
    </table>
  `;
  host.querySelectorAll("[data-audit-xray]").forEach((el) => {
    el.addEventListener("click", (e) => {
      e.stopPropagation();
      openStockXray(el.dataset.auditXray);
    });
  });
}

function renderAuditOpenPositions(openPositions) {
  const strip = $("#audit-open-strip");
  if (!strip) return;
  if (!openPositions.length) {
    strip.innerHTML = "";
    strip.classList.add("hidden");
    return;
  }
  const chips = openPositions
    .map(
      (p) =>
        `<button class="family-chip" data-open-xray="${esc(p.security_id)}"><span class="fam-name">${esc(p.security_name)}</span><span class="num c-amber">${p.shares}股</span></button>`
    )
    .join("");
  strip.innerHTML = `<span class="tag tag-amber">期末未平仓位</span>${chips}<span class="c-muted">请按宪章核查 5 日线破位线与亏单 ≤2T 止损红线</span>`;
  strip.classList.remove("hidden");
  strip.querySelectorAll("[data-open-xray]").forEach((btn) => {
    btn.addEventListener("click", () => openStockXray(btn.dataset.openXray));
  });
}

// Bind Tab 6 controls
const auditFileInput = $("#audit-file-input");
const triggerAuditPick = () => {
  if (auditFileInput) {
    auditFileInput.value = "";
    auditFileInput.click();
  }
};
const btnAuditUpload = $("#btn-audit-upload");
if (btnAuditUpload) btnAuditUpload.addEventListener("click", triggerAuditPick);
const btnAuditDropPick = $("#btn-audit-drop-pick");
if (btnAuditDropPick) btnAuditDropPick.addEventListener("click", triggerAuditPick);
if (auditFileInput) {
  auditFileInput.addEventListener("change", (e) => {
    const f = e.target.files && e.target.files[0];
    if (f) handleAuditFilePicked(f);
  });
}

const auditPane = $("#tab-audit");
const auditDropzone = $("#audit-dropzone");
if (auditPane) {
  ["dragenter", "dragover"].forEach((ev) => {
    auditPane.addEventListener(ev, (e) => {
      e.preventDefault();
      if (auditDropzone) auditDropzone.classList.add("dragover");
    });
  });
  ["dragleave", "drop"].forEach((ev) => {
    auditPane.addEventListener(ev, (e) => {
      e.preventDefault();
      if (auditDropzone) auditDropzone.classList.remove("dragover");
    });
  });
  auditPane.addEventListener("drop", (e) => {
    const f = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
    if (f) handleAuditFilePicked(f);
  });
}

$$("#audit-stage-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.auditStage = Number(btn.dataset.stage) || 1;
    $$("#audit-stage-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
    if (state.auditLedgerText) runLedgerAudit();
  });
});

$$("#audit-range-presets .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    $$("#audit-range-presets .seg").forEach((b) => b.classList.toggle("active", b === btn));
    const p = btn.dataset.preset;
    let sinceVal = "";
    if (p === "90d") {
      const d = new Date();
      d.setDate(d.getDate() - 90);
      const y = d.getFullYear();
      const m = String(d.getMonth() + 1).padStart(2, "0");
      const day = String(d.getDate()).padStart(2, "0");
      sinceVal = `${y}-${m}-${day}`;
    } else if (p === "charter") {
      sinceVal = (state.systemPolicy && state.systemPolicy.policy && state.systemPolicy.policy.charter_start_date) || "2026-12-22";
    }
    state.auditSince = sinceVal;
    const inp = $("#audit-since-input");
    if (inp) inp.value = sinceVal;
    if (state.auditLedgerText) runLedgerAudit();
  });
});

const auditSinceInput = $("#audit-since-input");
if (auditSinceInput) {
  auditSinceInput.addEventListener("change", () => {
    state.auditSince = auditSinceInput.value || "";
    $$("#audit-range-presets .seg").forEach((b) => b.classList.remove("active"));
    if (state.auditLedgerText) runLedgerAudit();
  });
}

const auditCapInput = $("#audit-capital-input");
if (auditCapInput) {
  const syncCap = () => {
    state.auditCapitalWan = auditCapInput.value.trim();
    if (state.auditLedgerText) runLedgerAudit();
  };
  auditCapInput.addEventListener("change", syncCap);
  auditCapInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter") syncCap();
  });
}

const btnAuditRun = $("#btn-audit-run");
if (btnAuditRun) {
  btnAuditRun.addEventListener("click", () => {
    if (auditSinceInput) state.auditSince = auditSinceInput.value || "";
    if (auditCapInput) state.auditCapitalWan = auditCapInput.value.trim();
    if (state.auditLedgerText) runLedgerAudit();
    else triggerAuditPick();
  });
}

// ==================== Asymmetric HITL Ledger Discipline Coach (RFC-0011 §4.3) ====================
let hitlCountdownTimer = null;
let hitlPendingState = null;

function closeHitlModal() {
  if (hitlCountdownTimer) {
    clearInterval(hitlCountdownTimer);
    hitlCountdownTimer = null;
  }
  hitlPendingState = null;
  const el = $("#hitl-confirm-backdrop");
  if (el) el.classList.add("hidden");
}

function buildDesensitizedLedgerSummary(data) {
  const compGroups = Array.isArray(data.compliance_groups) ? data.compliance_groups : [];
  const compRow = compGroups.find((g) => String(g.label || "").includes("完全合规")) || compGroups[0] || {};
  const vioRow = compGroups.find((g) => String(g.label || "").includes("破戒")) || {};
  const closed = Number(data.closed_trade_count) || 0;
  const severeCnt = Number(data.severe_violation_trades) || 0;
  const severeRate = closed > 0 ? Math.min(1, Math.max(0, severeCnt / closed)) : 0;
  const dateRange = data.range_start && data.range_end
    ? `${data.range_start} ~ ${data.range_end}`
    : "未知区间";
  return {
    stage: Number(data.stage) || 1,
    stage_name: String(data.stage_name || `Stage ${data.stage || 1}`).slice(0, 64),
    date_range: dateRange.slice(0, 64),
    closed_trade_count: closed,
    all_gates_passed: Boolean(data.all_gates_passed),
    verdict: String(data.verdict || "").slice(0, 200),
    compliant_count: Number(compRow.count) || 0,
    violated_count: Math.max(0, closed - (Number(compRow.count) || 0)),
    severe_violation_trades: severeCnt,
    severe_violation_rate: severeRate,
    compliant_win_rate: isNum(compRow.win_rate) ? compRow.win_rate : null,
    compliant_profit_factor: isNum(compRow.profit_factor) ? compRow.profit_factor : null,
    violated_win_rate: isNum(vioRow.win_rate) ? vioRow.win_rate : null,
    violated_profit_factor: isNum(vioRow.profit_factor) ? vioRow.profit_factor : null,
    gate_summaries: (data.gate_checks || []).slice(0, 12).map((g) => ({
      label: String(g.label || "").slice(0, 64),
      passed: Boolean(g.passed),
      value_text: String(g.value_text || "").slice(0, 64),
      threshold_text: String(g.threshold_text || "").slice(0, 64),
    })),
    top_violations: (data.violation_counts || []).slice(0, 16).map((v) => ({
      severity: String(v.severity || "moderate").slice(0, 24),
      category: String(v.category || "").slice(0, 80),
      count: Number(v.count) || 0,
    })),
    time_window_stats: (data.by_time_window || []).filter((g) => g.count > 0).slice(0, 16).map((g) => ({
      label: String(g.label || "").slice(0, 64),
      count: Number(g.count) || 0,
      win_rate: isNum(g.win_rate) ? g.win_rate : null,
      avg_ret: isNum(g.avg_ret) ? g.avg_ret : null,
    })),
    entry_style_stats: (data.by_entry_style || []).filter((g) => g.count > 0).slice(0, 16).map((g) => ({
      label: String(g.label || "").slice(0, 64),
      count: Number(g.count) || 0,
      win_rate: isNum(g.win_rate) ? g.win_rate : null,
      avg_ret: isNum(g.avg_ret) ? g.avg_ret : null,
    })),
  };
}

async function openLedgerAiCoachHitl() {
  if (!state.auditData) {
    $("#audit-file-meta").textContent = "请先上传交割单并完成体检，再调用 AI 纪律教练";
    return;
  }
  closeHitlModal();
  const summary = buildDesensitizedLedgerSummary(state.auditData);
  const backdrop = $("#hitl-confirm-backdrop");
  const noticeEl = $("#hitl-privacy-notice");
  const previewEl = $("#hitl-preview-body");
  const countdownEl = $("#hitl-countdown");
  const fpEl = $("#hitl-fp-meta");
  const confirmBtn = $("#btn-hitl-confirm");
  if (!backdrop || !noticeEl || !previewEl || !confirmBtn) return;

  noticeEl.textContent = "正在生成一次性 HITL 确认口令与脱敏预览...";
  previewEl.textContent = "";
  if (fpEl) fpEl.textContent = "";
  confirmBtn.disabled = true;
  backdrop.classList.remove("hidden");

  try {
    const tok = await apiJson("/api/v2/ai/ledger-coach/confirm-token", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ summary }),
    });
    hitlPendingState = {
      confirm_nonce: tok.confirm_nonce,
      summary: tok.payload_preview,
      expiresAtMs: Date.now() + (Number(tok.expires_in_secs) || 60) * 1000,
    };
    noticeEl.textContent = tok.privacy_notice || "请核对下方脱敏统计后点击确认。";
    previewEl.textContent = JSON.stringify(tok.payload_preview, null, 2);
    if (fpEl) fpEl.textContent = `SHA-256 ${String(tok.payload_fingerprint || "").slice(0, 12)}`;
    confirmBtn.disabled = false;

    const updateTick = () => {
      if (!hitlPendingState) return;
      const rem = Math.max(0, Math.ceil((hitlPendingState.expiresAtMs - Date.now()) / 1000));
      if (countdownEl) {
        countdownEl.textContent = rem > 0 ? `剩余 ${rem}s · 超时拒绝` : "已超时(拒绝)";
        countdownEl.className = rem > 0 ? "tag tag-amber num" : "tag audit-badge-fail num";
      }
      if (rem <= 0) {
        confirmBtn.disabled = true;
        noticeEl.textContent = "本次确认口令已超时并自动按拒绝处理（fail-closed）；如需分析请关闭后重新发起。";
        clearInterval(hitlCountdownTimer);
        hitlCountdownTimer = null;
      }
    };
    updateTick();
    hitlCountdownTimer = setInterval(updateTick, 1000);
  } catch (err) {
    noticeEl.textContent = `获取 HITL 确认口令失败：${err.message}`;
    confirmBtn.disabled = true;
  }
}

const btnAiCoach = $("#btn-ai-coach");
if (btnAiCoach) btnAiCoach.addEventListener("click", openLedgerAiCoachHitl);
const btnHitlCancel = $("#btn-hitl-cancel");
if (btnHitlCancel) btnHitlCancel.addEventListener("click", closeHitlModal);
const hitlBackdrop = $("#hitl-confirm-backdrop");
if (hitlBackdrop) {
  hitlBackdrop.addEventListener("click", (e) => {
    if (e.target === hitlBackdrop) closeHitlModal();
  });
}
const btnHitlConfirm = $("#btn-hitl-confirm");
if (btnHitlConfirm) {
  btnHitlConfirm.addEventListener("click", () => {
    if (!hitlPendingState || Date.now() >= hitlPendingState.expiresAtMs) return;
    const { confirm_nonce, summary } = hitlPendingState;
    closeHitlModal();
    startAiNdjsonStream({
      url: "/api/v2/ai/ledger-coach",
      payload: { confirm_nonce, summary },
      title: `AI 纪律教练 · ${summary.stage_name}`,
      showPromptBar: false,
      onRegen: null,
    });
  });
}

$$("#audit-dim-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.auditDimTab = btn.dataset.adim || "compliance";
    $$("#audit-dim-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
    if (state.auditData) renderAuditDimTable(state.auditData);
  });
});

$$("#audit-trade-filter .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.auditTradeFilter = btn.dataset.atf || "all";
    $$("#audit-trade-filter .seg").forEach((b) => b.classList.toggle("active", b === btn));
    if (state.auditData) renderAuditTradesTable(state.auditData);
  });
});

$$("#audit-trade-sort .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.auditTradeSort = btn.dataset.ats || "loss";
    $$("#audit-trade-sort .seg").forEach((b) => b.classList.toggle("active", b === btn));
    if (state.auditData) renderAuditTradesTable(state.auditData);
  });
});

// ==================== Boot (with Non-Sensitive LocalStorage + URL Hash Deep-Link Restore) ====================
loadUiPrefs();
applyUiPrefsToControls();
const _initHash = parseUrlHash(location.hash);
if (_initHash.board) state.selectedBoardKey = _initHash.board;
if (_initHash.symbol) state.xraySymbol = _initHash.symbol;
window.addEventListener("hashchange", () => {
  const h = parseUrlHash(location.hash);
  _suppressHashSync = true;
  try {
    if (h.date && h.date !== state.selectedBriefDate) loadDailyTab(h.date);
    if (h.board && h.board !== state.selectedBoardKey) {
      state.selectedBoardKey = h.board;
      if (state.brief) renderDrilldown();
    }
    if (h.symbol && h.symbol !== state.xraySymbol) openStockXray(h.symbol);
    else if (h.tab && h.tab !== state.activeTab) switchTab(h.tab);
  } finally {
    _suppressHashSync = false;
  }
});
requestAnimationFrame(() => updateNavSlider(true));
loadSystemStatusAndPolicy();
loadDailyTab(_initHash.date || "");
if (_initHash.tab && _initHash.tab !== "daily") {
  switchTab(_initHash.tab);
}
