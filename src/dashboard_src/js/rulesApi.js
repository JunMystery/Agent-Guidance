// API calls for Tool Micro-Rules management
import { apiFetch } from './api.js';

function buildProjectQuery(project) {
  return project && project !== 'all' ? `?project=${encodeURIComponent(project)}` : '?project=all';
}

async function postToolRulesPayload(project, payload, errorPrefix) {
  const resp = await apiFetch(`/api/tool-rules${buildProjectQuery(project)}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  if (!resp.ok) throw new Error(`${errorPrefix}: ${resp.statusText}`);
  return resp.json();
}

export async function fetchToolRules(project) {
  const resp = await apiFetch(`/api/tool-rules${buildProjectQuery(project)}`);
  if (!resp.ok) throw new Error('Failed to fetch tool rules: ' + resp.statusText);
  return resp.json();
}

export async function saveToolRules(project, rules) {
  return postToolRulesPayload(project, { rules }, 'Failed to save tool rules');
}

export async function saveAutoSkillSelection(project, enabled) {
  return postToolRulesPayload(
    project,
    { auto_select_skills: Boolean(enabled) },
    'Failed to update auto skill selection',
  );
}

export async function revertToolRules(project) {
  if (!project || project === 'all') throw new Error('Project path required to revert');
  const resp = await apiFetch(`/api/tool-rules/revert?project=${encodeURIComponent(project)}`, {
    method: 'POST',
  });
  if (!resp.ok) throw new Error('Failed to revert tool rules: ' + resp.statusText);
  return resp.json();
}
