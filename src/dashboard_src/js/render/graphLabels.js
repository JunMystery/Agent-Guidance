// Radial Outward Graph Labels with Hub LOD, BBox Collision Culling, and Halos

export function computeHubThreshold(nodes) {
  const degs = nodes.map(n => n.deg || 0).filter(d => d > 0).sort((a, b) => b - a);
  if (!degs.length) return 5;
  const top12Idx = Math.floor(degs.length * 0.12);
  return Math.max(5, degs[top12Idx] || 5);
}

function shouldShowNodeLabel(n, isTarget, isNeighbor, activeTargetId, activeCommKey, scale) {
  if (isTarget || isNeighbor) return true;
  if (activeTargetId) return false;
  if (activeCommKey) return n.commKey === activeCommKey && (n.isHub || scale >= 0.72);
  if (scale >= 1.15) return true;
  if (scale >= 0.75) return n.isHub || n.deg >= 4;
  return n.isHub && n.deg >= 6;
}

function collectLabelCandidates(nodeArr, opts) {
  const { selectedId, hoverId, activeCommKey, neighborIds, scale, isNodeMatched } = opts;
  const activeTargetId = selectedId || hoverId;
  const candidates = [];

  for (const n of nodeArr) {
    if (isNodeMatched && !isNodeMatched(n)) continue;
    const isTarget = n.id === activeTargetId;
    const isNeighbor = Boolean(activeTargetId && neighborIds && neighborIds.has(n.id));
    if (!shouldShowNodeLabel(n, isTarget, isNeighbor, activeTargetId, activeCommKey, scale)) continue;

    candidates.push({
      node: n,
      isTarget,
      isNeighbor,
      isHigh: isTarget || isNeighbor || (activeCommKey && n.commKey === activeCommKey),
      priority: isTarget ? 3 : (isNeighbor ? 2 : (n.isHub ? 1 : 0))
    });
  }

  candidates.sort((a, b) => (b.priority - a.priority) || ((b.node.deg || 0) - (a.node.deg || 0)));
  return candidates;
}

function hasBoxOverlap(box, placedBoxes, pad = 3) {
  for (const b of placedBoxes) {
    if (!(box.x2 + pad < b.x1 || box.x1 - pad > b.x2 || box.y2 + pad < b.y1 || box.y1 - pad > b.y2)) {
      return true;
    }
  }
  return false;
}

export function drawNodeLabels(ctx, nodeArr, opts) {
  const { scale, outerArcR = 0, reservedBoxes = [] } = opts;
  const candidates = collectLabelCandidates(nodeArr, opts);
  const placedBoxes = [...reservedBoxes];
  const baseFont = Math.max(8, Math.min(11, Math.round(9.5 / Math.sqrt(Math.max(scale, 0.35)))));

  ctx.save();
  ctx.textBaseline = 'middle';

  for (const { node: n, isTarget, isNeighbor, isHigh } of candidates) {
    const fontSize = isTarget ? baseFont + 1 : baseFont;
    ctx.font = `${isHigh ? '600 ' : '400 '}${fontSize}px Inter, -apple-system, sans-serif`;

    const rawLabel = String(n.label ?? n.id ?? '');
    const labelText = (!isHigh && rawLabel.length > 22) ? (rawLabel.slice(0, 20) + '...') : rawLabel;
    const tw = ctx.measureText(labelText).width;

    const angle = n.angle ?? 0;
    const cos = Math.cos(angle);
    const sin = Math.sin(angle);
    const barOuter = (n.ringR || Math.hypot(n.x, n.y)) + (n.radius || 4) + (n.barLen || 4);
    const labelR = Math.max(outerArcR, n.outerArcR || 0, barOuter) + 10;
    const lx = cos * labelR;
    const ly = sin * labelR;
    const alignRight = cos < 0;

    const box = {
      x1: alignRight ? (lx - tw - 3) : (lx - 2),
      y1: ly - fontSize * 0.65,
      x2: alignRight ? (lx + 2) : (lx + tw + 3),
      y2: ly + fontSize * 0.65
    };

    if (!isTarget && hasBoxOverlap(box, placedBoxes)) continue;
    placedBoxes.push(box);

    ctx.textAlign = alignRight ? 'right' : 'left';
    ctx.strokeStyle = '#080c14';
    ctx.lineWidth = 2.6;
    ctx.lineJoin = 'round';
    ctx.strokeText(labelText, lx, ly);

    ctx.fillStyle = isTarget ? '#00e5ff' : (isNeighbor ? '#e0f2fe' : (n.isHub ? '#f8fafc' : '#cbd5e1'));
    ctx.fillText(labelText, lx, ly);
  }
  ctx.restore();
}
