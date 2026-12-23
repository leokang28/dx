/**
 * Shared Dual-Track Single-Board Mainline Timeline SVG:
 *  - Upper track: Daily Board Turnover Bars + Heat Score Line (0-100)
 *  - Lower track: Daily Limit-Up (red) vs Broken Board (amber) paired bars + Max Streak (gold line)
 */
function renderBoardDualTimelineSvg(host, dates, board, opts = {}) {
  if (!host || !dates || !dates.length || !board) {
    if (host) host.innerHTML = `<div class="empty-hint">暂无轨迹数据</div>`;
    return;
  }
  const compact = Boolean(opts.compact);
  const W = compact ? 460 : 540;
  const H = compact ? 226 : 232;
  const m = { l: 34, r: 34, t: 18, b: 18 };
  const pw = W - m.l - m.r;
  const topH = compact ? 92 : 96;
  const botTop = m.t + topH + 22;
  const botH = H - botTop - m.b;
  const n = dates.length;
  const step = pw / Math.max(1, n);
  const volBw = Math.max(4, Math.min(14, step * 0.52));
  const subBw = Math.max(2.5, Math.min(7.5, step * 0.30));

  const cells = board.cells || [];
  const maxAmt = Math.max(100, ...cells.map((c) => (c ? c.amount_billion_cny || 0 : 0))) * 1.08;
  const maxLuBrk = Math.max(
    4,
    ...cells.map((c) => (c ? Math.max(c.limit_up_count || 0, c.broken_limit_up_count || 0) : 0))
  );
  const maxSt = Math.max(3, ...cells.map((c) => (c ? c.max_streak || 0 : 0)));

  const syHeat = (v) => m.t + ((100 - Math.max(0, Math.min(100, v))) / 100) * topH;
  const sySt = (v) => botTop + botH - (Math.min(maxSt, Math.max(0, v)) / maxSt) * botH;

  let svg = `
    <text x="${m.l}" y="11" fill="#d4d4d8" font-size="9.5" font-weight="600">${esc(board.board_name)} · 成交额(柱) &amp; 热度(线)</text>
    <text x="${W - m.r}" y="11" text-anchor="end" fill="#e5a93c" font-size="8.5" font-family="ui-monospace,monospace">峰${fmtYi(maxAmt / 1.08)}</text>
    <text x="${m.l}" y="${botTop - 6}" fill="#a1a1aa" font-size="9.5" font-weight="600">每日封板(红) vs 炸板(橙) &amp; 最高连板(金)</text>
    <text x="${W - m.r}" y="${botTop - 6}" text-anchor="end" fill="#fcd34d" font-size="8.5" font-family="ui-monospace,monospace">高${maxSt}板</text>
  `;
  [100, 75, 50].forEach((v) => {
    const py = syHeat(v);
    svg += `<line x1="${m.l}" y1="${py.toFixed(1)}" x2="${m.l + pw}" y2="${py.toFixed(1)}" stroke="rgba(255,255,255,0.06)" />`;
    svg += `<text x="${m.l - 4}" y="${(py + 3).toFixed(1)}" text-anchor="end" fill="#52525b" font-size="8" font-family="ui-monospace,monospace">${v}</text>`;
  });
  svg += `<line x1="${m.l}" y1="${(m.t + topH).toFixed(1)}" x2="${m.l + pw}" y2="${(m.t + topH).toFixed(1)}" stroke="rgba(255,255,255,0.08)" />`;
  svg += `<line x1="${m.l}" y1="${(botTop + botH).toFixed(1)}" x2="${m.l + pw}" y2="${(botTop + botH).toFixed(1)}" stroke="rgba(255,255,255,0.08)" />`;
  svg += `<text x="${m.l - 4}" y="${(botTop + 6).toFixed(1)}" text-anchor="end" fill="#71717a" font-size="8" font-family="ui-monospace,monospace">${maxLuBrk}</text>`;

  let heatPath = "";
  let stPath = "";
  const labelStep = Math.max(1, Math.floor(n / 5));

  cells.forEach((c, i) => {
    const cx = m.l + i * step + step / 2;
    const dt = dates[i].date;
    if (i === 0 || i === n - 1 || i % labelStep === 0) {
      svg += `<text x="${cx.toFixed(1)}" y="${H - 4}" text-anchor="middle" fill="#63636e" font-size="8.5" font-family="ui-monospace,monospace">${esc(dt.slice(5))}</text>`;
    }
    if (!c) {
      svg += `<circle cx="${cx.toFixed(1)}" cy="${(m.t + topH - 2).toFixed(1)}" r="1.4" fill="#27272a" />`;
      return;
    }
    const cy = syHeat(c.heat_score);
    heatPath += `${heatPath ? " L" : "M"}${cx.toFixed(1)},${cy.toFixed(1)}`;
    const vh = Math.max(2, ((c.amount_billion_cny || 0) / maxAmt) * topH * 0.85);
    const fill = c.heat_score >= 85 ? "#dc2626" : c.heat_score >= 75 ? "#ef4444" : "#e5a93c";

    const lu = c.limit_up_count || 0;
    const brk = c.broken_limit_up_count || 0;
    const luH = lu > 0 ? Math.max(2, (lu / maxLuBrk) * botH) : 0;
    const brkH = brk > 0 ? Math.max(2, (brk / maxLuBrk) * botH) : 0;

    const brkRateTxt = isNum(c.broken_board_rate) ? ` (${(c.broken_board_rate * 100).toFixed(0)}%)` : "";
    const breadthTxt = isNum(c.up_count) && isNum(c.traded_members) ? ` · 涨 ${c.up_count}/${c.traded_members}` : "";
    const trapTxt = c.trap_label ? `<br/><span style="color:${c.trap_verdict === "trap_warning" ? "#fcd34d" : "#7dd3fc"};">${c.trap_label}</span>` : "";
    const tip = esc(
      `<b>${board.board_name}</b> · ${dt} (#${c.rank})<br/>` +
        `热度 <b>${c.heat_score.toFixed(1)}</b> · 涨跌 ${fmtPct(c.board_ret)} · 偏离 ${fmtPct(c.weighted_excess_ret)}<br/>` +
        `成交 <b>${fmtYi(c.amount_billion_cny)}</b>${isNum(c.amount_ratio_20d) ? ` (${c.amount_ratio_20d.toFixed(1)}x)` : ""}${breadthTxt}<br/>` +
        `封板 <b style="color:#f87171;">${lu}家</b> · 炸板 <b style="color:#fbbf24;">${c.broken_limit_up_count ?? "—"}家</b>${brkRateTxt} · 高板 <b style="color:#fcd34d;">${c.max_streak ?? "—"}板</b>` +
        trapTxt +
        `<br/><span style="color:#a1a1aa;">点击跳转 ${dt} 复盘</span>`
    );

    // Upper: volume bar + heat dot
    svg += `<rect x="${(cx - volBw / 2).toFixed(1)}" y="${(m.t + topH - vh).toFixed(1)}" width="${volBw.toFixed(1)}" height="${vh.toFixed(1)}" fill="${fill}" fill-opacity="0.32" rx="1.5" />`;
    svg += `<circle cx="${cx.toFixed(1)}" cy="${cy.toFixed(1)}" r="3.1" fill="${fill}" stroke="#09090b" stroke-width="1" />`;

    // Lower: limit-up (red) & broken (amber) paired bars
    if (luH > 0) {
      svg += `<rect x="${(cx - subBw - 0.6).toFixed(1)}" y="${(botTop + botH - luH).toFixed(1)}" width="${subBw.toFixed(1)}" height="${luH.toFixed(1)}" fill="#ef4444" fill-opacity="0.86" rx="1" />`;
    }
    if (brkH > 0) {
      svg += `<rect x="${(cx + 0.6).toFixed(1)}" y="${(botTop + botH - brkH).toFixed(1)}" width="${subBw.toFixed(1)}" height="${brkH.toFixed(1)}" fill="#f59e0b" fill-opacity="0.86" rx="1" />`;
    }
    if (n <= 16 && (lu > 0 || brk > 0)) {
      const topBarY = botTop + botH - Math.max(luH, brkH) - 2;
      const lbl = brk > 0 ? `${lu}/${brk}` : `${lu}`;
      svg += `<text x="${cx.toFixed(1)}" y="${Math.max(botTop + 7, topBarY).toFixed(1)}" text-anchor="middle" fill="${brk >= lu && brk >= 2 ? "#fbbf24" : "#a1a1aa"}" font-size="7.5" font-family="ui-monospace,monospace">${lbl}</text>`;
    }

    if (isNum(c.max_streak) && c.max_streak >= 1) {
      const sy = sySt(c.max_streak);
      stPath += `${stPath ? " L" : "M"}${cx.toFixed(1)},${sy.toFixed(1)}`;
      if (c.max_streak >= 2) {
        svg += `<circle cx="${cx.toFixed(1)}" cy="${sy.toFixed(1)}" r="2.3" fill="#fcd34d" stroke="#09090b" stroke-width="0.7" />`;
      }
    }

    // Full-height invisible hover/click column for effortless mouseover
    svg += `<rect x="${(m.l + i * step).toFixed(1)}" y="${m.t}" width="${step.toFixed(1)}" height="${H - m.t - m.b}" fill="transparent" style="cursor:pointer;" data-tl-date="${esc(dt)}" data-tl-code="${esc(board.board_code)}" data-tip="${tip}" />`;
  });

  if (heatPath) {
    svg += `<path class="curve-path" pathLength="1" d="${heatPath}" fill="none" stroke="#f87171" stroke-width="1.9" stroke-linejoin="round" stroke-linecap="round" pointer-events="none" />`;
  }
  if (stPath) {
    svg += `<path d="${stPath}" fill="none" stroke="#fcd34d" stroke-width="1.3" stroke-dasharray="2.5 2" pointer-events="none" />`;
  }
  host.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid meet">${svg}</svg>`;
  host.querySelectorAll("[data-tl-date]").forEach((el) => {
    el.addEventListener("click", () => {
      jumpToDailyBoard(el.getAttribute("data-tl-date"), el.getAttribute("data-tl-code"));
    });
  });
}

function heatCellClass(score) {
  if (!isNum(score)) return "";
  if (score >= 85) return "filled lvl-4";
  if (score >= 75) return "filled lvl-3";
  if (score >= 60) return "filled lvl-2";
  return "filled lvl-1";
}

function renderRotationMatrix() {
  const data = state.rotationData;
  const host = $("#rotation-matrix-host");
  if (!data || !data.dates || !data.boards) return;

  const dates = data.dates;
  const boards = data.boards;
  const thCols = dates
    .map((d) => {
      const tip = esc(
        `<b>${d.date}</b><br/>涨 ${d.up_count} / 跌 ${d.down_count} · 涨停 ${d.limit_up_count}<br/>` +
          `全A等权 ${fmtPct(d.equal_weight_ret)} · 成交 ${fmtYi(d.total_amount_billion_cny)}<br/>主线#1: ${d.top_concept || "—"}`
      );
      const cls = isNum(d.equal_weight_ret) ? (d.equal_weight_ret >= 0.01 ? "c-up" : d.equal_weight_ret <= -0.01 ? "c-down" : "") : "";
      return `<th class="num ${cls}" data-tip="${tip}">${esc(d.date.slice(5))}</th>`;
    })
    .join("");

  const bodyRows = boards
    .map((b) => {
      const active = b.board_code === state.selectedRotationCode ? "active" : "";
      const tds = b.cells
        .map((cell, di) => {
          const dt = dates[di].date;
          if (!cell) {
            return `<td class="rot-cell" data-rot-code="${esc(b.board_code)}" data-rot-date="${esc(dt)}"></td>`;
          }
          const ldr = (cell.leaders || []).map((l) => `${l.security_name}(${fmtPct(l.daily_ret, 1)})`).join(" / ");
          const isTrap = cell.trap_verdict === "trap_warning";
          const isHealthyDiv = cell.trap_verdict === "healthy_divergence";
          const trapLine = isTrap
            ? `<br/><span style="color:#fcd34d;">⚠ ${cell.trap_label || "脉冲证伪·防一日游"}</span>`
            : isHealthyDiv
              ? `<br/><span style="color:#7dd3fc;">● ${cell.trap_label || "主线分歧·盯承接"}</span>`
              : "";
          const brkTip = isNum(cell.broken_limit_up_count) ? ` / 炸${cell.broken_limit_up_count}` : "";
          const stTip = isNum(cell.max_streak) && cell.max_streak >= 2 ? ` · 高${cell.max_streak}板` : "";
          const tip = esc(
            `<b>${b.board_name}</b> · ${dt} (#${cell.rank})<br/>` +
              `主线热度 <b>${cell.heat_score.toFixed(1)}</b> · 资金偏离 ${fmtPct(cell.weighted_excess_ret)}<br/>` +
              `等权 ${fmtPct(cell.board_ret)} · 成交 ${fmtYi(cell.amount_billion_cny)}${isNum(cell.amount_ratio_20d) ? ` (${cell.amount_ratio_20d.toFixed(1)}x)` : ""} · 停${cell.limit_up_count}${brkTip}${stTip}` +
              (ldr ? `<br/>核心: ${ldr}` : "") +
              trapLine +
              `<br/><span style="color:#a1a1aa;">双击或点击右侧跳转该日复盘</span>`
          );
          return `<td class="rot-cell num ${heatCellClass(cell.heat_score)} ${isTrap ? "has-trap" : ""}" data-rot-code="${esc(b.board_code)}" data-rot-date="${esc(dt)}" data-tip="${tip}">${Math.round(cell.heat_score)}</td>`;
        })
        .join("");
      const streakTag = (b.current_streak_days || 0) >= 2
        ? `<span class="c-up" style="margin-left:3px;font-size:10px;" data-tip="${esc(`当前连续在榜 ${b.current_streak_days} 天（窗口内最长连庄 ${b.max_consecutive_days} 天）`)}">${b.current_streak_days}连</span>`
        : (b.max_consecutive_days || 0) >= 4
          ? `<span class="c-cyan" style="margin-left:3px;font-size:10px;" data-tip="${esc(`窗口内曾走出 ${b.max_consecutive_days} 天连庄主线（孤立单日占比 ${isNum(b.one_day_trip_rate) ? (b.one_day_trip_rate * 100).toFixed(0) : 0}%）`)}">主线</span>`
          : "";
      const churnTag = b.is_fan_churn
        ? `<span class="c-amber" style="margin-left:3px;font-size:10px;" data-tip="${esc(`纯脉冲电风扇：孤立单日天数占比 ${(b.one_day_trip_rate * 100).toFixed(0)}%（${b.one_day_trip_count}/${b.active_days}天），窗口内最长连庄仅 ${b.max_consecutive_days} 天`)}">电风扇</span>`
        : "";
      return `
        <tr class="rot-row ${active}" data-rot-row="${esc(b.board_code)}">
          <td class="rot-td-name">
            <span class="rot-bname">${esc(b.board_name)}</span>
            <span class="rot-bstat num">${b.active_days}天</span>${streakTag}${churnTag}
          </td>
          ${tds}
        </tr>
      `;
    })
    .join("");

  host.innerHTML = `
    <table class="rot-table">
      <thead>
        <tr>
          <th class="rot-th-name">主线概念 / 上榜天数</th>
          ${thCols}
        </tr>
      </thead>
      <tbody>${bodyRows}</tbody>
    </table>
  `;

  host.querySelectorAll(".rot-row").forEach((tr) => {
    tr.addEventListener("click", () => {
      state.selectedRotationCode = tr.dataset.rotRow;
      host.querySelectorAll(".rot-row").forEach((r) => r.classList.toggle("active", r === tr));
      renderRotationDetail();
    });
  });
  host.querySelectorAll(".rot-cell.filled").forEach((td) => {
    td.addEventListener("dblclick", (e) => {
      e.stopPropagation();
      jumpToDailyBoard(td.dataset.rotDate, td.dataset.rotCode);
    });
  });
}

function renderRotationDetail() {
  const data = state.rotationData;
  if (!data) return;
  const board = (data.boards || []).find((b) => b.board_code === state.selectedRotationCode) || (data.boards || [])[0];
  if (!board) return;
  const dates = data.dates || [];

  const tripTag = board.is_fan_churn
    ? `<span class="tag tag-down" data-tip="按天数加权：孤立单日占比高且从未走出≥3天连庄，属纯电风扇脉冲">电风扇 ${(board.one_day_trip_rate * 100).toFixed(0)}%</span>`
    : (board.max_consecutive_days || 0) >= 3
      ? `<span class="tag tag-cyan" data-tip="窗口内最长连续在榜天数（孤立单日占比 ${isNum(board.one_day_trip_rate) ? (board.one_day_trip_rate * 100).toFixed(0) : 0}%）">最长${board.max_consecutive_days}连</span>`
      : isNum(board.one_day_trip_rate)
        ? `<span class="tag tag-muted" data-tip="按天数加权统计的孤立单日上榜占比">单日占比 ${(board.one_day_trip_rate * 100).toFixed(0)}%</span>`
        : "";
  $("#rot-detail-head").innerHTML = `
    <span class="pane-title">${esc(board.board_name)}</span>
    <span class="tag tag-up">上榜 ${board.active_days}/${dates.length} 天</span>
    <span class="tag tag-amber">前十 ${board.top10_days} 天 · 峰值 ${board.peak_heat.toFixed(1)}</span>
    ${tripTag}
  `;
  const latestActiveIdx = board.cells.reduce((acc, c, i) => (c ? i : acc), -1);
  const jumpDate = latestActiveIdx >= 0 ? dates[latestActiveIdx].date : (dates[dates.length - 1] && dates[dates.length - 1].date) || "";
  const jumpBtn = $("#btn-rot-jump-daily");
  if (jumpBtn) {
    jumpBtn.textContent = jumpDate ? `去 ${jumpDate.slice(5)} 复盘 →` : "去复盘 →";
    jumpBtn.onclick = () => jumpToDailyBoard(jumpDate, board.board_code);
  }

  $("#rot-detail-meta").textContent = `均热 ${board.avg_heat.toFixed(1)} · 前三 ${board.top3_days} 天`;
  renderRotationLifecycleSvg(dates, board);

  // Daily leader relay table (newest first)
  const rows = [];
  for (let i = dates.length - 1; i >= 0; i--) {
    const c = board.cells[i];
    if (!c) continue;
    const dt = dates[i].date;
    const chips = (c.leaders || [])
      .map((l) => {
        const lim = l.is_limit_up ? "★" : "";
        return `<button class="leader-chip-btn" data-xray-sym="${esc(l.security_id)}" title="透视 ${esc(l.security_name)}：当日${fmtPct(l.daily_ret, 1)} / 5日${fmtPct(l.ret_5d, 1)} / 额${fmtYi(l.amount_billion_cny)}">${lim}${esc(l.security_name)} <span class="num ${clsPct(l.ret_5d)}">${fmtPct(l.ret_5d, 0)}</span></button>`;
      })
      .join("");
    const brkStr = isNum(c.broken_limit_up_count) && c.broken_limit_up_count > 0
      ? `<span class="c-amber">/${c.broken_limit_up_count}炸</span>`
      : "";
    const stStr = isNum(c.max_streak) && c.max_streak >= 2
      ? ` <small class="c-amber">${c.max_streak}板</small>`
      : "";
    rows.push(`
      <tr>
        <td class="num"><span class="stock-xray-link" data-jump-date="${esc(dt)}" data-jump-code="${esc(board.board_code)}" title="跳转到该日复盘">${esc(dt.slice(5))}</span></td>
        <td class="tr num"><b class="${c.heat_score >= 80 ? "c-up" : "c-amber"}">${c.heat_score.toFixed(1)}</b> <small class="c-muted">#${c.rank}</small></td>
        <td class="tr num c-sub">${fmtYi(c.amount_billion_cny)}<small class="c-muted">${isNum(c.amount_ratio_20d) ? `·${c.amount_ratio_20d.toFixed(1)}x` : ""}</small></td>
        <td class="tr num"><span class="${c.limit_up_count > 0 ? "c-up" : "c-muted"}">${c.limit_up_count}</span>${brkStr}${stStr}</td>
        <td>${chips || "—"}</td>
      </tr>
    `);
  }

  const tbl = $("#rot-relay-table");
  tbl.innerHTML = rows.length
    ? `
      <table class="data-table">
        <thead>
          <tr>
            <th>日期</th>
            <th class="tr">热度·名次</th>
            <th class="tr">成交·量比</th>
            <th class="tr">封/炸·高板</th>
            <th>核心龙头接力 (5日涨跌)</th>
          </tr>
        </thead>
        <tbody>${rows.join("")}</tbody>
      </table>
    `
    : `<div class="empty-hint">该时间窗内无上榜记录</div>`;

  tbl.querySelectorAll("[data-xray-sym]").forEach((btn) => {
    btn.addEventListener("click", () => openStockXray(btn.dataset.xraySym));
  });
  tbl.querySelectorAll("[data-jump-date]").forEach((el) => {
    el.addEventListener("click", () => jumpToDailyBoard(el.dataset.jumpDate, el.dataset.jumpCode));
  });
}

function renderRotationLifecycleSvg(dates, board) {
  renderBoardDualTimelineSvg($("#rot-lifecycle-chart"), dates, board, { compact: false });
}
