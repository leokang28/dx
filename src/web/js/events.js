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
