"use strict";

(() => {
  // ==================== Global State ====================
  const state = {
    activeTab: "daily", // daily | rotation | xray
    briefDates: [],
    selectedBriefDate: "",
    brief: null,
    rankMode: "hot", // hot | strong | evening | weak | silent | sw
    selectedBoardKey: "", // `${track}:${board_code}`
    newsPhase: "all", // all | evening | daytime
    stockSort: "ret", // ret | ret5d | amt | rel | low

    // Tab 2: Market Sentiment Cycle & Anomaly Radar
    ladderMode: "ladder", // ladder | broken
    campMode: "dynamic", // dynamic | sw

    // Tab 3: Multi-Day Mainline Rotation
    rotationLoaded: false,
    rotationDays: 25,
    rotationData: null,
    selectedRotationCode: "",

    // Tab 3: Live Stock X-Ray
    xrayLoaded: false,
    xrayDays: 60,
    xraySymbol: "",
    xrayData: null,
    xrayNewsFilter: "direct", // direct | all
  };

  // ==================== Helpers ====================
  const $ = (sel) => document.querySelector(sel);
  const $$ = (sel) => Array.from(document.querySelectorAll(sel));

  function esc(v) {
    return String(v ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function isNum(v) {
    return typeof v === "number" && Number.isFinite(v);
  }

  function fmtPct(v, digits = 2) {
    if (!isNum(v)) return "—";
    const p = v * 100;
    return `${p >= 0 ? "+" : ""}${p.toFixed(digits)}%`;
  }

  function fmtPlainPct(v, digits = 1) {
    if (!isNum(v)) return "—";
    return `${(v * 100).toFixed(digits)}%`;
  }

  function fmtNum(v, digits = 2) {
    if (!isNum(v)) return "—";
    return v.toFixed(digits);
  }

  function fmtYi(v) {
    if (!isNum(v)) return "—";
    if (v >= 10000) return `${(v / 10000).toFixed(2)}万亿`;
    if (v >= 100) return `${v.toFixed(0)}亿`;
    if (v >= 10) return `${v.toFixed(1)}亿`;
    return `${v.toFixed(2)}亿`;
  }

  function clsPct(v) {
    if (!isNum(v)) return "c-muted";
    if (v > 0.00005) return "c-up";
    if (v < -0.00005) return "c-down";
    return "c-muted";
  }

  function shortTime(shStr) {
    if (!shStr) return "";
    const parts = shStr.split(" ");
    if (parts.length === 2) return `${parts[0].slice(5)} ${parts[1].slice(0, 5)}`;
    return shStr.slice(0, 16);
  }

  // ==================== Sharp 2-4 Char Institutional Tags ====================
  function linkageBadge(type) {
    const map = {
      news_and_price_resonance: ["共振", "tag-up"],
      pure_capital_surge: ["纯资金", "tag-ivory"],
      evening_fermenting: ["晚间", "tag-amber"],
      news_without_price_lift: ["哑火", "tag-muted"],
      fading_pullback: ["退潮", "tag-down"],
      neutral: ["平盘", "tag-muted"],
    };
    const [label, cls] = map[type] || ["观察", "tag-muted"];
    return `<span class="tag ${cls}">${label}</span>`;
  }

  function linkageColor(type) {
    switch (type) {
      case "news_and_price_resonance": return "#ef4444";
      case "pure_capital_surge": return "#e4e4e7";
      case "evening_fermenting": return "#e5a93c";
      case "fading_pullback": return "#10b981";
      case "news_without_price_lift": return "#71717a";
      default: return "#52525b";
    }
  }

  // ==================== API ====================
  async function apiJson(url, options) {
    const resp = await fetch(url, options);
    if (!resp.ok) {
      let detail = `HTTP ${resp.status}`;
      try {
        const j = await resp.json();
        detail = j.message || j.error || detail;
      } catch (_) {
        // ignore
      }
      throw new Error(detail);
    }
    return resp.json();
  }

  async function apiText(url) {
    const resp = await fetch(url);
    if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
    return resp.text();
  }

  // ==================== Sliding Top-Nav Indicator ====================
  function updateNavSlider(immediate = false) {
    const track = $("#main-tabs");
    const slider = $("#nav-slider");
    const activeBtn = track && track.querySelector(".nav-tab.active");
    if (!track || !slider || !activeBtn) return;
    const tRect = track.getBoundingClientRect();
    const bRect = activeBtn.getBoundingClientRect();
    if (immediate) slider.style.transition = "none";
    slider.style.width = `${bRect.width}px`;
    slider.style.transform = `translateX(${bRect.left - tRect.left - track.clientLeft}px)`;
    if (immediate) {
      // force reflow then restore bezier transition
      void slider.offsetWidth;
      slider.style.transition = "";
    }
  }

  window.addEventListener("resize", () => updateNavSlider(true));

  // ==================== Smooth Floating Tooltip ====================
  const tooltipEl = $("#chart-tooltip");
  let tipVisible = false;

  function showTooltip(evt, html) {
    if (!html) return;
    tooltipEl.innerHTML = html;
    if (!tipVisible) {
      tooltipEl.classList.add("visible");
      tooltipEl.setAttribute("aria-hidden", "false");
      tipVisible = true;
    }
    const pad = 14;
    const rect = tooltipEl.getBoundingClientRect();
    let x = evt.clientX + pad;
    let y = evt.clientY + pad;
    if (x + rect.width > window.innerWidth - 10) x = Math.max(10, evt.clientX - rect.width - pad);
    if (y + rect.height > window.innerHeight - 10) y = Math.max(10, evt.clientY - rect.height - pad);
    tooltipEl.style.left = `${x}px`;
    tooltipEl.style.top = `${y}px`;
  }

  function hideTooltip() {
    if (!tipVisible) return;
    tooltipEl.classList.remove("visible");
    tooltipEl.setAttribute("aria-hidden", "true");
    tipVisible = false;
  }

  document.addEventListener("mousemove", (evt) => {
    const el = evt.target && evt.target.closest ? evt.target.closest("[data-tip]") : null;
    if (el) showTooltip(evt, el.getAttribute("data-tip"));
    else hideTooltip();
  });

  document.addEventListener("scroll", hideTooltip, true);

  // ==================== Modal ====================
  function openModal(title, text) {
    $("#modal-title").textContent = title;
    $("#modal-body").textContent = text;
    $("#modal-backdrop").classList.remove("hidden");
  }

  function closeModal() {
    $("#modal-backdrop").classList.add("hidden");
  }

  $("#btn-modal-close").addEventListener("click", closeModal);
  $("#modal-backdrop").addEventListener("click", (e) => {
    if (e.target === $("#modal-backdrop")) closeModal();
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closeModal();
  });
  $("#btn-modal-copy").addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText($("#modal-body").textContent || "");
      $("#btn-modal-copy").textContent = "已复制";
      setTimeout(() => { $("#btn-modal-copy").textContent = "复制原文"; }, 1400);
    } catch (_) {
      $("#btn-modal-copy").textContent = "复制失败";
    }
  });

  // ==================== Tab Switching ====================
  function switchTab(tab) {
    state.activeTab = tab;
    $$("#main-tabs .nav-tab").forEach((btn) => {
      const on = btn.dataset.tab === tab;
      btn.classList.toggle("active", on);
      btn.setAttribute("aria-selected", on ? "true" : "false");
    });
    updateNavSlider(false);

    $$(".view-pane").forEach((p) => p.classList.toggle("active", p.id === `tab-${tab}`));
    $("#daily-topbar-ctrls").classList.toggle("hidden", tab !== "daily" && tab !== "sentiment");

    if (tab === "sentiment") {
      renderSentimentTab();
      if (!state.rotationLoaded) loadRotationTab();
    } else if (tab === "rotation" && !state.rotationLoaded) {
      loadRotationTab();
    } else if (tab === "xray") {
      renderXrayQuickChips();
      if (!state.xrayLoaded) loadXrayTab();
    }
  }

  function jumpToDailyBoard(reportDate, boardCode) {
    state.rankMode = "hot";
    $$("#rank-mode-tabs .seg").forEach((b) => b.classList.toggle("active", b.dataset.mode === "hot"));
    state.selectedBoardKey = boardCode ? `cls_concept:${boardCode}` : "";
    switchTab("daily");
    if (reportDate && reportDate !== state.selectedBriefDate) {
      loadDailyTab(reportDate);
    } else if (state.brief) {
      renderDailyBrief();
    }
  }

  function openMainlineRotation(boardCode) {
    if (boardCode) state.selectedRotationCode = boardCode;
    switchTab("rotation");
    if (state.rotationLoaded && state.rotationData) {
      renderRotationMatrix();
      renderRotationDetail();
    }
  }

  function openStockXray(symbol) {
    if (symbol) state.xraySymbol = symbol;
    switchTab("xray");
    if (symbol) {
      loadStockXray(symbol);
    }
  }

  $$("#main-tabs .nav-tab").forEach((btn) => {
    btn.addEventListener("click", () => switchTab(btn.dataset.tab));
  });

  // ==================== TAB 1: DAILY 3-PANE COCKPIT ====================
  async function loadDailyTab(forceDate) {
    try {
      const listRes = await apiJson("/api/v2/daily-brief/list?limit=60");
      state.briefDates = listRes.items || [];
      const sel = $("#brief-date-select");
      if (!state.briefDates.length) {
        sel.innerHTML = `<option value="">暂无数据</option>`;
        $("#global-asof-meta").textContent = "暂无已生成简报";
        return;
      }

      const targetDate = forceDate || state.selectedBriefDate || state.briefDates[0].report_date;
      state.selectedBriefDate = targetDate;
      sel.innerHTML = state.briefDates
        .map((d) => {
          const mark = d.is_trading_day ? "" : ` (沿用${d.market_session_date.slice(5)})`;
          const selected = d.report_date === targetDate ? "selected" : "";
          return `<option value="${esc(d.report_date)}" ${selected}>${esc(d.report_date)}${mark}</option>`;
        })
        .join("");

      state.brief = await apiJson(`/api/v2/daily-brief/latest?date=${encodeURIComponent(targetDate)}`);
      renderDailyBrief();
    } catch (err) {
      $("#global-asof-meta").textContent = `加载失败: ${err.message}`;
    }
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
    $("#global-asof-meta").textContent = `${sesTxt} · 截至 ${b.as_of_shanghai.slice(5, 16)} · 讯 ${b.total_news_scanned}`;

    renderPulseRibbon(b.market_pulse, b.sentiment);

    const allMap = getAllBriefBoardsMap();
    if (!state.selectedBoardKey || !allMap.has(state.selectedBoardKey)) {
      const modeList = getBoardsForMode(state.rankMode);
      const first = modeList[0] || (b.top_strong_concepts || [])[0] || (b.all_sw_industries || [])[0];
      state.selectedBoardKey = first ? boardKey(first) : "";
    }

    renderConceptScatter();
    renderConceptRank(true);
    renderDrilldown();
    if (state.activeTab === "sentiment") renderSentimentTab();
  }

  function stageTagClass(stage) {
    if (stage === "主升活跃") return "tag-up";
    if (stage === "修复升温") return "tag-amber";
    if (stage === "高潮分歧") return "tag-amber";
    if (stage === "退潮核按钮" || stage === "冰点") return "tag-down";
    return "tag-ivory";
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
    const sentExtra = s
      ? `
        <span class="tag ${stageTagClass(s.sentiment_stage)} sent-stage-pill" id="btn-ribbon-sentiment" data-tip="${esc(`<b>${s.sentiment_stage}</b><br/>${s.sentiment_stage_reason}<br/>点击进入「情绪·异动」全景面板`)}">${esc(s.sentiment_stage)}</span>
        <div class="stat-pair" data-tip="${esc(`非ST最高连板 ${s.max_limit_up_streak}板 · 连板 ${s.continuous_board_count}只 · 首板 ${s.first_board_count}只`)}"><span>连板</span><strong class="num c-up">${s.max_limit_up_streak}板</strong></div>
        <div class="stat-pair" data-tip="${esc(`昨日涨停股今日收盘均值 ${fmtPct(s.prev_limit_up_close_ret)} · 开盘溢价 ${fmtPct(s.prev_limit_up_open_premium)} · 炸板率 ${fmtPlainPct(s.broken_board_rate, 0)} · 大面 ${s.big_loss_count}家`)}"><span>昨涨停</span><strong class="num ${clsPct(s.prev_limit_up_close_ret)}">${fmtPct(s.prev_limit_up_close_ret, 1)}</strong></div>
      `
      : "";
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
    if (!b) return;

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
    const isNewsScaled = mode === "evening" || mode === "silent";
    const maxVal = isHotMode
      ? 100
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
          const rawW = isNewsScaled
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
          if (isNum(item.board_amount_ratio_20d) && item.board_amount_ratio_20d >= 1.5) {
            cues.push(`<span class="c-amber">${item.board_amount_ratio_20d.toFixed(1)}x</span>`);
          } else if (item.limit_up_count > 0) {
            cues.push(`<span class="c-up">停${item.limit_up_count}</span>`);
          }
          if (item.trap && item.trap.verdict === "trap_warning") {
            cues.push(`<span class="c-amber" title="${esc(item.trap.label)}">⚠</span>`);
          }
        } else {
          if (item.limit_up_count > 0) cues.push(`<span class="c-up">停${item.limit_up_count}</span>`);
          if (item.evening_news_count > 0) cues.push(`<span class="c-amber">晚${item.evening_news_count}</span>`);
          else if (item.daytime_news_count > 0) cues.push(`<span class="c-sub">讯${item.daytime_news_count}</span>`);
          if (item.trap && item.trap.verdict === "trap_warning") cues.push(`<span class="c-amber">⚠</span>`);
          else if (item.front_run_risk) cues.push(`<span class="c-amber">⚠</span>`);
        }

        const delayStyle = animateBars ? `animation-delay:${Math.min(idx * 18, 220)}ms;` : "animation:none;";
        const heatTip = h
          ? `主线热度 <b>${h.composite_score.toFixed(1)}</b>（探索性截面分位）<br/>` +
            `偏离 ${h.deviation_score.toFixed(0)} · 资金 ${h.capital_score.toFixed(0)} · 龙头 ${h.leader_score.toFixed(0)} · 承接 ${h.resilience_score.toFixed(0)} · 催化 ${h.catalyst_score.toFixed(0)}<br/>` +
            `资金偏离 ${fmtPct(h.weighted_excess_ret)} · 龙头5日 ${fmtPct(h.top3_ret_5d)}<br/>`
          : "";
        const trapTip = item.trap && item.trap.flags && item.trap.flags.length
          ? `<br/><span style="color:#fcd34d;">⚠ ${item.trap.label}：${item.trap.flags.map((f) => f.label).join(" / ")}</span>`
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
      newsEl.innerHTML = `<div class="empty-hint">点选左侧概念即可同屏查看消息与个股</div>`;
      chartEl.innerHTML = "";
      tableEl.innerHTML = "";
      return;
    }

    const tr = board.trap;
    const trapBadge = tr && tr.verdict === "trap_warning"
      ? `<span class="tag tag-up" data-tip="${esc(tr.flags.map((f) => `• ${f.label}: ${f.detail}`).join("<br/>"))}">⚠ ${esc(tr.label)}</span>`
      : tr && tr.verdict === "caution"
        ? `<span class="tag tag-amber" data-tip="${esc(tr.flags.map((f) => `• ${f.label}: ${f.detail}`).join("<br/>"))}">${esc(tr.label)}</span>`
        : "";
    const riskTag = !trapBadge && board.front_run_risk
      ? `<span class="tag tag-amber" data-tip="近3日累计涨幅≥6%，谨防提前抢跑兑现">防抢跑</span>`
      : "";
    const rotBtn = board.track !== "sw_industry"
      ? `<button class="ctrl-btn ctrl-xs" id="btn-drill-to-rot" title="查看该概念近一个月主线热度轮动与龙头接力">轮动</button>`
      : "";
    titleEl.innerHTML = `
      <span class="pane-title">${esc(board.board_name)}</span>
      ${linkageBadge(board.linkage_type)}
      ${trapBadge || riskTag}
      ${rotBtn}
    `;
    const drillRot = $("#btn-drill-to-rot");
    if (drillRot) {
      drillRot.addEventListener("click", () => openMainlineRotation(board.board_code));
    }

    if (trapEl) {
      if (tr && ((tr.flags && tr.flags.length) || tr.one_word_limit_up_count > 0)) {
        trapEl.classList.remove("hidden", "caution");
        if (tr.verdict === "caution") trapEl.classList.add("caution");
        const flagHtml = (tr.flags || [])
          .map(
            (f) => `<span class="trap-pill ${esc(f.severity)}" data-tip="${esc(`<b>${f.label}</b><br/>${f.detail}`)}">${esc(f.label)}</span>`
          )
          .join("");
        const divHtml = tr.high_streak_divergence
          ? `<span class="trap-pill divergence" data-tip="${esc(`<b>高标与后排撕裂提示</b><br/>板块内已走出 ${tr.max_streak_in_board} 板非ST高标，但整体/后排仍存在回落分歧；保留原警报防盲追后排，请分开观察前排连板与后排承接`)}">含${tr.max_streak_in_board}板高标·高后撕裂</span>`
          : "";
        const oneWordHtml = tr.one_word_limit_up_count > 0
          ? `<span class="trap-pill info" data-tip="开盘即封死涨停的一字/强T字顶板（缩量属惜售买不进，已从微盘中位成交额中剔除）">一字顶板×${tr.one_word_limit_up_count}</span>`
          : "";
        const prefix = (tr.flags && tr.flags.length) ? `<span class="c-muted">排雷：</span>` : `<span class="c-muted">结构：</span>`;
        trapEl.innerHTML = prefix + flagHtml + divHtml + oneWordHtml +
          (isNum(tr.broken_board_rate) && tr.broken_limit_up_count > 0
            ? `<span class="pane-meta num" style="margin-left:auto;">炸板 ${tr.broken_limit_up_count}家 (${(tr.broken_board_rate * 100).toFixed(0)}%)</span>`
            : "");
      } else {
        trapEl.innerHTML = "";
        trapEl.classList.add("hidden");
      }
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
            tip: `<b>消息催化共识 (10%)</b><br/>盘中 ${board.daytime_news_count}条(${board.daytime_b_count}B) · 晚间 ${board.evening_news_count}条(${board.evening_b_count}B)<br/>已自动剔除收评/复盘汇总稿`,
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
    renderBoardStockChart(board);
    renderBoardStockTable(board);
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
        const lvlTag = n.level === "A" || n.level === "B" ? `<span class="tag tag-up">${esc(n.level)}级</span>` : "";
        const isRag = n.match_method === "rag_hybrid_rerank";
        const srcTag = isRag
          ? `<span class="tag tag-amber" data-tip="${esc(`经 knowledge-platform 语义重排匹配 (${n.matched_keyword || ""}${isNum(n.match_score) ? ` · ${(n.match_score * 100).toFixed(0)}%` : ""})`)}">语义</span>`
          : `<span class="tag tag-muted" data-tip="${esc(`确定性词典直配：${n.matched_keyword || ""}`)}">直配</span>`;
        const qTag = n.catalyst_quality === "risk"
          ? `<span class="tag tag-down" data-tip="澄清/减持/问询/风险警示类消息">风险</span>`
          : n.catalyst_quality === "soft"
            ? `<span class="tag tag-muted" data-tip="研报转述/互动易/异动快讯/复盘汇总类软催化">软催化</span>`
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
                ${phaseTag}${lvlTag}${qTag}${srcTag}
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

  async function openSimilarNewsModal(newsItem) {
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
      });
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
        `<b>${s.security_name}</b> (${s.security_id})${s.is_core ? " · ★核心" : ""}<br/>` +
          `今日 ${fmtPct(s.daily_ret)} · 近3日 ${fmtPct(s.ret_3d)}<br/>` +
          `成交 ${fmtYi(s.amount_billion_cny)} · 量比 ${isNum(s.amount_ratio_20d) ? `${s.amount_ratio_20d.toFixed(1)}x` : "—"}` +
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
    if (state.stockSort === "ret5d") {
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
      tops.sort((a, c) => (isNum(a.ret_3d) ? a.ret_3d : 99) - (isNum(c.ret_3d) ? c.ret_3d : 99));
    }
    const weaks = board.weak_stocks || [];
    if (!tops.length && !weaks.length) {
      el.innerHTML = `<div class="empty-hint">暂无成分股行情</div>`;
      return;
    }

    const maxAbs = Math.max(0.05, ...tops.map((s) => Math.abs(s.daily_ret || 0)), ...weaks.map((s) => Math.abs(s.daily_ret || 0)));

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
      const relTag = isNum(s.news_relevance_score)
        ? `<span class="tag tag-amber" data-tip="${esc(`业务逻辑契合度 ${(s.news_relevance_score * 100).toFixed(0)}%${s.matched_news_title ? `<br/>匹配消息：${s.matched_news_title}` : ""}`)}">契合</span>`
        : "";
      const hit = s.news_mentioned_today ? `<span class="tag tag-ivory">提及</span>` : "";
      const tipBtn = s.assoc_desc ? `<span class="logic-tip" data-tip="${esc(s.assoc_desc)}">逻辑</span>` : "";
      const volStr = `${fmtYi(s.amount_billion_cny)}${isNum(s.amount_ratio_20d) ? `·${s.amount_ratio_20d.toFixed(1)}x` : ""}`;

      const trendVal = state.stockSort === "ret5d" ? s.ret_5d : s.ret_3d;
      return `
        <tr data-stock-name="${esc(s.security_name)}" style="animation-delay:${Math.min(animIdx * 16, 180)}ms;">
          <td class="num c-muted">${idxLabel}</td>
          <td>
            <div class="stock-cell">
              ${star}
              <span class="stock-name stock-xray-link" data-xray-symbol="${esc(s.security_id)}" title="点击进入「个股透视」查看60日K线、概念逻辑与近期新闻">${esc(s.security_name)}</span>
              <span class="stock-code num stock-xray-link" data-xray-symbol="${esc(s.security_id)}">${esc(s.security_id.slice(0, 6))}</span>
              ${lim}${anomTag}${relTag}${hit}${tipBtn}
            </div>
          </td>
          <td class="tr">
            <div class="inline-bar-cell">
              <div class="mini-bar-bg"><div class="mini-bar-fill" style="width:${w.toFixed(0)}%;background:${fill};animation-delay:${Math.min(animIdx * 18, 200)}ms;"></div></div>
              <span class="num ${clsPct(s.daily_ret)}" style="min-width:52px;font-weight:600;">${fmtPct(s.daily_ret)}</span>
            </div>
          </td>
          <td class="tr num ${clsPct(trendVal)}">${fmtPct(trendVal, 1)}</td>
          <td class="tr num c-muted">${volStr}</td>
        </tr>
      `;
    };

    let rowsHtml = tops.map((s, i) => renderRow(s, String(i + 1), i)).join("");
    if (weaks.length) {
      rowsHtml += `<tr class="weak-sep"><td colspan="5">后排掉队参照（保留失败样本）</td></tr>`;
      rowsHtml += weaks.map((s, i) => renderRow(s, "弱", tops.length + i)).join("");
    }

    const trendHdr = state.stockSort === "ret5d" ? "5日" : "3日";
    el.innerHTML = `
      <table class="data-table">
        <thead>
          <tr>
            <th style="width:24px;">#</th>
            <th>标的</th>
            <th class="tr">今日涨跌</th>
            <th class="tr">${trendHdr}</th>
            <th class="tr">成交·量比</th>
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

  // ==================== TAB 2: 情绪·异动 (Sentiment Cycle, Ladder, Big-Loss & 10/30d Anomaly) ====================
  function renderSentimentTab() {
    const b = state.brief;
    const s = b && b.sentiment;
    if (!s) {
      $("#sent-stage-wrap").innerHTML = `<span class="tag tag-muted">暂无情绪数据</span>`;
      $("#sent-ribbon-kpis").innerHTML = "";
      $("#sent-ladder-host").innerHTML = `<div class="empty-hint">该日期复盘未包含情绪周期明细（刷新最新日期查看）</div>`;
      $("#sent-anomaly-table").innerHTML = `<div class="empty-hint">暂无异动监控数据</div>`;
      $("#sent-bigloss-table").innerHTML = `<div class="empty-hint">暂无大面监控数据</div>`;
      if (state.rotationData) renderSentimentCycleSvg(state.rotationData.dates || []);
      return;
    }

    $("#sent-stage-wrap").innerHTML = `
      <span class="tag ${stageTagClass(s.sentiment_stage)}" data-tip="${esc(s.sentiment_stage_reason)}">${esc(s.sentiment_stage)}</span>
      <span class="pane-meta">${esc(b.report_date)}</span>
    `;
    $("#sent-ribbon-kpis").innerHTML = `
      <div class="stat-pair"><span>最高连板</span><strong class="num c-up">${s.max_limit_up_streak}板</strong></div>
      <div class="stat-pair" data-tip="${esc(`首板 ${s.first_board_count}家 · 连板 ${s.continuous_board_count}家 · 1进2晋级率 ${fmtPlainPct(s.first_to_second_rate, 0)} · 2进3+晋级率 ${fmtPlainPct(s.prev_continuous_upgrade_rate, 0)}`)}"><span>1进2 / 2进3+</span><strong class="num">${fmtPlainPct(s.first_to_second_rate, 0)} / ${fmtPlainPct(s.prev_continuous_upgrade_rate, 0)}</strong></div>
      <div class="stat-pair" data-tip="${esc(`昨日 ${s.prev_limit_up_count} 只涨停股今日开盘溢价 ${fmtPct(s.prev_limit_up_open_premium)} · 收盘均值 ${fmtPct(s.prev_limit_up_close_ret)} · 红盘率 ${fmtPlainPct(s.prev_limit_up_win_rate, 0)}`)}"><span>昨涨停(开/收)</span><strong class="num"><span class="${clsPct(s.prev_limit_up_open_premium)}">${fmtPct(s.prev_limit_up_open_premium, 1)}</span>/<span class="${clsPct(s.prev_limit_up_close_ret)}">${fmtPct(s.prev_limit_up_close_ret, 1)}</span></strong></div>
      <div class="stat-pair" data-tip="${esc(`昨日 ${s.prev_continuous_count} 只连板股今日平均 ${fmtPct(s.prev_continuous_close_ret)} · 断板平均 ${fmtPct(s.broken_high_streak_avg_ret)}`)}"><span>昨连板均值</span><strong class="num ${clsPct(s.prev_continuous_close_ret)}">${fmtPct(s.prev_continuous_close_ret, 1)}</strong></div>
      <div class="stat-pair" data-tip="${esc(`触板未封 ${s.broken_limit_up_count}家 · 炸板率 ${fmtPlainPct(s.broken_board_rate, 0)}`)}"><span>炸板率</span><strong class="num ${s.broken_board_rate >= 0.35 ? "c-down" : "c-amber"}">${fmtPlainPct(s.broken_board_rate, 0)}</strong></div>
      <div class="stat-pair"><span>大面</span><strong class="num ${s.big_loss_count >= 100 ? "c-down" : "c-sub"}">${s.big_loss_count}家</strong></div>
    `;

    const styleTxt = isNum(s.prev_continuous_close_ret) && isNum(s.top30_amount_avg_ret)
      ? (s.prev_continuous_close_ret > s.top30_amount_avg_ret + 0.01
          ? `风格偏连板接力 (Top30容量 ${fmtPct(s.top30_amount_avg_ret, 1)})`
          : s.top30_amount_avg_ret > s.prev_continuous_close_ret + 0.01
            ? `风格偏大票容量 (Top30均值 ${fmtPct(s.top30_amount_avg_ret, 1)})`
            : `连板/容量均衡 (Top30 ${fmtPct(s.top30_amount_avg_ret, 1)})`)
      : `成交Top30均值 ${fmtPct(s.top30_amount_avg_ret, 1)}`;
    $("#sent-style-badge").textContent = styleTxt;

    if (state.rotationData && state.rotationData.dates) {
      renderSentimentCycleSvg(state.rotationData.dates);
    }
    renderSentimentLadder(s);
    renderSentimentAnomaly(s);
    renderSentimentBigLoss(s);
  }

  function renderSentimentCycleSvg(dates) {
    const host = $("#sent-cycle-chart");
    if (!host) return;
    if (!dates || !dates.length) {
      host.innerHTML = `<div class="empty-hint">暂无多日情绪曲线数据</div>`;
      return;
    }
    $("#sent-cycle-meta").textContent = `${dates[0].date.slice(5)} ~ ${dates[dates.length - 1].date.slice(5)} (${dates.length}日)`;

    const W = 560;
    const H = 215;
    const m = { l: 38, r: 36, t: 18, b: 20 };
    const pw = W - m.l - m.r;
    const ph = 118;
    const barTop = m.t + ph + 10;
    const barH = H - barTop - m.b;
    const step = pw / Math.max(1, dates.length);
    const bw = Math.max(4, Math.min(12, step * 0.48));

    const prems = dates.map((d) => (isNum(d.prev_limit_up_close_ret) ? d.prev_limit_up_close_ret : 0));
    const maxP = Math.max(0.05, ...prems) * 1.15;
    const minP = Math.min(-0.04, ...prems) * 1.15;
    const spanP = Math.max(0.02, maxP - minP);
    const maxStreak = Math.max(6, ...dates.map((d) => d.max_limit_up_streak || 0));
    const maxCnt = Math.max(80, ...dates.map((d) => Math.max(d.limit_up_count || 0, d.big_loss_count || 0)));

    const syP = (v) => m.t + ((maxP - v) / spanP) * ph;
    const syS = (v) => m.t + ((maxStreak - v) / Math.max(1, maxStreak)) * ph;
    const y0 = syP(0);

    let svg = `
      <text x="${m.l}" y="11" fill="#f87171" font-size="9" font-weight="600">— 昨涨停溢价(左)</text>
      <text x="${m.l + 96}" y="11" fill="#e5a93c" font-size="9" font-weight="600">- - 连板高度(右)</text>
      <text x="${W - m.r}" y="11" text-anchor="end" fill="#a1a1aa" font-size="8.5">红柱:涨停 · 绿柱:大面</text>
      <line x1="${m.l}" y1="${y0.toFixed(1)}" x2="${m.l + pw}" y2="${y0.toFixed(1)}" stroke="rgba(255,255,255,0.22)" stroke-dasharray="3 3" />
    `;
    [maxP, 0, minP].forEach((pv) => {
      svg += `<text x="${m.l - 4}" y="${(syP(pv) + 3).toFixed(1)}" text-anchor="end" fill="#63636e" font-size="8.5" font-family="ui-monospace,monospace">${(pv * 100).toFixed(1)}%</text>`;
    });
    [maxStreak, Math.round(maxStreak / 2), 0].forEach((sv) => {
      svg += `<text x="${W - m.r + 4}" y="${(syS(sv) + 3).toFixed(1)}" fill="#e5a93c" fill-opacity="0.8" font-size="8.5" font-family="ui-monospace,monospace">${sv}板</text>`;
    });

    let premPath = "";
    let streakPath = "";
    dates.forEach((d, i) => {
      const cx = m.l + i * step + step / 2;
      const isCur = d.date === state.selectedBriefDate;
      if (isCur) {
        svg += `<rect x="${(cx - step / 2).toFixed(1)}" y="${m.t}" width="${step.toFixed(1)}" height="${H - m.t - m.b}" fill="rgba(244,244,245,0.06)" />`;
      }
      const tip = esc(
        `<b>${d.date}</b>${d.sentiment_stage ? ` · ${d.sentiment_stage}` : ""}<br/>` +
          `涨停 ${d.limit_up_count} · 炸板 ${d.broken_limit_up_count ?? "—"} (${fmtPlainPct(d.broken_board_rate, 0)}) · 大面 ${d.big_loss_count ?? "—"}<br/>` +
          `最高 ${d.max_limit_up_streak ?? "—"}板 · 昨涨停 ${fmtPct(d.prev_limit_up_close_ret)} · Top30 ${fmtPct(d.top30_amount_avg_ret)}<br/>` +
          `全A等权 ${fmtPct(d.equal_weight_ret)} · 成交 ${fmtYi(d.total_amount_billion_cny)}<br/>` +
          `<span style="color:#a1a1aa;">点击切换至该日复盘情绪</span>`
      );

      const luH = Math.max(1.5, ((d.limit_up_count || 0) / maxCnt) * barH);
      const blH = Math.max(1.5, ((d.big_loss_count || 0) / maxCnt) * barH);
      svg += `<g class="sent-day-hit" data-sent-date="${esc(d.date)}" data-tip="${tip}" style="cursor:pointer;">`;
      svg += `<rect x="${(cx - bw).toFixed(1)}" y="${(barTop + barH - luH).toFixed(1)}" width="${(bw * 0.92).toFixed(1)}" height="${luH.toFixed(1)}" fill="#ef4444" fill-opacity="0.65" rx="1" />`;
      svg += `<rect x="${(cx + 0.5).toFixed(1)}" y="${(barTop + barH - blH).toFixed(1)}" width="${(bw * 0.92).toFixed(1)}" height="${blH.toFixed(1)}" fill="#10b981" fill-opacity="0.58" rx="1" />`;

      if (isNum(d.prev_limit_up_close_ret)) {
        const py = syP(d.prev_limit_up_close_ret);
        premPath += `${premPath ? " L" : "M"}${cx.toFixed(1)},${py.toFixed(1)}`;
        svg += `<circle cx="${cx.toFixed(1)}" cy="${py.toFixed(1)}" r="2.8" fill="${d.prev_limit_up_close_ret >= 0 ? "#ef4444" : "#10b981"}" stroke="#09090b" stroke-width="0.8" />`;
      }
      if (isNum(d.max_limit_up_streak)) {
        const sy = syS(d.max_limit_up_streak);
        streakPath += `${streakPath ? " L" : "M"}${cx.toFixed(1)},${sy.toFixed(1)}`;
        svg += `<circle cx="${cx.toFixed(1)}" cy="${sy.toFixed(1)}" r="2.2" fill="#e5a93c" />`;
      }
      svg += `</g>`;
      if (i === 0 || i === dates.length - 1 || i % Math.max(1, Math.floor(dates.length / 5)) === 0) {
        svg += `<text x="${cx.toFixed(1)}" y="${H - 5}" text-anchor="middle" fill="${isCur ? "#f4f4f5" : "#63636e"}" font-size="8.5" font-family="ui-monospace,monospace">${esc(d.date.slice(5))}</text>`;
      }
    });

    if (streakPath) svg += `<path d="${streakPath}" fill="none" stroke="#e5a93c" stroke-width="1.4" stroke-dasharray="3 2.5" pointer-events="none" />`;
    if (premPath) svg += `<path class="curve-path" d="${premPath}" fill="none" stroke="#f87171" stroke-width="1.9" stroke-linejoin="round" stroke-linecap="round" pointer-events="none" />`;

    host.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid meet">${svg}</svg>`;
    host.querySelectorAll("[data-sent-date]").forEach((el) => {
      el.addEventListener("click", () => {
        const dt = el.getAttribute("data-sent-date");
        if (dt && dt !== state.selectedBriefDate) loadDailyTab(dt);
      });
    });
  }

  function renderSentimentLadder(s) {
    const host = $("#sent-ladder-host");
    const isBroken = state.ladderMode === "broken";
    const list = isBroken ? (s.broken_high_stocks || []) : (s.ladder_stocks || []);
    $("#sent-ladder-meta").textContent = isBroken
      ? `断板 ${list.length} 只 · 均值 ${fmtPct(s.broken_high_streak_avg_ret, 1)}`
      : `连板 ${s.continuous_board_count} 只 · 首板 ${s.first_board_count} 只`;

    if (!list.length) {
      host.innerHTML = `<div class="empty-hint">${isBroken ? "今日无昨日高标断板记录" : "今日无 2 连板及以上标的（情绪偏弱）"}</div>`;
      return;
    }

    // Group by streak_days descending
    const groups = new Map();
    for (const st of list) {
      const k = st.streak_days || 2;
      if (!groups.has(k)) groups.set(k, []);
      groups.get(k).push(st);
    }
    const tiers = Array.from(groups.entries()).sort((a, b) => b[0] - a[0]);
    const topTier = tiers[0][0];

    const evBadge = (ev) => {
      if (ev === "news_peer" || ev === "news_direct") return `<span class="ev-dot ev-news" title="盘中/复盘快讯直接点名归属">讯</span>`;
      if (ev === "peer_resonance") return `<span class="ev-dot ev-peer" title="扣除自身后同板块同伴涨停/大涨共振">振</span>`;
      if (ev === "independent") return `<span class="ev-dot ev-ind" title="关联板块同伴无涨停共振，属独立逻辑">独</span>`;
      return "";
    };

    let campsHtml = "";
    const hasDyn = !!(s.theme_clusters && s.theme_clusters.length);
    const hasSw = !!(s.ladder_camps && s.ladder_camps.length);
    if (!isBroken && (hasDyn || hasSw)) {
      const mode = state.campMode === "sw" || !hasDyn ? "sw" : "dynamic";
      let cards = "";
      let note = "";
      if (mode === "dynamic") {
        note = "讯=快讯直证 · 振=同伴共振 · 独=独立逻辑（零重复计数，点击题材跳转复盘）";
        const allBoards = getAllBriefBoardsMap();
        cards = s.theme_clusters
          .map((c) => {
            const clickable = c.board_code && allBoards.has(`cls_concept:${c.board_code}`);
            const hiCls = c.is_independent
              ? "camp-indep"
              : c.count_3plus >= 2 || (c.count_3plus >= 1 && c.board_limit_up_count >= 4)
                ? "camp-hot"
                : "";
            const barW = Math.max(8, Math.min(100, Math.round((c.share_3plus && c.count_3plus > 0 ? c.share_3plus : c.share_2plus) * 100)));
            const tip = esc(
              `<b>${c.theme_name}</b>${c.is_independent ? "（同伴无涨停共振·独立连板汇总）" : "（动态三层归因主线）"}<br/>` +
                `连板：3板+ ${c.count_3plus}只 · 2板+ ${c.count_2plus}只 · 最高 ${c.max_streak}板<br/>` +
                (!c.is_independent
                  ? `板块全景：今日涨停 ${c.board_limit_up_count}家${isNum(c.board_heat_score) ? ` · 热度 ${c.board_heat_score.toFixed(0)}` : ""}${isNum(c.board_ret) ? ` · 涨跌 ${fmtPct(c.board_ret, 1)}` : ""}<br/>`
                  : "") +
                `3板+无异动压制 ${c.safe_high_count}只 · 一字顶板 ${c.one_word_count}只 · 连板成交 ${fmtYi(c.total_amount_yi)}<br/>` +
                `代表：${(c.top_leaders || []).join(" / ")}` +
                (clickable ? `<br/><span style="color:#fcd34d;">点击切换至「今日复盘」查看该板块</span>` : "")
            );
            const metaRight = !c.is_independent
              ? `<span class="c-sub num">停${c.board_limit_up_count}${isNum(c.board_heat_score) ? `·热${c.board_heat_score.toFixed(0)}` : ""}</span>`
              : `<span class="c-muted">无板块共振</span>`;
            return `
              <div class="camp-card ${hiCls} ${clickable ? "camp-link" : ""}" ${clickable ? `data-jump-board="cls_concept:${esc(c.board_code)}"` : ""} data-tip="${tip}">
                <div class="camp-top">
                  <span class="camp-name">${esc(c.theme_name)}</span>
                  <span class="camp-stat num">${c.count_3plus > 0 ? `3+<b>${c.count_3plus}</b>/` : ""}2+${c.count_2plus}·高${c.max_streak}板</span>
                </div>
                <div class="camp-bar-bg"><div class="camp-bar-fill" style="width:${barW}%;"></div></div>
                <div class="camp-sub">
                  <span>${esc((c.top_leaders || []).slice(0, 2).join(" · "))}</span>
                  ${metaRight}
                </div>
              </div>
            `;
          })
          .join("");
      } else {
        note = "按申万官方主营行业归类（跨界炒作题材可能偏离主营，请切回「动态题材」核对）";
        const total3p = s.ladder_camps.reduce((acc, c) => acc + (c.count_3plus || 0), 0);
        cards = s.ladder_camps
          .map((c) => {
            const pct3 = total3p > 0 && isNum(c.share_3plus) ? `${(c.share_3plus * 100).toFixed(0)}%` : null;
            const pct2 = `${((c.share_2plus || 0) * 100).toFixed(0)}%`;
            const barW = Math.max(8, Math.min(100, Math.round((total3p > 0 && c.count_3plus > 0 ? c.share_3plus : c.share_2plus) * 100)));
            const hiCls = c.count_3plus >= 2 && c.safe_high_count >= 2 ? "camp-hot" : "";
            const tip = esc(
              `<b>${c.camp_name}</b>（申万官方一级行业主营归类）<br/>` +
                `3板+：${c.count_3plus}只${pct3 ? ` (占全市场${pct3})` : ""} · 2板+：${c.count_2plus}只 (占${pct2})<br/>` +
                `最高 ${c.max_streak}板 · 3板+无异动压制 ${c.safe_high_count}只 · 一字顶板 ${c.one_word_count}只<br/>` +
                `连板总成交 ${fmtYi(c.total_amount_yi)}<br/>` +
                `代表：${(c.top_leaders || []).join(" / ")}`
            );
            return `
              <div class="camp-card ${hiCls}" data-tip="${tip}">
                <div class="camp-top">
                  <span class="camp-name">${esc(c.camp_name)}</span>
                  <span class="camp-stat num">${c.count_3plus > 0 ? `3板+<b>${c.count_3plus}</b>/` : ""}2板+${c.count_2plus} · 高${c.max_streak}板</span>
                </div>
                <div class="camp-bar-bg"><div class="camp-bar-fill" style="width:${barW}%;"></div></div>
                <div class="camp-sub">
                  <span>${esc((c.top_leaders || []).slice(0, 2).join(" · "))}</span>
                  ${c.safe_high_count > 0 ? `<span class="c-amber">无异动×${c.safe_high_count}</span>` : ""}
                </div>
              </div>
            `;
          })
          .join("");
      }
      campsHtml = `
        <div class="ladder-camps-box">
          <div class="ladder-camps-head">
            <div class="seg-track seg-compact" id="sent-camp-toggle">
              ${hasDyn ? `<button class="seg ${mode === "dynamic" ? "active" : ""}" data-cmode="dynamic">动态题材阵营</button>` : ""}
              ${hasSw ? `<button class="seg ${mode === "sw" ? "active" : ""}" data-cmode="sw">申万主营大类</button>` : ""}
            </div>
            <span class="pane-meta">${note}</span>
          </div>
          <div class="ladder-camps-grid">${cards}</div>
        </div>
      `;
    }

    host.innerHTML = campsHtml + tiers
      .map(([streak, items]) => {
        const chips = items
          .map((st) => {
            const anomWarn = st.anomaly_status === "triggered" || st.anomaly_status === "imminent";
            const anomTip = st.anomaly_status !== "safe"
              ? `<br/><span style="color:#fcd34d;">10日偏离 ${fmtPct(st.dev_10d, 1)} · 30日偏离 ${fmtPct(st.dev_30d, 1)} · 明日空间 ${fmtPct(Math.min(st.next_day_headroom_10d ?? 9, st.next_day_headroom_30d ?? 9), 1)}</span>`
              : "";
            const owGuide = !isBroken && st.is_one_word && streak >= 3
              ? `<br/><span style="color:#7dd3fc;">一字情绪风向标：重点盯次日竞价封单强度与同题材补涨带动（非直接追高买点）</span>`
              : "";
            const dynTheme = st.primary_theme || (st.concepts || [])[0] || st.sw_industry || "";
            const tip = esc(
              `<b>${st.security_name}</b> (${st.security_id}) · ${isBroken ? `昨${streak}板今断板` : `${streak}连板${st.is_one_word ? "·一字顶板" : ""}`}<br/>` +
                `今日 ${fmtPct(st.daily_ret)} · 成交 ${fmtYi(st.amount_billion_cny)}` +
                (st.sw_industry ? ` · 申万主营 ${st.sw_industry}` : "") +
                (st.primary_theme ? `<br/>当日动态归因：<b>${st.primary_theme}</b>${st.theme_evidence_detail ? ` (${st.theme_evidence_detail})` : ""}` : "") +
                (st.concepts && st.concepts.length ? `<br/>关联概念：${st.concepts.join(" · ")}` : "") +
                owGuide +
                anomTip
            );
            const sub = isBroken
              ? `<span class="num ${clsPct(st.daily_ret)}">${fmtPct(st.daily_ret, 1)}</span>`
              : `${evBadge(st.theme_evidence)}<span class="c-muted" style="font-size:10.5px;">${esc(dynTheme || fmtYi(st.amount_billion_cny))}</span>`;
            const warnDot = anomWarn ? `<span class="c-up">!</span>` : "";
            const owTag = !isBroken && st.is_one_word ? `<span class="c-amber" style="font-size:9.5px;">一字</span>` : "";
            return `<button class="ladder-chip ${anomWarn ? "anom-warn" : ""}" data-xray-sym="${esc(st.security_id)}" data-tip="${tip}">${warnDot}<b>${esc(st.security_name)}</b>${owTag} ${sub}</button>`;
          })
          .join("");
        return `
          <div class="ladder-tier">
            <span class="ladder-badge num ${!isBroken && streak === topTier ? "top" : ""}">${isBroken ? `昨${streak}板` : `${streak}板`}</span>
            <div class="ladder-chips">${chips}</div>
          </div>
        `;
      })
      .join("");

    host.querySelectorAll("#sent-camp-toggle .seg").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.campMode = btn.dataset.cmode;
        renderSentimentLadder(s);
      });
    });
    host.querySelectorAll("[data-jump-board]").forEach((card) => {
      card.addEventListener("click", () => {
        const key = card.dataset.jumpBoard;
        switchTab("daily");
        selectBoard(key);
      });
    });
    host.querySelectorAll("[data-xray-sym]").forEach((btn) => {
      btn.addEventListener("click", () => openStockXray(btn.dataset.xraySym));
    });
  }

  function renderSentimentAnomaly(s) {
    const host = $("#sent-anomaly-table");
    const items = s.anomaly_watch || [];
    const redCnt = items.filter((x) => x.anomaly.status === "triggered" || x.anomaly.status === "imminent").length;
    $("#sent-anomaly-meta").textContent = `${redCnt} 只临近/触线 · 共 ${items.length} 只监控`;

    if (!items.length) {
      host.innerHTML = `<div class="empty-hint">全市场暂无临近 10日(+100%) / 30日(+200%) 严重异动红线的标的</div>`;
      return;
    }

    const rows = items
      .map((it) => {
        const a = it.anomaly;
        const stCls = a.status === "triggered" ? "tag-up" : a.status === "imminent" ? "tag-amber" : "tag-muted";
        const hr = a.next_day_min_headroom;
        const hrCls = !isNum(hr) ? "c-muted" : hr <= 0.11 ? "c-up" : hr <= 0.22 ? "c-amber" : "c-sub";
        const tip = esc(
          `<b>${it.security_name}</b> (${it.security_id}) · 基准 ${a.benchmark_code}${a.benchmark_approx ? " (近似)" : " (官方)"}<br/>` +
            `10日偏离 ${fmtPct(a.dev_10d, 1)}（明日空间 ${fmtPct(a.next_day_headroom_10d, 1)}）<br/>` +
            `30日偏离 ${fmtPct(a.dev_30d, 1)}（明日空间 ${fmtPct(a.next_day_headroom_30d, 1)}）`
        );
        return `
          <tr data-tip="${tip}">
            <td>
              <div class="stock-cell">
                <span class="stock-name stock-xray-link" data-xray-sym="${esc(it.security_id)}">${esc(it.security_name)}</span>
                ${it.streak_days >= 2 ? `<span class="tag tag-up">${it.streak_days}板</span>` : ""}
                <span class="tag ${stCls}">${esc(a.status_label)}</span>
              </div>
            </td>
            <td class="tr num ${a.dev_10d >= 0.9 ? "c-up" : "c-sub"}">${fmtPct(a.dev_10d, 1)}</td>
            <td class="tr num ${a.dev_30d >= 1.8 ? "c-up" : "c-sub"}">${fmtPct(a.dev_30d, 1)}</td>
            <td class="tr num ${hrCls}" style="font-weight:700;">${isNum(hr) ? (hr <= 0 ? "已超线" : fmtPct(hr, 1)) : "—"}</td>
            <td class="c-muted" style="font-size:11px;max-width:96px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(it.primary_theme || (it.concepts || [])[0] || fmtYi(it.amount_billion_cny))}</td>
          </tr>
        `;
      })
      .join("");

    host.innerHTML = `
      <table class="data-table">
        <thead>
          <tr>
            <th>标的 · 异动状态</th>
            <th class="tr">10日偏离</th>
            <th class="tr">30日偏离</th>
            <th class="tr" title="按明日滚动窗口计算的距红线剩余安全涨幅">明日空间</th>
            <th>概念</th>
          </tr>
        </thead>
        <tbody>${rows}</tbody>
      </table>
    `;
    host.querySelectorAll("[data-xray-sym]").forEach((el) => {
      el.addEventListener("click", () => openStockXray(el.dataset.xraySym));
    });
  }

  function renderSentimentBigLoss(s) {
    const host = $("#sent-bigloss-table");
    const items = s.big_loss_stocks || [];
    $("#sent-bigloss-meta").textContent = `全市场大面 ${s.big_loss_count} 家 · 炸板 ${s.broken_limit_up_count} 家`;

    if (!items.length) {
      host.innerHTML = `<div class="empty-hint">今日无显著日内大面/炸板回落标的</div>`;
      return;
    }

    const rows = items
      .map((it) => `
        <tr>
          <td>
            <div class="stock-cell">
              <span class="stock-name stock-xray-link" data-xray-sym="${esc(it.security_id)}">${esc(it.security_name)}</span>
              ${it.touched_limit_up ? `<span class="tag tag-down">炸板</span>` : ""}
              <span class="stock-code num">${esc(it.security_id.slice(0, 6))}</span>
            </div>
          </td>
          <td class="tr num c-down" style="font-weight:700;">${fmtPct(it.intraday_drawdown, 1)}</td>
          <td class="tr num ${clsPct(it.daily_ret)}">${fmtPct(it.daily_ret, 1)}</td>
          <td class="tr num c-muted">${fmtYi(it.amount_billion_cny)}</td>
          <td class="c-muted" style="font-size:11px;max-width:96px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(it.primary_theme || (it.concepts || [])[0] || "—")}</td>
        </tr>
      `)
      .join("");

    host.innerHTML = `
      <table class="data-table">
        <thead>
          <tr>
            <th>标的</th>
            <th class="tr">最高回落</th>
            <th class="tr">收盘涨跌</th>
            <th class="tr">成交额</th>
            <th>所属概念</th>
          </tr>
        </thead>
        <tbody>${rows}</tbody>
      </table>
    `;
    host.querySelectorAll("[data-xray-sym]").forEach((el) => {
      el.addEventListener("click", () => openStockXray(el.dataset.xraySym));
    });
  }

  // ==================== TAB 3: 主线轮动 (Live Multi-Day Heat Matrix & Lifecycle) ====================
  async function loadRotationTab() {
    state.rotationLoaded = true;
    const host = $("#rotation-matrix-host");
    host.innerHTML = `<div class="empty-hint">加载近 ${state.rotationDays} 日主线轮动矩阵...</div>`;
    try {
      const data = await apiJson(`/api/v2/daily-brief/rotation?days=${state.rotationDays}`);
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
      renderRotationMatrix();
      renderRotationDetail();
      if (state.activeTab === "sentiment") renderSentimentCycleSvg(dates);
    } catch (err) {
      host.innerHTML = `<div class="empty-hint">加载主线轮动失败: ${esc(err.message)}</div>`;
    }
  }

  function heatCellClass(score) {
    if (!isNum(score)) return "";
    if (score >= 85) return "filled lvl-4";
    if (score >= 75) return "filled lvl-3";
    if (score >= 60) return "filled lvl-2";
    return "filled lvl-1";
  }

  function renderRotationMatrix() {
    const data = state.rotationData;
    const host = $("#rotation-matrix-host");
    if (!data || !data.dates || !data.boards) return;

    const dates = data.dates;
    const boards = data.boards;
    const thCols = dates
      .map((d) => {
        const tip = esc(
          `<b>${d.date}</b><br/>涨 ${d.up_count} / 跌 ${d.down_count} · 涨停 ${d.limit_up_count}<br/>` +
            `全A等权 ${fmtPct(d.equal_weight_ret)} · 成交 ${fmtYi(d.total_amount_billion_cny)}<br/>主线#1: ${d.top_concept || "—"}`
        );
        const cls = isNum(d.equal_weight_ret) ? (d.equal_weight_ret >= 0.01 ? "c-up" : d.equal_weight_ret <= -0.01 ? "c-down" : "") : "";
        return `<th class="num ${cls}" data-tip="${tip}">${esc(d.date.slice(5))}</th>`;
      })
      .join("");

    const bodyRows = boards
      .map((b) => {
        const active = b.board_code === state.selectedRotationCode ? "active" : "";
        const tds = b.cells
          .map((cell, di) => {
            const dt = dates[di].date;
            if (!cell) {
              return `<td class="rot-cell" data-rot-code="${esc(b.board_code)}" data-rot-date="${esc(dt)}"></td>`;
            }
            const ldr = (cell.leaders || []).map((l) => `${l.security_name}(${fmtPct(l.daily_ret, 1)})`).join(" / ");
            const isTrap = cell.trap_verdict === "trap_warning";
            const trapLine = isTrap ? `<br/><span style="color:#fcd34d;">⚠ ${cell.trap_label || "脉冲证伪·防一日游"}</span>` : "";
            const tip = esc(
              `<b>${b.board_name}</b> · ${dt} (#${cell.rank})<br/>` +
                `主线热度 <b>${cell.heat_score.toFixed(1)}</b> · 资金偏离 ${fmtPct(cell.weighted_excess_ret)}<br/>` +
                `等权 ${fmtPct(cell.board_ret)} · 成交 ${fmtYi(cell.amount_billion_cny)}${isNum(cell.amount_ratio_20d) ? ` (${cell.amount_ratio_20d.toFixed(1)}x)` : ""} · 停${cell.limit_up_count}` +
                (ldr ? `<br/>核心: ${ldr}` : "") +
                trapLine +
                `<br/><span style="color:#a1a1aa;">双击或点击右侧跳转该日复盘</span>`
            );
            return `<td class="rot-cell num ${heatCellClass(cell.heat_score)} ${isTrap ? "has-trap" : ""}" data-rot-code="${esc(b.board_code)}" data-rot-date="${esc(dt)}" data-tip="${tip}">${Math.round(cell.heat_score)}</td>`;
          })
          .join("");
        const churnTag = isNum(b.one_day_trip_rate) && b.one_day_trip_rate >= 0.65 && b.active_days >= 2
          ? `<span class="c-amber" style="margin-left:3px;font-size:10px;" data-tip="${esc(`一日游率 ${(b.one_day_trip_rate * 100).toFixed(0)}%（上榜次日掉榜 ${b.one_day_trip_count}次，属高频电风扇脉冲）`)}">电风扇</span>`
          : "";
        return `
          <tr class="rot-row ${active}" data-rot-row="${esc(b.board_code)}">
            <td class="rot-td-name">
              <span class="rot-bname">${esc(b.board_name)}</span>
              <span class="rot-bstat num">${b.active_days}天</span>${churnTag}
            </td>
            ${tds}
          </tr>
        `;
      })
      .join("");

    host.innerHTML = `
      <table class="rot-table">
        <thead>
          <tr>
            <th class="rot-th-name">主线概念 / 上榜天数</th>
            ${thCols}
          </tr>
        </thead>
        <tbody>${bodyRows}</tbody>
      </table>
    `;

    host.querySelectorAll(".rot-row").forEach((tr) => {
      tr.addEventListener("click", () => {
        state.selectedRotationCode = tr.dataset.rotRow;
        host.querySelectorAll(".rot-row").forEach((r) => r.classList.toggle("active", r === tr));
        renderRotationDetail();
      });
    });
    host.querySelectorAll(".rot-cell.filled").forEach((td) => {
      td.addEventListener("dblclick", (e) => {
        e.stopPropagation();
        jumpToDailyBoard(td.dataset.rotDate, td.dataset.rotCode);
      });
    });
  }

  function renderRotationDetail() {
    const data = state.rotationData;
    if (!data) return;
    const board = (data.boards || []).find((b) => b.board_code === state.selectedRotationCode) || (data.boards || [])[0];
    if (!board) return;
    const dates = data.dates || [];

    const tripTag = isNum(board.one_day_trip_rate)
      ? `<span class="tag ${board.one_day_trip_rate >= 0.65 ? "tag-down" : "tag-muted"}" data-tip="统计上榜次日立刻掉出前25名的比例">一日游率 ${(board.one_day_trip_rate * 100).toFixed(0)}%</span>`
      : "";
    $("#rot-detail-head").innerHTML = `
      <span class="pane-title">${esc(board.board_name)}</span>
      <span class="tag tag-up">上榜 ${board.active_days}/${dates.length} 天</span>
      <span class="tag tag-amber">前十 ${board.top10_days} 天 · 峰值 ${board.peak_heat.toFixed(1)}</span>
      ${tripTag}
    `;
    const latestActiveIdx = board.cells.reduce((acc, c, i) => (c ? i : acc), -1);
    const jumpDate = latestActiveIdx >= 0 ? dates[latestActiveIdx].date : (dates[dates.length - 1] && dates[dates.length - 1].date) || "";
    const jumpBtn = $("#btn-rot-jump-daily");
    if (jumpBtn) {
      jumpBtn.textContent = jumpDate ? `去 ${jumpDate.slice(5)} 复盘 →` : "去复盘 →";
      jumpBtn.onclick = () => jumpToDailyBoard(jumpDate, board.board_code);
    }

    $("#rot-detail-meta").textContent = `均热 ${board.avg_heat.toFixed(1)} · 前三 ${board.top3_days} 天`;
    renderRotationLifecycleSvg(dates, board);

    // Daily leader relay table (newest first)
    const rows = [];
    for (let i = dates.length - 1; i >= 0; i--) {
      const c = board.cells[i];
      if (!c) continue;
      const dt = dates[i].date;
      const chips = (c.leaders || [])
        .map((l) => {
          const lim = l.is_limit_up ? "★" : "";
          return `<button class="leader-chip-btn" data-xray-sym="${esc(l.security_id)}" title="透视 ${esc(l.security_name)}：当日${fmtPct(l.daily_ret, 1)} / 5日${fmtPct(l.ret_5d, 1)} / 额${fmtYi(l.amount_billion_cny)}">${lim}${esc(l.security_name)} <span class="num ${clsPct(l.ret_5d)}">${fmtPct(l.ret_5d, 0)}</span></button>`;
        })
        .join("");
      rows.push(`
        <tr>
          <td class="num"><span class="stock-xray-link" data-jump-date="${esc(dt)}" data-jump-code="${esc(board.board_code)}" title="跳转到该日复盘">${esc(dt.slice(5))}</span></td>
          <td class="tr num"><b class="${c.heat_score >= 80 ? "c-up" : "c-amber"}">${c.heat_score.toFixed(1)}</b> <small class="c-muted">#${c.rank}</small></td>
          <td class="tr num ${clsPct(c.weighted_excess_ret)}">${fmtPct(c.weighted_excess_ret, 1)}</td>
          <td class="tr num c-muted">${isNum(c.amount_ratio_20d) ? `${c.amount_ratio_20d.toFixed(1)}x` : "—"}</td>
          <td class="tr num ${c.limit_up_count > 0 ? "c-up" : "c-muted"}">${c.limit_up_count}</td>
          <td>${chips || "—"}</td>
        </tr>
      `);
    }

    const tbl = $("#rot-relay-table");
    tbl.innerHTML = rows.length
      ? `
        <table class="data-table">
          <thead>
            <tr>
              <th>日期</th>
              <th class="tr">热度·名次</th>
              <th class="tr">资金偏离</th>
              <th class="tr">量比</th>
              <th class="tr">停</th>
              <th>核心龙头接力 (5日涨跌)</th>
            </tr>
          </thead>
          <tbody>${rows.join("")}</tbody>
        </table>
      `
      : `<div class="empty-hint">该时间窗内无上榜记录</div>`;

    tbl.querySelectorAll("[data-xray-sym]").forEach((btn) => {
      btn.addEventListener("click", () => openStockXray(btn.dataset.xraySym));
    });
    tbl.querySelectorAll("[data-jump-date]").forEach((el) => {
      el.addEventListener("click", () => jumpToDailyBoard(el.dataset.jumpDate, el.dataset.jumpCode));
    });
  }

  function renderRotationLifecycleSvg(dates, board) {
    const host = $("#rot-lifecycle-chart");
    if (!dates.length) {
      host.innerHTML = `<div class="empty-hint">暂无轨迹数据</div>`;
      return;
    }
    const W = 520;
    const H = 205;
    const m = { l: 34, r: 36, t: 18, b: 20 };
    const pw = W - m.l - m.r;
    const ph = 112;
    const volTop = m.t + ph + 14;
    const volH = H - volTop - m.b;
    const step = pw / Math.max(1, dates.length);
    const bw = Math.max(5, Math.min(14, step * 0.54));

    const maxAmt = Math.max(100, ...board.cells.map((c) => (c ? c.amount_billion_cny || 0 : 0)));
    const syHeat = (v) => m.t + ((100 - Math.max(0, Math.min(100, v))) / 100) * ph;

    let svg = `
      <text x="${m.l}" y="11" fill="#a1a1aa" font-size="9.5" font-weight="600">${esc(board.board_name)} · 主线热度 (0-100) & 成交额生命周期</text>
      <text x="${W - m.r}" y="11" text-anchor="end" fill="#e5a93c" font-size="9">柱: 成交额</text>
    `;
    [100, 75, 50, 25].forEach((v) => {
      const py = syHeat(v);
      svg += `<line x1="${m.l}" y1="${py.toFixed(1)}" x2="${m.l + pw}" y2="${py.toFixed(1)}" stroke="rgba(255,255,255,0.06)" />`;
      svg += `<text x="${m.l - 4}" y="${(py + 3).toFixed(1)}" text-anchor="end" fill="#52525b" font-size="8.5" font-family="ui-monospace,monospace">${v}</text>`;
    });

    let linePath = "";
    board.cells.forEach((c, i) => {
      const cx = m.l + i * step + step / 2;
      const dt = dates[i].date;
      if (i === 0 || i === dates.length - 1 || i % Math.max(1, Math.floor(dates.length / 5)) === 0) {
        svg += `<text x="${cx.toFixed(1)}" y="${H - 5}" text-anchor="middle" fill="#63636e" font-size="8.5" font-family="ui-monospace,monospace">${esc(dt.slice(5))}</text>`;
      }
      if (!c) {
        svg += `<circle cx="${cx.toFixed(1)}" cy="${syHeat(0).toFixed(1)}" r="1.5" fill="#27272a" />`;
        return;
      }
      const cy = syHeat(c.heat_score);
      linePath += `${linePath ? " L" : "M"}${cx.toFixed(1)},${cy.toFixed(1)}`;
      const vh = Math.max(2, (c.amount_billion_cny / maxAmt) * volH);
      const fill = c.heat_score >= 85 ? "#dc2626" : c.heat_score >= 75 ? "#ef4444" : "#e5a93c";
      const tip = esc(
        `<b>${board.board_name}</b> · ${dt}<br/>热度 ${c.heat_score.toFixed(1)} (#${c.rank}) · 偏离 ${fmtPct(c.weighted_excess_ret)}<br/>成交 ${fmtYi(c.amount_billion_cny)} · 量比 ${isNum(c.amount_ratio_20d) ? `${c.amount_ratio_20d.toFixed(1)}x` : "—"} · 停${c.limit_up_count}`
      );
      svg += `<rect x="${(cx - bw / 2).toFixed(1)}" y="${(volTop + volH - vh).toFixed(1)}" width="${bw.toFixed(1)}" height="${vh.toFixed(1)}" fill="${fill}" fill-opacity="0.55" rx="1.5" data-tip="${tip}" />`;
      svg += `<circle cx="${cx.toFixed(1)}" cy="${cy.toFixed(1)}" r="3.4" fill="${fill}" stroke="#09090b" stroke-width="1" data-tip="${tip}" />`;
    });

    if (linePath) {
      svg += `<path class="curve-path" d="${linePath}" fill="none" stroke="#f87171" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" pointer-events="none" />`;
    }
    host.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid meet">${svg}</svg>`;
  }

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
  async function runXraySearch(q) {
    const drop = $("#xray-search-dropdown");
    const trimmed = (q || "").trim();
    if (!trimmed) {
      drop.classList.add("hidden");
      drop.innerHTML = "";
      return;
    }
    try {
      const res = await apiJson(`/api/v2/stocks/search?q=${encodeURIComponent(trimmed)}&limit=12`);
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
    } catch (_) {
      drop.classList.add("hidden");
    }
  }

  async function loadStockXray(symbol) {
    if (!symbol) return;
    state.xraySymbol = symbol;
    state.xrayLoaded = true;
    renderXrayQuickChips();
    $("#xray-kline-chart").innerHTML = `<div class="empty-hint">加载 ${esc(symbol)} 行情、概念与财联社新闻...</div>`;
    try {
      const data = await apiJson(
        `/api/v2/stocks/${encodeURIComponent(symbol)}/xray?days=${state.xrayDays}`
      );
      state.xrayData = data;
      renderXrayView();
    } catch (err) {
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
    $("#xray-stock-title").innerHTML = `
      <span class="pane-title" style="font-size:14.5px;">${esc(d.security_name)}</span>
      <span class="pane-meta num">${esc(d.security_id)}</span>
      ${streakTag}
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

  // ==================== Event Bindings ====================
  $("#brief-date-select").addEventListener("change", (e) => {
    state.selectedBoardKey = "";
    loadDailyTab(e.target.value);
  });

  $("#btn-refresh").addEventListener("click", () => {
    if (state.activeTab === "daily" || state.activeTab === "sentiment") {
      loadDailyTab(state.selectedBriefDate);
      if (state.activeTab === "sentiment") loadRotationTab();
    } else if (state.activeTab === "rotation") loadRotationTab();
    else if (state.activeTab === "xray") loadStockXray(state.xraySymbol);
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
      $$("#rotation-days-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
      loadRotationTab();
    });
  });

  $$("#xray-days-tabs .seg").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.xrayDays = Number(btn.dataset.days) || 60;
      $$("#xray-days-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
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

  $("#btn-open-md").addEventListener("click", async () => {
    try {
      const q = state.selectedBriefDate ? `?date=${encodeURIComponent(state.selectedBriefDate)}` : "";
      const md = await apiText(`/api/v2/daily-brief/markdown${q}`);
      openModal(`每日盘后复盘简报 · ${state.selectedBriefDate || "最新"}`, md);
    } catch (err) {
      openModal("简报加载失败", err.message);
    }
  });

  $$("#rank-mode-tabs .seg").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.rankMode = btn.dataset.mode;
      $$("#rank-mode-tabs .seg").forEach((b) => b.classList.toggle("active", b === btn));
      const list = getBoardsForMode(state.rankMode);
      state.selectedBoardKey = list.length ? boardKey(list[0]) : "";
      renderConceptScatter();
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
      const board = getAllBriefBoardsMap().get(state.selectedBoardKey);
      if (board) renderBoardStockTable(board);
    });
  });

  // ==================== Boot ====================
  requestAnimationFrame(() => updateNavSlider(true));
  loadDailyTab();
})();
