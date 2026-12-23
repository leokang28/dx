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
      <span class="c-sub">主买 <b>${esc(getActivePolicy().charterAudit.buyWindowStart)}–${esc(getActivePolicy().charterAudit.buyWindowEnd)}</b></span>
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
