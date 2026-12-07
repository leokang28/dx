'use strict';

const state = {
  mode: 'exploratory',
  date: null,
  dates: [],
  snapshot: null,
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
    const data = await api(`/api/v2/dates?mode=${encodeURIComponent(state.mode)}&limit=90`);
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
  await loadDates();
  await loadSnapshot();
  await loadHypotheses();
  await loadChangesAndShadow();
  await loadResearchAndSims();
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
