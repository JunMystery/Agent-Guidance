import test from 'node:test';
import assert from 'node:assert/strict';

import {
  canControlMlModels,
  validateCustomInput,
  buildApplyPayload,
  formatTradeoffWarnings,
  renderPresetCardHtml,
} from '../../js/render/mlSettingsView.js';

test('validateCustomInput rejects invalid Hugging Face repos and paths', () => {
  assert.ok(validateCustomInput(null));
  assert.ok(validateCustomInput({ source: 'hf', repo: '' }));
  assert.ok(validateCustomInput({ source: 'hf', repo: 'https://huggingface.co/a/b' }));
  assert.ok(validateCustomInput({ source: 'hf', repo: 'owner/../bad' }));
  assert.ok(validateCustomInput({ source: 'hf', repo: 'owner/model', onnx_file: '../x.onnx' }));
  assert.ok(validateCustomInput({ source: 'hf', repo: 'owner/model', onnx_file: 'weights.bin' }));
  assert.equal(validateCustomInput({ source: 'hf', repo: 'Xenova/bge-reranker-base', onnx_file: 'onnx/model_fp16.onnx' }), null);
  assert.ok(validateCustomInput({ source: 'local', local_path: '   ' }));
  assert.equal(validateCustomInput({ source: 'local', local_path: '~/.agent-guidance/models/custom' }), null);
});

test('buildApplyPayload selects preset or custom per slot independently', () => {
  const payload = buildApplyPayload({
    embMode: 'preset',
    embPreset: 'jina-code-int8',
    embCustom: null,
    ceMode: 'custom',
    cePreset: 'bge-base-int8',
    ceCustom: { source: 'hf', repo: 'Xenova/bge-reranker-large', onnx_file: 'onnx/model_int8.onnx' },
  });
  assert.deepEqual(payload, {
    embedding: { preset: 'jina-code-int8' },
    reranker: { custom: { source: 'hf', repo: 'Xenova/bge-reranker-large', onnx_file: 'onnx/model_int8.onnx' } },
  });
});

test('formatTradeoffWarnings surfaces high RAM, re-index, and custom warnings', () => {
  const warnings = formatTradeoffWarnings(
    { kind: 'preset', preset: { label: 'MiniLM L6', warning_level: 'info', tradeoff_note: 'Re-embeds project symbols.' } },
    { kind: 'preset', preset: { label: 'BGE Large FP32', warning_level: 'high', tradeoff_note: 'Needs >4 GB RAM.' } },
  );
  assert.equal(warnings.length, 2);
  assert.equal(warnings[0].level, 'info');
  assert.equal(warnings[1].level, 'high');

  const customWarnings = formatTradeoffWarnings({ kind: 'custom' }, { kind: 'custom' });
  assert.equal(customWarnings.length, 2);
  assert.ok(customWarnings[0].text.includes('re-index'));
});

test('renderPresetCardHtml escapes dynamic text and renders score bars', () => {
  const html = renderPresetCardHtml({
    id: 'test-preset',
    slot: 'embedding',
    label: '<img src=x onerror=alert(1)>',
    tier: 'Max',
    precision: 'fp32',
    size_mb: 2136,
    ram_mb: 4200,
    quality_score: 5,
    speed_score: 1,
    ram_score: 1,
    recommended: false,
    cached: true,
    warning_level: 'high',
  }, true);
  assert.ok(!html.includes('<img src=x'));
  assert.ok(html.includes('&lt;img src=x onerror=alert(1)&gt;'));
  assert.ok(html.includes('is-selected'));
  assert.ok(html.includes('Downloaded'));
  assert.ok(html.includes('Heavy RAM'));
  assert.ok(html.includes('5/5'));
  assert.ok(html.includes('2.09 GB'));
});

test('canControlMlModels enables controls for connected remote v2.2.4+ server and disables offline/legacy', () => {
  assert.deepEqual(
    canControlMlModels({ remote_mode: true, remote_managed: true, remote_connected: true, onnx_runtime_ready: true }),
    { canApply: true, canScore: true, remoteManaged: true },
  );
  assert.deepEqual(
    canControlMlModels({ remote_mode: true, remote_managed: true, remote_connected: true, onnx_runtime_ready: false }),
    { canApply: false, canScore: true, remoteManaged: true },
  );
  assert.deepEqual(
    canControlMlModels({ remote_mode: true, remote_managed: false, remote_connected: false, onnx_runtime_ready: true }),
    { canApply: false, canScore: false, remoteManaged: false },
  );
  assert.deepEqual(
    canControlMlModels({ remote_mode: false, onnx_runtime_ready: false }),
    { canApply: false, canScore: true, remoteManaged: false },
  );
});
