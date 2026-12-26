// Dual 2D/3D Canvas renderer for File Function Drill-down:
// - Single-file: 2D 3-column flow / File Group Pods & 3D Core Helix + Satellite Pods
// - All files: 3D filled file globes (default) & 2D non-overlapping file cluster islands

import { drawArrowhead } from './graphEdges.js';
import { t } from '../i18n/index.js';
import { computeDensityNodeScale } from './fileGraphLabels.js';
import { layoutFunctionDrilldown } from './functionDrilldownLayout.js';
import { drawDrilldownLabelsAndTooltip, findPodIdForNode, resolveDrilldownDisplay } from './functionDrilldownPods.js';
import {
  bindGraphCameraInteractions,
  buildAdjacencyMap,
  clampZoom,
  createCameraState,
  fitCameraToPoints,
  focusCameraOnPoint,
  hitTestProjected,
  projectPoint,
  projectSphere,
  setupCanvasDpr,
  stepCamera
} from './graph3dEngine.js';

const EMPTY_SET = new Set();
const OVERVIEW_FIT_FACTOR = 1.58;

const STUB_CONTROLLER = {
  zoomIn: () => {},
  zoomOut: () => {},
  resetFit: () => {},
  selectNode: () => {},
  setPulse: () => {},
  setViewMode: () => {},
  getViewMode: () => '2d',
  destroy: () => {}
};

function clusterHasMember(cluster, activeSet) {
  if (!activeSet) return true;
  for (const id of cluster.memberIds) {
    if (activeSet.has(id)) return true;
  }
  return false;
}

function drawSingleFileGuides(ctx, cam, W, H, layout, sideHeaderY = {}) {
  const { containerBox, colX, internalCount, incomingCount, outgoingCount, incomingTopY, outgoingTopY, helixR, helixSpanY, pods } = layout;
  const fileName = (layout.targetFile || 'FILE').split(/[/\\]/).pop();
  const reservedBoxes = [];

  if (cam.mode === '2d' && containerBox) {
    const p1 = projectPoint(containerBox.x, containerBox.y, 0, cam, W, H);
    const p2 = projectPoint(containerBox.x + containerBox.w, containerBox.y + containerBox.h, 0, cam, W, H);
    const bw = p2.sx - p1.sx;
    const bh = p2.sy - p1.sy;

    ctx.save();
    ctx.beginPath();
    if (ctx.roundRect) ctx.roundRect(p1.sx, p1.sy, bw, bh, 12);
    else ctx.rect(p1.sx, p1.sy, bw, bh);
    ctx.fillStyle = 'rgba(2, 132, 199, 0.08)';
    ctx.fill();
    ctx.lineWidth = 1.4;
    ctx.strokeStyle = 'rgba(56, 189, 248, 0.5)';
    ctx.setLineDash([6, 5]);
    ctx.stroke();
    ctx.setLineDash([]);

    ctx.font = '700 12px Inter, sans-serif';
    ctx.fillStyle = '#38bdf8';
    ctx.textAlign = 'left';
    ctx.textBaseline = 'bottom';
    const title = `${t('graph.file_label')}: ${fileName} (${internalCount})`;
    ctx.fillText(title, p1.sx + 10, p1.sy - 6);
    reservedBoxes.push({ x1: p1.sx + 6, y1: p1.sy - 22, x2: p1.sx + 20 + ctx.measureText(title).width, y2: p1.sy - 2 });

    const sideX = pods && (pods.useIncomingPods || pods.useOutgoingPods) ? pods.podColX : colX;
    ctx.textAlign = 'center';
    if (incomingCount > 0 && incomingTopY !== null) {
      const hdrY = sideHeaderY.leftTopY ?? Math.min(containerBox.y, incomingTopY - 14);
      const leftHdr = projectPoint(-sideX, hdrY, 0, cam, W, H);
      ctx.fillStyle = '#a78bfa';
      ctx.fillText(t('graph.col_incoming'), leftHdr.sx, leftHdr.sy - 6);
    }
    if (outgoingCount > 0 && outgoingTopY !== null) {
      const hdrY = sideHeaderY.rightTopY ?? Math.min(containerBox.y, outgoingTopY - 14);
      const rightHdr = projectPoint(sideX, hdrY, 0, cam, W, H);
      ctx.fillStyle = '#34d399';
      ctx.fillText(t('graph.col_outgoing'), rightHdr.sx, rightHdr.sy - 6);
    }
    ctx.restore();
    return reservedBoxes;
  }

  if (cam.mode === '3d') {
    const top = projectPoint(0, -helixSpanY * 0.52, 0, cam, W, H);
    const rx = Math.max(24, helixR * top.scale);
    const ry = rx * 0.34;
    ctx.save();
    if (internalCount > 1) {
      const bot = projectPoint(0, helixSpanY * 0.52, 0, cam, W, H);
      ctx.globalAlpha = 0.28;
      ctx.strokeStyle = '#38bdf8';
      ctx.setLineDash([4, 4]);
      ctx.beginPath();
      ctx.ellipse(top.sx, top.sy, rx, ry, 0, 0, Math.PI * 2);
      ctx.stroke();
      ctx.beginPath();
      ctx.ellipse(bot.sx, bot.sy, rx, ry, 0, 0, Math.PI * 2);
      ctx.stroke();
      ctx.setLineDash([]);
    }
    ctx.globalAlpha = 0.88;
    ctx.font = '600 12px Inter, sans-serif';
    ctx.fillStyle = '#38bdf8';
    ctx.textAlign = 'center';
    const label = `${fileName} (${internalCount})`;
    const ly = top.sy - (internalCount > 1 ? ry + 8 : 26);
    ctx.fillText(label, top.sx, ly);
    const tw = ctx.measureText(label).width;
    reservedBoxes.push({ x1: top.sx - tw * 0.5 - 4, y1: ly - 15, x2: top.sx + tw * 0.5 + 4, y2: ly + 3 });
    ctx.restore();
  }
  return reservedBoxes;
}

function drawClusterRings(ctx, clusters, cam, W, H, activeSet, selectedClusterKey, hoverClusterKey) {
  const projected = clusters.map((c) => {
    const center = cam.mode === '2d' ? c.center2d : c.center3d;
    const rawR = cam.mode === '2d' ? c.radius2d : c.radius3d * 1.02;
    return { c, p: projectSphere(center.x, center.y, center.z || 0, rawR, cam, W, H) };
  });
  if (cam.mode === '3d') projected.sort((a, b) => a.p.sz - b.p.sz);

  const reservedBoxes = [];
  const titleHits = [];

  for (const { c, p } of projected) {
    const isFocus = selectedClusterKey === c.key || hoverClusterKey === c.key;
    const hasMember = clusterHasMember(c, activeSet);
    const r = Math.max(20, p.screenR);
    const baseAlpha = cam.mode === '2d' ? 1 : (0.34 + 0.66 * p.depthNorm);
    const alpha = hasMember ? baseAlpha : baseAlpha * 0.14;

    ctx.save();
    ctx.globalAlpha = alpha * (isFocus ? 0.11 : 0.055);
    ctx.fillStyle = c.color;
    ctx.beginPath();
    ctx.arc(p.sx, p.sy, r, 0, Math.PI * 2);
    ctx.fill();

    ctx.globalAlpha = alpha * (isFocus ? 0.72 : 0.36);
    ctx.strokeStyle = c.color;
    ctx.lineWidth = isFocus ? 1.8 : 1.25;
    ctx.setLineDash([5, 4]);
    ctx.beginPath();
    ctx.arc(p.sx, p.sy, r, 0, Math.PI * 2);
    ctx.stroke();
    ctx.setLineDash([]);

    const title = `${c.label} (${c.count})`;
    ctx.globalAlpha = alpha * (isFocus ? 1.0 : 0.9);
    ctx.font = '600 12px Inter, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'bottom';
    const ly = p.sy - r - 5;
    ctx.lineWidth = 3;
    ctx.strokeStyle = '#080c14';
    ctx.strokeText(title, p.sx, ly);
    ctx.fillStyle = c.color;
    ctx.fillText(title, p.sx, ly);

    const tw = ctx.measureText(title).width;
    const box = { x1: p.sx - tw * 0.5 - 6, y1: ly - 16, x2: p.sx + tw * 0.5 + 6, y2: ly + 3 };
    reservedBoxes.push(box);
    titleHits.push({ kind: 'cluster', id: c.key, cluster: c, ...box });
    ctx.restore();
  }
  return { reservedBoxes, titleHits };
}

function edgeStrokeColor(e, srcItem, activeId, isAllMode) {
  if (isAllMode) {
    if (activeId && e.source === activeId) return '#34d399';
    if (activeId && e.target === activeId) return '#a78bfa';
    return (srcItem.n && srcItem.n.clusterColor) || '#64748b';
  }
  if (e.direction === 'outgoing') return '#34d399';
  if (e.direction === 'incoming') return '#a78bfa';
  return '#38bdf8';
}

function drawEdgeCurve(ctx, src, tgt, isAllMode, mode) {
  if (!isAllMode && mode === '2d') {
    const srcInternal = src.kind === 'node' && src.n.isInternal;
    const tgtInternal = tgt.kind === 'node' && tgt.n.isInternal;
    if (srcInternal && tgtInternal) {
      const bend = Math.max(26, Math.abs(tgt.sy - src.sy) * 0.35);
      const cx = Math.max(src.sx, tgt.sx) + bend;
      const cy = (src.sy + tgt.sy) * 0.5;
      ctx.quadraticCurveTo(cx, cy, tgt.sx, tgt.sy);
      return {
        tipFromX: cx, tipFromY: cy,
        samplePt: (t) => ({
          x: (1 - t) * (1 - t) * src.sx + 2 * (1 - t) * t * cx + t * t * tgt.sx,
          y: (1 - t) * (1 - t) * src.sy + 2 * (1 - t) * t * cy + t * t * tgt.sy
        })
      };
    }
    const mx = (src.sx + tgt.sx) * 0.5;
    ctx.bezierCurveTo(mx, src.sy, mx, tgt.sy, tgt.sx, tgt.sy);
    return {
      tipFromX: mx, tipFromY: tgt.sy,
      samplePt: (t) => {
        const u = 1 - t;
        return {
          x: u * u * u * src.sx + 3 * u * u * t * mx + 3 * u * t * t * mx + t * t * t * tgt.sx,
          y: u * u * u * src.sy + 3 * u * u * t * src.sy + 3 * u * t * t * tgt.sy + t * t * t * tgt.sy
        };
      }
    };
  }
  ctx.lineTo(tgt.sx, tgt.sy);
  return {
    tipFromX: src.sx, tipFromY: src.sy,
    samplePt: (t) => ({ x: src.sx + (tgt.sx - src.sx) * t, y: src.sy + (tgt.sy - src.sy) * t })
  };
}

function drawDrilldownEdges(ctx, edgeList, itemMap, cam, state) {
  const { activeId, isAllMode, pulseEnabled, animTime, activeSet } = state;
  const is2d = cam.mode === '2d';

  for (const e of edgeList) {
    const src = itemMap.get(e.source);
    const tgt = itemMap.get(e.target);
    if (!src || !tgt) continue;

    const sx = (is2d && src.kind === 'pod' && src.bw)
      ? (src.sx < tgt.sx ? src.sx + src.bw * 0.5 : src.sx - src.bw * 0.5)
      : src.sx;
    const tx = (is2d && tgt.kind === 'pod' && tgt.bw)
      ? (tgt.sx > src.sx ? tgt.sx - tgt.bw * 0.5 : tgt.sx + tgt.bw * 0.5)
      : tgt.sx;
    const srcPt = { ...src, sx };
    const tgtPt = { ...tgt, sx: tx };

    const isDirect = Boolean(activeId && (e.source === activeId || e.target === activeId));
    const depth = is2d ? 1 : Math.max(0.18, Math.min(1, ((src.depthNorm ?? 0.5) + (tgt.depthNorm ?? 0.5)) * 0.5));
    const dimmed = Boolean(src.dimmed || tgt.dimmed);
    let alpha = isAllMode
      ? (is2d ? 0.24 : 0.08 + 0.18 * depth)
      : (dimmed ? 0.07 : (is2d ? 0.62 : 0.28 + 0.42 * depth));
    if (activeId) alpha = isDirect ? 0.95 : 0.05;
    else if (activeSet) alpha = (activeSet.has(e.source) && activeSet.has(e.target)) ? 0.42 : 0.04;

    const sameCluster = isAllMode && src.n && tgt.n && src.n.clusterKey === tgt.n.clusterKey;
    const color = isAllMode && !isDirect
      ? (sameCluster ? src.n.clusterColor : '#64748b')
      : edgeStrokeColor(e, src, activeId, isAllMode);
    const weightW = Math.min(3.8, 1.0 + Math.log2(Math.max(1, e.weight || 1)) * 0.75);

    ctx.save();
    ctx.globalAlpha = alpha;
    ctx.lineWidth = isDirect ? Math.max(2.0, weightW) : (isAllMode ? 0.9 : weightW);
    ctx.strokeStyle = color;
    ctx.beginPath();
    ctx.moveTo(srcPt.sx, srcPt.sy);
    const { tipFromX, tipFromY, samplePt } = drawEdgeCurve(ctx, srcPt, tgtPt, isAllMode, cam.mode);
    ctx.stroke();

    if (isDirect || (!isAllMode && !dimmed)) {
      const tipPad = is2d && tgt.kind === 'pod' ? 2 : (tgt.sRadius || 8);
      drawArrowhead(ctx, tipFromX, tipFromY, tgtPt.sx, tgtPt.sy, tipPad, color, isDirect ? 7 : 5.5);
    }
    ctx.restore();

    if (pulseEnabled && !dimmed && (isDirect || (!activeId && (!isAllMode || depth > 0.52)))) {
      const pt = samplePt((animTime * 0.42 + e.offset) % 1.0);
      ctx.save();
      ctx.globalAlpha = isDirect ? 0.95 : 0.48 * depth;
      ctx.beginPath();
      ctx.arc(pt.x, pt.y, isDirect ? 2.4 : 1.7, 0, Math.PI * 2);
      ctx.fillStyle = '#ffffff';
      ctx.shadowColor = color;
      ctx.shadowBlur = isDirect ? 8 : 4;
      ctx.fill();
      ctx.restore();
    }
  }
}

function nodeColors(n, isAllMode) {
  if (isAllMode) return { fill: '#0f172a', stroke: n.clusterColor, core: n.clusterColor };
  if (n.isInternal) return { fill: '#0f172a', stroke: '#38bdf8', core: '#0284c7' };
  if (n.role === 'incoming') return { fill: '#1e1b4b', stroke: '#a78bfa', core: '#7c3aed' };
  return { fill: '#052e16', stroke: '#34d399', core: '#059669' };
}

function drawDrilldownItems(ctx, sortedItems, cam, state, reservedBoxes) {
  const { selectedId, hoverId, activeId, neighborSet, activeSet, isAllMode, useAnyPods } = state;
  const hitList = [];
  const labelCandidates = [];

  for (const it of sortedItems) {
    if (it.kind === 'pod') {
      const color = it.role === 'incoming' ? '#a78bfa' : '#34d399';
      const isHov = it.id === hoverId;
      const alpha = it.dimmed ? 0.14 : (cam.mode === '2d' ? 0.96 : (0.44 + 0.56 * it.depthNorm));
      ctx.save();
      ctx.globalAlpha = alpha;

      if (cam.mode === '2d') {
        const bw = it.bw;
        const bh = it.bh;
        const x = it.sx - bw * 0.5;
        const y = it.sy - bh * 0.5;
        ctx.fillStyle = '#0f172a';
        ctx.strokeStyle = isHov ? '#f8fafc' : color;
        ctx.lineWidth = isHov ? 2.0 : 1.3;
        ctx.beginPath();
        if (ctx.roundRect) ctx.roundRect(x, y, bw, bh, 6);
        else ctx.rect(x, y, bw, bh);
        ctx.fill();
        ctx.stroke();

        ctx.font = '600 12px Inter, sans-serif';
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillStyle = '#f1f5f9';
        ctx.fillText(`${it.pod.shortName} (${it.pod.count})`, it.sx, it.sy, bw - 14);
        ctx.restore();

        reservedBoxes.push({ x1: x - 4, y1: y - 2, x2: x + bw + 4, y2: y + bh + 2 });
        hitList.push({ kind: 'pod', id: it.id, pod: it.pod, role: it.role, color, x1: x, y1: y, x2: x + bw, y2: y + bh, sx: it.sx, sy: it.sy });
      } else {
        const sr = it.sRadius;
        ctx.fillStyle = color;
        ctx.globalAlpha = alpha * 0.16;
        ctx.beginPath();
        ctx.arc(it.sx, it.sy, sr, 0, Math.PI * 2);
        ctx.fill();

        ctx.globalAlpha = alpha * (isHov ? 0.95 : 0.65);
        ctx.strokeStyle = isHov ? '#f8fafc' : color;
        ctx.lineWidth = isHov ? 2.1 : 1.4;
        ctx.beginPath();
        ctx.arc(it.sx, it.sy, sr, 0, Math.PI * 2);
        ctx.stroke();

        ctx.font = '700 11px Inter, sans-serif';
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillStyle = '#f8fafc';
        ctx.fillText(String(it.pod.count), it.sx, it.sy);
        ctx.restore();

        hitList.push({ kind: 'pod', id: it.id, pod: it.pod, role: it.role, color, sx: it.sx, sy: it.sy, r: sr + 4 });
        if (!it.dimmed) {
          labelCandidates.push({
            text: `${it.pod.shortName} (${it.pod.count})`,
            x: it.sx, y: it.sy + sr + 4,
            align: 'center', baseline: 'top',
            font: '600 12px Inter, sans-serif', color: '#e2e8f0',
            priority: 40 + it.pod.count + (isHov ? 500 : 0),
            force: isHov
          });
        }
      }
      continue;
    }

    const n = it.n;
    const isSel = n.id === selectedId;
    const isHov = n.id === hoverId;
    const isNb = neighborSet.has(n.id);
    const inSub = activeSet ? activeSet.has(n.id) : false;
    const depthAlpha = cam.mode === '2d' ? 1.0 : (0.42 + 0.58 * it.depthNorm);
    const hasFocus = Boolean(activeId || activeSet);
    const alpha = hasFocus ? ((isSel || isHov || isNb || inSub) ? 1.0 : 0.10) : depthAlpha;
    const palette = nodeColors(n, isAllMode);

    ctx.save();
    ctx.globalAlpha = alpha;
    if (isSel || isHov) {
      ctx.beginPath();
      ctx.arc(it.sx, it.sy, it.sRadius + 4.0, 0, Math.PI * 2);
      ctx.strokeStyle = isSel ? '#00e5ff' : palette.stroke;
      ctx.lineWidth = 1.9;
      ctx.stroke();
    }
    ctx.beginPath();
    ctx.arc(it.sx, it.sy, it.sRadius, 0, Math.PI * 2);
    ctx.fillStyle = palette.fill;
    ctx.fill();
    ctx.lineWidth = isSel || isHov ? 2.2 : 1.5;
    ctx.strokeStyle = palette.stroke;
    ctx.stroke();

    ctx.beginPath();
    ctx.arc(it.sx, it.sy, Math.max(1.8, it.sRadius * 0.46), 0, Math.PI * 2);
    ctx.fillStyle = isSel ? '#00e5ff' : palette.core;
    ctx.fill();
    ctx.restore();

    hitList.push({ kind: 'node', id: n.id, n, color: palette.stroke, sx: it.sx, sy: it.sy, r: Math.max(6, it.sRadius + 4) });

    const deg = (n.inDeg ?? n.in_degree ?? 0) + (n.outDeg ?? n.out_degree ?? 0);
    const eligible = isSel || isHov || isNb || inSub ||
      (!isAllMode && (n.isInternal || !useAnyPods || cam.mode === '2d')) ||
      (isAllMode && !hasFocus && (deg >= 1));
    if (!eligible) continue;

    const sideCol = !isAllMode && cam.mode === '2d' && !n.isInternal;
    let align = 'center', baseline = 'top', lx = it.sx, ly = it.sy + it.sRadius + 4;
    if (sideCol && n.role === 'incoming') {
      align = 'right'; baseline = 'middle'; lx = it.sx - it.sRadius - 7; ly = it.sy;
    } else if (sideCol) {
      align = 'left'; baseline = 'middle'; lx = it.sx + it.sRadius + 7; ly = it.sy;
    }

    labelCandidates.push({
      text: n.label || n.name || n.id,
      x: lx, y: ly, align, baseline,
      font: '600 12px monospace',
      color: isSel ? '#00e5ff' : '#f1f5f9',
      priority: (isSel ? 1000 : 0) + (isHov ? 500 : 0) + (isNb ? 120 : 0) + (n.isInternal ? 80 : 0) + deg + it.depthNorm * 5,
      force: isSel || isHov || (!isAllMode && n.isInternal)
    });
  }

  return { hitList: hitList.reverse(), labelCandidates };
}

export function initFunctionDrilldownCanvas(canvasId, targetFile, rawNodes = [], rawEdges = [], onSelect, onZoom) {
  const canvas = document.getElementById(canvasId);
  if (!canvas) return { ...STUB_CONTROLLER };

  const ctx = canvas.getContext('2d');
  let { W, H, dpr } = setupCanvasDpr(canvas, ctx);
  const layout = layoutFunctionDrilldown(targetFile, rawNodes, rawEdges);
  layout.targetFile = targetFile;
  const { nodeMap, nodeArr, clusters, isAllMode } = layout;
  const clusterMap = new Map(clusters.map(c => [c.key, c]));
  const adjMap = buildAdjacencyMap(layout.edgeList);

  const cam = createCameraState({ mode: isAllMode ? '3d' : '2d', fov: 640 });
  let selectedId = null;
  let expandedPodId = null;
  let selectedClusterKey = null;
  let hoverTarget = null;
  let hoverClusterKey = null;
  let pulseEnabled = false;
  let animTime = 0;
  let running = true;
  let rafId = null;
  let hitList = [];
  let clusterTitleHits = [];
  const animCoords = new Map();

  const getNeighbors = (id) => (id ? (adjMap.get(id) || EMPTY_SET) : EMPTY_SET);

  const fitVisible = (immediate = false) => {
    const pts = [];
    if (isAllMode) {
      for (const n of nodeArr) {
        const pos = cam.mode === '2d' ? n.pos2d : n.pos3d;
        pts.push({ ...pos, radius: n.radius });
      }
      for (const c of clusters) {
        if (cam.mode === '2d') {
          pts.push(
            { x: c.center2d.x - c.radius2d, y: c.center2d.y - c.radius2d - 24, radius: 8 },
            { x: c.center2d.x + c.radius2d, y: c.center2d.y + c.radius2d, radius: 8 }
          );
        } else {
          pts.push({ ...c.center3d, radius: c.radius3d + 18 });
        }
      }
      fitCameraToPoints(cam, pts, W, H, immediate, OVERVIEW_FIT_FACTOR);
    } else {
      const display = resolveDrilldownDisplay(layout, { selectedId, expandedPodId, adjMap });
      for (const it of display.items) {
        const pos = cam.mode === '2d' ? it.pos2d : it.pos3d;
        const padR = it.kind === 'pod' ? (cam.mode === '2d' ? 110 : it.pod.podRadius3d + 10) : (it.n.radius + (cam.mode === '2d' ? 18 : 8));
        pts.push({ ...pos, radius: padR });
        if (cam.mode === '2d' && it.kind === 'node' && !it.n.isInternal) {
          pts.push({ x: pos.x + (it.role === 'incoming' ? -155 : 155), y: pos.y, radius: it.n.radius });
        }
      }
      if (layout.containerBox && cam.mode === '2d') {
        const b = layout.containerBox;
        pts.push({ x: b.x, y: b.y - 24, radius: 14 }, { x: b.x + b.w, y: b.y + b.h, radius: 14 });
      }
      fitCameraToPoints(cam, pts, W, H, immediate, cam.mode === '3d' ? OVERVIEW_FIT_FACTOR : 2.2);
    }
    if (onZoom) onZoom(cam.targetZoom);
  };

  const focusNode = (n) => {
    if (cam.mode === '3d') {
      focusCameraOnPoint(cam, n.pos3d.x, n.pos3d.y, n.pos3d.z || 0, 1.3);
      if (onZoom) onZoom(cam.targetZoom);
    }
  };

  const focusCluster = (cluster) => {
    if (cam.mode === '2d') {
      const pts = nodeArr.filter(n => cluster.memberIds.has(n.id)).map(n => ({ ...n.pos2d, radius: n.radius }));
      fitCameraToPoints(cam, pts, W, H, false, OVERVIEW_FIT_FACTOR);
    } else {
      focusCameraOnPoint(cam, cluster.center3d.x, cluster.center3d.y, cluster.center3d.z, 1.3);
    }
    if (onZoom) onZoom(cam.targetZoom);
  };

  fitVisible(true);

  const resizeObs = new ResizeObserver((entries) => {
    for (const entry of entries) {
      const cr = entry.contentRect;
      if (cr.width > 20 && cr.height > 20 && (Math.abs(W - cr.width) > 2 || Math.abs(H - cr.height) > 2)) {
        W = cr.width; H = cr.height;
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

    const activeId = selectedId || (hoverTarget && (hoverTarget.kind === 'node' || hoverTarget.kind === 'pod') ? hoverTarget.id : null);
    const activeCluster = isAllMode && selectedClusterKey ? clusterMap.get(selectedClusterKey) : null;

    let items, renderEdges, useAnyPods = false;
    if (isAllMode) {
      items = nodeArr.map(n => ({ kind: 'node', id: n.id, n, role: 'all', pos2d: n.pos2d, pos3d: n.pos3d, dimmed: false }));
      renderEdges = layout.edgeList;
    } else {
      const disp = resolveDrilldownDisplay(layout, { selectedId, expandedPodId, adjMap });
      items = disp.items;
      renderEdges = disp.displayEdges;
      useAnyPods = disp.useAnyPods;
    }

    let neighborSet;
    if (activeId && String(activeId).startsWith('pod:')) {
      neighborSet = new Set();
      for (const e of renderEdges) {
        if (e.source === activeId) neighborSet.add(e.target);
        else if (e.target === activeId) neighborSet.add(e.source);
      }
    } else {
      neighborSet = getNeighbors(activeId);
    }
    const activeSet = activeId
      ? new Set([activeId, ...neighborSet])
      : (activeCluster ? activeCluster.memberIds : null);

    const densityScale = computeDensityNodeScale(items.length, cam.zoom, Boolean(activeSet || (!isAllMode && !useAnyPods)));
    const itemMap = new Map();

    for (const it of items) {
      const target = cam.mode === '2d' ? it.pos2d : it.pos3d;
      let cur = animCoords.get(it.id);
      if (!cur) { cur = { x: target.x, y: target.y, z: target.z || 0 }; animCoords.set(it.id, cur); }
      cur.x = Math.abs(target.x - cur.x) < 0.05 ? target.x : cur.x + (target.x - cur.x) * 0.18;
      cur.y = Math.abs(target.y - cur.y) < 0.05 ? target.y : cur.y + (target.y - cur.y) * 0.18;
      cur.z = Math.abs((target.z || 0) - cur.z) < 0.05 ? (target.z || 0) : cur.z + ((target.z || 0) - cur.z) * 0.18;

      const p = projectPoint(cur.x, cur.y, cur.z, cam, W, H);
      it.sx = p.sx; it.sy = p.sy; it.sz = p.sz;
      it.scale = p.scale; it.depthNorm = p.depthNorm;
      if (it.kind === 'pod') {
        if (cam.mode === '2d') {
          const pScale = Math.min(1.25, Math.max(0.65, p.scale));
          it.bw = it.pod.pillW * pScale;
          it.bh = it.pod.pillH * pScale;
          it.sRadius = 2;
        } else {
          it.sRadius = Math.max(11, it.pod.podRadius3d * Math.min(1.4, Math.max(0.45, p.scale * 0.85)));
        }
      } else {
        const baseR = it.n.radius * densityScale;
        const projMul = cam.mode === '2d' ? Math.min(1.35, Math.max(0.4, p.scale)) : Math.min(1.4, Math.max(0.32, p.scale * 0.85));
        it.sRadius = Math.max(2.8, Math.min(20, baseR * projMul));
      }
      itemMap.set(it.id, it);
    }

    if (cam.mode === '3d') items.sort((a, b) => a.sz - b.sz);

    ctx.clearRect(0, 0, W, H);
    let reservedBoxes = [];
    if (isAllMode) {
      const guides = drawClusterRings(ctx, clusters, cam, W, H, activeSet, selectedClusterKey, hoverClusterKey);
      reservedBoxes = guides.reservedBoxes;
      clusterTitleHits = guides.titleHits;
    } else {
      clusterTitleHits = [];
      let leftMinY = Infinity, rightMinY = Infinity;
      for (const it of items) {
        if (it.role === 'incoming' && !it.dimmed) leftMinY = Math.min(leftMinY, it.pos2d.y);
        else if (it.role === 'outgoing' && !it.dimmed) rightMinY = Math.min(rightMinY, it.pos2d.y);
      }
      const sideHeaderY = {
        leftTopY: Number.isFinite(leftMinY) ? leftMinY - 22 : undefined,
        rightTopY: Number.isFinite(rightMinY) ? rightMinY - 22 : undefined
      };
      reservedBoxes = drawSingleFileGuides(ctx, cam, W, H, layout, sideHeaderY);
    }

    drawDrilldownEdges(ctx, renderEdges, itemMap, cam, { activeId, isAllMode, pulseEnabled, animTime, activeSet });
    const drawn = drawDrilldownItems(ctx, items, cam, {
      selectedId,
      hoverId: hoverTarget ? hoverTarget.id : null,
      activeId, neighborSet, activeSet, isAllMode, useAnyPods
    }, reservedBoxes);
    hitList = drawn.hitList;

    const liveItem = hoverTarget ? itemMap.get(hoverTarget.id) : null;
    const liveHover = liveItem ? { ...hoverTarget, sx: liveItem.sx, sy: liveItem.sy } : hoverTarget;
    drawDrilldownLabelsAndTooltip(ctx, {
      labelCandidates: drawn.labelCandidates,
      reservedBoxes,
      hoverTarget: liveHover,
      W, H,
      maxOverviewLabels: isAllMode ? 14 : 24,
      hasFocus: Boolean(activeId || activeSet || expandedPodId)
    });

    rafId = requestAnimationFrame(render);
  }
  rafId = requestAnimationFrame(render);

  const hitItem = (mx, my) => {
    for (const h of hitList) {
      if (h.r !== undefined) {
        if (Math.hypot(h.sx - mx, h.sy - my) <= h.r) return h;
      } else if (mx >= h.x1 && mx <= h.x2 && my >= h.y1 && my <= h.y2) {
        return h;
      }
    }
    for (let i = clusterTitleHits.length - 1; i >= 0; i--) {
      const c = clusterTitleHits[i];
      if (mx >= c.x1 && mx <= c.x2 && my >= c.y1 && my <= c.y2) return c;
    }
    return null;
  };

  const unbindInteractions = bindGraphCameraInteractions(canvas, cam, {
    getSize: () => ({ W, H }),
    hitTest: hitItem,
    onHover: (found) => {
      if (found && found.kind === 'cluster') {
        hoverClusterKey = found.cluster.key;
        hoverTarget = null;
      } else {
        hoverClusterKey = null;
        hoverTarget = found;
      }
    },
    onZoom: (z) => { if (onZoom) onZoom(z); },
    onClickNode: (clicked) => {
      if (clicked.kind === 'cluster') {
        selectedId = null; expandedPodId = null;
        selectedClusterKey = selectedClusterKey === clicked.cluster.key ? null : clicked.cluster.key;
        if (selectedClusterKey) focusCluster(clicked.cluster);
        else fitVisible(false);
        if (onSelect) onSelect(null);
        return;
      }
      if (clicked.kind === 'pod') {
        selectedId = null;
        expandedPodId = expandedPodId === clicked.id ? null : clicked.id;
        if (expandedPodId && cam.mode === '3d') {
          focusCameraOnPoint(cam, clicked.pod.pos3d.x, clicked.pod.pos3d.y, clicked.pod.pos3d.z, 1.3);
          if (onZoom) onZoom(cam.targetZoom);
        } else {
          fitVisible(false);
        }
        if (onSelect) onSelect(null);
        return;
      }
      selectedClusterKey = null;
      if (clicked.n.isInternal) expandedPodId = null;
      selectedId = selectedId === clicked.id ? null : clicked.id;
      if (selectedId) {
        if (cam.mode === '2d' && clicked.n.isInternal && layout.pods && (layout.pods.useIncomingPods || layout.pods.useOutgoingPods)) {
          fitVisible(false);
        } else {
          focusNode(clicked.n);
        }
      } else {
        fitVisible(false);
      }
      if (onSelect) onSelect(selectedId ? clicked.n : null);
    },
    onClickEmpty: () => {
      selectedClusterKey = null;
      selectedId = null;
      expandedPodId = null;
      fitVisible(false);
      if (onSelect) onSelect(null);
    },
    onDblClickEmpty: () => {
      selectedClusterKey = null;
      selectedId = null;
      expandedPodId = null;
      cam.targetYaw = -0.45;
      cam.targetPitch = 0.28;
      fitVisible(false);
      if (onSelect) onSelect(null);
    }
  });

  return {
    zoomIn: () => { cam.targetZoom = clampZoom(cam.mode, cam.targetZoom * 1.25); if (onZoom) onZoom(cam.targetZoom); },
    zoomOut: () => { cam.targetZoom = clampZoom(cam.mode, cam.targetZoom * 0.8); if (onZoom) onZoom(cam.targetZoom); },
    resetFit: () => {
      selectedClusterKey = null;
      selectedId = null;
      expandedPodId = null;
      cam.targetYaw = -0.45;
      cam.targetPitch = 0.28;
      fitVisible(false);
    },
    selectNode: (id) => {
      selectedClusterKey = null;
      const n = nodeMap.get(id);
      if (!n) return;
      expandedPodId = !isAllMode ? findPodIdForNode(layout, id) : null;
      selectedId = id;
      if (cam.mode === '3d') focusNode(n);
      else if (expandedPodId) fitVisible(false);
      else focusCameraOnPoint(cam, n.pos2d.x, n.pos2d.y, 0, cam.targetZoom);
    },
    setPulse: (p) => { pulseEnabled = p; },
    setViewMode: (nextMode) => {
      const normalized = nextMode === '3d' ? '3d' : '2d';
      if (cam.mode === normalized) return;
      cam.mode = normalized;
      if (selectedId && nodeMap.has(selectedId) && cam.mode === '3d') focusNode(nodeMap.get(selectedId));
      else if (selectedClusterKey && clusterMap.has(selectedClusterKey)) focusCluster(clusterMap.get(selectedClusterKey));
      else fitVisible(false);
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
