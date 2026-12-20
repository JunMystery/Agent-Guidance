import { el, escapeHtml } from '../dom.js';
import { fetchToolRules, saveToolRules, saveAutoSkillSelection, revertToolRules } from '../api.js';
import { showConfirm } from '../dialog.js';
import { t } from '../i18n/index.js';

let currentRulesData = null;

function scopeBadgeMeta(scope) {
  if (scope === 'project') return { cls: 'badge-override', label: t('rules.scope_project') || 'Project' };
  if (scope === 'global') return { cls: 'badge-global', label: t('rules.scope_global') || 'Global' };
  return { cls: 'badge-default', label: t('rules.scope_default') || 'Default' };
}

function autoSkillDesc(enabled) {
  return enabled
    ? (t('rules.auto_skill_on_desc') || 'Agent evaluates matched skills and loads relevant ones directly without ask_question.')
    : (t('rules.auto_skill_off_desc') || 'Agent must prompt via ask_question and wait for user_confirmed=true before loading skills.');
}

function buildAutoSkillBannerHtml(data) {
  const enabled = data.auto_select_skills !== false;
  const scope = data.auto_select_skills_scope || 'default';
  const badge = scopeBadgeMeta(scope);
  const desc = autoSkillDesc(enabled);
  const stateLabel = enabled
    ? (t('rules.state_on') || 'ON')
    : (t('rules.state_off') || 'OFF');

  return `
    <div id="auto-skill-policy-banner" class="rules-policy-banner">
      <div class="rules-policy-info">
        <div class="rules-policy-title-row">
          <strong class="rules-policy-title">${escapeHtml(t('rules.auto_skill_title') || 'Auto Skill Selection')}</strong>
          <span id="auto-skill-scope-badge" class="badge ${badge.cls}">${escapeHtml(badge.label)}</span>
          <span id="auto-skill-state-pill" class="badge ${enabled ? 'badge-policy-on' : 'badge-policy-off'}">${escapeHtml(stateLabel)}</span>
        </div>
        <div id="auto-skill-policy-desc" class="rules-policy-desc">${escapeHtml(desc)}</div>
      </div>
      <label class="toggle-switch" title="${escapeHtml(t('rules.auto_skill_title') || 'Auto Skill Selection')}">
        <input type="checkbox" id="toggle-auto-select-skills" role="switch" aria-checked="${enabled ? 'true' : 'false'}" ${enabled ? 'checked' : ''}>
        <span class="toggle-slider" aria-hidden="true"></span>
      </label>
    </div>
  `;
}

function updateHeaderOverrideState(container, project, hasOverride) {
  const isGlobal = !project || project === 'all';
  if (isGlobal) return;
  const headerBadge = container.querySelector('#rules-header-scope-badge');
  if (headerBadge) {
    headerBadge.className = hasOverride ? 'badge badge-override' : 'badge badge-inherited';
    headerBadge.textContent = hasOverride
      ? (t('rules.project_override') || 'Project Override')
      : (t('rules.inherited_global') || 'Inherited from Global');
  }
  const actionsWrap = container.querySelector('#rules-header-actions');
  if (hasOverride && actionsWrap && !container.querySelector('#btn-revert-rules')) {
    const btn = document.createElement('button');
    btn.id = 'btn-revert-rules';
    btn.className = 'btn btn-sm btn-danger';
    btn.style.marginRight = '8px';
    btn.textContent = t('rules.revert_global') || 'Revert to Global';
    actionsWrap.insertBefore(btn, actionsWrap.firstChild);
    bindRevertEvent(btn, project);
  }
}

export async function renderRulesView() {
  const container = el('view-rules');
  if (!container) return;

  const projectSelect = el('project-selector');
  const project = projectSelect ? projectSelect.value : 'all';

  container.innerHTML = `<div class="loading" style="padding:24px;text-align:center">${escapeHtml(t('common.loading') || 'Loading...')}</div>`;

  try {
    currentRulesData = await fetchToolRules(project);
    buildRulesHtml(container, currentRulesData, project);
  } catch (err) {
    container.innerHTML = `<div class="error-banner" style="display:block;margin:16px;">Failed to load rules: ${escapeHtml(err.message)}</div>`;
  }
}

function buildRulesHtml(container, data, project) {
  const isGlobal = !project || project === 'all';
  const hasOverride = data.has_project_override;

  const scopeBadge = isGlobal
    ? `<span id="rules-header-scope-badge" class="badge badge-global">${escapeHtml(t('rules.global_config') || 'Global Config')}</span>`
    : hasOverride
    ? `<span id="rules-header-scope-badge" class="badge badge-override">${escapeHtml(t('rules.project_override') || 'Project Override')}</span>`
    : `<span id="rules-header-scope-badge" class="badge badge-inherited">${escapeHtml(t('rules.inherited_global') || 'Inherited from Global')}</span>`;

  const revertBtnHtml = (!isGlobal && hasOverride)
    ? `<button id="btn-revert-rules" class="btn btn-sm btn-danger" style="margin-right:8px;">${escapeHtml(t('rules.revert_global') || 'Revert to Global')}</button>`
    : '';

  let html = `
    <div class="rules-view-header" style="display:flex;justify-content:space-between;align-items:center;padding:16px 20px;border-bottom:1px solid var(--border-color);background:var(--bg-secondary);flex-wrap:wrap;gap:12px;">
      <div>
        <h2 style="margin:0 0 4px 0;font-size:18px;display:flex;align-items:center;gap:8px;">
          <span>${escapeHtml(t('rules.title') || 'Tool Rules')}</span>
          ${scopeBadge}
        </h2>
        <div style="font-size:12px;color:var(--text-secondary);">
          ${isGlobal ? escapeHtml(t('rules.global_desc') || 'Default rules applied to all workspaces.') : escapeHtml(t('rules.project_desc') || 'Custom rules for this project:') + ' <code>' + escapeHtml(project) + '</code>'}
        </div>
        <div style="font-size:11px;color:var(--text-muted);margin-top:4px;">
          ${escapeHtml(t('rules.precedence_note') || "Precedence: User's main rules (AGENTS.md, RULES.md) always override tool rules.")}
        </div>
      </div>
      <div id="rules-header-actions" style="display:flex;align-items:center;gap:8px;">
        ${revertBtnHtml}
        <button id="btn-save-rules" class="btn btn-sm btn-primary">${escapeHtml(t('rules.save_all') || 'Save Changes')}</button>
      </div>
    </div>
    <div id="rules-status-msg" style="display:none;padding:8px 20px;font-size:13px;"></div>
    ${buildAutoSkillBannerHtml(data)}
    <div class="rules-grid" style="display:grid;grid-template-columns:repeat(auto-fill, minmax(360px, 1fr));gap:16px;padding:0 20px 20px 20px;">
  `;

  for (const tool of data.tools) {
    const safeName = escapeHtml(tool.name);
    const badge = scopeBadgeMeta(tool.scope);

    html += `
      <div class="card rule-card" data-tool="${safeName}" style="background:var(--bg-secondary);border:1px solid var(--border-color);border-radius:var(--border-radius-md);padding:14px;display:flex;flex-direction:column;gap:10px;">
        <div style="display:flex;justify-content:space-between;align-items:center;">
          <div style="display:flex;align-items:center;gap:8px;">
            <strong style="font-family:var(--font-mono);font-size:14px;color:var(--color-primary);">${safeName}</strong>
            <span class="badge ${badge.cls}" style="font-size:10px;">${escapeHtml(badge.label)}</span>
          </div>
          <label class="switch" title="Enable/Disable rule" style="display:flex;align-items:center;gap:6px;cursor:pointer;font-size:12px;color:var(--text-secondary);">
            <input type="checkbox" class="rule-enable-toggle" data-tool="${safeName}" ${tool.enabled ? 'checked' : ''}>
            <span>${tool.enabled ? 'Enabled' : 'Disabled'}</span>
          </label>
        </div>
        <div>
          <textarea class="rule-text-input" data-tool="${safeName}" rows="4" style="width:100%;box-sizing:border-box;resize:vertical;font-family:var(--font-mono);font-size:12px;padding:8px;border-radius:var(--border-radius-sm);background:var(--bg-tertiary);color:var(--text-primary);border:1px solid var(--border-color);line-height:1.4;">${escapeHtml(tool.rule)}</textarea>
        </div>
        <div style="display:flex;justify-content:space-between;align-items:center;margin-top:auto;padding-top:4px;">
          <button class="btn btn-xs btn-outline btn-reset-default" data-tool="${safeName}" data-default="${escapeHtml(tool.default_rule)}" style="font-size:11px;padding:3px 8px;">${escapeHtml(t('rules.reset_default') || 'Reset Default')}</button>
          <span style="font-size:11px;color:var(--text-muted);">${escapeHtml(toolRoleLabel(tool.name))}</span>
        </div>
      </div>
    `;
  }

  html += `</div>`;
  container.innerHTML = html;
  bindRulesEvents(container, project);
}

const TOOL_ROLE_LABELS = {
  task_pipeline: 'Turn 1 Init',
  select_skills: 'Skill Routing',
  guidance: 'Workflow Guidance',
  project_context: 'Code Reader',
  workflow_gate: 'Workflow Guard',
  session_continuity: 'Session State',
};

function toolRoleLabel(name) {
  return TOOL_ROLE_LABELS[name] || 'Workflow Guard';
}

function bindRevertEvent(revertBtn, project) {
  revertBtn.addEventListener('click', async () => {
    const ok = await showConfirm({
      title: t('rules.revert_global') || 'Revert to Global',
      message: t('rules.revert_confirm_msg') || 'Revert project rules to global configuration?',
      variant: 'danger',
    });
    if (!ok) return;
    revertBtn.disabled = true;
    try {
      await revertToolRules(project);
      showStatusMsg(t('rules.revert_success') || 'Project rules reverted to global!', 'success');
      await renderRulesView();
    } catch (e) {
      showStatusMsg('Failed to revert: ' + e.message, 'error');
      revertBtn.disabled = false;
    }
  });
}

function applyAutoSkillUiState(container, enabled, scope) {
  const pill = container.querySelector('#auto-skill-state-pill');
  if (pill) {
    pill.className = `badge ${enabled ? 'badge-policy-on' : 'badge-policy-off'}`;
    pill.textContent = enabled ? (t('rules.state_on') || 'ON') : (t('rules.state_off') || 'OFF');
  }
  const badgeEl = container.querySelector('#auto-skill-scope-badge');
  if (badgeEl && scope) {
    const badge = scopeBadgeMeta(scope);
    badgeEl.className = `badge ${badge.cls}`;
    badgeEl.textContent = badge.label;
  }
  const descEl = container.querySelector('#auto-skill-policy-desc');
  if (descEl) {
    descEl.textContent = autoSkillDesc(enabled);
  }
}

function bindRulesEvents(container, project) {
  const autoToggle = container.querySelector('#toggle-auto-select-skills');
  if (autoToggle) {
    autoToggle.addEventListener('change', async () => {
      const nextVal = autoToggle.checked;
      const prevVal = !nextVal;
      const prevScope = currentRulesData?.auto_select_skills_scope || 'default';
      autoToggle.disabled = true;
      autoToggle.setAttribute('aria-checked', nextVal ? 'true' : 'false');

      try {
        const res = await saveAutoSkillSelection(project, nextVal);
        const newScope = res.scope || (project && project !== 'all' ? 'project' : 'global');
        if (currentRulesData) {
          currentRulesData.auto_select_skills = nextVal;
          currentRulesData.auto_select_skills_scope = newScope;
          currentRulesData.auto_select_skills_overridden = newScope === 'project';
          if (newScope === 'project') currentRulesData.has_project_override = true;
        }
        applyAutoSkillUiState(container, nextVal, newScope);
        updateHeaderOverrideState(container, project, newScope === 'project');
        showStatusMsg(
          nextVal
            ? (t('rules.auto_skill_saved_on') || 'Auto Skill Selection enabled and saved.')
            : (t('rules.auto_skill_saved_off') || 'Auto Skill Selection disabled — manual confirmation required.'),
          'success',
        );
      } catch (e) {
        autoToggle.checked = prevVal;
        autoToggle.setAttribute('aria-checked', prevVal ? 'true' : 'false');
        applyAutoSkillUiState(container, prevVal, prevScope);
        showStatusMsg((t('rules.auto_skill_save_failed') || 'Failed to update Auto Skill Selection:') + ' ' + e.message, 'error');
      } finally {
        autoToggle.disabled = false;
      }
    });
  }

  const saveBtn = container.querySelector('#btn-save-rules');
  if (saveBtn) {
    saveBtn.addEventListener('click', async () => {
      saveBtn.disabled = true;
      saveBtn.textContent = 'Saving...';
      const rules = {};
      container.querySelectorAll('.rule-card').forEach(card => {
        const name = card.dataset.tool;
        const enabled = card.querySelector('.rule-enable-toggle')?.checked ?? true;
        const rule = card.querySelector('.rule-text-input')?.value ?? '';
        rules[name] = { enabled, rule };
      });

      try {
        await saveToolRules(project, rules);
        showStatusMsg(t('rules.save_success') || 'Rules saved successfully!', 'success');
        await renderRulesView();
      } catch (e) {
        showStatusMsg('Failed to save rules: ' + e.message, 'error');
        saveBtn.disabled = false;
        saveBtn.textContent = t('rules.save_all') || 'Save Changes';
      }
    });
  }

  const revertBtn = container.querySelector('#btn-revert-rules');
  if (revertBtn) {
    bindRevertEvent(revertBtn, project);
  }

  container.querySelectorAll('.btn-reset-default').forEach(btn => {
    btn.addEventListener('click', () => {
      const defaultRule = btn.dataset.default;
      const card = btn.closest('.rule-card');
      if (card) {
        const textarea = card.querySelector('.rule-text-input');
        const toggle = card.querySelector('.rule-enable-toggle');
        if (textarea) textarea.value = defaultRule;
        if (toggle) {
          toggle.checked = true;
          const label = toggle.nextElementSibling;
          if (label) label.textContent = 'Enabled';
        }
      }
    });
  });

  container.querySelectorAll('.rule-enable-toggle').forEach(t => {
    t.addEventListener('change', () => {
      const label = t.nextElementSibling;
      if (label) label.textContent = t.checked ? 'Enabled' : 'Disabled';
    });
  });
}

function showStatusMsg(msg, type) {
  const elMsg = el('rules-status-msg');
  if (!elMsg) return;
  elMsg.style.display = 'block';
  elMsg.style.color = type === 'success' ? 'var(--color-success, #22c55e)' : 'var(--color-danger, #ef4444)';
  elMsg.style.background = type === 'success' ? 'rgba(34, 197, 94, 0.1)' : 'rgba(239, 68, 68, 0.1)';
  elMsg.textContent = msg;
  setTimeout(() => { if (elMsg) elMsg.style.display = 'none'; }, 4000);
}
