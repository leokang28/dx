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
