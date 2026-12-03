// 3D Cluster Sphere and 2D Cluster Islands Canvas renderer for File Dependencies.
import { drawArrowhead } from './graphEdges.js';
import { calcFileNodeRadius, layoutFileGraph } from './fileGraphLayout.js';
import {
  computeDensityNodeScale,
  drawFileLabelsAndTooltip,
  selectVisibleFileLabels
} from './fileGraphLabels.js';
import {
  bindGraphCameraInteractions,
  buildAdjacencyMap,
  clampZoom,
  createCameraState,
  fitCameraToPoints,
  focusCameraOnPoint,
  hitTestProjected,
  projectPoint,
  setupCanvasDpr,
  stepCamera
} from './graph3dEngine.js';

export { calcFileNodeRadius };

const EMPTY_SET = new Set();
const OVERVIEW_FIT_FACTOR = 1.58;

const STUB_CONTROLLER = {
  zoomIn: () => {},
  zoomOut: () => {},
  resetFit: () => {},
  selectNode: () => {},
  clearIsolate: () => {},
  toggleOrphans: () => {},
  setPulse: () => {},
  setViewMode: () => {},
  getViewMode: () => '3d',
  destroy: () => {}
};

function clusterHasActiveMember(cluster, isoSet) {
  if (!isoSet) return true;
  for (const id of cluster.memberIds) {
    if (isoSet.has(id)) return true;
  }
  return false;
}

function drawClusterGuides(ctx, clusters, cam, W, H, isoSet, selectedClusterKey, hoverClusterKey) {
  const projected = clusters.map((c) => {
    const center = cam.mode === '2d' ? c.center2d : c.center3d;
    const rawRadius = cam.mode === '2d' ? c.radius2d : c.radius3d * 1.02;
    const p = projectPoint(center.x, center.y, center.z || 0, cam, W, H);
    return { c, p, rawRadius };
  });
  if (cam.mode === '3d') projected.sort((a, b) => a.p.sz - b.p.sz);

  const reservedBoxes = [];
  const titleHits = [];

  for (const { c, p, rawRadius } of projected) {
    const isClusterFocus = selectedClusterKey === c.key || hoverClusterKey === c.key;
    const hasActiveMember = clusterHasActiveMember(c, isoSet);
    const screenR = Math.max(22, rawRadius * p.scale);
    const depthAlpha = cam.mode === '2d' ? 1 : (0.34 + 0.66 * p.depthNorm);
    const visAlpha = hasActiveMember ? depthAlpha : depthAlpha * 0.14;

    ctx.save();
    ctx.globalAlpha = visAlpha * (isClusterFocus ? 0.11 : 0.055);
    ctx.fillStyle = c.color;
    ctx.beginPath();
    ctx.arc(p.sx, p.sy, screenR, 0, Math.PI * 2);
    ctx.fill();

    ctx.globalAlpha = visAlpha * (isClusterFocus ? 0.72 : 0.36);
    ctx.strokeStyle = c.color;
    ctx.lineWidth = isClusterFocus ? 1.8 : 1.25;
    ctx.setLineDash([5, 5]);
    ctx.beginPath();
    ctx.arc(p.sx, p.sy, screenR, 0, Math.PI * 2);
    ctx.stroke();
    ctx.setLineDash([]);

    const title = `${c.label} (${c.count})`;
    ctx.globalAlpha = visAlpha * (isClusterFocus ? 1.0 : 0.9);
    ctx.font = '600 12px Inter, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'bottom';
    const labelY = p.sy - screenR - 5;
    ctx.lineWidth = 3;
    ctx.strokeStyle = '#080c14';
    ctx.strokeText(title, p.sx, labelY);
    ctx.fillStyle = c.color;
    ctx.fillText(title, p.sx, labelY);

    const tw = ctx.measureText(title).width;
    const box = { x1: p.sx - tw * 0.5 - 6, y1: labelY - 16, x2: p.sx + tw * 0.5 + 6, y2: labelY + 3 };
    reservedBoxes.push(box);
    titleHits.push({ __clusterHit: true, cluster: c, ...box });
    ctx.restore();
  }

  return { reservedBoxes, titleHits };
}

function drawEdgePulse(ctx, src, tgt, ctrlX, ctrlY, color, isDirect, edgeDepth, t) {
  const px = ctrlX !== null
    ? (1 - t) * (1 - t) * src.sx + 2 * (1 - t) * t * ctrlX + t * t * tgt.sx
    : src.sx + (tgt.sx - src.sx) * t;
  const py = ctrlY !== null
    ? (1 - t) * (1 - t) * src.sy + 2 * (1 - t) * t * ctrlY + t * t * tgt.sy
    : src.sy + (tgt.sy - src.sy) * t;

  ctx.save();
  ctx.globalAlpha = isDirect ? 0.95 : 0.45 * edgeDepth;
  ctx.beginPath();
  ctx.arc(px, py, isDirect ? 2.4 : 1.7, 0, Math.PI * 2);
  ctx.fillStyle = '#ffffff';
  ctx.shadowColor = color;
  ctx.shadowBlur = isDirect ? 8 : 4;
  ctx.fill();
  ctx.restore();
}

function drawProjectedEdges(ctx, edgeList, nodeMap, cam, W, H, state) {
  const { activeId, isoSet, isNodeHidden, pulseEnabled, animTime } = state;

  for (const e of edgeList) {
    const src = nodeMap.get(e.source);
    const tgt = nodeMap.get(e.target);
    if (!src || !tgt || isNodeHidden(src) || isNodeHidden(tgt)) continue;

    const isDirect = Boolean(activeId && (e.source === activeId || e.target === activeId));
    const inSub = isoSet ? (isoSet.has(e.source) && isoSet.has(e.target)) : true;
    const edgeDepth = cam.mode === '2d' ? 1 : Math.max(0.15, Math.min(1, ((src.depthNorm ?? 0.5) + (tgt.depthNorm ?? 0.5)) * 0.5));
    const sameCluster = src.clusterKey === tgt.clusterKey;

    let alpha = cam.mode === '2d'
      ? (sameCluster ? 0.24 : 0.14)
      : ((sameCluster ? 0.10 : 0.05) + 0.16 * edgeDepth);
    if (activeId) alpha = isDirect ? 0.94 : 0.04;
    else if (isoSet) alpha = inSub ? 0.42 : 0.04;

    const isOutgoing = activeId && e.source === activeId;
    const color = isDirect
      ? (isOutgoing ? '#34d399' : '#a78bfa')
      : (sameCluster ? src.clusterColor : '#64748b');

    const w = Math.min(3.4, Math.max(0.75, 0.75 + Math.log2(Math.max(1, e.weight || (e.calls ? e.calls.length : 1)))));
    ctx.save();
    ctx.globalAlpha = alpha;
    ctx.lineWidth = isDirect ? Math.max(1.8, w) : Math.min(1.4, w * 0.75);
    ctx.strokeStyle = color;

    let ctrlX = null, ctrlY = null;
    ctx.beginPath();
    ctx.moveTo(src.sx, src.sy);
    if (cam.mode === '2d' && !sameCluster) {
      const mx = (src.sx + tgt.sx) * 0.5;
      const my = (src.sy + tgt.sy) * 0.5;
      ctrlX = mx + (W * 0.5 - mx) * 0.16;
      ctrlY = my + (H * 0.5 - my) * 0.16;
      ctx.quadraticCurveTo(ctrlX, ctrlY, tgt.sx, tgt.sy);
    } else {
      ctx.lineTo(tgt.sx, tgt.sy);
    }
    ctx.stroke();

    if (isDirect) {
      drawArrowhead(ctx, ctrlX ?? src.sx, ctrlY ?? src.sy, tgt.sx, tgt.sy, tgt.sRadius, color, 7);
    }
    ctx.restore();

    if (pulseEnabled && (isDirect || (!activeId && !isoSet && edgeDepth > 0.52))) {
      const t = (animTime * 0.48 + e.offset) % 1.0;
      drawEdgePulse(ctx, src, tgt, ctrlX, ctrlY, color, isDirect, edgeDepth, t);
    }
  }
}

function drawProjectedNodes(ctx, sortedNodes, cam, state) {
  const { selectedId, hoverId, activeId, neighborSet, isoSet } = state;

  for (const n of sortedNodes) {
    const isSel = n.id === selectedId;
    const isHov = n.id === hoverId;
    const isNeighbor = neighborSet.has(n.id);
    const inSub = isoSet ? isoSet.has(n.id) : true;
    const depthAlpha = cam.mode === '2d' ? 1.0 : (0.42 + 0.58 * n.depthNorm);
    const hasFocus = Boolean(activeId || isoSet);
    const alpha = hasFocus ? ((isSel || isHov || isNeighbor || (isoSet && inSub)) ? 1.0 : 0.10) : depthAlpha;

    ctx.save();
    ctx.globalAlpha = alpha;

    if (isSel || isHov) {
      ctx.beginPath();
      ctx.arc(n.sx, n.sy, n.sRadius + 4.0, 0, Math.PI * 2);
      ctx.strokeStyle = isSel ? '#00e5ff' : n.clusterColor;
      ctx.lineWidth = 1.9;
      ctx.stroke();
    }

    ctx.beginPath();
    ctx.arc(n.sx, n.sy, n.sRadius, 0, Math.PI * 2);
    ctx.fillStyle = '#0f172a';
    ctx.fill();
    ctx.lineWidth = isSel || isHov ? 2.2 : 1.35;
    ctx.strokeStyle = n.clusterColor;
    ctx.stroke();

    ctx.beginPath();
    ctx.arc(n.sx, n.sy, Math.max(1.8, n.sRadius * 0.46), 0, Math.PI * 2);
    ctx.fillStyle = isSel ? '#00e5ff' : n.clusterColor;
    ctx.fill();
    ctx.restore();
  }
}

export function initFileGraphCanvas(canvasId, rawNodes = [], rawEdges = [], onSelect, onZoom) {
  const canvas = document.getElementById(canvasId);
  if (!canvas) return { ...STUB_CONTROLLER };

  const ctx = canvas.getContext('2d');
  let { W, H, dpr } = setupCanvasDpr(canvas, ctx);
  const { nodeMap, nodeArr, edgeList, clusters } = layoutFileGraph(rawNodes, rawEdges);
  const clusterMap = new Map(clusters.map(c => [c.key, c]));
  const adjMap = buildAdjacencyMap(edgeList);
  const hasConnectedNodes = nodeArr.some(n => !n.isOrphan);

  const cam = createCameraState({ mode: '3d', fov: 640 });
  let selectedId = null;
  let hoverId = null;
  let selectedClusterKey = null;
  let hoverClusterKey = null;
  let isIsolated = false;
  let hideOrphans = true;
  let pulseEnabled = true;
  let animTime = 0;
  let running = true;
  let rafId = null;
  let hitList = [];
  let clusterTitleHits = [];

  const getNeighbors = (id) => (id ? (adjMap.get(id) || EMPTY_SET) : EMPTY_SET);
  const isNodeHidden = (n) => hideOrphans && n.isOrphan && hasConnectedNodes && n.id !== selectedId;
  const getTargetPos = (n) => (cam.mode === '2d' ? n.pos2d : n.pos3d);

  const fitVisible = (subset = null, immediate = false) => {
    const visible = subset && subset.length ? subset : nodeArr.filter(n => !isNodeHidden(n));
    const list = (visible.length ? visible : nodeArr).map(n => ({ ...getTargetPos(n), radius: n.radius }));
    if (!subset) {
      for (const c of clusters) {
        if (cam.mode === '2d') {
          list.push(
            { x: c.center2d.x - c.radius2d, y: c.center2d.y - c.radius2d - 24, radius: 8 },
            { x: c.center2d.x + c.radius2d, y: c.center2d.y + c.radius2d, radius: 8 }
          );
        } else {
          list.push({ ...c.center3d, radius: c.radius3d + 18 });
        }
      }
    }
    fitCameraToPoints(cam, list, W, H, immediate, OVERVIEW_FIT_FACTOR);
    if (onZoom) onZoom(cam.targetZoom);
  };

  const focusNode = (n) => {
    const pos = getTargetPos(n);
    if (cam.mode === '2d' && isIsolated) {
      const iso = new Set([n.id, ...getNeighbors(n.id)]);
      fitVisible(nodeArr.filter(item => iso.has(item.id)), false);
      return;
    }
    focusCameraOnPoint(cam, pos.x, pos.y, pos.z || 0, cam.mode === '3d' ? 1.32 : undefined);
    if (onZoom) onZoom(cam.targetZoom);
  };

  const focusCluster = (cluster) => {
    if (cam.mode === '2d') {
      fitVisible(nodeArr.filter(item => cluster.memberIds.has(item.id)), false);
      return;
    }
    const c = cluster.center3d;
    focusCameraOnPoint(cam, c.x, c.y, c.z, 1.32);
    if (onZoom) onZoom(cam.targetZoom);
  };

  fitVisible(null, true);

  const resizeObs = new ResizeObserver((entries) => {
    for (const entry of entries) {
      const cr = entry.contentRect;
      if (cr.width > 20 && cr.height > 20 && (Math.abs(W - cr.width) > 2 || Math.abs(H - cr.height) > 2)) {
        W = cr.width;
        H = cr.height;
        canvas.width = Math.round(W * dpr);
        canvas.height = Math.round(H * dpr);
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      }
    }
  });
  if (canvas.parentElement) resizeObs.observe(canvas.parentElement);

  function render() {
    if (!running) return;
    animTime += 0.016;
    stepCamera(cam, 0.16);

    const activeId = selectedId || hoverId;
    const neighborSet = getNeighbors(activeId);
    const activeCluster = selectedClusterKey ? clusterMap.get(selectedClusterKey) : null;
    const isoSet = isIsolated && selectedId
      ? new Set([selectedId, ...getNeighbors(selectedId)])
      : (activeCluster ? activeCluster.memberIds : null);

    const visibleNodes = [];
    for (const n of nodeArr) {
      const target = getTargetPos(n);
      n.x = Math.abs(target.x - n.x) < 0.05 ? target.x : n.x + (target.x - n.x) * 0.16;
      n.y = Math.abs(target.y - n.y) < 0.05 ? target.y : n.y + (target.y - n.y) * 0.16;
      n.z = Math.abs(target.z - n.z) < 0.05 ? target.z : n.z + (target.z - n.z) * 0.16;
      if (!isNodeHidden(n)) visibleNodes.push(n);
    }

    const densityScale = computeDensityNodeScale(visibleNodes.length, cam.zoom, Boolean(isoSet));
    for (const n of visibleNodes) {
      const p = projectPoint(n.x, n.y, n.z, cam, W, H);
      n.sx = p.sx;
      n.sy = p.sy;
      n.sz = p.sz;
      n.depthNorm = p.depthNorm;
      const projFactor = cam.mode === '2d'
        ? Math.min(1.3, Math.max(0.35, p.scale))
        : Math.min(1.4, Math.max(0.28, p.scale * 0.85));
      n.sRadius = Math.max(2.6, Math.min(24, n.radius * densityScale * projFactor));
    }

    visibleNodes.sort((a, b) => a.sz - b.sz);
    hitList = [...visibleNodes].reverse();

    ctx.clearRect(0, 0, W, H);
    const guides = drawClusterGuides(ctx, clusters, cam, W, H, isoSet, selectedClusterKey, hoverClusterKey);
    clusterTitleHits = guides.titleHits;

    drawProjectedEdges(ctx, edgeList, nodeMap, cam, W, H, {
      activeId, isoSet, isNodeHidden, pulseEnabled, animTime
    });
    drawProjectedNodes(ctx, visibleNodes, cam, {
      selectedId, hoverId, activeId, neighborSet, isoSet
    });

    ctx.font = '600 12px Inter, sans-serif';
    const labels = selectVisibleFileLabels(visibleNodes, {
      selectedId,
      hoverId,
      activeId,
      neighborSet,
      isoSet,
      zoom: cam.zoom,
      reservedBoxes: guides.reservedBoxes,
      measureWidth: (txt) => ctx.measureText(txt).width
    });
    const hoverNode = hoverId ? nodeMap.get(hoverId) : null;
    drawFileLabelsAndTooltip(ctx, labels, hoverNode, W, H);

    rafId = requestAnimationFrame(render);
  }
  rafId = requestAnimationFrame(render);

  const hitTitle = (mx, my) => {
    for (let i = clusterTitleHits.length - 1; i >= 0; i--) {
      const h = clusterTitleHits[i];
      if (mx >= h.x1 && mx <= h.x2 && my >= h.y1 && my <= h.y2) return h;
    }
    return null;
  };

  const unbindInteractions = bindGraphCameraInteractions(canvas, cam, {
    getSize: () => ({ W, H }),
    hitTest: (mx, my) => hitTestProjected(hitList, mx, my, 5) || hitTitle(mx, my),
    onHover: (found) => {
      if (found && found.__clusterHit) {
        hoverClusterKey = found.cluster.key;
        hoverId = null;
      } else {
        hoverClusterKey = null;
        hoverId = found ? found.id : null;
      }
    },
    onZoom: (z) => { if (onZoom) onZoom(z); },
    onClickNode: (clicked) => {
      if (clicked.__clusterHit) {
        selectedId = null;
        isIsolated = false;
        selectedClusterKey = selectedClusterKey === clicked.cluster.key ? null : clicked.cluster.key;
        if (selectedClusterKey) focusCluster(clicked.cluster);
        else fitVisible(null, false);
        if (onSelect) onSelect(null, false);
        return;
      }
      selectedClusterKey = null;
      selectedId = clicked.id;
      isIsolated = true;
      focusNode(clicked);
      if (onSelect) onSelect(clicked, true);
    },
    onClickEmpty: () => {
      selectedClusterKey = null;
      selectedId = null;
      isIsolated = false;
      fitVisible(null, false);
      if (onSelect) onSelect(null, false);
    },
    onDblClickEmpty: () => {
      selectedClusterKey = null;
      selectedId = null;
      isIsolated = false;
      cam.targetYaw = -0.45;
      cam.targetPitch = 0.28;
      fitVisible(null, false);
      if (onSelect) onSelect(null, false);
    }
  });

  return {
    zoomIn: () => { cam.targetZoom = clampZoom(cam.mode, cam.targetZoom * 1.25); if (onZoom) onZoom(cam.targetZoom); },
    zoomOut: () => { cam.targetZoom = clampZoom(cam.mode, cam.targetZoom * 0.8); if (onZoom) onZoom(cam.targetZoom); },
    resetFit: () => {
      selectedClusterKey = null;
      isIsolated = false;
      selectedId = null;
      cam.targetYaw = -0.45;
      cam.targetPitch = 0.28;
      fitVisible(null, false);
    },
    selectNode: (id, isolate = true) => {
      selectedClusterKey = null;
      selectedId = id;
      isIsolated = isolate;
      const n = nodeMap.get(id);
      if (n) focusNode(n);
    },
    clearIsolate: () => { selectedClusterKey = null; isIsolated = false; selectedId = null; fitVisible(null, false); },
    toggleOrphans: (hide) => { hideOrphans = hide; fitVisible(null, false); },
    setPulse: (p) => { pulseEnabled = p; },
    setViewMode: (nextMode) => {
      const normalized = nextMode === '2d' ? '2d' : '3d';
      if (cam.mode === normalized) return;
      cam.mode = normalized;
      if (selectedId && nodeMap.has(selectedId)) focusNode(nodeMap.get(selectedId));
      else if (selectedClusterKey && clusterMap.has(selectedClusterKey)) focusCluster(clusterMap.get(selectedClusterKey));
      else fitVisible(null, false);
    },
    getViewMode: () => cam.mode,
    destroy: () => {
      running = false;
      if (rafId !== null) { cancelAnimationFrame(rafId); rafId = null; }
      unbindInteractions();
      if (resizeObs) resizeObs.disconnect();
    }
  };
}
