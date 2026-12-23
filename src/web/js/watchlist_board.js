// Next-day watchlist selector (prefers backend single-source-of-truth `next_day_watchlist`),
// intraday ignition timeline, board strip, and global modal.
function selectBoardWatchlist(board) {
  if (!board || !Array.isArray(board.top_stocks) || !board.top_stocks.length) return [];
  const stocks = board.top_stocks;
  // Prefer backend single-source-of-truth picks whenever this board is in `next_day_watchlist`.
  const backendList = state.brief && Array.isArray(state.brief.next_day_watchlist) ? state.brief.next_day_watchlist : null;
  if (backendList && backendList.length) {
    const byId = new Map(stocks.map((s) => [s.security_id, s]));
    const matched = backendList
      .filter((w) => w.board_name === board.board_name)
      .map((w) => ({
        slot_kind: w.slot_kind,
        slot_label: w.slot_label,
        stock: byId.get(w.security_id) || {
          security_id: w.security_id,
          security_name: w.security_name,
          close: w.close_px,
          daily_ret: null,
          ret_5d: isNum(w.ret_5d_bps) ? w.ret_5d_bps / 10000 : null,
          amount_billion_cny: isNum(w.amount_billion_cny_x10) ? w.amount_billion_cny_x10 / 10 : 0,
          first_seal_time: w.first_seal_time || null,
          turnover_pct: w.turnover_pct,
        },
        board_name: board.board_name,
        board_code: board.board_code,
        streak: w.streak_days || 0,
        note: w.watch_note || "",
      }));
    if (matched.length) return matched;
  }
  const out = [];
  const used = new Set();

  const wlPol = getActivePolicy().watchlist;
  const nonSt = (s) => !String(s.security_name || "").includes("ST");
  const isLate = (s) =>
    s.seal_quality === "late_raid" ||
    Boolean(s.first_seal_time && s.first_seal_time >= wlPol.lateRaidCutoff) ||
    Boolean(s.last_seal_time && s.last_seal_time >= wlPol.lateRaidCutoff);
  const isMessy = (s) =>
    (isNum(s.open_board_count) && s.open_board_count > wlPol.maxOpenBoardCount) ||
    s.turnover_health === "爆量分歧" ||
    s.turnover_health === "突发爆量" ||
    s.turnover_health === "高位强换手";
  const isEarly = (s) =>
    !isLate(s) && !isMessy(s) && Boolean(s.first_seal_time && s.first_seal_time <= wlPol.earlySealCutoff);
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
    if (s.theme_evidence === "independent") return false;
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
      if (isNum(anchorPick.open_board_count) && anchorPick.open_board_count > wlPol.maxOpenBoardCount) flags.push(`${anchorPick.open_board_count}炸`);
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
  if (primaries.some((s) => (s.amount_billion_cny || 0) >= wlPol.minPrimaryAmountYi)) {
    primaries = primaries.filter((s) => (s.amount_billion_cny || 0) >= wlPol.minPrimaryAmountYi);
  }
  const sealBucket = (s) => {
    const t = s.first_seal_time;
    if (!t) return 3;
    if (t <= "09:40") return 0;
    if (t <= wlPol.earlySealCutoff) return 1;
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
  const wlPol = getActivePolicy().watchlist;
  const kindOf = (s) => {
    if (s.is_one_word || s.seal_quality === "one_word") return "one_word";
    if (s.seal_quality === "late_raid" || s.first_seal_time >= wlPol.lateRaidCutoff || (s.last_seal_time && s.last_seal_time >= wlPol.lateRaidCutoff)) return "late_raid";
    if (s.seal_quality === "re_sealed_divergence" || (isNum(s.open_board_count) && s.open_board_count >= 2)) return "divergence";
    if (s.first_seal_time <= wlPol.earlySealCutoff) return "early";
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
    late_raid: `尾盘/回封(≥${wlPol.lateRaidCutoff})`,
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
      <span class="wl-strip-title">明日重点盯盘 <span class="c-muted num">(${picks.length}只 · 强封核心与风向高标 · 仅${esc(getActivePolicy().charterAudit.buyWindowStart)}-${esc(getActivePolicy().charterAudit.buyWindowEnd)}确认)</span></span>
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
