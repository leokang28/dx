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
