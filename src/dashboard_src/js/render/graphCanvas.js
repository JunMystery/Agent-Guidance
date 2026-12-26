// Radial Edge Bundling Canvas Architecture Graph Renderer
import { layoutSymbolBundling } from './graphLayout.js';
import { drawBundledEdges } from './graphEdges.js';
import { drawNodeLabels } from './graphLabels.js';
import { setupCanvasDpr } from './graph3dEngine.js';

const EXT_TO_LANG = {
  rs: 'rust',
  ts: 'typescript', tsx: 'typescript', js: 'typescript', jsx: 'typescript', mjs: 'typescript', cjs: 'typescript',
  py: 'python', pyw: 'python',
  go: 'go',
  kt: 'kotlin', kts: 'kotlin',
  java: 'java',
  c: 'cpp', h: 'cpp', cpp: 'cpp', hpp: 'cpp', cc: 'cpp', cxx: 'cpp',
  cs: 'csharp',
  sh: 'shell', bash: 'shell', zsh: 'shell', ps1: 'shell',
  vue: 'vue', svelte: 'svelte', astro: 'astro', html: 'html', css: 'css',
  sql: 'sql', prisma: 'prisma', graphql: 'graphql', gql: 'gql'
};

function detectNodeLang(file) {
  if (!file) return 'other';
  const ext = String(file).split('.').pop().toLowerCase();
  return EXT_TO_LANG[ext] || 'other';
}

function getKindColor(n) {
  if (n.isOrphan) return '#475569';
  if (n.kind === 'function') return '#10b981';
  if (n.kind === 'struct') return '#00e5ff';
  if (n.kind === 'module') return '#8b5cf6';
  return '#ec4899';
}

function hasArcOverlap(box, placedBoxes) {
  for (const b of placedBoxes) {
    if (!(box.x2 + 4 < b.x1 || box.x1 - 4 > b.x2 || box.y2 + 4 < b.y1 || box.y1 - 4 > b.y2)) {
      return true;
    }
  }
  return false;
}

function drawCommunityArcs(ctx, arcs, state) {
  const { activeTargetId, activeCommKey, targetNode, scale = 1 } = state;
  const targetComm = targetNode ? targetNode.commKey : null;
  const arcFont = Math.max(10, Math.min(13, Math.round(11 / Math.max(scale, 0.35))));
  const reservedBoxes = [];

  for (const arc of arcs) {
    const isActive = activeCommKey === arc.key || targetComm === arc.key;
    const isDim = Boolean((activeTargetId || activeCommKey) && !isActive);

    ctx.save();
    ctx.beginPath();
    ctx.arc(0, 0, arc.radius, arc.startAngle, arc.endAngle);
    ctx.strokeStyle = arc.color;
    ctx.globalAlpha = isDim ? 0.22 : (isActive ? 0.98 : 0.78);
    ctx.lineWidth = isActive ? 6.0 : 4.5;
    ctx.lineCap = 'round';
    ctx.stroke();

    if (arc.span >= 0.14 || isActive) {
      const cos = Math.cos(arc.midAngle);
      const sin = Math.sin(arc.midAngle);
      const lx = cos * arc.labelRadius;
      const ly = sin * arc.labelRadius;
      const rawName = String(arc.name || '').toUpperCase();
      const shortName = rawName.length > 20 ? `${rawName.slice(0, 18)}...` : rawName;
      const text = `${shortName} (${arc.count})`;
      ctx.font = `600 ${arcFont}px Inter, -apple-system, sans-serif`;
      const tw = ctx.measureText(text).width;
      const align = cos > 0.25 ? 'left' : (cos < -0.25 ? 'right' : 'center');
      const x1 = align === 'left' ? lx - 2 : (align === 'right' ? lx - tw - 2 : lx - tw / 2 - 2);
      const box = { x1, y1: ly - arcFont * 0.65, x2: x1 + tw + 4, y2: ly + arcFont * 0.65 };

      if (isActive || !hasArcOverlap(box, reservedBoxes)) {
        reservedBoxes.push(box);
        ctx.fillStyle = arc.color;
        ctx.globalAlpha = isDim ? 0.35 : 0.95;
        ctx.textAlign = align;
        ctx.textBaseline = 'middle';
        ctx.fillText(text, lx, ly);
      }
    }
    ctx.restore();
  }
  return reservedBoxes;
}

function drawSymbolHoverTooltip(ctx, hoverNode, state, W, H) {
  if (!hoverNode) return;
  const sx = state.panX + hoverNode.x * state.scale;
  const sy = state.panY + hoverNode.y * state.scale;
  const cleanFile = String(hoverNode.file || '').replace(/\\/g, '/');
  const title = String(hoverNode.label || hoverNode.id || '');
  const sub = `${cleanFile} | ${hoverNode.loc || 0} lines | In: ${hoverNode.inDeg || 0} Out: ${hoverNode.outDeg || 0}`;

  ctx.save();
  ctx.font = '600 12px monospace';
  const tw = ctx.measureText(title).width;
  ctx.font = '500 11px Inter, sans-serif';
  const sw = ctx.measureText(sub).width;
  const boxW = Math.min(W - 16, Math.max(tw, sw) + 22);
  const boxH = 42;
  const x = Math.max(8, Math.min(W - boxW - 8, sx + 14));
  const y = Math.max(8, Math.min(H - boxH - 8, sy - boxH - 8));

  ctx.fillStyle = 'rgba(11, 17, 30, 0.94)';
  ctx.strokeStyle = hoverNode.commColor || '#38bdf8';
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
  ctx.fillText(title, x + 10, y + 6, boxW - 20);
  ctx.font = '500 11px Inter, sans-serif';
  ctx.fillStyle = '#94a3b8';
  ctx.fillText(sub, x + 10, y + 23, boxW - 20);
  ctx.restore();
}

function drawBundlingNodes(ctx, nodeArr, state) {
  const { activeTargetId, activeCommKey, neighborIds, selectedId, hoverId, pulseEnabled, animTime, isNodeMatched } = state;

  for (const n of nodeArr) {
    const matchFilter = isNodeMatched(n);
    const isNeighbor = !activeTargetId || neighborIds.has(n.id);
    const matchesComm = !activeCommKey || n.commKey === activeCommKey;
    const isHigh = activeTargetId ? isNeighbor : matchesComm;
    const isSelected = n.id === selectedId;
    const isHovered = n.id === hoverId;

    ctx.save();
    ctx.globalAlpha = matchFilter ? (isHigh ? 1.0 : 0.12) : 0.05;

    const cos = Math.cos(n.angle);
    const sin = Math.sin(n.angle);
    const r0 = n.ringR + n.radius + 2;
    const r1 = r0 + n.barLen;
    ctx.beginPath();
    ctx.moveTo(cos * r0, sin * r0);
    ctx.lineTo(cos * r1, sin * r1);
    ctx.strokeStyle = n.isOrphan ? '#475569' : n.commColor;
    ctx.lineWidth = 2.0;
    ctx.lineCap = 'round';
    ctx.stroke();

    if (n.isHub && matchFilter && isHigh) {
      const pulseR = n.radius + 2.6 + (pulseEnabled ? Math.sin(animTime * 3) * 0.9 : 0);
      ctx.beginPath();
      ctx.arc(n.x, n.y, pulseR, 0, Math.PI * 2);
      ctx.strokeStyle = '#f59e0b';
      ctx.lineWidth = 1.4;
      ctx.stroke();
    }

    if (isSelected || isHovered) {
      ctx.beginPath();
      ctx.arc(n.x, n.y, n.radius + 4.0, 0, Math.PI * 2);
      ctx.strokeStyle = '#00e5ff';
      ctx.lineWidth = 1.8;
      ctx.stroke();
    }

    ctx.beginPath();
    ctx.arc(n.x, n.y, n.radius, 0, Math.PI * 2);
    ctx.fillStyle = getKindColor(n);
    ctx.fill();
    ctx.strokeStyle = isSelected ? '#ffffff' : (n.isOrphan ? '#64748b' : 'rgba(255,255,255,0.7)');
    ctx.lineWidth = isSelected ? 1.8 : 0.8;
    ctx.stroke();
    ctx.restore();
  }
}

function hitTestBundling(worldX, worldY, layout, scale, isNodeMatched) {
  const pad = 5 / Math.sqrt(Math.max(scale, 0.25));
  for (let i = layout.nodeArr.length - 1; i >= 0; i--) {
    const n = layout.nodeArr[i];
    if (!isNodeMatched(n)) continue;
    if (Math.hypot(n.x - worldX, n.y - worldY) <= n.radius + pad) {
      return { type: 'node', item: n };
    }
  }

  const dist = Math.hypot(worldX, worldY);
  const rawAngle = Math.atan2(worldY, worldX);
  for (const arc of layout.arcs) {
    if (dist < arc.radius - 10 || dist > arc.radius + 18) continue;
    let ang = rawAngle;
    while (ang < arc.startAngle) ang += Math.PI * 2;
    if (ang >= arc.startAngle && ang <= arc.endAngle) {
      return { type: 'comm', item: arc };
    }
  }
  return null;
}

function bindBundlingInteractions(canvas, state, handlers) {
  let isDragging = false;
  let hasDragged = false;
  let lastMouseX = 0, lastMouseY = 0, startX = 0, startY = 0;

  const onWheel = (e) => {
    e.preventDefault();
    const cr = canvas.getBoundingClientRect();
    handlers.zoomAt(e.deltaY < 0 ? 1.14 : 0.88, e.clientX - cr.left, e.clientY - cr.top);
  };

  const onMouseDown = (e) => {
    if (e.button !== 0) return;
    isDragging = true;
    hasDragged = false;
    startX = e.clientX;
    startY = e.clientY;
    lastMouseX = e.clientX;
    lastMouseY = e.clientY;
    canvas.style.cursor = 'grabbing';
  };

  const onMouseMove = (e) => {
    if (isDragging) {
      if (Math.hypot(e.clientX - startX, e.clientY - startY) > 4) hasDragged = true;
      state.panX += e.clientX - lastMouseX;
      state.panY += e.clientY - lastMouseY;
      lastMouseX = e.clientX;
      lastMouseY = e.clientY;
    }

    const cr = canvas.getBoundingClientRect();
    const mx = e.clientX - cr.left;
    const my = e.clientY - cr.top;
    const inBounds = mx >= 0 && mx <= cr.width && my >= 0 && my <= cr.height;
    const hit = inBounds
      ? hitTestBundling((mx - state.panX) / state.scale, (my - state.panY) / state.scale, state.layout, state.scale, handlers.isNodeMatched)
      : null;
    const nextHoverId = hit?.type === 'node' ? hit.item.id : null;
    const nextHoverComm = hit?.type === 'comm' ? hit.item.key : null;

    if (state.hoverId !== nextHoverId || state.hoverCommKey !== nextHoverComm) {
      state.hoverId = nextHoverId;
      state.hoverCommKey = nextHoverComm;
      canvas.style.cursor = hit ? 'pointer' : (isDragging ? 'grabbing' : 'grab');
    }
  };

  const onMouseUp = () => {
    isDragging = false;
    canvas.style.cursor = (state.hoverId || state.hoverCommKey) ? 'pointer' : 'grab';
  };

  const onClick = (e) => {
    if (hasDragged) return;
    const cr = canvas.getBoundingClientRect();
    const hit = hitTestBundling(
      (e.clientX - cr.left - state.panX) / state.scale,
      (e.clientY - cr.top - state.panY) / state.scale,
      state.layout,
      state.scale,
      handlers.isNodeMatched
    );
    handlers.onCanvasHit(hit);
  };

  const ro = typeof ResizeObserver === 'function'
    ? new ResizeObserver(() => handlers.onResize())
    : null;
  if (ro) ro.observe(canvas.parentElement || canvas);

  canvas.style.cursor = 'grab';
  canvas.addEventListener('wheel', onWheel, { passive: false });
  canvas.addEventListener('mousedown', onMouseDown);
  canvas.addEventListener('click', onClick);
  window.addEventListener('mousemove', onMouseMove);
  window.addEventListener('mouseup', onMouseUp);

  return () => {
    if (ro) ro.disconnect();
    canvas.removeEventListener('wheel', onWheel);
    canvas.removeEventListener('mousedown', onMouseDown);
    canvas.removeEventListener('click', onClick);
    window.removeEventListener('mousemove', onMouseMove);
    window.removeEventListener('mouseup', onMouseUp);
  };
}

export function initGraphCanvas(canvasId, nodes, edges, communities, onSelect, onZoom) {
  const canvas = document.getElementById(canvasId);
  const noop = { setFilter: () => {}, setPulse: () => {}, toggleOrphans: () => {}, zoomIn: () => {}, zoomOut: () => {}, resetFit: () => {}, selectNode: () => {}, destroy: () => {} };
  if (!canvas) return noop;

  const ctx = canvas.getContext('2d');
  let { W, H } = setupCanvasDpr(canvas, ctx);

  const state = {
    hideOrphans: false,
    layout: layoutSymbolBundling(nodes, edges, communities, { hideOrphans: false }),
    scale: 0.82,
    panX: W / 2,
    panY: H / 2,
    selectedId: null,
    hoverId: null,
    selectedCommKey: null,
    hoverCommKey: null,
    filter: 'all',
    langFilter: 'all',
    pulseEnabled: false,
    animTime: 0
  };
  let running = true;
  let rafId = null;

  const isNodeMatched = (n) => {
    const matchKind = state.filter === 'all' || (state.filter === 'hubs' ? n.isHub : n.kind === state.filter);
    const nLang = n.lang || detectNodeLang(n.file);
    const matchLang = state.langFilter === 'all' || nLang === state.langFilter;
    return matchKind && matchLang;
  };

  function fitToView() {
    const extent = state.layout.labelArcR + 95;
    const rawScale = Math.min((W - 40) / (extent * 2), (H - 40) / (extent * 2));
    state.scale = Math.max(0.25, Math.min(rawScale, 1.4));
    state.panX = W / 2;
    state.panY = H / 2;
    if (onZoom) onZoom(state.scale);
  }

  function zoomAt(factor, cx, cy) {
    const newScale = Math.min(4.0, Math.max(0.18, state.scale * factor));
    state.panX = cx - (cx - state.panX) * (newScale / state.scale);
    state.panY = cy - (cy - state.panY) * (newScale / state.scale);
    state.scale = newScale;
    if (onZoom) onZoom(state.scale);
  }

  fitToView();

  function render() {
    if (!running) return;
    state.animTime += 0.016;

    ctx.save();
    ctx.clearRect(0, 0, W, H);
    ctx.translate(state.panX, state.panY);
    ctx.scale(state.scale, state.scale);

    const activeTargetId = state.selectedId || state.hoverId;
    const activeCommKey = activeTargetId ? null : (state.selectedCommKey || state.hoverCommKey);
    const neighborIds = new Set();
    if (activeTargetId) {
      neighborIds.add(activeTargetId);
      const neighbors = state.layout.adjMap.get(activeTargetId);
      if (neighbors) neighbors.forEach(id => neighborIds.add(id));
    }

    const targetNode = activeTargetId ? state.layout.nodeMap.get(activeTargetId) : null;
    const reservedBoxes = drawCommunityArcs(ctx, state.layout.arcs, {
      activeTargetId,
      activeCommKey,
      targetNode,
      scale: state.scale
    });

    drawBundledEdges(ctx, state.layout.edgeList, state.layout.nodeMap, {
      activeTargetId,
      activeCommKey,
      commColorMap: state.layout.commColorMap,
      pulseEnabled: state.pulseEnabled,
      animTime: state.animTime,
      isNodeMatched
    });
    drawBundlingNodes(ctx, state.layout.nodeArr, {
      activeTargetId,
      activeCommKey,
      neighborIds,
      selectedId: state.selectedId,
      hoverId: state.hoverId,
      pulseEnabled: state.pulseEnabled,
      animTime: state.animTime,
      isNodeMatched
    });
    drawNodeLabels(ctx, state.layout.nodeArr, {
      selectedId: state.selectedId,
      hoverId: state.hoverId,
      activeCommKey,
      neighborIds,
      scale: state.scale,
      outerArcR: state.layout.outerArcR,
      reservedBoxes,
      isNodeMatched
    });

    ctx.restore();
    drawSymbolHoverTooltip(ctx, state.hoverId ? state.layout.nodeMap.get(state.hoverId) : null, state, W, H);
    rafId = requestAnimationFrame(render);
  }

  rafId = requestAnimationFrame(render);

  const unbind = bindBundlingInteractions(canvas, state, {
    isNodeMatched,
    zoomAt,
    onCanvasHit: (hit) => {
      if (hit?.type === 'node') {
        state.selectedCommKey = null;
        state.selectedId = state.selectedId === hit.item.id ? null : hit.item.id;
        if (onSelect) onSelect(state.selectedId ? hit.item : null);
      } else if (hit?.type === 'comm') {
        state.selectedId = null;
        state.selectedCommKey = state.selectedCommKey === hit.item.key ? null : hit.item.key;
        if (onSelect) onSelect(null);
      } else {
        state.selectedId = null;
        state.selectedCommKey = null;
        if (onSelect) onSelect(null);
      }
    },
    onResize: () => {
      const next = setupCanvasDpr(canvas, ctx);
      if (next.W === W && next.H === H) return;
      state.panX += (next.W - W) / 2;
      state.panY += (next.H - H) / 2;
      W = next.W;
      H = next.H;
    }
  });

  return {
    setFilter: (f, l) => {
      if (f !== undefined && f !== null) state.filter = f;
      if (l !== undefined && l !== null) state.langFilter = l;
      if (state.selectedId) {
        const curr = state.layout.nodeMap.get(state.selectedId);
        if (!curr || !isNodeMatched(curr)) {
          state.selectedId = null;
          if (onSelect) onSelect(null);
        }
      }
    },
    setPulse: (p) => { state.pulseEnabled = p; },
    toggleOrphans: (hide) => {
      state.hideOrphans = Boolean(hide);
      state.layout = layoutSymbolBundling(nodes, edges, communities, { hideOrphans: state.hideOrphans });
      if (state.selectedId && !state.layout.nodeMap.has(state.selectedId)) {
        state.selectedId = null;
        if (onSelect) onSelect(null);
      }
      if (state.selectedCommKey && !state.layout.arcs.some(a => a.key === state.selectedCommKey)) {
        state.selectedCommKey = null;
      }
      fitToView();
    },
    zoomIn: () => zoomAt(1.25, W / 2, H / 2),
    zoomOut: () => zoomAt(0.8, W / 2, H / 2),
    resetFit: fitToView,
    selectNode: (id) => {
      state.selectedCommKey = null;
      const n = state.layout.nodeMap.get(id);
      if (!n || !isNodeMatched(n)) {
        state.selectedId = null;
        return;
      }
      state.selectedId = id;
      state.panX = W / 2 - n.x * state.scale * 0.35;
      state.panY = H / 2 - n.y * state.scale * 0.35;
    },
    destroy: () => {
      running = false;
      if (rafId !== null) {
        cancelAnimationFrame(rafId);
        rafId = null;
      }
      unbind();
    }
  };
}
