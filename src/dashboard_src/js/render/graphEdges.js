// Bundled Cubic Bezier Edges, Arrowheads & Selective Photon Pulses Renderer

function computeBundleControls(src, tgt) {
  const pull = src.commKey === tgt.commKey ? 0.56 : 0.78;
  return {
    cp1x: src.x * (1 - pull) + src.bundleX * pull,
    cp1y: src.y * (1 - pull) + src.bundleY * pull,
    cp2x: tgt.x * (1 - pull) + tgt.bundleX * pull,
    cp2y: tgt.y * (1 - pull) + tgt.bundleY * pull
  };
}

function evalCubicBezier(p0, cp1, cp2, p3, t) {
  const u = 1 - t;
  const uu = u * u;
  const tt = t * t;
  return {
    x: uu * u * p0.x + 3 * uu * t * cp1.x + 3 * u * tt * cp2.x + tt * t * p3.x,
    y: uu * u * p0.y + 3 * uu * t * cp1.y + 3 * u * tt * cp2.y + tt * t * p3.y
  };
}

function resolveBundledEdgeStyle(e, src, tgt, opts) {
  const { activeTargetId, activeCommKey, commColorMap } = opts;
  const isSemantic = e.origin === 'semantic' || e.dashed;

  if (activeTargetId) {
    const isOut = e.source === activeTargetId;
    const isIn = e.target === activeTargetId;
    if (!isOut && !isIn) {
      return { highlighted: false, color: 'rgba(148, 163, 184, 0.05)', width: 0.5, dashed: isSemantic, arrow: false };
    }
    const color = isSemantic ? '#f472b6' : (isOut ? '#34d399' : '#a78bfa');
    return { highlighted: true, color, width: isSemantic ? 1.65 : 1.85, dashed: isSemantic, arrow: true };
  }

  if (activeCommKey) {
    const touches = src.commKey === activeCommKey || tgt.commKey === activeCommKey;
    if (!touches) {
      return { highlighted: false, color: 'rgba(148, 163, 184, 0.05)', width: 0.45, dashed: isSemantic, arrow: false };
    }
    const baseColor = isSemantic ? '#f472b6' : (commColorMap?.get(activeCommKey) || '#38bdf8');
    return { highlighted: true, color: baseColor, width: 1.35, dashed: isSemantic, alpha: 0.78, arrow: false };
  }

  if (isSemantic) {
    return { highlighted: false, color: 'rgba(244, 114, 182, 0.28)', width: 0.8, dashed: true, arrow: false };
  }
  if (e.type === 'calls') {
    return { highlighted: false, color: 'rgba(56, 189, 248, 0.22)', width: 0.85, dashed: false, arrow: false };
  }
  return { highlighted: false, color: 'rgba(167, 139, 250, 0.16)', width: 0.7, dashed: false, arrow: false };
}

function drawEdgePulse(ctx, src, tgt, ctrl, e, style, animTime) {
  const speed = e.type === 'calls' ? 0.38 : 0.30;
  const tHead = (animTime * speed + (e.offset || 0)) % 1.0;
  const tTail = Math.max(0, tHead - (style.highlighted ? 0.05 : 0.03));
  const cp1 = { x: ctrl.cp1x, y: ctrl.cp1y };
  const cp2 = { x: ctrl.cp2x, y: ctrl.cp2y };
  const head = evalCubicBezier(src, cp1, cp2, tgt, tHead);
  const tail = evalCubicBezier(src, cp1, cp2, tgt, tTail);

  ctx.save();
  ctx.beginPath();
  ctx.moveTo(tail.x, tail.y);
  ctx.lineTo(head.x, head.y);
  ctx.strokeStyle = style.highlighted ? style.color : 'rgba(56, 189, 248, 0.55)';
  ctx.lineWidth = style.highlighted ? 2.1 : 1.25;
  ctx.lineCap = 'round';
  ctx.stroke();

  ctx.beginPath();
  ctx.arc(head.x, head.y, style.highlighted ? 2.1 : 1.4, 0, Math.PI * 2);
  ctx.fillStyle = '#ffffff';
  ctx.shadowColor = style.highlighted ? style.color : '#38bdf8';
  ctx.shadowBlur = style.highlighted ? 8 : 4;
  ctx.fill();
  ctx.restore();
}

export function drawBundledEdges(ctx, edgeList, nodeMap, opts) {
  const { activeTargetId, activeCommKey, pulseEnabled, animTime, isNodeMatched } = opts;
  const idleStride = Math.max(1, Math.ceil(edgeList.length / 100));
  const isFocused = Boolean(activeTargetId || activeCommKey);
  const passes = [false, true];

  for (const drawHighPass of passes) {
    edgeList.forEach((e, idx) => {
      const src = nodeMap.get(e.source);
      const tgt = nodeMap.get(e.target);
      if (!src || !tgt) return;
      if (isNodeMatched && !isNodeMatched(src) && !isNodeMatched(tgt)) return;

      const style = resolveBundledEdgeStyle(e, src, tgt, opts);
      if (Boolean(style.highlighted) !== drawHighPass) return;

      const ctrl = computeBundleControls(src, tgt);
      ctx.save();
      ctx.lineWidth = style.width;
      ctx.strokeStyle = style.color;
      if (style.alpha !== undefined) ctx.globalAlpha = style.alpha;
      if (style.dashed) ctx.setLineDash([4, 4]);
      ctx.beginPath();
      ctx.moveTo(src.x, src.y);
      ctx.bezierCurveTo(ctrl.cp1x, ctrl.cp1y, ctrl.cp2x, ctrl.cp2y, tgt.x, tgt.y);
      ctx.stroke();
      ctx.restore();

      if (style.arrow) {
        const pre = evalCubicBezier(src, { x: ctrl.cp1x, y: ctrl.cp1y }, { x: ctrl.cp2x, y: ctrl.cp2y }, tgt, 0.88);
        drawArrowhead(ctx, pre.x, pre.y, tgt.x, tgt.y, tgt.radius, style.color, 7);
      }

      const shouldPulse = pulseEnabled && (isFocused ? style.highlighted : idx % idleStride === 0);
      if (shouldPulse) drawEdgePulse(ctx, src, tgt, ctrl, e, style, animTime);
    });
  }
}

export function drawArrowhead(ctx, fromX, fromY, toX, toY, targetRadius, color, size = 7) {
  const dx = toX - fromX;
  const dy = toY - fromY;
  const len = Math.hypot(dx, dy) || 1;
  const cos = dx / len;
  const sin = dy / len;
  const tipX = toX - (targetRadius + 2) * cos;
  const tipY = toY - (targetRadius + 2) * sin;
  const phi = Math.PI / 7;

  const cosP = Math.cos(phi);
  const sinP = Math.sin(phi);

  const w1x = tipX - size * (cos * cosP + sin * sinP);
  const w1y = tipY - size * (sin * cosP - cos * sinP);
  const w2x = tipX - size * (cos * cosP - sin * sinP);
  const w2y = tipY - size * (sin * cosP + cos * sinP);

  ctx.save();
  ctx.fillStyle = color;
  ctx.beginPath();
  ctx.moveTo(tipX, tipY);
  ctx.lineTo(w1x, w1y);
  ctx.lineTo(w2x, w2y);
  ctx.closePath();
  ctx.fill();
  ctx.restore();
}
