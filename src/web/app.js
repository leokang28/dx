'use strict';

const state = {
  mode: 'exploratory',
  date: null,
  dates: [],
  snapshot: null,
  studyKey: null,
  studyOverview: null,
  studyDim: 'by_timing',
  caseOffset: 0,
  caseLimit: 25,
  caseTotal: 0,
  selectedCaseKey: null,
};

function esc(value) {
  if (value === null || value === undefined) return '';
  return String(value)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function badgeClass(val) {
  const s = String(val || '').toLowerCase();
  if (['complete', 'published', 'supported', 'exact_match', 'expanding', 'emerging', 'passed_shadow_gate', 'full_synthetic'].includes(s)) return 'badge-ok';
  if (['invalidated', 'critical', 'mismatch', 'failed', 'unavailable', 'declining', 'blocked_missing_rules'].includes(s)) return 'badge-danger';
  if (['partial', 'degraded', 'weakened', 'unresolved', 'expired', 'warning', 'minor_diff', 'diverging', 'crowded', 'limited_real_source'].includes(s)) return 'badge-warn';
  return 'badge-info';
}

async function api(path, options = {}) {
  const res = await fetch(path, {
    headers: { 'Content-Type': 'application/json', ...(options.headers || {}) },
    ...options,
  });
  const text = await res.text();
  let data = null;
  try { data = text ? JSON.parse(text) : null; } catch (_) { data = text; }
  if (!res.ok) {
    const code = data && data.error && data.error.code ? data.error.code : `HTTP ${res.status}`;
    throw new Error(code);
  }
  return data;
}

function setBannerMeta(snap) {
  const el = document.getElementById('contextMeta');
  if (!snap) {
    el.textContent = `模式=${state.mode} · 暂无已发布盘后快照`;
    return;
  }
  el.textContent = `交易日=${snap.trade_date} · as_of=${snap.as_of} · 模式=${snap.mode} · 质量=${snap.data_quality} · v${snap.snapshot_version}`;
}

async function loadDates() {
  const sel = document.getElementById('dateSelect');
  try {
    const data = await api(`/api/v2/dates?mode=${encodeURIComponent(state.mode)}&limit=300`);
    state.dates = data.items || [];
    sel.innerHTML = '';
    if (state.dates.length === 0) {
      sel.innerHTML = '<option value="">(无已发布快照)</option>';
      state.date = null;
      return;
    }
    for (const item of state.dates) {
      const opt = document.createElement('option');
      opt.value = item.trade_date;
      opt.textContent = `${item.trade_date} (v${item.snapshot_version}, ${item.data_quality})`;
      sel.appendChild(opt);
    }
    if (!state.date || !state.dates.some(d => d.trade_date === state.date)) {
      state.date = state.dates[0].trade_date;
    }
    sel.value = state.date;
  } catch (e) {
    sel.innerHTML = `<option value="">加载失败: ${esc(e.message)}</option>`;
  }
}

async function loadSnapshot() {
  const kpi = document.getElementById('kpiGrid');
  const dist = document.getElementById('stateDistBox');
  const meta = document.getElementById('snapshotMetaBox');
  if (!state.date) {
    state.snapshot = null;
    setBannerMeta(null);
    kpi.innerHTML = '<div class="card muted">当前模式下尚无盘后快照，请在右上角选择日期并点击“发布/更新盘后快照”。</div>';
    dist.innerHTML = '';
    meta.innerHTML = '';
    renderThemes();
    return;
  }
  try {
    const snap = await api(`/api/v2/market/snapshot?date=${encodeURIComponent(state.date)}&mode=${encodeURIComponent(state.mode)}`);
    state.snapshot = snap;
    setBannerMeta(snap);
    const ms = snap.market_summary;
    kpi.innerHTML = [
      ['覆盖证券数', ms.security_count],
      ['异动证券数', ms.anomaly_security_count],
      ['统计候选群体', ms.candidate_group_count],
      ['新闻事件数', ms.news_event_count],
      ['活跃题材数', ms.active_theme_count],
      ['数据质量', `<span class="badge ${badgeClass(snap.data_quality)}">${esc(snap.data_quality)}</span>`],
    ].map(([label, val]) => `<div class="kpi"><div class="label">${esc(label)}</div><div class="value">${val}</div></div>`).join('');

    const entries = Object.entries(ms.state_distribution || {});
    const total = Math.max(1, entries.reduce((a, [, v]) => a + v, 0));
    dist.innerHTML = entries.length === 0
      ? '<p class="muted">当日暂无状态分布记录</p>'
      : entries.map(([st, count]) => `
        <div class="bar-row">
          <span class="bar-label">${esc(st)}</span>
          <div class="bar-track"><div class="bar-fill" style="width:${Math.round((count / total) * 100)}%"></div></div>
          <span>${esc(count)}</span>
        </div>`).join('');

    meta.innerHTML = [
      ['snapshot_id', snap.id],
      ['content_hash', snap.content_hash],
      ['report_id', snap.report_id || '缺失'],
      ['evidence_run_id', snap.evidence_run_id || '缺失'],
      ['episode_run_id', snap.episode_run_id || '缺失'],
      ['quality_notes', (snap.quality_notes || []).join(', ') || '无'],
    ].map(([k, v]) => `<div class="kv-row"><span>${esc(k)}</span><code>${esc(v)}</code></div>`).join('');

    renderThemes();
  } catch (e) {
    kpi.innerHTML = `<div class="card muted">快照加载失败: ${esc(e.message)}</div>`;
  }
}

function renderThemes() {
  const tbody = document.querySelector('#themesTable tbody');
  const filter = (document.getElementById('themeFilterInput').value || '').trim().toLowerCase();
  const themes = (state.snapshot && state.snapshot.themes_summary) || [];
  const rows = themes.filter(t => {
    if (!filter) return true;
    return [t.label, t.theme_id, t.episode_id, t.state, t.origin_kind]
      .some(v => v && String(v).toLowerCase().includes(filter));
  });
  if (rows.length === 0) {
    tbody.innerHTML = '<tr><td colspan="9" class="muted">暂无匹配的题材记录</td></tr>';
    return;
  }
  tbody.innerHTML = rows.map(t => `
    <tr>
      <td><strong>${esc(t.label)}</strong><div class="muted">${esc((t.episode_id || t.theme_id).slice(0, 14))}</div></td>
      <td>${esc(t.origin_kind)}</td>
      <td>${esc(t.transition || '-')}</td>
      <td><span class="badge ${badgeClass(t.state)}">${esc(t.state || 'untracked')}</span></td>
      <td>${esc(t.member_count)} (${esc((t.core_members || []).length)}/${esc((t.responsive_members || []).length)})</td>
      <td>${esc(t.breadth ?? '-')}</td>
      <td>${esc(t.activity ?? '-')}</td>
      <td>${esc(t.abnormal_return ?? '-')}</td>
      <td><button class="btn timeline-btn" data-id="${esc(t.episode_id || t.theme_id)}" data-label="${esc(t.label)}">时间轴</button></td>
    </tr>`).join('');
  tbody.querySelectorAll('.timeline-btn').forEach(btn => {
    btn.addEventListener('click', () => loadTimeline(btn.dataset.id, btn.dataset.label));
  });
}

async function loadTimeline(id, label) {
  const card = document.getElementById('timelineCard');
  const title = document.getElementById('timelineTitle');
  const body = document.getElementById('timelineBody');
  card.classList.remove('hidden');
  title.textContent = `题材时间轴: ${label} (${id.slice(0, 16)})`;
  body.innerHTML = '<p class="muted">加载中...</p>';
  try {
    const data = await api(`/api/v2/themes/${encodeURIComponent(id)}/timeline?mode=${encodeURIComponent(state.mode)}&limit=60`);
    const pts = data.items || [];
    if (pts.length === 0) {
      body.innerHTML = '<p class="muted">暂无历史时间轴记录</p>';
      return;
    }
    body.innerHTML = pts.map(p => `
      <div class="feed-item">
        <div class="feed-item-head">
          <strong>${esc(p.trade_date)}</strong>
          <span class="badge ${badgeClass(p.theme.state)}">${esc(p.theme.state || 'untracked')}</span>
        </div>
        <div class="muted">成员数=${esc(p.theme.member_count)} · 核心=[${esc((p.theme.core_members || []).join(', '))}] · 广度=${esc(p.theme.breadth ?? '-')} · 异常收益=${esc(p.theme.abnormal_return ?? '-')}</div>
      </div>`).join('');
  } catch (e) {
    body.innerHTML = `<p class="muted">加载失败: ${esc(e.message)}</p>`;
  }
}

async function lookupSecurity() {
  const symbol = document.getElementById('symbolInput').value.trim().toUpperCase();
  const box = document.getElementById('securityResult');
  if (!symbol) return;
  box.innerHTML = '<p class="muted">查询中...</p>';
  try {
    const qs = state.date ? `date=${encodeURIComponent(state.date)}&mode=${encodeURIComponent(state.mode)}` : `mode=${encodeURIComponent(state.mode)}`;
    const data = await api(`/api/v2/securities/${encodeURIComponent(symbol)}/attribution?${qs}`);
    if (!data.attribution) {
      box.innerHTML = `<p class="muted">快照 ${esc(data.trade_date)} 中未包含证券 <code>${esc(symbol)}</code> 的归因记录。</p>`;
      return;
    }
    const p = data.attribution.price;
    const priceHtml = p
      ? `<div class="kv-row"><span>不复权收盘价 / 复权涨跌幅 / 成交额</span><code>${esc(p.raw_close ?? '-')} / ${esc(p.adjusted_change ?? '-')} / ${esc(p.amount_cny ?? '-')}</code></div>
         <div class="kv-row"><span>活跃状态 / 残差状态</span><code>${esc(p.activity_status)} / ${esc(p.residual_status)}</code></div>`
      : '<p class="muted">当日行情快照缺失</p>';
    const themesHtml = (data.attribution.themes || []).length === 0
      ? '<p class="muted">当日未被任何候选题材覆盖</p>'
      : data.attribution.themes.map(t => `
        <div class="feed-item">
          <div class="feed-item-head">
            <strong>${esc(t.label)}</strong>
            <span class="badge ${badgeClass(t.membership)}">${esc(t.membership)}</span>
          </div>
          <div class="muted">来源=${esc(t.origin_kind)} · 状态=${esc(t.state || 'untracked')} · theme_id=${esc(t.theme_id.slice(0, 16))}</div>
        </div>`).join('');
    box.innerHTML = `<h3>${esc(symbol)} (${esc(data.trade_date)})</h3>${priceHtml}<h4>多题材归因</h4><div class="feed">${themesHtml}</div>`;
  } catch (e) {
    box.innerHTML = `<p class="muted">查询失败: ${esc(e.message)}</p>`;
  }
}

async function loadHypotheses() {
  const box = document.getElementById('hypothesesList');
  const status = document.getElementById('hypStatusFilter').value;
  const qs = status ? `?status=${encodeURIComponent(status)}` : '';
  try {
    const data = await api(`/api/v2/hypotheses${qs}`);
    const items = data.items || [];
    if (items.length === 0) {
      box.innerHTML = '<div class="card muted">暂无结构化研究假设。</div>';
      return;
    }
    box.innerHTML = items.map(h => `
      <div class="card">
        <div class="feed-item-head">
          <div>
            <strong>${esc(h.title)}</strong>
            <span class="badge ${badgeClass(h.status)}">${esc(h.status)}</span>
          </div>
          <div class="inline-actions">
            <button class="btn eval-hist-btn" data-id="${esc(h.id)}">评估记录</button>
            ${h.status !== 'archived' ? `<button class="btn archive-hyp-btn" data-id="${esc(h.id)}">归档</button>` : ''}
          </div>
        </div>
        <div class="muted">标的: ${esc(h.target_kind)} / <code>${esc(h.target_id)}</code> · 到期: ${esc(h.expires_at)}</div>
        ${h.price_risk_boundary ? `<div class="muted">独立价格红线: ${esc(h.price_risk_boundary.security_id)} min_close=${esc(h.price_risk_boundary.min_close ?? '-')}</div>` : ''}
        <div id="evals-${esc(h.id)}" class="feed hidden" style="margin-top:0.65rem"></div>
      </div>`).join('');

    box.querySelectorAll('.archive-hyp-btn').forEach(btn => {
      btn.addEventListener('click', async () => {
        await api(`/api/v2/hypotheses/${encodeURIComponent(btn.dataset.id)}`, {
          method: 'PATCH',
          body: JSON.stringify({ status: 'archived' }),
        });
        await loadHypotheses();
      });
    });
    box.querySelectorAll('.eval-hist-btn').forEach(btn => {
      btn.addEventListener('click', async () => {
        const target = document.getElementById(`evals-${btn.dataset.id}`);
        target.classList.toggle('hidden');
        if (target.classList.contains('hidden')) return;
        const ev = await api(`/api/v2/hypotheses/${encodeURIComponent(btn.dataset.id)}/evaluations?limit=20`);
        const rows = ev.items || [];
        target.innerHTML = rows.length === 0
          ? '<p class="muted">尚无评估记录</p>'
          : rows.map(r => `
            <div class="feed-item">
              <div class="feed-item-head">
                <span>${esc(r.evaluated_as_of)}</span>
                <div>
                  <span class="badge ${badgeClass(r.status)}">${esc(r.previous_status)} → ${esc(r.status)}</span>
                  ${r.price_risk_triggered ? '<span class="badge badge-danger">价格风险触发</span>' : ''}
                </div>
              </div>
              <div>${esc(r.explanation)}</div>
              ${(r.missing_fields || []).length ? `<div class="muted">缺失字段: ${esc(r.missing_fields.join(', '))}</div>` : ''}
            </div>`).join('');
      });
    });
  } catch (e) {
    box.innerHTML = `<div class="card muted">加载失败: ${esc(e.message)}</div>`;
  }
}

async function loadChangesAndShadow() {
  const cBox = document.getElementById('changesList');
  const sBox = document.getElementById('shadowList');
  const sev = document.getElementById('severityFilter').value;
  const params = new URLSearchParams({ limit: '60' });
  if (sev) params.set('severity', sev);
  if (state.date) params.set('date', state.date);
  try {
    const ch = await api(`/api/v2/changes?${params.toString()}`);
    const items = ch.items || [];
    cBox.innerHTML = items.length === 0
      ? '<p class="muted">当日暂无盘后变化提醒</p>'
      : items.map(c => `
        <div class="feed-item">
          <div class="feed-item-head">
            <strong>${esc(c.title)}</strong>
            <span class="badge ${badgeClass(c.severity)}">${esc(c.severity)}</span>
          </div>
          <div class="muted">${esc(c.trade_date)} · ${esc(c.change_kind)} · ${esc(c.entity_kind)}:${esc(c.entity_id.slice(0, 18))}</div>
        </div>`).join('');
  } catch (e) {
    cBox.innerHTML = `<p class="muted">加载失败: ${esc(e.message)}</p>`;
  }

  try {
    const sh = await api('/api/v2/shadow?limit=30');
    const items = sh.items || [];
    sBox.innerHTML = items.length === 0
      ? '<p class="muted">尚无影子运行校验记录</p>'
      : items.map(s => `
        <div class="feed-item">
          <div class="feed-item-head">
            <strong>${esc(s.trade_date)}</strong>
            <span class="badge ${badgeClass(s.parity_status)}">${esc(s.parity_status)}</span>
          </div>
          <div class="muted">已到期结局校验数=${esc(s.matured_outcomes_checked)} · ${esc(s.notes || '自动校验')}</div>
        </div>`).join('');
  } catch (e) {
    sBox.innerHTML = `<p class="muted">加载失败: ${esc(e.message)}</p>`;
  }
}

async function loadResearchAndSims() {
  const expBox = document.getElementById('experimentsList');
  const simBox = document.getElementById('simulationsList');
  const repBox = document.getElementById('experimentReportBox');
  repBox.classList.add('hidden');

  try {
    const data = await api('/api/v2/experiments');
    const items = data.items || [];
    expBox.innerHTML = items.length === 0
      ? '<p class="muted">尚无 M4 样本外实验记录（可通过 CLI <code>dx research-run</code> 或 API 发起）。</p>'
      : items.map(e => `
        <div class="feed-item">
          <div class="feed-item-head">
            <strong>${esc(e.name)}</strong>
            <span class="badge ${badgeClass(e.release_gate_status)}">${esc(e.release_gate_status)}</span>
          </div>
          <div class="muted">mode=${esc(e.mode)} · status=${esc(e.status)} · ${esc(e.id.slice(0, 12))}</div>
          <button class="btn view-exp-btn" style="margin-top:0.4rem" data-id="${esc(e.id)}">查看 Markdown 报告</button>
        </div>`).join('');
    expBox.querySelectorAll('.view-exp-btn').forEach(btn => {
      btn.addEventListener('click', async () => {
        const res = await fetch(`/api/v2/experiments/${encodeURIComponent(btn.dataset.id)}/report`);
        repBox.textContent = await res.text();
        repBox.classList.remove('hidden');
      });
    });
  } catch (e) {
    expBox.innerHTML = `<p class="muted">样本外研究模块尚未启用或加载失败: ${esc(e.message)}</p>`;
  }

  try {
    const data = await api('/api/v2/simulations');
    const items = data.items || [];
    simBox.innerHTML = items.length === 0
      ? '<p class="muted">尚无 M4-D 成交模拟记录。</p>'
      : items.map(s => `
        <div class="feed-item">
          <div class="feed-item-head">
            <strong>${esc(s.intent_key)}</strong>
            <span class="badge ${badgeClass(s.capability_status)}">${esc(s.capability_status)}</span>
          </div>
          <div class="muted">期末净值=${esc(s.summary && s.summary.final_equity ? s.summary.final_equity : '-')} · 成交笔数=${esc(s.summary && s.summary.trade_count !== undefined ? s.summary.trade_count : '-')} · 缺口=${esc((s.capability_gaps || []).join(', ') || '无')}</div>
        </div>`).join('');
  } catch (e) {
    simBox.innerHTML = `<p class="muted">成交模拟模块尚未启用或加载失败: ${esc(e.message)}</p>`;
  }
}

async function refreshAll() {
  await loadEventStudies();
  await loadDates();
  await loadSnapshot();
  await loadHypotheses();
  await loadChangesAndShadow();
  await loadResearchAndSims();
}

function fmtPct(v, digits = 2) {
  if (v === null || v === undefined || Number.isNaN(Number(v))) return '-';
  const num = Number(v) * 100;
  const sign = num > 0 ? '+' : '';
  return `${sign}${num.toFixed(digits)}%`;
}

function retSpan(v, digits = 2) {
  if (v === null || v === undefined || Number.isNaN(Number(v))) return '<span class="muted">-</span>';
  const cls = Number(v) > 0 ? 'ret-up' : Number(v) < 0 ? 'ret-down' : '';
  return `<span class="${cls}">${esc(fmtPct(v, digits))}</span>`;
}

function outcomeBadge(tag) {
  const map = {
    sustained_rally: ['badge-ok', '延续发酵'],
    fade_trap: ['badge-danger', '追高套人'],
    silent_no_reaction: ['badge-warn', '哑火失败'],
    clarification_drop: ['badge-danger', '澄清下跌'],
    mixed_or_mild: ['badge-info', '温和/中性'],
  };
  const [cls, label] = map[tag] || ['badge-info', tag];
  return `<span class="badge ${cls}">${esc(label)}</span>`;
}

function timingShort(t) {
  const map = {
    pre_open: '盘前',
    intraday: '盘中',
    after_close_next_day: '盘后→次日',
    weekend_holiday: '休市→节后',
  };
  return map[t] || t;
}

function kindShort(k) {
  const map = {
    clarification_risk: '澄清/风险',
    market_recap: '龙虎榜/复盘',
    ma_restructuring: '并购重组',
    order_contract: '中标订单',
    earnings: '业绩财报',
    capacity_product: '扩产新品',
    policy_regulation: '政策监管',
    general_catalyst: '常规快讯',
  };
  return map[k] || k;
}

async function loadEventStudies() {
  const sel = document.getElementById('studySelect');
  try {
    const data = await api('/api/v2/event-study/list');
    const items = data.items || [];
    sel.innerHTML = '';
    if (items.length === 0) {
      sel.innerHTML = '<option value="">(尚未运行历史事件研究)</option>';
      document.getElementById('studyKpiGrid').innerHTML =
        '<div class="card muted">尚无历史新闻×K线事件研究数据。请运行 <code>dx event-study-run --from 2025-01-01 --to 2025-12-31</code>。</div>';
      return;
    }
    for (const it of items) {
      const opt = document.createElement('option');
      opt.value = it.study_key;
      opt.textContent = `${it.study_key} (${it.from_date} ~ ${it.to_date}, ${it.total_cases}案例)`;
      sel.appendChild(opt);
    }
    if (!state.studyKey || !items.some(i => i.study_key === state.studyKey)) {
      state.studyKey = items[0].study_key;
    }
    sel.value = state.studyKey;
    await loadStudyOverview();
    state.caseOffset = 0;
    await loadStudyCases();
  } catch (e) {
    document.getElementById('studyKpiGrid').innerHTML =
      `<div class="card muted">事件研究加载失败: ${esc(e.message)}</div>`;
  }
}

async function loadStudyOverview() {
  if (!state.studyKey) return;
  const ov = await api(`/api/v2/event-study/overview?study_key=${encodeURIComponent(state.studyKey)}`);
  state.studyOverview = ov;
  const s = ov.summary;
  const all = s.overall_stats;

  document.getElementById('studyKpiGrid').innerHTML = [
    ['覆盖交易日', `${s.trading_days} 天`],
    ['扫描新闻总数', s.total_articles_scanned.toLocaleString()],
    ['有效个股事件', s.total_cases.toLocaleString()],
    ['T0 当日平均超额', retSpan(all.t0_mean_excess)],
    ['T0收盘后 5日平均超额', retSpan(all.fwd_5d_mean_excess)],
    ['真正延续发酵率', `<span class="ret-up">${(all.sustained_rally_rate * 100).toFixed(1)}%</span>`],
    ['冲高套人率 / 哑火率', `<span class="ret-down">${(all.fade_trap_rate * 100).toFixed(1)}%</span> / <span class="muted">${(all.silent_rate * 100).toFixed(1)}%</span>`],
  ].map(([label, val]) => `<div class="kpi"><div class="label">${esc(label)}</div><div class="value" style="font-size:1.25rem">${val}</div></div>`).join('');

  document.getElementById('studyFindingsList').innerHTML =
    (s.findings_bullets || []).map(b => `<li>${esc(b)}</li>`).join('');
  document.getElementById('studyDisclosures').innerHTML =
    '<strong>诚实披露：</strong>' + (s.disclosures || []).map(d => `<code>${esc(d)}</code>`).join(' · ');

  renderSliceDimension(state.studyDim);
  renderStudyM4Table(ov);
}

function renderSliceDimension(dimKey) {
  state.studyDim = dimKey;
  document.querySelectorAll('#sliceDimBtns button').forEach(btn => {
    btn.classList.toggle('active-dim', btn.dataset.dim === dimKey);
  });
  const ov = state.studyOverview;
  if (!ov) return;
  const rows = ov.summary[dimKey] || [];
  renderEventCurveSvg(rows);

  const tbody = document.querySelector('#sliceMatrixTable tbody');
  if (rows.length === 0) {
    tbody.innerHTML = '<tr><td colspan="11" class="muted">暂无分组数据</td></tr>';
    return;
  }
  tbody.innerHTML = rows.map(r => `
    <tr>
      <td><strong>${esc(r.label)}</strong></td>
      <td>${r.count.toLocaleString()} <span class="muted">(${(r.pct_of_total * 100).toFixed(1)}%)</span></td>
      <td>${retSpan(r.t0_mean_excess)} <span class="muted">(${esc(fmtPct(r.t0_median_excess))})</span></td>
      <td>${retSpan(r.t0_gap_mean)} / ${retSpan(r.t0_intraday_body_mean)}</td>
      <td>${retSpan(r.fwd_1d_mean_excess)}</td>
      <td>${retSpan(r.fwd_3d_mean_excess)}</td>
      <td>${retSpan(r.fwd_5d_mean_excess)} <span class="muted">(${r.fwd_5d_hit_rate != null ? (r.fwd_5d_hit_rate * 100).toFixed(1) + '%' : '-'})</span></td>
      <td>${retSpan(r.fwd_10d_mean_excess)}</td>
      <td>${(r.sustained_rally_rate * 100).toFixed(1)}%</td>
      <td>${(r.fade_trap_rate * 100).toFixed(1)}%</td>
      <td>${(r.silent_rate * 100).toFixed(1)}%</td>
    </tr>`).join('');
}

function renderEventCurveSvg(rows) {
  const wrap = document.getElementById('eventCurveChart');
  const palette = ['#38bdf8', '#f59e0b', '#f87171', '#4ade80', '#c084fc', '#fb7185', '#2dd4bf', '#94a3b8'];
  const series = rows.filter(r => r.curve && r.curve.length > 0);
  if (series.length === 0) {
    wrap.innerHTML = '<p class="muted">暂无轨迹曲线数据</p>';
    return;
  }
  let minY = -0.01, maxY = 0.01;
  for (const s of series) {
    for (const pt of s.curve) {
      if (pt.mean_cum_excess < minY) minY = pt.mean_cum_excess;
      if (pt.mean_cum_excess > maxY) maxY = pt.mean_cum_excess;
    }
  }
  const padY = Math.max(0.005, (maxY - minY) * 0.12);
  minY -= padY;
  maxY += padY;

  const W = 880, H = 260, L = 58, R = 24, T = 20, B = 32;
  const xOf = rel => L + ((rel + 5) / 15) * (W - L - R);
  const yOf = val => T + ((maxY - val) / (maxY - minY)) * (H - T - B);

  let grid = '';
  for (let i = 0; i <= 4; i++) {
    const v = minY + (i / 4) * (maxY - minY);
    const y = yOf(v).toFixed(1);
    grid += `<line x1="${L}" y1="${y}" x2="${W - R}" y2="${y}" stroke="#1f2a37" stroke-width="1"/>`;
    grid += `<text x="${L - 6}" y="${Number(y) + 4}" text-anchor="end" fill="#93a4b8" font-size="11">${(v * 100).toFixed(1)}%</text>`;
  }
  const yZero = yOf(0).toFixed(1);
  grid += `<line x1="${L}" y1="${yZero}" x2="${W - R}" y2="${yZero}" stroke="#475569" stroke-dasharray="4,3" stroke-width="1"/>`;

  const xT0 = xOf(0).toFixed(1);
  grid += `<rect x="${L}" y="${T}" width="${(xOf(-1) - L).toFixed(1)}" height="${H - T - B}" fill="rgba(148,163,184,0.05)"/>`;
  grid += `<line x1="${xT0}" y1="${T}" x2="${xT0}" y2="${H - B}" stroke="#f59e0b" stroke-dasharray="5,3" stroke-width="1.5"/>`;
  grid += `<text x="${Number(xT0) + 4}" y="${T + 12}" fill="#fcd34d" font-size="11">T0 消息首反日</text>`;

  for (let rel = -5; rel <= 10; rel++) {
    const x = xOf(rel).toFixed(1);
    const lbl = rel === 0 ? 'T0' : (rel > 0 ? `+${rel}` : `${rel}`);
    grid += `<text x="${x}" y="${H - 10}" text-anchor="middle" fill="${rel === 0 ? '#fcd34d' : '#93a4b8'}" font-size="11">${lbl}</text>`;
  }

  let paths = '';
  let legend = '';
  series.forEach((s, idx) => {
    const col = palette[idx % palette.length];
    const pts = s.curve.map(pt => `${xOf(pt.rel_day).toFixed(1)},${yOf(pt.mean_cum_excess).toFixed(1)}`).join(' ');
    paths += `<polyline fill="none" stroke="${col}" stroke-width="2.2" points="${pts}"/>`;
    for (const pt of s.curve) {
      paths += `<circle cx="${xOf(pt.rel_day).toFixed(1)}" cy="${yOf(pt.mean_cum_excess).toFixed(1)}" r="2.6" fill="${col}"><title>${esc(s.label)} T${pt.rel_day >= 0 ? '+' + pt.rel_day : pt.rel_day}: ${fmtPct(pt.mean_cum_excess)}</title></circle>`;
    }
    legend += `<span><i class="legend-dot" style="background:${col}"></i>${esc(s.label)} (n=${s.count})</span>`;
  });

  wrap.innerHTML = `
    <div class="chart-legend">${legend}</div>
    <svg viewBox="0 0 ${W} ${H}" width="100%" style="max-height:270px;display:block">
      ${grid}
      ${paths}
    </svg>`;
}

function renderStudyM4Table(ov) {
  const badgeEl = document.getElementById('studyGateBadge');
  const mdBtn = document.getElementById('viewStudyMdBtn');
  const mdBox = document.getElementById('studyMdBox');
  mdBox.classList.add('hidden');
  badgeEl.innerHTML = ov.release_gate_status
    ? `<span class="badge ${badgeClass(ov.release_gate_status)}">Gate: ${esc(ov.release_gate_status)}</span>`
    : '';
  if (ov.summary && ov.summary.experiment_id) {
    mdBtn.classList.remove('hidden');
    mdBtn.onclick = async () => {
      if (!mdBox.classList.contains('hidden')) {
        mdBox.classList.add('hidden');
        return;
      }
      const res = await fetch(`/api/v2/experiments/${encodeURIComponent(ov.summary.experiment_id)}/report`);
      mdBox.textContent = await res.text();
      mdBox.classList.remove('hidden');
    };
  } else {
    mdBtn.classList.add('hidden');
  }

  const tbody = document.querySelector('#studyM4Table tbody');
  const rows = ov.baselines || [];
  if (rows.length === 0) {
    tbody.innerHTML = '<tr><td colspan="6" class="muted">暂无关联的 M4 样本外模型对比记录</td></tr>';
    return;
  }
  tbody.innerHTML = rows.map(b => {
    let metricStr = '-';
    if (b.metrics && b.metrics.calibrated_test) {
      const m = b.metrics.calibrated_test;
      metricStr = `PR-AUC=${Number(m.pr_auc).toFixed(4)} · LogLoss=${Number(m.log_loss).toFixed(4)} · ECE=${Number(m.ece).toFixed(4)}`;
    } else if (b.metrics && b.metrics.test) {
      const m = b.metrics.test;
      metricStr = `R²=${Number(m.r2).toFixed(4)} · RMSE=${Number(m.rmse).toFixed(4)} · MAE=${Number(m.mae).toFixed(4)}`;
    }
    let impStr = '-';
    let pStr = '-';
    if (b.paired_tests && b.paired_tests.observed_improvement !== undefined) {
      const p = b.paired_tests;
      impStr = `${Number(p.observed_improvement) >= 0 ? '+' : ''}${Number(p.observed_improvement).toFixed(5)} [${Number(p.ci_low_95).toFixed(5)}, ${Number(p.ci_high_95).toFixed(5)}]`;
      pStr = p.holm_adjusted_p_value !== null && p.holm_adjusted_p_value !== undefined
        ? Number(p.holm_adjusted_p_value).toFixed(4)
        : Number(p.raw_p_value).toFixed(4);
    }
    return `
      <tr>
        <td><code>${esc(b.target_key)}</code></td>
        <td><strong>${esc(b.baseline_label)}</strong></td>
        <td><span class="badge ${badgeClass(b.status === 'fitted' ? 'complete' : 'warning')}">${esc(b.status)}</span></td>
        <td>${esc(metricStr)}</td>
        <td>${esc(impStr)}</td>
        <td>${esc(pStr)}</td>
      </tr>`;
  }).join('');
}

async function loadStudyCases() {
  if (!state.studyKey) return;
  const params = new URLSearchParams({
    study_key: state.studyKey,
    limit: String(state.caseLimit),
    offset: String(state.caseOffset),
    sort: document.getElementById('caseSortSelect').value || 'date_desc',
  });
  const q = document.getElementById('caseQueryInput').value.trim();
  const timing = document.getElementById('caseTimingFilter').value;
  const kind = document.getElementById('caseKindFilter').value;
  const outcome = document.getElementById('caseOutcomeFilter').value;
  const pre = document.getElementById('casePreFilter').value;
  if (q) params.set('q', q);
  if (timing) params.set('timing', timing);
  if (kind) params.set('kind', kind);
  if (outcome) params.set('outcome', outcome);
  if (pre) params.set('pre_runup', pre);

  const page = await api(`/api/v2/event-study/cases?${params.toString()}`);
  state.caseTotal = page.total;
  const items = page.items || [];
  document.getElementById('caseCountMeta').textContent = `命中 ${page.total.toLocaleString()} 条案例`;
  const start = page.total === 0 ? 0 : page.offset + 1;
  const end = Math.min(page.total, page.offset + items.length);
  document.getElementById('casePageMeta').textContent = `第 ${start}-${end} / ${page.total.toLocaleString()} 条`;
  document.getElementById('casePrevBtn').disabled = page.offset <= 0;
  document.getElementById('caseNextBtn').disabled = page.offset + items.length >= page.total;

  const tbody = document.querySelector('#casesTable tbody');
  if (items.length === 0) {
    tbody.innerHTML = '<tr><td colspan="7" class="muted">没有符合筛选条件的历史案例</td></tr>';
    return;
  }
  tbody.innerHTML = items.map(c => `
    <tr class="case-row ${state.selectedCaseKey === c.case_key ? 'selected' : ''}" data-key="${esc(c.case_key)}">
      <td>${esc(c.effective_session)}</td>
      <td>
        <strong>${esc(c.security_name)}</strong> <span class="muted">${esc(c.security_id)}</span>
        <div class="muted" style="font-size:0.78rem">${esc(c.industry || '-')} · ${esc(c.title.slice(0, 34))}</div>
      </td>
      <td>
        <div>${esc(timingShort(c.timing_bucket))}</div>
        <div class="muted" style="font-size:0.76rem">${esc(kindShort(c.event_kind))}</div>
      </td>
      <td>${retSpan(c.pre_ret_3d, 1)}</td>
      <td>${retSpan(c.t0_excess_ret, 1)}</td>
      <td>${retSpan(c.fwd_5d_excess, 1)}</td>
      <td>${outcomeBadge(c.outcome_tag)}</td>
    </tr>`).join('');

  tbody.querySelectorAll('.case-row').forEach(row => {
    row.addEventListener('click', () => loadCaseDetail(row.dataset.key));
  });
  if (items.length > 0 && (!state.selectedCaseKey || !items.some(i => i.case_key === state.selectedCaseKey))) {
    await loadCaseDetail(items[0].case_key);
  }
}

async function loadCaseDetail(caseKey) {
  state.selectedCaseKey = caseKey;
  document.querySelectorAll('#casesTable tbody tr').forEach(r => {
    r.classList.toggle('selected', r.dataset.key === caseKey);
  });
  const pane = document.getElementById('caseDetailPane');
  pane.innerHTML = '<p class="muted">正在加载历史 K 线与新闻详情...</p>';
  try {
    const detail = await api(`/api/v2/event-study/cases/${encodeURIComponent(caseKey)}?study_key=${encodeURIComponent(state.studyKey)}`);
    const c = detail.case;
    const peers = detail.contrasting_peers || [];

    const metrics = [
      ['消息前3日', retSpan(c.pre_ret_3d)],
      ['T0 跳空', retSpan(c.t0_gap_ret)],
      ['T0 实体', retSpan(c.t0_intraday_body)],
      ['T0 超额', retSpan(c.t0_excess_ret)],
      ['T0 量比', c.t0_amount_ratio != null ? `${Number(c.t0_amount_ratio).toFixed(2)}x` : '-'],
      ['T+1 超额', retSpan(c.fwd_1d_excess)],
      ['T+3 超额', retSpan(c.fwd_3d_excess)],
      ['T+5 超额', retSpan(c.fwd_5d_excess)],
      ['T+10 超额', retSpan(c.fwd_10d_excess)],
      ['同行业异动', `${c.industry_anomaly_breadth}股 / 连续${c.industry_streak_days}天`],
    ].map(([l, v]) => `<div class="mini-metric"><div class="label">${esc(l)}</div><div class="val">${v}</div></div>`).join('');

    const extras = (c.extra_titles || []).length
      ? `<div class="muted" style="margin-top:0.4rem">同日其余相关电报：${c.extra_titles.map(t => `<div>· ${esc(t)}</div>`).join('')}</div>`
      : '';

    const peersHtml = peers.length === 0
      ? '<p class="muted">暂无同期反例对照</p>'
      : `<div class="feed">${peers.map(p => `
        <div class="peer-chip" data-key="${esc(p.case_key)}">
          <div>
            <strong>${esc(p.security_name)}</strong> <span class="muted">${esc(p.effective_session)} · ${esc(p.title.slice(0, 30))}</span>
          </div>
          <div style="white-space:nowrap">T0 ${retSpan(p.t0_excess_ret, 1)} · 5日 ${retSpan(p.fwd_5d_excess, 1)} ${outcomeBadge(p.outcome_tag)}</div>
        </div>`).join('')}</div>`;

    pane.innerHTML = `
      <div class="feed-item-head">
        <div>
          <strong style="font-size:1.05rem">${esc(c.security_name)} (${esc(c.security_id)})</strong>
          <span class="badge badge-info">${esc(c.industry || '未分类')}</span>
          ${outcomeBadge(c.outcome_tag)}
        </div>
        <span class="muted">T0=${esc(c.effective_session)} · ${esc(timingShort(c.timing_bucket))}</span>
      </div>
      <div class="news-quote">
        <div><strong>${esc(c.title)}</strong></div>
        <div class="muted" style="margin:0.25rem 0">发布时间(上海)：<code>${esc(c.published_at_shanghai)}</code> · 类别：${esc(kindShort(c.event_kind))} · 匹配：${esc(c.matched_by)} · 当日相关电报 ${c.article_count} 条</div>
        <div>${esc(c.content_excerpt)}</div>
        ${extras}
      </div>
      <div class="chart-wrap">${buildKlineSvg(c)}</div>
      <div class="mini-metrics">${metrics}</div>
      <h4 style="margin:0.8rem 0 0.4rem;font-size:0.9rem">同期同类反例对照（防幸存者偏差 · 点击切换K线）</h4>
      ${peersHtml}
    `;

    pane.querySelectorAll('.peer-chip').forEach(chip => {
      chip.addEventListener('click', () => loadCaseDetail(chip.dataset.key));
    });
  } catch (e) {
    pane.innerHTML = `<p class="muted">加载案例详情失败: ${esc(e.message)}</p>`;
  }
}

function buildKlineSvg(c) {
  const bars = (c.kline_window || []).filter(b => b.open != null && b.high != null && b.low != null && b.close != null);
  if (bars.length === 0) return '<p class="muted">暂无K线窗口数据</p>';

  const W = 680, H = 290;
  const L = 52, R = 48, T = 24, K_H = 155, V_TOP = 192, V_H = 62;
  let minP = Infinity, maxP = -Infinity, maxVol = 1;
  let minEx = -0.02, maxEx = 0.02;
  for (const b of bars) {
    if (b.low < minP) minP = b.low;
    if (b.high > maxP) maxP = b.high;
    if ((b.amount || b.volume) > maxVol) maxVol = b.amount || b.volume;
    if (b.cum_excess_from_t_minus_1 != null) {
      if (b.cum_excess_from_t_minus_1 < minEx) minEx = b.cum_excess_from_t_minus_1;
      if (b.cum_excess_from_t_minus_1 > maxEx) maxEx = b.cum_excess_from_t_minus_1;
    }
  }
  const padP = Math.max(0.05, (maxP - minP) * 0.1);
  minP -= padP;
  maxP += padP;
  const padEx = Math.max(0.01, (maxEx - minEx) * 0.12);
  minEx -= padEx;
  maxEx += padEx;

  const step = (W - L - R) / Math.max(1, bars.length);
  const bw = Math.max(6, Math.min(20, step * 0.58));
  const xCenter = i => L + step * (i + 0.5);
  const yPrice = p => T + ((maxP - p) / (maxP - minP)) * K_H;
  const yEx = e => T + ((maxEx - e) / (maxEx - minEx)) * K_H;

  let svg = '';
  // Price grid lines (left axis) & Excess return labels (right axis)
  for (let g = 0; g <= 3; g++) {
    const p = minP + (g / 3) * (maxP - minP);
    const e = minEx + (g / 3) * (maxEx - minEx);
    const y = yPrice(p).toFixed(1);
    svg += `<line x1="${L}" y1="${y}" x2="${W - R}" y2="${y}" stroke="#1f2a37" stroke-width="1"/>`;
    svg += `<text x="${L - 5}" y="${Number(y) + 4}" text-anchor="end" fill="#93a4b8" font-size="10">${p.toFixed(2)}</text>`;
    svg += `<text x="${W - R + 5}" y="${Number(y) + 4}" text-anchor="start" fill="#38bdf8" font-size="10">${(e * 100).toFixed(0)}%</text>`;
  }

  let exPoints = [];
  bars.forEach((b, i) => {
    const cx = xCenter(i);
    if (b.rel_day === 0) {
      svg += `<rect x="${(cx - step / 2).toFixed(1)}" y="${T}" width="${step.toFixed(1)}" height="${V_TOP + V_H - T}" fill="rgba(245,158,11,0.12)"/>`;
      svg += `<line x1="${cx.toFixed(1)}" y1="${T}" x2="${cx.toFixed(1)}" y2="${V_TOP + V_H}" stroke="#f59e0b" stroke-dasharray="4,3" stroke-width="1.3"/>`;
      svg += `<text x="${cx.toFixed(1)}" y="14" text-anchor="middle" fill="#fcd34d" font-size="10" font-weight="700">T0 新闻首反 (${esc(b.session_date.slice(5))})</text>`;
    }
    const isUp = b.close >= b.open;
    const col = !b.traded ? '#64748b' : (isUp ? '#ef4444' : '#22c55e');
    const yH = yPrice(b.high);
    const yL = yPrice(b.low);
    const yO = yPrice(b.open);
    const yC = yPrice(b.close);
    const top = Math.min(yO, yC);
    const bodyH = Math.max(1.5, Math.abs(yC - yO));
    const tip = `${b.session_date} (T${b.rel_day >= 0 ? '+' + b.rel_day : b.rel_day}) O:${b.open} H:${b.high} L:${b.low} C:${b.close} 日涨跌:${fmtPct(b.daily_ret)} 超额:${fmtPct(b.excess_ret)}`;

    svg += `<line x1="${cx.toFixed(1)}" y1="${yH.toFixed(1)}" x2="${cx.toFixed(1)}" y2="${yL.toFixed(1)}" stroke="${col}" stroke-width="1.3"/>`;
    svg += `<rect x="${(cx - bw / 2).toFixed(1)}" y="${top.toFixed(1)}" width="${bw.toFixed(1)}" height="${bodyH.toFixed(1)}" fill="${col}" stroke="${col}"><title>${esc(tip)}</title></rect>`;

    // Volume/amount bar
    const vVal = b.amount || b.volume || 0;
    const vh = Math.max(1, (vVal / maxVol) * V_H);
    svg += `<rect x="${(cx - bw / 2).toFixed(1)}" y="${(V_TOP + V_H - vh).toFixed(1)}" width="${bw.toFixed(1)}" height="${vh.toFixed(1)}" fill="${col}" opacity="0.55"><title>成交额/量: ${Math.round(vVal).toLocaleString()}</title></rect>`;

    if (b.cum_excess_from_t_minus_1 != null) {
      exPoints.push(`${cx.toFixed(1)},${yEx(b.cum_excess_from_t_minus_1).toFixed(1)}`);
    }

    const lbl = b.rel_day === 0 ? 'T0' : (b.rel_day > 0 ? `+${b.rel_day}` : `${b.rel_day}`);
    svg += `<text x="${cx.toFixed(1)}" y="${H - 12}" text-anchor="middle" fill="${b.rel_day === 0 ? '#fcd34d' : '#93a4b8'}" font-size="10">${lbl}</text>`;
  });

  if (exPoints.length > 1) {
    svg += `<polyline fill="none" stroke="#38bdf8" stroke-width="2" points="${exPoints.join(' ')}"/>`;
  }

  return `
    <div class="chart-legend" style="margin-bottom:0.25rem">
      <span><i class="legend-dot" style="background:#ef4444"></i>阳线(涨)</span>
      <span><i class="legend-dot" style="background:#22c55e"></i>阴线(跌)</span>
      <span><i class="legend-dot" style="background:#38bdf8"></i>右轴：相对大盘累计超额(以T-1=0%)</span>
      <span><i class="legend-dot" style="background:#f59e0b"></i>T0 消息首反日</span>
    </div>
    <svg viewBox="0 0 ${W} ${H}" width="100%" style="max-height:300px;display:block">${svg}</svg>`;
}

document.addEventListener('DOMContentLoaded', () => {
  document.querySelectorAll('.tab').forEach(tab => {
    tab.addEventListener('click', () => {
      document.querySelectorAll('.tab').forEach(t => t.classList.remove('active'));
      document.querySelectorAll('.panel').forEach(p => p.classList.remove('active'));
      tab.classList.add('active');
      document.getElementById(`tab-${tab.dataset.tab}`).classList.add('active');
    });
  });

  document.getElementById('modeSelect').addEventListener('change', async (e) => {
    state.mode = e.target.value;
    state.date = null;
    await refreshAll();
  });
  document.getElementById('dateSelect').addEventListener('change', async (e) => {
    state.date = e.target.value || null;
    await loadSnapshot();
    await loadChangesAndShadow();
  });
  document.getElementById('refreshBtn').addEventListener('click', refreshAll);
  document.getElementById('themeFilterInput').addEventListener('input', renderThemes);
  document.getElementById('closeTimelineBtn').addEventListener('click', () => {
    document.getElementById('timelineCard').classList.add('hidden');
  });
  document.getElementById('lookupSymbolBtn').addEventListener('click', lookupSecurity);
  document.getElementById('hypStatusFilter').addEventListener('change', loadHypotheses);
  document.getElementById('severityFilter').addEventListener('change', loadChangesAndShadow);
  document.getElementById('reloadResearchBtn').addEventListener('click', loadResearchAndSims);
  document.getElementById('reloadSimBtn').addEventListener('click', loadResearchAndSims);

  document.getElementById('studySelect').addEventListener('change', async (e) => {
    state.studyKey = e.target.value || null;
    state.caseOffset = 0;
    state.selectedCaseKey = null;
    await loadStudyOverview();
    await loadStudyCases();
  });
  document.getElementById('reloadStudyBtn').addEventListener('click', loadEventStudies);
  document.querySelectorAll('#sliceDimBtns button').forEach(btn => {
    btn.addEventListener('click', () => renderSliceDimension(btn.dataset.dim));
  });
  document.getElementById('searchCasesBtn').addEventListener('click', () => {
    state.caseOffset = 0;
    state.selectedCaseKey = null;
    loadStudyCases();
  });
  document.getElementById('caseQueryInput').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      state.caseOffset = 0;
      state.selectedCaseKey = null;
      loadStudyCases();
    }
  });
  ['caseTimingFilter', 'caseKindFilter', 'caseOutcomeFilter', 'casePreFilter', 'caseSortSelect'].forEach(id => {
    document.getElementById(id).addEventListener('change', () => {
      state.caseOffset = 0;
      state.selectedCaseKey = null;
      loadStudyCases();
    });
  });
  document.getElementById('casePrevBtn').addEventListener('click', () => {
    state.caseOffset = Math.max(0, state.caseOffset - state.caseLimit);
    loadStudyCases();
  });
  document.getElementById('caseNextBtn').addEventListener('click', () => {
    if (state.caseOffset + state.caseLimit < state.caseTotal) {
      state.caseOffset += state.caseLimit;
      loadStudyCases();
    }
  });

  document.getElementById('publishSnapshotBtn').addEventListener('click', async () => {
    const d = document.getElementById('publishDateInput').value || state.date;
    if (!d) { alert('请先选择交易日'); return; }
    await api('/api/v2/snapshots/publish', {
      method: 'POST',
      body: JSON.stringify({ trade_date: d, mode: state.mode }),
    });
    state.date = d;
    await refreshAll();
  });

  document.getElementById('reEvalHypBtn').addEventListener('click', async () => {
    if (!state.snapshot) { alert('请先加载快照'); return; }
    await api('/api/v2/hypotheses/evaluate', {
      method: 'POST',
      body: JSON.stringify({ snapshot_id: state.snapshot.id }),
    });
    await loadHypotheses();
    await loadChangesAndShadow();
  });

  document.getElementById('verifyParityBtn').addEventListener('click', async () => {
    if (!state.snapshot) { alert('请先加载快照'); return; }
    await api('/api/v2/shadow/verify', {
      method: 'POST',
      body: JSON.stringify({ snapshot_id: state.snapshot.id, notes: 'workbench manual verify' }),
    });
    await loadChangesAndShadow();
  });

  document.getElementById('createHypForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    const fd = new FormData(e.target);
    const msg = document.getElementById('createHypMsg');
    msg.textContent = '提交中...';
    const now = state.snapshot ? new Date(state.snapshot.as_of) : new Date();
    const days = Math.max(1, Number(fd.get('valid_days') || 14));
    const expires = new Date(now.getTime() + days * 86400 * 1000);
    const parseVal = (raw) => {
      const s = String(raw || '').trim();
      return /^-?\d+(\.\d+)?$/.test(s) ? Number(s) : s;
    };
    const riskSec = String(fd.get('risk_security') || '').trim();
    const riskMin = String(fd.get('risk_min_close') || '').trim();
    const payload = {
      title: String(fd.get('title')).trim(),
      target_kind: fd.get('target_kind'),
      target_id: String(fd.get('target_id')).trim(),
      created_as_of: now.toISOString(),
      evidence_ids: [],
      condition_tree: {
        op: 'metric',
        field: String(fd.get('cond_field')).trim(),
        cmp: fd.get('cond_cmp'),
        value: parseVal(fd.get('cond_value')),
      },
      invalidation_rule: {
        op: 'metric',
        field: String(fd.get('inv_field')).trim(),
        cmp: fd.get('inv_cmp'),
        value: parseVal(fd.get('inv_value')),
      },
      price_risk_boundary: riskSec && riskMin ? {
        security_id: riskSec,
        min_close: riskMin,
        note: 'workbench guardrail',
      } : null,
      expires_at: expires.toISOString(),
      notes: String(fd.get('notes') || ''),
    };
    try {
      await api('/api/v2/hypotheses', { method: 'POST', body: JSON.stringify(payload) });
      msg.textContent = '创建成功';
      e.target.reset();
      await loadHypotheses();
    } catch (err) {
      msg.textContent = `创建失败: ${err.message}`;
    }
  });

  refreshAll();
});
