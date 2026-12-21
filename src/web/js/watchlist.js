// Next-day watchlist selector, intraday ignition timeline, board strip, and global modal.
// ---- Pure First-Principles Next-Day Watchlist Selector (Clean Strong Seals Only, No Padding) ----
function selectBoardWatchlist(board) {
  if (!board || !Array.isArray(board.top_stocks) || !board.top_stocks.length) return [];
  const stocks = board.top_stocks;
  const out = [];
  const used = new Set();

  const nonSt = (s) => !String(s.security_name || "").includes("ST");
  const isLate = (s) =>
    s.seal_quality === "late_raid" ||
    Boolean(s.first_seal_time && s.first_seal_time >= "14:15") ||
    Boolean(s.last_seal_time && s.last_seal_time >= "14:15");
  const isMessy = (s) =>
    (isNum(s.open_board_count) && s.open_board_count >= 3) ||
    s.turnover_health === "爆量分歧" ||
    s.turnover_health === "突发爆量" ||
    s.turnover_health === "高位强换手";
  const isEarly = (s) =>
    !isLate(s) && !isMessy(s) && Boolean(s.first_seal_time && s.first_seal_time <= "10:00");
  const isAnomRisk = (s) => s.anomaly_status === "imminent" || s.anomaly_status === "triggered";
  const is20cm = (s) =>
    String(s.security_id || "").startsWith("30") ||
    String(s.security_id || "").startsWith("68") ||
    String(s.security_id || "").endsWith(".BJ");
  const streakOf = (s) => (isNum(s.streak_days) ? s.streak_days : s.is_limit_up_approx ? 1 : 0);
  const coreFlag = (s) =>
    s.is_core ||
    (Array.isArray(s.co_themes) && s.co_themes.length > 0) ||
    (isNum(s.news_relevance_score) && s.news_relevance_score >= 0.72)
      ? 1
      : 0;
  const belongsToBoardDrive = (s) => {
    if (!s.primary_theme_code) return true;
    if (s.primary_theme_code === board.board_code) return true;
    return Array.isArray(s.co_themes) && s.co_themes.includes(board.board_name);
  };
  const resonanceSuffix = (s) => {
    if (!Array.isArray(s.co_themes) || !s.co_themes.length) return "";
    if (s.primary_theme === board.board_name) return ` · 双线共振+${s.co_themes.join("+")}`;
    if (s.primary_theme) return ` · 双线共振(主:${s.primary_theme})`;
    return "";
  };

  // Slot 1: 风向锚 / 分歧高标 (max 1) — >=2-board one-word anchor, >=3-board anomaly-risk
  // space anchor, or >=2-board messy/divergence turnover space leader (never hide real leaders).
  const owAnchors = stocks
    .filter((s) => nonSt(s) && belongsToBoardDrive(s) && s.is_one_word && streakOf(s) >= 2)
    .sort((a, b) => streakOf(b) - streakOf(a) || (b.amount_billion_cny || 0) - (a.amount_billion_cny || 0));
  let anchorPick = owAnchors[0] || null;
  if (!anchorPick) {
    const anomAnchors = stocks
      .filter((s) => nonSt(s) && belongsToBoardDrive(s) && s.is_limit_up_approx && streakOf(s) >= 3 && isAnomRisk(s))
      .sort((a, b) => streakOf(b) - streakOf(a) || (b.amount_billion_cny || 0) - (a.amount_billion_cny || 0));
    anchorPick = anomAnchors[0] || null;
  }
  if (!anchorPick) {
    const divLeaders = stocks
      .filter(
        (s) =>
          nonSt(s) &&
          belongsToBoardDrive(s) &&
          s.is_limit_up_approx &&
          !s.is_one_word &&
          !isLate(s) &&
          !s.touched_limit_up_broken &&
          streakOf(s) >= 2 &&
          isMessy(s)
      )
      .sort((a, b) => streakOf(b) - streakOf(a) || (b.amount_billion_cny || 0) - (a.amount_billion_cny || 0));
    anchorPick = divLeaders[0] || null;
  }
  const hasAnchor = Boolean(anchorPick);
  if (anchorPick) {
    used.add(anchorPick.security_id);
    const st = streakOf(anchorPick);
    let slotLabel = "风向锚";
    let note = "";
    if (anchorPick.is_one_word && st >= 3) {
      note = `${st}板高位一字锚·明早看封单防一致分歧（只看风向不追买）`;
    } else if (anchorPick.is_one_word) {
      note = "2板启动一字锚·明早看封单强度定板块高度（只看风向不追买）";
    } else if (isAnomRisk(anchorPick)) {
      note = `${st}板触异动高标·只作板块高度锚（防异动核按钮）`;
    } else {
      slotLabel = "分歧高标";
      const flags = [];
      if (isNum(anchorPick.open_board_count) && anchorPick.open_board_count >= 3) flags.push(`${anchorPick.open_board_count}炸`);
      if (anchorPick.turnover_health) flags.push(anchorPick.turnover_health);
      note = `${st}板分歧高标(${flags.length ? flags.join("·") : "分歧换手"})·明早观察弱转强承接与风向（高波动防核按钮）`;
    }
    out.push({
      slot_kind: "anchor",
      slot_label: slotLabel,
      stock: anchorPick,
      board_name: board.board_name,
      board_code: board.board_code,
      streak: st,
      note,
    });
  }

  // Shared clean turnover limit-up pool (filters out late/14:15+ re-seals, >=3 blows, 爆量分歧,
  // anomaly risk, and cross-board borrowed stocks driven by another theme)
  const cleanLimitUps = stocks.filter(
    (s) =>
      nonSt(s) &&
      belongsToBoardDrive(s) &&
      !used.has(s.security_id) &&
      s.is_limit_up_approx &&
      !s.is_one_word &&
      !isLate(s) &&
      !isMessy(s) &&
      !isAnomRisk(s) &&
      !s.touched_limit_up_broken
  );

  // Slot 2: 主力盯盘 (max 2) — clean 10cm strong turnover seals first (fallback to 20cm only if no 10cm exists)
  let primaries = cleanLimitUps.filter((s) => !is20cm(s));
  if (!primaries.length) primaries = [...cleanLimitUps];
  if (primaries.some((s) => (s.amount_billion_cny || 0) >= 2.0)) {
    primaries = primaries.filter((s) => (s.amount_billion_cny || 0) >= 2.0);
  }
  const sealBucket = (s) => {
    const t = s.first_seal_time;
    if (!t) return 3;
    if (t <= "09:40") return 0;
    if (t <= "10:00") return 1;
    return 2;
  };
  const isPurePrimary = (s) => s.primary_theme_code === board.board_code ? 1 : 0;
  primaries.sort((a, b) => {
    const sa = streakOf(a);
    const sb = streakOf(b);
    const cDiff = (sb >= 2 ? 1 : 0) - (sa >= 2 ? 1 : 0);
    if (cDiff) return cDiff;
    if (sb !== sa) return sb - sa;
    const eDiff = (isEarly(b) ? 1 : 0) - (isEarly(a) ? 1 : 0);
    if (eDiff) return eDiff;
    const ba = sealBucket(a);
    const bb = sealBucket(b);
    if (ba !== bb) return ba - bb;
    const pDiff = isPurePrimary(b) - isPurePrimary(a);
    if (pDiff) return pDiff;
    const fa = a.first_seal_time || "99:99";
    const fb = b.first_seal_time || "99:99";
    if (ba <= 1) {
      const coreDiff = coreFlag(b) - coreFlag(a);
      if (coreDiff) return coreDiff;
      const amtDiff = (b.amount_billion_cny || 0) - (a.amount_billion_cny || 0);
      if (amtDiff) return amtDiff;
      return fa < fb ? -1 : fa > fb ? 1 : 0;
    }
    if (fa !== fb) return fa < fb ? -1 : fa > fb ? 1 : 0;
    const coreDiff = coreFlag(b) - coreFlag(a);
    if (coreDiff) return coreDiff;
    return (b.amount_billion_cny || 0) - (a.amount_billion_cny || 0);
  });
  for (const s of primaries.slice(0, 2)) {
    used.add(s.security_id);
    const st = streakOf(s);
    const baseNote = st >= 2
      ? `盯${st}进${st + 1}·看早盘承接或换手封板（忌09:25无量虚高追单）`
      : hasAnchor
        ? "盯1进2·看风向锚封单 + 开盘承接转强/扫板确认"
        : "盯1进2·看早盘承接/换手封板确认";
    const note = `${baseNote}${resonanceSuffix(s)}`;
    out.push({
      slot_kind: "primary",
      slot_label: "主力盯盘",
      stock: s,
      board_name: board.board_name,
      board_code: board.board_code,
      streak: st,
      note,
    });
  }

  // Slot 3: Complementary clean 20cm/30cm elastic limit-up (max 1; no non-limit-up core_cap/trend padding)
  const elastics = cleanLimitUps
    .filter((s) => !used.has(s.security_id) && is20cm(s))
    .sort((a, b) => {
      const fa = a.first_seal_time || "99:99";
      const fb = b.first_seal_time || "99:99";
      if (fa !== fb) return fa < fb ? -1 : 1;
      const coreDiff = coreFlag(b) - coreFlag(a);
      if (coreDiff) return coreDiff;
      return (b.amount_billion_cny || 0) - (a.amount_billion_cny || 0);
    });
  if (elastics.length) {
    const s = elastics[0];
    used.add(s.security_id);
    out.push({
      slot_kind: "elastic",
      slot_label: "20cm弹性",
      stock: s,
      board_name: board.board_name,
      board_code: board.board_code,
      streak: streakOf(s),
      note: `创业/科创高弹性先锋·看早盘承接或板块共振套利${resonanceSuffix(s)}`,
    });
  }

  return out;
}

// Trading Charter v1.0: 10cm non-limit-up core first-board candidates (factual 5d return, zero hard cutoff)
function selectBoardLowFirstBoardCandidates(board, usedIds) {
  if (!board || !Array.isArray(board.top_stocks) || !board.top_stocks.length) return [];
  const is10cm = (s) => {
    const id = String(s.security_id || "");
    return !id.startsWith("30") && !id.startsWith("68") && !id.endsWith(".BJ");
  };
  const belongsToBoardDrive = (s) => {
    if (!s.primary_theme_code) return true;
    if (s.primary_theme_code === board.board_code) return true;
    return Array.isArray(s.co_themes) && s.co_themes.includes(board.board_name);
  };
  const isHighRec = (s) =>
    s.is_core ||
    s.role_tag === "容量中军" ||
    (isNum(s.news_relevance_score) && s.news_relevance_score >= 0.65) ||
    (s.amount_billion_cny || 0) >= 10.0;

  return board.top_stocks
    .filter(
      (s) =>
        !String(s.security_name || "").includes("ST") &&
        is10cm(s) &&
        !(usedIds && usedIds.has(s.security_id)) &&
        belongsToBoardDrive(s) &&
        !s.is_limit_up_approx &&
        !s.is_one_word &&
        !s.touched_limit_up_broken &&
        s.anomaly_status !== "imminent" &&
        s.anomaly_status !== "triggered" &&
        isNum(s.daily_ret) &&
        s.daily_ret >= 0.01 &&
        s.daily_ret < 0.095 &&
        (s.amount_billion_cny || 0) >= 3.0 &&
        isHighRec(s)
    )
    .sort((a, b) => {
      const ca = a.is_core || a.role_tag === "容量中军" ? 1 : 0;
      const cb = b.is_core || b.role_tag === "容量中军" ? 1 : 0;
      if (cb !== ca) return cb - ca;
      if ((b.daily_ret || 0) !== (a.daily_ret || 0)) return (b.daily_ret || 0) - (a.daily_ret || 0);
      return (b.amount_billion_cny || 0) - (a.amount_billion_cny || 0);
    })
    .slice(0, 2)
    .map((s) => {
      const r5Txt = isNum(s.ret_5d) ? `5日${fmtPct(s.ret_5d, 1)}` : "5日—";
      const roleHint = s.role_tag === "容量中军" ? "10cm容量中军" : s.is_core ? "10cm核心标的" : "10cm高流动性标的";
      return {
        slot_kind: "core_cap",
        slot_label: "首板备选",
        stock: s,
        board_name: board.board_name,
        board_code: board.board_code,
        streak: 0,
        note: `${roleHint}(${r5Txt})·明早09:30-09:45看龙头表态后主动走强/首板确认`,
      };
    });
}

function renderBoardIgnitionTimeline(board) {
  const host = $("#drill-ignite-timeline");
  if (!host) return;
  const sealed = (board.top_stocks || []).filter((s) => s.is_limit_up_approx && s.first_seal_time);
  if (!sealed.length) {
    host.innerHTML = "";
    host.classList.add("hidden");
    return;
  }
  const toTradeMin = (hhmm) => {
    const [h, m] = String(hhmm).split(":").map(Number);
    if (!Number.isFinite(h) || !Number.isFinite(m)) return null;
    const tot = h * 60 + m;
    if (tot <= 690) return Math.max(0, Math.min(120, tot - 570)); // 09:30..11:30 -> 0..120
    if (tot < 780) return 120; // lunch break collapsed
    return 120 + Math.max(0, Math.min(120, tot - 780)); // 13:00..15:00 -> 120..240
  };
  const W = 520;
  const H = 36;
  const padL = 16;
  const padR = 16;
  const pw = W - padL - padR;
  const xOf = (tm) => padL + (tm / 240) * pw;
  const kindOf = (s) => {
    if (s.is_one_word || s.seal_quality === "one_word") return "one_word";
    if (s.seal_quality === "late_raid" || s.first_seal_time >= "14:15" || (s.last_seal_time && s.last_seal_time >= "14:15")) return "late_raid";
    if (s.seal_quality === "re_sealed_divergence" || (isNum(s.open_board_count) && s.open_board_count >= 2)) return "divergence";
    if (s.first_seal_time <= "10:00") return "early";
    return "mid";
  };
  const colorMap = {
    one_word: "#fde047",
    early: "#ef4444",
    mid: "#38bdf8",
    divergence: "#f97316",
    late_raid: "#71717a",
  };
  const kindLabelMap = {
    one_word: "一字顶板",
    early: "早盘强封",
    mid: "盘中稳封",
    divergence: "分歧回封(≥2炸)",
    late_raid: "尾盘/回封(≥14:15)",
  };
  // Stack overlapping seal minutes vertically so markers stay clickable
  const sorted = [...sealed].sort((a, b) => a.first_seal_time.localeCompare(b.first_seal_time));
  const bucketCnt = new Map();
  const dots = sorted
    .map((s) => {
      const tm = toTradeMin(s.first_seal_time);
      if (tm === null) return "";
      const bk = Math.round(tm / 4);
      const rowIdx = bucketCnt.get(bk) || 0;
      bucketCnt.set(bk, rowIdx + 1);
      const cx = xOf(tm);
      const cy = 17 - Math.min(rowIdx, 3) * 4.5;
      const kind = kindOf(s);
      const fill = colorMap[kind];
      const stLbl = s.streak_days >= 2 ? `${s.streak_days}板` : "首板";
      const qLbl = s.seal_quality ? sealQualityLabel(s.seal_quality) : kindLabelMap[kind];
      const tip = esc(
        `<b>${esc(s.security_name)}</b> (${esc(stLbl)} · ${esc(qLbl)})<br/>` +
          `首封 ${esc(s.first_seal_time)}` +
          (s.last_seal_time && s.last_seal_time !== s.first_seal_time ? ` · 终封 ${esc(s.last_seal_time)}` : "") +
          (isNum(s.open_board_count) ? ` · 开板 ${s.open_board_count}次` : "") +
          (isNum(s.vwap_support_ratio) ? ` · VWAP承接 ${(s.vwap_support_ratio * 100).toFixed(0)}%` : "") +
          `<br/><span style="color:#7dd3fc;">点击进入个股透视</span>`
      );
      if (kind === "one_word") {
        const d = s.streak_days >= 2 ? 4.8 : 4.1;
        const pts = `${cx.toFixed(1)},${(cy - d).toFixed(1)} ${(cx + d).toFixed(1)},${cy.toFixed(1)} ${cx.toFixed(1)},${(cy + d).toFixed(1)} ${(cx - d).toFixed(1)},${cy.toFixed(1)}`;
        return `<polygon points="${pts}" fill="${fill}" stroke="#09090b" stroke-width="0.9" style="cursor:pointer;" data-tl-sym="${esc(s.security_id)}" data-tip="${tip}" />`;
      }
      return `<circle cx="${cx.toFixed(1)}" cy="${cy.toFixed(1)}" r="${s.streak_days >= 2 ? 4.2 : 3.4}" fill="${fill}" stroke="#09090b" stroke-width="0.9" style="cursor:pointer;" data-tl-sym="${esc(s.security_id)}" data-tip="${tip}" />`;
    })
    .join("");
  const ticks = [
    [0, "09:30"],
    [30, "10:00"],
    [120, "11:30/13:00"],
    [195, "14:15"],
    [240, "15:00"],
  ]
    .map(
      ([tm, lbl]) => `
      <line x1="${xOf(tm).toFixed(1)}" y1="20" x2="${xOf(tm).toFixed(1)}" y2="24" stroke="rgba(255,255,255,0.22)" />
      <text x="${xOf(tm).toFixed(1)}" y="34" text-anchor="${tm === 0 ? "start" : tm === 240 ? "end" : "middle"}" fill="#71717a" font-size="8.6" font-family="ui-monospace,monospace">${lbl}</text>`
    )
    .join("");

  host.innerHTML = `
    <div class="ignite-tl-head">
      <span>日内点火时间轴（盘后微结构 · ${sealed.length}只封板）</span>
      <span class="num" style="display:inline-flex;gap:6px;flex-wrap:wrap;align-items:center;">
        <span style="color:#fde047;">◆一字</span>
        <span style="color:#f87171;">●早盘</span>
        <span style="color:#7dd3fc;">●盘中</span>
        <span style="color:#fb923c;">●分歧回封</span>
        <span style="color:#a1a1aa;">●尾盘</span>
      </span>
    </div>
    <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid meet">
      <line x1="${padL}" y1="20" x2="${W - padR}" y2="20" stroke="rgba(255,255,255,0.12)" />
      <rect x="${xOf(0).toFixed(1)}" y="18" width="${(xOf(30) - xOf(0)).toFixed(1)}" height="4" fill="rgba(239,68,68,0.18)" />
      <rect x="${xOf(195).toFixed(1)}" y="18" width="${(xOf(240) - xOf(195)).toFixed(1)}" height="4" fill="rgba(113,113,122,0.22)" />
      ${ticks}
      ${dots}
    </svg>
  `;
  host.classList.remove("hidden");
  host.querySelectorAll("[data-tl-sym]").forEach((el) => {
    el.addEventListener("click", () => openStockXray(el.dataset.tlSym));
  });
}

function renderBoardWatchlist(board) {
  const host = $("#drill-watchlist-strip");
  if (!host) return;
  const picks = selectBoardWatchlist(board);
  if (!picks.length) {
    host.innerHTML = "";
    host.classList.add("hidden");
    return;
  }

  const slotBadge = (item) => {
    if (item.slot_kind === "primary") return `<span class="tag tag-up">${item.slot_label}</span>`;
    if (item.slot_kind === "anchor") return `<span class="tag tag-amber">${item.slot_label}</span>`;
    if (item.slot_kind === "elastic" || item.slot_kind === "core_cap") return `<span class="tag tag-cyan">${item.slot_label}</span>`;
    return `<span class="tag tag-ivory">${item.slot_label}</span>`;
  };

  const cardsHtml = picks
    .map((p) => {
      const s = p.stock;
      const stTxt = p.streak >= 2 ? `${p.streak}板` : p.streak === 1 ? "首板" : fmtPct(s.daily_ret, 1);
      const ftTxt = s.first_seal_time ? ` · ${s.first_seal_time}` : "";
      const r5Txt = isNum(s.ret_5d) ? ` · 5日${fmtPct(s.ret_5d, 0)}` : "";
      const amtTxt = fmtYi(s.amount_billion_cny);
      const tip = esc(
        `<b>[${esc(p.slot_label)}] ${esc(s.security_name)} (${esc(s.security_id)})</b><br/>` +
          `明日观察：${esc(p.note)}<br/>` +
          `今日 ${fmtPct(s.daily_ret)} · 近5日 ${fmtPct(s.ret_5d, 1)} · 成交 ${amtTxt}` +
          (isNum(s.turnover_pct) ? ` · 换手 ${s.turnover_pct.toFixed(1)}%` : "") +
          (s.assoc_desc ? `<br/><span style="color:#a1a1aa;">${esc(s.assoc_desc.slice(0, 96))}</span>` : "") +
          `<br/><span style="color:#7dd3fc;">点击进入「个股透视」查看 60 日 K 线与消息</span>`
      );
      return `
        <div class="wl-card kind-${esc(p.slot_kind)}" data-wl-sym="${esc(s.security_id)}" data-tip="${tip}">
          <div class="wl-card-top">
            <span class="wl-card-name">${esc(s.security_name)}</span>
            ${slotBadge(p)}
          </div>
          <div class="wl-card-meta num">${esc(s.security_id.slice(0, 6))} · ${esc(stTxt)}${esc(ftTxt)}${esc(r5Txt)} · ${amtTxt}</div>
          <div class="wl-card-note">${esc(p.note)}</div>
        </div>
      `;
    })
    .join("");

  const codesText = picks.map((p) => p.stock.security_id.slice(0, 6)).join("\n");
  host.innerHTML = `
    <div class="wl-strip-head">
      <span class="wl-strip-title">明日重点盯盘 <span class="c-muted num">(${picks.length}只 · 强封核心与风向高标 · 仅09:30-10:00确认)</span></span>
      <button class="wl-copy-mini" id="btn-board-wl-copy" title="复制本板块重点盯盘 6 位股票代码">复制代码</button>
    </div>
    <div class="wl-cards">${cardsHtml}</div>
  `;
  host.classList.remove("hidden");

  host.querySelectorAll("[data-wl-sym]").forEach((el) => {
    el.addEventListener("click", () => openStockXray(el.dataset.wlSym));
  });
  const copyBtn = $("#btn-board-wl-copy");
  if (copyBtn) {
    copyBtn.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(codesText);
        copyBtn.textContent = "已复制";
        setTimeout(() => { copyBtn.textContent = "复制代码"; }, 1400);
      } catch (_) {
        copyBtn.textContent = "复制失败";
      }
    });
  }
}

function buildGlobalNextDayWatchlist(brief) {
  if (!brief) return { groups: [], allItems: [], primaryItems: [] };
  const hot = brief.top_hot_concepts || [];
  // Prefer backend single-source-of-truth `next_day_watchlist` EVEN when intentionally empty
  // (`[]` on chaos/no-mainline/defense days — never fall back to forced stock stuffing!).
  if (Array.isArray(brief.next_day_watchlist)) {
    const boardByName = new Map(hot.map((b) => [b.board_name, b]));
    const stockById = new Map();
    for (const b of hot) {
      for (const s of b.top_stocks || []) {
        if (!stockById.has(s.security_id)) stockById.set(s.security_id, s);
      }
    }
    const groupMap = new Map();
    const groups = [];
    const allItems = [];
    for (const w of brief.next_day_watchlist) {
      const b = boardByName.get(w.board_name) || { board_name: w.board_name, board_code: w.board_name, rank: 0, limit_up_count: 0, board_amount_billion_cny: 0, board_ret: null, trap: null };
      const s = stockById.get(w.security_id) || {
        security_id: w.security_id,
        security_name: w.security_name,
        close: w.close_px,
        daily_ret: null,
        ret_5d: isNum(w.ret_5d_bps) ? w.ret_5d_bps / 10000 : null,
        amount_billion_cny: isNum(w.amount_billion_cny_x10) ? w.amount_billion_cny_x10 / 10 : 0,
        first_seal_time: w.first_seal_time || null,
        turnover_pct: w.turnover_pct,
      };
      const item = {
        slot_kind: w.slot_kind,
        slot_label: w.slot_label,
        stock: s,
        board_name: w.board_name,
        board_code: b.board_code,
        streak: w.streak_days || 0,
        note: w.watch_note || "",
        close_px: w.close_px,
        next_limit_up_px: w.next_limit_up_px,
        next_limit_down_px: w.next_limit_down_px,
        anomaly_trigger_px: w.anomaly_trigger_px,
        anomaly_next_headroom: w.anomaly_next_headroom,
        ma5_px: w.ma5_px,
        today_low_px: w.today_low_px,
        vwap_support_ratio: w.vwap_support_ratio,
        underwater_time_ratio: w.underwater_time_ratio,
        aesthetic_lights: w.aesthetic_lights || [],
        recognition: w.recognition || null,
      };
      if (!groupMap.has(w.board_name)) {
        const g = { board: b, items: [] };
        groupMap.set(w.board_name, g);
        groups.push(g);
      }
      groupMap.get(w.board_name).items.push(item);
      allItems.push(item);
    }
    return { groups, allItems, primaryItems: allItems.filter((x) => x.slot_kind !== "anchor") };
  }
  const fams = brief.mainline_families || [];
  const codeToFam = new Map();
  fams.forEach((fam, idx) => {
    if (fam.anchor_board_code) codeToFam.set(fam.anchor_board_code, idx);
    for (const cd of fam.member_board_codes || []) codeToFam.set(cd, idx);
  });

  const totalMkt = (brief.market_pulse && brief.market_pulse.total_amount_billion_cny) || 0;
  const cleanBoards = hot
    .slice(0, 8)
    .filter((b) => (!b.trap || b.trap.verdict !== "trap_warning") && (totalMkt <= 0 || (b.board_amount_billion_cny || 0) / totalMkt >= 0.020));
  if (!cleanBoards.length) return { groups: [], allItems: [], primaryItems: [] };

  const seen = new Set();
  const usedFamilies = new Set();
  const groups = [];
  const allItems = [];
  for (const b of cleanBoards) {
    const fi = codeToFam.get(b.board_code);
    if (fi !== undefined && usedFamilies.has(fi)) continue;
    const picks = selectBoardWatchlist(b).filter((p) => !seen.has(p.stock.security_id));
    if (!picks.some((p) => p.slot_kind !== "anchor")) continue;
    if (fi !== undefined) usedFamilies.add(fi);
    const take = picks.slice(0, Math.min(3, Math.max(0, 6 - allItems.length)));
    if (!take.length) break;
    groups.push({ board: b, items: take });
    for (const it of take) {
      seen.add(it.stock.security_id);
      allItems.push(it);
    }
    if (groups.length >= 2 || allItems.length >= 6) break;
  }
  const primaryItems = allItems.filter((x) => x.slot_kind !== "anchor");
  return { groups, allItems, primaryItems };
}

function openNextDayWatchlistModal() {
  const b = state.brief;
  const backdrop = $("#watchlist-backdrop");
  if (!b || !backdrop) return;
  const { groups, allItems, primaryItems } = buildGlobalNextDayWatchlist(b);

  $("#wl-modal-title").textContent = `明日重点盯盘 · ${b.report_date}`;
  $("#wl-modal-sub").textContent = `${groups.length} 条主线 · 共 ${allItems.length} 只（可操作 ${primaryItems.length} 只）`;

  const charter = evaluateCharterPositionTier(b);
  const ml = charter.macroLights;
  const gateEl = $("#wl-modal-gate");
  gateEl.classList.remove("warn", "danger");
  if (charter.gateClass) gateEl.classList.add(charter.gateClass);
  const gateLights = ml
    ? `<span class="tag ${volLightClass(ml.volume)}">${esc(ml.volume.label)}${isNum(ml.volume.amount_vs_60d_avg) ? ` ${ml.volume.amount_vs_60d_avg.toFixed(2)}x` : ""}</span>` +
      `<span class="tag ${emoLightClass(ml.emotion)}">${esc(ml.emotion.label)}</span>` +
      `<span class="tag ${mainLightClass(ml.mainline)}">${esc(ml.mainline.label)}</span>`
    : "";
  const gateTip = esc(`<b>${esc(charter.label)}</b><br/>${esc(charter.reason)}<br/>退出纪律：${esc(charter.exitRule)}`);
  gateEl.innerHTML = `
    <div class="wl-gate-left" data-tip="${gateTip}">
      <span class="tag ${charter.tagClass}">宪章 · ${esc(charter.label)}</span>
      ${gateLights}
      <span class="c-sub">主买 <b>09:30–10:00</b></span>
    </div>
    <span class="pane-meta num" style="display:inline-flex;align-items:center;gap:6px;white-space:nowrap;" data-tip="审美4点从左到右：共振 · 主动 · 承接 · 无雷（蓝=达标，红=短板，空心=待观察）">审美：<span class="aes-circle pass"></span>达标 <span class="aes-circle warn"></span>短板 <span class="aes-circle unknown"></span>待察</span>
  `;

  const bodyEl = $("#wl-modal-body");
  const noMainlineHtml = ml && ml.mainline && ml.mainline.code === "none"
    ? `<div class="wl-recon-strip" style="border-color:rgba(229,169,60,0.35);background:rgba(229,169,60,0.08);"><span class="wl-recon-label" style="color:var(--amber-text);">无合格主线</span><span class="c-sub">今日混沌轮动（暂无满足涨停≥5 · 涨幅≥2.5% · 占比≥1%的板块），控仓少折腾</span></div>`
    : "";
  const anchors = Array.isArray(b.market_anchors) ? b.market_anchors : [];
  const anchorHtml = anchors.length
    ? `<div class="wl-recon-strip" style="border-color:rgba(229,169,60,0.28);background:rgba(229,169,60,0.05);">
        <span class="wl-recon-label" style="color:var(--amber-text);">风向锚(只看不买)</span>
        ${anchors.map((a) => {
          const aTip = esc(`<b>${esc(a.label)} · ${esc(a.security_name)}</b><br/>归属：${esc(a.theme_name)}<br/>状态：${esc(a.summary)}<br/><span style="color:#a1a1aa;">仅作全场高度与板块中军情绪参照</span>`);
          return `<span class="wl-recon-pill" data-wl-modal-sym="${esc(a.security_id)}" data-tip="${aTip}">${esc(a.security_name)} <span class="num ${a.caution ? "c-amber" : "c-sub"}">${esc(a.summary)}</span></span>`;
        }).join("")}
      </div>`
    : "";
  const recon = b.prev_day_reconciliation;
  const reconHtml = recon && Array.isArray(recon.items) && recon.items.length
    ? `<details class="wl-recon-strip" style="display:block;"><summary style="cursor:pointer;list-style:none;display:flex;align-items:center;gap:8px;"><span class="wl-recon-label">昨日兑现 ${esc(recon.prev_report_date.slice(5))}</span><span class="c-muted" style="font-size:11px;">(${recon.items.length}只 · 点击展开复核)</span></summary><div style="display:flex;flex-wrap:wrap;gap:6px;margin-top:6px;">${recon.items.map((ri) => {
        const cCls = clsPct(ri.today_close_ret);
        const rTip = esc(`<b>${esc(ri.security_name)}</b> (${esc(ri.slot_label)})<br/>昨日所属：${esc(ri.board_name)}<br/>今日开盘 ${fmtPct(ri.today_open_ret, 1)} · 收盘 ${fmtPct(ri.today_close_ret, 1)}<br/>结果：${esc(ri.status)}`);
        return `<span class="wl-recon-pill" data-wl-modal-sym="${esc(ri.security_id)}" data-tip="${rTip}">${esc(ri.security_name)}<b class="num ${cCls}">${fmtPct(ri.today_close_ret, 1)}</b></span>`;
      }).join("")}</div></details>`
    : "";
  if (!groups.length) {
    const emptyMsg = charter.tierCode === "defense"
      ? "当前为「0成空仓」防守档 · 今日严格不推可买标的，仅留上方风向锚观察市场温度"
      : ml && ml.mainline && ml.mainline.code === "none"
        ? "今日无合格真主线（混沌轮动）· 宁缺毋滥，不强行塞票"
        : "当日暂无满足排雷稳健与容量门槛（占两市成交≥2%）的明日盯盘核心标的";
    bodyEl.innerHTML = `${noMainlineHtml}${anchorHtml}${reconHtml}<div class="empty-hint">${emptyMsg}</div>`;
  } else {
    const slotBadge = (item) => {
      if (item.slot_kind === "primary") return `<span class="tag tag-up">${item.slot_label}</span>`;
      if (item.slot_kind === "anchor") return `<span class="tag tag-amber">${item.slot_label}</span>`;
      if (item.slot_kind === "elastic" || item.slot_kind === "core_cap") return `<span class="tag tag-cyan">${item.slot_label}</span>`;
      return `<span class="tag tag-ivory">${item.slot_label}</span>`;
    };
    const capWanRaw = Number(state.auditCapitalWan);
    const refCapCny = Number.isFinite(capWanRaw) && capWanRaw > 0 ? capWanRaw * 10000 : 100000;
    const maxBudgetCny = refCapCny * ((charter.maxPositionPct || 0) / 100);
    const shortNote = (it) => {
      if (it.slot_kind === "anchor") {
        if (it.slot_label === "分歧高标") return "看分歧高标承接风向，防核按钮";
        return it.streak >= 3 ? "看封单防一致分歧，不追买" : "看封单定板块高度，不追买";
      }
      if (it.slot_kind === "elastic") return "看早盘承接或共振套利，忌 10 点后半路";
      if (it.streak >= 2) return `盯 ${it.streak}进${it.streak + 1} 早盘承接或换手封板`;
      return "盯 1进2 早盘承接/扫板确认";
    };
    bodyEl.innerHTML = noMainlineHtml + anchorHtml + reconHtml + groups
      .map(({ board, items }) => {
        const rows = items
          .map((it) => {
            const st = it.stock;
            const stTxt = it.streak >= 2 ? `${it.streak}板` : it.streak === 1 ? "首板" : fmtPct(st.daily_ret, 1);
            const ftTxt = st.first_seal_time || "未封";
            const r5Val = isNum(st.ret_5d) ? st.ret_5d : null;
            const luPx = isNum(it.next_limit_up_px) ? it.next_limit_up_px : null;
            const ldPx = isNum(it.next_limit_down_px) ? it.next_limit_down_px : null;
            const anPx = isNum(it.anomaly_trigger_px) ? it.anomaly_trigger_px : null;
            const ma5Px = isNum(it.ma5_px) ? it.ma5_px : null;
            const lowPx = isNum(it.today_low_px) ? it.today_low_px : null;
            const lotShares = luPx && maxBudgetCny > 0 ? Math.floor(maxBudgetCny / (luPx * 100)) * 100 : 0;

            const topPxParts = [];
            if (luPx) topPxParts.push(`涨停<b class="c-up">${luPx.toFixed(2)}</b>`);
            if (ldPx) topPxParts.push(`跌停${ldPx.toFixed(2)}`);
            if (anPx && isNum(it.anomaly_next_headroom) && it.anomaly_next_headroom <= 0.25) {
              topPxParts.push(`<span class="c-amber">异动${anPx.toFixed(2)}</span>`);
            }
            const botPxParts = [];
            if (ma5Px) botPxParts.push(`MA5 ${ma5Px.toFixed(2)}`);
            if (lowPx) botPxParts.push(`低点 ${lowPx.toFixed(2)}`);
            if (it.slot_kind !== "anchor" && lotShares >= 100) {
              botPxParts.push(`<span class="c-cyan">${lotShares}股</span>`);
            }

            const lightsArr = Array.isArray(it.aesthetic_lights) ? it.aesthetic_lights : [];
            const lightsHtml = lightsArr.length
              ? `<div class="aes-dots">${lightsArr.map((lg) => `<span class="aes-circle ${esc(lg.status)}" data-tip="${esc(`<b>${esc(lg.label)}</b><br/>${esc(lg.detail)}`)}"></span>`).join("")}</div>`
              : `<span class="c-muted">—</span>`;
            const rec = it.recognition;
            const recShort = rec && rec.badge === "高记忆老龙" ? "老龙" : rec && rec.badge === "近期熟脸" ? "熟脸" : "";
            const recBadge = recShort
              ? `<span class="tag ${recShort === "老龙" ? "tag-amber" : "tag-muted"}" style="font-size:9.5px;padding:2px 4px;" data-tip="${esc(`<b>${esc(rec.badge)}</b><br/>近20日上榜 ${rec.mainline_hits_20d}次 · 近60日上榜 ${rec.mainline_hits_60d}次<br/>60日涨停 ${rec.limit_up_days_60d}日 · 最高 ${rec.max_streak_60d}板`)}">${recShort}</span>`
              : "";
            return `
              <tr>
                <td>${slotBadge(it)}</td>
                <td>
                  <div class="wl-cell-stock">
                    <span class="stock-name stock-xray-link" data-wl-modal-sym="${esc(st.security_id)}">${esc(st.security_name)}</span>
                    <span class="stock-code num">${esc(st.security_id.slice(0, 6))}</span>
                    ${recBadge}
                  </div>
                </td>
                <td>${lightsHtml}</td>
                <td class="num">
                  <div><b>${esc(stTxt)}</b> <span class="c-muted">· ${esc(ftTxt)}</span></div>
                  <div class="wl-cell-sub">5日<span class="${clsPct(r5Val)}">${fmtPct(r5Val, 0)}</span> · ${fmtYi(st.amount_billion_cny)}</div>
                </td>
                <td class="num">
                  <div style="white-space:nowrap;">${topPxParts.join(" · ") || "—"}</div>
                  <div class="wl-cell-sub">${botPxParts.join(" · ") || "—"}</div>
                </td>
                <td>
                  <div class="wl-cell-note" data-tip="${esc(it.note)}">${esc(shortNote(it))}</div>
                </td>
              </tr>
            `;
          })
          .join("");
        const trapTag = board.trap && board.trap.verdict === "healthy_divergence"
          ? `<span class="tag tag-cyan">健康分歧</span>`
          : `<span class="tag tag-ivory">排雷稳健</span>`;
        return `
          <div class="wl-board-block">
            <div class="wl-board-hdr">
              <div class="wl-board-hdr-left" data-wl-jump-board="${esc(boardKey(board))}">
                <span>#${board.rank} ${esc(board.board_name)}</span>
                ${trapTag}
              </div>
              <span class="pane-meta num">涨停 ${board.limit_up_count}家 · 成交 ${fmtYi(board.board_amount_billion_cny)} · 今日 ${fmtPct(board.board_ret)}</span>
            </div>
            <table class="wl-modal-table">
              <thead>
                <tr>
                  <th style="width:76px;">槽位</th>
                  <th style="width:176px;">标的</th>
                  <th style="width:66px;" data-tip="4个圆点依次为：共振 · 主动 · 承接 · 无雷">审美</th>
                  <th style="width:128px;">盘面</th>
                  <th style="width:214px;">次日价位锚点</th>
                  <th>早盘观察</th>
                </tr>
              </thead>
              <tbody>${rows}</tbody>
            </table>
          </div>
        `;
      })
      .join("");

    bodyEl.querySelectorAll("[data-wl-jump-board]").forEach((el) => {
      el.addEventListener("click", () => {
        closeWatchlistModal();
        selectBoard(el.dataset.wlJumpBoard);
      });
    });
  }
  bodyEl.querySelectorAll("[data-wl-modal-sym]").forEach((el) => {
    el.addEventListener("click", () => {
      closeWatchlistModal();
      openStockXray(el.dataset.wlModalSym);
    });
  });

  const bindCopy = (btnSel, items, label) => {
    const btn = $(btnSel);
    if (!btn) return;
    btn.onclick = async () => {
      if (!items.length) return;
      const txt = items.map((x) => x.stock.security_id.slice(0, 6)).join("\n");
      try {
        await navigator.clipboard.writeText(txt);
        btn.textContent = `已复制 ${items.length} 只`;
        setTimeout(() => { btn.textContent = label; }, 1600);
      } catch (_) {
        btn.textContent = "复制失败";
      }
    };
  };
  bindCopy("#btn-wl-copy-primary", primaryItems, "复制主力代码");
  bindCopy("#btn-wl-copy-all", allItems, "复制全部代码");

  backdrop.classList.remove("hidden");
}
