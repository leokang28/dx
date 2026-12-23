// Tab 1: Daily 3-pane cockpit (pulse ribbon, scatter, concept rank, drilldown, news, stock echelon).
// ==================== TAB 1: DAILY 3-PANE COCKPIT ====================
let dailyLoadSeq = 0;
let dailyAbortCtrl = null;
let overviewTimelineSeq = 0;
let overviewTimelineAbortCtrl = null;

function renderBriefDateSelect(targetDate) {
  const sel = $("#brief-date-select");
  if (!sel) return;
  if (!state.briefDates.length) {
    sel.innerHTML = `<option value="">暂无数据</option>`;
    return;
  }
  sel.innerHTML = state.briefDates
    .map((d) => {
      const mark = d.is_trading_day ? "" : ` (沿用${d.market_session_date.slice(5)})`;
      const selected = d.report_date === targetDate ? "selected" : "";
      return `<option value="${esc(d.report_date)}" ${selected}>${esc(d.report_date)}${mark}</option>`;
    })
    .join("");
}

async function loadDailyTab(forceDate, opts = {}) {
  const seq = ++dailyLoadSeq;
  if (dailyAbortCtrl) dailyAbortCtrl.abort();
  const ctrl = new AbortController();
  dailyAbortCtrl = ctrl;
  const needList = Boolean(opts.reloadList) || !state.briefDates.length;
  const requestedDate = forceDate || state.selectedBriefDate || "";
  const latestUrl = requestedDate
    ? `/api/v2/daily-brief/latest?date=${encodeURIComponent(requestedDate)}`
    : "/api/v2/daily-brief/latest";

  try {
    let briefData = null;
    if (needList) {
      // Boot / manual refresh: fetch date catalog and target brief IN PARALLEL (eliminates 1 full RTT).
      const [listRes, latestRes] = await Promise.all([
        apiJson("/api/v2/daily-brief/list?limit=1100", { signal: ctrl.signal }),
        apiJson(latestUrl, { signal: ctrl.signal }).catch((e) => {
          if (e && e.name === "AbortError") throw e;
          return null;
        }),
      ]);
      if (seq !== dailyLoadSeq) return;
      state.briefDates = listRes.items || [];
      if (!state.briefDates.length) {
        renderBriefDateSelect("");
        $("#global-asof-meta").textContent = "暂无已生成简报";
        return;
      }
      const targetDate =
        requestedDate ||
        (latestRes && latestRes.report_date) ||
        state.briefDates[0].report_date;
      state.selectedBriefDate = targetDate;
      renderBriefDateSelect(targetDate);
      briefData =
        latestRes && (!requestedDate || latestRes.report_date === targetDate)
          ? latestRes
          : await apiJson(`/api/v2/daily-brief/latest?date=${encodeURIComponent(targetDate)}`, {
              signal: ctrl.signal,
            });
    } else {
      // Date switch: skip re-fetching 973-row `/list` and skip rebuilding 973 `<option>` DOM nodes!
      const targetDate = requestedDate || state.briefDates[0].report_date;
      state.selectedBriefDate = targetDate;
      const sel = $("#brief-date-select");
      if (sel && sel.value !== targetDate) sel.value = targetDate;
      // Fetch target brief AND its 15d overview timeline concurrently.
      const timelinePromise = ensureOverviewTimelineForDate(targetDate);
      briefData = await apiJson(
        `/api/v2/daily-brief/latest?date=${encodeURIComponent(targetDate)}`,
        { signal: ctrl.signal }
      );
      if (seq !== dailyLoadSeq) return;
      state.brief = briefData;
      renderDailyBrief();
      await timelinePromise;
      return;
    }

    if (seq !== dailyLoadSeq) return;
    state.brief = briefData;
    renderDailyBrief();
    ensureOverviewTimeline();
  } catch (err) {
    if (err && err.name === "AbortError") return;
    $("#global-asof-meta").textContent = `加载失败: ${err.message}`;
  }
}

async function ensureOverviewTimelineForDate(endDt) {
  if (!endDt) return;
  if (state.overviewTimelineDate === endDt && state.overviewTimeline) return;
  const seq = ++overviewTimelineSeq;
  if (overviewTimelineAbortCtrl) overviewTimelineAbortCtrl.abort();
  const ctrl = new AbortController();
  overviewTimelineAbortCtrl = ctrl;
  state.overviewTimelineLoading = true;
  if (state.overviewVisualMode !== "scatter") renderConceptScatter();
  try {
    const data = await apiJson(
      `/api/v2/daily-brief/rotation?days=15&end_date=${encodeURIComponent(endDt)}`,
      { signal: ctrl.signal }
    );
    if (seq !== overviewTimelineSeq) return;
    if (!state.brief || state.brief.market_session_date === endDt || state.selectedBriefDate === endDt) {
      state.overviewTimeline = data;
      state.overviewTimelineDate = endDt;
    }
  } catch (err) {
    if (err && err.name === "AbortError") return;
    // Keep UI responsive; user can switch to scatter view cleanly.
  } finally {
    if (seq === overviewTimelineSeq) {
      state.overviewTimelineLoading = false;
      if (state.overviewVisualMode !== "scatter") renderConceptScatter();
    }
  }
}

async function ensureOverviewTimeline() {
  const b = state.brief;
  if (!b || !b.market_session_date) return;
  return ensureOverviewTimelineForDate(b.market_session_date);
}

function boardKey(b) {
  return `${b.track || "cls_concept"}:${b.board_code}`;
}

function getBoardsForMode(mode) {
  const b = state.brief;
  if (!b) return [];
  switch (mode) {
    case "hot":
      return b.top_hot_concepts && b.top_hot_concepts.length
        ? b.top_hot_concepts
        : b.top_strong_concepts || [];
    case "strong": return b.top_strong_concepts || [];
    case "evening": return b.evening_buzz_concepts || [];
    case "weak": return b.top_weak_concepts || [];
    case "silent": return b.silent_news_concepts || [];
    case "sw": return b.all_sw_industries || [];
    default:
      return b.top_hot_concepts && b.top_hot_concepts.length
        ? b.top_hot_concepts
        : b.top_strong_concepts || [];
  }
}

function getAllBriefBoardsMap() {
  const b = state.brief;
  const map = new Map();
  if (!b) return map;
  for (const arr of [
    b.top_hot_concepts || [],
    b.top_strong_concepts || [],
    b.evening_buzz_concepts || [],
    b.silent_news_concepts || [],
    b.top_weak_concepts || [],
    b.all_sw_industries || [],
  ]) {
    for (const item of arr) {
      const k = boardKey(item);
      if (!map.has(k)) map.set(k, item);
    }
  }
  return map;
}

function renderDailyBrief() {
  const b = state.brief;
  if (!b) return;

  const sesTxt = b.is_trading_day ? `交易日 ${b.market_session_date}` : `沿用 ${b.market_session_date} 行情`;
  let catWarn = "";
  if (b.concept_catalog_updated_at && b.as_of) {
    const ageDays = Math.floor((Date.parse(b.as_of) - Date.parse(b.concept_catalog_updated_at)) / 86400000);
    if (Number.isFinite(ageDays) && ageDays > 7) {
      catWarn = ` · 概念库已${ageDays}天未同步`;
    }
  }
  $("#global-asof-meta").textContent = `${sesTxt} · 截至 ${b.as_of_shanghai.slice(5, 16)} · 讯 ${b.total_news_scanned}${catWarn}`;

  renderPulseRibbon(b.market_pulse, b.sentiment);

  const allMap = getAllBriefBoardsMap();
  if (!state.selectedBoardKey || !allMap.has(state.selectedBoardKey)) {
    const modeList = getBoardsForMode(state.rankMode);
    const first = modeList[0] || (b.top_strong_concepts || [])[0] || (b.all_sw_industries || [])[0];
    state.selectedBoardKey = first ? boardKey(first) : "";
  }

  renderConceptScatter();
  renderMainlineFamilies();
  renderDarklineClues();
  renderBriefDisclosures();
  renderControlledSlot("daily.overview.extra", $("#slot-daily-overview-extra"), { brief: b, rankMode: state.rankMode });
  renderConceptRank(true);
  renderDrilldown();
  syncUrlHash();
  if (state.activeTab === "sentiment") renderSentimentTab();
}

function renderMainlineFamilies() {
  const host = $("#mainline-family-strip");
  const b = state.brief;
  if (!host) return;
  const fams = b && b.mainline_families ? b.mainline_families : [];
  if (state.rankMode === "sw" || !fams.length) {
    host.innerHTML = "";
    host.classList.add("hidden");
    return;
  }
  const chips = fams
    .slice(0, 5)
    .map((f) => {
      const key = `cls_concept:${f.anchor_board_code}`;
      const active = key === state.selectedBoardKey ? "active" : "";
      const members = (f.member_boards || []).join(" / ");
      const leaders = (f.top_leaders || []).slice(0, 4).join(" · ");
      const tip = esc(
        `<b>${f.family_name}</b>（独立主线去重聚类）<br/>` +
          `含子概念：${members}<br/>` +
          `去重涨停 ${f.unique_limit_up_count}家 · 最高 ${f.max_streak}板 · 锚点热度 ${f.anchor_heat.toFixed(1)} · 成交 ${fmtYi(f.anchor_amount_yi)}` +
          (leaders ? `<br/>核心：${leaders}` : "")
      );
      const extraCnt = Math.max(0, (f.member_boards || []).length - 1);
      return `
        <button class="family-chip ${active}" data-fam-key="${esc(key)}" data-tip="${tip}">
          <span class="fam-name">${esc(f.family_name)}</span>
          ${extraCnt > 0 ? `<span class="c-muted">+${extraCnt}</span>` : ""}
          <span class="num c-up">停${f.unique_limit_up_count}</span>
          ${f.max_streak >= 2 ? `<span class="num c-amber">${f.max_streak}板</span>` : ""}
        </button>
      `;
    })
    .join("");
  host.innerHTML = `<span class="fam-lbl">主线族</span>${chips}`;
  host.classList.remove("hidden");
  host.querySelectorAll("[data-fam-key]").forEach((btn) => {
    btn.addEventListener("click", () => selectBoard(btn.dataset.famKey));
  });
}

function stageTagClass(stage) {
  if (stage === "主升活跃") return "tag-up";
  if (stage === "修复升温") return "tag-amber";
  if (stage === "高潮分歧") return "tag-amber";
  if (stage === "退潮核按钮" || stage === "冰点") return "tag-down";
  return "tag-ivory";
}

function volLightClass(v) {
  if (!v) return "tag-muted";
  if (v.code === "expand") return "tag-up";
  if (v.code === "shrink") return "tag-amber";
  return "tag-muted";
}

function emoLightClass(e) {
  if (!e) return "tag-muted";
  if (e.code === "high_up" || e.code === "low_up") return "tag-up";
  if (e.code === "low_down" || e.code === "high_down") return "tag-down";
  if (e.code === "mid_up") return "tag-cyan";
  return "tag-muted";
}

function mainLightClass(m) {
  if (!m) return "tag-muted";
  if (m.code === "active") return "tag-up";
  if (m.code === "none") return "tag-amber";
  return "tag-muted";
}

// ---- Trading Charter v1.0 Position Tier (backend single-source-of-truth 3-light engine) ----
function evaluateCharterPositionTier(brief) {
  const cg = brief && brief.charter_guidance;
  const ml = brief && brief.macro_lights;
  if (cg && cg.tier_code && cg.label) {
    return {
      tierCode: cg.tier_code,
      label: cg.label,
      maxPositionPct: isNum(cg.max_position_pct) ? cg.max_position_pct : (cg.tier_code === "attack" ? 30 : cg.tier_code === "probe" ? 10 : 0),
      tagClass: cg.tier_code === "attack" ? "tag-up" : cg.tier_code === "defense" ? "tag-down" : "tag-amber",
      gateClass: cg.tier_code === "attack" ? "" : cg.tier_code === "defense" ? "danger" : "warn",
      exitRule: cg.exit_rule || "",
      reason: cg.reason || "",
      volumeRegime: cg.volume_regime || (ml && ml.volume ? ml.volume.label : ""),
      amountVs60dAvg: isNum(cg.amount_vs_60d_avg) ? cg.amount_vs_60d_avg : (ml && ml.volume && isNum(ml.volume.amount_vs_60d_avg) ? ml.volume.amount_vs_60d_avg : null),
      amountVs5dAvg: isNum(cg.amount_vs_5d_avg) ? cg.amount_vs_5d_avg : (ml && ml.volume && isNum(ml.volume.amount_vs_5d_avg) ? ml.volume.amount_vs_5d_avg : null),
      macroLights: ml || null,
    };
  }
  const p = (brief && brief.market_pulse) || {};
  const s = brief && brief.sentiment;
  const amt = isNum(p.total_amount_billion_cny) ? p.total_amount_billion_cny : 0;
  const stage = (s && s.sentiment_stage) || "震荡轮动";
  const hasMainline = amt > 0 && ((brief && brief.top_hot_concepts) || []).slice(0, 5).some(
    (b) => (b.limit_up_count || 0) >= 5 && isNum(b.board_ret) && b.board_ret >= 0.025 && (b.board_amount_billion_cny || 0) / amt >= 0.010
  );

  if (stage === "退潮核按钮" || stage === "冰点") {
    return {
      tierCode: "defense",
      label: "0成空仓",
      maxPositionPct: 0,
      tagClass: "tag-down",
      gateClass: "danger",
      exitRule: "严禁开新仓，仅观察复盘与破局信号",
      reason: `情绪阶段「${stage}」（历史样本不足，按阶段防守）`,
      macroLights: ml || null,
    };
  }

  if (hasMainline && stage === "主升活跃") {
    return {
      tierCode: "attack",
      label: "3成进攻",
      maxPositionPct: 30,
      tagClass: "tag-up",
      gateClass: "",
      exitRule: "单吊1只 · 连板持有；断板减半仓吃趋势（破5日线/断板低点/成本价先触清仓）；亏单≤2T且-8%~-10%熔断",
      reason: `「${stage}」且有合格主线（历史样本不足回退）`,
      macroLights: ml || null,
    };
  }

  return {
    tierCode: "probe",
    label: "1成温度计",
    maxPositionPct: 10,
    tagClass: "tag-amber",
    gateClass: "warn",
    exitRule: "单吊1成试错感受温度；断板或次日早盘不及预期直接全清，绝不留底仓扛单",
    reason: `「${stage}」· ${hasMainline ? "有合格主线" : "无合格主线"}`,
    macroLights: ml || null,
  };
}

// ---- Compact 44px Market Pulse Ribbon (Zero wasted vertical space!) ----
function renderPulseRibbon(p, s) {
  if (!p) return;
  const total = Math.max(1, p.traded_stocks || (p.up_count + p.down_count + p.flat_count));
  const limUp = p.limit_up_approx_count || 0;
  const limDn = p.limit_down_approx_count || 0;
  const s5 = Math.max(0, (p.strong_5pct_count || 0) - limUp);
  const u05 = Math.max(0, (p.up_count || 0) - Math.max(p.strong_5pct_count || 0, limUp));
  const flat = p.flat_count || 0;
  const w5 = Math.max(0, (p.weak_5pct_count || 0) - limDn);
  const d05 = Math.max(0, (p.down_count || 0) - Math.max(p.weak_5pct_count || 0, limDn));

  const segs = [
    { label: "涨停", count: limUp, color: "#dc2626" },
    { label: "涨≥5%", count: s5, color: "#ef4444" },
    { label: "涨0~5%", count: u05, color: "#f87171" },
    { label: "平盘", count: flat, color: "#52525b" },
    { label: "跌0~5%", count: d05, color: "#34d399" },
    { label: "跌≥5%", count: w5, color: "#10b981" },
    { label: "跌停", count: limDn, color: "#047857" },
  ];
  const sum = Math.max(1, segs.reduce((a, x) => a + x.count, 0));
  const W = 176;
  let curX = 0;
  let rects = "";
  segs.forEach((seg) => {
    const w = (seg.count / sum) * W;
    if (w > 0.4) {
      const tip = esc(`<b>${seg.label}</b>：${seg.count} 只（${((seg.count / total) * 100).toFixed(1)}%）`);
      rects += `<rect x="${curX.toFixed(1)}" y="0" width="${Math.max(1, w).toFixed(1)}" height="9" fill="${seg.color}" data-tip="${tip}" />`;
      curX += w;
    }
  });

  const upPct = ((p.up_count / total) * 100).toFixed(0);
  const charter = evaluateCharterPositionTier(state.brief);
  const ml = charter.macroLights;
  const volDetail = ml && ml.volume
    ? `<br/>量能灯：<b>${esc(ml.volume.label)}</b> — ${esc(ml.volume.detail)}${isNum(ml.volume.amount_vs_5d_avg) ? `（近5日 ${ml.volume.amount_vs_5d_avg.toFixed(2)}x）` : ""}`
    : "";
  const emoDetail = ml && ml.emotion
    ? `<br/>情绪灯：<b>${esc(ml.emotion.label)}</b> — ${esc(ml.emotion.detail)}`
    : "";
  const mainDetail = ml && ml.mainline
    ? `<br/>主线灯：<b>${esc(ml.mainline.label)}</b> — ${esc(ml.mainline.detail)}`
    : "";
  const pol = getActivePolicy();
  const charterTip = esc(
    `<b>3灯相对体制 · 仓位建议：${charter.label}</b><br/>` +
      `判定依据：${charter.reason}${volDetail}${emoDetail}${mainDetail}<br/>` +
      `买入窗口：<b>仅 ${pol.charterAudit.buyWindowStart}–${pol.charterAudit.buyWindowEnd}</b> · <b>${pol.charterAudit.forbidWindowStart}–${pol.charterAudit.forbidWindowEnd} 只卖不买</b><br/>` +
      `退出纪律：${charter.exitRule}<br/>` +
      `<span style="color:#7dd3fc;">点击打开「明日重点盯盘」查看早盘核心与 10cm 首板备选池</span>`
  );
  const charterPill = `<span class="tag ${charter.tagClass} sent-stage-pill" id="btn-ribbon-charter" data-tip="${charterTip}">宪章·${esc(charter.label)}</span>`;
  const lightsHtml = ml
    ? `<span class="tag ${volLightClass(ml.volume)} sent-stage-pill" data-tip="${esc(`<b>量能灯 · ${ml.volume.label}</b><br/>${ml.volume.detail}${isNum(ml.volume.amount_vs_5d_avg) ? `<br/>近5日均量比：${ml.volume.amount_vs_5d_avg.toFixed(2)}x` : ""}`)}">量能·${esc(ml.volume.label)}</span>` +
      `<span class="tag ${emoLightClass(ml.emotion)} sent-stage-pill" id="btn-ribbon-sentiment" data-tip="${esc(`<b>情绪灯 · ${ml.emotion.label}</b><br/>${ml.emotion.detail}${s ? `<br/>旧版同期参考：${s.sentiment_stage}` : ""}<br/>点击进入「情绪·异动」全景面板`)}">情绪·${esc(ml.emotion.label)}</span>` +
      `<span class="tag ${mainLightClass(ml.mainline)} sent-stage-pill" data-tip="${esc(`<b>主线灯 · ${ml.mainline.label}</b><br/>${ml.mainline.detail}`)}">主线·${esc(ml.mainline.label)}</span>`
    : (s ? `<span class="tag ${stageTagClass(s.sentiment_stage)} sent-stage-pill" id="btn-ribbon-sentiment" data-tip="${esc(`<b>${s.sentiment_stage}</b><br/>${s.sentiment_stage_reason}`)}">${esc(s.sentiment_stage)}</span>` : "");
  const openPctTxt = ml && ml.emotion && isNum(ml.emotion.prev_lu_open_pct_120d)
    ? `（120日分位 ${(ml.emotion.prev_lu_open_pct_120d * 100).toFixed(0)}%，注意开盘溢价96%以上日期为正）`
    : "";
  const closePctTxt = ml && ml.emotion && isNum(ml.emotion.prev_lu_close_pct_120d)
    ? `（120日分位 ${(ml.emotion.prev_lu_close_pct_120d * 100).toFixed(0)}%）`
    : "";
  const sentExtra = s
    ? `
      ${charterPill}
      ${lightsHtml}
      <div class="stat-pair" data-tip="${esc(`非ST最高连板 ${s.max_limit_up_streak}板 · 连板 ${s.continuous_board_count}只 · 首板 ${s.first_board_count}只`)}"><span>连板</span><strong class="num c-up">${s.max_limit_up_streak}板</strong></div>
      <div class="stat-pair" data-tip="${esc(`昨日涨停股今日收盘均值 ${fmtPct(s.prev_limit_up_close_ret)}${closePctTxt} · 开盘溢价 ${fmtPct(s.prev_limit_up_open_premium)}${openPctTxt} · 炸板率 ${fmtPlainPct(s.broken_board_rate, 0)} · 大面 ${s.big_loss_count}家`)}"><span>昨涨停</span><strong class="num ${clsPct(s.prev_limit_up_close_ret)}">${fmtPct(s.prev_limit_up_close_ret, 1)}</strong></div>
    `
    : `${charterPill}${lightsHtml}`;
  $("#ribbon-thermo").innerHTML = `
    <div class="thermo-bar-wrap">
      <svg class="thermo-svg" viewBox="0 0 ${W} 9">
        <clipPath id="ribbon-clip"><rect x="0" y="0" width="${W}" height="9" rx="2.5"/></clipPath>
        <g clip-path="url(#ribbon-clip)">${rects}</g>
      </svg>
      <div class="thermo-counts num">
        <span class="c-up">涨 ${p.up_count} (${upPct}%)</span>
        <span class="c-down">跌 ${p.down_count}</span>
      </div>
    </div>
    <div class="ribbon-stats">
      ${sentExtra}
      <div class="stat-pair"><span>涨跌停</span><strong class="num"><span class="c-up">${limUp}</span>/<span class="c-down">${limDn}</span></strong></div>
      <div class="stat-pair"><span>全A等权</span><strong class="num ${clsPct(p.equal_weight_mean_ret)}">${fmtPct(p.equal_weight_mean_ret)}</strong></div>
      <div class="stat-pair"><span>成交</span><strong class="num">${fmtYi(p.total_amount_billion_cny)}</strong></div>
    </div>
  `;
  const charterBtn = $("#btn-ribbon-charter");
  if (charterBtn) charterBtn.addEventListener("click", () => openNextDayWatchlistModal());
  const sentBtn = $("#btn-ribbon-sentiment");
  if (sentBtn) sentBtn.addEventListener("click", () => switchTab("sentiment"));

  const idxs = p.major_indices || [];
  const maxAbs = Math.max(0.015, ...idxs.map((x) => Math.abs(x.daily_ret || 0)));
  $("#ribbon-indices").innerHTML = idxs
    .map((idx, i) => {
      const r = isNum(idx.daily_ret) ? idx.daily_ret : 0;
      const pctW = Math.min(100, Math.max(6, (Math.abs(r) / maxAbs) * 100));
      const fill = r >= 0 ? "#ef4444" : "#10b981";
      const shortName = idx.name.replace("指数", "");
      const tip = esc(
        `<b>${idx.name}</b> (${idx.code})<br/>收盘 ${fmtNum(idx.close)} · 涨跌 ${fmtPct(idx.daily_ret)}` +
          (isNum(idx.amount_billion_cny) ? `<br/>成交 ${fmtYi(idx.amount_billion_cny)}` : "")
      );
      return `
        <div class="idx-chip" data-tip="${tip}">
          <span class="idx-name">${esc(shortName)}</span>
          <span class="idx-ret num ${clsPct(idx.daily_ret)}">${fmtPct(idx.daily_ret)}</span>
          <div class="idx-bar"><div class="idx-bar-fill" style="width:${pctW.toFixed(0)}%;background:${fill};animation-delay:${i * 35}ms;"></div></div>
        </div>
      `;
    })
    .join("");
}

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



function renderDrillNews(board) {
  const newsEl = $("#drill-news-list");
  const allNews = board.latest_news || [];
  const filtered = allNews.filter((n) => {
    if (state.newsPhase === "evening") return n.session_phase === "evening_after_close";
    if (state.newsPhase === "daytime") return n.session_phase !== "evening_after_close";
    return true;
  });

  if (!filtered.length) {
    newsEl.innerHTML = `<div class="empty-hint">该时段暂无直接匹配「${esc(board.board_name)}」的新闻快讯<br/><span class="c-muted">（可能为纯资金轮动或尚未出现新催化）</span></div>`;
    return;
  }

  newsEl.innerHTML = filtered
    .map((n, idx) => {
      const isEve = n.session_phase === "evening_after_close";
      const phaseTag = isEve ? `<span class="tag tag-amber">晚间</span>` : `<span class="tag tag-ivory">盘中</span>`;
      const tierTag = authorityTierBadge(n.authority_tier);
      const lvlTag = n.level === "A" || n.level === "B" ? `<span class="tag tag-up">${esc(n.level)}级</span>` : "";
      const noticeTag = noticeFlagBadge(n.notice_flag);
      const isRag = n.match_method === "rag_hybrid_rerank";
      const srcTag = isRag
        ? `<span class="tag tag-amber" data-tip="${esc(`经 knowledge-platform 语义重排匹配 (${n.matched_keyword || ""}${isNum(n.match_score) ? ` · ${(n.match_score * 100).toFixed(0)}%` : ""})`)}">语义</span>`
        : `<span class="tag tag-muted" data-tip="${esc(`确定性词典直配：${n.matched_keyword || ""}`)}">直配</span>`;
      const qTag = !noticeTag && !tierTag && n.catalyst_quality === "soft"
        ? `<span class="tag tag-muted" data-tip="研报转述/互动易/异动快讯类软催化">软催化</span>`
        : "";
      const weightTag = isNum(n.effective_weight)
        ? `<span class="news-time num" data-tip="${esc(n.signal_reason || "L1权威分级有效权重")}">权${n.effective_weight.toFixed(1)}</span>`
        : "";
      const mentions = (n.mentioned_stocks || []).slice(0, 4);
      const mentionHtml = mentions.length
        ? `<div class="news-mentions">${mentions
            .map((s) => {
              const nameOnly = s.split("(")[0];
              return `<span class="mention-chip" data-flash-stock="${esc(nameOnly)}">${esc(nameOnly)}</span>`;
            })
            .join("")}</div>`
        : "";

      return `
        <article class="news-item ${isEve ? "evening" : ""}" style="animation-delay:${Math.min(idx * 24, 160)}ms;">
          <div class="news-top">
            <div class="news-top-left">
              ${phaseTag}${tierTag}${lvlTag}${noticeTag}${qTag}${srcTag}
              ${weightTag}
              <span class="news-time num">${esc(shortTime(n.published_at_shanghai))}</span>
            </div>
            <button class="similar-btn" data-sim-idx="${idx}" title="在 87 万条历史财联社新闻库中检索类似催化">历史类似</button>
          </div>
          <div class="news-title">${esc(n.title)}</div>
          ${n.content_excerpt ? `<div class="news-excerpt">${esc(n.content_excerpt)}</div>` : ""}
          ${mentionHtml}
        </article>
      `;
    })
    .join("");

  // Clicking a mentioned stock in Pane B highlights that stock in Pane C right next to it!
  newsEl.querySelectorAll("[data-flash-stock]").forEach((chip) => {
    chip.addEventListener("click", () => highlightStockRow(chip.dataset.flashStock));
  });
  newsEl.querySelectorAll("[data-sim-idx]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const n = filtered[Number(btn.dataset.simIdx)];
      if (n) openSimilarNewsModal(n);
    });
  });
}

let similarNewsAbort = null;
let similarNewsReqSeq = 0;

function abortSimilarNewsRequest() {
  if (similarNewsAbort) {
    similarNewsAbort.abort();
    similarNewsAbort = null;
  }
  similarNewsReqSeq += 1;
}

function renderDarklineClues() {
  const host = $("#darkline-clue-strip");
  const b = state.brief;
  if (!host) return;
  const clues = b && Array.isArray(b.emerging_clues) ? b.emerging_clues : [];
  if (state.rankMode === "sw" || !clues.length) {
    host.innerHTML = "";
    host.classList.add("hidden");
    return;
  }
  const srcLabel = (s) => {
    if (s === "news_co_mention") return "新闻共现";
    if (s === "niche_concept") return "细分概念";
    if (s === "assoc_desc") return "业务聚类";
    return s || "探索";
  };
  const chips = clues
    .slice(0, 4)
    .map((c) => {
      const stocks = c.stocks || [];
      const firstSym = stocks[0] ? stocks[0].security_id : "";
      const names = stocks
        .slice(0, 4)
        .map((st) => `${st.security_name}${st.streak_days >= 2 ? `(${st.streak_days}板)` : st.is_limit_up ? "(停)" : ""}`)
        .join(" · ");
      const actionable = (c.actionable_candidates || []).length > 0;
      const tip = esc(
        `<b>探索性暗线：${c.clue_phrase}</b>（${srcLabel(c.clue_source)} · 非主线前排萌芽）<br/>` +
          `强股 ${c.stock_count} 只（涨停 ${c.limit_up_count} · 最高 ${c.max_streak}板 · 合计 ${fmtYi(c.total_amount_yi)}）<br/>` +
          `${actionable ? `可换手载体：${c.actionable_candidates.join(" · ")}` : "当前偏一字/观望，留意后续换手放量"}<br/>` +
          (names ? `关联标的：${names}<br/>` : "") +
          (c.sample_evidence ? `<span style="color:#a1a1aa;">线索：${c.sample_evidence.slice(0, 110)}</span>` : "") +
          (firstSym ? `<br/><span style="color:#7dd3fc;">点击进入首只标的个股透视</span>` : "")
      );
      return `
        <button class="darkline-chip ${actionable ? "actionable" : ""}" data-dl-sym="${esc(firstSym)}" data-tip="${tip}">
          <span class="dl-tag">暗线</span>
          <span class="dl-name">${esc(c.clue_phrase)}</span>
          <span class="num c-amber">停${c.limit_up_count}</span>
        </button>
      `;
    })
    .join("");
  host.innerHTML = `<span class="fam-lbl" title="探索性未校准暗线萌芽，独立于 Top-12 热板">暗线萌芽</span>${chips}`;
  host.classList.remove("hidden");
  host.querySelectorAll("[data-dl-sym]").forEach((el) => {
    el.addEventListener("click", () => {
      const sym = el.getAttribute("data-dl-sym");
      if (sym) openStockXray(sym);
    });
  });
}

function renderBriefDisclosures() {
  const host = $("#brief-disclosure-strip");
  const b = state.brief;
  if (!host) return;
  const list = b && Array.isArray(b.disclosures) ? b.disclosures.filter(Boolean) : [];
  if (!list.length) {
    host.innerHTML = "";
    host.classList.add("hidden");
    return;
  }
  const tip = esc(`<b>口径与边界披露 (${list.length}条)</b><br/>` + list.map((x, i) => `${i + 1}. ${x}`).join("<br/>"));
  host.innerHTML = `<span class="disclosure-pill" data-tip="${tip}">口径披露 · ${list.length} 项边界说明（悬停查看）</span>`;
  host.classList.remove("hidden");
}

async function openSimilarNewsModal(newsItem) {
  if (similarNewsAbort) similarNewsAbort.abort();
  const ac = new AbortController();
  similarNewsAbort = ac;
  const seq = ++similarNewsReqSeq;
  openModal(`历史类似催化检索 · ${newsItem.title.slice(0, 26)}…`, "正在向 knowledge-platform (87万新闻库) 检索历史相似催化...");
  try {
    const res = await apiJson("/api/v2/rag/similar-news", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        query: `${newsItem.title}\n${(newsItem.content_excerpt || "").slice(0, 180)}`,
        before: newsItem.published_at,
        exclude_public_id: newsItem.public_id,
        limit: 8,
      }),
      signal: ac.signal,
    });
    if (seq !== similarNewsReqSeq) return;
    if (!res.available) {
      $("#modal-body").textContent = `历史检索服务暂不可用：${res.note || "knowledge-platform 未连接"}`;
      return;
    }
    const items = res.items || [];
    if (!items.length) {
      $("#modal-body").textContent = "在严格早于该新闻时间的历史库中未检索到高度相似催化。";
      return;
    }
    const lines = [
      `参考新闻：${newsItem.title}`,
      `时点边界：严格早于 ${newsItem.published_at_shanghai}（防未来函数）`,
      "────────────────────────────────────────────────────────",
      "",
    ];
    items.forEach((it, i) => {
      const dt = it.published_at ? it.published_at.slice(0, 16).replace("T", " ") + " UTC" : "未知时间";
      const sim = isNum(it.vector_similarity) ? `相似度 ${(it.vector_similarity * 100).toFixed(1)}%` : "";
      lines.push(`${i + 1}. [${dt}] ${sim ? `(${sim}) ` : ""}${it.title}`);
      if (it.snippet) lines.push(`   ${it.snippet.replace(/\n+/g, " ").slice(0, 140)}`);
      lines.push("");
    });
    $("#modal-body").textContent = lines.join("\n");
  } catch (err) {
    if (err && err.name === "AbortError") return;
    if (seq !== similarNewsReqSeq) return;
    $("#modal-body").textContent = `检索失败：${err.message}`;
  }
}

function highlightStockRow(stockName) {
  if (!stockName) return;
  const rows = $$("#drill-stocks-table tbody tr");
  for (const tr of rows) {
    if (tr.dataset.stockName === stockName) {
      tr.scrollIntoView({ block: "nearest", behavior: "smooth" });
      tr.classList.remove("row-flash");
      void tr.offsetWidth;
      tr.classList.add("row-flash");
      setTimeout(() => tr.classList.remove("row-flash"), 1400);
      break;
    }
  }
}

// ---- Pane C Top: Animated Stock Echelon SVG ----
function renderBoardStockChart(board) {
  const host = $("#chart-board-stocks");
  const stocks = (board.top_stocks || []).slice(0, 10);
  if (!stocks.length) {
    host.innerHTML = `<div class="empty-hint">暂无成分股数据</div>`;
    return;
  }

  const W = 500;
  const H = 112;
  const m = { l: 6, r: 6, t: 18, b: 22 };
  const pw = W - m.l - m.r;
  const ph = H - m.t - m.b;
  const vals = stocks.map((s) => (isNum(s.daily_ret) ? s.daily_ret : 0));
  const maxV = Math.max(0.05, ...vals);
  const minV = Math.min(0, ...vals);
  const span = Math.max(0.05, maxV - minV);
  const y0 = m.t + (maxV / span) * ph;
  const colW = pw / stocks.length;
  const bw = Math.min(28, colW * 0.56);

  let svg = `<line x1="${m.l}" y1="${y0.toFixed(1)}" x2="${W - m.r}" y2="${y0.toFixed(1)}" stroke="rgba(255,255,255,0.12)" />`;

  stocks.forEach((s, i) => {
    const r = isNum(s.daily_ret) ? s.daily_ret : 0;
    const cx = m.l + i * colW + colW / 2;
    const bh = Math.max(2.5, (Math.abs(r) / span) * ph);
    const by = r >= 0 ? y0 - bh : y0;
    const fill = s.is_limit_up_approx ? "#dc2626" : r >= 0 ? "#ef4444" : "#10b981";
    const lbl = s.security_name.length > 4 ? s.security_name.slice(0, 4) : s.security_name;
    const tip = esc(
      `<b>${s.security_name}</b> (${s.security_id})${s.role_tag ? ` · ${s.role_tag}` : ""}${s.is_core ? " · ★核心" : ""}<br/>` +
        `今日 ${fmtPct(s.daily_ret)} · 近3日 ${fmtPct(s.ret_3d)}${s.first_seal_time ? ` · 首封 ${s.first_seal_time}` : ""}<br/>` +
        `成交 ${fmtYi(s.amount_billion_cny)}${isNum(s.turnover_pct) ? ` · 换手 ${s.turnover_pct.toFixed(1)}%` : ""}${isNum(s.float_cap_yi) ? ` · 流通 ${fmtYi(s.float_cap_yi)}` : ""}` +
        (s.turnover_health ? `<br/>量价结构：${s.turnover_health}` : "") +
        (s.assoc_desc ? `<br/><span style="color:#a1a1aa;">${s.assoc_desc.slice(0, 88)}</span>` : "")
    );

    svg += `
      <g data-tip="${tip}">
        <rect class="echelon-bar ${r < 0 ? "neg" : ""}" style="animation-delay:${i * 22}ms;" x="${(cx - bw / 2).toFixed(1)}" y="${by.toFixed(1)}" width="${bw.toFixed(1)}" height="${bh.toFixed(1)}" rx="2" fill="${fill}" fill-opacity="0.88" />
        <text x="${cx.toFixed(1)}" y="${(r >= 0 ? by - 4 : by + bh + 10).toFixed(1)}" text-anchor="middle" fill="${r >= 0 ? "#fca5a5" : "#6ee7b7"}" font-size="9" font-weight="600" font-family="ui-monospace,monospace">${(r * 100).toFixed(1)}%</text>
        ${s.is_core ? `<circle cx="${cx.toFixed(1)}" cy="${(r >= 0 ? by - 13 : by + bh + 15).toFixed(1)}" r="2" fill="#e5a93c" />` : ""}
        <text x="${cx.toFixed(1)}" y="${H - 5}" text-anchor="middle" fill="#a1a1aa" font-size="9.5">${esc(lbl)}</text>
      </g>
    `;
  });

  host.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid meet">${svg}</svg>`;
}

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

// ==================== Custom Synthetic Column Editor UI (RFC-0012 §4) ====================
const CUSTOM_COL_PRESETS = Object.freeze({
  ret3d_pct: {
    id: "preset_ret3d_pct",
    title: "3日涨跌%",
    mode: "expr",
    field: "ret_3d",
    expr: "round(x * 100, 1)",
    template: "{n}%",
    colorMode: "sign",
  },
  vol_ratio: {
    id: "preset_vol_ratio",
    title: "20日量比",
    mode: "expr",
    field: "amount_ratio_20d",
    expr: "round(clamp(x, 0, 99), 2)",
    template: "{n}x",
    colorMode: "neutral",
  },
  float_cap: {
    id: "preset_float_cap",
    title: "流通市值",
    mode: "expr",
    field: "float_cap_yi",
    expr: "round(x, 0)",
    template: "{n}亿",
    colorMode: "neutral",
  },
  seal_role: {
    id: "preset_seal_role",
    title: "首封·角色",
    mode: "template",
    field: "",
    expr: "",
    template: "{first_seal_time}·{role_tag}",
    colorMode: "neutral",
  },
});

function updateCustomColsButtonLabel() {
  const btn = $("#btn-custom-cols");
  if (!btn) return;
  const n = (state.customColumns || []).length;
  btn.textContent = n > 0 ? `自定义列(${n})` : "自定义列";
  btn.classList.toggle("ctrl-btn-accent", n > 0);
}

function getSampleStockForPreview() {
  const allMap = getAllBriefBoardsMap();
  const board = allMap.get(state.selectedBoardKey);
  if (board && Array.isArray(board.top_stocks) && board.top_stocks.length) {
    return board.top_stocks[0];
  }
  return {
    security_id: "000158.SZ",
    security_name: "样本龙",
    daily_ret: 0.0998,
    excess_ret: 0.085,
    ret_3d: 0.214,
    ret_5d: 0.331,
    amount_billion_cny: 28.4,
    amount_ratio_20d: 2.35,
    amount_vs_prev: 1.55,
    turnover_pct: 14.2,
    float_cap_yi: 186.0,
    streak_days: 2,
    open_board_count: 0,
    news_relevance_score: 0.88,
    first_seal_time: "09:38",
    role_tag: "空间龙",
    turnover_health: "良性换手",
    primary_theme: "华为昇腾",
    anomaly_status: "safe",
    seal_quality: "early_iron",
  };
}

function syncCustomColFormVisibility() {
  const mode = ($("#cc-mode") && $("#cc-mode").value) || "expr";
  const isExpr = mode === "expr";
  const fWrap = $("#cc-field-wrap");
  const eWrap = $("#cc-expr-wrap");
  const cWrap = $("#cc-color-wrap");
  const tplLbl = $("#cc-template-label");
  if (fWrap) fWrap.classList.toggle("hidden", !isExpr);
  if (eWrap) eWrap.classList.toggle("hidden", !isExpr);
  if (cWrap) cWrap.classList.toggle("hidden", !isExpr);
  if (tplLbl) {
    tplLbl.textContent = isExpr
      ? "显示模板（{n} 表示结果数值）"
      : "合成模板（可用 {streak_days} {first_seal_time} {role_tag} {primary_theme} {turnover_health} 等）";
  }
  updateCustomColLivePreview();
}

function updateCustomColLivePreview() {
  const host = $("#cc-live-preview");
  if (!host) return;
  const sample = getSampleStockForPreview();
  const mode = ($("#cc-mode") && $("#cc-mode").value) || "expr";
  const tpl = ($("#cc-template") && $("#cc-template").value.trim()) || "{n}";
  if (mode === "template") {
    host.innerHTML = `<span class="c-sub">${formatSyntheticColumn(sample, tpl, CUSTOM_COL_TEMPLATE_KEYS)}</span> <span class="c-muted">(${esc(sample.security_name)})</span>`;
    return;
  }
  const field = ($("#cc-field") && $("#cc-field").value) || "daily_ret";
  const expr = ($("#cc-expr") && $("#cc-expr").value.trim()) || "";
  const colorMode = ($("#cc-color") && $("#cc-color").value) || "neutral";
  const raw = sample[field];
  const probe = evalDisplayExpr(expr, isNum(raw) ? raw : 1);
  if (probe === null) {
    host.innerHTML = `<span class="c-down">表达式非法或已被安全沙箱拦截（支持 x、四则运算与白名单数学函数）</span>`;
    return;
  }
  host.innerHTML = `${formatDisplayTemplate(probe, tpl, colorMode)} <span class="c-muted">(${esc(sample.security_name)} · ${esc(field)}=${isNum(raw) ? raw : "示例1"})</span>`;
}

function renderCustomColsActiveList() {
  const listEl = $("#cc-active-list");
  if (!listEl) return;
  const cols = state.customColumns || [];
  if (!cols.length) {
    listEl.innerHTML = `<div class="empty-hint" style="padding:10px;">暂未添加自定义列，可点击上方预设快速体验</div>`;
    return;
  }
  listEl.innerHTML = cols
    .map(
      (c, i) => `
      <div class="cc-active-item">
        <div class="cc-active-meta">
          <span class="tag ${c.mode === "expr" ? "tag-cyan" : "tag-amber"}">${c.mode === "expr" ? "表达式" : "合成列"}</span>
          <b>${esc(c.title)}</b>
          <span class="c-muted num">${esc(c.mode === "expr" ? `${c.field} -> ${c.expr} (${c.template})` : c.template)}</span>
        </div>
        <button class="ctrl-btn ctrl-xs" data-cc-del="${i}">移除</button>
      </div>
    `
    )
    .join("");
  listEl.querySelectorAll("[data-cc-del]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const idx = Number(btn.dataset.ccDel);
      state.customColumns = state.customColumns.filter((_, j) => j !== idx);
      applyCustomColumnsChange();
    });
  });
}

function applyCustomColumnsChange() {
  state.customColumns = sanitizeCustomColumns(state.customColumns);
  saveUiPrefs();
  updateCustomColsButtonLabel();
  renderCustomColsActiveList();
  if (state.brief) renderDrilldown();
}

function openCustomColsModal() {
  const el = $("#custom-cols-backdrop");
  if (!el) return;
  syncCustomColFormVisibility();
  renderCustomColsActiveList();
  el.classList.remove("hidden");
}

function closeCustomColsModal() {
  const el = $("#custom-cols-backdrop");
  if (el) el.classList.add("hidden");
}

const btnCustomCols = $("#btn-custom-cols");
if (btnCustomCols) btnCustomCols.addEventListener("click", openCustomColsModal);
const btnCcClose = $("#btn-cc-close");
if (btnCcClose) btnCcClose.addEventListener("click", closeCustomColsModal);
const ccBackdrop = $("#custom-cols-backdrop");
if (ccBackdrop) {
  ccBackdrop.addEventListener("click", (e) => {
    if (e.target === ccBackdrop) closeCustomColsModal();
  });
}
const btnCcClear = $("#btn-cc-clear");
if (btnCcClear) {
  btnCcClear.addEventListener("click", () => {
    state.customColumns = [];
    applyCustomColumnsChange();
  });
}
const ccModeSel = $("#cc-mode");
if (ccModeSel) {
  ccModeSel.addEventListener("change", () => {
    const tplInp = $("#cc-template");
    if (tplInp) {
      tplInp.value = ccModeSel.value === "template" ? "{streak_days}板·{first_seal_time}" : "{n}%";
    }
    syncCustomColFormVisibility();
  });
}
["#cc-field", "#cc-expr", "#cc-template", "#cc-color"].forEach((sel) => {
  const node = $(sel);
  if (node) {
    node.addEventListener("input", updateCustomColLivePreview);
    node.addEventListener("change", updateCustomColLivePreview);
  }
});
$$("#cc-presets [data-cc-preset]").forEach((btn) => {
  btn.addEventListener("click", () => {
    const spec = CUSTOM_COL_PRESETS[btn.dataset.ccPreset];
    if (!spec) return;
    if (state.customColumns.some((c) => c.title === spec.title)) return;
    if (state.customColumns.length >= MAX_CUSTOM_COLUMNS) {
      $("#cc-live-preview").innerHTML = `<span class="c-amber">最多同时启用 ${MAX_CUSTOM_COLUMNS} 个自定义列，请先移除一列</span>`;
      return;
    }
    state.customColumns = [...state.customColumns, { ...spec, id: `cc_${Date.now()}` }];
    applyCustomColumnsChange();
  });
});
const btnCcAdd = $("#btn-cc-add");
if (btnCcAdd) {
  btnCcAdd.addEventListener("click", () => {
    if (state.customColumns.length >= MAX_CUSTOM_COLUMNS) {
      $("#cc-live-preview").innerHTML = `<span class="c-amber">最多同时启用 ${MAX_CUSTOM_COLUMNS} 个自定义列，请先移除一列</span>`;
      return;
    }
    const mode = ($("#cc-mode") && $("#cc-mode").value) || "expr";
    const field = ($("#cc-field") && $("#cc-field").value) || "daily_ret";
    const expr = ($("#cc-expr") && $("#cc-expr").value.trim()) || "";
    const template = ($("#cc-template") && $("#cc-template").value.trim()) || "{n}";
    const colorMode = ($("#cc-color") && $("#cc-color").value) || "neutral";
    const titleRaw = ($("#cc-title") && $("#cc-title").value.trim()) || (mode === "expr" ? field.slice(0, 8) : "合成列");
    if (mode === "expr" && evalDisplayExpr(expr, 1) === null) {
      updateCustomColLivePreview();
      return;
    }
    state.customColumns = [
      ...state.customColumns,
      {
        id: `cc_${Date.now()}`,
        title: titleRaw.slice(0, 12),
        mode,
        field,
        expr,
        template,
        colorMode,
      },
    ];
    if ($("#cc-title")) $("#cc-title").value = "";
    applyCustomColumnsChange();
  });
}

// ==================== Keyboard Navigation (↑ / ↓ in Pane A!) ====================
document.addEventListener("keydown", (e) => {
  if (state.activeTab !== "daily") return;
  const tag = (e.target && e.target.tagName) || "";
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;

  const list = getBoardsForMode(state.rankMode);
  if (!list.length) return;
  e.preventDefault();
  const curIdx = list.findIndex((item) => boardKey(item) === state.selectedBoardKey);
  const nextIdx =
    e.key === "ArrowDown"
      ? (curIdx + 1) % list.length
      : (curIdx - 1 + list.length) % list.length;
  selectBoard(boardKey(list[nextIdx]));
});

