// Tab 2: Sentiment cycle SVG, consecutive board ladder, anomaly radar, and big-loss monitor.
// ==================== TAB 2: 情绪·异动 (Sentiment Cycle, Ladder, Big-Loss & 10/30d Anomaly) ====================
function renderSentimentTab() {
  const b = state.brief;
  const s = b && b.sentiment;
  if (!s) {
    $("#sent-stage-wrap").innerHTML = `<span class="tag tag-muted">暂无情绪数据</span>`;
    $("#sent-ribbon-kpis").innerHTML = "";
    $("#sent-ladder-host").innerHTML = `<div class="empty-hint">该日期复盘未包含情绪周期明细（刷新最新日期查看）</div>`;
    $("#sent-anomaly-table").innerHTML = `<div class="empty-hint">暂无异动监控数据</div>`;
    $("#sent-bigloss-table").innerHTML = `<div class="empty-hint">暂无大面监控数据</div>`;
    if (state.rotationData) renderSentimentCycleSvg(state.rotationData.dates || []);
    return;
  }

  const ml = b && b.macro_lights;
  const sentLightsHtml = ml
    ? `<span class="tag ${volLightClass(ml.volume)}" data-tip="${esc(ml.volume.detail)}">量能·${esc(ml.volume.label)}</span>` +
      `<span class="tag ${emoLightClass(ml.emotion)}" data-tip="${esc(ml.emotion.detail)}">情绪·${esc(ml.emotion.label)}</span>` +
      `<span class="tag ${mainLightClass(ml.mainline)}" data-tip="${esc(ml.mainline.detail)}">主线·${esc(ml.mainline.label)}</span>`
    : `<span class="tag ${stageTagClass(s.sentiment_stage)}" data-tip="${esc(s.sentiment_stage_reason)}">${esc(s.sentiment_stage)}</span>`;
  const confirmTag = ml && ml.stage_confirmed_days > 0
    ? `<span class="tag ${ml.stage_confirmed_days >= 2 ? "tag-ivory" : "tag-amber"}" data-tip="${esc(`情绪阶段「${s.sentiment_stage}」已连续保持 ${ml.stage_confirmed_days} 个交易日（RFC-0012 2日确认滞后提示）`)}">${ml.stage_confirmed_days >= 2 ? `阶段已确认·${ml.stage_confirmed_days}日` : esc(ml.stage_confirmation_label || "新切换·待次日确认")}</span>`
    : "";
  $("#sent-stage-wrap").innerHTML = `
    ${sentLightsHtml}
    ${confirmTag}
    <span class="pane-meta" data-tip="${esc(`同期阶段：${s.sentiment_stage} · ${s.sentiment_stage_reason}`)}">${esc(b.report_date)}</span>
  `;
  const repairPair = isNum(s.prev_broken_repair_rate)
    ? `<div class="stat-pair" data-tip="${esc(`昨日炸板股今日翻红修复率 ${fmtPlainPct(s.prev_broken_repair_rate, 0)} · 均涨 ${fmtPct(s.prev_broken_avg_ret, 1)}${isNum(s.prev_high_broken_rebound_rate) ? ` · 昨断板高标反包修复率 ${fmtPlainPct(s.prev_high_broken_rebound_rate, 0)}` : ""}`)}"><span>昨炸修复</span><strong class="num ${s.prev_broken_repair_rate >= 0.5 ? "c-up" : "c-down"}">${fmtPlainPct(s.prev_broken_repair_rate, 0)}</strong></div>`
    : "";
  const pctBadge = ml && ml.emotion && isNum(ml.emotion.prev_lu_open_pct_120d)
    ? ` <span class="c-muted" style="font-size:10px;font-weight:400;">(${(ml.emotion.prev_lu_open_pct_120d * 100).toFixed(0)}%分位)</span>`
    : "";
  $("#sent-ribbon-kpis").innerHTML = `
    <div class="stat-pair"><span>最高连板</span><strong class="num c-up">${s.max_limit_up_streak}板</strong></div>
    <div class="stat-pair" data-tip="${esc(`首板 ${s.first_board_count}家 · 连板 ${s.continuous_board_count}家 · 1进2晋级率 ${fmtPlainPct(s.first_to_second_rate, 0)} · 2进3+晋级率 ${fmtPlainPct(s.prev_continuous_upgrade_rate, 0)}`)}"><span>1进2 / 2进3+</span><strong class="num">${fmtPlainPct(s.first_to_second_rate, 0)} / ${fmtPlainPct(s.prev_continuous_upgrade_rate, 0)}</strong></div>
    <div class="stat-pair" data-tip="${esc(`昨日 ${s.prev_limit_up_count} 只涨停股今日开盘溢价 ${fmtPct(s.prev_limit_up_open_premium)}${ml && ml.emotion && isNum(ml.emotion.prev_lu_open_pct_120d) ? `（120日分位 ${(ml.emotion.prev_lu_open_pct_120d * 100).toFixed(0)}%，注意历史96.5%为正）` : ""} · 收盘均值 ${fmtPct(s.prev_limit_up_close_ret)}${ml && ml.emotion && isNum(ml.emotion.prev_lu_close_pct_120d) ? `（120日分位 ${(ml.emotion.prev_lu_close_pct_120d * 100).toFixed(0)}%）` : ""} · 红盘率 ${fmtPlainPct(s.prev_limit_up_win_rate, 0)}`)}"><span>昨涨停(开/收)</span><strong class="num"><span class="${clsPct(s.prev_limit_up_open_premium)}">${fmtPct(s.prev_limit_up_open_premium, 1)}</span>/<span class="${clsPct(s.prev_limit_up_close_ret)}">${fmtPct(s.prev_limit_up_close_ret, 1)}</span>${pctBadge}</strong></div>
    <div class="stat-pair" data-tip="${esc(`昨日 ${s.prev_continuous_count} 只连板股今日平均 ${fmtPct(s.prev_continuous_close_ret)} · 断板平均 ${fmtPct(s.broken_high_streak_avg_ret)}`)}"><span>昨连板均值</span><strong class="num ${clsPct(s.prev_continuous_close_ret)}">${fmtPct(s.prev_continuous_close_ret, 1)}</strong></div>
    <div class="stat-pair" data-tip="${esc(`触板未封 ${s.broken_limit_up_count}家 · 炸板率 ${fmtPlainPct(s.broken_board_rate, 0)}`)}"><span>炸板率</span><strong class="num ${s.broken_board_rate >= 0.35 ? "c-down" : "c-amber"}">${fmtPlainPct(s.broken_board_rate, 0)}</strong></div>
    ${repairPair}
    <div class="stat-pair"><span>大面</span><strong class="num ${s.big_loss_count >= 100 ? "c-down" : "c-sub"}">${s.big_loss_count}家</strong></div>
  `;

  const styleEl = $("#sent-style-badge");
  const ss = s.style_split;
  if (ss) {
    const styleTip = esc(
      `<b>风格切片：${ss.style_regime}</b><br/>${ss.style_reason}<br/>` +
        `10cm涨停 ${ss.board_10cm_lu_count}只(均${fmtPct(ss.board_10cm_mean_ret, 1)}) · 20cm涨停 ${ss.board_20cm_lu_count}只(均${fmtPct(ss.board_20cm_mean_ret, 1)}) · 30cm涨停 ${ss.board_30cm_lu_count}只<br/>` +
        `沪深300 ${fmtPct(ss.csi300_ret, 1)} · 国证2000 ${fmtPct(ss.gz2000_ret, 1)} · 中证红利 ${fmtPct(ss.dividend_ret, 1)}<br/>` +
        `成交Top30均值 ${fmtPct(s.top30_amount_avg_ret, 1)} (红盘 ${fmtPlainPct(s.top30_amount_win_rate, 0)})`
    );
    styleEl.innerHTML = `<span class="tag tag-ivory" data-tip="${styleTip}">${esc(ss.style_regime)} · 10cm:${ss.board_10cm_lu_count}/20cm:${ss.board_20cm_lu_count}</span>`;
  } else {
    const styleTxt = isNum(s.prev_continuous_close_ret) && isNum(s.top30_amount_avg_ret)
      ? (s.prev_continuous_close_ret > s.top30_amount_avg_ret + 0.01
          ? `风格偏连板接力 (Top30容量 ${fmtPct(s.top30_amount_avg_ret, 1)})`
          : s.top30_amount_avg_ret > s.prev_continuous_close_ret + 0.01
            ? `风格偏大票容量 (Top30均值 ${fmtPct(s.top30_amount_avg_ret, 1)})`
            : `连板/容量均衡 (Top30 ${fmtPct(s.top30_amount_avg_ret, 1)})`)
      : `成交Top30均值 ${fmtPct(s.top30_amount_avg_ret, 1)}`;
    styleEl.textContent = styleTxt;
  }

  const top30El = $("#sent-top30-strip");
  const clusters = s.top30_clusters || [];
  if (top30El) {
    if (clusters.length) {
      top30El.innerHTML =
        `<span class="fam-lbl">Top30容量聚类</span>` +
        clusters
          .slice(0, 6)
          .map((c) => {
            const tip = esc(
              `<b>${c.industry}</b>（全市场成交前30大票行业聚类）<br/>` +
                `入围 ${c.count}只（红盘 ${c.up_count}/${c.count}） · 合计成交 ${fmtYi(c.total_amount_yi)} · 均涨 ${fmtPct(c.avg_ret, 1)}<br/>` +
                `代表：${(c.top_stocks || []).join(" · ")}`
            );
            return `<span class="top30-chip" data-tip="${tip}"><b>${esc(c.industry)}</b> <span class="num c-muted">${c.count}只/${fmtYi(c.total_amount_yi)}</span> <span class="num ${clsPct(c.avg_ret)}">${fmtPct(c.avg_ret, 1)}</span></span>`;
          })
          .join("");
      top30El.classList.remove("hidden");
    } else {
      top30El.innerHTML = "";
      top30El.classList.add("hidden");
    }
  }

  if (state.rotationData && state.rotationData.dates) {
    renderSentimentCycleSvg(state.rotationData.dates);
  }
  renderSentimentLadder(s);
  renderSentimentAnomaly(s);
  renderSentimentBigLoss(s);
}

function renderSentimentCycleSvg(dates) {
  const host = $("#sent-cycle-chart");
  if (!host) return;
  if (!dates || !dates.length) {
    host.innerHTML = `<div class="empty-hint">暂无多日情绪曲线数据</div>`;
    return;
  }
  $("#sent-cycle-meta").textContent = `${dates[0].date.slice(5)} ~ ${dates[dates.length - 1].date.slice(5)} (${dates.length}日)`;

  const W = 560;
  const H = 215;
  const m = { l: 38, r: 36, t: 18, b: 20 };
  const pw = W - m.l - m.r;
  const ph = 118;
  const barTop = m.t + ph + 10;
  const barH = H - barTop - m.b;
  const step = pw / Math.max(1, dates.length);
  const bw = Math.max(4, Math.min(12, step * 0.48));

  const prems = dates.map((d) => (isNum(d.prev_limit_up_close_ret) ? d.prev_limit_up_close_ret : 0));
  const maxP = Math.max(0.05, ...prems) * 1.15;
  const minP = Math.min(-0.04, ...prems) * 1.15;
  const spanP = Math.max(0.02, maxP - minP);
  const maxStreak = Math.max(6, ...dates.map((d) => d.max_limit_up_streak || 0));
  const maxCnt = Math.max(80, ...dates.map((d) => Math.max(d.limit_up_count || 0, d.big_loss_count || 0)));

  const syP = (v) => m.t + ((maxP - v) / spanP) * ph;
  const syS = (v) => m.t + ((maxStreak - v) / Math.max(1, maxStreak)) * ph;
  const y0 = syP(0);

  let svg = `
    <text x="${m.l}" y="11" fill="#f87171" font-size="9" font-weight="600">— 昨涨停溢价(左)</text>
    <text x="${m.l + 96}" y="11" fill="#e5a93c" font-size="9" font-weight="600">- - 连板高度(右)</text>
    <text x="${W - m.r}" y="11" text-anchor="end" fill="#a1a1aa" font-size="8.5">红柱:涨停 · 绿柱:大面</text>
    <line x1="${m.l}" y1="${y0.toFixed(1)}" x2="${m.l + pw}" y2="${y0.toFixed(1)}" stroke="rgba(255,255,255,0.22)" stroke-dasharray="3 3" />
  `;
  [maxP, 0, minP].forEach((pv) => {
    svg += `<text x="${m.l - 4}" y="${(syP(pv) + 3).toFixed(1)}" text-anchor="end" fill="#63636e" font-size="8.5" font-family="ui-monospace,monospace">${(pv * 100).toFixed(1)}%</text>`;
  });
  [maxStreak, Math.round(maxStreak / 2), 0].forEach((sv) => {
    svg += `<text x="${W - m.r + 4}" y="${(syS(sv) + 3).toFixed(1)}" fill="#e5a93c" fill-opacity="0.8" font-size="8.5" font-family="ui-monospace,monospace">${sv}板</text>`;
  });

  let premPath = "";
  let streakPath = "";
  dates.forEach((d, i) => {
    const cx = m.l + i * step + step / 2;
    const isCur = d.date === state.selectedBriefDate;
    if (isCur) {
      svg += `<rect x="${(cx - step / 2).toFixed(1)}" y="${m.t}" width="${step.toFixed(1)}" height="${H - m.t - m.b}" fill="rgba(244,244,245,0.06)" />`;
    }
    const tip = esc(
      `<b>${d.date}</b>${d.sentiment_stage ? ` · ${d.sentiment_stage}` : ""}${d.inflection_node ? ` (${d.inflection_node})` : ""}<br/>` +
        `涨停 ${d.limit_up_count} · 炸板 ${d.broken_limit_up_count ?? "—"} (${fmtPlainPct(d.broken_board_rate, 0)}) · 大面 ${d.big_loss_count ?? "—"}<br/>` +
        `最高 ${d.max_limit_up_streak ?? "—"}板 · 昨涨停 ${fmtPct(d.prev_limit_up_close_ret)} · Top30 ${fmtPct(d.top30_amount_avg_ret)}` +
        (d.style_regime ? ` · ${d.style_regime}` : "") +
        `<br/>全A等权 ${fmtPct(d.equal_weight_ret)} · 成交 ${fmtYi(d.total_amount_billion_cny)}<br/>` +
        `<span style="color:#a1a1aa;">点击切换至该日复盘情绪</span>`
    );

    const luH = Math.max(1.5, ((d.limit_up_count || 0) / maxCnt) * barH);
    const blH = Math.max(1.5, ((d.big_loss_count || 0) / maxCnt) * barH);
    svg += `<g class="sent-day-hit" data-sent-date="${esc(d.date)}" data-tip="${tip}" style="cursor:pointer;">`;
    svg += `<rect x="${(cx - bw).toFixed(1)}" y="${(barTop + barH - luH).toFixed(1)}" width="${(bw * 0.92).toFixed(1)}" height="${luH.toFixed(1)}" fill="#ef4444" fill-opacity="0.65" rx="1" />`;
    svg += `<rect x="${(cx + 0.5).toFixed(1)}" y="${(barTop + barH - blH).toFixed(1)}" width="${(bw * 0.92).toFixed(1)}" height="${blH.toFixed(1)}" fill="#10b981" fill-opacity="0.58" rx="1" />`;

    if (isNum(d.prev_limit_up_close_ret)) {
      const py = syP(d.prev_limit_up_close_ret);
      premPath += `${premPath ? " L" : "M"}${cx.toFixed(1)},${py.toFixed(1)}`;
      svg += `<circle cx="${cx.toFixed(1)}" cy="${py.toFixed(1)}" r="2.8" fill="${d.prev_limit_up_close_ret >= 0 ? "#ef4444" : "#10b981"}" stroke="#09090b" stroke-width="0.8" />`;
    }
    if (isNum(d.max_limit_up_streak)) {
      const sy = syS(d.max_limit_up_streak);
      streakPath += `${streakPath ? " L" : "M"}${cx.toFixed(1)},${sy.toFixed(1)}`;
      svg += `<circle cx="${cx.toFixed(1)}" cy="${sy.toFixed(1)}" r="2.2" fill="#e5a93c" />`;
    }
    svg += `</g>`;
    if (i === 0 || i === dates.length - 1 || i % Math.max(1, Math.floor(dates.length / 5)) === 0) {
      svg += `<text x="${cx.toFixed(1)}" y="${H - 5}" text-anchor="middle" fill="${isCur ? "#f4f4f5" : "#63636e"}" font-size="8.5" font-family="ui-monospace,monospace">${esc(d.date.slice(5))}</text>`;
    }
  });

  if (streakPath) svg += `<path d="${streakPath}" fill="none" stroke="#e5a93c" stroke-width="1.4" stroke-dasharray="3 2.5" stroke-linejoin="round" stroke-linecap="round" pointer-events="none" />`;
  if (premPath) svg += `<path class="curve-path" pathLength="1" d="${premPath}" fill="none" stroke="#f87171" stroke-width="1.9" stroke-linejoin="round" stroke-linecap="round" pointer-events="none" />`;

  // Factual stage x yesterday limit-up feedback summary (zero fitting, displays real sample counts n)
  const stageStats = new Map();
  for (const d of dates) {
    if (!d.sentiment_stage) continue;
    if (!stageStats.has(d.sentiment_stage)) stageStats.set(d.sentiment_stage, { n: 0, sumPrem: 0, nPrem: 0, sumBrk: 0, nBrk: 0 });
    const st = stageStats.get(d.sentiment_stage);
    st.n += 1;
    if (isNum(d.prev_limit_up_close_ret)) { st.sumPrem += d.prev_limit_up_close_ret; st.nPrem += 1; }
    if (isNum(d.broken_board_rate)) { st.sumBrk += d.broken_board_rate; st.nBrk += 1; }
  }
  const stageChips = Array.from(stageStats.entries())
    .map(([stg, v]) => {
      const avgP = v.nPrem ? v.sumPrem / v.nPrem : null;
      const avgB = v.nBrk ? v.sumBrk / v.nBrk : null;
      return `<span class="trap-pill info" data-tip="${esc(`窗口内「${esc(stg)}」共 ${v.n} 个交易日：昨涨停次日均值 ${fmtPct(avgP, 2)} · 平均炸板率 ${fmtPlainPct(avgB, 0)}`)}">${esc(stg)} <span class="num c-muted">n=${v.n}</span> <span class="num ${clsPct(avgP)}">${fmtPct(avgP, 1)}</span></span>`;
    })
    .join("");
  const stageBar = stageChips ? `<div class="sent-stage-stats">${stageChips}</div>` : "";
  host.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid meet">${svg}</svg>${stageBar}`;
  host.querySelectorAll("[data-sent-date]").forEach((el) => {
    el.addEventListener("click", () => {
      const dt = el.getAttribute("data-sent-date");
      if (dt && dt !== state.selectedBriefDate) loadDailyTab(dt);
    });
  });
}
