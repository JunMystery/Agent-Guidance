import { describe, it, expect, vi, beforeEach } from 'vitest';

const mockFetch = vi.fn();
vi.stubGlobal('fetch', mockFetch);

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
    mockFetch.mockReset();
  });

  it('fetchToolRules requests global scope when project is all', async () => {
    mockFetch.mockResolvedValueOnce(okJson({ status: 'ok', auto_select_skills: true, tools: [] }));
    const res = await fetchToolRules('all');
    expect(res.auto_select_skills).toBe(true);
    expect(mockFetch).toHaveBeenCalledTimes(1);
    expect(mockFetch.mock.calls[0][0]).toBe('/api/tool-rules?project=all');
  });

  it('saveAutoSkillSelection sends partial auto_select_skills payload for project scope', async () => {
    mockFetch.mockResolvedValueOnce(okJson({ status: 'ok', scope: 'project', auto_select_skills: false }));
    const res = await saveAutoSkillSelection('/repo/demo', false);
    expect(res.auto_select_skills).toBe(false);
    expect(mockFetch).toHaveBeenCalledTimes(1);
    const [url, init] = mockFetch.mock.calls[0];
    expect(url).toBe('/api/tool-rules?project=%2Frepo%2Fdemo');
    expect(init.method).toBe('POST');
    expect(JSON.parse(init.body)).toEqual({ auto_select_skills: false });
  });

  it('saveToolRules sends rules payload without overwriting auto_select_skills', async () => {
    mockFetch.mockResolvedValueOnce(okJson({ status: 'ok', scope: 'global' }));
    const rules = { guidance: { enabled: true, rule: 'Custom rule' } };
    await saveToolRules('all', rules);
    expect(mockFetch).toHaveBeenCalledTimes(1);
    const [url, init] = mockFetch.mock.calls[0];
    expect(url).toBe('/api/tool-rules?project=all');
    expect(JSON.parse(init.body)).toEqual({ rules });
  });

  it('throws readable error when response is not ok', async () => {
    mockFetch.mockResolvedValueOnce({ ok: false, status: 500, statusText: 'Internal Server Error' });
    await expect(saveAutoSkillSelection('all', true)).rejects.toThrow(
      'Failed to update auto skill selection: Internal Server Error',
    );
  });
});
