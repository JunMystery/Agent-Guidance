// Basename extraction, density node scaling, collision-culled labels, and hover tooltip for File Dependencies.

export function extractFileBasename(node) {
  const fullPath = String((node && (node.label || node.file || node.path || node.id)) || '').replace(/\\/g, '/');
  const parts = fullPath.split('/').filter(Boolean);
  const baseName = parts.length ? parts[parts.length - 1] : String((node && node.id) || '');
  const parentName = parts.length >= 2 ? parts[parts.length - 2] : '';
  return { fullPath, baseName, parentName };
}

export function disambiguateFileLabels(nodes = []) {
  const parsed = new Map();
  const baseCounts = new Map();

  for (const n of nodes) {
    const info = extractFileBasename(n);
    parsed.set(n.id, info);
    baseCounts.set(info.baseName, (baseCounts.get(info.baseName) || 0) + 1);
  }

  const result = new Map();
  for (const n of nodes) {
    const info = parsed.get(n.id);
    const isDup = (baseCounts.get(info.baseName) || 0) > 1 && info.parentName;
    result.set(n.id, isDup ? `${info.parentName}/${info.baseName}` : info.baseName);
  }
  return result;
}

export function computeDensityNodeScale(visibleCount = 0, zoom = 1, isIsolated = false) {
  const z = Math.max(0.25, Number(zoom) || 1);
  if (isIsolated) {
    return Math.min(1.0, Math.max(0.72, 0.78 * Math.sqrt(Math.max(0.5, z))));
  }
  const count = Math.max(0, Number(visibleCount) || 0);
  const base = count <= 40 ? 1.0 : Math.max(0.36, 1 / (1 + Math.sqrt((count - 40) / 140)));
  const zoomBoost = z > 1 ? Math.min(1.5, 1 + (z - 1) * 0.35) : 1;
  return Math.min(1.05, Math.max(0.34, Math.round(base * zoomBoost * 1000) / 1000));
}

function boxesOverlap(a, b) {
  return !(a.x2 < b.x1 || a.x1 > b.x2 || a.y2 < b.y1 || a.y1 > b.y2);
}

function rankOverviewNodes(nodes) {
  const byCluster = new Map();
  for (const n of nodes) {
    if (!byCluster.has(n.clusterKey)) byCluster.set(n.clusterKey, []);
    byCluster.get(n.clusterKey).push(n);
  }
  const queues = Array.from(byCluster.values()).map((list) =>
    list.sort((a, b) => ((b.deg || 0) - (a.deg || 0)) || ((b.depthNorm || 0) - (a.depthNorm || 0)))
  );
  const ordered = [];
  let round = 0;
  let added = true;
  while (added) {
    added = false;
    for (const q of queues) {
      if (round < q.length) {
        ordered.push(q[round]);
        added = true;
      }
    }
    round++;
  }
  return ordered;
}

export function selectVisibleFileLabels(sortedNodes = [], opts = {}) {
  const {
    selectedId = null,
    hoverId = null,
    activeId = null,
    neighborSet = new Set(),
    isoSet = null,
    zoom = 1,
    reservedBoxes = [],
    measureWidth = (txt) => txt.length * 6.8,
    maxOverviewLabels = 14
  } = opts;

  const isIsoMode = Boolean(activeId || isoSet);
  const cap = isIsoMode ? 28 : (zoom >= 1.45 ? Math.max(maxOverviewLabels, 24) : maxOverviewLabels);
  const priorityNodes = [];
  const overviewPool = [];

  for (const n of sortedNodes) {
    const isSel = n.id === selectedId;
    const isHov = n.id === hoverId;
    const isNbr = neighborSet.has(n.id);
    const inIso = isoSet ? isoSet.has(n.id) : false;

    if (isSel || isHov) {
      priorityNodes.push(n);
    } else if (isIsoMode && (isNbr || inIso)) {
      overviewPool.push(n);
    } else if (!isIsoMode && ((n.deg || 0) >= 1)) {
      overviewPool.push(n);
    }
  }

  const ranked = isIsoMode
    ? overviewPool.sort((a, b) => ((b.deg || 0) - (a.deg || 0)) || ((b.depthNorm || 0) - (a.depthNorm || 0)))
    : rankOverviewNodes(overviewPool);

  const placedBoxes = reservedBoxes.map((b) => ({ ...b }));
  const chosen = [...priorityNodes.sort((a, b) => (a.id === selectedId ? -1 : 1)), ...ranked.slice(0, cap * 2)];
  const labelMap = disambiguateFileLabels(chosen);
  const out = [];
  let nonForceCount = 0;

  for (const n of chosen) {
    const isForce = n.id === selectedId || n.id === hoverId;
    if (!isForce && nonForceCount >= cap) break;
    const text = labelMap.get(n.id) || extractFileBasename(n).baseName;
    const tw = Math.max(24, measureWidth(text));
    const ly = n.sy + (n.sRadius || 6) + 5;
    const box = { x1: n.sx - tw * 0.5 - 4, y1: ly - 2, x2: n.sx + tw * 0.5 + 4, y2: ly + 15 };

    if (!isForce && placedBoxes.some((b) => boxesOverlap(box, b))) continue;
    placedBoxes.push(box);
    if (!isForce) nonForceCount++;
    out.push({ node: n, text, x: n.sx, y: ly, isSelected: n.id === selectedId, isHover: n.id === hoverId });
  }
  return out;
}

export function drawFileLabelsAndTooltip(ctx, labelEntries, hoverNode, W, H) {
  ctx.save();
  ctx.font = '600 12px Inter, sans-serif';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'top';
  for (const item of labelEntries) {
    ctx.lineWidth = 3.2;
    ctx.strokeStyle = '#080c14';
    ctx.strokeText(item.text, item.x, item.y);
    ctx.fillStyle = item.isSelected ? '#00e5ff' : (item.isHover ? '#f8fafc' : '#e2e8f0');
    ctx.fillText(item.text, item.x, item.y);
  }
  ctx.restore();

  if (!hoverNode) return;
  const { fullPath } = extractFileBasename(hoverNode);
  const meta = `${hoverNode.loc || 0} lines | In: ${hoverNode.in_degree || 0} | Out: ${hoverNode.out_degree || 0}`;

  ctx.save();
  ctx.font = '600 12px monospace';
  const maxTextW = Math.max(180, W - 40);
  let shownPath = fullPath;
  while (shownPath.length > 16 && ctx.measureText(shownPath).width > maxTextW) {
    shownPath = `...${shownPath.slice(Math.max(4, shownPath.length - Math.floor(shownPath.length * 0.85)))}`;
  }
  const pathW = ctx.measureText(shownPath).width;
  ctx.font = '500 11px Inter, sans-serif';
  const metaW = ctx.measureText(meta).width;

  const boxW = Math.min(W - 16, Math.max(pathW, metaW) + 20);
  const boxH = 42;
  const x = Math.max(8, Math.min(W - boxW - 8, hoverNode.sx + 14));
  const y = Math.max(8, Math.min(H - boxH - 8, hoverNode.sy - boxH - 8));

  ctx.fillStyle = 'rgba(11, 17, 30, 0.94)';
  ctx.strokeStyle = hoverNode.clusterColor || '#38bdf8';
  ctx.lineWidth = 1.2;
  ctx.beginPath();
  if (ctx.roundRect) ctx.roundRect(x, y, boxW, boxH, 6);
  else ctx.rect(x, y, boxW, boxH);
  ctx.fill();
  ctx.stroke();

  ctx.textAlign = 'left';
  ctx.textBaseline = 'top';
  ctx.font = '600 12px monospace';
  ctx.fillStyle = '#f8fafc';
  ctx.fillText(shownPath, x + 10, y + 6);

  ctx.font = '500 11px Inter, sans-serif';
  ctx.fillStyle = '#94a3b8';
  ctx.fillText(meta, x + 10, y + 23);
  ctx.restore();
}
