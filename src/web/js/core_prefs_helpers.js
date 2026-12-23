// ==================== Wave 3 Track D: URL Hash Sync & Non-Sensitive LocalStorage (RFC-0012 §5) ====================
const UI_PREFS_STORAGE_KEY = "dx.ui.v1";
const VALID_TABS = new Set(["daily", "sentiment", "rotation", "xray", "scorecard", "audit"]);
const CUSTOM_COL_NUMERIC_FIELDS = Object.freeze([
  "daily_ret",
  "excess_ret",
  "ret_3d",
  "ret_5d",
  "amount_billion_cny",
  "amount_ratio_20d",
  "amount_vs_prev",
  "turnover_pct",
  "float_cap_yi",
  "streak_days",
  "open_board_count",
  "news_relevance_score",
]);
const CUSTOM_COL_TEMPLATE_KEYS = Object.freeze([
  "security_id",
  "security_name",
  "role_tag",
  "streak_days",
  "first_seal_time",
  "last_seal_time",
  "open_board_count",
  "turnover_health",
  "primary_theme",
  "anomaly_status",
  "seal_quality",
]);
const MAX_CUSTOM_COLUMNS = 4;
let _suppressHashSync = false;

function sanitizeCustomColumns(raw) {
  if (!Array.isArray(raw)) return [];
  const out = [];
  const validFields = new Set(CUSTOM_COL_NUMERIC_FIELDS);
  for (const item of raw) {
    if (out.length >= MAX_CUSTOM_COLUMNS) break;
    if (!item || typeof item !== "object") continue;
    const title = String(item.title || "").trim().slice(0, 12);
    const mode = item.mode === "template" ? "template" : "expr";
    if (!title) continue;
    if (mode === "expr") {
      const field = validFields.has(item.field) ? item.field : "daily_ret";
      const expr = String(item.expr || "").trim().slice(0, DISPLAY_EXPR_MAX_LEN);
      if (!expr || evalDisplayExpr(expr, 1) === null) continue;
      const template = String(item.template || "{n}").trim().slice(0, 48) || "{n}";
      const colorMode = ["sign", "invert", "neutral"].includes(item.colorMode) ? item.colorMode : "neutral";
      out.push({
        id: String(item.id || `cc_${out.length + 1}`).slice(0, 32),
        title,
        mode,
        field,
        expr,
        template,
        colorMode,
      });
    } else {
      const template = String(item.template || "").trim().slice(0, 48);
      if (!template) continue;
      out.push({
        id: String(item.id || `cc_${out.length + 1}`).slice(0, 32),
        title,
        mode,
        field: "",
        expr: "",
        template,
        colorMode: "neutral",
      });
    }
  }
  return out;
}

function loadUiPrefs() {
  try {
    if (typeof localStorage === "undefined") return;
    const raw = localStorage.getItem(UI_PREFS_STORAGE_KEY);
    if (!raw) return;
    const prefs = JSON.parse(raw);
    if (!prefs || typeof prefs !== "object") return;
    if (typeof prefs.rankMode === "string") state.rankMode = prefs.rankMode;
    if (typeof prefs.stockSort === "string") state.stockSort = prefs.stockSort;
    if (typeof prefs.overviewVisualMode === "string") state.overviewVisualMode = prefs.overviewVisualMode;
    if (typeof prefs.rotationDays === "number" && Number.isFinite(prefs.rotationDays)) state.rotationDays = prefs.rotationDays;
    if (typeof prefs.xrayDays === "number" && Number.isFinite(prefs.xrayDays)) state.xrayDays = prefs.xrayDays;
    if (typeof prefs.scorecardDays === "number" && Number.isFinite(prefs.scorecardDays)) state.scorecardDays = prefs.scorecardDays;
    if (typeof prefs.scorecardGroup === "string") state.scorecardGroup = prefs.scorecardGroup;
    if (typeof prefs.scorecardRegime === "string") state.scorecardRegime = prefs.scorecardRegime;
    if (Array.isArray(prefs.customColumns)) state.customColumns = sanitizeCustomColumns(prefs.customColumns);
  } catch (_) {
    // Graceful fallback when localStorage is unavailable or corrupted.
  }
}

function saveUiPrefs() {
  try {
    if (typeof localStorage === "undefined") return;
    // Privacy redline (RFC-0012 §5.3): STRICTLY persist non-sensitive UI view preferences ONLY;
    // NEVER store auditLedgerText, auditFilename, auditCapitalWan, or auditData!
    const payload = {
      v: 1,
      rankMode: state.rankMode,
      stockSort: state.stockSort,
      overviewVisualMode: state.overviewVisualMode,
      rotationDays: state.rotationDays,
      xrayDays: state.xrayDays,
      scorecardDays: state.scorecardDays,
      scorecardGroup: state.scorecardGroup,
      scorecardRegime: state.scorecardRegime,
      customColumns: sanitizeCustomColumns(state.customColumns),
    };
    localStorage.setItem(UI_PREFS_STORAGE_KEY, JSON.stringify(payload));
  } catch (_) {
    // Ignore quota/private-mode errors.
  }
}

function parseUrlHash(hashStr) {
  const raw = String(hashStr ?? (typeof location !== "undefined" ? location.hash : "")).replace(/^#/, "");
  if (!raw) return {};
  const params = new URLSearchParams(raw);
  const out = {};
  const tab = params.get("tab");
  if (tab && VALID_TABS.has(tab)) out.tab = tab;
  const date = params.get("date");
  if (date && /^\d{4}-\d{2}-\d{2}$/.test(date)) out.date = date;
  const board = params.get("board");
  if (board && /^[a-z0-9_.:-]{2,64}$/i.test(board)) out.board = board;
  const symbol = params.get("symbol");
  if (symbol && /^[0-9A-Za-z.]{4,16}$/.test(symbol)) out.symbol = symbol;
  return out;
}

function syncUrlHash() {
  if (_suppressHashSync || typeof history === "undefined" || typeof location === "undefined") return;
  const params = new URLSearchParams();
  if (state.activeTab && VALID_TABS.has(state.activeTab)) params.set("tab", state.activeTab);
  if (state.selectedBriefDate) params.set("date", state.selectedBriefDate);
  if (state.activeTab === "daily" && state.selectedBoardKey) params.set("board", state.selectedBoardKey);
  if (state.activeTab === "xray" && state.xraySymbol) params.set("symbol", state.xraySymbol);
  const nextHash = `#${params.toString()}`;
  if (location.hash !== nextHash) {
    try {
      history.replaceState(null, "", nextHash);
    } catch (_) {
      // ignore sandboxed history errors
    }
  }
}

function applyUiPrefsToControls() {
  $$("#rank-mode-tabs .seg").forEach((b) => b.classList.toggle("active", b.dataset.mode === state.rankMode));
  $$("#stock-sort-tabs .seg").forEach((b) => b.classList.toggle("active", b.dataset.sort === state.stockSort));
  $$("#overview-chart-tabs .seg").forEach((b) => b.classList.toggle("active", b.dataset.vmode === state.overviewVisualMode));
  $$("#rotation-days-tabs .seg").forEach((b) => b.classList.toggle("active", Number(b.dataset.days) === state.rotationDays));
  $$("#xray-days-tabs .seg").forEach((b) => b.classList.toggle("active", Number(b.dataset.days) === state.xrayDays));
  $$("#scorecard-days-tabs .seg").forEach((b) => b.classList.toggle("active", Number(b.dataset.days) === state.scorecardDays));
  $$("#sc-group-tabs .seg").forEach((b) => b.classList.toggle("active", b.dataset.scgroup === state.scorecardGroup));
  $$("#sc-regime-tabs .seg").forEach((b) => b.classList.toggle("active", b.dataset.regime === state.scorecardRegime));
  if (typeof updateCustomColsButtonLabel === "function") updateCustomColsButtonLabel();
}

if (typeof window !== "undefined") {
  window.DX_SLOTS = Object.freeze({
    allowedSlots: ALLOWED_UI_SLOTS,
    register: registerControlledSlot,
    renderSlot: renderControlledSlot,
  });
  window.DX_EXPR = Object.freeze({
    evalDisplayExpr,
    formatDisplayTemplate,
    formatSyntheticColumn,
  });
  window.DX_UI_STATE = Object.freeze({
    parseUrlHash,
    saveUiPrefs,
    loadUiPrefs,
  });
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
