import assert from 'node:assert/strict';
import { describe, it, beforeEach } from 'node:test';

const mockState = {
  calls: [],
  queue: [],
};

globalThis.fetch = async (url, init) => {
  mockState.calls.push([url, init]);
  if (mockState.queue.length === 0) {
    throw new Error(`Unexpected fetch call: ${url}`);
  }
  return mockState.queue.shift();
};

const { fetchToolRules, saveToolRules, saveAutoSkillSelection } = await import('../../js/rulesApi.js');

function okJson(payload) {
  return {
    ok: true,
    status: 200,
    statusText: 'OK',
    json: async () => payload,
  };
}

describe('rulesApi', () => {
  beforeEach(() => {
    mockState.calls = [];
    mockState.queue = [];
  });

  it('fetchToolRules requests global scope when project is all', async () => {
    mockState.queue.push(okJson({ status: 'ok', auto_select_skills: true, tools: [] }));
    const res = await fetchToolRules('all');
    assert.equal(res.auto_select_skills, true);
    assert.equal(mockState.calls.length, 1);
    assert.equal(mockState.calls[0][0], '/api/tool-rules?project=all');
  });

  it('saveAutoSkillSelection sends partial auto_select_skills payload for project scope', async () => {
    mockState.queue.push(okJson({ status: 'ok', scope: 'project', auto_select_skills: false }));
    const res = await saveAutoSkillSelection('/repo/demo', false);
    assert.equal(res.auto_select_skills, false);
    assert.equal(mockState.calls.length, 1);
    const [url, init] = mockState.calls[0];
    assert.equal(url, '/api/tool-rules?project=%2Frepo%2Fdemo');
    assert.equal(init.method, 'POST');
    assert.deepEqual(JSON.parse(init.body), { auto_select_skills: false });
  });

  it('saveToolRules sends rules payload without overwriting auto_select_skills', async () => {
    mockState.queue.push(okJson({ status: 'ok', scope: 'global' }));
    const rules = { guidance: { enabled: true, rule: 'Custom rule' } };
    await saveToolRules('all', rules);
    assert.equal(mockState.calls.length, 1);
    const [url, init] = mockState.calls[0];
    assert.equal(url, '/api/tool-rules?project=all');
    assert.deepEqual(JSON.parse(init.body), { rules });
  });

  it('throws readable error when response is not ok', async () => {
    mockState.queue.push({ ok: false, status: 500, statusText: 'Internal Server Error' });
    await assert.rejects(
      () => saveAutoSkillSelection('all', true),
      /Failed to update auto skill selection: Internal Server Error/,
    );
  });
});
