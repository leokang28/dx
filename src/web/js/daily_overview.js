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
        apiJson("/api/v2/daily-brief/list?limit=2500", { signal: ctrl.signal }),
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
