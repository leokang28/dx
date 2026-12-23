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

