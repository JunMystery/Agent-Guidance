import { fetchMlModels, applyMlModels, runMlQuickScore, fetchData } from '../api.js';
import { escapeHtml } from '../dom.js';

let initialized = false;
let pollTimer = null;
let wasBusy = false;
let catalogState = {
  remote_mode: false,
  onnx_runtime_ready: true,
  env_overridden: [],
  embedding_presets: [],
  reranker_presets: [],
  config: {},
  active: { embedding: {}, reranker: {} },
};

const selection = {
  embMode: 'preset',
  embPreset: 'jina-code-int8',
  ceMode: 'preset',
  cePreset: 'bge-base-int8',
};

export function validateCustomInput(input) {
  if (!input || !input.source) {
    return 'Choose Hugging Face or Local Path.';
  }
  if (input.source === 'hf') {
    const repo = (input.repo || '').trim();
    if (!repo || repo.length < 3 || repo.length > 160 || repo.includes('://') || repo.includes('..') || /\s/.test(repo)) {
      return 'Enter a valid Hugging Face repository in owner/model format.';
    }
    const parts = repo.split('/');
    if (parts.length !== 2 || !parts[0] || !parts[1]) {
      return 'Repository must have exactly one slash (owner/model).';
    }
    const onnx = (input.onnx_file || '').trim();
    if (onnx && (onnx.startsWith('/') || onnx.includes('..') || onnx.includes('\\') || !onnx.toLowerCase().endsWith('.onnx'))) {
      return 'Optional model file must be a relative .onnx path (for example: onnx/model_int8.onnx).';
    }
    return null;
  }
  if (input.source === 'local') {
    const localPath = (input.local_path || '').trim();
    if (!localPath) {
      return 'Enter a local folder or .onnx file path.';
    }
    return null;
  }
  return 'Unsupported model source.';
}

export function buildApplyPayload({ embMode, embPreset, embCustom, ceMode, cePreset, ceCustom }) {
  const embedding = embMode === 'custom'
    ? { custom: embCustom }
    : { preset: embPreset };
  const reranker = ceMode === 'custom'
    ? { custom: ceCustom }
    : { preset: cePreset };
  return { embedding, reranker };
}

export function formatTradeoffWarnings(embChoice, ceChoice) {
  const warnings = [];
  if (embChoice?.kind === 'custom') {
    warnings.push({
      level: 'caution',
      text: 'Custom embedding model: verify compatibility and expect project symbols to re-index after switching.',
    });
  } else if (embChoice?.preset) {
    const p = embChoice.preset;
    if (p.warning_level === 'high' || p.warning_level === 'caution' || p.warning_level === 'info') {
      warnings.push({ level: p.warning_level, text: `${p.label}: ${p.tradeoff_note}` });
    }
  }
  if (ceChoice?.kind === 'custom') {
    warnings.push({
      level: 'caution',
      text: 'Custom reranker model: larger FP32 files need more memory and take longer on CPU-only machines.',
    });
  } else if (ceChoice?.preset) {
    const p = ceChoice.preset;
    if (p.warning_level === 'high' || p.warning_level === 'caution' || p.warning_level === 'info') {
      warnings.push({ level: p.warning_level, text: `${p.label}: ${p.tradeoff_note}` });
    }
  }
  return warnings;
}

function renderScoreRow(label, value) {
  const safeVal = Math.max(0, Math.min(5, Number(value) || 0));
  const pct = Math.round((safeVal / 5) * 100);
  return `
    <div class="ml-score-row">
      <span class="ml-score-label">${escapeHtml(label)}</span>
      <span class="ml-score-track"><span class="ml-score-fill" style="width:${pct}%"></span></span>
      <span class="ml-score-num">${safeVal.toFixed(safeVal % 1 === 0 ? 0 : 1)}/5</span>
    </div>`;
}

export function renderPresetCardHtml(preset, selected) {
  const sizeLabel = preset.size_mb >= 1000
    ? `${(preset.size_mb / 1024).toFixed(2)} GB`
    : `${preset.size_mb} MB`;
  const ramLabel = preset.ram_mb >= 1000
    ? `~${(preset.ram_mb / 1024).toFixed(1)} GB RAM`
    : `~${preset.ram_mb} MB RAM`;
  const tags = [];
  if (preset.recommended) tags.push('<span class="ml-tag ml-tag-rec">Recommended</span>');
  if (preset.cached) tags.push('<span class="ml-tag ml-tag-cached">Downloaded</span>');
  if (preset.warning_level === 'high') tags.push('<span class="ml-tag ml-tag-high">Heavy RAM</span>');

  return `
    <button type="button" class="ml-preset-card ${selected ? 'is-selected' : ''}" data-slot="${escapeHtml(preset.slot)}" data-preset-id="${escapeHtml(preset.id)}">
      <div class="ml-preset-top">
        <span class="ml-preset-name">${escapeHtml(preset.label)}</span>
        <span class="ml-preset-tier">${escapeHtml(preset.tier)}</span>
      </div>
      <div class="ml-preset-meta">
        <span>${escapeHtml(sizeLabel)}</span>
        <span>${escapeHtml(ramLabel)}</span>
        <span>${escapeHtml((preset.precision || '').toUpperCase())}</span>
      </div>
      ${tags.length ? `<div class="ml-preset-tags">${tags.join('')}</div>` : ''}
      <div class="ml-score-bars">
        ${renderScoreRow('Quality', preset.quality_score)}
        ${renderScoreRow('Speed', preset.speed_score)}
        ${renderScoreRow('Memory', preset.ram_score)}
      </div>
    </button>`;
}

export function canControlMlModels(state) {
  if (!state) return { canApply: false, canScore: false, remoteManaged: false };
  if (state.remote_mode) {
    const remoteOk = Boolean(state.remote_managed && state.remote_connected);
    return {
      canApply: remoteOk && Boolean(state.onnx_runtime_ready),
      canScore: remoteOk,
      remoteManaged: remoteOk,
    };
  }
  return {
    canApply: Boolean(state.onnx_runtime_ready),
    canScore: true,
    remoteManaged: false,
  };
}

export async function initMlSettingsView() {
  if (!initialized) {
    initialized = true;
    bindEvents();
  }
  await loadModels();
}

export async function reloadMlModels() {
  await loadModels({ hydrate: true });
}

function bindEvents() {
  const toggleEmb = document.getElementById('btn-toggle-custom-emb');
  const toggleCe = document.getElementById('btn-toggle-custom-ce');
  const srcEmb = document.getElementById('ml-custom-emb-source');
  const srcCe = document.getElementById('ml-custom-ce-source');
  const btnApply = document.getElementById('btn-ml-apply');
  const btnScore = document.getElementById('btn-ml-quick-score');

  if (toggleEmb) toggleEmb.addEventListener('click', () => toggleCustom('emb'));
  if (toggleCe) toggleCe.addEventListener('click', () => toggleCustom('ce'));
  if (srcEmb) srcEmb.addEventListener('change', () => syncCustomSourceVisibility('emb'));
  if (srcCe) srcCe.addEventListener('change', () => syncCustomSourceVisibility('ce'));
  if (btnApply) btnApply.addEventListener('click', onApplyModels);
  if (btnScore) btnScore.addEventListener('click', onRunQuickScore);
}

function toggleCustom(slot) {
  const key = slot === 'emb' ? 'embMode' : 'ceMode';
  selection[key] = selection[key] === 'custom' ? 'preset' : 'custom';
  renderAll();
}

function syncCustomSourceVisibility(slot) {
  const srcEl = document.getElementById(`ml-custom-${slot}-source`);
  const hfWrap = document.getElementById(`ml-custom-${slot}-hf-wrap`);
  const fileWrap = document.getElementById(`ml-custom-${slot}-file-wrap`);
  const localWrap = document.getElementById(`ml-custom-${slot}-local-wrap`);
  const isLocal = srcEl && srcEl.value === 'local';
  if (hfWrap) hfWrap.classList.toggle('hidden', isLocal);
  if (fileWrap) fileWrap.classList.toggle('hidden', isLocal);
  if (localWrap) localWrap.classList.toggle('hidden', !isLocal);
}

function hydrateSelectionFromConfig(cfg) {
  if (!cfg) return;
  if (cfg.embedding_repo || cfg.embedding_local_path) {
    selection.embMode = 'custom';
    setVal('ml-custom-emb-source', cfg.embedding_local_path ? 'local' : 'hf');
    setVal('ml-custom-emb-repo', cfg.embedding_repo || '');
    setVal('ml-custom-emb-file', cfg.embedding_onnx_file || '');
    setVal('ml-custom-emb-local', cfg.embedding_local_path || '');
    setVal('ml-custom-emb-pooling', cfg.embedding_pooling || '');
    setVal('ml-custom-emb-prompt', cfg.embedding_prompt_style || '');
  } else {
    selection.embMode = 'preset';
    selection.embPreset = cfg.embedding_preset || 'jina-code-int8';
  }
  if (cfg.reranker_repo || cfg.reranker_local_path) {
    selection.ceMode = 'custom';
    setVal('ml-custom-ce-source', cfg.reranker_local_path ? 'local' : 'hf');
    setVal('ml-custom-ce-repo', cfg.reranker_repo || '');
    setVal('ml-custom-ce-file', cfg.reranker_onnx_file || '');
    setVal('ml-custom-ce-local', cfg.reranker_local_path || '');
  } else {
    selection.ceMode = 'preset';
    selection.cePreset = cfg.reranker_preset || 'bge-base-int8';
  }
}

function setVal(id, value) {
  const el = document.getElementById(id);
  if (el) el.value = value;
}

function getVal(id) {
  const el = document.getElementById(id);
  return el ? el.value.trim() : '';
}

async function loadModels({ hydrate = true } = {}) {
  try {
    const data = await fetchMlModels();
    catalogState = data;
    if (hydrate) hydrateSelectionFromConfig(data.config);
    renderAll();
    renderApplyStatus(data.apply_status);
    const status = data.apply_status;
    const isBusy = Boolean(status && (status.state === 'downloading' || status.state === 'loading'));
    if (wasBusy && status && status.state === 'ready') {
      const scoreBox = document.getElementById('ml-quick-score-result');
      if (scoreBox) {
        scoreBox.className = 'ml-quick-results hidden';
        scoreBox.innerHTML = '';
      }
      fetchData({ force: true }).catch(() => {});
    }
    wasBusy = isBusy;
    syncPolling(status);
  } catch (e) {
    const summaryEl = document.getElementById('ml-active-summary');
    if (summaryEl) {
      summaryEl.textContent = `Unable to load model settings: ${e.message}`;
    }
  }
}

function renderAll() {
  const summaryEl = document.getElementById('ml-active-summary');
  const noticeEl = document.getElementById('ml-notice-banner');
  const embGrid = document.getElementById('ml-embedding-presets');
  const ceGrid = document.getElementById('ml-reranker-presets');
  const embPanel = document.getElementById('ml-custom-emb-panel');
  const cePanel = document.getElementById('ml-custom-ce-panel');
  const btnEmb = document.getElementById('btn-toggle-custom-emb');
  const btnCe = document.getElementById('btn-toggle-custom-ce');
  const btnApply = document.getElementById('btn-ml-apply');
  const btnScore = document.getElementById('btn-ml-quick-score');

  const embActive = catalogState.active?.embedding || {};
  const ceActive = catalogState.active?.reranker || {};
  if (summaryEl) {
    const embText = embActive.loaded
      ? `${embActive.model_id} (${(embActive.precision || '').toUpperCase()}, ${embActive.device})`
      : 'Not loaded yet';
    const ceText = ceActive.loaded
      ? `${ceActive.model_id} (${(ceActive.precision || '').toUpperCase()})`
      : 'Not loaded yet';
    summaryEl.innerHTML = `
      <span><strong>Active Embedding:</strong> ${escapeHtml(embText)}</span>
      <span><strong>Active Reranker:</strong> ${escapeHtml(ceText)}</span>`;
  }

  const perms = canControlMlModels(catalogState);
  const notices = [];
  if (catalogState.remote_mode) {
    if (perms.remoteManaged) {
      notices.push(`Remote ML Server connected (${catalogState.remote_url || 'remote'}): model switching and Quick Test execute on the remote server.`);
    } else if (catalogState.remote_error) {
      notices.push(catalogState.remote_error);
    } else {
      notices.push('Remote mode is active. Model selection is controlled on the remote server machine.');
    }
  } else if (!catalogState.onnx_runtime_ready) {
    notices.push("ONNX Runtime is not installed on this machine. Run 'agent-guidance --setup-runtime' to switch models.");
  }
  if (Array.isArray(catalogState.env_overridden) && catalogState.env_overridden.length > 0) {
    notices.push(`Environment override active (${catalogState.env_overridden.join(', ')}). Remove those variables to let dashboard choices take effect.`);
  }
  if (noticeEl) {
    if (notices.length) {
      const cls = (catalogState.remote_mode && perms.remoteManaged) ? 'ml-warn-info' : 'ml-warn-caution';
      noticeEl.className = `ml-warning-banner ${cls}`;
      noticeEl.innerHTML = notices.map(t => `<div>${escapeHtml(t)}</div>`).join('');
    } else {
      noticeEl.className = 'ml-warning-banner hidden';
      noticeEl.innerHTML = '';
    }
  }

  if (btnApply) btnApply.disabled = !perms.canApply;
  if (btnScore) btnScore.disabled = !perms.canScore;

  if (embGrid) {
    embGrid.classList.toggle('hidden', selection.embMode === 'custom');
    embGrid.innerHTML = (catalogState.embedding_presets || [])
      .map(p => renderPresetCardHtml(p, selection.embMode === 'preset' && selection.embPreset === p.id))
      .join('');
    embGrid.querySelectorAll('.ml-preset-card').forEach(btn => {
      btn.addEventListener('click', () => {
        selection.embMode = 'preset';
        selection.embPreset = btn.dataset.presetId;
        renderAll();
      });
    });
  }
  if (ceGrid) {
    ceGrid.classList.toggle('hidden', selection.ceMode === 'custom');
    ceGrid.innerHTML = (catalogState.reranker_presets || [])
      .map(p => renderPresetCardHtml(p, selection.ceMode === 'preset' && selection.cePreset === p.id))
      .join('');
    ceGrid.querySelectorAll('.ml-preset-card').forEach(btn => {
      btn.addEventListener('click', () => {
        selection.ceMode = 'preset';
        selection.cePreset = btn.dataset.presetId;
        renderAll();
      });
    });
  }

  if (embPanel) embPanel.classList.toggle('hidden', selection.embMode !== 'custom');
  if (cePanel) cePanel.classList.toggle('hidden', selection.ceMode !== 'custom');
  if (btnEmb) btnEmb.textContent = selection.embMode === 'custom' ? 'Choose Preset' : 'Use Custom Model';
  if (btnCe) btnCe.textContent = selection.ceMode === 'custom' ? 'Choose Preset' : 'Use Custom Model';
  syncCustomSourceVisibility('emb');
  syncCustomSourceVisibility('ce');
  renderTradeoffBox();
}

function renderTradeoffBox() {
  const warnEl = document.getElementById('ml-tradeoff-warning');
  if (!warnEl) return;
  const embChoice = selection.embMode === 'custom'
    ? { kind: 'custom' }
    : { kind: 'preset', preset: (catalogState.embedding_presets || []).find(p => p.id === selection.embPreset) };
  const ceChoice = selection.ceMode === 'custom'
    ? { kind: 'custom' }
    : { kind: 'preset', preset: (catalogState.reranker_presets || []).find(p => p.id === selection.cePreset) };

  const warnings = formatTradeoffWarnings(embChoice, ceChoice);
  if (!warnings.length) {
    warnEl.className = 'ml-warning-banner hidden';
    warnEl.innerHTML = '';
    return;
  }
  const hasHigh = warnings.some(w => w.level === 'high');
  const hasCaution = warnings.some(w => w.level === 'caution');
  const cls = hasHigh ? 'ml-warn-high' : (hasCaution ? 'ml-warn-caution' : 'ml-warn-info');
  warnEl.className = `ml-warning-banner ${cls}`;
  warnEl.innerHTML = warnings.map(w => `<div>${escapeHtml(w.text)}</div>`).join('');
}

function readCustomSlot(slot) {
  const source = getVal(`ml-custom-${slot}-source`) || 'hf';
  const base = {
    source,
    repo: source === 'hf' ? getVal(`ml-custom-${slot}-repo`) : undefined,
    onnx_file: source === 'hf' ? (getVal(`ml-custom-${slot}-file`) || undefined) : undefined,
    local_path: source === 'local' ? getVal(`ml-custom-${slot}-local`) : undefined,
  };
  if (slot === 'emb') {
    base.pooling = getVal('ml-custom-emb-pooling') || undefined;
    base.prompt_style = getVal('ml-custom-emb-prompt') || undefined;
  }
  return base;
}

async function onApplyModels() {
  const embCustom = selection.embMode === 'custom' ? readCustomSlot('emb') : null;
  const ceCustom = selection.ceMode === 'custom' ? readCustomSlot('ce') : null;
  if (embCustom) {
    const err = validateCustomInput(embCustom);
    if (err) {
      renderApplyStatus({ state: 'error', message: err });
      return;
    }
  }
  if (ceCustom) {
    const err = validateCustomInput(ceCustom);
    if (err) {
      renderApplyStatus({ state: 'error', message: err });
      return;
    }
  }

  const btn = document.getElementById('btn-ml-apply');
  if (btn) btn.disabled = true;
  try {
    const payload = buildApplyPayload({
      embMode: selection.embMode,
      embPreset: selection.embPreset,
      embCustom,
      ceMode: selection.ceMode,
      cePreset: selection.cePreset,
      ceCustom,
    });
    const res = await applyMlModels(payload);
    wasBusy = Boolean(res.apply_status && (res.apply_status.state === 'downloading' || res.apply_status.state === 'loading'));
    renderApplyStatus(res.apply_status);
    syncPolling(res.apply_status);
  } catch (e) {
    renderApplyStatus({ state: 'error', message: e.message });
    if (btn) btn.disabled = false;
  }
}

function renderApplyStatus(status) {
  const el = document.getElementById('ml-apply-status');
  const btn = document.getElementById('btn-ml-apply');
  if (!el || !status || status.state === 'idle') {
    if (el) el.className = 'ml-status-line hidden';
    return;
  }
  const busy = status.state === 'downloading' || status.state === 'loading';
  const perms = canControlMlModels(catalogState);
  if (btn) btn.disabled = busy || !perms.canApply;
  const cls = status.state === 'error'
    ? 'ml-status-err'
    : (status.state === 'ready' ? 'ml-status-ok' : 'ml-status-busy');
  const detail = status.error ? ` (${status.error})` : '';
  el.className = `ml-status-line ${cls}`;
  el.textContent = `${status.message || status.state}${detail}`;
}

function syncPolling(status) {
  const busy = status && (status.state === 'downloading' || status.state === 'loading');
  if (busy && !pollTimer) {
    pollTimer = setInterval(() => loadModels({ hydrate: false }), 1500);
  } else if (!busy && pollTimer) {
    clearInterval(pollTimer);
    pollTimer = null;
  }
}

async function onRunQuickScore() {
  const btn = document.getElementById('btn-ml-quick-score');
  const box = document.getElementById('ml-quick-score-result');
  if (btn) btn.disabled = true;
  if (box) {
    box.className = 'ml-quick-results';
    box.textContent = catalogState.remote_mode
      ? 'Running 5 sample queries on remote ML server...'
      : 'Running 5 local sample queries...';
  }
  try {
    const res = await runMlQuickScore();
    if (!box) return;
    const emb = res.embedding || {};
    const ce = res.reranker || {};
    const rows = (res.cases || []).map(c => {
      const embBadge = c.embedding_pass ? 'Pass' : 'Miss';
      const ceBadge = c.reranker_pass === null || c.reranker_pass === undefined
        ? '--'
        : (c.reranker_pass ? 'Pass' : 'Miss');
      return `<tr>
        <td>${escapeHtml(c.label)}</td>
        <td>${embBadge}</td>
        <td>${ceBadge}</td>
      </tr>`;
    }).join('');
    box.innerHTML = `
      <div class="ml-quick-header">
        <div>
          <div class="ml-quick-score-label">Quick Score</div>
          <div class="ml-quick-score-value">${Number(res.overall_score) || 0} / 100</div>
        </div>
        <div class="ml-quick-metrics">
          <div><strong>Embedding:</strong> ${escapeHtml(emb.model_id || 'unknown')} (${escapeHtml((emb.precision || '').toUpperCase())}) · ${Number(emb.top1_hits) || 0}/${Number(res.total_cases) || 5} · ${Number(emb.latency_ms) || 0} ms</div>
          <div><strong>Reranker:</strong> ${ce.loaded ? `${escapeHtml(ce.model_id || 'unknown')} (${escapeHtml((ce.precision || '').toUpperCase())}) · ${Number(ce.top1_hits) || 0}/${Number(res.total_cases) || 5} · ${Number(ce.latency_ms) || 0} ms` : 'Unavailable'}</div>
        </div>
      </div>
      <table class="ml-quick-table">
        <thead><tr><th>Sample Check</th><th>Embedding</th><th>Reranker</th></tr></thead>
        <tbody>${rows}</tbody>
      </table>`;
  } catch (e) {
    if (box) {
      box.className = 'ml-quick-results ml-status-err';
      box.textContent = `Quick test failed: ${e.message}`;
    }
  } finally {
    if (btn) btn.disabled = !canControlMlModels(catalogState).canScore;
  }
}
