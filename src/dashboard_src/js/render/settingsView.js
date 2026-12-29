import { fetchServerConfig, saveServerConfig, testServerConnection, fetchData } from '../api.js';
import { showAlert } from '../dialog.js';
import { escapeHtml } from '../dom.js';
import { syncModeToggleUI } from './health.js';
import { initMlSettingsView, reloadMlModels } from './mlSettingsView.js';

let initialized = false;
let modeTogglesBound = false;
let activeMode = null;
let activeServerUrl = '';

export function syncActiveMode(mode, serverUrl) {
  if (mode === 'remote' || mode === 'local') {
    activeMode = mode;
    const modeEl = document.getElementById('setting-server-mode');
    if (modeEl) modeEl.value = mode;
  }
  if (typeof serverUrl === 'string' && serverUrl.trim()) {
    activeServerUrl = serverUrl.trim();
  }
}

function currentUiMode() {
  if (activeMode === 'remote' || activeMode === 'local') return activeMode;
  const hud = document.getElementById('hud-mode-toggle');
  const activeBtn = hud && typeof hud.querySelector === 'function'
    ? hud.querySelector('.mode-toggle-btn.active')
    : null;
  if (activeBtn && activeBtn.dataset && (activeBtn.dataset.mode === 'remote' || activeBtn.dataset.mode === 'local')) {
    return activeBtn.dataset.mode;
  }
  return null;
}

export function initModeToggles() {
  if (modeTogglesBound) return;
  modeTogglesBound = true;
  ['hud-mode-toggle', 'settings-mode-toggle'].forEach((id) => {
    const box = document.getElementById(id);
    if (!box) return;
    box.querySelectorAll('[data-mode]').forEach((btn) => {
      btn.addEventListener('click', () => onQuickModeSwitch(btn.dataset.mode));
    });
  });
}

async function onQuickModeSwitch(targetMode) {
  if (!targetMode || targetMode === currentUiMode()) return;
  if (targetMode === 'remote' && !activeServerUrl) {
    try {
      const res = await fetchServerConfig();
      activeServerUrl = (res && res.config && res.config.server && res.config.server.url || '').trim();
    } catch (_) {}
    if (!activeServerUrl) {
      if (typeof window !== 'undefined') window.location.hash = '#settings';
      const urlEl = document.getElementById('setting-server-url');
      if (urlEl) urlEl.focus();
      return;
    }
  }

  setModeButtonsDisabled(true);
  try {
    await saveServerConfig({ mode: targetMode, auto_configure_ide: false });
    activeMode = targetMode;
    const modeEl = document.getElementById('setting-server-mode');
    if (modeEl) modeEl.value = targetMode;
    syncModeToggleUI(targetMode, targetMode === 'remote' ? undefined : null);
    await fetchData({ force: true }).catch(() => {});
    if (initialized) {
      await reloadMlModels().catch(() => {});
    }
    if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function' && typeof CustomEvent === 'function') {
      window.dispatchEvent(new CustomEvent('ag:mode-changed', { detail: { mode: targetMode } }));
    }
  } catch (e) {
    await showAlert({
      title: 'Mode Switch Failed',
      message: e.message,
      variant: 'danger',
    });
  } finally {
    setModeButtonsDisabled(false);
  }
}

function setModeButtonsDisabled(disabled) {
  ['hud-mode-toggle', 'settings-mode-toggle'].forEach((id) => {
    const box = document.getElementById(id);
    if (!box) return;
    box.querySelectorAll('[data-mode]').forEach((btn) => {
      btn.disabled = disabled;
    });
  });
}

export async function initSettingsView() {
  initModeToggles();
  if (initialized) {
    await Promise.all([loadCurrentConfig(), reloadMlModels()]);
    return;
  }
  initialized = true;

  const btnTest = document.getElementById('btn-test-connection');
  const btnSave = document.getElementById('btn-save-server-config');
  const btnCopy = document.getElementById('btn-copy-cli-command');
  const urlEl = document.getElementById('setting-server-url');

  if (btnTest) btnTest.addEventListener('click', onTestConnection);
  if (btnSave) btnSave.addEventListener('click', onSaveConfig);
  if (btnCopy) btnCopy.addEventListener('click', onCopyCliCommand);
  if (urlEl) urlEl.addEventListener('input', updateCliHelper);

  await Promise.all([loadCurrentConfig(), initMlSettingsView()]);
}

async function loadCurrentConfig() {
  try {
    const res = await fetchServerConfig();
    if (!res || !res.config) return;

    const s = res.config.server || {};
    const d = res.config.dashboard || {};
    const modeEl = document.getElementById('setting-server-mode');
    const urlEl = document.getElementById('setting-server-url');
    const timeoutEl = document.getElementById('setting-server-timeout');
    const bindEl = document.getElementById('setting-server-bind');
    const dashPortEl = document.getElementById('setting-dashboard-port');

    activeMode = s.mode === 'remote' ? 'remote' : 'local';
    activeServerUrl = (s.url || '').trim();

    if (modeEl) modeEl.value = activeMode;
    if (urlEl) urlEl.value = s.url || 'http://127.0.0.1:11998';
    if (timeoutEl) timeoutEl.value = s.timeout_ms || 3500;
    if (bindEl) bindEl.value = d.bind || '127.0.0.1';
    if (dashPortEl) dashPortEl.value = d.port || 11997;

    syncModeToggleUI(activeMode, activeMode === 'remote' ? undefined : null);
    updateCliHelper();
  } catch (e) {
    console.warn('Failed to load server config:', e);
  }
}

function updateCliHelper() {
  const urlEl = document.getElementById('setting-server-url');
  const codeEl = document.getElementById('cli-helper-command');
  const url = (urlEl && urlEl.value.trim()) || 'http://127.0.0.1:11998';
  if (codeEl) {
    codeEl.textContent = `agent-guidance --set-server ${url}`;
  }
}

async function onCopyCliCommand() {
  const codeEl = document.getElementById('cli-helper-command');
  const btn = document.getElementById('btn-copy-cli-command');
  if (!codeEl) return;
  try {
    await navigator.clipboard.writeText(codeEl.textContent);
    if (btn) {
      const orig = btn.textContent;
      btn.textContent = 'Copied';
      setTimeout(() => { btn.textContent = orig; }, 2000);
    }
  } catch (e) {
    console.warn('Clipboard write failed:', e);
  }
}

async function onTestConnection() {
  const urlEl = document.getElementById('setting-server-url');
  const timeoutEl = document.getElementById('setting-server-timeout');
  const resultEl = document.getElementById('test-connection-result');
  const btn = document.getElementById('btn-test-connection');

  const url = urlEl ? urlEl.value.trim() : '';
  if (!url) {
    if (resultEl) {
      resultEl.innerHTML = '<span class="status-badge status-err">Missing Server URL</span>';
    }
    return;
  }

  const timeout = timeoutEl ? parseInt(timeoutEl.value, 10) || 3500 : 3500;

  if (btn) btn.disabled = true;
  if (resultEl) {
    resultEl.innerHTML = '<span style="color:var(--text-secondary)">Testing connection...</span>';
  }

  try {
    const res = await testServerConnection({
      url,
      timeout_ms: timeout,
    });

    if (res.status === 'ok') {
      const h = res.server_health || {};
      const latency = res.latency_ms !== undefined ? `${res.latency_ms} ms` : 'OK';
      resultEl.innerHTML = `
        <div style="background:rgba(16,185,129,0.1);border:1px solid #10b981;border-radius:6px;padding:8px 12px;margin-top:8px">
          <div style="color:#10b981;font-weight:600;margin-bottom:4px">Connected (${escapeHtml(latency)})</div>
          <div style="font-size:12px;color:var(--text-secondary)">
            Server: ${escapeHtml(h.engine || 'unknown')} (${escapeHtml(h.backend || 'unknown')}) | Version: ${escapeHtml(h.version || 'unknown')}
          </div>
          <div style="font-size:12px;color:var(--text-secondary)">
            Skills Loaded: ${Number(h.total_skills) || 0} (${Number(h.total_sections) || 0} sections)
          </div>
        </div>
      `;
    } else {
      resultEl.innerHTML = `
        <div style="background:rgba(239,68,68,0.1);border:1px solid #ef4444;border-radius:6px;padding:8px 12px;margin-top:8px">
          <div style="color:#ef4444;font-weight:600">Connection Failed</div>
          <div style="font-size:12px;color:var(--text-secondary)">${escapeHtml(res.message || 'Unknown error')}</div>
        </div>
      `;
    }
  } catch (e) {
    if (resultEl) {
      resultEl.innerHTML = `
        <div style="background:rgba(239,68,68,0.1);border:1px solid #ef4444;border-radius:6px;padding:8px 12px;margin-top:8px">
          <div style="color:#ef4444;font-weight:600">Connection Error</div>
          <div style="font-size:12px;color:var(--text-secondary)">${escapeHtml(e.message)}</div>
        </div>
      `;
    }
  } finally {
    if (btn) btn.disabled = false;
  }
}

async function onSaveConfig() {
  const modeEl = document.getElementById('setting-server-mode');
  const urlEl = document.getElementById('setting-server-url');
  const timeoutEl = document.getElementById('setting-server-timeout');
  const bindEl = document.getElementById('setting-server-bind');
  const dashPortEl = document.getElementById('setting-dashboard-port');
  const autoIdeEl = document.getElementById('setting-server-auto-ide');
  const btn = document.getElementById('btn-save-server-config');

  const mode = modeEl ? modeEl.value : 'remote';
  const url = urlEl ? urlEl.value.trim() : '';
  const timeout = timeoutEl ? parseInt(timeoutEl.value, 10) || 3500 : 3500;
  const dashboardBind = bindEl ? bindEl.value : '127.0.0.1';
  const dashboardPort = dashPortEl ? parseInt(dashPortEl.value, 10) || 11997 : 11997;
  const autoIde = autoIdeEl ? autoIdeEl.checked : true;

  if (btn) btn.disabled = true;

  try {
    const res = await saveServerConfig({
      mode,
      url,
      timeout_ms: timeout,
      dashboard_bind: dashboardBind,
      dashboard_port: dashboardPort,
      auto_configure_ide: autoIde,
    });

    await Promise.all([loadCurrentConfig(), reloadMlModels(), fetchData({ force: true })]);
    await showAlert({
      title: 'Configuration Saved',
      message: `${res.message}\nIDE Status: ${res.ide_configuration || 'Updated'}`,
      variant: 'success',
    });
  } catch (e) {
    await showAlert({
      title: 'Save Failed',
      message: e.message,
      variant: 'danger',
    });
  } finally {
    if (btn) btn.disabled = false;
  }
}
