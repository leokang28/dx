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
