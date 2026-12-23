function renderXrayKlineSvg(d) {
  const host = $("#xray-kline-chart");
  const allBars = d.kline_bars || [];
  if (!allBars.length) {
    host.innerHTML = `<div class="empty-hint">暂无近期日K线数据</div>`;
    return;
  }

  const viewKey = `${d.security_id}:${allBars.length}:${allBars[allBars.length - 1].session_date}`;
  if (state.xrayViewKey !== viewKey || state.xrayViewEnd <= state.xrayViewStart || state.xrayViewEnd > allBars.length) {
    state.xrayViewKey = viewKey;
    state.xrayViewStart = 0;
    state.xrayViewEnd = allBars.length;
  }
  const minWin = Math.min(12, allBars.length);
  let vStart = Math.max(0, Math.min(allBars.length - minWin, Math.trunc(state.xrayViewStart)));
  let vEnd = Math.max(vStart + minWin, Math.min(allBars.length, Math.trunc(state.xrayViewEnd)));
  state.xrayViewStart = vStart;
  state.xrayViewEnd = vEnd;

  const bars = allBars.slice(vStart, vEnd);
  const hitDates = new Map();
  for (const h of d.mainline_hits || []) {
    if (h && h.report_date && !hitDates.has(h.report_date)) {
      hitDates.set(h.report_date, h.board_name || "主线登榜");
    }
  }

  const W = 640;
  const H = 222;
  const m = { l: 46, r: 12, t: 14, b: 18 };
  const pw = W - m.l - m.r;
  const priceH = 132;
  const volTop = m.t + priceH + 10;
  const volH = H - volTop - m.b;

  const highs = bars.map((b) => b.high);
  const lows = bars.map((b) => b.low);
  const pMax = Math.max(...highs);
  const pMin = Math.min(...lows);
  const pad = Math.max((pMax - pMin) * 0.08, pMax * 0.015);
  const yHi = pMax + pad;
  const yLo = Math.max(0, pMin - pad);
  const maxAmt = Math.max(0.1, ...bars.map((b) => b.amount_billion_cny || 0));

  const step = pw / bars.length;
  const cw = Math.max(2.4, Math.min(12, step * 0.64));
  const syP = (v) => m.t + ((yHi - v) / Math.max(1e-6, yHi - yLo)) * priceH;

  let svg = "";
  [yHi, (yHi + yLo) / 2, yLo].forEach((pv) => {
    const py = syP(pv);
    svg += `<line x1="${m.l}" y1="${py.toFixed(1)}" x2="${m.l + pw}" y2="${py.toFixed(1)}" stroke="rgba(255,255,255,0.05)" />`;
    svg += `<text x="${m.l - 4}" y="${(py + 3).toFixed(1)}" text-anchor="end" fill="#52525b" font-size="8.5" font-family="ui-monospace,monospace">${pv.toFixed(2)}</text>`;
  });

  let ma5Path = "";
  let ma20Path = "";
  bars.forEach((b, i) => {
    const cx = m.l + i * step + step / 2;
    const up = b.close >= b.open;
    const color = b.is_limit_up_approx ? "#dc2626" : up ? "#ef4444" : "#10b981";
    const yTop = syP(Math.max(b.open, b.close));
    const yBot = syP(Math.min(b.open, b.close));
    const bodyH = Math.max(1.4, yBot - yTop);
    const hitBoard = hitDates.get(b.session_date);

    if (hitBoard) {
      svg += `<rect x="${(cx - step / 2).toFixed(1)}" y="${m.t}" width="${step.toFixed(1)}" height="${(volTop + volH - m.t).toFixed(1)}" fill="rgba(229,169,60,0.09)" />`;
      svg += `<polygon points="${cx.toFixed(1)},${(m.t + 1).toFixed(1)} ${(cx + 3).toFixed(1)},${(m.t + 5).toFixed(1)} ${cx.toFixed(1)},${(m.t + 9).toFixed(1)} ${(cx - 3).toFixed(1)},${(m.t + 5).toFixed(1)}" fill="#e5a93c" />`;
    }
    svg += `<line x1="${cx.toFixed(1)}" y1="${syP(b.high).toFixed(1)}" x2="${cx.toFixed(1)}" y2="${syP(b.low).toFixed(1)}" stroke="${color}" stroke-width="1" />`;
    svg += `<rect x="${(cx - cw / 2).toFixed(1)}" y="${yTop.toFixed(1)}" width="${cw.toFixed(1)}" height="${bodyH.toFixed(1)}" fill="${color}" fill-opacity="0.9" rx="0.8" />`;
    const vh = Math.max(1.5, ((b.amount_billion_cny || 0) / maxAmt) * volH);
    svg += `<rect x="${(cx - cw / 2).toFixed(1)}" y="${(volTop + volH - vh).toFixed(1)}" width="${cw.toFixed(1)}" height="${vh.toFixed(1)}" fill="${color}" fill-opacity="0.48" rx="0.8" />`;
    if (b.news_count > 0) {
      svg += `<circle cx="${cx.toFixed(1)}" cy="${Math.max(m.t + 4, syP(b.high) - 5).toFixed(1)}" r="3.1" fill="#38bdf8" stroke="#09090b" stroke-width="0.8" />`;
    }

    if (isNum(b.ma5)) ma5Path += `${ma5Path ? " L" : "M"}${cx.toFixed(1)},${syP(b.ma5).toFixed(1)}`;
    if (isNum(b.ma20)) ma20Path += `${ma20Path ? " L" : "M"}${cx.toFixed(1)},${syP(b.ma20).toFixed(1)}`;

    if (i === 0 || i === bars.length - 1 || i % Math.max(1, Math.floor(bars.length / 5)) === 0) {
      svg += `<text x="${cx.toFixed(1)}" y="${H - 4}" text-anchor="middle" fill="#63636e" font-size="8.5" font-family="ui-monospace,monospace">${esc(b.session_date.slice(5))}</text>`;
    }
  });

  if (ma20Path) svg += `<path d="${ma20Path}" fill="none" stroke="#60a5fa" stroke-width="1.2" stroke-opacity="0.78" pointer-events="none" />`;
  if (ma5Path) svg += `<path d="${ma5Path}" fill="none" stroke="#e5a93c" stroke-width="1.3" stroke-opacity="0.92" pointer-events="none" />`;

  // Dynamic Crosshair Group (updated smoothly on mousemove without re-rendering SVG)
  svg += `
    <g id="xray-xhair" style="display:none;pointer-events:none;">
      <line id="xray-xhair-v" x1="0" y1="${m.t}" x2="0" y2="${volTop + volH}" stroke="rgba(228,228,231,0.35)" stroke-dasharray="3,2" />
      <line id="xray-xhair-h" x1="${m.l}" y1="0" x2="${m.l + pw}" y2="0" stroke="rgba(228,228,231,0.28)" stroke-dasharray="3,2" />
      <circle id="xray-xhair-dot" cx="0" cy="0" r="3" fill="#e4e4e7" stroke="#09090b" stroke-width="1" />
    </g>
    <rect id="xray-kline-hit" x="${m.l}" y="${m.t}" width="${pw}" height="${volTop + volH - m.t}" fill="transparent" />
  `;

  const renderHudHtml = (b) => {
    const hitBoard = hitDates.get(b.session_date);
    return `
      <b class="num">${esc(b.session_date)}</b>
      <span class="num">开 ${b.open.toFixed(2)} 高 ${b.high.toFixed(2)} 低 ${b.low.toFixed(2)} 收 <b class="${clsPct(b.daily_ret)}">${b.close.toFixed(2)}</b></span>
      <span class="num ${clsPct(b.daily_ret)}">${fmtPct(b.daily_ret)}</span>
      <span class="num c-muted">额 ${fmtYi(b.amount_billion_cny)}${isNum(b.turnover) ? ` 换 ${b.turnover.toFixed(1)}%` : ""}</span>
      ${isNum(b.ma5) ? `<span class="num" style="color:#e5a93c;">M5 ${b.ma5.toFixed(2)}</span>` : ""}
      ${isNum(b.ma20) ? `<span class="num" style="color:#60a5fa;">M20 ${b.ma20.toFixed(2)}</span>` : ""}
      ${hitBoard ? `<span class="tag tag-amber">主线·${esc(hitBoard)}</span>` : ""}
      ${b.news_count > 0 ? `<span class="tag tag-cyan">催化${b.news_count}</span>` : ""}
    `;
  };

  const isZoomed = vStart > 0 || vEnd < allBars.length;
  host.innerHTML = `
    <div class="xray-kline-wrap">
      <div class="xray-kline-toolbar">
        <div class="xray-kline-hud" id="xray-kline-hud">${renderHudHtml(bars[bars.length - 1])}</div>
        <div class="xray-kline-ctrls">
          <span class="c-muted num" title="滚轮缩放 · 拖拽平移 · 双击重置">${bars.length}/${allBars.length}日</span>
          <button class="ctrl-btn ctrl-xs" id="btn-xk-zoom-in" title="放大局部K线">+</button>
          <button class="ctrl-btn ctrl-xs" id="btn-xk-zoom-out" title="缩小查看更多历史">-</button>
          ${isZoomed ? `<button class="ctrl-btn ctrl-xs" id="btn-xk-reset" title="重置为完整区间">重置</button>` : ""}
        </div>
      </div>
      <div class="xray-kline-svg-box" id="xray-kline-svg-box">
        <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none">${svg}</svg>
      </div>
    </div>
  `;

  const applyZoom = (scaleFactor, anchorRatio = 0.5) => {
    const curLen = vEnd - vStart;
    const nextLen = Math.max(minWin, Math.min(allBars.length, Math.round(curLen * scaleFactor)));
    if (nextLen === curLen) return;
    const anchorIdx = vStart + curLen * anchorRatio;
    let ns = Math.round(anchorIdx - nextLen * anchorRatio);
    ns = Math.max(0, Math.min(allBars.length - nextLen, ns));
    state.xrayViewStart = ns;
    state.xrayViewEnd = ns + nextLen;
    renderXrayKlineSvg(d);
  };

  const zIn = $("#btn-xk-zoom-in");
  if (zIn) zIn.addEventListener("click", () => applyZoom(0.7, 0.8));
  const zOut = $("#btn-xk-zoom-out");
  if (zOut) zOut.addEventListener("click", () => applyZoom(1.4, 0.8));
  const zReset = $("#btn-xk-reset");
  if (zReset) {
    zReset.addEventListener("click", () => {
      state.xrayViewStart = 0;
      state.xrayViewEnd = allBars.length;
      renderXrayKlineSvg(d);
    });
  }

  const svgBox = $("#xray-kline-svg-box");
  const svgEl = svgBox && svgBox.querySelector("svg");
  const hudEl = $("#xray-kline-hud");
  const xhair = $("#xray-xhair");
  const xhairV = $("#xray-xhair-v");
  const xhairH = $("#xray-xhair-h");
  const xhairDot = $("#xray-xhair-dot");
  if (!svgEl || !hudEl || !xhair) return;

  if (xrayDragState) svgBox.classList.add("dragging");

  const clientToPlotX = (clientX) => {
    const rect = svgEl.getBoundingClientRect();
    if (!rect.width) return 0;
    return ((clientX - rect.left) / rect.width) * W;
  };

  svgEl.addEventListener("mousemove", (e) => {
    if (xrayDragState) {
      const rect = svgEl.getBoundingClientRect();
      if (!rect.width) return;
      const dxPx = e.clientX - xrayDragState.originX;
      const pxPerBar = (rect.width * (pw / W)) / Math.max(1, xrayDragState.len);
      const shiftBars = Math.round(-dxPx / Math.max(2, pxPerBar));
      const ns = Math.max(0, Math.min(allBars.length - xrayDragState.len, xrayDragState.startIdx + shiftBars));
      if (ns !== state.xrayViewStart) {
        state.xrayViewStart = ns;
        state.xrayViewEnd = ns + xrayDragState.len;
        renderXrayKlineSvg(d);
      }
      return;
    }
    const px = clientToPlotX(e.clientX);
    const idx = Math.max(0, Math.min(bars.length - 1, Math.floor((px - m.l) / step)));
    const b = bars[idx];
    if (!b) return;
    const cx = m.l + idx * step + step / 2;
    const cy = syP(b.close);
    xhair.style.display = "block";
    xhairV.setAttribute("x1", cx.toFixed(1));
    xhairV.setAttribute("x2", cx.toFixed(1));
    xhairH.setAttribute("y1", cy.toFixed(1));
    xhairH.setAttribute("y2", cy.toFixed(1));
    xhairDot.setAttribute("cx", cx.toFixed(1));
    xhairDot.setAttribute("cy", cy.toFixed(1));
    hudEl.innerHTML = renderHudHtml(b);
  });

  svgEl.addEventListener("mouseleave", () => {
    if (!xrayDragState) {
      xhair.style.display = "none";
      hudEl.innerHTML = renderHudHtml(bars[bars.length - 1]);
    }
  });

  svgEl.addEventListener("mousedown", (e) => {
    if (e.button !== 0 || bars.length >= allBars.length) return;
    xrayDragState = {
      originX: e.clientX,
      startIdx: vStart,
      len: vEnd - vStart,
    };
    svgBox.classList.add("dragging");
  });

  svgEl.addEventListener("dblclick", () => {
    xrayDragState = null;
    state.xrayViewStart = 0;
    state.xrayViewEnd = allBars.length;
    renderXrayKlineSvg(d);
  });

  svgEl.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      const px = clientToPlotX(e.clientX);
      const ratio = Math.max(0, Math.min(1, (px - m.l) / pw));
      applyZoom(e.deltaY > 0 ? 1.25 : 0.8, ratio);
    },
    { passive: false }
  );
}

function renderXrayNews(d) {
  const host = $("#xray-news-list");
  const all = d.news_items || [];
  const shown = state.xrayNewsFilter === "direct" ? all.filter((n) => !n.is_recap) : all;
  $("#xray-news-meta").textContent = `${shown.length}/${all.length} 条`;
  if (!shown.length) {
    host.innerHTML = `<div class="empty-hint">近期暂无${state.xrayNewsFilter === "direct" ? "直接公告/催化" : ""}新闻（可切换「全部」查看复盘汇总）</div>`;
    return;
  }
  host.innerHTML = shown
    .map((n, i) => {
      const lvlCls = n.level === "B" ? "tag-up" : "tag-muted";
      const recapTag = n.is_recap ? `<span class="tag tag-muted">复盘汇总</span>` : `<span class="tag tag-amber">催化</span>`;
      return `
        <article class="news-item" style="animation-delay:${Math.min(i * 18, 220)}ms;">
          <div class="news-top">
            <div class="news-top-left">
              ${recapTag}
              <span class="tag ${lvlCls}">${esc(n.level)}级</span>
              ${n.primary_topic ? `<span class="tag tag-muted">${esc(n.primary_topic)}</span>` : ""}
              <span class="news-time num">${esc(n.published_at_shanghai.slice(5, 16))}</span>
            </div>
            <button class="similar-btn" data-xray-sim-idx="${i}" title="在历史财联社新闻库中检索类似催化">历史类似</button>
          </div>
          <div class="news-title">${esc(n.title)}</div>
          ${n.content_excerpt && n.content_excerpt !== n.title ? `<div class="news-excerpt">${esc(n.content_excerpt)}</div>` : ""}
        </article>
      `;
    })
    .join("");

  host.querySelectorAll("[data-xray-sim-idx]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      const item = shown[Number(btn.dataset.xraySimIdx)];
      if (item) openSimilarNewsModal(item);
    });
  });
}
