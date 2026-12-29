import { setText } from '../dom.js';
import { timeAgo, fmtDuration } from '../format.js';
import { t } from '../i18n/index.js';

export function syncModeToggleUI(mode, remoteConnected) {
  const normalized = mode === 'remote' ? 'remote' : 'local';
  const containers = [
    document.getElementById('hud-mode-toggle'),
    document.getElementById('settings-mode-toggle'),
  ];
  for (const box of containers) {
    if (!box || typeof box.querySelectorAll !== 'function') continue;
    box.querySelectorAll('[data-mode]').forEach((btn) => {
      const active = btn.dataset.mode === normalized;
      if (btn.classList && typeof btn.classList.toggle === 'function') {
        btn.classList.toggle('active', active);
      }
      if (typeof btn.setAttribute === 'function') {
        btn.setAttribute('aria-pressed', String(active));
      }
    });
  }
  const dot = document.getElementById('hud-mode-dot');
  if (dot) {
    if (normalized === 'remote') {
      dot.className = remoteConnected === false
        ? 'mode-status-dot is-remote-err'
        : 'mode-status-dot is-remote-ok';
    } else {
      dot.className = 'mode-status-dot is-local';
    }
  }
}

export function renderHealthPanel(h) {
  const modelLoaded = h.model_loaded !== undefined ? h.model_loaded : null;
  const clients = h.clients !== undefined ? h.clients : null;
  const isRemote = h.mode === 'remote';
  const remoteOffline = isRemote && h.remote_connected === false;

  const daemonStatus = h.status === 'ok' ? t('status.running') : t('status.stopped');
  setText('sys-daemon', daemonStatus);
  const daemonEl = document.getElementById('sys-daemon');
  if (daemonEl) {
    daemonEl.className = h.status === 'ok' ? 'hud-node-status status-ok' : 'hud-node-status status-err';
  }

  let modelStatus;
  let modelClass;
  if (remoteOffline) {
    modelStatus = t('status.remote_offline');
    modelClass = 'hud-node-status status-err';
  } else if (modelLoaded === null) {
    modelStatus = t('status.unknown');
    modelClass = 'hud-node-status status-warn';
  } else if (modelLoaded) {
    modelStatus = t('status.loaded');
    modelClass = 'hud-node-status status-ok';
  } else {
    modelStatus = t('status.unloaded');
    modelClass = 'hud-node-status status-warn';
  }

  setText('sys-model', modelStatus);
  const modelEl = document.getElementById('sys-model');
  if (modelEl) {
    modelEl.className = modelClass;
  }

  setText('sys-clients', clients === null ? '0' : String(clients));

  const engineBase = h.engine || t('status.unknown');
  const engineLabel = h.embedding_model
    ? `${h.embedding_model} (${engineBase})`
    : engineBase;
  const uptimeVal = h.uptime_seconds !== undefined && h.uptime_seconds !== null
    ? fmtDuration(h.uptime_seconds)
    : '--';

  setText('out-daemon-status', daemonStatus);
  setText('out-model-status', modelStatus);
  setText('out-engine', engineLabel);
  setText('out-uptime', uptimeVal);
  setText('out-clients', clients === null ? '0' : String(clients));
  setText('out-last-embed', h.last_embed_time ? timeAgo(h.last_embed_time) : t('status.active'));

  setText('sys-embed-model', modelStatus);
  setText('sys-embed-daemon', daemonStatus);
  setText('sys-embed-clients', clients === null ? '0' : String(clients));
  setText('sys-embed-backend', h.backend || h.engine || t('status.unknown'));

  if (h.mode) {
    syncModeToggleUI(h.mode, h.remote_connected);
    if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function' && typeof CustomEvent === 'function') {
      window.dispatchEvent(new CustomEvent('ag:health-mode', {
        detail: { mode: h.mode, remote_url: h.remote_url || '' },
      }));
    }
  }
}
