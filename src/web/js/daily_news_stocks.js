function renderDrillNews(board) {
  const newsEl = $("#drill-news-list");
  const allNews = board.latest_news || [];
  const filtered = allNews.filter((n) => {
    if (state.newsPhase === "evening") return n.session_phase === "evening_after_close";
    if (state.newsPhase === "daytime") return n.session_phase !== "evening_after_close";
    return true;
  });

  if (!filtered.length) {
    newsEl.innerHTML = `<div class="empty-hint">该时段暂无直接匹配「${esc(board.board_name)}」的新闻快讯<br/><span class="c-muted">（可能为纯资金轮动或尚未出现新催化）</span></div>`;
    return;
  }

  newsEl.innerHTML = filtered
    .map((n, idx) => {
      const isEve = n.session_phase === "evening_after_close";
      const phaseTag = isEve ? `<span class="tag tag-amber">晚间</span>` : `<span class="tag tag-ivory">盘中</span>`;
      const tierTag = authorityTierBadge(n.authority_tier);
      const lvlTag = n.level === "A" || n.level === "B" ? `<span class="tag tag-up">${esc(n.level)}级</span>` : "";
      const noticeTag = noticeFlagBadge(n.notice_flag);
      const isRag = n.match_method === "rag_hybrid_rerank";
      const srcTag = isRag
        ? `<span class="tag tag-amber" data-tip="${esc(`经 knowledge-platform 语义重排匹配 (${n.matched_keyword || ""}${isNum(n.match_score) ? ` · ${(n.match_score * 100).toFixed(0)}%` : ""})`)}">语义</span>`
        : `<span class="tag tag-muted" data-tip="${esc(`确定性词典直配：${n.matched_keyword || ""}`)}">直配</span>`;
      const qTag = !noticeTag && !tierTag && n.catalyst_quality === "soft"
        ? `<span class="tag tag-muted" data-tip="研报转述/互动易/异动快讯类软催化">软催化</span>`
        : "";
      const weightTag = isNum(n.effective_weight)
        ? `<span class="news-time num" data-tip="${esc(n.signal_reason || "L1权威分级有效权重")}">权${n.effective_weight.toFixed(1)}</span>`
        : "";
      const mentions = (n.mentioned_stocks || []).slice(0, 4);
      const mentionHtml = mentions.length
        ? `<div class="news-mentions">${mentions
            .map((s) => {
              const nameOnly = s.split("(")[0];
              return `<span class="mention-chip" data-flash-stock="${esc(nameOnly)}">${esc(nameOnly)}</span>`;
            })
            .join("")}</div>`
        : "";

      return `
        <article class="news-item ${isEve ? "evening" : ""}" style="animation-delay:${Math.min(idx * 24, 160)}ms;">
          <div class="news-top">
            <div class="news-top-left">
              ${phaseTag}${tierTag}${lvlTag}${noticeTag}${qTag}${srcTag}
              ${weightTag}
              <span class="news-time num">${esc(shortTime(n.published_at_shanghai))}</span>
            </div>
            <button class="similar-btn" data-sim-idx="${idx}" title="在 87 万条历史财联社新闻库中检索类似催化">历史类似</button>
          </div>
          <div class="news-title">${esc(n.title)}</div>
          ${n.content_excerpt ? `<div class="news-excerpt">${esc(n.content_excerpt)}</div>` : ""}
          ${mentionHtml}
        </article>
      `;
    })
    .join("");

  // Clicking a mentioned stock in Pane B highlights that stock in Pane C right next to it!
  newsEl.querySelectorAll("[data-flash-stock]").forEach((chip) => {
    chip.addEventListener("click", () => highlightStockRow(chip.dataset.flashStock));
  });
  newsEl.querySelectorAll("[data-sim-idx]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const n = filtered[Number(btn.dataset.simIdx)];
      if (n) openSimilarNewsModal(n);
    });
  });
}

let similarNewsAbort = null;
let similarNewsReqSeq = 0;

function abortSimilarNewsRequest() {
  if (similarNewsAbort) {
    similarNewsAbort.abort();
    similarNewsAbort = null;
  }
  similarNewsReqSeq += 1;
}

function renderDarklineClues() {
  const host = $("#darkline-clue-strip");
  const b = state.brief;
  if (!host) return;
  const clues = b && Array.isArray(b.emerging_clues) ? b.emerging_clues : [];
  if (state.rankMode === "sw" || !clues.length) {
    host.innerHTML = "";
    host.classList.add("hidden");
    return;
  }
  const srcLabel = (s) => {
    if (s === "news_co_mention") return "新闻共现";
    if (s === "niche_concept") return "细分概念";
    if (s === "assoc_desc") return "业务聚类";
    return s || "探索";
  };
  const chips = clues
    .slice(0, 4)
    .map((c) => {
      const stocks = c.stocks || [];
      const firstSym = stocks[0] ? stocks[0].security_id : "";
      const names = stocks
        .slice(0, 4)
        .map((st) => `${st.security_name}${st.streak_days >= 2 ? `(${st.streak_days}板)` : st.is_limit_up ? "(停)" : ""}`)
        .join(" · ");
      const actionable = (c.actionable_candidates || []).length > 0;
      const tip = esc(
        `<b>探索性暗线：${c.clue_phrase}</b>（${srcLabel(c.clue_source)} · 非主线前排萌芽）<br/>` +
          `强股 ${c.stock_count} 只（涨停 ${c.limit_up_count} · 最高 ${c.max_streak}板 · 合计 ${fmtYi(c.total_amount_yi)}）<br/>` +
          `${actionable ? `可换手载体：${c.actionable_candidates.join(" · ")}` : "当前偏一字/观望，留意后续换手放量"}<br/>` +
          (names ? `关联标的：${names}<br/>` : "") +
          (c.sample_evidence ? `<span style="color:#a1a1aa;">线索：${c.sample_evidence.slice(0, 110)}</span>` : "") +
          (firstSym ? `<br/><span style="color:#7dd3fc;">点击进入首只标的个股透视</span>` : "")
      );
      return `
        <button class="darkline-chip ${actionable ? "actionable" : ""}" data-dl-sym="${esc(firstSym)}" data-tip="${tip}">
          <span class="dl-tag">暗线</span>
          <span class="dl-name">${esc(c.clue_phrase)}</span>
          <span class="num c-amber">停${c.limit_up_count}</span>
        </button>
      `;
    })
    .join("");
  host.innerHTML = `<span class="fam-lbl" title="探索性未校准暗线萌芽，独立于 Top-12 热板">暗线萌芽</span>${chips}`;
  host.classList.remove("hidden");
  host.querySelectorAll("[data-dl-sym]").forEach((el) => {
    el.addEventListener("click", () => {
      const sym = el.getAttribute("data-dl-sym");
      if (sym) openStockXray(sym);
    });
  });
}

function renderBriefDisclosures() {
  const host = $("#brief-disclosure-strip");
  const b = state.brief;
  if (!host) return;
  const list = b && Array.isArray(b.disclosures) ? b.disclosures.filter(Boolean) : [];
  if (!list.length) {
    host.innerHTML = "";
    host.classList.add("hidden");
    return;
  }
  const tip = esc(`<b>口径与边界披露 (${list.length}条)</b><br/>` + list.map((x, i) => `${i + 1}. ${x}`).join("<br/>"));
  host.innerHTML = `<span class="disclosure-pill" data-tip="${tip}">口径披露 · ${list.length} 项边界说明（悬停查看）</span>`;
  host.classList.remove("hidden");
}

async function openSimilarNewsModal(newsItem) {
  if (similarNewsAbort) similarNewsAbort.abort();
  const ac = new AbortController();
  similarNewsAbort = ac;
  const seq = ++similarNewsReqSeq;
  openModal(`历史类似催化检索 · ${newsItem.title.slice(0, 26)}…`, "正在向 knowledge-platform (87万新闻库) 检索历史相似催化...");
  try {
    const res = await apiJson("/api/v2/rag/similar-news", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        query: `${newsItem.title}\n${(newsItem.content_excerpt || "").slice(0, 180)}`,
        before: newsItem.published_at,
        exclude_public_id: newsItem.public_id,
        limit: 8,
      }),
      signal: ac.signal,
    });
    if (seq !== similarNewsReqSeq) return;
    if (!res.available) {
      $("#modal-body").textContent = `历史检索服务暂不可用：${res.note || "knowledge-platform 未连接"}`;
      return;
    }
    const items = res.items || [];
    if (!items.length) {
      $("#modal-body").textContent = "在严格早于该新闻时间的历史库中未检索到高度相似催化。";
      return;
    }
    const lines = [
      `参考新闻：${newsItem.title}`,
      `时点边界：严格早于 ${newsItem.published_at_shanghai}（防未来函数）`,
      "────────────────────────────────────────────────────────",
      "",
    ];
    items.forEach((it, i) => {
      const dt = it.published_at ? it.published_at.slice(0, 16).replace("T", " ") + " UTC" : "未知时间";
      const sim = isNum(it.vector_similarity) ? `相似度 ${(it.vector_similarity * 100).toFixed(1)}%` : "";
      lines.push(`${i + 1}. [${dt}] ${sim ? `(${sim}) ` : ""}${it.title}`);
      if (it.snippet) lines.push(`   ${it.snippet.replace(/\n+/g, " ").slice(0, 140)}`);
      lines.push("");
    });
    $("#modal-body").textContent = lines.join("\n");
  } catch (err) {
    if (err && err.name === "AbortError") return;
    if (seq !== similarNewsReqSeq) return;
    $("#modal-body").textContent = `检索失败：${err.message}`;
  }
}

function highlightStockRow(stockName) {
  if (!stockName) return;
  const rows = $$("#drill-stocks-table tbody tr");
  for (const tr of rows) {
    if (tr.dataset.stockName === stockName) {
      tr.scrollIntoView({ block: "nearest", behavior: "smooth" });
      tr.classList.remove("row-flash");
      void tr.offsetWidth;
      tr.classList.add("row-flash");
      setTimeout(() => tr.classList.remove("row-flash"), 1400);
      break;
    }
  }
}

// ---- Pane C Top: Animated Stock Echelon SVG ----
function renderBoardStockChart(board) {
  const host = $("#chart-board-stocks");
  const stocks = (board.top_stocks || []).slice(0, 10);
  if (!stocks.length) {
    host.innerHTML = `<div class="empty-hint">暂无成分股数据</div>`;
    return;
  }

  const W = 500;
  const H = 112;
  const m = { l: 6, r: 6, t: 18, b: 22 };
  const pw = W - m.l - m.r;
  const ph = H - m.t - m.b;
  const vals = stocks.map((s) => (isNum(s.daily_ret) ? s.daily_ret : 0));
  const maxV = Math.max(0.05, ...vals);
  const minV = Math.min(0, ...vals);
  const span = Math.max(0.05, maxV - minV);
  const y0 = m.t + (maxV / span) * ph;
  const colW = pw / stocks.length;
  const bw = Math.min(28, colW * 0.56);

  let svg = `<line x1="${m.l}" y1="${y0.toFixed(1)}" x2="${W - m.r}" y2="${y0.toFixed(1)}" stroke="rgba(255,255,255,0.12)" />`;

  stocks.forEach((s, i) => {
    const r = isNum(s.daily_ret) ? s.daily_ret : 0;
    const cx = m.l + i * colW + colW / 2;
    const bh = Math.max(2.5, (Math.abs(r) / span) * ph);
    const by = r >= 0 ? y0 - bh : y0;
    const fill = s.is_limit_up_approx ? "#dc2626" : r >= 0 ? "#ef4444" : "#10b981";
    const lbl = s.security_name.length > 4 ? s.security_name.slice(0, 4) : s.security_name;
    const tip = esc(
      `<b>${s.security_name}</b> (${s.security_id})${s.role_tag ? ` · ${s.role_tag}` : ""}${s.is_core ? " · ★核心" : ""}<br/>` +
        `今日 ${fmtPct(s.daily_ret)} · 近3日 ${fmtPct(s.ret_3d)}${s.first_seal_time ? ` · 首封 ${s.first_seal_time}` : ""}<br/>` +
        `成交 ${fmtYi(s.amount_billion_cny)}${isNum(s.turnover_pct) ? ` · 换手 ${s.turnover_pct.toFixed(1)}%` : ""}${isNum(s.float_cap_yi) ? ` · 流通 ${fmtYi(s.float_cap_yi)}` : ""}` +
        (s.turnover_health ? `<br/>量价结构：${s.turnover_health}` : "") +
        (s.assoc_desc ? `<br/><span style="color:#a1a1aa;">${s.assoc_desc.slice(0, 88)}</span>` : "")
    );

    svg += `
      <g data-tip="${tip}">
        <rect class="echelon-bar ${r < 0 ? "neg" : ""}" style="animation-delay:${i * 22}ms;" x="${(cx - bw / 2).toFixed(1)}" y="${by.toFixed(1)}" width="${bw.toFixed(1)}" height="${bh.toFixed(1)}" rx="2" fill="${fill}" fill-opacity="0.88" />
        <text x="${cx.toFixed(1)}" y="${(r >= 0 ? by - 4 : by + bh + 10).toFixed(1)}" text-anchor="middle" fill="${r >= 0 ? "#fca5a5" : "#6ee7b7"}" font-size="9" font-weight="600" font-family="ui-monospace,monospace">${(r * 100).toFixed(1)}%</text>
        ${s.is_core ? `<circle cx="${cx.toFixed(1)}" cy="${(r >= 0 ? by - 13 : by + bh + 15).toFixed(1)}" r="2" fill="#e5a93c" />` : ""}
        <text x="${cx.toFixed(1)}" y="${H - 5}" text-anchor="middle" fill="#a1a1aa" font-size="9.5">${esc(lbl)}</text>
      </g>
    `;
  });

  host.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid meet">${svg}</svg>`;
}
