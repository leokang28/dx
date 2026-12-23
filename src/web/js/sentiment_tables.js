function renderSentimentLadder(s) {
  const host = $("#sent-ladder-host");
  const isBroken = state.ladderMode === "broken";
  const list = isBroken ? (s.broken_high_stocks || []) : (s.ladder_stocks || []);
  $("#sent-ladder-meta").textContent = isBroken
    ? `断板 ${list.length} 只 · 均值 ${fmtPct(s.broken_high_streak_avg_ret, 1)}`
    : `连板 ${s.continuous_board_count} 只 · 首板 ${s.first_board_count} 只`;

  if (!list.length) {
    host.innerHTML = `<div class="empty-hint">${isBroken ? "今日无昨日高标断板记录" : "今日无 2 连板及以上标的（情绪偏弱）"}</div>`;
    return;
  }

  // Group by streak_days descending
  const groups = new Map();
  for (const st of list) {
    const k = st.streak_days || 2;
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k).push(st);
  }
  const tiers = Array.from(groups.entries()).sort((a, b) => b[0] - a[0]);
  const topTier = tiers[0][0];

  const evBadge = (ev) => {
    if (ev === "news_peer" || ev === "news_direct") return `<span class="ev-dot ev-news" title="盘中/复盘快讯直接点名归属">讯</span>`;
    if (ev === "dual_resonance") return `<span class="ev-dot ev-news" title="双线独立同伴共振（跨主线合力驱动）">双</span>`;
    if (ev === "time_peer") return `<span class="ev-dot ev-peer" title="时间邻居同步封板+同伴共振">时</span>`;
    if (ev === "peer_resonance") return `<span class="ev-dot ev-peer" title="扣除自身后同板块同伴涨停/大涨共振">振</span>`;
    if (ev === "independent") return `<span class="ev-dot ev-ind" title="关联板块同伴无涨停共振，属独立逻辑">独</span>`;
    return "";
  };

  let campsHtml = "";
  const hasDyn = !!(s.theme_clusters && s.theme_clusters.length);
  const hasSw = !!(s.ladder_camps && s.ladder_camps.length);
  if (!isBroken && (hasDyn || hasSw)) {
    const mode = state.campMode === "sw" || !hasDyn ? "sw" : "dynamic";
    let cards = "";
    let note = "";
    if (mode === "dynamic") {
      note = "讯=快讯直证 · 振=同伴共振 · 独=独立逻辑（零重复计数，点击题材跳转复盘）";
      const allBoards = getAllBriefBoardsMap();
      cards = s.theme_clusters
        .map((c) => {
          const clickable = c.board_code && allBoards.has(`cls_concept:${c.board_code}`);
          const hiCls = c.is_independent
            ? "camp-indep"
            : c.count_3plus >= 2 || (c.count_3plus >= 1 && c.board_limit_up_count >= 4)
              ? "camp-hot"
              : "";
          const barW = Math.max(8, Math.min(100, Math.round((c.share_3plus && c.count_3plus > 0 ? c.share_3plus : c.share_2plus) * 100)));
          const tip = esc(
            `<b>${c.theme_name}</b>${c.is_independent ? "（同伴无涨停共振·独立连板汇总）" : "（动态三层归因主线）"}<br/>` +
              `连板：3板+ ${c.count_3plus}只 · 2板+ ${c.count_2plus}只 · 最高 ${c.max_streak}板<br/>` +
              (!c.is_independent
                ? `板块全景：今日涨停 ${c.board_limit_up_count}家${isNum(c.board_heat_score) ? ` · 热度 ${c.board_heat_score.toFixed(0)}` : ""}${isNum(c.board_ret) ? ` · 涨跌 ${fmtPct(c.board_ret, 1)}` : ""}<br/>`
                : "") +
              `3板+无异动压制 ${c.safe_high_count}只 · 一字顶板 ${c.one_word_count}只 · 连板成交 ${fmtYi(c.total_amount_yi)}<br/>` +
              `代表：${(c.top_leaders || []).join(" / ")}` +
              (clickable ? `<br/><span style="color:#fcd34d;">点击切换至「今日复盘」查看该板块</span>` : "")
          );
          const metaRight = !c.is_independent
            ? `<span class="c-sub num">停${c.board_limit_up_count}${isNum(c.board_heat_score) ? `·热${c.board_heat_score.toFixed(0)}` : ""}</span>`
            : `<span class="c-muted">无板块共振</span>`;
          return `
            <div class="camp-card ${hiCls} ${clickable ? "camp-link" : ""}" ${clickable ? `data-jump-board="cls_concept:${esc(c.board_code)}"` : ""} data-tip="${tip}">
              <div class="camp-top">
                <span class="camp-name">${esc(c.theme_name)}</span>
                <span class="camp-stat num">${c.count_3plus > 0 ? `3+<b>${c.count_3plus}</b>/` : ""}2+${c.count_2plus}·高${c.max_streak}板</span>
              </div>
              <div class="camp-bar-bg"><div class="camp-bar-fill" style="width:${barW}%;"></div></div>
              <div class="camp-sub">
                <span>${esc((c.top_leaders || []).slice(0, 2).join(" · "))}</span>
                ${metaRight}
              </div>
            </div>
          `;
        })
        .join("");
    } else {
      note = "按申万官方主营行业归类（跨界炒作题材可能偏离主营，请切回「动态题材」核对）";
      const total3p = s.ladder_camps.reduce((acc, c) => acc + (c.count_3plus || 0), 0);
      cards = s.ladder_camps
        .map((c) => {
          const pct3 = total3p > 0 && isNum(c.share_3plus) ? `${(c.share_3plus * 100).toFixed(0)}%` : null;
          const pct2 = `${((c.share_2plus || 0) * 100).toFixed(0)}%`;
          const barW = Math.max(8, Math.min(100, Math.round((total3p > 0 && c.count_3plus > 0 ? c.share_3plus : c.share_2plus) * 100)));
          const hiCls = c.count_3plus >= 2 && c.safe_high_count >= 2 ? "camp-hot" : "";
          const tip = esc(
            `<b>${c.camp_name}</b>（申万官方一级行业主营归类）<br/>` +
              `3板+：${c.count_3plus}只${pct3 ? ` (占全市场${pct3})` : ""} · 2板+：${c.count_2plus}只 (占${pct2})<br/>` +
              `最高 ${c.max_streak}板 · 3板+无异动压制 ${c.safe_high_count}只 · 一字顶板 ${c.one_word_count}只<br/>` +
              `连板总成交 ${fmtYi(c.total_amount_yi)}<br/>` +
              `代表：${(c.top_leaders || []).join(" / ")}`
          );
          return `
            <div class="camp-card ${hiCls}" data-tip="${tip}">
              <div class="camp-top">
                <span class="camp-name">${esc(c.camp_name)}</span>
                <span class="camp-stat num">${c.count_3plus > 0 ? `3板+<b>${c.count_3plus}</b>/` : ""}2板+${c.count_2plus} · 高${c.max_streak}板</span>
              </div>
              <div class="camp-bar-bg"><div class="camp-bar-fill" style="width:${barW}%;"></div></div>
              <div class="camp-sub">
                <span>${esc((c.top_leaders || []).slice(0, 2).join(" · "))}</span>
                ${c.safe_high_count > 0 ? `<span class="c-amber">无异动×${c.safe_high_count}</span>` : ""}
              </div>
            </div>
          `;
        })
        .join("");
    }
    campsHtml = `
      <div class="ladder-camps-box">
        <div class="ladder-camps-head">
          <div class="seg-track seg-compact" id="sent-camp-toggle">
            ${hasDyn ? `<button class="seg ${mode === "dynamic" ? "active" : ""}" data-cmode="dynamic">动态题材阵营</button>` : ""}
            ${hasSw ? `<button class="seg ${mode === "sw" ? "active" : ""}" data-cmode="sw">申万主营大类</button>` : ""}
          </div>
          <span class="pane-meta">${note}</span>
        </div>
        <div class="ladder-camps-grid">${cards}</div>
      </div>
    `;
  }

  host.innerHTML = campsHtml + tiers
    .map(([streak, items]) => {
      const chips = items
        .map((st) => {
          const anomWarn = st.anomaly_status === "triggered" || st.anomaly_status === "imminent";
          const anomTip = st.anomaly_status !== "safe"
            ? `<br/><span style="color:#fcd34d;">10日偏离 ${fmtPct(st.dev_10d, 1)} · 30日偏离 ${fmtPct(st.dev_30d, 1)} · 明日空间 ${fmtPct(Math.min(st.next_day_headroom_10d ?? 9, st.next_day_headroom_30d ?? 9), 1)}</span>`
            : "";
          const owGuide = !isBroken && st.is_one_word && streak >= 3
            ? `<br/><span style="color:#7dd3fc;">一字情绪风向标：重点盯次日竞价封单强度与同题材补涨带动（非直接追高买点）</span>`
            : "";
          const dynTheme = st.primary_theme || (st.concepts || [])[0] || st.sw_industry || "";
          const microLine = st.first_seal_time || isNum(st.turnover_pct) || isNum(st.float_cap_yi)
            ? `<br/>${st.first_seal_time ? `首封 ${st.first_seal_time}${st.open_board_count > 0 ? `(${st.open_board_count}炸)` : ""}` : ""}${isNum(st.turnover_pct) ? `${st.first_seal_time ? " · " : ""}换手 ${st.turnover_pct.toFixed(1)}%` : ""}${isNum(st.float_cap_yi) ? ` · 流通 ${fmtYi(st.float_cap_yi)}` : ""}${st.turnover_health ? ` · ${st.turnover_health}` : ""}`
            : "";
          const tip = esc(
            `<b>${st.security_name}</b> (${st.security_id}) · ${isBroken ? `昨${streak}板今断板` : `${streak}连板${st.is_one_word ? "·一字顶板" : ""}`}<br/>` +
              `今日 ${fmtPct(st.daily_ret)} · 成交 ${fmtYi(st.amount_billion_cny)}` +
              (st.sw_industry ? ` · 申万主营 ${st.sw_industry}` : "") +
              microLine +
              (st.primary_theme ? `<br/>当日动态归因：<b>${st.primary_theme}</b>${st.theme_evidence_detail ? ` (${st.theme_evidence_detail})` : ""}` : "") +
              (st.concepts && st.concepts.length ? `<br/>关联概念：${st.concepts.join(" · ")}` : "") +
              owGuide +
              anomTip
          );
          const sealSub = !isBroken && st.first_seal_time ? `<span class="num c-muted" style="font-size:9.5px;">${esc(st.first_seal_time)}</span>` : "";
          const sub = isBroken
            ? `<span class="num ${clsPct(st.daily_ret)}">${fmtPct(st.daily_ret, 1)}</span>`
            : `${evBadge(st.theme_evidence)}<span class="c-muted" style="font-size:10.5px;">${esc(dynTheme || fmtYi(st.amount_billion_cny))}</span>${sealSub}`;
          const warnDot = anomWarn ? `<span class="c-up">!</span>` : "";
          const owTag = !isBroken && st.is_one_word ? `<span class="c-amber" style="font-size:9.5px;">一字</span>` : "";
          return `<button class="ladder-chip ${anomWarn ? "anom-warn" : ""}" data-xray-sym="${esc(st.security_id)}" data-tip="${tip}">${warnDot}<b>${esc(st.security_name)}</b>${owTag} ${sub}</button>`;
        })
        .join("");
      return `
        <div class="ladder-tier">
          <span class="ladder-badge num ${!isBroken && streak === topTier ? "top" : ""}">${isBroken ? `昨${streak}板` : `${streak}板`}</span>
          <div class="ladder-chips">${chips}</div>
        </div>
      `;
    })
    .join("");

  host.querySelectorAll("#sent-camp-toggle .seg").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.campMode = btn.dataset.cmode;
      renderSentimentLadder(s);
    });
  });
  host.querySelectorAll("[data-jump-board]").forEach((card) => {
    card.addEventListener("click", () => {
      const key = card.dataset.jumpBoard;
      state.rankMode = "hot";
      $$("#rank-mode-tabs .seg").forEach((b) => b.classList.toggle("active", b.dataset.mode === "hot"));
      switchTab("daily");
      renderConceptRank();
      selectBoard(key);
    });
  });
  host.querySelectorAll("[data-xray-sym]").forEach((btn) => {
    btn.addEventListener("click", () => openStockXray(btn.dataset.xraySym));
  });
}

function renderSentimentAnomaly(s) {
  const host = $("#sent-anomaly-table");
  const items = s.anomaly_watch || [];
  const redCnt = items.filter((x) => x.anomaly.status === "triggered" || x.anomaly.status === "imminent").length;
  $("#sent-anomaly-meta").textContent = `${redCnt} 只临近/触线 · 共 ${items.length} 只监控`;

  if (!items.length) {
    host.innerHTML = `<div class="empty-hint">全市场暂无临近 10日(+100%) / 30日(+200%) 严重异动红线的标的</div>`;
    return;
  }

  const rows = items
    .map((it) => {
      const a = it.anomaly;
      const stCls = a.status === "triggered" ? "tag-up" : a.status === "imminent" ? "tag-amber" : "tag-muted";
      const hr = a.next_day_min_headroom;
      const hrCls = !isNum(hr) ? "c-muted" : hr <= 0.11 ? "c-up" : hr <= 0.22 ? "c-amber" : "c-sub";
      const tip = esc(
        `<b>${it.security_name}</b> (${it.security_id}) · 基准 ${a.benchmark_code}${a.benchmark_approx ? " (近似)" : " (官方)"}<br/>` +
          `10日偏离 ${fmtPct(a.dev_10d, 1)}（明日空间 ${fmtPct(a.next_day_headroom_10d, 1)}）<br/>` +
          `30日偏离 ${fmtPct(a.dev_30d, 1)}（明日空间 ${fmtPct(a.next_day_headroom_30d, 1)}）`
      );
      return `
        <tr data-tip="${tip}">
          <td>
            <div class="stock-cell">
              <span class="stock-name stock-xray-link" data-xray-sym="${esc(it.security_id)}">${esc(it.security_name)}</span>
              ${it.streak_days >= 2 ? `<span class="tag tag-up">${it.streak_days}板</span>` : ""}
              <span class="tag ${stCls}">${esc(a.status_label)}</span>
            </div>
          </td>
          <td class="tr num ${a.dev_10d >= 0.9 ? "c-up" : "c-sub"}">${fmtPct(a.dev_10d, 1)}</td>
          <td class="tr num ${a.dev_30d >= 1.8 ? "c-up" : "c-sub"}">${fmtPct(a.dev_30d, 1)}</td>
          <td class="tr num ${hrCls}" style="font-weight:700;">${isNum(hr) ? (hr <= 0 ? "已超线" : fmtPct(hr, 1)) : "—"}</td>
          <td class="c-muted" style="font-size:11px;max-width:96px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(it.primary_theme || (it.concepts || [])[0] || fmtYi(it.amount_billion_cny))}</td>
        </tr>
      `;
    })
    .join("");

  host.innerHTML = `
    <table class="data-table">
      <thead>
        <tr>
          <th>标的 · 异动状态</th>
          <th class="tr">10日偏离</th>
          <th class="tr">30日偏离</th>
          <th class="tr" title="按明日滚动窗口计算的距红线剩余安全涨幅">明日空间</th>
          <th>概念</th>
        </tr>
      </thead>
      <tbody>${rows}</tbody>
    </table>
  `;
  host.querySelectorAll("[data-xray-sym]").forEach((el) => {
    el.addEventListener("click", () => openStockXray(el.dataset.xraySym));
  });
}

function renderSentimentBigLoss(s) {
  const host = $("#sent-bigloss-table");
  const items = s.big_loss_stocks || [];
  $("#sent-bigloss-meta").textContent = `全市场大面 ${s.big_loss_count} 家 · 炸板 ${s.broken_limit_up_count} 家`;

  if (!items.length) {
    host.innerHTML = `<div class="empty-hint">今日无显著日内大面/炸板回落标的</div>`;
    return;
  }

  const rows = items
    .map((it) => `
      <tr>
        <td>
          <div class="stock-cell">
            <span class="stock-name stock-xray-link" data-xray-sym="${esc(it.security_id)}">${esc(it.security_name)}</span>
            ${it.touched_limit_up ? `<span class="tag tag-down">炸板</span>` : ""}
            <span class="stock-code num">${esc(it.security_id.slice(0, 6))}</span>
          </div>
        </td>
        <td class="tr num c-down" style="font-weight:700;">${fmtPct(it.intraday_drawdown, 1)}</td>
        <td class="tr num ${clsPct(it.daily_ret)}">${fmtPct(it.daily_ret, 1)}</td>
        <td class="tr num c-muted">${fmtYi(it.amount_billion_cny)}</td>
        <td class="c-muted" style="font-size:11px;max-width:96px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(it.primary_theme || (it.concepts || [])[0] || "—")}</td>
      </tr>
    `)
    .join("");

  host.innerHTML = `
    <table class="data-table">
      <thead>
        <tr>
          <th>标的</th>
          <th class="tr">最高回落</th>
          <th class="tr">收盘涨跌</th>
          <th class="tr">成交额</th>
          <th>所属概念</th>
        </tr>
      </thead>
      <tbody>${rows}</tbody>
    </table>
  `;
  host.querySelectorAll("[data-xray-sym]").forEach((el) => {
    el.addEventListener("click", () => openStockXray(el.dataset.xraySym));
  });
}
