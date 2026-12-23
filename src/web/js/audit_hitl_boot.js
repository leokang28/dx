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
      sinceVal = getActivePolicy().charterStartDate;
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
