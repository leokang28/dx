// Tab 5: Rolling post-hoc signal scorecard & shared topbar/filter event listeners.
// ==================== TAB 5: 信号后验 (P1-5 Left Rule Selector -> Right Live Evidence Drilldown) ====================
let scorecardReqSeq = 0;
let scorecardAbortCtrl = null;
async function loadScorecardTab() {
  const seq = ++scorecardReqSeq;
  if (scorecardAbortCtrl) scorecardAbortCtrl.abort();
  const ctrl = new AbortController();
  scorecardAbortCtrl = ctrl;
  state.scorecardLoaded = true;
  const winLabel = state.scorecardDays >= 2000 ? "全量历史（2020至今）" : `近 ${state.scorecardDays} 日`;
  $("#sc-rule-table").innerHTML = `<div class="empty-hint">正在严格时点回放${winLabel}信号兑现...</div>`;
  $("#sc-cases-table").innerHTML = `<div class="empty-hint">加载实盘证据样本...</div>`;
  try {
    const regQ = state.scorecardRegime && state.scorecardRegime !== "all"
      ? `&regime=${encodeURIComponent(state.scorecardRegime)}`
      : "";
    const data = await apiJson(`/api/v2/daily-brief/scorecard?days=${state.scorecardDays}${regQ}`, {
      signal: ctrl.signal,
    });
    if (seq !== scorecardReqSeq) return;
    state.scorecardData = data;
    renderScorecardView();
  } catch (err) {
    if (err && err.name === "AbortError") return;
    $("#sc-rule-table").innerHTML = `<div class="empty-hint">信号后验加载失败: ${esc(err.message)}</div>`;
    $("#sc-cases-table").innerHTML = "";
  }
}

function getScorecardBucketsForGroup(group) {
  const d = state.scorecardData;
  if (!d) return [];
  if (group === "mainline") return d.mainline_buckets || [];
  if (group === "evening") return d.evening_buckets || [];
  return d.carrier_buckets || [];
}

function getAllScorecardBucketsMap() {
  const d = state.scorecardData;
  const m = new Map();
  if (!d) return m;
  for (const arr of [d.carrier_buckets || [], d.mainline_buckets || [], d.evening_buckets || []]) {
    for (const b of arr) m.set(b.key, b);
  }
  return m;
}

function scorecardSectionSpecs(group) {
  if (group === "carrier") {
    return [
      {
        title: "可参与核心载体（聚焦启动期·已按2年实证收紧口径）",
        keys: ["carrier_startup_2b_core", "carrier_anchor_turnover", "carrier_early_turnover", "carrier_20cm", "carrier_mid_steady"],
      },
      {
        title: "参照锚与明确陷阱（对照 / 规避）",
        keys: ["carrier_one_word", "carrier_late_raid", "carrier_streak_safe", "carrier_streak_anom"],
      },
    ];
  }
  if (group === "mainline") {
    return [
      { title: "首选方向与启动时机（做前期稳健 vs 追高位）", keys: ["mainline_clean_startup", "mainline_startup", "mainline_late", "mainline_all"] },
      { title: "排雷过滤有效度（稳健 vs 证伪）", keys: ["mainline_clean", "mainline_hdiv", "mainline_trap"] },
      { title: "资金容量护栏（大主线 vs 小支线）", keys: ["mainline_big", "mainline_small"] },
    ];
  }
  return [
    { title: "盘面资金共振 vs 纯低位冷门（核心对照）", keys: ["eve_front", "eve_low"] },
    { title: "晚间催化权威分级（参照对照）", keys: ["eve_t12", "eve_t34"] },
  ];
}

function renderScorecardRuleList() {
  const host = $("#sc-rule-table");
  const buckets = getScorecardBucketsForGroup(state.scorecardGroup);
  if (!host || !buckets.length) {
    if (host) host.innerHTML = `<div class="empty-hint">当前时间窗暂无已兑现的规则统计</div>`;
    return;
  }

  const byKey = new Map(buckets.map((b) => [b.key, b]));
  const isBoard = state.scorecardGroup !== "carrier";
  const validKeys = buckets.filter((b) => b.sample_count > 0).map((b) => b.key);
  if (!state.selectedScorecardKey || !validKeys.includes(state.selectedScorecardKey)) {
    state.selectedScorecardKey = validKeys[0] || buckets[0].key;
  }

  const sections = scorecardSectionSpecs(state.scorecardGroup);
  const maxGainAbs = Math.max(0.06, ...buckets.map((b) => Math.abs(b.max_gain_3d_median || 0)));

  let bodyHtml = "";
  for (const sec of sections) {
    const items = sec.keys.map((k) => byKey.get(k)).filter((b) => b && b.sample_count > 0);
    if (!items.length) continue;
    bodyHtml += `<tr class="sc-sec-hdr"><td colspan="5">${esc(sec.title)}</td></tr>`;
    for (const b of items) {
      const active = b.key === state.selectedScorecardKey ? "sc-row-active" : "";
      const dim = b.small_sample_warning ? "sc-small-sample" : "";
      const primaryVal = isBoard ? b.excess_ret_1d_median : b.close_ret_1d_median;
      const mg = b.max_gain_3d_median;
      const barW = isNum(mg) ? Math.min(100, (Math.abs(mg) / maxGainAbs) * 100) : 0;
      const barFill = isNum(mg) && mg >= 0 ? "#ef4444" : "#10b981";
      const dd = b.big_drawdown_rate_1d;
      const ddCls = isNum(dd) && dd >= 0.2 ? "c-down" : "c-muted";
      const nTag = b.small_sample_warning
        ? `<span class="tag tag-muted" style="margin-left:5px;" data-tip="样本数 n<10，请结合右侧逐笔明细谨慎参考">n=${b.sample_count}·小样本</span>`
        : `<span class="c-muted num" style="margin-left:5px;font-size:10.5px;">n=${b.sample_count}</span>`;
      const g = b.guardian;
      const gCls = g
        ? (g.verdict === "healthy" ? "g-healthy" : g.verdict === "retired" ? "g-retired" : g.verdict === "watch" ? "g-watch" : "g-insuff")
        : "";
      const gBadge = g
        ? `<span class="guard-pill ${gCls}" data-tip="${esc(`<b>样本外风格守卫 · ${g.label}</b><br/>近${g.recent_window_sessions}日 n=${g.recent_sample_count} vs 基线 n=${g.baseline_sample_count}<br/>${g.reason}`)}">${esc(g.label)}</span>`
        : "";
      bodyHtml += `
        <tr class="sc-rule-row ${active} ${dim}" data-sc-key="${esc(b.key)}">
          <td>
            <div class="sc-rule-name"><b>${esc(b.label)}</b>${nTag}${gBadge}</div>
            <div class="c-muted" style="font-size:10.5px;margin-top:1px;">${esc(b.group_hint)}</div>
          </td>
          <td class="tr num">
            <div class="${clsPct(primaryVal)}" style="font-weight:700;">${fmtPct(primaryVal, 1)}</div>
            <div class="c-muted" style="font-size:10px;">开 ${fmtPct(b.open_premium_1d_median, 1)}</div>
          </td>
          <td class="tr num">
            <div class="${isNum(b.win_rate_1d) && b.win_rate_1d >= 0.58 ? "c-up" : "c-sub"}" style="font-weight:600;">${fmtPlainPct(b.win_rate_1d, 0)}</div>
            <div class="c-amber" style="font-size:10px;">${isBoard ? "留" : "晋"} ${fmtPlainPct(b.upgrade_or_retain_rate_1d, 0)}</div>
          </td>
          <td class="tr">
            <div class="inline-bar-cell">
              <div class="mini-bar-bg"><div class="mini-bar-fill" style="width:${barW.toFixed(0)}%;background:${barFill};"></div></div>
              <span class="num ${clsPct(mg)}" style="min-width:48px;font-weight:600;">${fmtPct(mg, 1)}</span>
            </div>
            <div class="c-muted num" style="font-size:10px;">3日收 ${fmtPct(b.close_ret_3d_median, 1)}</div>
          </td>
          <td class="tr num ${ddCls}" style="font-weight:${isNum(dd) && dd >= 0.2 ? "700" : "500"};">${fmtPlainPct(dd, 0)}</td>
        </tr>
      `;
    }
  }

  host.innerHTML = `
    <table class="data-table">
      <thead>
        <tr>
          <th>检验规则 · 样本数</th>
          <th class="tr">${isBoard ? "T+1超额 / 开" : "T+1收 / 开"}</th>
          <th class="tr">${isBoard ? "胜率 / 留榜" : "红盘 / 晋级"}</th>
          <th class="tr">3日最高 / 收</th>
          <th class="tr" title="次日收盘跌幅≤-5%的踩坑比例">大亏率</th>
        </tr>
      </thead>
      <tbody>${bodyHtml}</tbody>
    </table>
  `;

  host.querySelectorAll("[data-sc-key]").forEach((tr) => {
    tr.addEventListener("click", () => {
      state.selectedScorecardKey = tr.dataset.scKey;
      state.scorecardVerdictFilter = "all";
      $$("#sc-verdict-filter .seg").forEach((b) => b.classList.toggle("active", b.dataset.svf === "all"));
      host.querySelectorAll("[data-sc-key]").forEach((r) => r.classList.toggle("sc-row-active", r === tr));
      renderScorecardProofPanel();
    });
  });

  renderScorecardProofPanel();
}

function renderScorecardProofPanel() {
  const b = getAllScorecardBucketsMap().get(state.selectedScorecardKey);
  const titleEl = $("#sc-proof-title");
  const barEl = $("#sc-proof-bar");
  const host = $("#sc-cases-table");
  if (!b || !host) {
    if (barEl) barEl.classList.add("hidden");
    if (host) host.innerHTML = `<div class="empty-hint">点选左侧规则查看实盘证据样本</div>`;
    return;
  }

  const isStock = state.scorecardGroup === "carrier";
  titleEl.innerHTML = `
    <span class="pane-title">证据样本 · ${esc(b.label)}</span>
    <span class="pane-meta num">共 ${b.sample_count} 笔（展示最新 ${(b.cases || []).length} 笔）</span>
  `;

  const total = Math.max(1, (b.win_count || 0) + (b.flat_count || 0) + (b.fail_count || 0));
  const wPct = ((b.win_count || 0) / total) * 100;
  const fPct = ((b.flat_count || 0) / total) * 100;
  const lPct = ((b.fail_count || 0) / total) * 100;
  const ruleExplain = isStock
    ? `如何证明：把过去 ${state.scorecardData.evaluated_sessions} 天触发「${b.label}」的全部 ${b.sample_count} 笔真实标的逐笔跟踪 T+1/T+3 行情（晋级或次日≥+3%或3日高≥+8%记「兑现」，次日≤-3%记「证伪」）。`
    : `如何证明：把过去 ${state.scorecardData.evaluated_sessions} 天触发「${b.label}」的全部 ${b.sample_count} 笔板块信号，按当日成分股真实次日/3日表现与次日留榜核验（留前10且跑赢大盘记「兑现」，大幅跑输或跌出前10收绿记「证伪」）。`;

  if (barEl) {
    barEl.innerHTML = `
      <div class="sc-proof-explain">${esc(ruleExplain)}</div>
      <div class="sc-dist-row">
        <div class="sc-dist-track">
          <i style="width:${wPct.toFixed(1)}%;background:#ef4444;" title="兑现 ${b.win_count}笔"></i>
          <i style="width:${fPct.toFixed(1)}%;background:#52525b;" title="平庸 ${b.flat_count}笔"></i>
          <i style="width:${lPct.toFixed(1)}%;background:#10b981;" title="证伪 ${b.fail_count}笔"></i>
        </div>
        <div class="sc-dist-nums num">
          <span class="c-up">兑现 ${b.win_count} (${wPct.toFixed(0)}%)</span>
          <span class="c-muted">平庸 ${b.flat_count}</span>
          <span class="c-down">证伪 ${b.fail_count} (${lPct.toFixed(0)}%)</span>
        </div>
      </div>
    `;
    barEl.classList.remove("hidden");
  }

  const all = b.cases || [];
  const shown = state.scorecardVerdictFilter === "all"
    ? all
    : all.filter((c) => c.verdict === state.scorecardVerdictFilter);

  if (!shown.length) {
    host.innerHTML = `<div class="empty-hint">当前筛选条件下暂无样本（可切回「全部」查看）</div>`;
    return;
  }

  const verdictCls = (v) => (v === "兑现" ? "tag-up" : v === "证伪" ? "tag-down" : "tag-muted");
  const rows = shown
    .map((c) => {
      const isCar = c.kind === "startup_carrier";
      const linkAttr = isCar
        ? `data-sc-xray="${esc(c.code)}"`
        : `data-sc-jump-date="${esc(c.signal_date)}" data-sc-jump-code="${esc(c.code)}"`;
      const subBoard = c.board_name ? `<span class="c-muted" style="font-size:10.5px;">${esc(c.board_name)}</span>` : "";
      const upgMark = c.retained_or_upgraded_1d
        ? `<span class="tag tag-amber">${isCar ? "次日晋级" : "留前10"}</span>`
        : "";
      return `
        <tr>
          <td class="num c-muted">${esc(c.signal_date.slice(5))}</td>
          <td>
            <div class="stock-cell">
              <span class="stock-name stock-xray-link" ${linkAttr} title="${isCar ? "点击进入个股透视" : "点击跳回该日复盘"}">${esc(c.name)}</span>
              ${subBoard}${upgMark}
            </div>
            <div class="c-muted" style="font-size:10.5px;margin-top:1px;">${esc(c.signal_tag)}</div>
          </td>
          <td class="tr num ${clsPct(c.open_premium_1d)}">${fmtPct(c.open_premium_1d, 1)}</td>
          <td class="tr num ${clsPct(c.close_ret_1d)}" style="font-weight:700;">${fmtPct(c.close_ret_1d, 1)}</td>
          <td class="tr num ${clsPct(c.max_gain_3d)}">${fmtPct(c.max_gain_3d, 1)}</td>
          <td class="tr"><span class="tag ${verdictCls(c.verdict)}">${esc(c.verdict)}</span></td>
        </tr>
      `;
    })
    .join("");

  host.innerHTML = `
    <table class="data-table">
      <thead>
        <tr>
          <th>信号日</th>
          <th>实盘标的 / 板块（点击溯源）</th>
          <th class="tr">T+1开</th>
          <th class="tr">T+1收</th>
          <th class="tr">3日高</th>
          <th class="tr">结果</th>
        </tr>
      </thead>
      <tbody>${rows}</tbody>
    </table>
  `;
  host.querySelectorAll("[data-sc-xray]").forEach((el) => {
    el.addEventListener("click", () => openStockXray(el.dataset.scXray));
  });
  host.querySelectorAll("[data-sc-jump-date]").forEach((el) => {
    el.addEventListener("click", () => jumpToDailyBoard(el.dataset.scJumpDate, el.dataset.scJumpCode));
  });
}

function renderScorecardView() {
  const d = state.scorecardData;
  if (!d) return;
  $("#sc-range-meta").textContent = d.date_from && d.date_to
    ? `${d.date_from} ~ ${d.date_to}（${d.evaluated_sessions} 交易日）`
    : "暂无足够多日样本";
  const discEl = $("#sc-disclosure-note");
  if (d.price_outcomes_available) {
    discEl.textContent = isNum(d.minute_sessions) && d.minute_sessions < d.evaluated_sessions
      ? `严格PIT · 分钟线${d.minute_sessions}/${d.evaluated_sessions}日 · 保留失败`
      : "严格PIT · 保留失败样本";
  } else {
    discEl.textContent = "离线模式（仅统计留榜）";
  }
  if (d.disclosure) discEl.setAttribute("data-tip", d.disclosure);

  const m = getAllScorecardBucketsMap();
  const csB = m.get("mainline_clean_startup") || m.get("mainline_clean");
  const trapB = m.get("mainline_trap");
  const coreB = m.get("carrier_startup_2b_core") && m.get("carrier_startup_2b_core").sample_count > 0
    ? m.get("carrier_startup_2b_core")
    : m.get("carrier_anchor_turnover");
  const lateB = m.get("carrier_late_raid");
  const safeB = m.get("carrier_streak_safe");
  const anomB = m.get("carrier_streak_anom");

  const cards = [];
  if (csB && trapB && csB.sample_count > 0 && trapB.sample_count > 0) {
    cards.push(`
      <div class="sc-vcard" data-jump-group="mainline" data-jump-key="${esc(csB.key)}" data-tip="点击查看启动稳健主线与脉冲证伪对比">
        <span class="c-muted">首选方向</span>
        <b class="num"><span class="c-up">稳健启动胜率${fmtPlainPct(csB.win_rate_1d, 0)}</span> vs <span class="c-down">证伪大亏${fmtPlainPct(trapB.big_drawdown_rate_1d, 0)}</span></b>
      </div>
    `);
  }
  if (coreB && lateB && coreB.sample_count > 0 && lateB.sample_count > 0) {
    const coreLbl = coreB.key === "carrier_startup_2b_core" ? "稳健2板" : "一字锚次强";
    cards.push(`
      <div class="sc-vcard" data-jump-group="carrier" data-jump-key="${esc(coreB.key)}" data-tip="点击查看首选启动载体与尾盘偷袭对比">
        <span class="c-muted">核心载体</span>
        <b class="num"><span class="c-up">${coreLbl}晋级${fmtPlainPct(coreB.upgrade_or_retain_rate_1d, 0)}</span> vs <span class="c-down">尾盘3日${fmtPct(lateB.close_ret_3d_median, 1)}</span></b>
      </div>
    `);
  }
  if (safeB && anomB && safeB.sample_count > 0 && anomB.sample_count > 0) {
    cards.push(`
      <div class="sc-vcard" data-jump-group="carrier" data-jump-key="carrier_streak_anom" data-tip="点击查看触碰严重异动红线的连板踩坑样本">
        <span class="c-muted">异动红线</span>
        <b class="num"><span class="c-up">安全晋级${fmtPlainPct(safeB.upgrade_or_retain_rate_1d, 0)}</span> vs <span class="c-down">触线大亏${fmtPlainPct(anomB.big_drawdown_rate_1d, 0)}</span></b>
      </div>
    `);
  }
  const kpiHost = $("#sc-ribbon-kpis");
  kpiHost.innerHTML = cards.join("");
  kpiHost.querySelectorAll("[data-jump-key]").forEach((el) => {
    el.addEventListener("click", () => {
      state.scorecardGroup = el.dataset.jumpGroup;
      state.selectedScorecardKey = el.dataset.jumpKey;
      state.scorecardVerdictFilter = "all";
      $$("#sc-group-tabs .seg").forEach((b) => b.classList.toggle("active", b.dataset.scgroup === state.scorecardGroup));
      $$("#sc-verdict-filter .seg").forEach((b) => b.classList.toggle("active", b.dataset.svf === "all"));
      renderScorecardRuleList();
    });
  });

  renderScorecardRuleList();
}

// ==================== Event Bindings ====================
$("#brief-date-select").addEventListener("change", (e) => {
  state.selectedBoardKey = "";
  loadDailyTab(e.target.value);
});

$("#btn-refresh").addEventListener("click", () => {
  if (state.activeTab === "daily" || state.activeTab === "sentiment") {
    loadDailyTab(state.selectedBriefDate, { reloadList: true });
    if (state.activeTab === "sentiment") loadRotationTab();
  } else if (state.activeTab === "rotation") loadRotationTab();
  else if (state.activeTab === "xray") loadStockXray(state.xraySymbol);
  else if (state.activeTab === "scorecard") loadScorecardTab();
  else if (state.activeTab === "audit" && state.auditLedgerText) runLedgerAudit();
});

$$("#scorecard-days-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.scorecardDays = Number(btn.dataset.days) || 25;
    $$("#scorecard-days-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
    saveUiPrefs();
    loadScorecardTab();
  });
});

$$("#sc-group-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.scorecardGroup = btn.dataset.scgroup || "carrier";
    state.selectedScorecardKey = "";
    state.scorecardVerdictFilter = "all";
    $$("#sc-group-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
    $$("#sc-verdict-filter .seg").forEach((b) => b.classList.toggle("active", b.dataset.svf === "all"));
    saveUiPrefs();
    renderScorecardRuleList();
  });
});

$$("#sc-regime-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.scorecardRegime = btn.dataset.regime || "all";
    $$("#sc-regime-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
    saveUiPrefs();
    loadScorecardTab();
  });
});

$$("#sc-verdict-filter .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.scorecardVerdictFilter = btn.dataset.svf || "all";
    $$("#sc-verdict-filter .seg").forEach((b) => b.classList.toggle("active", b === btn));
    renderScorecardProofPanel();
  });
});

$$("#sent-ladder-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.ladderMode = btn.dataset.lmode || "ladder";
    $$("#sent-ladder-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
    if (state.brief && state.brief.sentiment) renderSentimentLadder(state.brief.sentiment);
  });
});

$$("#rotation-days-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.rotationDays = Number(btn.dataset.days) || 25;
    const sentTitle = $("#sent-cycle-title");
    if (sentTitle) {
      const label = state.rotationDays <= 10 ? "近两周" : state.rotationDays <= 25 ? "近一月" : `近${state.rotationDays}日`;
      sentTitle.textContent = `${label}短线情绪周期与赚钱效应`;
    }
    $$("#rotation-days-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
    saveUiPrefs();
    loadRotationTab();
  });
});

$$("#xray-days-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.xrayDays = Number(btn.dataset.days) || 60;
    $$("#xray-days-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
    saveUiPrefs();
    if (state.xraySymbol) loadStockXray(state.xraySymbol);
  });
});

$$("#xray-news-filter .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.xrayNewsFilter = btn.dataset.filter;
    $$("#xray-news-filter .seg").forEach((b) => b.classList.toggle("active", b === btn));
    if (state.xrayData) renderXrayNews(state.xrayData);
  });
});

const xrayInput = $("#xray-search-input");
xrayInput.addEventListener("input", (e) => {
  clearTimeout(xraySearchTimer);
  const val = e.target.value;
  xraySearchTimer = setTimeout(() => runXraySearch(val), 180);
});
xrayInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    const first = $("#xray-search-dropdown [data-pick-sym]");
    if (first) {
      first.click();
    } else if (xrayInput.value.trim()) {
      $("#xray-search-dropdown").classList.add("hidden");
      loadStockXray(xrayInput.value.trim());
    }
  }
});
document.addEventListener("click", (e) => {
  if (!e.target.closest(".xray-search-wrap")) {
    $("#xray-search-dropdown").classList.add("hidden");
  }
});

const openWlBtn = $("#btn-open-watchlist");
if (openWlBtn) openWlBtn.addEventListener("click", openNextDayWatchlistModal);

$("#btn-open-md").addEventListener("click", async () => {
  try {
    const q = state.selectedBriefDate ? `?date=${encodeURIComponent(state.selectedBriefDate)}` : "";
    const md = await apiText(`/api/v2/daily-brief/markdown${q}`);
    openModal(`每日盘后复盘简报 · ${state.selectedBriefDate || "最新"}`, md);
  } catch (err) {
    openModal("简报加载失败", err.message);
  }
});

$$("#overview-chart-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    setOverviewVisualMode(btn.dataset.vmode || "trend");
  });
});

$$("#rank-mode-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.rankMode = btn.dataset.mode;
    $$("#rank-mode-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
    const list = getBoardsForMode(state.rankMode);
    state.selectedBoardKey = list.length ? boardKey(list[0]) : "";
    saveUiPrefs();
    renderConceptScatter();
    renderMainlineFamilies();
    renderConceptRank(true);
    renderDrilldown();
  });
});

$$("#news-phase-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.newsPhase = btn.dataset.phase;
    $$("#news-phase-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
    const board = getAllBriefBoardsMap().get(state.selectedBoardKey);
    if (board) renderDrillNews(board);
  });
});

$$("#stock-sort-tabs .seg").forEach((btn) => {
  btn.addEventListener("click", () => {
    state.stockSort = btn.dataset.sort;
    $$("#stock-sort-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
    saveUiPrefs();
    const board = getAllBriefBoardsMap().get(state.selectedBoardKey);
    if (board) renderBoardStockTable(board);
  });
});

