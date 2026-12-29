import assert from 'node:assert/strict';
import test from 'node:test';

// Minimal document stub for pure DOM helper tests running under node --test
const nodes = new Map();
function makeNode(id) {
  return { id, textContent: '', className: '', style: {} };
}
globalThis.document = {
  getElementById(id) {
    if (!nodes.has(id)) nodes.set(id, makeNode(id));
    return nodes.get(id);
  },
  querySelector() { return null; },
  querySelectorAll() { return []; },
};
globalThis.localStorage = {
  getItem() { return 'en'; },
  setItem() {},
};

const { escapeHtml } = await import('../../js/dom.js');
const { renderHealthPanel } = await import('../../js/render/health.js');
const { renderGraphToolbar } = await import('../../js/render/graphToolbar.js');

test('escapeHtml neutralizes HTML metacharacters and quotes', () => {
  assert.equal(escapeHtml(''), '');
  assert.equal(escapeHtml(null), '');
  assert.equal(
    escapeHtml('<script>alert("x" & \'y\')</script>'),
    '&lt;script&gt;alert(&quot;x&quot; &amp; &#39;y&#39;)&lt;/script&gt;',
  );
  assert.equal(escapeHtml(42), '42');
});

test('renderHealthPanel displays reported engine/backend without stale candle-bert fallback', () => {
  nodes.clear();
  renderHealthPanel({
    status: 'ok',
    model_loaded: true,
    engine: 'ort-int8',
    backend: 'cpu',
    clients: 2,
  });
  assert.equal(nodes.get('out-engine').textContent, 'ort-int8');
  assert.equal(nodes.get('sys-embed-backend').textContent, 'cpu');
  assert.equal(nodes.get('sys-clients').textContent, '2');
  assert.equal(nodes.get('sys-daemon').className, 'hud-node-status status-ok');
  assert.equal(nodes.get('sys-model').className, 'hud-node-status status-ok');

  nodes.clear();
  renderHealthPanel({ status: 'down', model_loaded: false });
  assert.notEqual(nodes.get('sys-embed-backend').textContent, 'candle-bert');
  assert.notEqual(nodes.get('out-engine').textContent, 'candle-bert');
  assert.equal(nodes.get('sys-daemon').className, 'hud-node-status status-err');
  assert.equal(nodes.get('sys-model').className, 'hud-node-status status-warn');
});

test('renderHealthPanel handles Remote online, Remote offline, and mode toggle dot', () => {
  nodes.clear();
  renderHealthPanel({
    status: 'ok',
    mode: 'remote',
    remote_connected: true,
    model_loaded: true,
    engine: 'ort-fp32',
    backend: 'Microsoft DirectML (Remote)',
    embedding_model: 'jina-embeddings-v2-base-code',
    uptime_seconds: 120,
    clients: 1,
  });
  assert.equal(nodes.get('sys-model').textContent, 'loaded');
  assert.equal(nodes.get('sys-model').className, 'hud-node-status status-ok');
  assert.equal(nodes.get('sys-embed-backend').textContent, 'Microsoft DirectML (Remote)');
  assert.equal(nodes.get('hud-mode-dot').className, 'mode-status-dot is-remote-ok');

  nodes.clear();
  renderHealthPanel({
    status: 'ok',
    mode: 'remote',
    remote_connected: false,
    model_loaded: false,
    engine: 'remote-offline',
    backend: 'Remote Offline',
    uptime_seconds: 0,
  });
  assert.equal(nodes.get('sys-model').textContent, 'Remote Offline');
  assert.equal(nodes.get('sys-model').className, 'hud-node-status status-err');
  assert.equal(nodes.get('hud-mode-dot').className, 'mode-status-dot is-remote-err');

  // Verify active class and aria-pressed sync on both local and remote buttons.
  const makeBtn = (mode) => ({
    dataset: { mode },
    attrs: {},
    active: false,
    classList: { toggle(name, on) { if (name === 'active') this._parent.active = Boolean(on); } },
    setAttribute(k, v) { this.attrs[k] = v; },
  });
  const localBtn = makeBtn('local');
  localBtn.classList._parent = localBtn;
  const remoteBtn = makeBtn('remote');
  remoteBtn.classList._parent = remoteBtn;
  nodes.set('hud-mode-toggle', { querySelectorAll() { return [localBtn, remoteBtn]; } });

  renderHealthPanel({ status: 'ok', mode: 'remote', remote_connected: true });
  assert.equal(remoteBtn.active, true);
  assert.equal(remoteBtn.attrs['aria-pressed'], 'true');
  assert.equal(localBtn.active, false);
  assert.equal(localBtn.attrs['aria-pressed'], 'false');

  renderHealthPanel({ status: 'ok', mode: 'local' });
  assert.equal(localBtn.active, true);
  assert.equal(localBtn.attrs['aria-pressed'], 'true');
  assert.equal(remoteBtn.active, false);
  assert.equal(remoteBtn.attrs['aria-pressed'], 'false');
  assert.equal(nodes.get('hud-mode-dot').className, 'mode-status-dot is-local');
});

test('renderGraphToolbar defaults pulse checkbox to unchecked and respects explicit true', () => {
  const container = { innerHTML: '', querySelector() { return null; } };
  renderGraphToolbar(container, { activeMode: 'files', data: { nodes: [], edges: [] } });
  assert.ok(container.innerHTML.includes('id="toggle-pulse"'));
  assert.ok(!container.innerHTML.includes('id="toggle-pulse" checked'));

  renderGraphToolbar(container, { activeMode: 'files', data: { nodes: [], edges: [] }, pulseEnabled: true });
  assert.ok(container.innerHTML.includes('id="toggle-pulse" checked'));
});
