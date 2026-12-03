// Dual-mode layout engine for File Function Drill-down:
// - Single-file mode: 2D 3-column flow / File Group Pods & 3D Core + Satellite Pods
// - All-files mode: 3D filled file globes & 2D non-overlapping file cluster islands

import {
  CLUSTER_PALETTE,
  relaxAndClampMembers,
  separateClusterCenters2d,
  separateClusterCenters3d,
  unitSphereDirection
} from './fileGraphLayout.js';
import { fibonacciSpherePoint } from './graph3dEngine.js';
import { buildSingleFilePods } from './functionDrilldownPods.js';

const INTERNAL_ROW_GAP = 66;
const SIDE_ROW_GAP = 52;
const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));

export function calcFunctionNodeRadius(loc = 10, isInternal = false) {
  const root = Math.sqrt(Math.max(0, Number(loc) || 10));
  return isInternal
    ? Math.max(11, Math.min(20, 10.5 + root * 0.65))
    : Math.max(10, Math.min(18, 9.5 + root * 0.55));
}

function classifySingleFileNodes(rawEdges, nodeMap) {
  const internal = [];
  const external = [];
  for (const n of nodeMap.values()) {
    if (n.isInternal) internal.push(n);
    else external.push(n);
  }
  const internalIds = new Set(internal.map(n => n.id));
  const incW = new Map();
  const outW = new Map();

  for (const e of rawEdges) {
    const w = Number(e.weight) || 1;
    if (internalIds.has(e.target) && !internalIds.has(e.source)) {
      incW.set(e.source, (incW.get(e.source) || 0) + w);
    } else if (internalIds.has(e.source) && !internalIds.has(e.target)) {
      outW.set(e.target, (outW.get(e.target) || 0) + w);
    }
  }

  const incoming = [];
  const outgoing = [];
  for (const n of external) {
    const inScore = incW.get(n.id) || 0;
    const outScore = outW.get(n.id) || 0;
    n.isBidirectional = inScore > 0 && outScore > 0;
    if (inScore > outScore) {
      n.role = 'incoming';
      incoming.push(n);
    } else {
      n.role = 'outgoing';
      outgoing.push(n);
    }
  }

  const byFileLine = (a, b) =>
    String(a.file || a.file_path || '').localeCompare(String(b.file || b.file_path || '')) ||
    (a.start_line || 0) - (b.start_line || 0);
  internal.sort((a, b) => (a.start_line || 0) - (b.start_line || 0) || String(a.id).localeCompare(String(b.id)));
  incoming.sort(byFileLine);
  outgoing.sort(byFileLine);
  return { internal, incoming, outgoing };
}

function placeSingleFile2d(internal, incoming, outgoing) {
  if (internal.length <= 16) {
    internal.forEach((n, i) => {
      n.pos2d = { x: 0, y: (i - (internal.length - 1) / 2) * INTERNAL_ROW_GAP, z: 0 };
    });
  } else {
    const rows = Math.ceil(internal.length / 2);
    internal.forEach((n, i) => {
      const col = i % 2;
      const row = Math.floor(i / 2);
      n.pos2d = { x: col === 0 ? -110 : 110, y: (row - (rows - 1) / 2) * INTERNAL_ROW_GAP, z: 0 };
    });
  }

  let minX = 0, maxX = 0, minY = 0, maxY = 0;
  if (internal.length > 0) {
    minX = Math.min(...internal.map(n => n.pos2d.x - n.radius));
    maxX = Math.max(...internal.map(n => n.pos2d.x + n.radius));
    minY = Math.min(...internal.map(n => n.pos2d.y - n.radius));
    maxY = Math.max(...internal.map(n => n.pos2d.y + n.radius));
  }
  const padX = 96, padTop = 44, padBottom = 46;
  const rawW = (maxX - minX) + padX * 2;
  const rawH = (maxY - minY) + padTop + padBottom;
  const containerBox = {
    x: internal.length ? minX - padX : -105,
    y: internal.length ? minY - padTop : -65,
    w: Math.max(210, rawW),
    h: Math.max(130, rawH)
  };
  const colX = Math.max(280, containerBox.w * 0.5 + 185);

  incoming.forEach((n, i) => {
    n.pos2d = { x: -colX, y: (i - (incoming.length - 1) / 2) * SIDE_ROW_GAP, z: 0 };
  });
  outgoing.forEach((n, i) => {
    n.pos2d = { x: colX, y: (i - (outgoing.length - 1) / 2) * SIDE_ROW_GAP, z: 0 };
  });
  return {
    containerBox,
    colX,
    incomingTopY: incoming.length ? incoming[0].pos2d.y - incoming[0].radius : null,
    outgoingTopY: outgoing.length ? outgoing[0].pos2d.y - outgoing[0].radius : null
  };
}

function repelGroup3d(list, minGap, xClamp) {
  for (let iter = 0; iter < 18; iter++) {
    for (let i = 0; i < list.length; i++) {
      for (let j = i + 1; j < list.length; j++) {
        const a = list[i], b = list[j];
        const dx = b.pos3d.x - a.pos3d.x;
        const dy = b.pos3d.y - a.pos3d.y;
        const dz = b.pos3d.z - a.pos3d.z;
        const d = Math.hypot(dx, dy, dz) || 0.5;
        const req = a.radius + b.radius + minGap;
        if (d < req) {
          const f = ((req - d) / d) * 0.35;
          a.pos3d.x -= dx * f; a.pos3d.y -= dy * f; a.pos3d.z -= dz * f;
          b.pos3d.x += dx * f; b.pos3d.y += dy * f; b.pos3d.z += dz * f;
        }
      }
      if (xClamp) list[i].pos3d.x = xClamp(list[i].pos3d.x);
    }
  }
}

function placeSingleFile3d(internal, incoming, outgoing) {
  const helixR = internal.length <= 1 ? 0 : Math.min(72, 36 + Math.sqrt(internal.length) * 8);
  const helixSpanY = Math.max(120, Math.min(340, internal.length * 28));
  internal.forEach((n, i) => {
    const t = internal.length <= 1 ? 0.5 : i / (internal.length - 1);
    const ang = i * 1.65;
    n.pos3d = { x: Math.cos(ang) * helixR, y: (t - 0.5) * helixSpanY, z: Math.sin(ang) * helixR };
  });

  const placeWing = (list, sign) => {
    const hemiR = Math.max(185, 145 + Math.sqrt(list.length) * 26);
    const wingSpanY = Math.max(140, Math.min(340, list.length * 26));
    list.forEach((n, i) => {
      const t = list.length <= 1 ? 0.5 : i / (list.length - 1);
      const phi = (t - 0.5) * 1.85;
      n.pos3d = {
        x: sign * Math.max(150, Math.cos(phi * 0.52) * hemiR),
        y: (t - 0.5) * wingSpanY,
        z: Math.sin(phi) * (hemiR * 0.78) * sign
      };
    });
    repelGroup3d(list, 26, (x) => (sign < 0 ? Math.min(-145, x) : Math.max(145, x)));
  };
  placeWing(incoming, -1);
  placeWing(outgoing, 1);
  return { helixR, helixSpanY };
}

function layoutAllFilesClusters(nodeArr) {
  const buckets = new Map();
  for (const n of nodeArr) {
    const key = String(n.file || n.file_path || 'unknown').replace(/\\/g, '/');
    n.clusterKey = key;
    if (!buckets.has(key)) buckets.set(key, []);
    buckets.get(key).push(n);
  }
  const groups = Array.from(buckets.entries())
    .sort((a, b) => b[1].length - a[1].length || a[0].localeCompare(b[0]));

  const cCount = groups.length;
  const globeRadii = new Map();
  const islandRadii = new Map();
  let maxGlobeR = 36;
  let totalSpan = 0;

  for (const [key, members] of groups) {
    const m = members.length;
    const globeR = cCount <= 1
      ? Math.max(120, 48 + Math.cbrt(m) * 42)
      : (m <= 1 ? 24 : Math.round(30 + Math.cbrt(m) * 32));
    globeRadii.set(key, globeR);
    if (globeR > maxGlobeR) maxGlobeR = globeR;

    const step = m > 36 ? 15 : 21;
    const islandR = m <= 1 ? 32 : Math.round(26 + Math.sqrt(m) * step + 18);
    islandRadii.set(key, islandR);
    totalSpan += islandR * 2 + 38;
  }

  const sphereR = cCount <= 1 ? 0 : Math.max(210, maxGlobeR * 1.35 + Math.sqrt(cCount) * 78);
  const ringR = cCount <= 1 ? 0 : Math.max(210, (totalSpan / (Math.PI * 2)) * 1.16);

  const items3 = groups.map(([key], idx) => {
    const pt = fibonacciSpherePoint(idx, cCount, sphereR);
    return { key, x: pt.x, y: pt.y, z: pt.z, r: globeRadii.get(key) };
  });
  if (cCount > 1) separateClusterCenters3d(items3, 48);

  let cursor = 0;
  const items2 = groups.map(([key]) => {
    const r = islandRadii.get(key);
    const angle = ((cursor + r + 19) / Math.max(1, totalSpan)) * Math.PI * 2 - Math.PI / 2;
    cursor += r * 2 + 38;
    return {
      key,
      r,
      angle,
      x: cCount <= 1 ? 0 : Math.cos(angle) * ringR,
      y: cCount <= 1 ? 0 : Math.sin(angle) * ringR
    };
  });
  if (cCount > 1) separateClusterCenters2d(items2, 38);

  return groups.map(([key, members], idx) => {
    const color = CLUSTER_PALETTE[idx % CLUSTER_PALETTE.length];
    members.forEach((m) => { m.clusterColor = color; m.role = 'all'; });

    const c3 = { x: items3[idx].x, y: items3[idx].y, z: items3[idx].z };
    const fillR3 = globeRadii.get(key) * 0.96;
    members.forEach((n, mIdx) => {
      const nr = members.length <= 1 ? 0 : (mIdx === 0 ? 0.06 : Math.cbrt((mIdx + 0.5) / members.length));
      const dir = unitSphereDirection(mIdx, members.length);
      n.pos3d = { x: c3.x + dir.x * nr * fillR3, y: c3.y + dir.y * nr * fillR3, z: c3.z + dir.z * nr * fillR3 };
    });
    relaxAndClampMembers(members, c3, fillR3, true);

    const c2 = { x: items2[idx].x, y: items2[idx].y };
    const islandR = islandRadii.get(key);
    const fillR2 = islandR - 14;
    members.forEach((n, mIdx) => {
      const rNorm = members.length <= 1 ? 0 : (mIdx === 0 ? 0 : Math.sqrt((mIdx + 0.5) / members.length));
      const dist = rNorm * fillR2;
      const th = mIdx * GOLDEN_ANGLE + items2[idx].angle;
      n.pos2d = { x: c2.x + Math.cos(th) * dist, y: c2.y + Math.sin(th) * dist, z: 0 };
    });
    relaxAndClampMembers(members, c2, fillR2, false);

    let maxDist3 = 18;
    for (const n of members) {
      maxDist3 = Math.max(maxDist3, Math.hypot(n.pos3d.x - c3.x, n.pos3d.y - c3.y, n.pos3d.z - c3.z));
    }

    return {
      key,
      label: key.split('/').pop() || key,
      color,
      count: members.length,
      memberIds: new Set(members.map(m => m.id)),
      center3d: c3,
      radius3d: Math.max(26, Math.round(maxDist3 + 8)),
      center2d: c2,
      radius2d: islandR
    };
  });
}

export function layoutFunctionDrilldown(targetFile, rawNodes = [], rawEdges = []) {
  const isAllMode = targetFile === 'all' || !targetFile;
  const nodeMap = new Map();

  for (const raw of rawNodes) {
    const isInternal = !isAllMode && Boolean(raw.is_internal ?? (!raw.is_external || raw.scope === 'internal'));
    const radius = calcFunctionNodeRadius(raw.loc, isInternal);
    nodeMap.set(raw.id, {
      ...raw,
      radius,
      isInternal,
      role: isInternal ? 'internal' : 'all',
      isBidirectional: false,
      clusterKey: '',
      clusterColor: isInternal ? '#38bdf8' : '#a78bfa',
      x: 0, y: 0, z: 0,
      pos2d: { x: 0, y: 0, z: 0 },
      pos3d: { x: 0, y: 0, z: 0 }
    });
  }

  const nodeArr = Array.from(nodeMap.values());
  const edgeList = rawEdges.map((e, idx) => ({ ...e, offset: (idx * 0.19) % 1.0 }));
  let clusters = [];
  let containerBox = null;
  let colX = 0;
  let internalCount = 0;
  let incomingCount = 0;
  let outgoingCount = 0;
  let incomingTopY = null;
  let outgoingTopY = null;
  let helixR = 0;
  let helixSpanY = 120;
  let pods = null;

  if (isAllMode) {
    clusters = layoutAllFilesClusters(nodeArr);
  } else {
    const { internal, incoming, outgoing } = classifySingleFileNodes(rawEdges, nodeMap);
    internalCount = internal.length;
    incomingCount = incoming.length;
    outgoingCount = outgoing.length;
    ({ containerBox, colX, incomingTopY, outgoingTopY } = placeSingleFile2d(internal, incoming, outgoing));
    ({ helixR, helixSpanY } = placeSingleFile3d(internal, incoming, outgoing));
    pods = buildSingleFilePods(incoming, outgoing, rawEdges, containerBox, colX);
  }

  for (const n of nodeArr) {
    const initPos = isAllMode ? n.pos3d : n.pos2d;
    n.x = initPos.x; n.y = initPos.y; n.z = initPos.z;
  }
  return {
    nodeMap, nodeArr, edgeList, clusters, containerBox, colX, isAllMode, pods,
    internalCount, incomingCount, outgoingCount, incomingTopY, outgoingTopY, helixR, helixSpanY
  };
}
