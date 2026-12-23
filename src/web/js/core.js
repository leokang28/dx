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
  xrayViewStart: 0,
  xrayViewEnd: 0,
  xrayViewKey: "",

  // Custom synthetic columns for Tab 1 stock table (RFC-0012 §4, persisted in non-sensitive dx.ui.v1)
  customColumns: [],

  // Tab 5: Rolling Signal Post-Hoc Scorecard (P1-5)
  scorecardLoaded: false,
  scorecardDays: 2500,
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

function getActivePolicy() {
  const p = (state.systemPolicy && state.systemPolicy.policy) || {};
  const wl = p.watchlist || {};
  const ca = p.charter_audit || {};
  return {
    charterStartDate: p.charter_start_date || "2026-12-22",
    watchlist: {
      maxFamilies: isNum(wl.max_families) ? wl.max_families : 2,
      maxTotalStocks: isNum(wl.max_total_stocks) ? wl.max_total_stocks : 6,
      minBoardMktShare: isNum(wl.min_board_mkt_share) ? wl.min_board_mkt_share : 0.020,
      earlySealCutoff: typeof wl.early_seal_cutoff === "string" && wl.early_seal_cutoff ? wl.early_seal_cutoff : "10:00",
      lateRaidCutoff: typeof wl.late_raid_cutoff === "string" && wl.late_raid_cutoff ? wl.late_raid_cutoff : "14:15",
      maxOpenBoardCount: isNum(wl.max_open_board_count) ? wl.max_open_board_count : 2,
      minPrimaryAmountYi: isNum(wl.min_primary_amount_yi) ? wl.min_primary_amount_yi : 2.0,
    },
    charterAudit: {
      buyWindowStart: typeof ca.buy_window_start === "string" && ca.buy_window_start ? ca.buy_window_start : "09:30",
      buyWindowEnd: typeof ca.buy_window_end === "string" && ca.buy_window_end ? ca.buy_window_end : "10:00",
      forbidWindowStart: typeof ca.forbid_window_start === "string" && ca.forbid_window_start ? ca.forbid_window_start : "10:30",
      forbidWindowEnd: typeof ca.forbid_window_end === "string" && ca.forbid_window_end ? ca.forbid_window_end : "14:30",
    },
  };
}

async function loadSystemStatusAndPolicy() {
  try {
    const [caps, pol] = await Promise.all([
      apiJson("/api/v2/system/capabilities").catch(() => null),
      apiJson("/api/v2/system/policy").catch(() => null),
    ]);
    if (pol) {
      state.systemPolicy = pol;
      if (state.brief && typeof renderDailyBrief === "function") renderDailyBrief();
    }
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
  renderControlledSlot("topbar.status.extra", $("#slot-topbar-status-extra"), { capabilities: caps, policy: state.systemPolicy });
}

// ==================== Wave 3 Track D: Controlled UI Slots (RFC-0012 §3) ====================
const ALLOWED_UI_SLOTS = Object.freeze([
  "topbar.status.extra",
  "daily.overview.extra",
  "daily.board.extra",
  "xray.panels.extra",
]);
const _slotItems = new Map(ALLOWED_UI_SLOTS.map((name) => [name, []]));

function registerControlledSlot(item) {
  if (!item || typeof item !== "object") return false;
  const id = typeof item.id === "string" ? item.id.trim() : "";
  const slot = typeof item.slot === "string" ? item.slot.trim() : "";
  if (!id || !_slotItems.has(slot) || typeof item.render !== "function") return false;
  const list = _slotItems.get(slot);
  const idx = list.findIndex((x) => x.id === id);
  const normalized = {
    id,
    slot,
    order: typeof item.order === "number" && Number.isFinite(item.order) ? item.order : 100,
    render: item.render,
  };
  if (idx >= 0) list[idx] = normalized;
  else list.push(normalized);
  return true;
}

function renderControlledSlot(slotName, containerEl, ctx) {
  if (!containerEl || !_slotItems.has(slotName)) return;
  const list = [..._slotItems.get(slotName)].sort(
    (a, b) => a.order - b.order || a.id.localeCompare(b.id)
  );
  containerEl.innerHTML = "";
  if (!list.length) {
    containerEl.classList.add("hidden");
    return;
  }
  containerEl.classList.remove("hidden");
  for (const item of list) {
    const mount = document.createElement("div");
    mount.className = "slot-item";
    mount.dataset.slotId = item.id;
    try {
      item.render(mount, ctx || {});
    } catch (err) {
      const msg = err && err.message ? String(err.message) : "render error";
      mount.innerHTML = `<div class="slot-err-card">扩展项异常 [${esc(item.id)}]: ${esc(msg)}</div>`;
    }
    containerEl.appendChild(mount);
  }
}

// ==================== Wave 3 Track D: Zero-Eval Display Expression Engine (RFC-0012 §4) ====================
const DISPLAY_EXPR_MAX_LEN = 120;
const DISPLAY_EXPR_MAX_DEPTH = 8;
const SAFE_MATH_FNS = Object.assign(Object.create(null), {
  abs: (a) => Math.abs(a),
  round: (a, d = 0) => {
    const p = Math.pow(10, Math.min(6, Math.max(0, Math.trunc(d))));
    return Math.round(a * p) / p;
  },
  floor: (a) => Math.floor(a),
  ceil: (a) => Math.ceil(a),
  min: (...args) => (args.length ? Math.min(...args) : NaN),
  max: (...args) => (args.length ? Math.max(...args) : NaN),
  clamp: (v, lo, hi) => Math.min(hi, Math.max(lo, v)),
  sqrt: (a) => (a < 0 ? NaN : Math.sqrt(a)),
  log10: (a) => (a <= 0 ? NaN : Math.log10(a)),
});

function tokenizeDisplayExpr(src) {
  const tokens = [];
  let i = 0;
  const n = src.length;
  while (i < n) {
    const ch = src[i];
    if (ch === " " || ch === "\t" || ch === "\n" || ch === "\r") {
      i += 1;
      continue;
    }
    if ((ch >= "0" && ch <= "9") || (ch === "." && i + 1 < n && src[i + 1] >= "0" && src[i + 1] <= "9")) {
      let j = i;
      let dots = 0;
      while (j < n && ((src[j] >= "0" && src[j] <= "9") || src[j] === ".")) {
        if (src[j] === ".") dots += 1;
        j += 1;
      }
      if (dots > 1) return null;
      const num = Number(src.slice(i, j));
      if (!Number.isFinite(num)) return null;
      tokens.push({ t: "num", v: num });
      i = j;
      continue;
    }
    if ((ch >= "a" && ch <= "z") || (ch >= "A" && ch <= "Z") || ch === "_") {
      let j = i;
      while (j < n && /[a-zA-Z0-9_]/.test(src[j])) j += 1;
      tokens.push({ t: "id", v: src.slice(i, j) });
      i = j;
      continue;
    }
    if ("+-*/%(),".includes(ch)) {
      tokens.push({ t: "op", v: ch });
      i += 1;
      continue;
    }
    return null;
  }
  return tokens;
}

function evalDisplayExpr(expr, x) {
  if (typeof expr !== "string") return null;
  const trimmed = expr.trim();
  if (!trimmed || trimmed.length > DISPLAY_EXPR_MAX_LEN) return null;
  if (typeof x !== "number" || !Number.isFinite(x)) return null;
  const tokens = tokenizeDisplayExpr(trimmed);
  if (!tokens || !tokens.length) return null;

  let pos = 0;
  const peek = () => tokens[pos] || null;
  const next = () => tokens[pos++] || null;

  function parseExpr(depth) {
    if (depth > DISPLAY_EXPR_MAX_DEPTH) return null;
    let left = parseTerm(depth);
    if (left === null) return null;
    while (peek() && peek().t === "op" && (peek().v === "+" || peek().v === "-")) {
      const op = next().v;
      const right = parseTerm(depth);
      if (right === null) return null;
      left = op === "+" ? left + right : left - right;
      if (!Number.isFinite(left)) return null;
    }
    return left;
  }

  function parseTerm(depth) {
    if (depth > DISPLAY_EXPR_MAX_DEPTH) return null;
    let left = parseUnary(depth);
    if (left === null) return null;
    while (peek() && peek().t === "op" && (peek().v === "*" || peek().v === "/" || peek().v === "%")) {
      const op = next().v;
      const right = parseUnary(depth);
      if (right === null) return null;
      if ((op === "/" || op === "%") && right === 0) return null;
      left = op === "*" ? left * right : op === "/" ? left / right : left % right;
      if (!Number.isFinite(left)) return null;
    }
    return left;
  }

  function parseUnary(depth) {
    if (depth > DISPLAY_EXPR_MAX_DEPTH) return null;
    if (peek() && peek().t === "op" && (peek().v === "+" || peek().v === "-")) {
      const op = next().v;
      const val = parseUnary(depth + 1);
      if (val === null) return null;
      return op === "-" ? -val : val;
    }
    return parsePrimary(depth);
  }

  function parsePrimary(depth) {
    if (depth > DISPLAY_EXPR_MAX_DEPTH) return null;
    const tok = peek();
    if (!tok) return null;
    if (tok.t === "num") {
      next();
      return tok.v;
    }
    if (tok.t === "op" && tok.v === "(") {
      next();
      const inner = parseExpr(depth + 1);
      if (inner === null || !peek() || peek().t !== "op" || peek().v !== ")") return null;
      next();
      return inner;
    }
    if (tok.t === "id") {
      next();
      if (peek() && peek().t === "op" && peek().v === "(") {
        if (!Object.prototype.hasOwnProperty.call(SAFE_MATH_FNS, tok.v)) return null;
        const fn = SAFE_MATH_FNS[tok.v];
        next(); // consume '('
        const args = [];
        if (!(peek() && peek().t === "op" && peek().v === ")")) {
          while (true) {
            const arg = parseExpr(depth + 1);
            if (arg === null) return null;
            args.push(arg);
            if (args.length > 6) return null;
            if (peek() && peek().t === "op" && peek().v === ",") {
              next();
              continue;
            }
            break;
          }
        }
        if (!peek() || peek().t !== "op" || peek().v !== ")") return null;
        next(); // consume ')'
        const out = fn(...args);
        return typeof out === "number" && Number.isFinite(out) ? out : null;
      }
      if (tok.v === "x") return x;
      return null;
    }
    return null;
  }

  const res = parseExpr(0);
  if (res === null || pos !== tokens.length || !Number.isFinite(res)) return null;
  return res;
}

function formatDisplayTemplate(val, template, colorMode = "neutral") {
  if (!isNum(val)) return `<span class="c-muted">—</span>`;
  const formattedNum = Number.isInteger(val) ? String(val) : val.toFixed(2);
  const text = typeof template === "string" && template.includes("{n}")
    ? template.replace(/\{n\}/g, formattedNum)
    : formattedNum;
  let cls = "c-sub";
  if (colorMode === "sign") cls = val > 0 ? "c-up" : val < 0 ? "c-down" : "c-sub";
  else if (colorMode === "invert") cls = val > 0 ? "c-down" : val < 0 ? "c-up" : "c-sub";
  return `<span class="num ${cls}">${esc(text)}</span>`;
}

function formatSyntheticColumn(row, template, allowedKeys) {
  if (!row || typeof template !== "string" || !Array.isArray(allowedKeys)) return "—";
  const allowSet = new Set(allowedKeys);
  return esc(
    template.replace(/\{([a-zA-Z0-9_]+)\}/g, (_, key) => {
      if (!allowSet.has(key) || !Object.prototype.hasOwnProperty.call(row, key)) return "—";
      const v = row[key];
      return v === null || v === undefined || v === "" ? "—" : String(v);
    })
  );
}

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

// ==================== Fact-Driven AI NDJSON Streaming Modal (RFC-0011 §4) ====================
let aiStreamAbort = null;
let aiStreamSeq = 0;
let aiCurrentRegen = null;

function abortAiStream() {
  if (aiStreamAbort) {
    aiStreamAbort.abort();
    aiStreamAbort = null;
  }
  aiStreamSeq += 1;
  const stopBtn = $("#btn-ai-stop");
  if (stopBtn) stopBtn.classList.add("hidden");
}

function closeAiStreamModal() {
  abortAiStream();
  const el = $("#ai-stream-backdrop");
  if (el) el.classList.add("hidden");
}

async function startAiNdjsonStream({ url, payload, title, showPromptBar = false, onRegen = null }) {
  abortAiStream();
  const seq = ++aiStreamSeq;
  const ac = new AbortController();
  aiStreamAbort = ac;
  aiCurrentRegen = onRegen;

  const backdrop = $("#ai-stream-backdrop");
  const titleEl = $("#ai-stream-title");
  const statusEl = $("#ai-stream-status");
  const bodyEl = $("#ai-stream-body");
  const stopBtn = $("#btn-ai-stop");
  const promptBar = $("#ai-prompt-bar");
  if (!backdrop || !bodyEl) return;

  if (titleEl) titleEl.textContent = title || "事实驱动 AI 讲评";
  if (statusEl) {
    statusEl.className = "tag tag-amber num";
    statusEl.textContent = "连接流式通道...";
  }
  if (promptBar) promptBar.classList.toggle("hidden", !showPromptBar);
  if (stopBtn) stopBtn.classList.remove("hidden");
  bodyEl.textContent = "";
  backdrop.classList.remove("hidden");

  try {
    const resp = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
      signal: ac.signal,
    });
    if (!resp.ok) {
      let detail = `HTTP ${resp.status}`;
      try {
        const j = await resp.json();
        detail = (j && (j.message || (j.error && j.error.message))) || detail;
      } catch (_) {
        // ignore
      }
      throw new Error(detail);
    }
    if (!resp.body || typeof resp.body.getReader !== "function") {
      const text = await resp.text();
      if (seq !== aiStreamSeq) return;
      bodyEl.textContent = text;
      if (statusEl) {
        statusEl.className = "tag tag-cyan num";
        statusEl.textContent = "已完成";
      }
      return;
    }

    const reader = resp.body.getReader();
    const decoder = new TextDecoder("utf-8");
    let buffer = "";
    let activeModel = "";
    let isFallback = false;

    const handleLine = (rawLine) => {
      const line = rawLine.trim();
      if (!line) return;
      let frame = null;
      try {
        frame = JSON.parse(line);
      } catch (_) {
        return;
      }
      if (!frame || typeof frame !== "object") return;
      if (frame.type === "meta") {
        activeModel = frame.model || "";
        isFallback = Boolean(frame.fallback);
        if (statusEl) {
          statusEl.className = isFallback ? "tag tag-ivory num" : "tag tag-cyan num";
          statusEl.textContent = isFallback
            ? `离线白盒摘要 · ${String(frame.grounded_facts_hash || "").slice(0, 8)}`
            : `${activeModel} · 流式生成中`;
        }
      } else if (frame.type === "ping") {
        if (statusEl) {
          const nowStr = new Date().toTimeString().slice(0, 8);
          statusEl.textContent = `${activeModel || "AI"} · 心跳保活 ${nowStr}`;
        }
      } else if (frame.type === "delta" && typeof frame.text === "string") {
        const nearBottom = bodyEl.scrollHeight - bodyEl.scrollTop - bodyEl.clientHeight < 64;
        bodyEl.textContent += frame.text;
        if (nearBottom) bodyEl.scrollTop = bodyEl.scrollHeight;
      } else if (frame.type === "done") {
        if (statusEl) {
          statusEl.className = "tag audit-badge-pass num";
          statusEl.textContent = isFallback ? "白盒摘要完成" : `${activeModel || "AI"} · 已完成`;
        }
      } else if (frame.type === "error") {
        bodyEl.textContent += `\n\n[流式中断] ${frame.message || "上游模型返回异常"}`;
        if (statusEl) {
          statusEl.className = "tag audit-badge-fail num";
          statusEl.textContent = "生成异常";
        }
      }
    };

    while (true) {
      const { value, done } = await reader.read();
      if (seq !== aiStreamSeq) return;
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      let nl = buffer.indexOf("\n");
      while (nl >= 0) {
        const line = buffer.slice(0, nl);
        buffer = buffer.slice(nl + 1);
        handleLine(line);
        nl = buffer.indexOf("\n");
      }
    }
    if (buffer.trim()) handleLine(buffer);
  } catch (err) {
    if (err && err.name === "AbortError") {
      if (statusEl) {
        statusEl.className = "tag tag-muted num";
        statusEl.textContent = "已中止";
      }
      return;
    }
    if (seq !== aiStreamSeq) return;
    bodyEl.textContent = `AI 讲评调用失败：${err && err.message ? err.message : String(err)}`;
    if (statusEl) {
      statusEl.className = "tag audit-badge-fail num";
      statusEl.textContent = "调用失败";
    }
  } finally {
    if (seq === aiStreamSeq && stopBtn) {
      stopBtn.classList.add("hidden");
    }
  }
}

function openBriefAiCommentary(customPrompt) {
  const dt = state.selectedBriefDate || (state.brief && state.brief.report_date) || "";
  const promptInput = $("#ai-prompt-input");
  const promptText = typeof customPrompt === "string"
    ? customPrompt
    : (promptInput ? promptInput.value.trim() : "");
  startAiNdjsonStream({
    url: "/api/v2/ai/brief-commentary",
    payload: {
      date: dt || null,
      user_prompt: promptText || null,
    },
    title: `盘后白盒复盘讲评${dt ? ` · ${dt}` : ""}`,
    showPromptBar: true,
    onRegen: () => openBriefAiCommentary(),
  });
}

const btnAiBrief = $("#btn-ai-brief");
if (btnAiBrief) {
  btnAiBrief.addEventListener("click", () => {
    const inp = $("#ai-prompt-input");
    if (inp) inp.value = "";
    openBriefAiCommentary("");
  });
}
const btnAiClose = $("#btn-ai-close");
if (btnAiClose) btnAiClose.addEventListener("click", closeAiStreamModal);
const btnAiStop = $("#btn-ai-stop");
if (btnAiStop) btnAiStop.addEventListener("click", abortAiStream);
const btnAiRegen = $("#btn-ai-regen");
if (btnAiRegen) {
  btnAiRegen.addEventListener("click", () => {
    if (typeof aiCurrentRegen === "function") aiCurrentRegen();
  });
}
const aiPromptInp = $("#ai-prompt-input");
if (aiPromptInp) {
  aiPromptInp.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && typeof aiCurrentRegen === "function") aiCurrentRegen();
  });
}
const btnAiCopy = $("#btn-ai-copy");
if (btnAiCopy) {
  btnAiCopy.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText($("#ai-stream-body").textContent || "");
      btnAiCopy.textContent = "已复制";
      setTimeout(() => { btnAiCopy.textContent = "复制全文"; }, 1400);
    } catch (_) {
      btnAiCopy.textContent = "复制失败";
    }
  });
}
const aiBackdrop = $("#ai-stream-backdrop");
if (aiBackdrop) {
  aiBackdrop.addEventListener("click", (e) => {
    if (e.target === aiBackdrop) closeAiStreamModal();
  });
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
    closeAiStreamModal();
    if (typeof closeHitlModal === "function") closeHitlModal();
    if (typeof closeCustomColsModal === "function") closeCustomColsModal();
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
  syncUrlHash();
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

