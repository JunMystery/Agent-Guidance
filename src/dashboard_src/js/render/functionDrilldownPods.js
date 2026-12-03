// File Group Pods (2D), Satellite Pods (3D Style A), and smart labels/tooltips for dense File Function Drill-down.
import { separateClusterCenters3d, unitSphereDirection } from './fileGraphLayout.js';

export const POD_GROUP_THRESHOLD = 10;

function normalizeFilePath(node) {
  return String((node && (node.file || node.file_path || node.module)) || 'external').replace(/\\/g, '/');
}

function buildSidePods(list, role, edgeWeightById, signX, colX, containerBox) {
  const buckets = new Map();
  for (const n of list) {
    const file = normalizeFilePath(n);
    if (!buckets.has(file)) buckets.set(file, []);
    buckets.get(file).push(n);
  }

  const podColX = Math.max(colX, (containerBox ? containerBox.w * 0.5 : 105) + 215);
  const pods = Array.from(buckets.entries())
    .map(([file, members]) => {
      const sortedMembers = [...members].sort((a, b) => (edgeWeightById.get(b.id) || 0) - (edgeWeightById.get(a.id) || 0));
      const totalWeight = sortedMembers.reduce((s, m) => s + (edgeWeightById.get(m.id) || 1), 0);
      return {
        id: `pod:${role}:${file}`,
        role,
        file,
        shortName: file.split('/').pop() || file,
        members: sortedMembers,
        memberIds: new Set(sortedMembers.map(m => m.id)),
        count: sortedMembers.length,
        totalWeight,
        pillW: 196,
        pillH: 24,
        podRadius3d: Math.round(13 + Math.cbrt(sortedMembers.length) * 7.5),
        pos2d: { x: 0, y: 0, z: 0 },
        pos3d: { x: 0, y: 0, z: 0 }
      };
    })
    .sort((a, b) => b.count - a.count || b.totalWeight - a.totalWeight || a.file.localeCompare(b.file));

  const rowGap2d = Math.min(36, Math.max(28, 480 / Math.max(1, pods.length)));
  pods.forEach((pod, idx) => {
    pod.pos2d = { x: signX * podColX, y: (idx - (pods.length - 1) / 2) * rowGap2d, z: 0 };
  });

  const arcR = Math.max(225, 175 + Math.sqrt(pods.length) * 32);
  const arcItems = pods.map((pod, idx) => {
    const t = pods.length <= 1 ? 0.5 : idx / (pods.length - 1);
    const elev = (t - 0.5) * 1.45;
    const azim = ((idx % 3) - 1) * 0.42;
    return {
      pod,
      r: pod.podRadius3d,
      x: signX * Math.cos(elev * 0.55) * Math.cos(azim) * arcR,
      y: Math.sin(elev) * (arcR * 0.72),
      z: Math.sin(azim) * arcR * 0.75 * signX
    };
  });
  if (arcItems.length > 1) separateClusterCenters3d(arcItems, 28);
  arcItems.forEach((item) => { item.pod.pos3d = { x: item.x, y: item.y, z: item.z }; });

  return { pods, podColX };
}

export function buildSingleFilePods(incoming, outgoing, rawEdges, containerBox, colX) {
  const edgeWeightById = new Map();
  for (const e of rawEdges) {
    const w = Number(e.weight) || 1;
    edgeWeightById.set(e.source, (edgeWeightById.get(e.source) || 0) + w);
    edgeWeightById.set(e.target, (edgeWeightById.get(e.target) || 0) + w);
  }

  const left = buildSidePods(incoming, 'incoming', edgeWeightById, -1, colX, containerBox);
  const right = buildSidePods(outgoing, 'outgoing', edgeWeightById, 1, colX, containerBox);
  const podColX = Math.max(left.podColX, right.podColX);

  return {
    incomingPods: left.pods,
    outgoingPods: right.pods,
    useIncomingPods: incoming.length > POD_GROUP_THRESHOLD,
    useOutgoingPods: outgoing.length > POD_GROUP_THRESHOLD,
    podColX
  };
}

function appendSideDisplayItems(sidePods, rawNodes, usePods, signX, state, items, activePodMap) {
  const { selectedId, expandedPodId, adjMap, podColX } = state;
  const isInternalSel = Boolean(state.selectedInternal);

  if (!usePods) {
    for (const n of rawNodes) {
      items.push({ kind: 'node', id: n.id, n, role: n.role, pos2d: n.pos2d, pos3d: n.pos3d, dimmed: false });
    }
    return;
  }

  if (isInternalSel) {
    const directSet = adjMap.get(selectedId) || new Set();
    const revealed = rawNodes.filter(n => directSet.has(n.id));
    const gap = Math.min(44, Math.max(30, 420 / Math.max(1, revealed.length)));
    revealed.forEach((n, idx) => {
      const p2 = { x: signX * (podColX - 30), y: (idx - (revealed.length - 1) / 2) * gap, z: 0 };
      items.push({ kind: 'node', id: n.id, n, role: n.role, pos2d: p2, pos3d: n.pos3d, dimmed: false });
    });
    for (const pod of sidePods) {
      const p2Out = { x: signX * (podColX + (revealed.length ? 190 : 0)), y: pod.pos2d.y, z: 0 };
      const podItem = { kind: 'pod', id: pod.id, pod, role: pod.role, pos2d: p2Out, pos3d: pod.pos3d, dimmed: true };
      items.push(podItem);
      activePodMap.set(pod.id, podItem);
    }
    return;
  }

  const slotEntries = [];
  for (const pod of sidePods) {
    if (expandedPodId === pod.id) {
      pod.members.forEach((m, mi) => {
        const dir = unitSphereDirection(mi, Math.max(pod.members.length, 2));
        const rBloom = pod.members.length <= 1 ? 0 : 28 + Math.cbrt(mi + 1) * 18;
        const p3 = { x: pod.pos3d.x + dir.x * rBloom, y: pod.pos3d.y + dir.y * rBloom, z: pod.pos3d.z + dir.z * rBloom };
        slotEntries.push({ kind: 'node', id: m.id, n: m, role: m.role, pos3d: p3, dimmed: false });
      });
    } else {
      slotEntries.push({ kind: 'pod', id: pod.id, pod, role: pod.role, pos3d: pod.pos3d, dimmed: false });
    }
  }

  const slotGap = Math.min(36, Math.max(28, 520 / Math.max(1, slotEntries.length)));
  slotEntries.forEach((entry, idx) => {
    const p2 = { x: signX * podColX, y: (idx - (slotEntries.length - 1) / 2) * slotGap, z: 0 };
    entry.pos2d = p2;
    if (entry.kind === 'pod') activePodMap.set(entry.id, entry);
    items.push(entry);
  });
}

export function findPodIdForNode(layout, nodeId) {
  const n = layout && layout.nodeMap && layout.nodeMap.get(nodeId);
  if (!n || n.isInternal || !layout.pods) return null;
  const usePods = n.role === 'incoming' ? layout.pods.useIncomingPods : layout.pods.useOutgoingPods;
  if (!usePods) return null;
  const sidePods = n.role === 'incoming' ? layout.pods.incomingPods : layout.pods.outgoingPods;
  const found = sidePods.find(p => p.memberIds.has(nodeId));
  return found ? found.id : null;
}

export function resolveDrilldownDisplay(layout, state = {}) {
  const { nodeArr, edgeList, pods } = layout;
  const { selectedId = null, expandedPodId = null, adjMap = new Map() } = state;
  const items = [];
  const internalNodes = [];
  const incomingNodes = [];
  const outgoingNodes = [];

  for (const n of nodeArr) {
    if (n.isInternal) internalNodes.push(n);
    else if (n.role === 'incoming') incomingNodes.push(n);
    else outgoingNodes.push(n);
  }

  for (const n of internalNodes) {
    items.push({ kind: 'node', id: n.id, n, role: 'internal', pos2d: n.pos2d, pos3d: n.pos3d, dimmed: false });
  }

  const selectedInternal = Boolean(selectedId && layout.nodeMap.get(selectedId)?.isInternal);
  const activePodMap = new Map();
  const podLookupByFile = new Map();
  if (pods) {
    for (const p of [...pods.incomingPods, ...pods.outgoingPods]) podLookupByFile.set(`${p.role}:${p.file}`, p);
  }

  const sideState = {
    selectedId,
    expandedPodId,
    adjMap,
    selectedInternal,
    podColX: pods ? pods.podColX : layout.colX
  };

  appendSideDisplayItems(pods ? pods.incomingPods : [], incomingNodes, Boolean(pods && pods.useIncomingPods), -1, sideState, items, activePodMap);
  appendSideDisplayItems(pods ? pods.outgoingPods : [], outgoingNodes, Boolean(pods && pods.useOutgoingPods), 1, sideState, items, activePodMap);

  const visibleNodeIds = new Set(items.filter(it => it.kind === 'node').map(it => it.id));
  const aggEdges = new Map();
  const displayEdges = [];

  for (const e of edgeList) {
    const srcN = layout.nodeMap.get(e.source);
    const tgtN = layout.nodeMap.get(e.target);
    if (!srcN || !tgtN) continue;

    const srcId = visibleNodeIds.has(e.source)
      ? e.source
      : (podLookupByFile.get(`${srcN.role}:${normalizeFilePath(srcN)}`)?.id || null);
    const tgtId = visibleNodeIds.has(e.target)
      ? e.target
      : (podLookupByFile.get(`${tgtN.role}:${normalizeFilePath(tgtN)}`)?.id || null);
    if (!srcId || !tgtId || (!visibleNodeIds.has(srcId) && !activePodMap.has(srcId)) || (!visibleNodeIds.has(tgtId) && !activePodMap.has(tgtId))) {
      continue;
    }

    const key = `${srcId}->${tgtId}:${e.direction || ''}`;
    if (!aggEdges.has(key)) {
      const entry = { source: srcId, target: tgtId, direction: e.direction, weight: Number(e.weight) || 1, offset: e.offset };
      aggEdges.set(key, entry);
      displayEdges.push(entry);
    } else {
      aggEdges.get(key).weight += Number(e.weight) || 1;
    }
  }

  return { items, displayEdges, activePodMap, useAnyPods: Boolean(pods && (pods.useIncomingPods || pods.useOutgoingPods)) };
}

function boxesOverlap(a, b) {
  return !(a.x2 < b.x1 || a.x1 > b.x2 || a.y2 < b.y1 || a.y1 > b.y2);
}

export function drawDrilldownLabelsAndTooltip(ctx, opts) {
  const { labelCandidates = [], reservedBoxes = [], hoverTarget = null, W, H, maxOverviewLabels = 14, hasFocus = false } = opts;
  const placed = reservedBoxes.map(b => ({ ...b }));
  const sorted = [...labelCandidates].sort((a, b) => (b.priority - a.priority));

  ctx.save();
  let drawnNonForce = 0;
  const cap = hasFocus ? 40 : maxOverviewLabels;

  for (const item of sorted) {
    if (!item.force && drawnNonForce >= cap) continue;
    ctx.font = item.font || '600 12px monospace';
    const tw = ctx.measureText(item.text).width;
    const align = item.align || 'center';
    const base = item.baseline || 'top';
    const x1 = align === 'center' ? item.x - tw * 0.5 - 3 : (align === 'right' ? item.x - tw - 3 : item.x - 3);
    const y1 = base === 'middle' ? item.y - 8 : item.y - 2;
    const box = { x1, y1, x2: x1 + tw + 6, y2: y1 + 16 };

    if (!item.force && placed.some(b => boxesOverlap(box, b))) continue;
    placed.push(box);
    if (!item.force) drawnNonForce++;

    ctx.textAlign = align;
    ctx.textBaseline = base;
    ctx.lineWidth = 3;
    ctx.strokeStyle = '#080c14';
    ctx.strokeText(item.text, item.x, item.y);
    ctx.fillStyle = item.color || '#f1f5f9';
    ctx.fillText(item.text, item.x, item.y);
  }
  ctx.restore();

  if (!hoverTarget) return;
  const isPod = hoverTarget.kind === 'pod';
  const title = isPod
    ? `${hoverTarget.pod.file} (${hoverTarget.pod.count})`
    : (hoverTarget.n.label || hoverTarget.n.name || hoverTarget.n.id);
  const sub = isPod
    ? `${hoverTarget.role === 'incoming' ? 'Called By' : 'Calls'} | Click to expand`
    : `${normalizeFilePath(hoverTarget.n)} | ${hoverTarget.n.loc || 0} lines`;

  ctx.save();
  ctx.font = '600 12px monospace';
  const tw = ctx.measureText(title).width;
  ctx.font = '500 11px Inter, sans-serif';
  const sw = ctx.measureText(sub).width;
  const boxW = Math.min(W - 16, Math.max(tw, sw) + 22);
  const boxH = 42;
  const x = Math.max(8, Math.min(W - boxW - 8, (hoverTarget.sx || W * 0.5) + 14));
  const y = Math.max(8, Math.min(H - boxH - 8, (hoverTarget.sy || H * 0.5) - boxH - 8));

  ctx.fillStyle = 'rgba(11, 17, 30, 0.94)';
  ctx.strokeStyle = hoverTarget.color || '#38bdf8';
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
