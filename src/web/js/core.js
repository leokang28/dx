// Core state, formatters, API helpers, tooltip, modal controls, and tab router.
// ==================== Global State ====================
const state = {
  activeTab: "daily", // daily | rotation | xray
  briefDates: [],
  selectedBriefDate: "",
  brief: null,
  rankMode: "hot", // hot | strong | evening | weak | silent | sw
  overviewVisualMode: "trend", // trend | market | scatter
  overviewTimeline: null, // cached PIT 15d rotation payload for Tab 1 trend charts
  overviewTimelineDate: "",
  overviewTimelineLoading: false,
  selectedBoardKey: "", // `${track}:${board_code}`
  newsPhase: "all", // all | evening | daytime
  stockSort: "echelon", // echelon | ret | ret5d | amt | rel | low

  // Tab 2: Market Sentiment Cycle & Anomaly Radar
  ladderMode: "ladder", // ladder | broken
  campMode: "dynamic", // dynamic | sw

  // Tab 3: Multi-Day Mainline Rotation
  rotationLoaded: false,
  rotationDays: 25,
  rotationData: null,
  selectedRotationCode: "",

  // Tab 4: Live Stock X-Ray
  xrayLoaded: false,
  xrayDays: 60,
  xraySymbol: "",
  xrayData: null,
  xrayNewsFilter: "direct", // direct | all

  // Tab 5: Rolling Signal Post-Hoc Scorecard (P1-5)
  scorecardLoaded: false,
  scorecardDays: 1000,
  scorecardRegime: "all", // all | attack | thermometer | defense
  scorecardData: null,
  scorecardGroup: "carrier", // carrier | mainline | evening
  selectedScorecardKey: "",
  scorecardVerdictFilter: "all", // all | 兑现 | 证伪

  // Tab 6: Trading Charter v1.0 Ledger Audit (stateless in-memory)
  auditFilename: "",
  auditLedgerText: "",
  auditStage: 1,
  auditSince: "",
  auditCapitalWan: "",
  auditData: null,
  auditDimTab: "compliance", // compliance | violations | time | style
  auditTradeFilter: "all", // all | violated | severe | compliant
  auditTradeSort: "loss", // loss | date | profit

  // System capabilities & active policy (RFC-0006 & RFC-0007)
  systemCapabilities: null,
  systemPolicy: null,
};

async function loadSystemStatusAndPolicy() {
  try {
    const [caps, pol] = await Promise.all([
      apiJson("/api/v2/system/capabilities").catch(() => null),
      apiJson("/api/v2/system/policy").catch(() => null),
    ]);
    if (pol) state.systemPolicy = pol;
    if (caps) {
      state.systemCapabilities = caps;
      renderSystemCapabilitiesPill(caps);
    }
  } catch (_) {
    // non-fatal topbar status hint
  }
}

function renderSystemCapabilitiesPill(caps) {
  const el = $("#system-cap-pill");
  if (!el || !caps || !Array.isArray(caps.capabilities)) return;
  const s = caps.summary || {};
  const tone = s.degraded > 0 ? "cap-warn" : s.fallback > 0 ? "cap-fb" : "cap-ok";
  const statusIcon = (st) => (st === "usable" ? "●" : st === "fallback" ? "◐" : st === "degraded" ? "▲" : "○");
  const tipLines = caps.capabilities.map(
    (c) => `${statusIcon(c.status)} <b>${esc(c.label)}</b> [${esc(c.status)}]${c.reason ? ` · ${esc(c.reason)}` : ""}${c.freshness ? ` (${esc(c.freshness)})` : ""}`
  );
  const tip = esc(`<b>能力矩阵 · Profile ${caps.deploy_profile}</b><br/>` + tipLines.join("<br/>"));
  el.className = `cap-pill num ${tone}`;
  el.setAttribute("data-tip", tip);
  el.textContent = `${caps.deploy_profile} ${s.usable || 0}/${caps.capabilities.length}${s.degraded ? ` · 降${s.degraded}` : ""}`;
}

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

function sealQualityLabel(q) {
  const map = {
    one_word: "一字顶板",
    early_iron: "早盘硬封",
    mid_steady: "盘中稳封",
    re_sealed_divergence: "分歧回封",
    late_raid: "尾盘偷袭",
  };
  return map[q] || q || "";
}

function authorityTierBadge(tier) {
  const map = {
    T1: ["T1顶层", "tag-up", "顶层重磅会议/国家长期规划直发（权重5.0）"],
    T2: ["T2部委", "tag-amber", "核心部委政策/国标/央媒专题（权重3.0）"],
    T3: ["T3硬事实", "tag-ivory", "一手大单/并购/巨头实质进展（权重1.8）"],
    Digest: ["拼盘", "tag-muted", "多条汇总/收评/盘前一览拼盘基线（权重0.2）"],
  };
  const spec = map[tier];
  if (!spec) return "";
  return `<span class="tag ${spec[1]}" data-tip="${esc(spec[2])}">${spec[0]}</span>`;
}

function noticeFlagBadge(flag) {
  const map = {
    clarification: ["澄清", "tag-muted", "澄清/非主营/风险提示公告（保留0.5关注基线，结合情绪周期判断妖股认证或兑现）"],
    regulatory_risk: ["监管/减持", "tag-down", "减持/问询/立案/停牌核查类监管提示"],
    external_headwind: ["外部压制", "tag-down", "海外限制/双反调查/下调目标价等外部压制"],
  };
  const spec = map[flag];
  if (!spec) return "";
  return `<span class="tag ${spec[1]}" data-tip="${esc(spec[2])}">${spec[0]}</span>`;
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
      const errObj = j && j.error;
      detail = (j && j.message)
        || (typeof errObj === "string" ? errObj : (errObj && (errObj.message || errObj.code)))
        || detail;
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

const SAFE_TIP_TAGS = new Set(["B", "STRONG", "I", "EM", "BR", "SMALL", "CODE", "SPAN", "DIV"]);
const SAFE_TIP_STYLE_RE = /^(color|font-size|font-weight|margin|margin-top|margin-bottom|margin-left|margin-right|opacity)\s*:\s*[#a-zA-Z0-9 .()%+-]+$/;

function sanitizeTooltipFragment(rawHtml) {
  const tpl = document.createElement("template");
  tpl.innerHTML = String(rawHtml ?? "");
  const out = document.createDocumentFragment();

  const walk = (srcNode, dstParent) => {
    for (const node of srcNode.childNodes) {
      if (node.nodeType === Node.TEXT_NODE) {
        dstParent.appendChild(document.createTextNode(node.nodeValue || ""));
      } else if (node.nodeType === Node.ELEMENT_NODE) {
        const tag = node.tagName.toUpperCase();
        if (tag === "SCRIPT" || tag === "STYLE" || tag === "IFRAME" || tag === "SVG" || tag === "OBJECT") {
          continue;
        }
        if (!SAFE_TIP_TAGS.has(tag)) {
          dstParent.appendChild(document.createTextNode(node.textContent || ""));
          continue;
        }
        const cleanEl = document.createElement(tag.toLowerCase());
        const cls = node.getAttribute("class");
        if (cls && /^[a-zA-Z0-9 _-]+$/.test(cls)) cleanEl.setAttribute("class", cls);
        const styleAttr = node.getAttribute("style");
        if (styleAttr) {
          const safeDecls = styleAttr
            .split(";")
            .map((d) => d.trim())
            .filter((d) => d && SAFE_TIP_STYLE_RE.test(d));
          if (safeDecls.length) cleanEl.setAttribute("style", safeDecls.join("; "));
        }
        walk(node, cleanEl);
        dstParent.appendChild(cleanEl);
      }
    }
  };
  walk(tpl.content, out);
  return out;
}

function showTooltip(evt, html) {
  if (!html) return;
  tooltipEl.replaceChildren(sanitizeTooltipFragment(html));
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
  if (typeof abortSimilarNewsRequest === "function") abortSimilarNewsRequest();
  $("#modal-backdrop").classList.add("hidden");
}

function closeWatchlistModal() {
  const el = $("#watchlist-backdrop");
  if (el) el.classList.add("hidden");
}

$("#btn-modal-close").addEventListener("click", closeModal);
$("#modal-backdrop").addEventListener("click", (e) => {
  if (e.target === $("#modal-backdrop")) closeModal();
});
const wlCloseBtn = $("#btn-wl-close");
if (wlCloseBtn) wlCloseBtn.addEventListener("click", closeWatchlistModal);
const wlBackdrop = $("#watchlist-backdrop");
if (wlBackdrop) {
  wlBackdrop.addEventListener("click", (e) => {
    if (e.target === wlBackdrop) closeWatchlistModal();
  });
}
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    closeModal();
    closeWatchlistModal();
  }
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
  } else if (tab === "scorecard") {
    if (!state.scorecardLoaded) loadScorecardTab();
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
  const wasLoaded = state.xrayLoaded;
  if (symbol) state.xraySymbol = symbol;
  switchTab("xray");
  if (symbol && wasLoaded) {
    loadStockXray(symbol);
  }
}

$$("#main-tabs .nav-tab").forEach((btn) => {
  btn.addEventListener("click", () => switchTab(btn.dataset.tab));
});

